#!/usr/bin/env bash
# Real-pty check of the OMON selected-row card (horizontal under the chain, vertical at >=150 cols).
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskomoncard
BIN="${BIN:-rust/target/release/desk-rs}"
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
size() { tmux resize-window -t $S -x $1 -y $2; sleep 0.8; cap "$3-$1x$2"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 120 -y 35 "exec $PWD/$BIN $*"
sleep "${WAIT:-3}"
typ N V D A Space O M O N Enter; sleep "${NET:-12}"; cap o01-omon-120x35
for wh in "80 24" "90 28" "100 30" "130 35" "149 35" "150 35" "150 19" "160 22" "160 23" "200 50" "260 70"; do size $wh o02-card; done
tmux send-keys -t $S ']' ']' ']' ']' ']' ']' ']' ']' ']' ']' ']' ']'; sleep "${NET2:-6}"; size 120 35 o03-far-expiry; size 200 50 o03-far-expiry
tmux kill-session -t $S
