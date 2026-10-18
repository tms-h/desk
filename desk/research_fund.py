"""Phase 2 research screens: HIVG, DES, FA, EE, ANR. Visual first: bars, ranges, arrows, colour;
numbers only where they matter. Data comes from desk.fund (Yahoo) on worker threads; maths from
desk.analytics (pure)."""

from __future__ import annotations

import math
import random
import textwrap
import time
from datetime import date, timedelta

from rich.style import Style
from rich.text import Text
from textual import work
from textual.binding import Binding
from textual.widget import Widget

from . import analytics as A
from . import data as D
from . import palette as P
from .chart import _lerp_hex, line_chart
from .research import ResearchScreen, _st, chip, chips_row
from .widgets import crop

_CACHE: dict[tuple[str, str], tuple[float, object, str]] = {}
TTL = 1800.0
GOOD, BAD = P.UP, P.DOWN


def big(x: float | None, money: bool = False) -> str:
    if x is None:
        return "–"
    s = D.fmt_big(abs(x))
    return ("-" if x < 0 else "") + ("$" if money else "") + s


def pctf(x: float | None, digits: int = 0, sign: bool = False) -> str:
    if x is None:
        return "–"
    return f"{x * 100:+.{digits}f}%" if sign else f"{x * 100:.{digits}f}%"


def arrow(x: float | None) -> tuple[str, str]:
    if x is None:
        return " ", P.DIM
    return ("▲", GOOD) if x > 0 else ("▼", BAD) if x < 0 else ("▸", P.MUTED)


def hbar(frac: float, width: int, colour: str, track: str | None = P.RAISED) -> Text:
    """Left-anchored bar with eighth-cell end on a faint track."""
    frac = max(0.0, min(1.0, frac))
    e = int(round(frac * width * 8))
    full, part = divmod(e, 8)
    t = Text(no_wrap=True)
    t.append(" " * full, _st(None, colour))  # solid cells as background: no glyph seams
    if full < width:
        t.append(" ▏▎▍▌▋▊▉"[part] if part else " ", _st(colour, track))
        t.append(" " * (width - full - 1), _st(None, track))
    return t


def range_bar(lo: float, hi: float, marks: list[tuple[float, str, str]], width: int,
              track: str = P.RAISED) -> Text:
    """A track from lo to hi with glyph markers [(value, glyph, colour)] (later marks win)."""
    cells = [(" ", None)] * width
    for v, g, col in marks:
        if v is None or hi <= lo:
            continue
        i = max(0, min(width - 1, round((v - lo) / (hi - lo) * (width - 1))))
        cells[i] = (g, col)
    t = Text(no_wrap=True)
    for g, col in cells:
        t.append(g, _st(col, track))
    return t


def spark_bars(vals: list[float | None], colour: str) -> Text:
    """One block per value, scaled within the row; negatives in red."""
    t = Text(no_wrap=True)
    nums = [abs(v) for v in vals if v is not None]
    mx = max(nums) if nums else 0
    for v in vals:
        if v is None or not mx:
            t.append(" ", _st())
            continue
        t.append(" ▁▂▃▄▅▆▇█"[max(1, round(abs(v) / mx * 8))], _st(colour if v >= 0 else BAD))
    return t


# ---------------------------------------------------------------- base


