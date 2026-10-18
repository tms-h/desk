#!/usr/bin/env bash
# Real-pty check for expression charts: ratio, spread, weighted spread, range keys, a bad expression,
# a one-letter minus with spaces, resize, then back to a plain ticker.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskex
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 "cd $PWD && exec .venv/bin/python -m desk $*"
sleep "${WAIT:-10}"
typ G P Space N V D A / A M D Enter; sleep "${NET:-15}"; cap x01-gp-nvda-amd
tmux send-keys -t $S 5; sleep "${NET2:-6}"; cap x02-range-1y
typ G P Space S P Y - I V V Enter; sleep "${NET:-15}"; cap x03-gp-spy-ivv
typ G P Space 2 '*' X L K - Q Q Q Space 6 M Enter; sleep "${NET:-15}"; cap x04-gp-2xlk-qqq-6m
typ G P Space N V D A / Enter; sleep 2; cap x05-bad-expression
typ G P Space T Space - Space V Enter; sleep "${NET:-15}"; cap x06-gp-t-minus-v
tmux resize-window -t $S -x 120 -y 35; sleep 1.5; cap x07-resize-120x35
typ N V D A Enter; sleep "${NET2:-6}"; cap x08-back-to-nvda
tmux kill-session -t $S
