"""Real data: yfinance (delayed) for quotes/history/info, RSS for news, Binance websocket for BTC.

Every function here blocks on the network and must only be called from a worker thread.
"""

from __future__ import annotations

import math
import re
import time
import tomllib
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

CONFIG_PATH = Path.home() / ".config" / "desk" / "config.toml"

DEFAULT_WATCH = ["NVDA", "AAPL", "MSFT", "AMZN", "GOOGL", "META", "TSLA", "AVGO", "JPM", "TSM",
                 "BHP.AX", "CBA.AX"]
DEFAULT_PORTFOLIO = [("NVDA", 120, 142.10), ("MSFT", 40, 421.55), ("TSLA", 25, 480.20),
                     ("AVGO", 60, 288.40), ("JPM", 80, 251.75)]

# display code -> (yahoo symbol, name, kind label)
INDEX_SYMBOLS = {
    "SPX": ("^GSPC", "S&P 500", "US equity index"),
    "NDX": ("^NDX", "Nasdaq 100", "US equity index"),
    "DJI": ("^DJI", "Dow Jones", "US equity index"),
    "NKY": ("^N225", "Nikkei 225", "Japan equity index"),
    "HSI": ("^HSI", "Hang Seng", "Hong Kong equity index"),
    "AS51": ("^AXJO", "ASX 200", "Australia equity index"),
    "DXY": ("DX-Y.NYB", "US Dollar Index", "Currency index"),
    "AUDUSD": ("AUDUSD=X", "AUD/USD", "FX spot"),
    "WTI": ("CL=F", "WTI Crude (front month)", "Commodity future"),
    "XAU": ("GC=F", "Gold (front month)", "Commodity future"),
    "BTC": ("BTC-USD", "Bitcoin", "Crypto spot, live"),
}

TF_QUERY = {"1D": ("1d", "1m"), "5D": ("5d", "5m"), "1M": ("1mo", "30m"), "6M": ("6mo", "1d"), "1Y": ("1y", "1d")}

SAMPLE_CONFIG = """# desk config. Tickers are Yahoo Finance symbols (ASX: .AX, HK: .HK, ...).
watchlist = {watch}

[[portfolio]]
ticker = "NVDA"
qty = 120
avg = 142.10
"""


@dataclass
class Config:
    watchlist: list[str]
    portfolio: list[tuple[str, float, float]]
    source: str


def display_code(symbol: str) -> str:
    return symbol.split(".")[0].upper()


def load_config() -> Config:
    if CONFIG_PATH.exists():
        try:
            raw = tomllib.loads(CONFIG_PATH.read_text())
            watch = [str(s).upper() for s in raw.get("watchlist", DEFAULT_WATCH)] or DEFAULT_WATCH
            port = [(str(p["ticker"]).upper(), float(p["qty"]), float(p["avg"])) for p in raw.get("portfolio", [])]
            return Config(watch, port, str(CONFIG_PATH))
        except Exception as e:  # bad config should never stop the app
            return Config(DEFAULT_WATCH, DEFAULT_PORTFOLIO, f"defaults (config error: {e})")
    return Config(DEFAULT_WATCH, DEFAULT_PORTFOLIO, "defaults")


def _clean(x) -> float | None:
    try:
        v = float(x)
    except (TypeError, ValueError):
        return None
    return None if math.isnan(v) else v


@dataclass
class Quote:
    last: float
    prev: float
    volume: float
    spark: list[float]
    lo52: float
    hi52: float
    asof: datetime | None


def fetch_quotes(symbols: list[str]) -> dict[str, Quote]:
    """One batched daily download (1y) gives last, prev close, volume, 1M spark and 52w range."""
    import yfinance as yf

    df = yf.download(symbols, period="1y", interval="1d", group_by="ticker", progress=False,
                     threads=True, auto_adjust=False)
    out: dict[str, Quote] = {}
    for sym in symbols:
        try:
            sub = df[sym] if len(symbols) > 1 else df
            sub = sub.dropna(subset=["Close"])
            if len(sub) < 2:
                continue
            closes = [float(c) for c in sub["Close"].tolist()]
            out[sym] = Quote(
                last=closes[-1], prev=closes[-2],
                volume=_clean(sub["Volume"].iloc[-1]) or 0.0,
                spark=closes[-22:],
                lo52=float(sub["Low"].min()), hi52=float(sub["High"].max()),
                asof=sub.index[-1].to_pydatetime(),
            )
        except Exception:
            continue
    return out


