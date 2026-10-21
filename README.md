# desk

A Bloomberg-style market terminal for your terminal. Keyboard-first and dense, built on free data.

![desk](shots/live-200x50.png)

## What it does

- **Dashboard:** a market strip, a watchlist with sparklines, a price chart, news filtered to the selected ticker, and a portfolio panel with P&L.
- **Bloomberg-style commands:** `NVDA GP 6M`, `SPX N`, `TOP`, `WEI`, `DES`, plus a fuzzy search over every Yahoo symbol (`ctrl+p`).
- **Options:** `OMON` is a chain with IV and greeks. `SKEW` shows the IV smile and term structure. A daily IV recorder builds history for `HIVG`.
- **P&L by greek:** `PNL` splits each day's P&L on your option and stock legs into delta, gamma, theta, vega and an unexplained rest. Add legs with `PNL ADD NVDA 20NOV26 215C +2`.
- **Layout:** works at any terminal size, from 80x24 up.

See [ROADMAP.md](ROADMAP.md) for what's in progress.

## Data

All data is free. Stocks and options come from Yahoo Finance via `yfinance`, about 15 minutes delayed. Crypto is live from the Binance websocket. News comes from RSS and Google News. Nothing here is trading advice, and the delayed data isn't fit to trade off.

## Run

```sh
python -m venv .venv && .venv/bin/pip install -r requirements.txt
.venv/bin/python -m desk          # live
.venv/bin/python -m desk --demo   # fake data, no network
```

Your watchlist and portfolio go in `~/.config/desk/config.toml`:

```toml
watchlist = ["NVDA", "AAPL", "BHP.AX"]

[[portfolio]]
ticker = "NVDA"
qty = 10
avg = 150.0
```

Option and stock legs for `PNL` go in the same file (`PNL ADD` / `PNL RM` write them for you):

```toml
[[book]]
ticker = "NVDA"
kind = "C"
strike = 215
expiry = "2026-11-20"
qty = 2
```

Press `?` in the app to see every key and command.
