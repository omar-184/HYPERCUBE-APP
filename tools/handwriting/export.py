"""Writes a trained checkpoint as ONNX: python export.py IN.pt OUT.onnx"""

import sys

import torch

from train import Net

net = Net()
net.load_state_dict(torch.load(sys.argv[1]))
net.eval()
torch.onnx.export(
    net, torch.zeros(1, 3, 256, 256), sys.argv[2], input_names=["page"], output_names=["handwriting"],
    dynamic_axes={"page": {2: "h", 3: "w"}, "handwriting": {2: "h", 3: "w"}}, opset_version=17,
    dynamo=False,
)
print("written", sys.argv[2])
