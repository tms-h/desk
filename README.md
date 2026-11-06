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

## moomoo positions (read-only)

`PNL` can fill the book from your moomoo account. desk reads your positions from **OpenD**, moomoo's own gateway program, running on this machine. desk can't trade: its client only has five read-only messages (connect, keep-alive, list accounts, list positions, read funds). No unlock, order, modify or cancel message exists in desk, and a test fails if any other message is ever sent. desk never sees your password: you type it into OpenD yourself.

- **One source of holdings:** the dashboard Portfolio panel, `PNL` and the finance page all read the moomoo account. The panel shows every holding (ASX and HK too) with moomoo's cost price and an A$ total, and its title chip says `moomoo 11:52am`. When moomoo is off, offline or not logged in, the panel and the finance page fall back to config.toml `[[portfolio]]` and say `sample: moomoo offline`.
- **When it syncs:** when PNL opens (at most once a minute), on `PNL SYNC`, and in `desk record` before the daily snapshot. `desk-rs moomoo` prints what a sync would give and changes nothing.
- **What goes in the book:** US stocks and options from real accounts. Simulated accounts are never read. Synced legs are saved in `[[book]]` with `source = "moomoo"`, and each sync replaces all of them. Legs you added with `PNL ADD` are never touched. `PNL ADD` and `PNL RM` refuse to change a synced leg; change the position in moomoo instead.
- **Skipped:** anything desk can't price from Yahoo is listed under *skipped* in the PNL card, with the reason. That covers HK, ASX, futures, mini or adjusted options (not 100 shares) and a contract you already hold as a manual leg. Nothing is dropped silently.
- **The chip:** `moomoo 4 legs 14:02` after a good sync. `moomoo offline` means OpenD isn't running. `moomoo not logged in` means OpenD is running but nobody has logged it in. The sync runs off the key path with short timeouts, so a missing or stuck OpenD never freezes the screen.
- **Address:** OpenD must listen on `127.0.0.1:11111`. A different local port goes in config.toml as `moomoo = "127.0.0.1:PORT"`. Use `moomoo = false` to turn the feature off. desk refuses non-loopback addresses, because the protocol is unencrypted.

### Setting up OpenD (Linux)

1. In the moomoo app, complete the OpenAPI questionnaire and agreements (Me → … → OpenAPI). OpenD refuses API logins until this is done.
2. Download the command-line OpenD for Linux (the Ubuntu build runs on Arch as is) into `~/.local/opt/moomoo-opend`. Put `systemd/moomoo/OpenD.desk.xml` (loopback only, no telnet or websocket port, no RSA key) and `systemd/moomoo/moomoo-opend-login` next to it.
3. First login, interactive, in a terminal: `~/.local/opt/moomoo-opend/moomoo-opend-login YOUR_MOOMOO_ID`. OpenD asks for your password (masked). If it asks for a phone code, type `req_phone_verify_code`, then `input_phone_verify_code -code=123456` with the code you received.
4. Once it says the login succeeded, close that window. Then install `systemd/moomoo/moomoo-opend.service` into `~/.config/systemd/user/` and run `systemctl --user enable --now moomoo-opend`. The service logs in with OpenD's remembered login (`-login_by_remember=1`). It never holds a password.
5. Check with `desk-rs moomoo`, or open `PNL`.

To try the screen without an account, run `desk-rs fake-opend 21111` (a stand-in OpenD with a demo account) and put `moomoo = "127.0.0.1:21111"` in a throwaway config. `./tmux_moomoo.sh` does this in a temporary HOME.

## Finance page (finance.localhost)

`desk-rs serve` runs a small local web page on `127.0.0.1:8050` with your moomoo portfolio and the risk numbers a quant would ask for. It uses the same read-only OpenD client as `PNL` (plus the read-only funds message, for cash) and prices every holding from Yahoo, ASX (`.AX`) and HK (`.HK`) included.

- **Money:** everything is in AUD. USD and HKD convert at Yahoo's `AUDUSD=X` and `AUDHKD=X`, shown in the header.
- **On the page:** value, day and since-cost P&L, cash; each holding's weight against its share of risk; allocation by market, currency and sector or fund type; replayed value against SPY and the ASX 200 with drawdown; the daily return histogram with VaR and ES; a correlation heatmap. Hover any number for how it was worked out.
- **What history means:** risk stats replay today's holdings over the last 252 trading days of prices, in AUD. Vol, Sharpe, Sortino, drawdown, VaR and ES use daily returns. Beta, correlation and risk shares use weekly returns, because ASX and HK close before New York opens. The real account value is saved once a day (iv.sqlite table `nav`) so a real curve can build up.
- **moomoo offline:** the page says so, with the reason, and keeps showing the last good sync dimmed (or the config.toml `[[portfolio]]` list, labelled SAMPLE, if it never synced).
- **Sample:** `http://127.0.0.1:8050/?demo=1` (or `desk-rs serve --demo`) shows a made-up book on synthetic prices, labelled SAMPLE.

![finance page, sample book](shots/finance-sample-1280.png)

Run it as a user service and give it a name through Caddy:

```sh
cp systemd/desk-finance.service ~/.config/systemd/user/ && systemctl --user enable --now desk-finance
pkexec sh -c 'cp systemd/finance.caddy /etc/caddy/conf.d/ && systemctl reload caddy'
```
