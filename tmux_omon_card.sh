#!/usr/bin/env bash
# Real-pty check of the OMON selected-row card (horizontal under the chain, vertical at >=150 cols).
# P=prefix for capture names; .txt for text, .ans + .png (colour) where the look matters.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskomoncard
P="${P:-o}"
BIN="${BIN:-rust/target/release/desk-rs}"
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.04; done; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; tmux capture-pane -p -e -N -t $S > "$OUT/$1.ans"; echo "== $1"; }
png() { .venv/bin/python rust/tools/ansi2png.py "$OUT/$1.ans" "$OUT/$1.png" "$2" >/dev/null 2>&1; }
size() { tmux resize-window -t $S -x $1 -y $2; sleep 0.8; cap "$P$3-$1x$2"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 120 -y 35 -e COLORTERM=truecolor "exec $PWD/$BIN $*"
sleep "${WAIT:-3}"
typ N V D A Space O M O N Enter; sleep "${NET:-12}"; cap ${P}01-omon-120x35
for wh in "80 24" "90 28" "100 30" "130 35" "149 35" "150 35" "150 19" "160 22" "160 25" "200 50" "260 70"; do size $wh 02-card; done
# a dated expiry and a deep-ITM strike (wide in vol) for the look
tmux resize-window -t $S -x 120 -y 35; sleep 0.5
typ ${EXPKEYS:-] ] ] ] ] ] ]}; sleep "${NET2:-6}"; typ ${ROWKEYS:-k k k k k k k k k k}; sleep 0.6
size 120 35 03-wide; png ${P}03-wide-120x35 120x35
size 200 50 03-wide; png ${P}03-wide-200x50 200x50
tmux kill-session -t $S
