#!/usr/bin/env bash
# Real-pty check for PNL (daily greek P&L attribution) in a detached tmux: the sample book (or yours)
# at 200x50, 120x35 and 80x24; ←→/h l move the day, j k the leg, a click on a day label and on a leg
# row, the wheel, ? explain, resize, per-key frame times.
# Usage: ./tmux_pnl.sh [binary] [--demo]  -> shots/tmux/pnl-*.txt (+ .ans/.png), PASS/FAIL lines
set -u
cd "$(dirname "$0")"
BIN=${1:-rust/target/release/desk-rs}
MODE=${2:-}
OUT=shots/tmux; mkdir -p $OUT
S=deskpnl
PERF=$OUT/pnl-perf.log
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 -e COLORTERM=truecolor "exec $PWD/$BIN $MODE --perf $PWD/$PERF"
sleep "${WAIT:-3}"
fails=0
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cmd() { typ $(echo "$1" | sed 's/./& /g; s/  / Space /g'); tmux send-keys -t $S Enter; }
cap() {
    tmux capture-pane -p -t $S > "$OUT/pnl-$1.txt"
    tmux capture-pane -p -e -N -t $S > "$OUT/pnl-$1.ans"
    [ -n "${2:-}" ] && "${DESK_PY:-$HOME/Work/desk/.venv/bin/python}" rust/tools/ansi2png.py "$OUT/pnl-$1.ans" "$OUT/pnl-$1.png" "$2" >/dev/null
}
has() { if tmux capture-pane -p -t $S | grep -qF -- "$1"; then echo "PASS $2"; else echo "FAIL $2 (no '$1')"; fails=$((fails+1)); fi; }
# the selected day label: text on the accent background, on the chart rows
sel_day() { tmux capture-pane -p -e -t $S | sed -n '3,46p' | grep -o $'48;2;242;165;65m[^\e]*' | grep -v PNL | head -1 | sed 's/.*m//'; }
# the card's selected leg: the row on the selection background
sel_leg() { tmux capture-pane -p -e -t $S | grep $'48;2;27;33;48m' | sed 's/\x1b\[[0-9;:]*m//g' | grep -oE "[A-Z]{2,}( [0-9]{2}[A-Z]{3}[0-9]{2} [0-9.]+[CP])?" | head -1; }
pos() { tmux capture-pane -p -t $S | python3 -c '
import sys
t = sys.argv[1]
for n, l in enumerate(sys.stdin, 1):
    i = l.find(t)
    if i >= 0:
        print(len(l[:i]) + 1, n); sys.exit()
' "$1"; }
sgr() { tmux send-keys -t $S -l $'\e'"[<$1;$2;$3M"; [ "$1" -lt 64 ] && tmux send-keys -t $S -l $'\e'"[<$1;$2;$3m"; sleep 0.35; }

cmd "PNL"; sleep "${NET:-6}"
cap 200x50 200x50
has "Δ delta" "card shows the delta row"
has "ε resid" "card shows the residual row"
# closed days on the chart's label row, and legs in the book (a real book may have one of each)
closed=$(tmux capture-pane -p -t $S | grep -E "^\s*│?\s+[0-9]+ [A-Z][a-z]{2}" | head -1 | grep -oE "[0-9]+ [A-Z][a-z]{2}" | wc -l)
legs=$(tmux capture-pane -p -t $S | grep -oE "(BOOK|SAMPLE) [0-9]+ leg" | head -1 | grep -oE "[0-9]+")
echo "INFO $closed closed days on screen, ${legs:-?} legs"
if [ "$closed" -gt 0 ]; then has "Σ " "card shows the period sum"; fi
a=$(sel_day)
[ "$a" = "live" ] && echo "PASS the live column is selected first" || echo "INFO first selection '$a'"
tmux send-keys -t $S h; sleep 0.3; b=$(sel_day)
if [ "$closed" -gt 0 ]; then
    [ "$a" != "$b" ] && echo "PASS h moves the day ($a -> $b)" || { echo "FAIL h moves ($a)"; fails=$((fails+1)); }
    tmux send-keys -t $S Right; sleep 0.3; c=$(sel_day)
    [ "$a" = "$c" ] && echo "PASS → moves back" || { echo "FAIL → back ($a vs $c)"; fails=$((fails+1)); }
else
    tmux send-keys -t $S l; sleep 0.3; c=$(sel_day)
    [ "$a" = "$b" ] && [ "$a" = "$c" ] && echo "PASS one day: h and l keep '$a'" || { echo "FAIL one day: h/l changed '$a' -> '$b' / '$c'"; fails=$((fails+1)); }
fi
l0=$(sel_leg); tmux send-keys -t $S j; sleep 0.3; l1=$(sel_leg)
if [ "${legs:-2}" -gt 1 ]; then
    [ "$l0" != "$l1" ] && echo "PASS j moves the leg ($l0 -> $l1)" || { echo "FAIL j leg ($l0)"; fails=$((fails+1)); }
else
    [ "$l0" = "$l1" ] && echo "PASS one leg: j keeps '$l0'" || { echo "FAIL one leg: j changed '$l0' -> '$l1'"; fails=$((fails+1)); }
fi
cap 200x50-leg2 200x50
# mouse: click a day label to the left (or, with one day, the only one), then a leg row
if [ "$closed" -gt 0 ]; then
    lab=$(tmux capture-pane -p -t $S | grep -E "^\s*│?\s+[0-9]+ [A-Z][a-z]{2}" | head -1 | grep -oE "[0-9]+ [A-Z][a-z]{2}" | head -1)
    p=$(pos "$lab")
    if [ -n "$p" ]; then set -- $p; sgr 0 $1 $2; d=$(sel_day); [ "$d" = "$lab" ] && echo "PASS click selects $lab" || { echo "FAIL click $lab (selected '$d')"; fails=$((fails+1)); }; fi
else
    p=$(tmux capture-pane -p -t $S | sed -n '3,46p' | python3 -c '
import sys
for n, l in enumerate(sys.stdin, 3):
    i = l.find("live")
    if i >= 0 and "→" not in l:
        print(len(l[:i]) + 1, n); sys.exit()
')
    if [ -n "$p" ]; then set -- $p; sgr 0 $1 $2; d=$(sel_day); [ "$d" = "$a" ] && echo "PASS one day: a click keeps '$a'" || { echo "FAIL one day: click changed '$a' -> '$d'"; fails=$((fails+1)); }; fi
fi
p=$(pos "SPY "); if [ -n "$p" ]; then set -- $p; sgr 0 $1 $2; l=$(sel_leg); [ "${l%% *}" = "SPY" ] && echo "PASS click picks the SPY leg" || { echo "FAIL click leg ($l)"; fails=$((fails+1)); }; fi
p=$(pos "Δ delta"); set -- $p; sgr 65 $1 $2; echo "INFO wheel down -> $(sel_leg)"
tmux send-keys -t $S '?'; sleep 0.4; cap 200x50-explain 200x50; has "╭─ " "? opens a box"
for i in 1 2 3 4 5 6 7 8; do tmux send-keys -t $S Right; sleep 0.25; done; cap 200x50-explain2 200x50
tmux send-keys -t $S Escape; sleep 0.3
tmux resize-window -t $S -x 120 -y 35; sleep 1; cap 120x35 120x35; has "P&L" "120x35 card"
tmux resize-window -t $S -x 80 -y 24; sleep 1; cap 80x24 80x24; has "P&L" "80x24 card"
tmux send-keys -t $S h; sleep 0.3; cap 80x24-h 80x24
tmux resize-window -t $S -x 200 -y 50; sleep 1
# key timing: 20 day moves and 20 leg moves on PNL, then 20 j/k on OVDV for comparison
n0=$(wc -l < $PERF)
for i in 1 2 3 4 5; do for k in h h l l j k j k; do tmux send-keys -t $S $k; sleep 0.15; done; done
n1=$(wc -l < $PERF)
tmux send-keys -t $S Escape; sleep 0.3
cmd "NVDA OVDV"; sleep "${NET:-6}"
n2=$(wc -l < $PERF)
for i in 1 2 3 4 5; do for k in j j k k; do tmux send-keys -t $S $k; sleep 0.15; done; done
n3=$(wc -l < $PERF)
tmux send-keys -t $S Escape; sleep 0.3
tmux kill-session -t $S
python3 - "$PERF" $n0 $n1 $n2 $n3 <<'PY'
import sys, statistics
L = open(sys.argv[1]).read().splitlines()
a, b, c, d = map(int, sys.argv[2:])
for name, part in (("PNL h/l/j/k", L[a:b]), ("OVDV j/k", L[c:d])):
    us = [int(l.split()[-1]) for l in part if l.startswith("event")]
    if us:
        print(f"INFO {name}: n={len(us)} median={statistics.median(us)/1000:.2f}ms max={max(us)/1000:.2f}ms")
PY
echo "fails=$fails"
exit $fails