class DataBody(Widget, can_focus=True):
    BINDINGS = [Binding("down,j", "scroll(1)", show=False), Binding("up,k", "scroll(-1)", show=False),
                Binding("pagedown", "scroll(10)", show=False), Binding("pageup", "scroll(-10)", show=False)]

    def __init__(self, scr: "DataScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr
        self.top = 0

    def action_scroll(self, d: int) -> None:
        self.top = max(0, self.top + d)
        self.refresh()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        data, note = self.scr.data()
        if data is None:
            return Text(f"  {note or 'loading…'}", _st(P.DIM))
        lines = self.scr.draw(data, w, h).split("\n")
        if self.scr.SCROLL:
            self.top = min(self.top, max(0, len(lines) - h))
            lines = lines[self.top: self.top + h]
        return crop(Text("\n").join(lines), w)


class DataScreen(ResearchScreen):
    """Fetch one blob per (function, symbol) on a worker, cache it, draw it."""

    SCROLL = True
    SWAP = ""

    def make_body(self) -> Widget:
        return DataBody(self, id="data-body")

    def key(self) -> tuple[str, str]:
        return (self.FUNC, (self.sec.yahoo or self.sec.ticker) + self.variant())

    def variant(self) -> str:
        return ""

    def on_mount(self) -> None:
        super().on_mount()
        self.load()

    def load(self) -> None:
        k = self.key()
        got = _CACHE.get(k)
        if got and got[1] is not None and time.monotonic() - got[0] < TTL:
            self.paint()
            return
        if self.app.demo:
            _CACHE[k] = (time.monotonic(), self.demo(), "")
            self.paint()
            return
        self._fetch(k, self.sec.yahoo or self.sec.ticker)
        self.paint()

    @work(thread=True, group="data")
    def _fetch(self, k: tuple[str, str], symbol: str) -> None:
        try:
            blob, err = self.fetch(symbol), ""
            if not blob:
                blob, err = None, "no data"
        except Exception:
            blob, err = None, "no data"
        old = _CACHE.get(k)
        if blob is None and old and old[1] is not None:
            _CACHE[k] = (old[0], old[1], "stale")
        else:
            _CACHE[k] = (time.monotonic(), blob, err)
        self.app.call_from_thread(self.paint)

    def data(self) -> tuple[object | None, str]:
        got = _CACHE.get(self.key())
        return (None, "loading…") if got is None else (got[1], got[2])

    def fetch(self, symbol: str):  # worker thread
        raise NotImplementedError

    def demo(self):
        raise NotImplementedError

    def draw(self, data, w: int, h: int) -> Text:
        raise NotImplementedError

    def action_swap(self) -> None:
        if self.SWAP:
            self.app.open_research(self.SWAP, self.sec, switch=True)

    def hints(self) -> list[tuple[str, str]]:
        h = [("↑↓ j k", "scroll")] if self.SCROLL else []
        if self.SWAP:
            h.append(("tab", self.SWAP))
        return h + [("a-z", "command"), ("esc", "back")]


def section(title: str, w: int, right: str = "") -> Text:
    t = Text(no_wrap=True)
    t.append(f" {title} ", _st(P.MUTED, None, True))
    t.append("─" * max(0, w - len(title) - 3 - len(right) - (1 if right else 0)), _st("#1a1f28"))
    if right:
        t.append(" " + right, _st(P.DIM))
    return t


# ---------------------------------------------------------------- HIVG


class HivgScreen(DataScreen):
    FUNC = "HIVG"
    SWAP = "SKEW"
    SCROLL = False

    def fetch(self, symbol: str):
        from . import fund as F
        from . import record as R

        opt = {"^GSPC": "^SPX"}.get(symbol, symbol)  # index options live under ^SPX
        dates, closes = F.fetch_daily(symbol)
        blob = {"dates": dates, "closes": closes, "iv_hist": R.history(opt) or R.history(symbol), "iv_now": None}
        _CACHE[self.key()] = (time.monotonic(), blob, "")  # draw realised vol now, implied when ready
        self.app.call_from_thread(self.paint)
        try:
            snap = R.snapshot(opt)
            blob["iv_now"] = snap["atm30"] if snap else None
        except Exception:
            pass
        return blob

    def demo(self):
        rnd = random.Random(self.sec.ticker)
        n = 500
        d0 = date.today() - timedelta(days=int(n * 1.45))
        dates, closes, px, vol = [], [], 100.0, 0.35
        for i in range(n):
            vol = max(0.15, min(0.9, vol + rnd.gauss(0, 0.01)))
            px *= math.exp(rnd.gauss(0, vol / math.sqrt(252)))
            dates.append(d0 + timedelta(days=int(i * 1.45)))
            closes.append(px)
        iv = [(dates[-k].isoformat(), 0.42 + rnd.gauss(0, 0.02), None) for k in (25, 18, 12, 6, 1)]
        return {"dates": dates, "closes": closes, "iv_hist": iv, "iv_now": 0.41}

    def calc(self, data) -> dict:
        closes = data["closes"]
        rv20 = A.rolling_realised(closes, 20)
        rv60 = A.rolling_realised(closes, 60)
        windows = {n: A.realised_vol(A.log_returns(closes[-(n + 1):])) for n in (10, 20, 60, 120, 252)}
        iv_hist = [(date.fromisoformat(d), v) for d, v, _ in data["iv_hist"] if v]
        iv_now = data.get("iv_now")
        iv = iv_now if iv_now else (iv_hist[-1][1] if iv_hist else None)
        rv_pct = A.percentile_rank([x for x in rv20[-252:] if x is not None], rv20[-1]) if rv20[-1] else None
        return {"rv20": rv20, "rv60": rv60, "windows": windows, "iv_hist": iv_hist, "iv": iv, "rv_pct": rv_pct}

    def chips(self, room: int) -> Text:
        data, _ = self.data()
        if not data:
            return Text()
        c = self.calc(data)
        rv20, rv60, iv = c["rv20"][-1], c["rv60"][-1], c["iv"]
        items = [chip("RV20", pctf(rv20)), chip("RV60", pctf(rv60))]
        if iv:
            items.append(chip("IV30", pctf(iv), P.ACCENT))
            if rv20:
                sp = iv - rv20
                items.append(chip("IV−RV", f"{sp * 100:+.0f}", GOOD if sp > 0 else BAD))
        if c["rv_pct"] is not None:
            items.append(chip("RV20 pctl 1y", f"{c['rv_pct'] * 100:.0f}"))
        items.append(chip("IV hist", f"{len(c['iv_hist'])}d", P.MUTED))
        return chips_row(items, room)

    def draw(self, data, w: int, h: int) -> Text:
        c = self.calc(data)
        dates = data["dates"]
        n = min(len(dates), 252)
        dts = dates[-n:]
        idx = {d: i for i, d in enumerate(dts)}
        iv_pts: list[float | None] = [None] * n
        for d, v in c["iv_hist"]:
            j = idx.get(d)
            if j is None:  # recorded on a non-trading day: nearest earlier session
                j = max((i for i, x in enumerate(dts) if x <= d), default=None)
            if j is not None:
                iv_pts[j] = v
        if data.get("iv_now"):
            iv_pts[-1] = data["iv_now"]
        out = Text(no_wrap=True)
        legend = Text(no_wrap=True)
        legend.append(" ━ RV20", _st(P.CALL))
        legend.append("   ━ RV60", _st(P.MUTED))
        legend.append("   ● IV30 ATM", _st(P.ACCENT))
        if not c["iv_hist"] and not data.get("iv_now"):
            legend.append("   implied: loading…" if not self.app.demo else "", _st(P.DIM))
        out.append_text(legend)
        out.append("\n")
        bars_h = 7 if h >= 26 else 0
        ch_h = max(5, h - 2 - bars_h)
        labels = []
        last_m = None
        for i, d in enumerate(dts):
            if d.month != last_m and d.day <= 7:
                labels.append((i, d.strftime("%b")))
                last_m = d.month
        chart = line_chart(w, ch_h, [(c["rv60"][-n:], P.MUTED, False), (c["rv20"][-n:], P.CALL, False),
                                     (iv_pts, P.ACCENT, True)],
                           y_fmt=lambda v: f"{v * 100:.0f}%", x_labels=labels, n_points=n)
        out.append_text(chart)
        if bars_h:
            out.append("\n\n")
            out.append_text(section("REALISED BY WINDOW", w, "vs IV30 ┃"))
            out.append("\n")
            iv = c["iv"]
            vals = [v for v in c["windows"].values() if v] + ([iv] if iv else [])
            mx = max(vals) * 1.1 if vals else 1
            bw = max(10, min(w - 22, 70))
            for n_, v in c["windows"].items():
                row = Text(no_wrap=True)
                row.append(f" {n_:>4}d ", _st(P.DIM))
                bar = hbar((v or 0) / mx, bw, _lerp_hex(P.CALL, P.PANEL, 0.35))
                if iv:  # IV marker drawn over the bar
                    pos = min(bw - 1, round(iv / mx * bw))
                    inside = pos < round((v or 0) / mx * bw)
                    bar = bar[:pos] + Text("┃", _st(P.ACCENT, _lerp_hex(P.CALL, P.PANEL, 0.35) if inside
                                                   else P.RAISED)) + bar[pos + 1:]
                row.append_text(bar)
                row.append(f" {pctf(v):>5}", _st(P.TEXT))
                if iv and v:
                    row.append(f" {(iv - v) * 100:+4.0f}", _st(GOOD if iv > v else BAD))
                out.append_text(row)
                out.append("\n")
        return out


# ---------------------------------------------------------------- DES


class DesScreen(DataScreen):
    FUNC = "DES"
    SWAP = "FA"

    def fetch(self, symbol: str):
        from . import fund as F

        return F.fetch_des(symbol)

    def demo(self):
        s = self.sec
        rnd = random.Random(s.ticker)
        return {"longName": s.name, "sector": "Technology", "industry": s.sector or "Semiconductors",
                "country": "United States", "fullTimeEmployees": 36000, "exchange": s.exchange,
                "marketCap": s.mkt_cap or 1e11, "enterpriseValue": (s.mkt_cap or 1e11) * 0.98,
                "trailingPE": s.pe or 30, "forwardPE": (s.pe or 30) * 0.7, "trailingPegRatio": 1.1,
                "priceToSalesTrailing12Months": 20, "priceToBook": 30, "enterpriseToEbitda": 35,
                "grossMargins": 0.72, "operatingMargins": 0.55, "profitMargins": 0.5, "returnOnEquity": 0.9,
                "returnOnAssets": 0.5, "revenueGrowth": 0.6, "earningsGrowth": 0.7, "totalCash": 5e10,
                "totalDebt": 1e10, "debtToEquity": 15, "currentRatio": 4.2, "freeCashflow": 6e10,
                "trailingEps": 4.1, "forwardEps": 6.0, "trailingAnnualDividendYield": 0.001, "payoutRatio": 0.02,
                "beta": 1.8, "fiftyTwoWeekLow": s.last * 0.7, "fiftyTwoWeekHigh": s.last * 1.15,
                "averageVolume": s.avg_volume or 2e8, "sharesOutstanding": 2.4e10, "floatShares": 2.3e10,
                "shortPercentOfFloat": 0.012 + rnd.random() * 0.02, "shortRatio": 1.2,
                "heldPercentInsiders": 0.04, "heldPercentInstitutions": 0.68, "currentPrice": s.last,
                "longBusinessSummary": s.summary or D.DESCRIPTIONS.get(s.ticker, "")}

    def chips(self, room: int) -> Text:
        data, _ = self.data()
        if not data:
            return Text()
        items = [chip("", data.get("sector") or "–", P.TEXT), chip("", data.get("industry") or "–", P.MUTED)]
        if data.get("marketCap"):
            items.append(chip("MKT CAP", big(data["marketCap"], True), P.ACCENT))
        if data.get("fullTimeEmployees"):
            items.append(chip("STAFF", big(data["fullTimeEmployees"])))
        return chips_row(items, room)

    def draw(self, d, w: int, h: int) -> Text:
        price = d.get("currentPrice") or d.get("regularMarketPrice") or self.sec.last
        ncol = 3 if w >= 150 else 2 if w >= 90 else 1
        gap = 3
        cw = (w - gap * (ncol - 1)) // ncol

        def kv(label: str, value: str, extra: Text | None = None, col: str = P.TEXT) -> Text:
            t = Text(no_wrap=True)
            vw = 9
            t.append(f" {label:<14}", _st(P.DIM))
            t.append(f"{value:>{vw}}", _st(col))
            if extra is not None:
                t.append(" ")
                t.append_text(extra)
            return t

        bw = max(4, cw - 27)

        def pbar(x: float | None, colour: str = P.CALL, scale: float = 1.0) -> Text:
            return hbar(max(0.0, (x or 0) / scale), bw, _lerp_hex(colour, P.PANEL, 0.3))

        lo52, hi52 = d.get("fiftyTwoWeekLow"), d.get("fiftyTwoWeekHigh")
        cards = [
            ("VALUATION", [
                kv("P/E ttm", f"{d['trailingPE']:.1f}" if d.get("trailingPE") else "–"),
                kv("P/E fwd", f"{d['forwardPE']:.1f}" if d.get("forwardPE") else "–",
                   Text("▼", _st(GOOD)) if d.get("forwardPE") and d.get("trailingPE") and
                   d["forwardPE"] < d["trailingPE"] else None),
                kv("PEG", f"{(d.get('trailingPegRatio') or d.get('pegRatio') or 0):.2f}"
                   if (d.get("trailingPegRatio") or d.get("pegRatio")) else "–"),
                kv("EV/EBITDA", f"{d['enterpriseToEbitda']:.1f}" if d.get("enterpriseToEbitda") else "–"),
                kv("P/S", f"{d['priceToSalesTrailing12Months']:.1f}" if d.get("priceToSalesTrailing12Months") else "–"),
                kv("P/B", f"{d['priceToBook']:.1f}" if d.get("priceToBook") else "–"),
                kv("EV", big(d.get("enterpriseValue"), True)),
            ]),
            ("PROFITABILITY", [
                kv("Gross margin", pctf(d.get("grossMargins")), pbar(d.get("grossMargins"))),
                kv("Op margin", pctf(d.get("operatingMargins")), pbar(d.get("operatingMargins"))),
                kv("Net margin", pctf(d.get("profitMargins")), pbar(d.get("profitMargins"))),
                kv("ROE", pctf(d.get("returnOnEquity")), pbar(d.get("returnOnEquity"), GOOD)),
                kv("Rev growth", pctf(d.get("revenueGrowth"), 0, True),
                   Text(*arrow(d.get("revenueGrowth")))),
                kv("EPS growth", pctf(d.get("earningsGrowth"), 0, True), Text(*arrow(d.get("earningsGrowth")))),
                kv("FCF", big(d.get("freeCashflow"), True)),
            ]),
            ("BALANCE & PAYOUT", [
                kv("Cash", big(d.get("totalCash"), True)),
                kv("Debt", big(d.get("totalDebt"), True),
                   pbar((d.get("totalDebt") or 0) / max(1, (d.get("totalDebt") or 0) + (d.get("totalCash") or 0)), BAD)),
                kv("Debt/Equity", f"{d['debtToEquity'] / 100:.2f}" if d.get("debtToEquity") is not None else "–"),
                kv("Current ratio", f"{d['currentRatio']:.1f}" if d.get("currentRatio") else "–"),
                kv("EPS ttm / fwd", f"{d.get('trailingEps') or 0:.2f}/{d.get('forwardEps') or 0:.2f}"),
                kv("Div yield", pctf(d.get("trailingAnnualDividendYield"), 2)),
                kv("Beta", f"{d['beta']:.2f}" if d.get("beta") else "–"),
            ]),
            ("TRADING", [
                kv("52w range", f"{price:,.2f}" if price else "–",
                   range_bar(lo52, hi52, [(price, "┃", P.ACCENT)], bw) if lo52 and hi52 else None),
                kv("", f"{lo52 or 0:,.0f}–{hi52 or 0:,.0f}", None, P.DIM),
                kv("Avg volume", big(d.get("averageVolume"))),
                kv("Shares out", big(d.get("sharesOutstanding"))),
                kv("Float", big(d.get("floatShares"))),
                kv("Short % float", pctf(d.get("shortPercentOfFloat"), 1), pbar(d.get("shortPercentOfFloat"), BAD, 0.2)),
                kv("Institutions", pctf(d.get("heldPercentInstitutions")), pbar(d.get("heldPercentInstitutions"), P.MUTED)),
            ]),
        ]
        out = Text(no_wrap=True)
        for start in range(0, len(cards), ncol):
            group = cards[start:start + ncol]
            blocks = []
            for title, rows in group:
                b = [section(title, cw)] + rows
                blocks.append(b)
            height = max(len(b) for b in blocks)
            for i in range(height):
                line = Text(no_wrap=True)
                for j, b in enumerate(blocks):
                    cell = crop(b[i], cw) if i < len(b) else Text("")
                    line.append_text(cell)
                    line.append(" " * (cw - cell.cell_len + (gap if j < len(blocks) - 1 else 0)))
                out.append_text(line)
                out.append("\n")
            out.append("\n")
        summary = d.get("longBusinessSummary") or ""
        if summary:
            out.append_text(section("BUSINESS", w))
            out.append("\n")
            for ln in textwrap.wrap(summary, max(20, w - 2)):
                out.append(" " + ln + "\n", _st(P.MUTED))
        return out


# ---------------------------------------------------------------- FA


UP_IS_BAD = {"Cost of revenue", "Total debt", "Net debt", "Total liabilities", "Shares out", "SBC"}


class FaScreen(DataScreen):
    FUNC = "FA"
    SWAP = "DES"
    STMTS = ["IS", "BS", "CF"]
    NAMES = {"IS": "INCOME", "BS": "BALANCE SHEET", "CF": "CASH FLOW"}
    BINDINGS = DataScreen.BINDINGS + [
        Binding("left_square_bracket", "stmt(-1)", show=False),
        Binding("right_square_bracket", "stmt(1)", show=False),
        Binding("p", "period", show=False),
    ]

    def __init__(self, sec: D.Security) -> None:
        self.stmt = 0
        self.quarterly = False
        super().__init__(sec)

    def body_keys(self) -> str:
        return "jkp"

    def variant(self) -> str:
        return ":Q" if self.quarterly else ":A"

    def action_stmt(self, d: int) -> None:
        self.stmt = (self.stmt + d) % 3
        self.paint()

    def action_period(self) -> None:
        self.quarterly = not self.quarterly
        self.load()

    def hints(self) -> list[tuple[str, str]]:
        return [("[ ]", "statement"), ("p", "annual/quarterly")] + super().hints()

    def fetch(self, symbol: str):
        from . import fund as F

        return F.fetch_fa(symbol, self.quarterly)

    def demo(self):
        rnd = random.Random(self.sec.ticker + self.variant())
        n = 5 if self.quarterly else 4
        today = date.today()
        periods = [today - timedelta(days=(91 if self.quarterly else 365) * (n - i)) for i in range(n)]
        out = {}
        from .fund import STATEMENTS

        for key, items in STATEMENTS.items():
            rows = []
            base = 1e10 * (1 + rnd.random())
            share = {"Revenue": 1, "Cost of revenue": 0.3, "Gross profit": 0.7, "R&D": 0.12, "SG&A": 0.04,
                     "Operating income": 0.54, "EBITDA": 0.57, "Net income": 0.48, "EPS (diluted)": 1e-10}
            g = 1 + rnd.uniform(0.1, 0.5)
            for _, label in items:
                b = base * share.get(label, 0.2 + rnd.random())
                gi = g * (1 + rnd.uniform(-0.05, 0.05))
                vals = [b * gi ** i * (-1 if label in ("Capex", "Buybacks", "Dividends") else 1) for i in range(n)]
                rows.append((label, vals))
            out[key] = {"periods": periods, "rows": rows}
        return out

    def chips(self, room: int) -> Text:
        items = []
        for i, k in enumerate(self.STMTS):
            sel = i == self.stmt
            t = Text(f" {self.NAMES[k]} ", _st(P.BG, P.ACCENT, True) if sel else _st(P.DIM, P.RAISED))
            items.append(t)
        items.append(chip("", "QUARTERLY" if self.quarterly else "ANNUAL", P.MUTED))
        return chips_row(items, room)

    def draw(self, data, w: int, h: int) -> Text:
        key = self.STMTS[self.stmt]
        st = data.get(key) or {"periods": [], "rows": []}
        periods, rows = st["periods"], list(st["rows"])
        # Yahoo pads the oldest period with a few stray fields: drop leading periods under half filled
        while len(periods) > 2 and sum(v[0] is not None for _, v in rows) * 2 < len(rows):
            periods, rows = periods[1:], [(lab, v[1:]) for lab, v in rows]
        back = 4 if self.quarterly and len(periods) >= 5 else 1  # quarterly: same quarter last year
        out = Text(no_wrap=True)
        if not periods:
            out.append("  no data", _st(P.DIM))
            return out
        if key == "IS":
            rev = dict(rows).get("Revenue")
            if rev:
                for src, lab in (("Gross profit", "Gross margin"), ("Operating income", "Op margin"),
                                 ("Net income", "Net margin")):
                    part = dict(rows).get(src)
                    if part:
                        rows.append((lab, [A.margin(p, r) for p, r in zip(part, rev)]))
        lab_w, trend_w, yoy_w = 18, len(periods) + 2, 9
        col_w = max(9, min(14, (w - lab_w - trend_w - yoy_w - 2) // len(periods)))
        hdr = Text(no_wrap=True)
        hdr.append(" " * lab_w)
        fmt = "%b %y" if self.quarterly else "FY%y"
        for p_ in periods:
            hdr.append(p_.strftime(fmt).rjust(col_w), _st(P.DIM))
        hdr.append("  " + "trend".ljust(trend_w), _st(P.DIM))
        hdr.append(("QoQ" if back == 1 and self.quarterly else "YoY").rjust(yoy_w), _st(P.DIM))
        out.append_text(hdr)
        out.append("\n")
        for label, vals in rows:
            is_pct = label.endswith("margin")
            is_eps = label.startswith("EPS")
            row = Text(no_wrap=True)
            row.append(f" {label:<{lab_w - 1}}", _st(P.MUTED if is_pct else P.TEXT, None, label in
                                                    ("Revenue", "Net income", "Free CF", "Total assets")))
            for v in vals:
                if is_pct:
                    s = pctf(v, 1)
                    tint = _lerp_hex(GOOD, P.PANEL, 1 - 0.3 * min(1.0, v)) if v and v > 0 else None
                    row.append(s.rjust(col_w), _st(P.MUTED, tint))
                else:
                    s = "–" if v is None else (f"{v:.2f}" if is_eps else big(v))
                    row.append(s.rjust(col_w), _st(BAD if v is not None and v < 0 else P.TEXT))
            row.append("  ")
            row.append_text(spark_bars(vals, P.MUTED if is_pct else P.CALL))
            row.append(" " * (trend_w - len(vals)))
            g = A.growth(vals[-1], vals[-1 - back]) if len(vals) > back and not is_pct else None
            if is_pct and len(vals) > back and vals[-1] is not None and vals[-1 - back] is not None:
                diff = vals[-1] - vals[-1 - back]
                a, col = arrow(diff)
                row.append(f"{diff * 100:+.1f}pt".rjust(yoy_w - 2), _st(col))
                row.append(" " + a, _st(col))
            else:
                a, col = arrow(g)
                if label in UP_IS_BAD and g:
                    col = BAD if g > 0 else GOOD
                row.append(pctf(g, 0, True).rjust(yoy_w - 2), _st(col if g is not None else P.DIM))
                row.append(" " + a, _st(col))
            out.append_text(row)
            out.append("\n")
        return out


# ---------------------------------------------------------------- EE


PERIOD_NAMES = {"0q": "this quarter", "+1q": "next quarter", "0y": "this year", "+1y": "next year"}


class EeScreen(DataScreen):
    FUNC = "EE"
    SWAP = "ANR"

    def fetch(self, symbol: str):
        from . import fund as F

        return F.fetch_ee(symbol)

    def demo(self):
        rnd = random.Random(self.sec.ticker)
        base = 1.5 + rnd.random()
        eps = [{"period": p, "avg": base * m, "low": base * m * 0.9, "high": base * m * 1.12, "yearAgoEps": base * m * 0.6,
                "numberOfAnalysts": 40, "growth": 0.6} for p, m in (("0q", 1), ("+1q", 1.1), ("0y", 4), ("+1y", 6))]
        rev = [{"period": e["period"], "avg": e["avg"] * 4e10, "low": e["low"] * 4e10, "high": e["high"] * 4e10,
                "yearAgoRevenue": e["yearAgoEps"] * 4e10, "numberOfAnalysts": 40, "growth": 0.6} for e in eps]
        trend = [{"period": e["period"], "current": e["avg"], "7daysAgo": e["avg"] * 0.99, "30daysAgo": e["avg"] * 0.97,
                  "60daysAgo": e["avg"] * 0.93, "90daysAgo": e["avg"] * 0.9} for e in eps]
        hist = [{"quarter": date.today() - timedelta(days=91 * (4 - i)), "epsActual": base * (0.7 + 0.1 * i),
                 "epsEstimate": base * (0.68 + 0.1 * i)} for i in range(4)]
        return {"eps": eps, "rev": rev, "trend": trend, "history": hist, "next": date.today() + timedelta(days=30)}

    def chips(self, room: int) -> Text:
        data, _ = self.data()
        if not data:
            return Text()
        items = []
        nxt = data.get("next")
        if nxt:
            days = (nxt - date.today()).days
            items.append(chip("EARNINGS", f"{nxt.strftime('%d %b').lstrip('0')} · {days}d", P.ACCENT))
        eps0 = next((e for e in data["eps"] if e.get("period") == "0q"), None)
        if eps0 and eps0.get("avg"):
            items.append(chip("EPS est", f"{eps0['avg']:.2f}"))
            if eps0.get("growth") is not None:
                g = eps0["growth"]
                items.append(chip("y/y", pctf(g, 0, True), GOOD if g > 0 else BAD))
        beats = [A.surprise(r.get("epsActual"), r.get("epsEstimate")) for r in data["history"]]
        beats = [b for b in beats if b is not None]
        if beats:
            items.append(chip("beats", f"{sum(1 for b in beats if b > 0)}/{len(beats)}",
                              GOOD if all(b > 0 for b in beats) else P.TEXT))
        return chips_row(items, room)

    def _est_block(self, title: str, rows: list[dict], trend: dict, money: bool, w: int) -> Text:
        out = Text(no_wrap=True)
        out.append_text(section(title, w, "low ━●━ high · │ year ago" + (" · 90d revision" if trend else "")))
        out.append("\n")
        bw = max(10, min(w - 62, 60))
        vals = [v for r in rows for v in (r.get("low"), r.get("high"), r.get("yearAgoEps") or r.get("yearAgoRevenue"))
                if v]
        if not vals:
            out.append("  –\n", _st(P.DIM))
            return out
        for r in rows:
            p = r.get("period")
            ago = r.get("yearAgoEps") if not money else r.get("yearAgoRevenue")
            lo_, hi_, avg = r.get("low"), r.get("high"), r.get("avg")
            line = Text(no_wrap=True)
            line.append(f" {PERIOD_NAMES.get(p, p):<14}", _st(P.MUTED))
            line.append((big(avg, True) if money else f"{avg:.2f}" if avg else "–").rjust(9), _st(P.TEXT, None, True))
            g = r.get("growth")
            a, col = arrow(g)
            line.append(f" {a}{pctf(g, 0, True):>6}", _st(col))
            line.append("   ")
            # range bar scaled within the row's own low..high, widened to include year-ago
            lo_r = min(x for x in (lo_, ago, avg) if x)
            hi_r = max(x for x in (hi_, ago, avg) if x)
            pad = (hi_r - lo_r) * 0.08 or abs(hi_r) * 0.02
            marks = []
            if lo_ and hi_:
                i0 = round((lo_ - lo_r + pad) / (hi_r - lo_r + 2 * pad) * (bw - 1))
                i1 = round((hi_ - lo_r + pad) / (hi_r - lo_r + 2 * pad) * (bw - 1))
                for i in range(i0, i1 + 1):
                    marks.append((lo_r - pad + (hi_r - lo_r + 2 * pad) * i / (bw - 1), "━", P.CALL))
            if ago:
                marks.append((ago, "│", P.DIM))
            if avg:
                marks.append((avg, "●", P.ACCENT))
            line.append_text(range_bar(lo_r - pad, hi_r + pad, marks, bw, track=None))
            n_an = r.get("numberOfAnalysts")
            line.append(f" {int(n_an) if n_an else 0:>3}", _st(P.DIM))
            if trend:
                t = trend.get(p)
                if t:
                    seq = [t.get(k) for k in ("90daysAgo", "60daysAgo", "30daysAgo", "7daysAgo", "current")]
                    rev = A.growth(seq[-1], seq[0])
                    a, col = arrow(rev)
                    line.append("  ")
                    line.append_text(spark_bars([s - min(x for x in seq if x) * 0.98 if s else None for s in seq], col))
                    line.append(f" {a}{pctf(rev, 1, True)}", _st(col))
            out.append_text(line)
            out.append("\n")
        return out

    def draw(self, data, w: int, h: int) -> Text:
        trend = {t.get("period"): t for t in data.get("trend", [])}
        out = Text(no_wrap=True)
        out.append_text(self._est_block("EPS ESTIMATES", data["eps"], trend, False, w))
        out.append("\n")
        out.append_text(self._est_block("REVENUE ESTIMATES", data["rev"], {}, True, w))
        out.append("\n")
        out.append_text(section("EPS SURPRISES", w, "actual · estimate · miss ◀ ▶ beat"))
        out.append("\n")
        hist = [r for r in data["history"] if r.get("epsActual") is not None]
        sur = [A.surprise(r.get("epsActual"), r.get("epsEstimate")) for r in hist]
        mx = max([abs(x) for x in sur if x is not None] or [0.01]) or 0.01
        half = max(5, min((w - 40) // 2, 30))
        for r, sv in zip(hist, sur):
            q = r.get("quarter")
            act, est = r.get("epsActual"), r.get("epsEstimate")
            col = GOOD if sv and sv > 0 else BAD if sv and sv < 0 else P.MUTED
            line = Text(no_wrap=True)
            line.append(f" {q.strftime('%b %y') if hasattr(q, 'strftime') else q:<9}", _st(P.MUTED))
            line.append(f"{act:>7.2f}", _st(P.TEXT, None, True))
            line.append(f"{est:>7.2f}" if est is not None else " " * 7, _st(P.DIM))
            line.append(f" {pctf(sv, 1, True):>7} ", _st(col))
            n = round(abs(sv or 0) / mx * half)
            fill = _lerp_hex(col, P.PANEL, 0.25)
            if sv is not None and sv < 0:
                line.append(" " * (half - n), _st(None, P.RAISED))
                line.append(" " * n, _st(None, fill))
                line.append("│", _st(P.MUTED))
                line.append(" " * half, _st(None, P.RAISED))
            else:
                line.append(" " * half, _st(None, P.RAISED))
                line.append("│", _st(P.MUTED))
                line.append(" " * n, _st(None, fill))
                line.append(" " * (half - n), _st(None, P.RAISED))
            out.append_text(line)
            out.append("\n")
        return out


# ---------------------------------------------------------------- ANR


RATING_COLS = [("strongBuy", "#2fa874"), ("buy", "#5fcf9a"), ("hold", "#6b7383"), ("sell", "#e0707a"),
               ("strongSell", "#b0434e")]


class AnrScreen(DataScreen):
    FUNC = "ANR"
    SWAP = "EE"

    def fetch(self, symbol: str):
        from . import fund as F

        return F.fetch_anr(symbol)

    def demo(self):
        rnd = random.Random(self.sec.ticker)
        recs = [{"period": f"-{i}m" if i else "0m", "strongBuy": 10 + i, "buy": 40 - i, "hold": 6, "sell": 1,
                 "strongSell": 0} for i in range(4)]
        p = self.sec.last
        acts = [{"date": date.today() - timedelta(days=4 * i), "firm": f"Broker {chr(65 + i)}",
                 "to": rnd.choice(["Buy", "Overweight", "Neutral"]), "from": "Buy",
                 "action": rnd.choice(["main", "up", "down", "init"]), "pt": p * (1.2 + rnd.random() * 0.4),
                 "pt_prev": p * (1.1 + rnd.random() * 0.4)} for i in range(12)]
        return {"recs": recs, "targets": {"current": p, "low": p * 0.8, "high": p * 2, "mean": p * 1.4,
                                          "median": p * 1.35}, "actions": acts}

    def _summary(self, data) -> tuple[dict, float | None]:
        now = next((r for r in data["recs"] if r.get("period") == "0m"), data["recs"][0] if data["recs"] else {})
        counts = {k: int(now.get(k) or 0) for k, _ in RATING_COLS}
        return counts, A.consensus_score(counts)

    def chips(self, room: int) -> Text:
        data, _ = self.data()
        if not data:
            return Text()
        counts, score = self._summary(data)
        lab = A.consensus_label(score)
        items = [chip("", lab, GOOD if score and score < 2.5 else BAD if score and score > 3.5 else P.TEXT),
                 chip("score", f"{score:.2f}" if score else "–"), chip("analysts", str(sum(counts.values())))]
        tg = data["targets"]
        up = A.upside(tg.get("mean"), tg.get("current") or self.sec.last)
        if up is not None:
            items.append(chip("PT mean", f"{tg['mean']:,.0f} {pctf(up, 0, True)}", GOOD if up > 0 else BAD))
        return chips_row(items, room)

    def draw(self, data, w: int, h: int) -> Text:
        out = Text(no_wrap=True)
        out.append_text(section("RATINGS", w, "strong buy · buy · hold · sell · strong sell"))
        out.append("\n")
        bw = max(10, w - 16)
        mx = max([sum(int(r.get(k) or 0) for k, _ in RATING_COLS) for r in data["recs"]] or [1]) or 1
        for r in data["recs"][:4]:
            line = Text(no_wrap=True)
            per = r.get("period", "")
            line.append(f" {'now' if per == '0m' else per.lstrip('-') + ' ago':<8}", _st(P.MUTED))
            used = 0
            for k, col in RATING_COLS:
                n = int(r.get(k) or 0)
                cells = round(n / mx * bw)
                if cells:
                    txt = str(n).center(cells) if cells >= len(str(n)) + 1 else " " * cells
                    line.append(txt, _st(P.BG, col, True))
                    used += cells
            line.append(" " * (bw - used))
            score = A.consensus_score({k: int(r.get(k) or 0) for k, _ in RATING_COLS})
            line.append(f" {score:.2f}" if score else "", _st(P.DIM))
            out.append_text(line)
            out.append("\n")
        out.append("\n")
        tg = data["targets"]
        price = tg.get("current") or self.sec.last
        lo_, hi_ = tg.get("low"), tg.get("high")
        if lo_ and hi_ and price:
            out.append_text(section("PRICE TARGETS", w, "┃ price   ● mean   ◆ median"))
            out.append("\n")
            lo_r, hi_r = min(lo_, price), max(hi_, price)
            pad = (hi_r - lo_r) * 0.04
            rbw = max(10, w - 4)
            marks = []
            for i in range(rbw):
                v = lo_r - pad + (hi_r - lo_r + 2 * pad) * i / (rbw - 1)
                if lo_ <= v <= hi_:
                    marks.append((v, "━", _lerp_hex(P.CALL, P.PANEL, 0.4)))
            marks += [(tg.get("median"), "◆", P.TEXT), (tg.get("mean"), "●", P.ACCENT), (price, "┃", P.TEXT)]
            line = Text("  ", no_wrap=True)
            line.append_text(range_bar(lo_r - pad, hi_r + pad, marks, rbw, track=None))
            out.append_text(line)
            out.append("\n")
            labels = [" "] * rbw

            def put(v: float | None, s: str) -> None:
                if v is None:
                    return
                i = round((v - lo_r + pad) / (hi_r - lo_r + 2 * pad) * (rbw - 1))
                i = max(0, min(rbw - len(s), i - len(s) // 2))
                if all(c == " " for c in labels[max(0, i - 1): i + len(s) + 1]):
                    labels[i: i + len(s)] = list(s)

            put(price, f"{price:,.0f}")
            put(tg.get("mean"), f"{tg['mean']:,.0f} {pctf(A.upside(tg.get('mean'), price), 0, True)}")
            put(lo_, f"{lo_:,.0f}")
            put(hi_, f"{hi_:,.0f}")
            out.append("  " + "".join(labels), _st(P.MUTED))
            out.append("\n\n")
        out.append_text(section("RECENT ACTIONS", w))
        out.append("\n")
        for a in data["actions"]:
            act = (a.get("action") or "").lower()
            g, col = {"up": ("▲", GOOD), "down": ("▼", BAD), "init": ("●", P.ACCENT)}.get(act, ("·", P.DIM))
            line = Text(no_wrap=True)
            d = a.get("date")
            line.append(f" {d.strftime('%d %b') if hasattr(d, 'strftime') else d:<8}", _st(P.DIM))
            line.append(f"{g} ", _st(col))
            line.append(f"{(a.get('firm') or '')[:22]:<23}", _st(P.TEXT))
            line.append(f"{(a.get('to') or '')[:14]:<15}", _st(col if act in ("up", "down", "init") else P.MUTED))
            pt, pp = a.get("pt"), a.get("pt_prev")
            if pt:
                pa, pcol = arrow(A.growth(pt, pp) if pp else None)
                line.append(f"{pp:>7,.0f} → " if pp else " " * 10, _st(P.DIM))
                line.append(f"{pt:>7,.0f}", _st(P.TEXT))
                line.append(f" {pa}", _st(pcol))
                up = A.upside(pt, price)
                if up is not None:
                    line.append(f" {pctf(up, 0, True):>6}", _st(GOOD if up > 0 else BAD))
            out.append_text(line)
            out.append("\n")
        return out
