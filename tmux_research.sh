#!/usr/bin/env bash
# Real-pty check for research screens (OMON/SKEW): keys, expiry tabs, resize, commands, esc back.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskresearch
# type like a fast human (25ms/key); tmux's all-at-once burst can drop a key during startup (see ROADMAP)
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 120 -y 35 "exec desk $*"
sleep "${WAIT:-10}"
typ N V D A Space O M O N Enter; sleep "${NET:-8}"; cap r01-omon-120x35
tmux send-keys -t $S j j j; sleep 0.5; cap r02-omon-jjj
tmux send-keys -t $S ']'; sleep "${NET:-8}"; cap r03-omon-next-expiry
tmux resize-window -t $S -x 200 -y 50; sleep 1; cap r04-omon-200x50
tmux send-keys -t $S Tab; sleep "${NET2:-20}"; cap r05-skew-200x50
tmux send-keys -t $S m; sleep 0.5; cap r06-skew-strike-axis
tmux resize-window -t $S -x 90 -y 28; sleep 1; cap r07-skew-90x28
tmux resize-window -t $S -x 120 -y 35; sleep 1
typ A A P L Space O M O N Enter; sleep "${NET:-8}"; cap r08-aapl-omon-from-research
tmux send-keys -t $S Escape; sleep 0.8; cap r09-esc-back-dashboard
tmux send-keys -t $S j; sleep 0.5; cap r10-dashboard-keys-work
tmux kill-session -t $S
