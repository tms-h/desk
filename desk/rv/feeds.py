"""Network fetches for the relative-value screens. Every function blocks: worker threads only.
Each returns plain dicts/lists so the screens (and a Rust port) never see yfinance objects."""

from __future__ import annotations

import math
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone


def _num(x) -> float | None:
    try:
        v = float(x)
    except (TypeError, ValueError):
        return None
    return None if math.isnan(v) else v


def _ts(x) -> datetime | None:
    try:
        return datetime.fromtimestamp(int(x), timezone.utc)
    except (TypeError, ValueError, OverflowError):
        return None


# ---------------------------------------------------------------- ETF


def etf_one(symbol: str) -> dict:
    import yfinance as yf

    i = yf.Ticker(symbol).info or {}
    return {
        "symbol": symbol, "name": i.get("shortName") or i.get("longName") or symbol,
        "type": i.get("quoteType"), "nav": _num(i.get("navPrice")),
        "price": _num(i.get("regularMarketPrice")) or _num(i.get("previousClose")),
        "prev": _num(i.get("regularMarketPreviousClose")) or _num(i.get("previousClose")),
        "bid": _num(i.get("bid")), "ask": _num(i.get("ask")),
        "aum": _num(i.get("totalAssets")), "ccy": i.get("currency") or "",
        "tz": i.get("exchangeTimezoneName") or "", "time": _ts(i.get("regularMarketTime")),
    }


def etf_snapshot(symbols: list[str]) -> dict[str, dict]:
    with ThreadPoolExecutor(8) as ex:
        rows = list(ex.map(_safe(etf_one), symbols))
    return {r["symbol"]: r for r in rows if r}


def _safe(fn):
    def run(*a):
        try:
            return fn(*a)
        except Exception:
            return None
    return run


def etf_holdings(symbol: str) -> dict:
    """Top holdings (symbol, name, weight) and each holding's last two daily closes."""
    import yfinance as yf

    th = yf.Ticker(symbol).funds_data.top_holdings
    hold = [(str(s), str(r.get("Name", s)), float(r.get("Holding Percent", 0.0))) for s, r in th.iterrows()]
    moves: dict[str, float] = {}
    syms = [s for s, _, _ in hold if s and s.upper() == s]
    if syms:
        df = yf.download(syms + [symbol], period="5d", interval="1d", group_by="ticker", progress=False,
                         auto_adjust=False, threads=True)
        for s in syms + [symbol]:
            try:
                c = df[s]["Close"].dropna()
                if len(c) >= 2:
                    moves[s] = float(c.iloc[-1]) / float(c.iloc[-2]) - 1
            except Exception:
                continue
    return {"holdings": hold, "moves": moves}


# ---------------------------------------------------------------- daily closes (ADR, FVD)


def daily_closes(symbols: list[str], period: str = "6mo") -> dict[str, list[tuple[str, float]]]:
    """{symbol: [(ISO date, close), ...]} oldest first, NaNs dropped; today's partial bar included."""
    import yfinance as yf

    df = yf.download(symbols, period=period, interval="1d", group_by="ticker", progress=False,
                     auto_adjust=False, threads=True)
    out: dict[str, list[tuple[str, float]]] = {}
    for s in symbols:
        try:
            c = (df[s] if len(symbols) > 1 else df)["Close"].dropna()
            out[s] = [(d.date().isoformat(), float(v)) for d, v in c.items()]
        except Exception:
            out[s] = []
    return out


def currencies(symbols: list[str]) -> dict[str, str]:
    """Quote currency per symbol (fast_info; 'GBp' means pence)."""
    import yfinance as yf

    def one(s):
        return s, yf.Ticker(s).fast_info.get("currency")

    with ThreadPoolExecutor(8) as ex:
        return {r[0]: r[1] for r in ex.map(_safe(one), symbols) if r and r[1]}
