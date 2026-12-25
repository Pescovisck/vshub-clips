"""Draws the package's icons (msix/Assets) from the app's logo. Needs Pillow.

Tiles get the white logo and the manifest's blue behind it. The taskbar and
Start use the "unplated" ones: the plain logo, dark on a light theme.
"""
from pathlib import Path
from PIL import Image

root = Path(__file__).resolve().parent.parent
icons, out = root / "app/icons", root / "msix/Assets"
white = Image.open(icons / "icon.png").convert("RGBA")
dark = Image.new("RGBA", white.size, Image.open(icons / "small/dark-64.png").convert("RGBA").getpixel((32, 32))[:3] + (0,))
dark.putalpha(white.getchannel("A"))


def logo(kind, px):
    """The logo filling px: the hand-tuned drawing where there is one."""
    tuned = icons / f"small/{kind}-{px}.png"
    if tuned.exists():
        return Image.open(tuned).convert("RGBA")
    return (white if kind == "white" else dark).resize((px, px), Image.LANCZOS)


def tile(name, w, h, share):
    im = Image.new("RGBA", (w, h))
    px = round(min(w, h) * share)
    im.alpha_composite(logo("white", px), ((w - px) // 2, (h - px) // 2))
    im.save(out / name)


for scale in (100, 200, 400):
    k = scale // 100
    tile(f"Square44x44Logo.scale-{scale}.png", 44 * k, 44 * k, 0.66)
    tile(f"Square150x150Logo.scale-{scale}.png", 150 * k, 150 * k, 0.5)
    tile(f"StoreLogo.scale-{scale}.png", 50 * k, 50 * k, 0.66)
for px in (16, 20, 24, 32, 40, 48, 64, 256):
    tile(f"Square44x44Logo.targetsize-{px}.png", px, px, 0.72)
    logo("white", px).save(out / f"Square44x44Logo.targetsize-{px}_altform-unplated.png")
    logo("dark", px).save(out / f"Square44x44Logo.targetsize-{px}_altform-lightunplated.png")
