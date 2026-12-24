"""Draws every icon and tile from art/src/icon.svg (large) and icon-small.svg (32 px and less).
Usage: python art/make_icons.py <scratch folder>. Needs Pillow and Microsoft Edge."""
import pathlib, subprocess, sys
from PIL import Image

ART = pathlib.Path(__file__).resolve().parent
KIT = ART.parent
OUT = KIT / "msix" / "Assets"
TMP = pathlib.Path(sys.argv[1]).resolve()
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
INK = (0x0d, 0x4a, 0x5a, 255)


def render(name):
    png = TMP / f"{name}.png"
    subprocess.run([EDGE, "--headless=new", "--disable-gpu", f"--user-data-dir={TMP / 'edge-art'}",
                    "--default-background-color=00000000", "--window-size=1024,1024",
                    f"--screenshot={png}", (ART / "src" / f"{name}.svg").as_uri()],
                   check=True, capture_output=True, timeout=60)
    return Image.open(png).convert("RGBA")


big, small = render("icon"), render("icon-small")


def at(size):
    return (small if size <= 32 else big).resize((size, size), Image.LANCZOS)


def tile(width, height, part, back=(0, 0, 0, 0)):
    side = round(min(width, height) * part)
    out = Image.new("RGBA", (width, height), back)
    out.alpha_composite(at(side), ((width - side) // 2, (height - side) // 2))
    return out


OUT.mkdir(parents=True, exist_ok=True)
for old in OUT.glob("*.png"):
    old.unlink()
for scale in (100, 125, 150, 200, 400):
    px = lambda n: int(n * scale / 100 + 0.5)
    for name, w, h, part in (("Square44x44Logo", 44, 44, 1), ("Square71x71Logo", 71, 71, 0.7),
                             ("Square150x150Logo", 150, 150, 0.6), ("Wide310x150Logo", 310, 150, 0.7),
                             ("Square310x310Logo", 310, 310, 0.6), ("StoreLogo", 50, 50, 1)):
        tile(px(w), px(h), part).save(OUT / f"{name}.scale-{scale}.png")
for size in (16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256):
    for form in ("", "_altform-unplated", "_altform-lightunplated"):
        at(size).save(OUT / f"Square44x44Logo.targetsize-{size}{form}.png")

ico = [at(s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)]
ico[-1].save(KIT / "shell" / "app.ico", append_images=ico[:-1], sizes=[i.size for i in ico])
(KIT / "out" / "listing-images").mkdir(parents=True, exist_ok=True)
tile(300, 300, 0.84, INK).save(KIT / "out" / "listing-images" / "store-tile-300x300.png")
at(256).save(KIT / "out" / "listing-images" / "icon-256.png")
