#!/usr/bin/env bash
# Real-pty check for CONE (vol cone) in a detached tmux: live NVDA at 200x50, 120x35 and 80x24,
# ←→/h l move the expiry, mouse click on a date label and wheel, resize, per-key frame times.
# Usage: ./tmux_cone.sh [binary] [--demo]  -> shots/tmux/cone-*.txt (+ .ans/.png), PASS/FAIL lines
set -u
cd "$(dirname "$0")"
BIN=${1:-rust/target/release/desk-rs}
MODE=${2:-}
OUT=shots/tmux; mkdir -p $OUT
S=deskcone
PERF=$OUT/cone-perf.log
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 -e COLORTERM=truecolor "exec $PWD/$BIN $MODE --perf $PWD/$PERF"
sleep "${WAIT:-3}"
fails=0
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cmd() { typ $(echo "$1" | sed 's/./& /g; s/  / Space /g'); tmux send-keys -t $S Enter; }
cap() {
    tmux capture-pane -p -t $S > "$OUT/cone-$1.txt"
    tmux capture-pane -p -e -N -t $S > "$OUT/cone-$1.ans"
    [ -n "${2:-}" ] && "$HOME/Work/desk/.venv/bin/python" rust/tools/ansi2png.py "$OUT/cone-$1.ans" "$OUT/cone-$1.png" "$2" >/dev/null
}
has() { if tmux capture-pane -p -t $S | grep -qF -- "$1"; then echo "PASS $2"; else echo "FAIL $2 (no '$1')"; fails=$((fails+1)); fi; }
# the amber (selected) date label: text on the accent background
sel_date() { tmux capture-pane -p -e -t $S | sed -n '4,44p' | grep -o $'48;2;242;165;65m[^\e]*' | grep -v CONE | head -1 | sed 's/.*m//'; }
pos() { tmux capture-pane -p -t $S | python3 -c '
import sys
t = sys.argv[1]
for n, l in enumerate(sys.stdin, 1):
    i = l.find(t)
    if i >= 0:
        print(len(l[:i]) + 1, n); sys.exit()
' "$1"; }
sgr() { tmux send-keys -t $S -l $'\e'"[<$1;$2;$3M"; [ "$1" -lt 64 ] && tmux send-keys -t $S -l $'\e'"[<$1;$2;$3m"; sleep 0.35; }

cmd "NVDA CONE"; sleep "${NET:-14}"
cap 200x50 200x50
has "RV med" "card shows RV med"
has "IV pct" "card shows IV pct"
has "min–max" "legend"
a=$(sel_date)
tmux send-keys -t $S l; sleep 0.3; b=$(sel_date)
[ "$a" != "$b" ] && echo "PASS l moves the expiry ($a -> $b)" || { echo "FAIL l moves ($a)"; fails=$((fails+1)); }
tmux send-keys -t $S Left; sleep 0.3; c=$(sel_date)
[ "$a" = "$c" ] && echo "PASS ← moves back" || { echo "FAIL ← back ($a vs $c)"; fails=$((fails+1)); }
tmux send-keys -t $S Right Right; sleep 0.3; cap 200x50-right2 200x50
# mouse: click the last date label shown on the label row
lab=$(tmux capture-pane -p -t $S | grep -E "^\s*│?\s+[0-9]+ [A-Z][a-z]{2}" | tail -1 | grep -oE "[0-9]+ [A-Z][a-z]{2}" | tail -1)
p=$(pos "$lab")
if [ -n "$p" ]; then set -- $p; sgr 0 $1 $2; d=$(sel_date); [ "$(echo $d)" = "$lab" ] && echo "PASS click selects $lab" || { echo "FAIL click $lab (selected '$d')"; fails=$((fails+1)); }; fi
p=$(pos "RV med"); set -- $p; sgr 64 40 20; e=$(sel_date); echo "INFO wheel up -> $e"
tmux send-keys -t $S '?'; sleep 0.4; cap 200x50-explain 200x50; has "╭─ " "? opens a box"
tmux send-keys -t $S Escape; sleep 0.3
tmux resize-window -t $S -x 120 -y 35; sleep 1; cap 120x35 120x35; has "IV pct" "120x35 card"
tmux resize-window -t $S -x 80 -y 24; sleep 1; cap 80x24 80x24; has "IV pct" "80x24 card"
tmux send-keys -t $S l; sleep 0.3; cap 80x24-l 80x24
tmux resize-window -t $S -x 200 -y 50; sleep 1
# key timing: 20 expiry moves on CONE, then 20 on OVDV (the same chains) for comparison
n0=$(wc -l < $PERF)
for i in 1 2 3 4 5; do for k in l l h h; do tmux send-keys -t $S $k; sleep 0.15; done; done
n1=$(wc -l < $PERF)
tmux send-keys -t $S Tab; sleep 0.8; has "OVDV" "tab goes to OVDV"
n2=$(wc -l < $PERF)
for i in 1 2 3 4 5; do for k in j j k k; do tmux send-keys -t $S $k; sleep 0.15; done; done
n3=$(wc -l < $PERF)
tmux send-keys -t $S Escape; sleep 0.3
tmux kill-session -t $S
python3 - "$PERF" $n0 $n1 $n2 $n3 <<'PY'
import sys, statistics
L = open(sys.argv[1]).read().splitlines()
a, b, c, d = map(int, sys.argv[2:])
for name, part in (("CONE h/l", L[a:b]), ("OVDV j/k", L[c:d])):
    us = [int(l.split()[-1]) for l in part if l.startswith("event")]
    if us:
        print(f"INFO {name}: n={len(us)} median={statistics.median(us)/1000:.2f}ms max={max(us)/1000:.2f}ms")
PY
echo "fails=$fails"
exit $fails
