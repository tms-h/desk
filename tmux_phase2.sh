#!/usr/bin/env bash
# Real-pty check for phase 2 screens (HIVG, DES, FA, EE, ANR): keys, resize, tab swaps, esc back.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskphase2
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 120 -y 35 "exec desk $*"
sleep "${WAIT:-10}"
typ N V D A Space H I V G Enter; sleep "${NET:-25}"; cap p01-hivg-120x35
tmux resize-window -t $S -x 200 -y 50; sleep 1; cap p02-hivg-200x50
typ D E S Enter; sleep "${NET2:-8}"; cap p03-des-200x50
tmux send-keys -t $S Tab; sleep "${NET2:-8}"; cap p04-fa-income
tmux send-keys -t $S ']'; sleep 0.5; cap p05-fa-balance
tmux send-keys -t $S p; sleep "${NET2:-8}"; cap p06-fa-balance-quarterly
tmux resize-window -t $S -x 90 -y 28; sleep 1; cap p07-fa-90x28
tmux resize-window -t $S -x 120 -y 35; sleep 1
typ E E Enter; sleep "${NET2:-8}"; cap p08-ee
tmux send-keys -t $S Tab; sleep "${NET2:-8}"; cap p09-anr
tmux send-keys -t $S j j j; sleep 0.5; cap p10-anr-scrolled
typ A A P L Space A N R Enter; sleep "${NET2:-8}"; cap p11-aapl-anr
tmux send-keys -t $S Escape; sleep 0.8; cap p12-esc-back-dashboard
tmux send-keys -t $S j; sleep 0.5; cap p13-dashboard-keys-work
tmux kill-session -t $S
