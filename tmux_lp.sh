#!/usr/bin/env bash
# Real-pty check for the Launchpad: tiles, ctrl+arrows, view keys pass through, retarget by typing,
# LP SAVE / LP <name> / LP ADD / LP CLOSE, resize, esc back. Runs with a throwaway HOME so saved
# layouts never touch the real ~/.config/desk/config.toml.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=desklp
H=$(mktemp -d); mkdir -p $H/.config/desk
[ -f ~/.config/desk/config.toml ] && cp ~/.config/desk/config.toml $H/.config/desk/
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -x 200 -y 50 "cd $PWD && HOME=$H exec .venv/bin/python -m desk $*"
sleep "${WAIT:-10}"
typ L P Enter; sleep "${NET:-20}"; cap l01-lp-default-200x50
tmux send-keys -t $S j j; sleep 0.5; cap l02-omon-cursor-keys
tmux send-keys -t $S ']'; sleep "${NET2:-6}"; cap l03-omon-expiry-key
tmux send-keys -t $S C-Right; sleep 0.5; cap l04-ctrl-right-skew
tmux send-keys -t $S m; sleep 0.5; cap l05-skew-m-key
tmux send-keys -t $S C-Down; sleep 0.5; cap l06-ctrl-down
typ A M D Space O M O N Enter; sleep "${NET:-20}"; cap l07-retarget-amd-omon
tmux send-keys -t $S C-Left; sleep 0.5; typ H I V G Enter; sleep "${NET:-20}"; cap l08-retarget-func-hivg
typ L P Space S A V E Space M M Enter; sleep 1; cap l09-lp-save
grep -A2 "\[layouts\]" $H/.config/desk/config.toml > $OUT/l09-config-layouts.txt
typ L P Space C L O S E Enter; sleep 2; cap l10-lp-close
tmux resize-window -t $S -x 120 -y 35; sleep 1.5; cap l11-resize-120x35
typ L P Space M M Enter; sleep "${NET:-20}"; cap l12-lp-load-mm
tmux send-keys -t $S Escape; sleep 0.8; cap l13-esc-dashboard
tmux send-keys -t $S j; sleep 0.5; cap l14-dashboard-keys
tmux kill-session -t $S
rm -rf "$H"
