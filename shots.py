"""Headless screenshots at many sizes -> PNG, plus a labelled contact sheet."""

import asyncio
import subprocess
import sys
from pathlib import Path

from desk.app import DeskApp

OUT = Path(__file__).parent / "shots"
SIZES = [(80, 24), (100, 30), (120, 35), (160, 45), (200, 50), (260, 70), (240, 28), (90, 60)]


async def shoot(w: int, h: int, name: str, keys=(), typed: str = "", after=(), wait: float = 0.4, post=()) -> Path:
    live = "--live" in sys.argv
    app = DeskApp(tick=False, demo=not live)
    async with app.run_test(size=(w, h)) as pilot:
        await pilot.pause(12 if live else 0.3)
        for k in keys:
            await pilot.press(k)
            await pilot.pause(0.05)
        for ch in typed:
            await pilot.press("space" if ch == " " else ch)
        for k in after:
            await pilot.pause(0.05)
            await pilot.press(k)
        await pilot.pause(wait)
        for k in post:
            await pilot.press(k)
            await pilot.pause(0.3)
        svg = app.save_screenshot(filename=f"{name}.svg", path=str(OUT))
    png = OUT / f"{name}.png"
    # rsvg drops leading NBSPs and lacks Fira Code: normalise before converting
    text = Path(svg).read_text()
    text = text.replace("&#160;", " ").replace('"Fira Code"', '"JetBrainsMono Nerd Font"')
    text = text.replace("Fira Code, monospace", '"JetBrainsMono Nerd Font", monospace')
    text = text.replace("<svg ", '<svg xml:space="preserve" ', 1)
    Path(svg).write_text(text)
    subprocess.run(["rsvg-convert", "-z", "1.5", "-o", str(png), svg], check=True)
    print(png)
    return png


async def main() -> None:
    OUT.mkdir(exist_ok=True)
    only = [a for a in sys.argv[1:] if a[0].isdigit()]
    sizes = [s for s in SIZES if not only or f"{s[0]}x{s[1]}" in only]
    pngs = []
    prefix = "live" if "--live" in sys.argv else "desk"
    if "--cmd" in sys.argv:  # e.g. --cmd "NVDA OMON" [--post right_square_bracket] 200x50 120x35
        cmd = sys.argv[sys.argv.index("--cmd") + 1]
        post = sys.argv[sys.argv.index("--post") + 1].split(",") if "--post" in sys.argv else []
        tag = sys.argv[sys.argv.index("--tag") + 1] if "--tag" in sys.argv else cmd.split()[-1].lower()
        for w, h in [s for s in sizes if f"{s[0]}x{s[1]}" in only] or [(200, 50), (120, 35)]:
            await shoot(w, h, f"{prefix}-{tag}-{w}x{h}", typed=cmd.lower(), after=["enter"],
                        wait=25 if "--live" in sys.argv else 0.6, post=post)
        return
    for w, h in sizes:
        pngs.append(await shoot(w, h, f"{prefix}-{w}x{h}"))
    if "--extra" in sys.argv:
        await shoot(200, 50, "x-spx-news", ["up"], typed="")
        await shoot(200, 50, "x-palette", ["ctrl+p"], typed="nvd")
        await shoot(200, 50, "x-complete", [], typed="nvda ")
        await shoot(200, 50, "x-help", ["question_mark"])
        await shoot(120, 35, "x-120-top", [], typed="top", after=["enter"])
        await shoot(100, 30, "x-100-news", ["right_square_bracket"])
        await shoot(80, 24, "x-80-port", ["right_square_bracket", "right_square_bracket"])
    if not only and len(pngs) == len(SIZES) and prefix == "desk":
        sheet = OUT / "contact-sheet.png"
        args = ["montage"]
        for p in pngs:
            args += ["-label", p.stem.replace("desk-", ""), str(p)]
        args += ["-tile", "2x", "-geometry", "1400x900>+16+16", "-background", "#16181d",
                 "-fill", "#d7dce4", "-pointsize", "28", "-font", "JetBrainsMono-NF-Regular", str(sheet)]
        subprocess.run(["magick"] + args, check=True)
        print(sheet)


asyncio.run(main())
