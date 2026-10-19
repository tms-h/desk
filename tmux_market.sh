#!/usr/bin/env bash
# Real-pty check for market screens (EQS/MOST/GC/WIRP): live data, keys, tab cycling, 3 sizes, esc back.
# Text captures plus PNGs (ANSI capture -> rich SVG -> rsvg) in shots/tmux/.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskmarket
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cap() {
  tmux capture-pane -p -t $S > "$OUT/$1.txt"
  tmux capture-pane -p -e -t $S > "$OUT/$1.ansi"
  .venv/bin/python - "$OUT/$1" <<'PY'
import subprocess, sys
from rich.console import Console
from rich.text import Text
base = sys.argv[1]
lines = open(base + ".ansi").read().rstrip("\n").split("\n")
w = max(len(Text.from_ansi(l).plain) for l in lines)
c = Console(record=True, width=w, force_terminal=True, color_system="truecolor", file=open("/dev/null", "w"))
for l in lines:
    c.print(Text.from_ansi(l), no_wrap=True, crop=True)
svg = c.export_svg(title="desk (tmux)")
svg = svg.replace("&#160;", " ").replace("Fira Code, monospace", '"JetBrainsMono Nerd Font", monospace')
svg = svg.replace("<svg ", '<svg xml:space="preserve" ', 1)
open(base + ".svg", "w").write(svg)
subprocess.run(["rsvg-convert", "-z", "1.5", "-o", base + ".png", base + ".svg"], check=True)
PY
  rm -f "$OUT/$1.ansi" "$OUT/$1.svg"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 200 -y 50 "exec $PWD/bin/desk $*"
sleep "${WAIT:-10}"
typ E Q S Enter; sleep "${NET:-15}"; cap m01-eqs-200x50
typ 2 Right j j; sleep 0.5; cap m02-eqs-sector-sort
tmux resize-window -t $S -x 120 -y 35; sleep 1; cap m03-eqs-120x35
tmux send-keys -t $S Tab; sleep 1; cap m04-most-120x35
tmux send-keys -t $S ']' l j; sleep 0.5; cap m05-most-asx
tmux resize-window -t $S -x 200 -y 50; sleep 1; cap m06-most-200x50
tmux send-keys -t $S Tab; sleep "${NET:-8}"; cap m07-gc-200x50
tmux resize-window -t $S -x 120 -y 35; sleep 1; cap m08-gc-120x35
tmux send-keys -t $S Tab; sleep "${NET:-8}"; cap m09-wirp-120x35
tmux resize-window -t $S -x 200 -y 50; sleep 1; cap m10-wirp-200x50
tmux resize-window -t $S -x 90 -y 28; sleep 1; cap m11-wirp-90x28
tmux send-keys -t $S Tab; sleep 1; cap m12-eqs-90x28
tmux resize-window -t $S -x 120 -y 35; sleep 1
tmux send-keys -t $S Enter; sleep 3; cap m13-enter-loads-ticker
typ G C Enter; sleep 2; cap m14-gc-typed-from-dashboard
tmux send-keys -t $S Escape; sleep 0.8; cap m15-esc-back-dashboard
tmux kill-session -t $S
