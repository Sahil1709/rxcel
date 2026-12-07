"""Generate the rxcel app icon (a green tile with a white grid sheet).

Run from the repo root: python assets/make_icon.py
Writes assets/rxcel.png, assets/rxcel.ico and assets/icon-256.rgba (raw RGBA
for the window icon, so the app needs no image decoder).
"""

from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).resolve().parent
S = 1024  # draw large, downscale for smooth edges

img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)

# Green rounded tile.
d.rounded_rectangle([40, 40, S - 40, S - 40], radius=190, fill=(30, 126, 74, 255))
d.rounded_rectangle([40, 40, S - 40, S - 120], radius=190, fill=(38, 146, 88, 255))

# White sheet with a header row and grid.
x0, y0, x1, y1 = 220, 230, S - 220, S - 230
d.rounded_rectangle([x0, y0, x1, y1], radius=40, fill=(255, 255, 255, 255))
d.rectangle([x0, y0 + 40, x1, y0 + 130], fill=(213, 236, 222, 255))
d.rounded_rectangle([x0, y0, x1, y0 + 130], radius=40, outline=None)
line = (30, 126, 74, 255)
w = 14
for i in range(1, 4):
    x = x0 + (x1 - x0) * i // 4
    d.line([x, y0 + 40, x, y1 - 20], fill=line, width=w)
for j in range(0, 5):
    y = y0 + 130 + (y1 - y0 - 150) * j // 4
    d.line([x0 + 20, y, x1 - 20, y], fill=line, width=w)
# Active cell highlight.
cx0 = x0 + (x1 - x0) // 4
cy0 = y0 + 130 + (y1 - y0 - 150) // 4
d.rectangle([cx0, cy0, x0 + (x1 - x0) // 2, cy0 + (y1 - y0 - 150) // 4], outline=(21, 95, 55, 255), width=28)

icon = img.resize((512, 512), Image.LANCZOS)
icon.save(HERE / "rxcel.png")
icon.save(HERE / "rxcel.ico", sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
(HERE / "icon-256.rgba").write_bytes(img.resize((256, 256), Image.LANCZOS).tobytes())
print("wrote rxcel.png, rxcel.ico, icon-256.rgba")
