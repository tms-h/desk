"""Render headless screenshots at fixed sizes and convert to PNG."""

import asyncio
import subprocess
import sys
from pathlib import Path

from desk.app import DeskApp

OUT = Path(__file__).parent / "shots"


async def shoot(w: int, h: int, name: str, keys: list[str] = ()) -> None:
    app = DeskApp(tick=False)
    async with app.run_test(size=(w, h)) as pilot:
        await pilot.pause(0.3)
        for k in keys:
            await pilot.press(k)
            await pilot.pause(0.1)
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


async def main() -> None:
    OUT.mkdir(exist_ok=True)
    await shoot(200, 50, "desk-200x50")
    await shoot(120, 35, "desk-120x35")
    if "--all" in sys.argv:
        await shoot(200, 50, "desk-200x50-tsla-6m", ["down"] * 6 + ["4"])
        await shoot(200, 50, "desk-200x50-palette", ["ctrl+p", "n", "v", "d"])
        await shoot(200, 50, "desk-200x50-wei", list("wei") + ["enter"])


asyncio.run(main())
