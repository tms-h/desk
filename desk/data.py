"""Fake market data. Deterministic (seeded) so screenshots are stable. No network."""

from __future__ import annotations

import math
import random
from dataclasses import dataclass, field
from datetime import datetime, timedelta

SEED = 7

TIMEFRAMES = ("1D", "5D", "1M", "6M", "1Y")
POINTS = {"1D": 390, "5D": 390, "1M": 176, "6M": 126, "1Y": 252}
# Total return over each window, per unit of daily vol (rough, for realism).
SPAN_DAYS = {"1D": 1, "5D": 5, "1M": 22, "6M": 126, "1Y": 252}


@dataclass
class Index:
    code: str
    last: float
    chg_pct: float
    fmt: str = "{:,.2f}"


INDICES = [
    Index("SPX", 6_412.37, 0.42),
    Index("NDX", 23_118.90, 0.81),
    Index("DJI", 45_206.14, -0.12),
    Index("NKY", 41_877.25, 1.07),
    Index("HSI", 26_340.61, -0.64),
    Index("AS51", 8_912.40, 0.23),
    Index("DXY", 98.214, -0.18, "{:,.3f}"),
    Index("AUDUSD", 0.6587, 0.31, "{:.4f}"),
    Index("WTI", 61.84, -1.42),
    Index("XAU", 3_921.55, 0.57),
    Index("BTC", 112_480.0, 2.14, "{:,.0f}"),
]

INDEX_NAMES = {
    "SPX": "S&P 500", "NDX": "Nasdaq 100", "DJI": "Dow Jones", "NKY": "Nikkei 225",
    "HSI": "Hang Seng", "AS51": "ASX 200", "DXY": "US Dollar Index", "AUDUSD": "AUD/USD",
    "WTI": "WTI Crude", "XAU": "Gold spot", "BTC": "Bitcoin",
}


@dataclass
class Security:
    ticker: str
    name: str
    exchange: str
    last: float
    chg_pct: float
    volume: float  # shares today
    avg_volume: float
    mkt_cap: float  # USD
    pe: float
    sector: str
    daily_vol: float  # daily sigma, fraction
    series: dict[str, list[float]] = field(default_factory=dict)
    volumes: dict[str, list[float]] = field(default_factory=dict)
    spark: list[float] = field(default_factory=list)
    kind: str = "equity"  # equity | index
    fmt: str = "{:,.2f}"
    # live-mode extras
    yahoo: str = ""
    has_quote: bool = True
    lo52: float | None = None
    hi52: float | None = None
    times: dict[str, list] = field(default_factory=dict)
    summary: str = ""
    info_loaded: bool = False

    @property
    def prev_close(self) -> float:
        return self.last / (1 + self.chg_pct / 100)

    @property
    def day_open(self) -> float:
        s = self.series.get("1D")
        return s[0] if s else self.prev_close

    @property
    def day_high(self) -> float:
        s = self.series.get("1D")
        return max(max(s), self.last) if s else max(self.last, self.prev_close)

    @property
    def day_low(self) -> float:
        s = self.series.get("1D")
        return min(min(s), self.last) if s else min(self.last, self.prev_close)

    @property
    def wk52(self) -> tuple[float, float]:
        if self.lo52 is not None and self.hi52 is not None:
            return min(self.lo52, self.last), max(self.hi52, self.last)
        allp = [p for tf in TIMEFRAMES for p in self.series.get(tf, [])] or [self.last]
        return min(allp), max(allp)


