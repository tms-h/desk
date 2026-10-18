#!/usr/bin/env bash
# Real-pty check for any-symbol search: palette "figma", raw "PLTR GP", ADD + restart persistence.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=desksearch
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 200 -y 50 "exec desk $*"
sleep "${WAIT:-10}"
tmux send-keys -t $S C-p; sleep 0.5; tmux send-keys -t $S f i g m a; sleep 0.15; cap s01-palette-searching
sleep 3; cap s02-palette-figma
tmux send-keys -t $S Enter; sleep 8; cap s03-FIG-loaded
tmux send-keys -t $S N Enter; sleep 6; cap s04-FIG-news
tmux send-keys -t $S Escape; sleep 0.3
tmux send-keys -t $S P L T R Space G P Enter; sleep 8; cap s05-PLTR-GP
tmux send-keys -t $S F I G Enter; sleep 1; tmux send-keys -t $S A D D Enter; sleep 1; cap s06-FIG-added
tmux kill-session -t $S
tmux new -d -s $S -c "$HOME" -x 120 -y 35 "exec desk $*"
sleep "${WAIT:-10}"; cap s07-after-restart-120x35
tmux kill-session -t $S
