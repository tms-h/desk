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
GOOGLE_RSS = "https://news.google.com/rss/search?q={q}+when:7d&hl=en-US&gl=US&ceid=US:en"
MARKET_FEEDS = [
    # CNBC Finance + Economy (its "Top News" feed mixes in lifestyle and personal finance)
    ("CNBC", "https://search.cnbc.com/rs/search/combinedcms/view.xml?partnerId=wrss01&id=10000664"),
    ("CNBC", "https://search.cnbc.com/rs/search/combinedcms/view.xml?partnerId=wrss01&id=20910258"),
    ("MW", "https://feeds.content.dowjones.io/public/rss/mw_topstories"),
    ("YF", YAHOO_RSS.format(s="%5EGSPC")),
]

# Extra words that mean a headline is about this security (display code -> aliases).
ALIASES = {
    "NVDA": ["Nvidia", "Jensen Huang"], "AAPL": ["Apple", "iPhone", "Tim Cook"],
    "MSFT": ["Microsoft", "Satya Nadella", "Azure"], "AMZN": ["Amazon", "AWS", "Andy Jassy"],
    "GOOGL": ["Alphabet", "Google", "Sundar Pichai", "YouTube"], "GOOG": ["Alphabet", "Google"],
    "META": ["Meta Platforms", "Facebook", "Instagram", "Zuckerberg", "WhatsApp"],
    "TSLA": ["Tesla"], "AVGO": ["Broadcom", "Hock Tan"], "JPM": ["JPMorgan", "JP Morgan", "Jamie Dimon"],
    "TSM": ["TSMC", "Taiwan Semiconductor"], "BHP": ["BHP"], "CBA": ["Commonwealth Bank", "CommBank"],
    "BTC": ["Bitcoin", "crypto"], "WTI": ["oil", "crude", "OPEC"], "XAU": ["gold"],
    "AUDUSD": ["Australian dollar", "Aussie dollar", "AUD", "RBA"], "NKY": ["Nikkei", "Japanese stocks"],
    "HSI": ["Hang Seng", "Hong Kong stocks"], "AS51": ["ASX", "Australian shares"],
}
_NAME_JUNK = re.compile(r"[,.]|\b(Inc|Corp|Corporation|Company|Co|Holdings?|Ltd|Limited|Group|plc|PLC|"
                        r"Platforms|Class [A-C]|N\.?V|S\.?A|AG|SE)\b")
_SHORT_SRC = {"Reuters": "RTRS", "Bloomberg": "BBG", "Bloomberg.com": "BBG", "CNBC": "CNBC",
              "The Wall Street Journal": "WSJ", "WSJ": "WSJ", "Financial Times": "FT", "MarketWatch": "MW",
              "Yahoo Finance": "YF", "Barron's": "BARR", "The Motley Fool": "FOOL", "Investopedia": "INVP",
              "Associated Press": "AP", "AP News": "AP", "Business Insider": "BI", "Forbes": "FRBS",
              "Seeking Alpha": "SA", "Benzinga": "BZ", "The Verge": "VERG", "TechCrunch": "TC",
              "The Australian Financial Review": "AFR", "AFR": "AFR", "ABC News": "ABC", "Nasdaq": "NDAQ"}

# Personal-finance / advice / first-person columns (MarketWatch "Moneyist" etc.) are not market news.
_ADVICE = re.compile(r"\b(I|I[’']m|I[’']ve|I[’']d|my|we[’']re|Should I|retire(e|ment|d)?|Social Security|401\(k\)|"
                     r"IRA|inheritance|mortgage|Medicare|financial (adviser|advisor|planner)|Gen Z|renters?|"
                     r"Moneyist|ethical|my (wife|husband|son|daughter|kids))\b", re.I)
_FIRST_PERSON = re.compile(r"(^|\s)(I|I[’']m|I[’']ve|my|My)\b")

# Ticker-page spam from aggregators: option chains, 13F filings, quote pages.
_JUNK = re.compile(r"\b(put|call) \(|Stock Price, News, Quote|Stock forecasts?\b|interactive stock chart|"
                   r"Shares? of .{0,80}\b(Acquired|Sold|Purchased|Bought) by|\b(Stake|Position|Holdings?) in .{0,60}"
                   r"\b(Raised|Lowered|Trimmed|Boosted|Increased|Decreased|Cut)\b|\$[A-Z]{1,5} (Acquired|Sold)", re.I)

