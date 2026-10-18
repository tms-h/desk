#!/usr/bin/env bash
# Real-pty check for alerts: add price / expression / IV30 rules, list, select, delete, a bad rule,
# resize, esc. Throwaway HOME (config.toml untouched) and DESK_NOTIFY_LOG instead of real toasts.
# Usage: ./tmux_alrt.sh [--demo]
set -u
cd "$(dirname "$0")"
OUT=shots/tmux${TAG:+/$TAG}; mkdir -p $OUT
S=deskal
H=$(mktemp -d); mkdir -p $H/.config/desk
[ -f ~/.config/desk/config.toml ] && grep -v "^\s*$" ~/.config/desk/config.toml >/dev/null && cp ~/.config/desk/config.toml $H/.config/desk/
LOG=$H/notify.log; : > $LOG
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
txt() { local i; for ((i = 0; i < ${#1}; i++)); do tmux send-keys -t $S -l "${1:i:1}"; sleep 0.03; done; sleep 0.1; tmux send-keys -t $S Enter; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 "cd $PWD && HOME=$H DESK_NOTIFY_LOG=$LOG exec .venv/bin/python -m desk $*"
sleep "${WAIT:-10}"
NV=$(tmux capture-pane -p -t $S | grep -m1 -oE "NVDA +[0-9][0-9.,]*" | awk '{print $2}' | tr -d ,)
echo "NVDA last on screen: $NV"
txt "ALRT NVDA > $NV"; sleep 1; cap a01-add-first-opens-list
tmux send-keys -t $S Escape; sleep 0.5
txt "ALRT NVDA < $NV"; sleep 0.5
txt "ALRT ${RATIO:-NVDA/AMD < 0.4}"; sleep 0.5
txt "ALRT ${SPREAD:-2*XLK-QQQ <= -350}"; sleep 0.5
txt "ALRT NVDA IV30 > 45"; sleep "${NET:-20}"; cap a02-five-rules
if [[ "$*" == *--demo* ]]; then  # simulated ticks: rules on both sides of SPX, one of them crosses
  SP=$(tmux capture-pane -p -t $S | grep -m1 -A1 " SPX " | tail -1 | awk "{print \$1}" | tr -d ,)
  [ -z "$SP" ] && SP=6412
  txt "ALRT SPX > $SP"; sleep 0.5; txt "ALRT SPX < $SP"; sleep 0.5
fi
txt "ALRT NVDA"; sleep 0.5; cap a03-bad-rule
typ j j; sleep 1; cap a04-select-ratio-chart
typ j j; sleep 2; cap a05-select-iv30
grep -A4 "\[\[alert\]\]" $H/.config/desk/config.toml | head -40 > $OUT/a06-config-alerts.txt
tmux send-keys -t $S Delete; sleep 0.5; cap a07-delete-key
txt "ALRT DEL 1"; sleep 0.5; cap a08-alrt-del-1
sleep "${FIRE:-30}"; cap a09-after-wait
cp $LOG $OUT/a09-notify-log.txt
tmux resize-window -t $S -x 120 -y 35; sleep 1.5; cap a10-resize-120x35
tmux send-keys -t $S Escape; sleep 0.8; cap a11-esc-dashboard
txt "ALRT"; sleep 0.8; cap a12-alrt-reopens
tmux kill-session -t $S
rm -rf "$H"
