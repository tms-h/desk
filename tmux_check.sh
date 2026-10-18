#!/usr/bin/env bash
# Real-pty check: drive desk in a detached tmux session (never touches the desktop).
# Usage: ./tmux_check.sh [extra args for desk]   -> captures in shots/tmux/
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskcheck
tmux kill-session -t $S 2>/dev/null
# launched through the `desk` launcher on PATH, from $HOME, like the user would
tmux new -d -s $S -c "$HOME" -x 120 -y 35 "exec desk $*"
sleep "${WAIT:-4}"
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
cap 01-start-120x35
tmux send-keys -t $S j j; sleep 0.6; cap 02-after-jj
tmux send-keys -t $S k; sleep 0.6; cap 03-after-k
tmux send-keys -t $S S P X Space N Enter; sleep 0.8; cap 04-SPX-N
tmux send-keys -t $S Escape; sleep 0.3
tmux send-keys -t $S '?'; sleep 0.6; cap 05-help
tmux send-keys -t $S Escape; sleep 0.3
tmux send-keys -t $S C-p; sleep 0.5; tmux send-keys -t $S t s l; sleep 0.6; cap 06-palette-tsl
tmux send-keys -t $S Enter; sleep 0.6; cap 07-palette-ran
# resize burst like a compositor animation, then settle at three sizes
for w in 130 150 170 190 200; do tmux resize-window -t $S -x $w -y 50; sleep 0.05; done
sleep 0.8; cap 08-resized-200x50
tmux resize-window -t $S -x 90 -y 28; sleep 0.8; cap 09-resized-90x28
tmux resize-window -t $S -x 260 -y 70; sleep 0.8; cap 10-resized-260x70
tmux send-keys -t $S j; sleep 0.6; cap 11-key-after-resizes
tmux resize-window -t $S -x 200 -y 50; sleep 0.5
tmux send-keys -t $S C B A Space N Enter; sleep "${NEWS_WAIT:-1}"; cap 12-CBA-N-200x50
tmux send-keys -t $S N V D A Space N Enter; sleep "${NEWS_WAIT:-1}"; cap 13-NVDA-N-200x50
tmux resize-window -t $S -x 120 -y 35; sleep 0.8; cap 14-NVDA-chart-120x35
tmux kill-session -t $S
