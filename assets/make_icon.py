"""Draws the app icon: a rust-orange cog around a disk-usage pie, on a dark
code-editor tile. Writes assets/icon.ico (multi-size) and assets/icon.png."""
import math, sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
S = 1024  # supersampled canvas
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)

# Tile: dark charcoal, subtle vertical gradient, rounded.
tile = Image.new("RGBA", (S, S))
td = ImageDraw.Draw(tile)
for y in range(S):
    t = y / S
    c = (int(38 - 12 * t), int(36 - 12 * t), int(40 - 10 * t), 255)
    td.line([(0, y), (S, y)], fill=c)
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([24, 24, S - 24, S - 24], radius=200, fill=255)
img.paste(tile, (0, 0), mask)

cx = cy = S / 2
RUST = (222, 98, 40, 255)
RUST_DARK = (160, 62, 22, 255)

# Cog: ring with 12 teeth.
teeth, r_out, r_in = 12, 430, 360
pts = []
for i in range(teeth * 4):
    a = (i / (teeth * 4)) * 2 * math.pi - math.pi / 2
    r = r_out if (i % 4) in (1, 2) else r_in
    pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
d.polygon(pts, fill=RUST)
d.ellipse([cx - 300, cy - 300, cx + 300, cy + 300], fill=(30, 29, 33, 255))

# Disk-usage pie: system grey, programs blue, apps amber, junk green (exploded).
slices = [(0, 150, (120, 128, 140, 255)), (150, 240, (70, 150, 230, 255)),
          (240, 300, (240, 185, 50, 255))]
R = 250
box = [cx - R, cy - R, cx + R, cy + R]
for a0, a1, col in slices:
    d.pieslice(box, a0 - 90, a1 - 90, fill=col)
# Junk slice pulled out toward the upper-left, bright green.
mid = math.radians((300 + 360) / 2 - 90)
off = 46
jb = [box[0] + off * math.cos(mid), box[1] + off * math.sin(mid),
      box[2] + off * math.cos(mid), box[3] + off * math.sin(mid)]
d.pieslice(jb, 300 - 90, 360 - 90, fill=(60, 210, 110, 255))
# Hub.
d.ellipse([cx - 62, cy - 62, cx + 62, cy + 62], fill=(30, 29, 33, 255))
d.ellipse([cx - 30, cy - 30, cx + 30, cy + 30], fill=RUST_DARK)

img = img.filter(ImageFilter.SMOOTH)
sizes = [256, 128, 64, 48, 32, 24, 16]
frames = [img.resize((s, s), Image.LANCZOS) for s in sizes]
frames[0].save(out / "icon.png")
frames[0].save(out / "icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[1:])
img.resize((512, 512), Image.LANCZOS).save(out / "icon-512.png")
print("ok")
