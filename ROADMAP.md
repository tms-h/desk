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

## Bloomberg core (prototypes for the Rust port)
- [x] `LP` Launchpad: 2-4 tiled views (any research function, any ticker), ctrl+arrows move focus, typing
      retargets the focused tile (`AMD`, `SKEW`, `AMD SKEW`), `LP SAVE name` / `LP name` / `LP DEL name` /
      `LP ADD NVDA HIVG` / `LP CLOSE`, layouts in config.toml `[layouts]`. Default: NVDA OMON, NVDA SKEW, SPY ETF,
      WIRP (ETF and WIRP fill in when phase 3/4 merge). Logic in `desk/layout.py`, vectors `tests/vectors_lp.json`
- [x] Expression charts: `GP NVDA/AMD`, `GP SPY-IVV`, `GP 2*XLK-QQQ`, z-score chip (desk/expr.py, tests/vectors_expr.json). Spreads show no % move. A one-letter ticker after a hyphen joins it (BRK-B), so write `T - V` with spaces.
- [x] Alerts: `ALRT NVDA > 220`, `ALRT NVDA/AMD < 0.4`, `ALRT NVDA IV30 > 45`, notify-send once per crossing (desk/alerts.py, rules in config.toml `[[alert]]`, tests/vectors_alrt.json). IV30 rules fetch ATM 30d IV every 5 min.
- [x] ECO calendar: real ForexFactory weekly feed (desk/eco.py, tests/vectors_eco.json), local time, impact = dot colour, panel shows medium/high, ECO modal shows all; cached on disk, "stale"/"no data" in the panel title. The feed has no actuals, so ACT stays "—" until one appears.

## Phase 3: market screens
- [x] `EQS`: screener over S&P 500 + ASX 200 (P/E, market cap, % change, sector)
- [x] `MOST`: most active, top gainers and losers
- [x] `GC`: US Treasury curve (FRED), today vs 1M vs 1Y ago
- [x] `WIRP`-lite: Fed odds from ZQ futures, only as precise as the data allows

## Phase 4: relative value, arbitrage and pricing
Pure maths in `desk/rv/maths.py` (formulas in docstrings), golden vectors in `tests/vectors_*.json` for the Rust port.
- [x] `FWD`: implied forward from put-call parity per strike, bid/ask band around F*, parity breaks (American early-exercise ones split out), implied spot, carry vs textbook forward, residual map across expiries
- [x] `EM`: earnings implied move (ATM straddle on the first post-print expiry), event-only move from the variance split against the pre-print expiry, last 8 close-to-close reactions vs ±event move, realised/implied ratio, watchlist earnings calendar (⏎ opens a name)
- [x] `ETF`: premium/discount to NAV by group (equity, sector, credit, intl, ASX), funds with an async NAV strike flagged ⧗, top-holdings basket vs fund, iNAV proxy while the US trades. Yahoo has no NAV history
- [x] `ADR`: 19 ADR/home pairs (Asia, India, Europe, UK, ASX): parity = home × ratio × FX, premium bp, z vs 60 days, 1y range, premium history chart, hours since the home close
- [x] `FVD`: ES/NQ/RTY/YM vs cash on the same minute bar, fair value S·e^{(r−q)t} (bill to continuous, q from the ETF yield), rich/cheap in pts and bp, implied financing vs the bill with a 5-session chart
- [x] `OVDV`: vol surface heatmap from OTM-only IVs, 10Δp…ATM…10Δc or K/S (m) × expiry, ATM/RR25/FLY25 per expiry, earnings expiry marked ᴱ when EM has run
- [x] `CONE`: are options rich or cheap at each expiry? ATM IV per expiry (OVDV's 2–400 day expiries) over a
      realised-vol cone from 2y of daily closes: min/25/median/75/max of rolling RV with window = days to
      expiry × 252/365 trading days, x at √dte, shaded bands, IV term line (● / ◆ past earnings, red above the
      75th percentile, green below the 25th), × RV now, wings clipped ▲▼. Card: IV, IV exE (EM's event
      variance taken out), RV percentiles, RV now, IV pct, IV − median. ←→ h l / click / wheel pick the
      expiry; Rust only (maths in desk/rv/maths.py, vectors tests/vectors_cone.json); `./tmux_cone.sh`
- [x] `PNL`: daily P&L attribution for a saved book of option and stock legs. One stacked bar per session
      (Δ delta, Γ gamma, Θ theta, ν vega, ε residual in fixed colours, gains up and losses down) with a
      green/red net bar beside it; the last column is the latest snapshot against live marks. Card: the day's
      P&L and parts with bars, every leg (P&L Δ Γ Θ ν ε in $), and the selected leg's S/IV/mark moves and
      start-of-period greeks in position units, each written with just enough decimals that greek × move =
      its column. Book in config.toml `[[book]]`: `PNL ADD NVDA 20NOV26 215C +2` (same contract adds up),
      `PNL ADD NVDA +100` (shares), `PNL RM 2` / `PNL RM NVDA 20NOV26 215C`. Snapshots (mark, spot, IV,
      per-share greeks, qty) go in iv.sqlite table `pnl`, written by `desk record` after the close (a
      quoted mark replaces the day's row, a last-trade one only fills a gap) and once when a leg is first
      seen, so a new leg has a "today" at once. Empty book (or `--demo`): a SAMPLE book run through the same
      code. Cross terms (vanna ΔS·ΔIV, volga ΔIV²) stay in the residual: on ordinary days they are a few
      dollars, under the bid/ask noise in the marks; only a crash day (spot −7%, IV +12) makes vanna
      bar-sized, and the residual bar shows it then. ←→ h l day, ↑↓ j k leg, click a bar/date/leg, wheel;
      `?` explains every label with worked lines that add up. Maths in desk/pnl.py, vectors
      tests/vectors_pnl.json (`python -m tests.vectors_pnl`); `./tmux_pnl.sh`
- [x] `OSA`: scenario P&L grid (spot x vol), P&L curve now vs horizon, and net greeks for a typed position (`e` edit, `t` horizon); BS with each leg's own IV

## Known issues
- HIVG implied history only grows from the day `desk record` started (2026-10-16); before that the chart
  shows realised vol only. Yahoo has no free historical option IV.
- Yahoo fundamentals are about 4 annual / 5 quarterly periods; older periods come back mostly empty and are dropped.
- tmux `send-keys` bursts (every key in under 1ms) can very occasionally drop a key while a search
  result lands; the tmux proofs type at 25ms/key. Not seen at human typing speed.
- Option IVs on weekends use Friday's quotes with time to expiry measured from now, so short-dated IVs
  read slightly high until Monday's open.