def fetch_history(symbol: str, tf: str) -> tuple[list[float], list[float], list[datetime]]:
    import yfinance as yf

    period, interval = TF_QUERY[tf]
    h = yf.Ticker(symbol).history(period=period, interval=interval, auto_adjust=False)
    h = h.dropna(subset=["Close"])
    prices = [float(x) for x in h["Close"].tolist()]
    vols = [float(x) if not math.isnan(x) else 0.0 for x in h["Volume"].tolist()]
    times = [t.to_pydatetime().replace(tzinfo=None) for t in h.index]
    return prices, vols, times


def fetch_info(symbol: str) -> dict:
    import yfinance as yf

    info = yf.Ticker(symbol).info or {}
    return {
        "name": info.get("shortName") or info.get("longName") or symbol,
        "sector": info.get("sector") or info.get("quoteType", "").title() or "",
        "exchange": info.get("exchange") or "",
        "mkt_cap": _clean(info.get("marketCap")) or 0.0,
        "pe": _clean(info.get("trailingPE")) or 0.0,
        "avg_volume": _clean(info.get("averageVolume")) or 0.0,
        "summary": info.get("longBusinessSummary") or "",
    }


# ---------------------------------------------------------------- news

YAHOO_RSS = "https://feeds.finance.yahoo.com/rss/2.0/headline?s={s}&region=US&lang=en-US"
MARKET_FEEDS = [
    ("CNBC", "https://search.cnbc.com/rs/search/combinedcms/view.xml?partnerId=wrss01&id=100003114"),
    ("MW", "https://feeds.content.dowjones.io/public/rss/mw_topstories"),
    ("YF", YAHOO_RSS.format(s="%5EGSPC")),
]

_POS = re.compile(r"\b(beat|beats|surge|surges|soar|soars|jump|jumps|rall(y|ies)|record|upgrade[sd]?|gain[s]?|"
                  r"rise[s]?|climb[s]?|tops|strong|boost[s]?|raise[sd]?|wins?|bullish|outperform)\b", re.I)
_NEG = re.compile(r"\b(miss(es)?|plunge[s]?|slump[s]?|drop[s]?|fall[s]?|fell|sink[s]?|tumble[s]?|cut[s]?|"
                  r"downgrade[sd]?|loss(es)?|weak|warn[s]?|lawsuit|probe|recall|bearish|slide[s]?|crash)\b", re.I)


def sentiment(title: str) -> int:
    p, n = len(_POS.findall(title)), len(_NEG.findall(title))
    return 1 if p > n else -1 if n > p else 0


def _parse_feed(label: str, url: str) -> list[tuple[str, int, str, int]]:
    import feedparser

    f = feedparser.parse(url, agent="Mozilla/5.0 (desk terminal)")
    now = time.time()
    out = []
    for e in f.entries:
        title = (e.get("title") or "").strip()
        if not title:
            continue
        ts = e.get("published_parsed") or e.get("updated_parsed")
        age = int((now - time.mktime(ts) + _utc_offset()) // 60) if ts else 0
        out.append((label, max(0, age), title, sentiment(title)))
    return out


def _utc_offset() -> float:
    # feedparser gives UTC struct_time; mktime treats it as local time
    return datetime.now().astimezone().utcoffset().total_seconds()


def fetch_news(symbol: str | None) -> list[tuple[str, int, str, int]]:
    """Per-ticker Yahoo headlines, or market headlines (CNBC + MarketWatch + Yahoo S&P) for None."""
    if symbol:
        items = _parse_feed("YF", YAHOO_RSS.format(s=symbol.replace("^", "%5E")))
    else:
        items = []
        for label, url in MARKET_FEEDS:
            try:
                items += _parse_feed(label, url)
            except Exception:
                continue
    seen, uniq = set(), []
    for it in sorted(items, key=lambda x: x[1]):
        key = it[2].lower()[:60]
        if key not in seen:
            seen.add(key)
            uniq.append(it)
    return uniq[:30]


BINANCE_WS = ["wss://stream.binance.com:9443/ws/btcusdt@miniTicker",
              "wss://data-stream.binance.vision/ws/btcusdt@miniTicker"]


def utcnow() -> datetime:
    return datetime.now(timezone.utc)
