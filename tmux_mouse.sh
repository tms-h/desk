#!/usr/bin/env bash
# Mouse check in a detached tmux (never touches the desktop): SGR clicks and wheels written into the
# pane, targets found by text in the capture, at 200x50, 120x35 and 90x28 and after resizes.
# Usage: ./tmux_mouse.sh [binary]   -> captures in shots/tmux/mouse-*.txt, PASS/FAIL lines on stdout
set -u
cd "$(dirname "$0")"
BIN=${1:-rust/target/release/desk-rs}
OUT=shots/tmux; mkdir -p $OUT
S=deskmouse
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 "exec $PWD/$BIN --demo"
sleep 1.2
fails=0
cap() { tmux capture-pane -p -t $S > "$OUT/mouse-$1.txt"; }
# pos TEXT [nth] -> "col row" (1-based) of its first character
pos() { tmux capture-pane -p -t $S | python3 -c '
import sys
t, nth = sys.argv[1], int(sys.argv[2])
for n, l in enumerate(sys.stdin, 1):
    i = l.find(t)
    while i >= 0:
        nth -= 1
        if nth == 0:
            print(i + 1, n); sys.exit()
        i = l.find(t, i + 1)
' "$1" "${2:-1}"; }
sgr() { tmux send-keys -t $S -l $'\e'"[<$1;$2;$3M"; [ "$1" -lt 64 ] && tmux send-keys -t $S -l $'\e'"[<$1;$2;$3m"; sleep 0.35; }
click() { local p; p=$(pos "$1" "${2:-1}"); [ -z "$p" ] && { echo "FAIL no '$1' on screen"; fails=$((fails+1)); return; }; set -- $p; sgr 0 $1 $2; }
wheel() { local b=$2 p; p=$(pos "$1"); [ -z "$p" ] && { echo "FAIL no '$1' to wheel on"; fails=$((fails+1)); return; }; set -- $p; sgr $b $1 $2; }   # wheel TEXT 64|65
has() { if tmux capture-pane -p -t $S | grep -qF -- "$1"; then echo "PASS $2"; else echo "FAIL $2 (no '$1')"; fails=$((fails+1)); fi; }

for size in 200x50 120x35 90x28; do
    tmux resize-window -t $S -x ${size%x*} -y ${size#*x}; sleep 0.6
    tmux send-keys -t $S Escape; sleep 0.3
    if [ $size = 90x28 ]; then
        click " TSLA "; has "TSLA GP" "$size click TSLA in the watch strip"
        wheel " TSLA " 65; has "AVGO GP" "$size wheel down moves to AVGO"
    else
        click "META  "; has "META GP" "$size click META row"
        click "META  "; has "META GP" "$size click again = enter (stays on META)"
        wheel "META  " 65; has "TSLA GP" "$size wheel down moves to TSLA"
        wheel "TSLA  " 64; has "META GP" "$size wheel up moves back"
    fi
    click " 6M "; has "  6M" "$size click 6M chip"
    click " 1D "; has "  1D" "$size click 1D chip"
    cap "$size-dashboard"
done

tmux resize-window -t $S -x 120 -y 35; sleep 0.6
click "N   ["; has "NEWS · " "120x35 click N tab"; cap 120x35-news-tab
click "GP " 1; has " GP " "120x35 click GP tab"
tmux send-keys -t $S Escape; sleep 0.2
click "WATCH"; sleep 0.1
tmux send-keys -t $S '?'; sleep 0.4
has "shift+drag selects" "help has the mouse line"; cap help
sgr 0 2 2; has "type a command" "click outside the modal closes it"
tmux send-keys -t $S C-p; sleep 0.4
tmux send-keys -t $S -l "tsla"; sleep 0.4
click "TSLA N"; click "TSLA N"; has "NEWS · TSLA" "palette: click a row, click again runs it"
tmux send-keys -t $S Escape; sleep 0.3

# resize burst, then click by the new geometry
for w in 130 150 170 190 200; do tmux resize-window -t $S -x $w -y 50; sleep 0.05; done
sleep 0.6
click "AAPL "; has "AAPL GP" "after resize burst to 200x50: click AAPL"
tmux resize-window -t $S -x 90 -y 28; sleep 0.6
click " MSFT "; has "MSFT GP" "after resize to 90x28: click MSFT"
tmux resize-window -t $S -x 120 -y 35; sleep 0.6

# OMON: click a strike row moves the cursor, click an expiry date switches expiry
tmux send-keys -t $S -l "NVDA OMON"; tmux send-keys -t $S Enter; sleep 1
cap omon-before
has "  185             mid" "OMON opens on the ATM strike (185) in the card"
click "180" 1; cap omon-click-strike
has "  180             mid" "OMON click the 180 row selects it"
wheel "180" 65; cap omon-wheel
has "  185             mid" "OMON wheel down moves one strike"
dte() { tmux capture-pane -p -t $S | sed -n 2p | grep -oE '[0-9]+d *$'; }
d0=$(dte); click "13 Nov"; d1=$(dte); cap omon-click-expiry
if [ -n "$d1" ] && [ "$d0" != "$d1" ]; then echo "PASS OMON click an expiry date switches expiry ($d0 -> $d1)"; else echo "FAIL OMON expiry click ($d0 -> $d1)"; fails=$((fails+1)); fi
click "esc back" 2; has "WATCHLIST" "footer 'esc back' click returns to the dashboard"

tmux kill-session -t $S
echo "fails=$fails"
[ $fails -eq 0 ]
