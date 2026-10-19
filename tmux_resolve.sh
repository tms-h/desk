#!/usr/bin/env bash
# Symbol resolution and freshness chips, live data, in a detached tmux (never the desktop).
# SKHYNIX / 005930 / NIK / 005930 KS / 7203 JT / a US ticker / BTC / an index, at 200x50, 120x35, 90x28.
# Usage: ./tmux_resolve.sh [binary]   -> captures in shots/tmux/resolve-*.txt, PASS/FAIL lines on stdout
set -u
cd "$(dirname "$0")"
BIN=${1:-rust/target/release/desk-rs}
OUT=shots/tmux; mkdir -p $OUT
S=deskresolve
fails=0
screen() { tmux capture-pane -p -t $S; }
# waitfor TEXT [secs] -> ms until TEXT is on screen, or FAIL
waitfor() {
    local t0=$(date +%s%3N) lim=$(( ${2:-12} * 1000 ))
    while ! screen | grep -qF -- "$1"; do
        (( $(date +%s%3N) - t0 > lim )) && { echo "FAIL waited for '$1'" >&2; return 1; }
        sleep 0.05
    done
    echo $(( $(date +%s%3N) - t0 ))
}
has() { if screen | grep -qF -- "$1"; then echo "PASS $2"; else echo "FAIL $2 (no '$1')"; fails=$((fails+1)); fi; }
hasnt() { if screen | grep -qF -- "$1"; then echo "FAIL $2 ('$1' on screen)"; fails=$((fails+1)); else echo "PASS $2"; fi; }
# "/" opens the command line (a digit alone would pick a chart range)
run() { tmux send-keys -t $S Escape; sleep 0.15; tmux send-keys -t $S /; sleep 0.05; tmux send-keys -t $S -l "$1"; sleep 0.1; tmux send-keys -t $S Enter; }

tmux kill-session -t $S 2>/dev/null
: > $OUT/resolve-waits.txt
exec 2>>$OUT/resolve-waits.txt
tmux new -d -s $S -x 200 -y 50 "exec $PWD/$BIN"
waitfor "quotes 0m ago" 20 >/dev/null
for size in 200x50 120x35 90x28; do
    tmux resize-window -t $S -x ${size%x*} -y ${size#*x}; sleep 0.5
    run "SKHYNIX GP"; ms=$(waitfor "000660 GP" 15) && echo "PASS $size SKHYNIX -> 000660 GP in ${ms}ms"
    has "000660 KS" "$size header says KS, not US Equity"
    hasnt "SKHYNIX US" "$size no SKHYNIX US"
    waitfor "KRX " 8 >/dev/null && has "KRX " "$size KRX freshness chip"
    screen > $OUT/resolve-$size-skhynix.txt
    run "005930 GP"; ms=$(waitfor "005930 GP" 15) && echo "PASS $size 005930 -> 005930 GP in ${ms}ms"
    has "Samsung" "$size Samsung named"
    run "NIK GP"; ms=$(waitfor "no symbol NIK" 15) && echo "PASS $size NIK flashes in ${ms}ms"
    has "005930 GP" "$size NIK stays on the current security"
    hasnt "HTTP 404" "$size no 404 anywhere"
    screen > $OUT/resolve-$size-nik.txt
    run "7203 JT"; ms=$(waitfor "7203 GP" 15) && echo "PASS $size 7203 JT in ${ms}ms"
    has "TSE" "$size Tokyo chip"
    run "BHP AU"; waitfor "BHP AU" 15 >/dev/null && has "ASX" "$size BHP AU is the ASX line"
    run "SPX"; waitfor "SPX GP" 8 >/dev/null && has "Index" "$size SPX index"
    screen > $OUT/resolve-$size-spx.txt
    run "BTC"; waitfor "BTC GP" 8 >/dev/null && has " live " "$size BTC says live"
    screen > $OUT/resolve-$size-btc.txt
done
tmux resize-window -t $S -x 200 -y 50; sleep 0.5
run "005930 KS"; waitfor "005930 GP" 10 >/dev/null; sleep 2
tmux capture-pane -p -e -N -t $S > $OUT/resolve-005930KS.ans; screen > $OUT/resolve-005930KS.txt
run "NVDA OMON"; waitfor "OMON" 10 >/dev/null; sleep 4; screen > $OUT/resolve-omon.txt
has "ET " "OMON head carries the NVDA freshness chip"
tmux kill-session -t $S
w=$(grep -c . $OUT/resolve-waits.txt || true); fails=$((fails + ${w:-0}))
cat $OUT/resolve-waits.txt
echo "fails=$fails"
exit $fails
