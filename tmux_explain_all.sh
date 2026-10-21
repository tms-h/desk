#!/usr/bin/env bash
# Real-pty check of label explanations on every screen: SGR mouse motion hovers one label per screen
# at 200x50 and 80x24 (box "╭─ LABEL" must open), then ? + → from the keyboard on one screen.
# Usage: ./tmux_explain_all.sh [binary]  -> shots/tmux/e-*.txt (+ .png at 200x50), PASS/FAIL/SKIP
set -u
cd "$(dirname "$0")"
BIN=${1:-rust/target/release/desk-rs}
OUT=shots/tmux; mkdir -p $OUT
S=deskexplainall
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 200 -y 50 -e COLORTERM=truecolor "exec nice -n 19 $PWD/$BIN"
sleep "${WAIT:-3}"
fails=0
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; }
PY=.venv/bin/python; [ -x $PY ] || PY=$HOME/Work/desk/.venv/bin/python   # a worktree has no venv
png() { tmux capture-pane -p -e -N -t $S > "$OUT/$1.ans"; $PY rust/tools/ansi2png.py "$OUT/$1.ans" "$OUT/$1.png" "$2" >/dev/null 2>&1; }
pos() { tmux capture-pane -p -t $S | python3 -c '
import re, sys
lab = sys.argv[1]
for n, l in enumerate(sys.stdin, 1):
    m = re.search(r"(?:^|(?<=[\s─-▟●◆•·▸]))" + re.escape(lab) + r"(?=$|[\s─-▟●◆•·▸])", l)
    if m:
        print(m.start() + 1, n); sys.exit()
' "$1"; }
move() { tmux send-keys -t $S -l $'\e'"[<35;$1;$2M"; sleep 0.5; }
typ() { for ((i=0;i<${#1};i++)); do c="${1:i:1}"; [[ $c == " " ]] && c=Space; tmux send-keys -t $S "$c"; sleep 0.03; done; }
check() { # name label size
    local p; p=$(pos "$2")
    if [ -z "$p" ]; then echo "SKIP $3 $1: '$2' not on screen"; cap e-$1-$3-nolabel; return; fi
    set -- $1 "$2" $3 $p; move $4 $5; cap e-$1-$3
    if grep -qF -- "╭─ $2 " "$OUT/e-$1-$3.txt"; then echo "PASS $3 $1 hover '$2'"; else echo "FAIL $3 $1 hover '$2'"; fails=$((fails+1)); fi
    # the box covers neither its label's row nor a selected (▸) row
    local cov; cov=$(python3 - "$OUT/e-$1-$3.txt" "$2" $5 <<'PY'
import sys
rows = open(sys.argv[1]).read().split("\n"); lab = sys.argv[2]; lrow = int(sys.argv[3])
top = next((i for i, l in enumerate(rows) if "╭─ " + lab + " " in l), None)
if top is None: sys.exit()
x = rows[top].index("╭─ " + lab + " ")
bot = next((i for i in range(top + 1, len(rows)) if len(rows[i]) > x and rows[i][x] == "╰"), top)
sel = [i + 1 for i, l in enumerate(rows) if "▸" in l and not (top <= i <= bot and "▸" in l[x:])]
bad = [r for r in [lrow] + sel if top + 1 <= r <= bot + 1]
print(" ".join(map(str, bad)))
PY
)
    if [ -n "$cov" ]; then echo "FAIL $3 $1 box covers row(s) $cov"; fails=$((fails+1)); fi
    [ $3 = 200x50 ] && png e-$1-$3 200x50
    move 1 1
}
screen() { # name command label [label80]   (ONLY="cone ovdv" runs just those)
    [ -n "${ONLY:-}" ] && [[ " $ONLY " != *" $1 "* ]] && return
    tmux resize-window -t $S -x 200 -y 50; sleep 0.3
    tmux send-keys -t $S Escape; sleep 0.3; tmux send-keys -t $S Escape; sleep 0.3
    if [ -n "$2" ]; then typ "$2"; tmux send-keys -t $S Enter; sleep "${NET:-9}"; fi
    check $1 "$3" 200x50
    tmux resize-window -t $S -x 80 -y 24; sleep 0.8
    check $1 "${4:-$3}" 80x24
}
screen dash  ""          "CHG"       "LAST"
screen skew  "NVDA SKEW" "RR"        "ATM IV"
screen skewp "NVDA SKEW" "25Δp"      "ATM"
screen omon  "NVDA OMON" "BID"       "VOL"
screen ovdv  "NVDA OVDV" "RR25"      "ATM"
screen cone  "NVDA CONE" "IV pct"    "IV−med"
screen conew "NVDA CONE" "RV now"    "window"
screen conel "NVDA CONE" "25–75%"    "RV med"
screen osa   "NVDA OSA"  "\$Δ"
screen fwd   "NVDA FWD"  "F*"
screen em    "NVDA EM"   "IMPLIED"   "event-only"
screen hivg  "NVDA HIVG" "IV−RV"     "RV20"
screen etf   "ETF"       "NAV"
screen adr   "ADR"       "PREM bp"
screen fvd   "FVD"       "RICH/CHEAP pt" "IMPL r"
screen gc    "GC"        "par curve"
screen wirp  "WIRP"      "EFFR"
screen eqs   "EQS"       "P/E"
screen most  "MOST"      "ACTIVE"
screen des   "NVDA DES"  "EV/EBITDA"
screen fa    "NVDA FA"   "YoY"
screen ee    "NVDA EE"   "EPS est"
screen anr   "NVDA ANR"  "PT mean"   "RATINGS"
screen pnl   "PNL"       "ν vega"    "P&L"
screen pnlleg "PNL"      "mark"      "ε"
# CONE card: each worked line adds up with "=" for the selected expiry
if [ -z "${ONLY:-}" ] || [[ " $ONLY " == *" cone "* ]]; then
    tmux resize-window -t $S -x 200 -y 50; sleep 0.3
    tmux send-keys -t $S Escape; sleep 0.3; typ "NVDA CONE"; tmux send-keys -t $S Enter; sleep "${NET:-9}"
    for lab in "IV pct" "IV−med" "RV now" "window" "IV exE"; do
        p=$(pos "$lab"); [ -z "$p" ] && { echo "SKIP worked '$lab' not on screen"; continue; }
        set -- $p; move $1 $2
        if tmux capture-pane -p -t $S | grep -A6 -F "╭─ $lab " | grep -q " = "; then echo "PASS CONE worked '$lab'"; else echo "FAIL CONE worked '$lab'"; fails=$((fails+1)); fi
        move 1 1
    done
fi
# PNL card: each worked line adds up with "=" for the selected day and leg (sample book when yours is empty)
if [ -z "${ONLY:-}" ] || [[ " $ONLY " == *" pnl "* ]]; then
    tmux resize-window -t $S -x 200 -y 50; sleep 0.3
    tmux send-keys -t $S Escape; sleep 0.3; typ "PNL"; tmux send-keys -t $S Enter; sleep "${NET:-9}"
    for lab in "P&L" "Δ delta" "Γ gamma" "Θ theta" "ν vega" "ε resid" "net" "Δ" "Γ" "Θ" "ν" "ε" "S" "IV" "mark" "days"; do
        p=$(pos "$lab"); [ -z "$p" ] && { echo "SKIP PNL worked '$lab' not on screen"; continue; }
        set -- $p; move $1 $2
        if tmux capture-pane -p -t $S | grep -A6 -F "╭─ $lab " | grep -q " = "; then echo "PASS PNL worked '$lab'"; else echo "FAIL PNL worked '$lab'"; fails=$((fails+1)); fi
        move 1 1
    done
fi
[ -n "${ONLY:-}" ] && [[ " $ONLY " != *" ovdv "* ]] && { tmux kill-session -t $S; echo "fails=$fails"; exit $fails; }
# keyboard: ? opens the first label, → the next, esc closes (OVDV)
tmux resize-window -t $S -x 200 -y 50; sleep 0.3
tmux send-keys -t $S Escape; sleep 0.3; typ "NVDA OVDV"; tmux send-keys -t $S Enter; sleep "${NET:-9}"
tmux send-keys -t $S '?'; sleep 0.4; cap e-key-ovdv-q
if grep -q "╭─ " "$OUT/e-key-ovdv-q.txt"; then echo "PASS ? opens a box"; else echo "FAIL ? opens a box"; fails=$((fails+1)); fi
tmux send-keys -t $S Right; sleep 0.4; cap e-key-ovdv-right; png e-key-ovdv-right 200x50
a=$(grep -o "╭─ [^─]*" "$OUT/e-key-ovdv-q.txt" | head -1); b=$(grep -o "╭─ [^─]*" "$OUT/e-key-ovdv-right.txt" | head -1)
if [ -n "$b" ] && [ "$a" != "$b" ]; then echo "PASS → moves to the next label ($a→$b)"; else echo "FAIL → moves ($a / $b)"; fails=$((fails+1)); fi
tmux send-keys -t $S Escape; sleep 0.4
if tmux capture-pane -p -t $S | grep -q "╭─ "; then echo "FAIL esc closes"; fails=$((fails+1)); else echo "PASS esc closes"; fi
tmux send-keys -t $S F1; sleep 0.4; if tmux capture-pane -p -t $S | grep -qF "HELP · keys"; then echo "PASS F1 help on OVDV"; else echo "FAIL F1 help"; fails=$((fails+1)); fi
tmux kill-session -t $S
echo "fails=$fails"
