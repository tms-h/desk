#!/usr/bin/env bash
# Real-pty check in detached tmux: keys, typing, palette, help, resize bursts. Captures + perf log.
set -u
here="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${OUT:-$here/shots/check}"; mkdir -p "$OUT"; rm -f "$OUT"/*.ans
BIN="${BIN:-$here/target/release/desk-rs}"
PERF="$OUT/perf.log"
S=deskrs-check
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 120 -y 35 -e COLORTERM=truecolor "exec $BIN ${ARGS:---demo} --perf $PERF"
sleep "${WAIT:-0.8}"
n=0
cap() { n=$((n+1)); f=$(printf "%02d-%s" $n "$1"); tmux capture-pane -p -e -N -t $S > "$OUT/$f.ans"; echo "$f $(tmux display -p -t $S '#{window_width}x#{window_height}')" >> "$OUT/index.txt"; }
type() { for ((i=0;i<${#1};i++)); do c="${1:i:1}"; [[ $c == " " ]] && c=Space; tmux send-keys -t $S "$c"; sleep 0.03; done; }
: > "$OUT/index.txt"
cap start
tmux send-keys -t $S j; sleep 0.2; tmux send-keys -t $S j; sleep 0.3; cap after-jj
tmux send-keys -t $S k; sleep 0.3; cap after-k
type "SPX N"; tmux send-keys -t $S Enter; sleep 0.4; cap SPX-N
tmux send-keys -t $S Escape; sleep 0.2
tmux send-keys -t $S '?'; sleep 0.4; cap help
tmux send-keys -t $S Escape; sleep 0.2
tmux send-keys -t $S C-p; sleep 0.3; type tsl; sleep 0.3; cap palette-tsl
tmux send-keys -t $S Enter; sleep 0.4; cap palette-ran
type "NVDA "; sleep 0.3; cap complete-nvda
tmux send-keys -t $S Escape; sleep 0.2
for w in 130 150 170 190 200; do tmux resize-window -t $S -x $w -y 50; sleep 0.03; done
sleep 0.4; cap resized-200x50
tmux resize-window -t $S -x 90 -y 28; sleep 0.4; cap resized-90x28
tmux resize-window -t $S -x 260 -y 70; sleep 0.4; cap resized-260x70
tmux send-keys -t $S j; sleep 0.3; cap key-after-resizes
tmux resize-window -t $S -x 80 -y 24; sleep 0.4; cap resized-80x24
tmux send-keys -t $S ']'; sleep 0.3; cap view-N-80x24
tmux send-keys -t $S ']'; sleep 0.3; cap view-PORT-80x24
tmux resize-window -t $S -x 200 -y 50; sleep 0.3
for k in 2 3 4 5 1; do tmux send-keys -t $S $k; sleep 0.15; done; cap tf-cycle
type "NVDA OMON"; tmux send-keys -t $S Enter; sleep 0.5; cap omon
for k in j j j PageDown Home ']'; do tmux send-keys -t $S "$k"; sleep 0.1; done; sleep 0.3; cap omon-moved
tmux send-keys -t $S Tab; sleep 0.2; tmux send-keys -t $S c; sleep 0.2; tmux send-keys -t $S m; sleep 0.3; cap skew-compare-strike
tmux resize-window -t $S -x 300 -y 80; sleep 0.4; cap skew-300x80
tmux resize-window -t $S -x 80 -y 24; sleep 0.4; cap skew-80x24
tmux send-keys -t $S Tab; sleep 0.3; cap omon-80x24
type "AAPL OMON"; tmux send-keys -t $S Enter; sleep 0.4; cap omon-aapl
tmux send-keys -t $S Escape; sleep 0.3; cap back-to-dashboard
# phase-2 research screens: open each, scroll, swap, resize small and large
tmux resize-window -t $S -x 200 -y 50; sleep 0.3
for f in HIVG DES FA EE ANR; do
  type "NVDA $f"; tmux send-keys -t $S Enter; sleep 0.5; cap fund-$f
  for k in j j j PageDown PageUp; do tmux send-keys -t $S "$k"; sleep 0.08; done
done
type "NVDA FA"; tmux send-keys -t $S Enter; sleep 0.3
for k in ']' ']' p j j j '[' p; do tmux send-keys -t $S "$k"; sleep 0.1; done; sleep 0.3; cap fa-keys
tmux resize-window -t $S -x 80 -y 24; sleep 0.4; cap fa-80x24
tmux send-keys -t $S Tab; sleep 0.3; cap des-80x24
tmux resize-window -t $S -x 300 -y 80; sleep 0.4; cap des-300x80
type "AAPL EE"; tmux send-keys -t $S Enter; sleep 0.4; tmux send-keys -t $S Tab; sleep 0.3; cap anr-aapl
tmux resize-window -t $S -x 200 -y 50; sleep 0.3
tmux send-keys -t $S Escape; sleep 0.3; cap back-again
# expression charts: ratio, spread with a range, bad input, resize, range keys, back to a ticker
type "GP NVDA/AVGO"; tmux send-keys -t $S Enter; sleep 0.4; cap gp-ratio
for k in 1 2 3 4 5; do tmux send-keys -t $S $k; sleep 0.1; done; sleep 0.2; cap gp-ratio-ranges
type "NVDA-AVGO 6M"; tmux send-keys -t $S Enter; sleep 0.4; cap gp-spread-6m
type "GP 2*3"; tmux send-keys -t $S Enter; sleep 0.3; cap gp-no-ticker
type "GP NVDA/"; tmux send-keys -t $S Enter; sleep 0.3; cap gp-bad
tmux resize-window -t $S -x 80 -y 24; sleep 0.4; cap gp-spread-80x24
tmux resize-window -t $S -x 200 -y 50; sleep 0.3
type "NVDA/AVGO DES"; tmux send-keys -t $S Enter; sleep 0.3; cap gp-des-refused
type "NVDA"; tmux send-keys -t $S Enter; sleep 0.3; cap back-to-nvda
# Launchpad: open, move, view keys in a tile, retarget, add/close, save/load, resize, back
type "LP"; tmux send-keys -t $S Enter; sleep 0.5; cap lp-default
tmux send-keys -t $S C-Right; sleep 0.2; tmux send-keys -t $S c; sleep 0.3; cap lp-skew-compare
tmux send-keys -t $S Tab; sleep 0.3; cap lp-tab-omon
type "AAPL"; tmux send-keys -t $S Enter; sleep 0.4; cap lp-aapl
type "HIVG"; tmux send-keys -t $S Enter; sleep 0.4; cap lp-hivg
type "LP ADD NVDA DES"; tmux send-keys -t $S Enter; sleep 0.3; cap lp-add-full
tmux send-keys -t $S C-Down; sleep 0.2; type "LP CLOSE"; tmux send-keys -t $S Enter; sleep 0.3; cap lp-closed
type "LP ADD NVDA FA"; tmux send-keys -t $S Enter; sleep 0.4; cap lp-added-fa
for k in ']' p j j; do tmux send-keys -t $S "$k"; sleep 0.1; done; sleep 0.2; cap lp-fa-keys
type "LP SAVE mm"; tmux send-keys -t $S Enter; sleep 0.3; cap lp-saved
type "LP"; tmux send-keys -t $S Enter; sleep 0.4; cap lp-reload-default
type "LP mm"; tmux send-keys -t $S Enter; sleep 0.4; cap lp-load-mm
type "LP LIST"; tmux send-keys -t $S Enter; sleep 0.3; cap lp-list
tmux resize-window -t $S -x 80 -y 24; sleep 0.4; cap lp-80x24
tmux resize-window -t $S -x 300 -y 80; sleep 0.4; cap lp-300x80
tmux resize-window -t $S -x 200 -y 50; sleep 0.3
for k in C-Left C-Up C-Right C-Down j k '[' ']'; do tmux send-keys -t $S "$k"; sleep 0.05; done
type "NVDA GP"; tmux send-keys -t $S Enter; sleep 0.4; cap lp-left-for-gp
type "LP"; tmux send-keys -t $S Enter; sleep 0.4; tmux send-keys -t $S Escape; sleep 0.3; cap lp-esc
# phase 4 screens
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
type "NVDA FWD"; tmux send-keys -t $S Enter; sleep 0.4; cap fwd
for k in j j j j j j PageDown ']' ']' '[' Home; do tmux send-keys -t $S "$k"; sleep 0.05; done; sleep 0.2; cap fwd-keys
tmux resize-window -t $S -x 80 -y 24; sleep 0.3; cap fwd-80x24
tmux resize-window -t $S -x 300 -y 80; sleep 0.3; cap fwd-300x80
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
tmux send-keys -t $S Tab; sleep 0.3; cap fwd-tab-omon
tmux send-keys -t $S Escape; sleep 0.2
type "NVDA OVDV"; tmux send-keys -t $S Enter; sleep 0.4; cap ovdv
for k in j j j j j j j j j j j j j j j j k m; do tmux send-keys -t $S "$k"; sleep 0.04; done; sleep 0.2; cap ovdv-keys-moneyness
tmux resize-window -t $S -x 80 -y 24; sleep 0.3; cap ovdv-80x24
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
type "NVDA EM"; tmux send-keys -t $S Enter; sleep 0.4; cap em
tmux send-keys -t $S j; tmux send-keys -t $S j; tmux send-keys -t $S Enter; sleep 0.4; cap em-opened-third
tmux resize-window -t $S -x 200 -y 50; sleep 0.3; cap em-200x50
tmux resize-window -t $S -x 80 -y 24; sleep 0.3; cap em-80x24
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
tmux send-keys -t $S Escape; sleep 0.2
tmux send-keys -t $S Escape; sleep 0.2
type "NVDA OSA"; tmux send-keys -t $S Enter; sleep 0.4; cap osa
tmux send-keys -t $S t; sleep 0.1; tmux send-keys -t $S t; sleep 0.2; cap osa-expiry-horizon
tmux send-keys -t $S e; tmux send-keys -t $S C-u; type "+1 185C, -1 200C, -50 S"; sleep 0.2; cap osa-typing
tmux send-keys -t $S Enter; sleep 0.3; cap osa-applied
tmux send-keys -t $S e; tmux send-keys -t $S C-u; type "+1 bogus"; tmux send-keys -t $S Enter; sleep 0.3; cap osa-bad
tmux resize-window -t $S -x 70 -y 20; sleep 0.3; cap osa-70x20
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
tmux send-keys -t $S Escape; sleep 0.2
type "ETF"; tmux send-keys -t $S Enter; sleep 0.4; cap etf
for i in $(seq 1 30); do tmux send-keys -t $S j; sleep 0.03; done; sleep 0.2; cap etf-bottom
tmux resize-window -t $S -x 200 -y 50; sleep 0.3; cap etf-200x50
tmux resize-window -t $S -x 80 -y 24; sleep 0.3; cap etf-80x24
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
type "QQQ ETF"; tmux send-keys -t $S Enter; sleep 0.4; cap etf-qqq
tmux send-keys -t $S Escape; sleep 0.2
type "ADR"; tmux send-keys -t $S Enter; sleep 0.4; cap adr
for i in $(seq 1 25); do tmux send-keys -t $S j; sleep 0.03; done; sleep 0.2; cap adr-bottom
tmux resize-window -t $S -x 200 -y 50; sleep 0.3; cap adr-200x50
tmux resize-window -t $S -x 80 -y 24; sleep 0.3; cap adr-80x24
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
tmux send-keys -t $S Escape; sleep 0.2
type "FVD"; tmux send-keys -t $S Enter; sleep 0.4; cap fvd
for k in j j j j k; do tmux send-keys -t $S $k; sleep 0.04; done; sleep 0.2; cap fvd-keys
tmux resize-window -t $S -x 200 -y 50; sleep 0.3; cap fvd-200x50
tmux resize-window -t $S -x 60 -y 20; sleep 0.3; cap fvd-60x20
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
tmux send-keys -t $S Escape; sleep 0.2
type "ALRT NVDA > 150"; tmux send-keys -t $S Enter; sleep 0.4; cap alrt
type "ALRT NVDA IV30 > 45"; tmux send-keys -t $S Enter; sleep 0.3
for k in j k j; do tmux send-keys -t $S $k; sleep 0.05; done; sleep 0.2; cap alrt-keys
tmux resize-window -t $S -x 80 -y 24; sleep 0.3; cap alrt-80x24
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
tmux send-keys -t $S BSpace; sleep 0.3; cap alrt-deleted
tmux send-keys -t $S Escape; sleep 0.2
type "ECO"; tmux send-keys -t $S Enter; sleep 0.4; cap eco-modal
tmux send-keys -t $S Escape; sleep 0.2
tmux resize-window -t $S -x 200 -y 50; sleep 0.3; cap eco-panel-200x50
tmux resize-window -t $S -x 120 -y 35; sleep 0.2
for i in $(seq 1 30); do tmux send-keys -t $S j; sleep 0.05; tmux send-keys -t $S k; sleep 0.05; done
tmux send-keys -t $S C-q; sleep 0.3
tmux kill-session -t $S 2>/dev/null
echo "captures in $OUT"
