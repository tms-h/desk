#!/usr/bin/env bash
# Real-pty check for the phase 4 relative-value screens: FWD, EM, ETF, ADR FVD, OVDV, OSA:
# commands, keys, three window sizes, esc back. Text captures land in shots/tmux/v*.txt.
set -u
cd "$(dirname "$0")"
OUT=shots/tmux; mkdir -p $OUT
S=deskrv
BIN="$PWD/bin/desk"
typ() { for k in "$@"; do tmux send-keys -t $S "$k"; sleep 0.025; done; }
cmd() { typ $(echo "$1" | sed 's/./& /g; s/  / Space /g'); tmux send-keys -t $S Enter; }
cap() { tmux capture-pane -p -t $S > "$OUT/$1.txt"; echo "== $1"; }
tmux kill-session -t $S 2>/dev/null
tmux new -d -s $S -c "$HOME" -x 120 -y 35 "exec $BIN $*"
sleep "${WAIT:-10}"
cmd "NVDA FWD"; sleep "${NET:-12}"; cap v01-fwd-120x35
tmux send-keys -t $S ']'; sleep "${NET:-8}"; cap v02-fwd-next-expiry
tmux send-keys -t $S j j j; sleep 0.5; cap v03-fwd-scroll
tmux resize-window -t $S -x 200 -y 50; sleep 1; cap v04-fwd-200x50
tmux resize-window -t $S -x 90 -y 28; sleep 1; cap v05-fwd-90x28
tmux resize-window -t $S -x 200 -y 50; sleep 0.5
cmd "EM"; sleep "${NET2:-25}"; cap v06-em-200x50
tmux send-keys -t $S j; sleep 0.5; cap v07-em-calendar-j
tmux resize-window -t $S -x 120 -y 35; sleep 1; cap v08-em-120x35
cmd "ETF"; sleep "${NET2:-25}"; cap v09-etf-120x35
tmux send-keys -t $S j j j j j j; sleep "${NET:-8}"; cap v10-etf-jjjjjj
tmux resize-window -t $S -x 200 -y 50; sleep 1; cap v11-etf-200x50
cmd "ADR"; sleep "${NET2:-25}"; cap v12-adr-200x50
tmux send-keys -t $S j j; sleep 0.5; cap v13-adr-jj
tmux resize-window -t $S -x 90 -y 28; sleep 1; cap v14-adr-90x28
tmux resize-window -t $S -x 120 -y 35; sleep 1; cap v15-adr-120x35
cmd "FVD"; sleep "${NET2:-25}"; cap v16-fvd-120x35
cmd "NVDA OVDV"; sleep "${NET2:-25}"; cap v17-ovdv-120x35
tmux send-keys -t $S m; sleep 0.5; cap v18-ovdv-moneyness
tmux resize-window -t $S -x 200 -y 50; sleep 1
cmd "NVDA OSA"; sleep "${NET:-12}"; cap v19-osa-200x50
tmux send-keys -t $S t; sleep 0.5; cap v19b-osa-horizon-t
tmux send-keys -t $S e; sleep 0.2; tmux send-keys -t $S C-u; tmux send-keys -t $S -l -- "-1 185P, +100 S"; tmux send-keys -t $S Enter
sleep "${NET:-8}"; cap v19c-osa-typed-position
tmux resize-window -t $S -x 90 -y 28; sleep 1; cap v19d-osa-90x28
tmux send-keys -t $S Escape; sleep 0.8; cap v20-esc-back-dashboard
tmux send-keys -t $S j; sleep 0.5; cap v21-dashboard-keys-work
tmux kill-session -t $S
