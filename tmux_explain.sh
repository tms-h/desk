#!/usr/bin/env bash
# Real-pty check of OMON card explanations: SGR mouse motion written into the pane hovers a card
# label (box opens), moving off closes it, `?` + ←→ does the same from the keyboard. 80x24 and 200x50.
# Usage: ./tmux_explain.sh [binary]  -> shots/tmux/x*.txt/.ans/.png, PASS/FAIL lines on stdout
set -u
cd "$(dirname "$0")"
BIN=${1:-rust/target/release/desk-rs}
OUT=shots/tmux; mkdir -p $OUT
S=deskexplain
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 120 -y 35 -e COLORTERM=truecolor "exec nice -n 19 $PWD/$BIN"
sleep "${WAIT:-3}"
fails=0
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; tmux capture-pane -p -e -N -t $S > "$OUT/$1.ans"
        .venv/bin/python rust/tools/ansi2png.py "$OUT/$1.ans" "$OUT/$1.png" "$(tmux display -p -t $S '#{window_width}x#{window_height}')" >/dev/null 2>&1; }
# pos REGEX -> "col row" (1-based) of the regex's first group
pos() { tmux capture-pane -p -t $S | python3 -c '
import re, sys
for n, l in enumerate(sys.stdin, 1):
    m = re.search(sys.argv[1], l)
    if m:
        print(m.start(1) + 1, n); sys.exit()
' "$1"; }
move() { tmux send-keys -t $S -l $'\e'"[<35;$1;$2M"; sleep 0.4; }
hover() { local p; p=$(pos "$1"); [ -z "$p" ] && { echo "FAIL no /$1/ on screen"; fails=$((fails+1)); return; }; set -- $p; move $1 $2; }
has() { if tmux capture-pane -p -t $S | grep -qF -- "$1"; then echo "PASS $2"; else echo "FAIL $2 (no '$1')"; fails=$((fails+1)); fi; }
hasnt() { if tmux capture-pane -p -t $S | grep -qF -- "$1"; then echo "FAIL $2 (still '$1')"; fails=$((fails+1)); else echo "PASS $2"; fi; }
for k in N V D A Space O M O N Enter; do tmux send-keys -t $S $k; sleep 0.04; done; sleep "${NET:-12}"
for size in 80x24 200x50; do
    tmux resize-window -t $S -x ${size%x*} -y ${size#*x}; sleep 1
    if [ $size = 80x24 ]; then lab='(Δ)\s+Γ'; else lab='^.*│.*\s(Δ)\s+[+-]\d'; fi
    hover "$lab"; cap x-$size-hover-delta
    has "per contract)" "$size hover Δ opens the box"
    move 2 2; cap x-$size-moved-off
    hasnt "per contract)" "$size moving off closes it"
    if [ $size = 80x24 ]; then lab='(b/e)'; else lab='^.*│.*\s(Θ /day)\s'; fi
    hover "$lab"; cap x-$size-hover-theta; move 2 2
    tmux send-keys -t $S '?'; sleep 0.4; cap x-$size-key-explain
    has "per contract" "$size ? opens the first field"
    tmux send-keys -t $S Right; sleep 0.3; tmux send-keys -t $S Right; sleep 0.3; cap x-$size-key-right2
    tmux send-keys -t $S Escape; sleep 0.3
    hasnt "per contract" "$size esc closes it"
    has "OMON" "$size esc stayed on OMON"
done
# an ITM call borrows the put's IV: the IV box says so
for k in k k k k k k; do tmux send-keys -t $S $k; sleep 0.05; done; sleep 0.4
hover '^.*│.*\s(IV)\s+\d'; cap x-200x50-hover-iv-itm
has "the more reliable quote" "200x50 borrowed IV is explained"
move 2 2
# F1 = help on every screen; ? stays explain in OMON and help elsewhere
tmux send-keys -t $S F1; sleep 0.4; cap x-200x50-f1-omon; has "HELP · keys and commands" "F1 opens help in OMON"
tmux send-keys -t $S F1; sleep 0.3; hasnt "HELP · keys and commands" "F1 again closes it"
tmux send-keys -t $S Escape; sleep 0.4; tmux send-keys -t $S '?'; sleep 0.4; has "╭─ " "? explains on the dashboard"; tmux send-keys -t $S Escape; sleep 0.3
tmux send-keys -t $S Escape; sleep 0.3; tmux send-keys -t $S F1; sleep 0.4; has "HELP · keys and commands" "F1 is help on the dashboard"
tmux send-keys -t $S Escape; sleep 0.3
tmux kill-session -t $S
echo "fails=$fails"
