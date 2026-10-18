#!/usr/bin/env bash
# Drive desk-rs in a detached tmux session (never the desktop) and save PNGs.
# Usage: tools/shot.sh NAME COLSxROWS [keys...]   (keys go to tmux send-keys, one per arg; "@0.5" sleeps)
set -u
here="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${OUT:-$here/shots}"; mkdir -p "$OUT"
BIN="${BIN:-$here/target/release/desk-rs}"
name=$1; size=$2; shift 2
cols=${size%x*}; rows=${size#*x}
S="deskrs-$$"
tmux new -d -s "$S" -x "$cols" -y "$rows" -e COLORTERM=truecolor "exec $BIN ${ARGS:---demo}"
sleep "${WAIT:-0.6}"
for k in "$@"; do
  if [[ $k == @* ]]; then sleep "${k#@}"; else tmux send-keys -t "$S" "$k"; sleep 0.08; fi
done
sleep 0.4
tmux capture-pane -p -e -N -t "$S" > "$OUT/$name.ans"
tmux kill-session -t "$S"
"$HOME/Work/desk/.venv/bin/python" "$here/tools/ansi2png.py" "$OUT/$name.ans" "$OUT/$name.png" "$size"
