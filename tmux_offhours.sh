#!/usr/bin/env bash
# Options out of US hours (Yahoo zeroes bid/ask/OI): OMON/SKEW must still show IVs, labelled with
# where they came from. Live data, detached tmux (never the desktop), 200x50 and 90x28.
# Usage: ./tmux_offhours.sh [binary]   -> captures in shots/tmux/offhours-*.txt, PASS/FAIL on stdout
set -u
cd "$(dirname "$0")"
BIN=${1:-rust/target/release/desk-rs}
OUT=shots/tmux; mkdir -p $OUT
S=deskoffhours
fails=0
screen() { tmux capture-pane -p -t $S; }
waitfor() {
    local t0=$(date +%s%3N) lim=$(( ${2:-12} * 1000 ))
    while ! screen | grep -qF -- "$1"; do
        (( $(date +%s%3N) - t0 > lim )) && { echo "FAIL waited for '$1'" >&2; return 1; }
        sleep 0.05
    done
}
has() { if screen | grep -qF -- "$1"; then echo "PASS $2"; else echo "FAIL $2 (no '$1')"; fails=$((fails+1)); fi; }
hasnt() { if screen | grep -qF -- "$1"; then echo "FAIL $2 ('$1' on screen)"; fails=$((fails+1)); else echo "PASS $2"; fi; }
run() { tmux send-keys -t $S Escape; sleep 0.15; tmux send-keys -t $S /; sleep 0.05; tmux send-keys -t $S -l "$1"; sleep 0.1; tmux send-keys -t $S Enter; }

tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 "exec $PWD/$BIN"
waitfor "quotes 0m ago" 20
for size in 200x50 90x28; do
    tmux resize-window -t $S -x ${size%x*} -y ${size#*x}; sleep 0.5
    for q in "NVDA OMON" "EWJ OMON" "SPX OMON" "NVDA SKEW" "BHP US SKEW" "EWJ SKEW"; do
        run "$q"; sleep 6
        f=$OUT/offhours-$size-${q// /-}.txt
        screen > $f
        # a delta beside a blank IV is junk (Yahoo's zeroed IV); real tiny deltas next to an IV are fine
        if screen | grep -qE '[^0-9.]\.[0-9]{2}[ ━╸╺]*·|·[ ━╸╺]*\.[0-9]{2}'; then echo "FAIL $size $q delta without IV"; fails=$((fails+1)); else echo "PASS $size $q no delta without IV"; fi
        if screen | grep -qE "lasts [A-Z0-9]|quotes [A-Z0-9][a-z0-9 ]+(ET|close)"; then echo "PASS $size $q says where its prices come from"; else echo "FAIL $size $q no label"; fails=$((fails+1)); fi
    done
    # an expiry with no smile says why and when it fixes itself, never a bare dead plot
    run "EWJ SKEW"; sleep 6; for i in $(seq 12); do tmux send-keys -t $S "]"; sleep 0.2; done; sleep 4
    screen > $OUT/offhours-$size-EWJ-SKEW-far.txt
    if screen | grep -qE "ATM IV [0-9]|· live quotes|too few clean strikes$"; then echo "PASS $size EWJ SKEW far expiry: smile or a reason"; else echo "FAIL $size EWJ SKEW far expiry"; fails=$((fails+1)); fi
done
tmux kill-session -t $S
echo "fails=$fails"
exit $(( fails > 0 ))
