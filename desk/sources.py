"""Market data source: one small interface the screens call, Yahoo behind it by default.

A real-time broker feed (IBKR, Tastytrade) would be another class with the same four methods,
selected in `SOURCE`; screens and the app never import yfinance directly for quotes or chains.
All methods block: call them from worker threads only.
"""

from __future__ import annotations

from datetime import date, datetime
from typing import Protocol

from . import live as L
from . import options as O


class DataSource(Protocol):
    name: str
    delay: str  # shown in the status line, e.g. "~15m delayed" or "real-time"

    def quotes(self, symbols: list[str]) -> dict[str, L.Quote]: ...

    def history(self, symbol: str, tf: str) -> tuple[list[float], list[float], list[datetime]]: ...

    def expiries(self, symbol: str) -> list[date]: ...

    def chain(self, symbol: str, expiry: date, spot: float | None = None) -> O.Chain: ...


class YahooSource:
    name = "yfinance"
    delay = "~15m delayed"

    def quotes(self, symbols: list[str]) -> dict[str, L.Quote]:
        return L.fetch_quotes(symbols)

    def history(self, symbol: str, tf: str):
        return L.fetch_history(symbol, tf)

    def expiries(self, symbol: str) -> list[date]:
        return O.expiries(symbol)

    def chain(self, symbol: str, expiry: date, spot: float | None = None) -> O.Chain:
        return O.fetch_chain(symbol, expiry, spot)


SOURCE: DataSource = YahooSource()