_RAW = [
    # ticker, name, exch, last, chg%, vol(M), avgvol(M), mcap(B), pe, sector, dvol
    ("NVDA", "NVIDIA Corp", "NASDAQ", 183.42, 2.31, 212.4, 188.0, 4470, 52.1, "Semiconductors", 0.026),
    ("AAPL", "Apple Inc", "NASDAQ", 247.10, -0.44, 48.2, 55.1, 3670, 37.4, "Hardware", 0.014),
    ("MSFT", "Microsoft Corp", "NASDAQ", 513.77, 0.62, 19.8, 21.3, 3820, 37.9, "Software", 0.013),
    ("AMZN", "Amazon.com Inc", "NASDAQ", 221.35, 1.18, 41.0, 44.7, 2360, 33.6, "Internet Retail", 0.018),
    ("GOOGL", "Alphabet Inc A", "NASDAQ", 251.06, -1.07, 33.5, 30.9, 3040, 26.8, "Internet", 0.017),
    ("META", "Meta Platforms", "NASDAQ", 712.88, 0.19, 11.2, 12.6, 1790, 25.9, "Internet", 0.020),
    ("TSLA", "Tesla Inc", "NASDAQ", 438.69, -3.12, 98.7, 87.2, 1460, 241.0, "Autos", 0.035),
    ("AVGO", "Broadcom Inc", "NASDAQ", 349.33, 1.74, 22.6, 19.4, 1650, 88.3, "Semiconductors", 0.024),
    ("JPM", "JPMorgan Chase", "NYSE", 302.41, 0.08, 8.9, 9.6, 830, 15.2, "Banks", 0.012),
    ("TSM", "Taiwan Semi ADR", "NYSE", 296.15, 2.88, 15.3, 13.1, 1540, 31.0, "Semiconductors", 0.022),
    ("BHP", "BHP Group", "ASX", 42.18, -0.71, 7.4, 8.2, 214, 12.4, "Materials", 0.015),
    ("CBA", "Commonwealth Bank", "ASX", 171.62, 0.35, 2.1, 2.4, 287, 27.7, "Banks", 0.011),
]


def _bridge(rng: random.Random, n: int, sigma: float, total_logret: float) -> list[float]:
    """Random walk pinned to start at 0 and end at total_logret (log space)."""
    w = [0.0]
    for _ in range(n - 1):
        # a little momentum/clustering so it looks less like white noise
        w.append(w[-1] + rng.gauss(0, sigma))
    end = w[-1]
    return [x - (i / (n - 1)) * end + (i / (n - 1)) * total_logret for i, x in enumerate(w)]


def _make_series(rng: random.Random, sec: Security) -> None:
    for tf in TIMEFRAMES:
        n = POINTS[tf]
        days = SPAN_DAYS[tf]
        if tf == "1D":
            total = math.log(sec.last / sec.prev_close)
            # start at the open, which gaps a bit from prev close
            gap = rng.gauss(0, sec.daily_vol * 0.3)
            total -= gap
        else:
            total = rng.gauss(0.0006 * days, sec.daily_vol * math.sqrt(days) * 0.8)
        sigma = sec.daily_vol * math.sqrt(days) / math.sqrt(n) * 1.15
        path = _bridge(rng, n, sigma, total)
        start = sec.last / math.exp(path[-1])
        sec.series[tf] = [start * math.exp(p) for p in path]
        # volume: U-shaped intraday, noisy otherwise
        vols = []
        for i in range(n):
            if tf in ("1D", "5D"):
                k = (i % 78) / 77 if tf == "5D" else i / (n - 1)
                shape = 1.0 + 2.2 * (k - 0.5) ** 2 * 4
            else:
                shape = 1.0
            vols.append(max(0.05, shape * rng.lognormvariate(0, 0.45)))
        sec.volumes[tf] = vols
    # 6M is the back half of 1Y so the two views agree
    sec.series["6M"] = sec.series["1Y"][-126:]
    sec.volumes["6M"] = sec.volumes["1Y"][-126:]
    sec.spark = sec.series["1M"][::8][-22:]


INDEX_VOL = {"SPX": 0.009, "NDX": 0.012, "DJI": 0.008, "NKY": 0.013, "HSI": 0.015, "AS51": 0.008,
             "DXY": 0.004, "AUDUSD": 0.006, "WTI": 0.02, "XAU": 0.01, "BTC": 0.03}
INDEX_KIND = {"SPX": "US equity index", "NDX": "US equity index", "DJI": "US equity index",
              "NKY": "Japan equity index", "HSI": "Hong Kong equity index", "AS51": "Australia equity index",
              "DXY": "Currency index", "AUDUSD": "FX spot", "WTI": "Crude oil future", "XAU": "Gold spot",
              "BTC": "Crypto spot"}


