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
        "price": _num(i.get("regularMarketPrice")),  # never fall back to the previous close: a fake premium
        "prev": _num(i.get("regularMarketPreviousClose")) or _num(i.get("previousClose")),
        "bid": _num(i.get("bid")), "ask": _num(i.get("ask")),
        "aum": _num(i.get("totalAssets")), "ccy": i.get("currency") or "",
        "tz": i.get("exchangeTimezoneName") or "", "time": _ts(i.get("regularMarketTime")),
    }


def etf_snapshot(symbols: list[str]) -> dict[str, dict]:
    """Yahoo sometimes answers .info with a quote-only dict (no navPrice) when it is busy: those
    symbols get one slower retry."""
    import time

    with ThreadPoolExecutor(4) as ex:
        rows = {r["symbol"]: r for r in ex.map(_safe(etf_one), symbols) if r}
    for s in symbols:
        if not (rows.get(s) or {}).get("nav") or not (rows.get(s) or {}).get("price"):
            time.sleep(0.5)
            r = _safe(etf_one)(s)
            if r and ((r.get("nav") and r.get("price")) or s not in rows):
                rows[s] = r
    return rows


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
            try:
                sub = df[s]
            except KeyError:
                sub = df
            c = sub["Close"].dropna()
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


# ---------------------------------------------------------------- earnings (EM)


def earnings_dates(symbol: str, limit: int = 12) -> list[dict]:
    """[{date: ISO, amc: bool, eps_est, eps}] newest first; amc = reported after the close (time >= 12:00)."""
    import yfinance as yf

    t = yf.Ticker(symbol)
    out = []
    try:
        df = t.get_earnings_dates(limit=limit)
    except Exception:
        df = None
    if df is not None:
        for ts, r in df.iterrows():
            out.append({"date": ts.date().isoformat(), "amc": ts.hour >= 12,
                        "eps_est": _num(r.get("EPS Estimate")), "eps": _num(r.get("Reported EPS"))})
    if not out or out[0]["eps"] is not None:  # no upcoming row: fall back to the calendar
        try:
            cal = t.calendar or {}
            nxt = (cal.get("Earnings Date") or [None])[0]
            if nxt is not None and (not out or nxt.isoformat() > out[0]["date"]):
                out.insert(0, {"date": nxt.isoformat(), "amc": True, "eps_est": _num(cal.get("Earnings Average")),
                               "eps": None, "guess_time": True})
        except Exception:
            pass
    return out


# ---------------------------------------------------------------- futures fair value (FVD)


def minute_pairs(pairs: list[tuple[str, str]], period: str = "5d") -> dict[str, list[tuple[str, float, float]]]:
    """For each (future, index): [(ISO minute, future close, index close)] on minutes where both
    printed. Matching on the minute keeps the basis synchronous (ES trades to 17:00 ET, the cash
    index stops at 16:00)."""
    import yfinance as yf

    syms = sorted({s for p in pairs for s in p})
    df = yf.download(syms, period=period, interval="1m", group_by="ticker", progress=False,
                     auto_adjust=False, threads=True)
    out = {}
    for fut, idx in pairs:
        try:
            a, b = df[fut]["Close"].dropna(), df[idx]["Close"].dropna()
        except KeyError:
            out[fut] = []
            continue
        j = a.to_frame("f").join(b.to_frame("s"), how="inner")
        out[fut] = [(t.isoformat(), float(r.f), float(r.s)) for t, r in j.iterrows()]
    return out


def future_meta(symbols: list[str]) -> dict[str, dict]:
    """Expiry (ISO date) and contract code per continuous future, plus last price."""
    import yfinance as yf

    def one(s):
        i = yf.Ticker(s).info or {}
        exp = (i.get("expireIsoDate") or "")[:10]
        return s, {"expiry": exp, "contract": i.get("underlyingSymbol") or s, "last": _num(i.get("regularMarketPrice")),
                   "time": _ts(i.get("regularMarketTime"))}

    with ThreadPoolExecutor(6) as ex:
        return {r[0]: r[1] for r in ex.map(_safe(one), symbols) if r}


def yields(symbols: list[str]) -> dict[str, float]:
    """Trailing distribution yield (decimal) of the ETF proxies (SPY for SPX...)."""
    import yfinance as yf

    def one(s):
        i = yf.Ticker(s).info or {}
        y = _num(i.get("yield"))
        if y is None:
            y = _num(i.get("trailingAnnualDividendYield"))
        return s, y

    with ThreadPoolExecutor(6) as ex:
        return {r[0]: r[1] for r in ex.map(_safe(one), symbols) if r and r[1] is not None}
