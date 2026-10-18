# desk: product

**What it is.** A modern take on the Bloomberg Terminal, in your terminal. The ideal user is a
professional trader: an options and ETF market maker who thinks in relative value, spreads, parity
and vol.

**Grammar.** Security first, Bloomberg style: `<TICKER> [<MarketKey>] <FUNC> [args]`, with market
keys Equity, Index, Curncy, Comdty and Govt (`NVDA US Equity OMON`, `SPX Index SKEW`). A fuzzy
palette (`ctrl+p`) searches every Yahoo symbol.

**Launchpad.** Tiled panels you arrange and save as named layouts. The default layout is option
chain + smile + put-call parity + ETF premium/discount.

**Expressions.** Charts of relationships, not just prices: `GP NVDA/AMD` (ratio), `GP SPY-IVV`
(spread).

**Alerts.** Price, spread and vol levels fire a desktop notification (`notify-send`).

**Speed budget.** Under 100 ms to the first frame and under 16 ms per keystroke. The network is
never on the render path.

**Look.** Near-black, amber as the one accent, green and red only for moves.

The Python/Textual app (`desk/`) is the design prototype; the Rust/ratatui app (`rust/`) is the
shipping one.
