#!/usr/bin/env bash
# Real-pty check of the moomoo sync on PNL, against `desk-rs fake-opend` (a stand-in OpenD with a
# demo account: US options and stock, a mini option, ASX, HK, futures and a simulated account), in a
# throwaway HOME so your config.toml and snapshots are never touched.
# Checks: the chip, the synced legs (orange numbers, saved with source = "moomoo"), the manual leg
# left alone, the skipped list (wide and 80x24), PNL SYNC's flash, PNL RM refusing a synced leg,
# "offline" when OpenD is gone, a silent OpenD not freezing the keys, and the ? boxes for the labels.
# Usage: ./tmux_moomoo.sh [binary]  -> shots/tmux/moomoo-*.txt (+ .png), PASS/FAIL lines
set -u
cd "$(dirname "$0")"
BIN=$PWD/${1:-rust/target/release/desk-rs}
OUT=shots/tmux; mkdir -p $OUT
S=deskmoomoo
PORT=${PORT:-21111}
H=$(mktemp -d)
mkdir -p "$H/.config/desk"
cat > "$H/.config/desk/config.toml" <<EOF
watchlist = ["NVDA", "SPY", "AAPL"]
moomoo = "127.0.0.1:$PORT"

[[book]]
ticker = "AAPL"
kind = "S"
qty = 5
EOF
nice -n 19 "$BIN" fake-opend $PORT > "$H/fake.log" 2>&1 &
FAKE=$!
SILENT=
cleanup() { kill $FAKE 2>/dev/null; [ -n "$SILENT" ] && kill $SILENT 2>/dev/null; tmux kill-session -t $S 2>/dev/null; rm -rf "$H"; }
trap cleanup EXIT
sleep 0.5
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 -e COLORTERM=truecolor -e HOME="$H" "exec nice -n 19 $BIN --perf $H/perf.log"
sleep "${WAIT:-3}"
fails=0
PY=.venv/bin/python; [ -x $PY ] || PY=$HOME/Work/desk/.venv/bin/python   # a worktree has no venv
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cmd() { typ $(echo "$1" | sed 's/./& /g; s/  / Space /g'); tmux send-keys -t $S Enter; }
cap() {
    tmux capture-pane -p -t $S > "$OUT/moomoo-$1.txt"
    tmux capture-pane -p -e -N -t $S > "$OUT/moomoo-$1.ans"
    [ -n "${2:-}" ] && $PY rust/tools/ansi2png.py "$OUT/moomoo-$1.ans" "$OUT/moomoo-$1.png" "$2" >/dev/null 2>&1
}
ok() { echo "PASS $1"; }
no() { echo "FAIL $1"; fails=$((fails+1)); }
has() { if tmux capture-pane -p -t $S | grep -qF -- "$1"; then ok "$2"; else no "$2 (no '$1')"; fi; }
hasnt() { if tmux capture-pane -p -t $S | grep -qF -- "$1"; then no "$2 ('$1' on screen)"; else ok "$2"; fi; }
pos() { tmux capture-pane -p -t $S | python3 -c '
import re, sys
lab = sys.argv[1]
for n, l in enumerate(sys.stdin, 1):
    m = re.search(r"(?:^|(?<=[\s─-▟●◆•·▸]))" + re.escape(lab) + r"(?=$|[\s─-▟●◆•·▸])", l)
    if m:
        print(m.start() + 1, n); sys.exit()
' "$1"; }
hover() { # label
    local p; p=$(pos "$1"); [ -z "$p" ] && { no "hover '$1': not on screen"; return; }
    set -- "$1" $p
    tmux send-keys -t $S -l $'\e'"[<35;$2;$3M"; sleep 0.5
    if tmux capture-pane -p -t $S | grep -qF -- "╭─ $1 "; then ok "? box for '$1'"; else no "? box for '$1'"; fi
    tmux send-keys -t $S -l $'\e'"[<35;1;1M"; sleep 0.3
}

cmd "PNL"; sleep "${NET:-8}"
cap 200x50 200x50
has " moomoo 4 legs" "chip: moomoo with the 4 synced legs"
has "BOOK 5 legs" "book = 1 manual + 4 synced"
has "skipped" "skipped list shown"
for c in AU.BHP HK.00700 US.ESmain US.AAPL7; do has "$c" "skipped: $c"; done
has "ASX market" "skipped reason: ASX"
has "mini" "skipped reason: mini option"
hasnt "TSLA" "the simulated account's TSLA is not read"
n=$(grep -c 'source = "moomoo"' "$H/.config/desk/config.toml")
[ "$n" = 4 ] && ok "config.toml: 4 legs saved with source = moomoo" || no "config.toml has $n synced legs"
grep -A3 'ticker = "AAPL"' "$H/.config/desk/config.toml" | grep -q 'source' && no "manual AAPL leg got a source" || ok "manual AAPL leg untouched"
# synced leg numbers are moomoo orange (ff7a3d), the manual one is not
tmux capture-pane -p -e -t $S | grep -q $'38;2;255;122;61m 2 ' && ok "synced leg numbers in orange" || echo "INFO no orange number visible (legs may be unpriced off-hours)"
hover "moomoo"
hover "skipped"
grep -c 'got proto' "$H/fake.log" | xargs -I{} echo "INFO fake OpenD got {} messages"
bad=$(grep 'got proto' "$H/fake.log" | grep -vE 'got proto (1001|1004|2001|2102)$' | head -3)
[ -z "$bad" ] && ok "only read-only proto ids reached OpenD" || no "other proto ids sent: $bad"

# PNL SYNC flashes the outcome; PNL RM refuses a synced leg
cmd "PNL SYNC"; sleep 1.5
has "moomoo: 4 legs from 3 accounts" "PNL SYNC flash"
cap 200x50-sync
cmd "PNL RM 2"; sleep 0.5
has "synced from moomoo" "PNL RM refuses a synced leg"

# narrow window: one skipped line under the legs
tmux resize-window -t $S -x 80 -y 24; sleep 1; cap 80x24 80x24
has " skipped" "80x24: skipped line"
tmux resize-window -t $S -x 200 -y 50; sleep 1

# OpenD gone: quiet offline chip, the synced legs stay
kill $FAKE; sleep 0.3
cmd "PNL SYNC"; sleep 1.5
has " moomoo offline" "offline chip"
has "BOOK 5 legs" "legs kept while offline"
cap 200x50-offline 200x50

# a silent OpenD (accepts, never answers, like one nobody logged in): the keys keep working
python3 -c '
import socket, sys, time
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", int(sys.argv[1]))); s.listen()
c = []
while True:
    c.append(s.accept()); time.sleep(0.1)
' $PORT &
SILENT=$!
sleep 0.3
cmd "PNL SYNC"; sleep 0.3
t0=$(date +%s%N)
tmux send-keys -t $S '?'; sleep 0.4
has "╭─ " "keys work while OpenD is silent (? opened a box)"
tmux send-keys -t $S Escape
echo "INFO ? answered within $(( ($(date +%s%N) - t0) / 1000000 )) ms"
sleep 6
has " moomoo not logged in" "silent OpenD -> 'not logged in' after the timeout"
cap 200x50-silent 200x50
echo "fails=$fails"
exit $fails