_POS = re.compile(r"\b(beat|beats|surge|surges|soar|soars|jump|jumps|rall(y|ies)|record|upgrade[sd]?|gain[s]?|"
                  r"rise[s]?|climb[s]?|tops|strong|boost[s]?|raise[sd]?|wins?|bullish|outperform)\b", re.I)
_NEG = re.compile(r"\b(miss(es)?|plunge[s]?|slump[s]?|drop[s]?|fall[s]?|fell|sink[s]?|tumble[s]?|cut[s]?|"
                  r"downgrade[sd]?|loss(es)?|weak|warn[s]?|lawsuit|probe|recall|bearish|slide[s]?|crash)\b", re.I)


def sentiment(title: str) -> int:
    p, n = len(_POS.findall(title)), len(_NEG.findall(title))
    return 1 if p > n else -1 if n > p else 0


def is_advice(title: str) -> bool:
    return bool(_FIRST_PERSON.search(title) or _ADVICE.search(title) and "?" in title)


def match_terms(code: str, name: str) -> list[str]:
    terms = [code] + ALIASES.get(code, [])
    core = " ".join(_NAME_JUNK.sub(" ", name or "").split())
    if core and core.upper() != code and len(core) > 2:
        terms.append(core)
    return terms


def _matcher(terms: list[str]):
    # tickers match case-sensitively as whole words (so META != "meta"), names case-insensitively
    pats = [re.compile(rf"(?<![\w$]){re.escape(t)}(?!\w)", 0 if t.isupper() else re.I) for t in terms if t]
    return lambda text: any(p.search(text) for p in pats)


def _short_src(name: str) -> str:
    if name in _SHORT_SRC:
        return _SHORT_SRC[name]
    name = re.sub(r"^(The\s+|www\.)", "", name).split(".")[0] if " " not in name else re.sub(r"^The\s+", "", name)
    words = [w for w in name.split() if w[:1].isalnum()]
    if len(words) >= 2:
        return "".join(w[0] for w in words[:4]).upper()
    return (words[0] if words else "WEB")[:4].upper()


