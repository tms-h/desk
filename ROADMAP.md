# desk roadmap

Research screens, Bloomberg-style. Each opens from the command bar or ctrl+p (`NVDA OMON`), esc goes back.

## Done before
- [x] Dashboard: indices strip, watchlist, chart, news, portfolio, command bar, help, palette
- [x] Live data: yfinance quotes/history/info, RSS + Google News, Binance BTC websocket, `--demo`
- [x] Any-symbol search (Yahoo search), ADD/RM watchlist persisted to config.toml

## Phase 1: options
- [x] `OMON`: options chain, calls | strike | puts, ATM highlighted, bid/ask/last/IV/Δ/Γ/OI/vol, expiry tabs `[ ]`
- [x] `SKEW`: IV smile for one expiry (strike or moneyness) + ATM IV term structure, junk strikes dropped and counted
- [x] `desk record`: daily ATM IV, 25Δ risk reversal and term structure per watchlist ticker into ~/.local/share/desk/iv.sqlite, systemd user timer (weekdays after the US close)

## Phase 2: single-name research
- [x] `HIVG`: 1y of RV20/RV60 from daily closes, IV30 ATM from the recorder (dots, `IV hist Nd`) plus a live
      snapshot, RV by window (10d..252d) against the IV marker
- [x] `DES`: real fundamentals (valuation, margins as bars, balance, 52w range, short %, business)
- [x] `FA`: income, balance sheet, cash flow (`[ ]`), annual/quarterly (`p`), trend bars, YoY arrows, derived margins
- [x] `EE` / `ANR`: estimate ranges vs year ago, 90d revisions, surprise bars; rating mix over 4 months,
      price target range vs price, recent actions with PT changes (tab swaps)
- Maths in `desk/analytics.py` (pure), vectors in `tests/vectors_{hivg,fa,ee_anr}.json` (`python -m tests.vectors_phase2`)

## Phase 3: market screens
- [ ] `EQS`: screener over S&P 500 + ASX 200 (P/E, market cap, % change, sector)
- [ ] `MOST`: most active, top gainers and losers
- [ ] `GC`: US Treasury curve (FRED), today vs 1M vs 1Y ago
- [ ] `WIRP`-lite: Fed odds from ZQ futures, only as precise as the data allows

## Known issues
- HIVG implied history only grows from the day `desk record` started (2026-10-16); before that the chart
  shows realised vol only. Yahoo has no free historical option IV.
- Yahoo fundamentals are about 4 annual / 5 quarterly periods; older periods come back mostly empty and are dropped.
- tmux `send-keys` bursts (every key in under 1ms) can very occasionally drop a key while a search
  result lands; the tmux proofs type at 25ms/key. Not seen at human typing speed.
- Option IVs on weekends use Friday's quotes with time to expiry measured from now, so short-dated IVs
  read slightly high until Monday's open.
