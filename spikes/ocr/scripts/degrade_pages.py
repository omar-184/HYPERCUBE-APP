# Spike script: makes 7 test conditions (clean, 200 dpi, noisy, tilt 1 and 2 degrees,
# upside down, phone photo) from the generated lab and mixed pages. Paths are the spike's /tmp layout.
import sys, numpy as np, pypdfium2 as p
from PIL import Image, ImageFilter
src={"lab-en":"/tmp/spike/set/gen-lab-en.pdf","lab-ar":"/tmp/spike/set/gen-lab-ar.pdf","mixed":"/tmp/spike/set/gen-mixed-en-ar.pdf"}
rng=np.random.default_rng(7)
def crop(img):  # keep top part with content, still a full-width page look
    return img
for name,path in src.items():
    pg=p.PdfDocument(path)[0]
    for dpi in (300,200):
        img=pg.render(scale=dpi/72).to_pil().convert("L")
        if dpi==200:
            img.save(f"pages/{name}__200dpi.png"); continue
        img.save(f"pages/{name}__clean.png")
        a=np.asarray(img,np.float32); n=np.clip(a+rng.normal(0,18,a.shape),0,255).astype(np.uint8)
        Image.fromarray(n).filter(ImageFilter.GaussianBlur(0.8)).save(f"pages/{name}__noisy.jpg",quality=60)
        for d in (1,2): img.rotate(d,resample=Image.BICUBIC,fillcolor=255,expand=False).save(f"pages/{name}__tilt{d}.png")
        img.rotate(180).save(f"pages/{name}__upside.png")
        w,h=img.size; m=0.06
        q=img.transform((w,h),Image.QUAD,(w*m,h*m*0.5, w*m*0.3,h*(1-m), w*(1-m*0.2),h*(1-m*0.6), w*(1-m),0),resample=Image.BICUBIC,fillcolor=200)
        g=np.linspace(0.75,1.05,w)[None,:]*np.linspace(1.0,0.85,h)[:,None]
        ph=np.clip(np.asarray(q,np.float32)*g,0,255).astype(np.uint8)
        Image.fromarray(ph).filter(ImageFilter.GaussianBlur(1.0)).save(f"pages/{name}__photo.jpg",quality=75)
