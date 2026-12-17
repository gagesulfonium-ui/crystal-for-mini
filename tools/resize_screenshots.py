"""Downscale the 2x-DPI UI screenshots in screenshots/ to 1920 px wide for docs/packaging.
Pure 1600x1000 software renders are left untouched. Requires Pillow.
Usage: python tools/resize_screenshots.py [screenshots-dir]
"""
import sys
from pathlib import Path
from PIL import Image

root = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parents[1] / "screenshots"
keep = {"02-halite.png", "03-quartz-2x2x2.png", "04-spinel-polyhedra.png", "05-topology7.png"}
for path in sorted(root.glob("*.png")):
    if path.name in keep:
        continue
    image = Image.open(path).convert("RGB")
    if image.width > 1920:
        height = round(image.height * 1920 / image.width)
        image = image.resize((1920, height), Image.Resampling.LANCZOS)
    image.save(path, format="PNG", optimize=True)
    print(f"{path.name}: {image.width}x{image.height}")
