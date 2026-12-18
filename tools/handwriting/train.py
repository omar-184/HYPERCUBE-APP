"""Trains the handwriting remover on the made-up pages from gen.py and
writes it as ONNX.

    python train.py TRAIN.npz VAL.npz OUT.onnx [EPOCHS [START.pt PEAK_LR]]

With START.pt the training goes on from those weights (at PEAK_LR).

The model is a small U-Net: a picture in (RGB, 0..1), one number a pixel
out (above 0 means handwriting). Pages of any size whose sides are a
multiple of 16 can go through it. It runs on the CPU.
"""

import sys
import time

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

torch.manual_seed(0)
torch.set_num_threads(4)
CH = [16, 24, 40, 64]


def block(a, b):
    return nn.Sequential(
        nn.Conv2d(a, b, 3, padding=1), nn.BatchNorm2d(b), nn.ReLU(inplace=True),
        nn.Conv2d(b, b, 3, padding=1), nn.BatchNorm2d(b), nn.ReLU(inplace=True),
    )


class Net(nn.Module):
    def __init__(self):
        super().__init__()
        self.e0 = block(3, CH[0])
        self.e1 = block(CH[0], CH[1])
        self.e2 = block(CH[1], CH[2])
        self.e3 = block(CH[2], CH[3])
        self.mid = block(CH[3], CH[3])
        self.d3 = block(CH[3] * 2, CH[2])
        self.d2 = block(CH[2] * 2, CH[1])
        self.d1 = block(CH[1] * 2, CH[0])
        self.d0 = block(CH[0] * 2, CH[0])
        self.out = nn.Conv2d(CH[0], 1, 1)

    def forward(self, x):
        x0 = self.e0(x)
        x1 = self.e1(F.max_pool2d(x0, 2))
        x2 = self.e2(F.max_pool2d(x1, 2))
        x3 = self.e3(F.max_pool2d(x2, 2))
        m = self.mid(F.max_pool2d(x3, 2))
        up = lambda t: F.interpolate(t, scale_factor=2.0, mode="nearest")
        y = self.d3(torch.cat([up(m), x3], 1))
        y = self.d2(torch.cat([up(y), x2], 1))
        y = self.d1(torch.cat([up(y), x1], 1))
        y = self.d0(torch.cat([up(y), x0], 1))
        return self.out(y)


def batches(x, y, size, shuffle, rng):
    idx = rng.permutation(len(x)) if shuffle else np.arange(len(x))
    for i in range(0, len(idx), size):
        j = idx[i:i + size]
        xb = torch.from_numpy(x[j]).permute(0, 3, 1, 2).float() / 255
        yb = torch.from_numpy(y[j]).float()[:, None]
        if shuffle:
            # flips keep handwriting handwriting; left-right also covers RTL
            if rng.random() < 0.5:
                xb, yb = xb.flip(3), yb.flip(3)
        yield xb, yb


def weights(xb, yb):
    """Printed ink (dark pixels that are not handwriting) counts five times:
    removing print is the mistake that matters."""
    grey = xb.mean(1, keepdim=True)
    paper = grey.flatten(2).quantile(0.9, dim=2)[..., None, None]
    near = F.max_pool2d(yb, 5, 1, 2)
    ink = ((paper - grey) > 0.2).float() * (1 - near)
    return 1 + 4 * ink + 2 * yb


def scores(net, x, y):
    net.eval()
    tp = fp_print = print_px = pos = pred = 0
    with torch.no_grad():
        for xb, yb in batches(x, y, 32, False, None):
            p = (net(xb) > 0).float()
            grey = xb.mean(1, keepdim=True)
            paper = grey.flatten(2).quantile(0.9, dim=2)[..., None, None]
            near = F.max_pool2d(yb, 5, 1, 2)
            ink = ((paper - grey) > 0.2).float() * (1 - near)
            tp += (p * yb).sum().item()
            pos += yb.sum().item()
            pred += p.sum().item()
            fp_print += (p * ink).sum().item()
            print_px += ink.sum().item()
    net.train()
    return {
        "recall": tp / max(pos, 1),
        "precision": tp / max(pred, 1),
        "print_removed": fp_print / max(print_px, 1),
    }


def main():
    tr, va, out = np.load(sys.argv[1]), np.load(sys.argv[2]), sys.argv[3]
    epochs = int(sys.argv[4]) if len(sys.argv) > 4 else 8
    x, y, vx, vy = tr["x"], tr["y"], va["x"], va["y"]
    net = Net()
    peak = 3e-3
    if len(sys.argv) > 5:
        net.load_state_dict(torch.load(sys.argv[5]))
        peak = float(sys.argv[6])
    print("parameters:", sum(p.numel() for p in net.parameters()), flush=True)
    steps = epochs * ((len(x) + 15) // 16)
    opt = torch.optim.AdamW(net.parameters(), peak, weight_decay=1e-4)
    sched = torch.optim.lr_scheduler.OneCycleLR(opt, peak, total_steps=steps)
    rng = np.random.default_rng(0)
    best = None
    t0 = time.time()
    for ep in range(epochs):
        tot = 0.0
        for k, (xb, yb) in enumerate(batches(x, y, 16, True, rng)):
            logit = net(xb)
            w = weights(xb, yb)
            loss = (F.binary_cross_entropy_with_logits(logit, yb, reduction="none") * w).mean()
            p = torch.sigmoid(logit)
            dice = 1 - (2 * (p * yb).sum() + 1) / (p.sum() + yb.sum() + 1)
            loss = loss + 0.5 * dice
            opt.zero_grad()
            loss.backward()
            opt.step()
            sched.step()
            tot += loss.item()
            if k % 100 == 0:
                print(f"epoch {ep} step {k} loss {tot / (k + 1):.4f} {time.time() - t0:.0f}s", flush=True)
        torch.save(net.state_dict(), out + ".last.pt")
        s = scores(net, vx, vy)
        print(f"epoch {ep} val {s}", flush=True)
        good = s["recall"] - 10 * s["print_removed"]
        if best is None or good > best[0]:
            best = (good, s)
            torch.save(net.state_dict(), out + ".pt")
    net.load_state_dict(torch.load(out + ".pt"))
    net.eval()
    torch.onnx.export(
        net, torch.zeros(1, 3, 256, 256), out, input_names=["page"], output_names=["handwriting"],
        dynamic_axes={"page": {2: "h", 3: "w"}, "handwriting": {2: "h", 3: "w"}}, opset_version=17,
        dynamo=False,
    )
    print("best", best[1], "written", out, flush=True)


if __name__ == "__main__":
    main()
