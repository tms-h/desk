"""ANSI capture (tmux capture-pane -e) -> SVG -> PNG via rich. Usage: ansi2png.py in.ans out.png COLSxROWS"""
import subprocess
import sys
from pathlib import Path

from rich.console import Console
from rich.text import Text

src, out, size = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
cols, rows = (int(x) for x in size.split("x"))
# tmux emits SGR as diffs that carry across lines: parse the whole capture at once
whole = Text.from_ansi(Path(src).read_text(errors="replace").rstrip("\n"), no_wrap=True)
con = Console(record=True, width=cols, color_system="truecolor", force_terminal=True, file=open("/dev/null", "w"))
for t in whole.split("\n", allow_blank=True)[:rows]:
    t.truncate(cols, pad=True)
    con.print(t, no_wrap=True, crop=True, soft_wrap=False)
svg = con.export_svg(title="desk-rs")
svg = svg.replace("&#160;", " ").replace('"Fira Code"', '"JetBrainsMono Nerd Font"')
svg = svg.replace("Fira Code, monospace", '"JetBrainsMono Nerd Font", monospace')
svg = svg.replace("<svg ", '<svg xml:space="preserve" ', 1)
svg_path = out.with_suffix(".svg")
svg_path.write_text(svg)
subprocess.run(["rsvg-convert", "-z", "1.5", "-o", str(out), str(svg_path)], check=True)
print(out)