def load() -> tuple[list[Security], list[Security]]:
    """Returns (equities, indices). Indices are full securities: chart, news, stats."""
    rng = random.Random(SEED)
    secs = []
    for t, name, ex, last, chg, vol, avg, cap, pe, sector, dvol in _RAW:
        s = Security(t, name, ex, last, chg, vol * 1e6, avg * 1e6, cap * 1e9, pe, sector, dvol)
        _make_series(rng, s)
        secs.append(s)
    idx = []
    for ix in INDICES:
        s = Security(ix.code, INDEX_NAMES[ix.code], "INDEX", ix.last, ix.chg_pct, 0, 0, 0, 0,
                     INDEX_KIND[ix.code], INDEX_VOL[ix.code], kind="index", fmt=ix.fmt)
        _make_series(rng, s)
        idx.append(s)
    return secs, idx


def axis_times(tf: str, n: int, now: datetime) -> list[datetime]:
    """Timestamps for each point of a series (US session times, fake)."""
    if tf == "1D":
        start = now.replace(hour=9, minute=30, second=0, microsecond=0)
        return [start + timedelta(minutes=i) for i in range(n)]
    if tf == "5D":
        out = []
        day = now
        days = []
        while len(days) < 5:
            if day.weekday() < 5:
                days.append(day)
            day -= timedelta(days=1)
        for d in reversed(days):
            base = d.replace(hour=9, minute=30, second=0, microsecond=0)
            out += [base + timedelta(minutes=5 * j) for j in range(78)]
        return out
    out = []
    day = now
    step = 1
    while len(out) < (n if tf != "1M" else n // 8):
        if day.weekday() < 5:
            out.append(day)
        day -= timedelta(days=step)
    out.reverse()
    if tf == "1M":  # 8 points per day (hourly-ish)
        out = [d.replace(hour=9 + j, minute=30) for d in out for j in range(8)]
    return out


# ---------------------------------------------------------------- news

SOURCES = ["BBG", "RTRS", "DJ", "FT", "WSJ", "CNBC", "AFR", "NIKKEI"]

NEWS: dict[str, list[tuple[str, int, str, int]]] = {
    # ticker: [(source, age_minutes, headline, sentiment -1/0/1)]
    "NVDA": [
        ("BBG", 4, "Nvidia extends rally as hyperscaler capex guides top $400B for 2027", 1),
        ("RTRS", 19, "TSMC says CoWoS capacity for Nvidia Rubin sold out through next year", 1),
        ("DJ", 47, "Nvidia options skew turns call-heavy ahead of GTC DC keynote", 0),
        ("FT", 88, "US weighs tighter export licences on advanced AI chips to Gulf states", -1),
        ("WSJ", 140, "Inside Nvidia's push to sell whole data centres, not just GPUs", 0),
        ("CNBC", 205, "Analyst lifts Nvidia target to $240, citing networking attach rates", 1),
        ("RTRS", 330, "China customs data show sharp drop in H20-class GPU imports", -1),
        ("BBG", 610, "Nvidia's Huang to meet Korean memory makers on HBM4 supply", 0),
    ],
    "TSLA": [
        ("RTRS", 6, "Tesla slides after Q3 deliveries miss as Europe registrations fall 18%", -1),
        ("BBG", 33, "Robotaxi expansion to Phoenix delayed pending state approval", -1),
        ("CNBC", 71, "Musk says Optimus production line to start in Fremont next quarter", 1),
        ("WSJ", 160, "Tesla energy storage deployments hit record 12.4 GWh", 1),
        ("DJ", 300, "Short interest in Tesla climbs to highest since early 2024", 0),
    ],
    "BHP": [
        ("AFR", 12, "BHP flags softer iron ore guidance as China steel output cools", -1),
        ("BBG", 58, "BHP, Lundin close in on Vicuña copper project final investment call", 1),
        ("RTRS", 190, "Iron ore futures dip below $100 on Dalian as port stocks build", -1),
        ("AFR", 420, "BHP chair says no appetite to revisit Anglo American bid", 0),
    ],
    "CBA": [
        ("AFR", 9, "CBA trims fixed home loan rates ahead of expected RBA November cut", 0),
        ("BBG", 64, "CBA valuation stretches to 28x as foreign funds keep buying", -1),
        ("RTRS", 240, "Commonwealth Bank Q1 cash profit seen up 4%, deposit margins steady", 1),
    ],
}

_GENERIC = [
    ("BBG", "{n} shares move as traders position ahead of earnings next week", 0),
    ("RTRS", "{n} said to explore sale of non-core unit, sources say", 1),
    ("DJ", "{n} added to conviction buy list at major broker", 1),
    ("WSJ", "Regulators open inquiry into {n} pricing practices", -1),
    ("FT", "{n} CFO says spending discipline will continue into 2027", 0),
    ("CNBC", "Unusual options activity spotted in {n} weekly calls", 0),
    ("BBG", "{n} cut to neutral on valuation after 30% run", -1),
    ("RTRS", "{n} board approves $10B buyback extension", 1),
    ("DJ", "{n} insiders sold shares last week, filings show", -1),
    ("FT", "Activist builds small stake in {n}, people familiar say", 0),
    ("WSJ", "{n} wins large multi-year supply contract", 1),
    ("BBG", "{n} implied volatility drops to lowest in three months", 0),
]

TOP_STORIES = [
    ("BBG", 3, "Fed's Waller backs another 25bp cut, says labour market 'clearly cooling'"),
    ("RTRS", 15, "China October exports beat forecasts; yuan firms past 7.05"),
    ("NIKKEI", 22, "BOJ minutes show board split on timing of next hike"),
    ("FT", 41, "Brent heads for weekly loss as OPEC+ signals December output rise"),
    ("AFR", 58, "RBA's Bullock: inflation 'back in band' opens door to easing"),
    ("WSJ", 77, "Treasury refunding to lean on bills, keeping coupon sizes unchanged"),
    ("BBG", 96, "Hong Kong IPO pipeline swells to busiest quarter since 2021"),
    ("RTRS", 118, "ECB's Lagarde says policy 'in a good place' as inflation nears 2%"),
    ("FT", 150, "Private credit funds face first test as default rates tick higher"),
    ("CNBC", 190, "S&P 500 earnings season: 81% of reporters beat estimates so far"),
    ("NIKKEI", 230, "Toyota raises full-year outlook on weaker yen and hybrid demand"),
    ("AFR", 300, "Iron ore slips as China property starts fall for 19th month"),
]

MACRO = [
    ("BBG", 2, "S&P 500 edges toward record as megacap tech offsets bank weakness", 1),
    ("RTRS", 11, "Treasury 10-year yield falls to 4.02% after soft retail sales print", 1),
    ("WSJ", 26, "Fed funds futures now price 80% chance of December cut", 1),
    ("DJ", 39, "VIX slips below 15 as dealers' gamma turns positive", 0),
    ("FT", 64, "Equity breadth narrows: top 10 stocks now 39% of S&P 500 weight", -1),
    ("CNBC", 82, "Small caps lag again as Russell 2000 falls 0.9%", -1),
    ("BBG", 115, "Buyback blackout window ends for most S&P 500 companies next week", 1),
    ("RTRS", 160, "Strategists lift year-end S&P 500 targets to as high as 7,000", 1),
    ("DJ", 210, "Energy sector drags as crude extends weekly decline", -1),
    ("WSJ", 280, "Corporate bond spreads tighten to tightest since 1998", 0),
    ("FT", 340, "Margin debt hits record, raising froth concerns", -1),
    ("BBG", 400, "Options volume on index products sets another daily record", 0),
]

ASSET_NEWS = {
    "NKY": [("NIKKEI", 8, "Nikkei 225 closes at record as exporters rally on weak yen", 1),
            ("BBG", 40, "BOJ's Ueda keeps door open to December hike", -1)],
    "HSI": [("BBG", 14, "Hang Seng slides as property developers sink on funding worries", -1),
            ("RTRS", 55, "Southbound flows into Hong Kong stocks hit weekly record", 1)],
    "AS51": [("AFR", 5, "ASX 200 lifts as banks offset miners; CBA hits fresh high", 1),
             ("AFR", 47, "RBA rate-cut bets firm after soft monthly CPI", 1)],
    "WTI": [("RTRS", 7, "Oil heads for weekly loss as OPEC+ readies December supply hike", -1),
            ("BBG", 36, "US crude inventories rise 3.1M barrels, more than expected", -1)],
    "XAU": [("BBG", 9, "Gold climbs as real yields fall and central banks keep buying", 1),
            ("FT", 70, "Gold ETF inflows on track for best quarter since 2020", 1)],
    "BTC": [("BBG", 3, "Bitcoin tops $112,000 as spot ETF inflows resume", 1),
            ("CNBC", 44, "Crypto exchange volumes jump to six-month high", 0)],
    "DXY": [("RTRS", 18, "Dollar softens as traders add to Fed easing bets", -1)],
    "AUDUSD": [("AFR", 21, "Aussie dollar firms on strong China data", 1)],
}

# Portfolio: ticker, qty, avg cost
PORTFOLIO = [
    ("NVDA", 120, 142.10),
    ("MSFT", 40, 421.55),
    ("TSLA", 25, 480.20),
    ("AVGO", 60, 288.40),
    ("JPM", 80, 251.75),
]


def news_for(sec: Security) -> list[tuple[str, int, str, int]]:
    if sec.kind == "index":
        own = ASSET_NEWS.get(sec.ticker, [])
        return sorted(own + MACRO, key=lambda x: x[1])
    rng = random.Random(sec.ticker)
    short = sec.name.split(" ")[0]
    own = NEWS.get(sec.ticker, [])
    items = rng.sample(_GENERIC, min(len(_GENERIC), max(0, 12 - len(own))))
    start = own[-1][1] if own else 3
    ages = sorted(rng.randint(start + 5, start + 900) for _ in items)
    return own + [(src, age, h.format(n=short), s) for (src, h, s), age in zip(items, ages)]


ECO = [
    # phase, time (local), country, event, actual, forecast, prior, importance 1-3
    ("past", "08:30", "AU", "Westpac Consumer Conf", "92.1", "90.0", "89.4", 2),
    ("past", "11:30", "AU", "RBA Meeting Minutes", "", "", "", 3),
    ("past", "13:00", "CN", "GDP YoY Q3", "4.9%", "4.8%", "5.2%", 3),
    ("past", "13:00", "CN", "Industrial Prod YoY", "5.6%", "5.0%", "5.2%", 2),
    ("past", "13:00", "CN", "Retail Sales YoY", "2.9%", "3.1%", "3.4%", 2),
    ("now", "", "", "", "", "", "", 0),
    ("next", "17:00", "DE", "PPI MoM", "", "-0.1%", "-0.5%", 1),
    ("next", "19:00", "EZ", "Current Account", "", "€31B", "€35B", 1),
    ("next", "23:30", "US", "Housing Starts", "", "1.31M", "1.31M", 2),
    ("next", "23:30", "US", "Building Permits", "", "1.33M", "1.31M", 2),
    ("tomorrow", "", "", "", "", "", "", 0),
    ("next", "01:00", "US", "Fed's Waller Speaks", "", "", "", 2),
    ("next", "04:00", "US", "Fed Beige Book", "", "", "", 3),
    ("next", "08:50", "JP", "Trade Balance", "", "-¥210B", "-¥242B", 1),
    ("next", "10:30", "AU", "Unemployment Rate", "", "4.3%", "4.2%", 3),
    ("next", "10:30", "AU", "Employment Change", "", "22.0K", "14.9K", 3),
    ("next", "16:00", "GB", "CPI YoY", "", "3.9%", "3.8%", 3),
    ("next", "22:30", "US", "Initial Jobless Claims", "", "231K", "228K", 2),
    ("next", "00:00", "US", "Existing Home Sales", "", "4.02M", "4.00M", 1),
]

DESCRIPTIONS = {
    "NVDA": "Designs GPUs, networking and full-stack accelerated computing platforms for data centres, gaming and automotive.",
    "TSLA": "Designs and sells electric vehicles, energy storage and solar products; develops autonomy and robotics.",
}


def fmt_big(x: float) -> str:
    for unit, div in (("T", 1e12), ("B", 1e9), ("M", 1e6), ("K", 1e3)):
        if abs(x) >= div:
            v = x / div
            return f"{v:.2f}{unit}" if v < 10 else f"{v:.1f}{unit}" if v < 100 else f"{v:.0f}{unit}"
    return f"{x:.0f}"


def fmt_age(m: int) -> str:
    if m < 60:
        return f"{m}m"
    if m < 1440:
        return f"{m // 60}h"
    return f"{m // 1440}d"
