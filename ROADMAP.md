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
- [ ] `HIVG`: implied vs 20/60-day realised vol
- [ ] `DES`: real fundamentals
- [ ] `FA`: income, balance sheet, cash flow (annual/quarterly)
- [ ] `EE` / `ANR`: estimates, analyst ratings, price targets

## Phase 3: market screens
- [ ] `EQS`: screener over S&P 500 + ASX 200 (P/E, market cap, % change, sector)
- [ ] `MOST`: most active, top gainers and losers
- [ ] `GC`: US Treasury curve (FRED), today vs 1M vs 1Y ago
- [ ] `WIRP`-lite: Fed odds from ZQ futures, only as precise as the data allows

## Known issues
- tmux `send-keys` bursts (every key in under 1ms) can very occasionally drop a key while a search
  result lands; the tmux proofs type at 25ms/key. Not seen at human typing speed.
- Option IVs on weekends use Friday's quotes with time to expiry measured from now, so short-dated IVs
  read slightly high until Monday's open.
