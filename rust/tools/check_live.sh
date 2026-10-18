#!/usr/bin/env bash
# Live-data pty check: any-symbol search, names, news, TOP, ADD/RM (scratch HOME), palette search.
set -u
here="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${OUT:-$here/shots/live}"; mkdir -p "$OUT"; rm -f "$OUT"/*.ans; : > "$OUT/index.txt"
BIN="${BIN:-$here/target/release/desk-rs}"
FAKEHOME="${FAKEHOME:-$OUT/home}"; mkdir -p "$FAKEHOME"
S=deskrs-live
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 -e COLORTERM=truecolor -e HOME="$FAKEHOME" ${EXTRA_ENV:-} "exec $BIN --perf $OUT/perf.log"
sleep "${WAIT:-6}"
n=0
cap() { n=$((n+1)); f=$(printf "%02d-%s" $n "$1"); tmux capture-pane -p -e -N -t $S > "$OUT/$f.ans"; echo "$f $(tmux display -p -t $S '#{window_width}x#{window_height}')" >> "$OUT/index.txt"; }
type() { for ((i=0;i<${#1};i++)); do c="${1:i:1}"; [[ $c == " " ]] && c=Space; tmux send-keys -t $S "$c"; sleep 0.04; done; }
cap start
type "AMD"; sleep 1.5; cap typed-AMD
tmux send-keys -t $S Enter; sleep 4; cap AMD-loaded
type "FIGMA"; sleep 1.5; cap typed-FIGMA
tmux send-keys -t $S Enter; sleep 4; cap FIGMA-loaded
type "ADD"; tmux send-keys -t $S Enter; sleep 0.5; cap FIG-added
type "CBA N"; tmux send-keys -t $S Enter; sleep 4; cap CBA-N
type "TOP"; tmux send-keys -t $S Enter; sleep 1; cap TOP
tmux send-keys -t $S Escape; sleep 0.2
tmux send-keys -t $S C-p; sleep 0.2; type "coinbase"; sleep 2; cap palette-coinbase
tmux send-keys -t $S Escape; sleep 0.2
type "NVDA US EQUITY GP 6M"; tmux send-keys -t $S Enter; sleep 3; cap NVDA-6M
type "BTC"; tmux send-keys -t $S Enter; sleep 3; cap BTC
tmux send-keys -t $S C-q; sleep 0.3
tmux kill-session -t $S 2>/dev/null
cat "$FAKEHOME/.config/desk/config.toml" 2>/dev/null | head -3