def _parse_feed(label: str, url: str) -> list[tuple[str, int, str, int, str]]:
    """(source, age minutes, headline, sentiment, summary)."""
    import feedparser

    f = feedparser.parse(url, agent="Mozilla/5.0 (desk terminal)")
    now = time.time()
    out = []
    for e in f.entries:
        title = (e.get("title") or "").strip()
        if not title:
            continue
        src = label
        if label == "GN":  # Google News: "Headline - Publisher"
            pub = (e.get("source") or {}).get("title") or ""
            if pub and title.endswith(" - " + pub):
                title = title[: -len(pub) - 3].strip()
            src = _short_src(pub) if pub else "WEB"
        ts = e.get("published_parsed") or e.get("updated_parsed")
        age = int((now - time.mktime(ts) + _utc_offset()) // 60) if ts else 0
        summary = "" if label == "GN" else re.sub(r"<[^>]+>", " ", e.get("summary") or "")
        out.append((src, max(0, age), title, sentiment(title), summary))
    return out


def _utc_offset() -> float:
    # feedparser gives UTC struct_time; mktime treats it as local time
    return datetime.now().astimezone().utcoffset().total_seconds()


def fetch_news(symbol: str | None, code: str = "", name: str = "") -> list[tuple[str, int, str, int]]:
    """Company news for `symbol` (Yahoo + Google News, kept only if it names the company),
    or market headlines (CNBC + MarketWatch + Yahoo S&P, minus personal-finance columns) for None."""
    from urllib.parse import quote_plus

    if symbol:
        terms = match_terms(code or display_code(symbol), name)
        hit = _matcher(terms)
        # Search by name, not the bare code (Google reads "CBA" as the NBA's bargaining agreement).
        words = [t for t in terms[1:] if t != "crypto"][:3] or terms[:1]
        q = "(" + " OR ".join(f'"{t}"' for t in words) + ")"
        if not any(c in symbol for c in "^=-"):  # equities: steer away from sponsorships and sport
            q += " (shares OR stock OR earnings OR analyst)"
        gn = GOOGLE_RSS.format(q=quote_plus(q))
        if symbol.endswith(".AX"):
            gn = gn.replace("hl=en-US&gl=US&ceid=US:en", "hl=en-AU&gl=AU&ceid=AU:en")
        feeds = [("YF", YAHOO_RSS.format(s=symbol.replace("^", "%5E"))), ("GN", gn)]
        keep = lambda it: hit(it[2]) or hit(it[4])  # noqa: E731
    else:
        feeds = MARKET_FEEDS
        keep = lambda it: True  # noqa: E731
    items = []
    for label, url in feeds:
        try:
            items += _parse_feed(label, url)
        except Exception:
            continue
    seen, uniq = set(), []
    for it in sorted(items, key=lambda x: x[1]):
        if it[1] > 7 * 24 * 60 or is_advice(it[2]) or _JUNK.search(it[2]) or not keep(it):
            continue
        key = re.sub(r"\W", "", it[2].lower())[:50]
        if key not in seen:
            seen.add(key)
            uniq.append(it[:4])
    return uniq[:30]


BINANCE_WS = ["wss://stream.binance.com:9443/ws/btcusdt@miniTicker",
              "wss://data-stream.binance.vision/ws/btcusdt@miniTicker"]


def utcnow() -> datetime:
    return datetime.now(timezone.utc)


# ---------------------------------------------------------------- symbol search

@dataclass
class Hit:
    symbol: str
    name: str
    exchange: str
    kind: str


_PRIMARY_EX = {"NMS", "NYQ", "NGM", "NCM", "ASE", "PCX", "BTS", "NAS", "NYS", "ASX", "CXI", "SNP", "DJI", "NIM", "CCC"}
_EX_SHORT = {"Australian": "ASX", "NYSEArca": "ARCA", "BATS Trading": "BATS", "Nasdaq GIDS": "NASDAQ",
             "OTC Markets": "OTC", "Dusseldorf Stock Exchange": "Düsseldorf", "CCC": "CRYPTO"}


def search_symbols(query: str, n: int = 8) -> list[Hit]:
    """Yahoo symbol search, primary listings (US/ASX equities, ETFs, indices) ranked first."""
    import yfinance as yf

    quotes = yf.Search(query, max_results=n, news_count=0).quotes or []
    ranked = []
    for i, x in enumerate(quotes):
        sym = x.get("symbol")
        if not sym:
            continue
        kind = (x.get("quoteType") or "").upper()
        ex = x.get("exchange") or ""
        k_rank = 0 if kind in ("EQUITY", "ETF", "INDEX") else 1 if kind in ("CRYPTOCURRENCY", "FUTURE", "CURRENCY") else 2
        e_rank = 0 if ex in _PRIMARY_EX else 2 if ex in ("PNK", "OQB", "OQX") else 1
        name = " ".join((x.get("longname") or x.get("shortname") or sym).split())
        disp = x.get("exchDisp") or ex
        ranked.append((k_rank + e_rank, i, Hit(sym.upper(), name, _EX_SHORT.get(disp, disp), kind.title())))
    ranked.sort(key=lambda r: (r[0], r[1]))
    return [h for _, _, h in ranked]


def save_watchlist(symbols: list[str], portfolio: list[tuple[str, float, float]]) -> str:
    """Write the watchlist into config.toml, keeping everything else in the file. Returns the path."""
    CONFIG_PATH.parent.mkdir(parents=True, exist_ok=True)
    line = "watchlist = [" + ", ".join(f'"{s}"' for s in symbols) + "]"
    if CONFIG_PATH.exists():
        text = CONFIG_PATH.read_text()
        if re.search(r"(?m)^watchlist\s*=", text):
            text = re.sub(r"(?ms)^watchlist\s*=\s*\[.*?\]", line, text, count=1)
        else:
            text = line + "\n" + text
    else:
        text = "# desk config. Tickers are Yahoo Finance symbols (ASX: .AX, HK: .HK, ...).\n" + line + "\n"
        for t, q, a in portfolio:
            text += f'\n[[portfolio]]\nticker = "{t}"\nqty = {q:g}\navg = {a:g}\n'
    tmp = CONFIG_PATH.with_suffix(".tmp")
    tmp.write_text(text)
    tmp.replace(CONFIG_PATH)
    return str(CONFIG_PATH)
