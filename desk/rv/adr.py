"""ADR: ADR vs home-listing parity. parity = home price x shares per ADR x USD per local unit.

Premium today against its own 6-month history (z-score) is what a cross-listing desk trades; the raw
level is often structural (TSM's foreign-ownership cap, Indian banks' FII limits). Daily closes are
asynchronous: the home close can be many hours older than the ADR close, so the screen shows that gap.
"""

from __future__ import annotations

import math
import random
import time
from datetime import date, datetime, timedelta

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from .. import palette as P
from . import common as C
from . import feeds as F
from . import maths as M
from .common import st

# (ADR, home listing, home shares per ADR, home currency)
PAIRS = [
    ("TSM", "2330.TW", 5, "TWD"), ("BABA", "9988.HK", 8, "HKD"), ("JD", "9618.HK", 2, "HKD"),
    ("HSBC", "0005.HK", 5, "HKD"), ("SONY", "6758.T", 1, "JPY"), ("TM", "7203.T", 10, "JPY"),
    ("MUFG", "8306.T", 1, "JPY"), ("INFY", "INFY.NS", 1, "INR"), ("HDB", "HDFCBANK.NS", 3, "INR"),
    ("IBN", "ICICIBANK.NS", 2, "INR"), ("BHP", "BHP.AX", 2, "AUD"), ("ASML", "ASML.AS", 1, "EUR"),
    ("SAP", "SAP.DE", 1, "EUR"), ("NVO", "NOVO-B.CO", 1, "DKK"), ("SHEL", "SHEL.L", 2, "GBP"),
    ("BP", "BP.L", 6, "GBP"), ("RIO", "RIO.L", 1, "GBP"), ("UL", "ULVR.L", 1, "GBP"), ("AZN", "AZN.L", 1, "GBP"),
]
def fx_symbol(ccy: str) -> str:
    return f"{ccy}USD=X" if ccy in M.DIRECT_FX else f"{ccy}=X"


usd_per = M.usd_per_local


def _asof(series: list[tuple[str, float]], d: str) -> float | None:
    """Last close on or before ISO date d."""
    lo, hi, best = 0, len(series) - 1, None
    while lo <= hi:
        m = (lo + hi) // 2
        if series[m][0] <= d:
            best, lo = series[m][1], m + 1
        else:
            hi = m - 1
    return best


def build(closes: dict[str, list[tuple[str, float]]]) -> list[dict]:
    """Per pair: today's premium and its daily history (ADR close vs the home close and FX on or
    before that date)."""
    out = []
    for adr, home, ratio, ccy in PAIRS:
        a, hm, fx = closes.get(adr) or [], closes.get(home) or [], closes.get(fx_symbol(ccy)) or []
        if home.endswith(".L"):
            hm = [(d, v / 100.0) for d, v in hm]  # LSE quotes in pence
        row = {"adr": adr, "home": home, "ratio": ratio, "ccy": ccy, "hist": [], "dates": []}
        for d, px in a:
            h, f = _asof(hm, d), _asof(fx, d)
            if h and f:
                row["hist"].append(M.premium_bp(px, M.adr_parity(h, ratio, usd_per(ccy, f))))
                row["dates"].append(d)
        if a and hm and fx:
            row.update(adr_px=a[-1][1], adr_date=a[-1][0], home_px=hm[-1][1], home_date=hm[-1][0], fx=fx[-1][1],
                       parity=M.adr_parity(hm[-1][1], ratio, usd_per(ccy, fx[-1][1])))
            row["prem"] = M.premium_bp(row["adr_px"], row["parity"])
            base = row["hist"][-61:-1]
            row["mean"] = sum(base) / len(base) if base else None
            row["z"] = M.zscore(base, row["prem"])
        out.append(row)
    return out


def fetch() -> list[dict]:
    syms = sorted({p[0] for p in PAIRS} | {p[1] for p in PAIRS} | {fx_symbol(p[3]) for p in PAIRS})
    return build(F.daily_closes(syms, "1y"))


def demo() -> list[dict]:
    closes = {}
    start = date.today() - timedelta(days=260)
    days = [(start + timedelta(days=i)).isoformat() for i in range(260) if (start + timedelta(days=i)).weekday() < 5]
    for adr, home, ratio, ccy in PAIRS:
        rnd = random.Random(adr)
        fxq = {"TWD": 32.4, "HKD": 7.85, "JPY": 158.0, "INR": 84.0, "AUD": 0.69, "EUR": 1.12, "DKK": 6.6, "GBP": 1.33}[ccy]
        lvl = {"TSM": 900, "HDB": 400, "IBN": 200, "INFY": 100}.get(adr, 0)
        h, prem, fx_s = 100.0, lvl, []
        hs, ad = [], []
        for d in days:
            h *= math.exp(rnd.gauss(0, 0.015))
            prem = 0.95 * prem + 0.05 * lvl + rnd.gauss(0, 25)
            hs.append((d, h * (100 if home.endswith(".L") else 1)))
            ad.append((d, h * ratio * usd_per(ccy, fxq) * (1 + prem / 1e4)))
            fx_s.append((d, fxq))
        closes[adr], closes[home], closes[fx_symbol(ccy)] = ad, hs, fx_s
    return build(closes)


def _range_bar(hist: list[float], mean: float | None, w: int) -> Text:
    """Where today's premium sits in its 1y range: a dim rail, the 60d average tick, today as a dot."""
    t = Text(no_wrap=True)
    if len(hist) < 10:
        return t.append(" " * w)
    lo, hi = min(hist), max(hist)
    pos = lambda v: max(0, min(w - 1, round((v - lo) / (hi - lo) * (w - 1)))) if hi > lo else w // 2  # noqa: E731
    cells = ["─"] * w
    styles = [st(P.GRID)] * w
    if mean is not None:
        cells[pos(mean)], styles[pos(mean)] = "┼", st(P.MUTED)
    p = pos(hist[-1])
    x = p / (w - 1) if w > 1 else 0.5
    cells[p], styles[p] = "●", st(C.RICH if x > 0.8 else C.CHEAP if x < 0.2 else P.ACCENT, None, True)
    for g, s_ in zip(cells, styles):
        t.append(g, s_)
    return t


class AdrBody(Widget, can_focus=True):
    BINDINGS = [Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False)]

    def __init__(self, scr: "AdrScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def action_move(self, d: int) -> None:
        self.scr.cur = max(0, min(len(PAIRS) - 1, self.scr.cur + d))
        self.scr.paint()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        rows, err, _ = self.scr.got("adr", 900)
        if rows is None:
            return C.lines([Text(""), C.dim("no data" if err else "loading ADRs and home listings…")], w)
        chart_h = max(0, h - len(rows) - 2)
        table = self._table(rows, w, h - (chart_h + 1 if chart_h >= 6 else 0))
        if chart_h >= 6:
            table += [Text("─" * w, st(C.GUIDE))] + self._chart(rows[self.scr.cur], w, chart_h)
        return C.lines(table, w)

    def _table(self, rows: list[dict], w: int, h: int) -> list[Text]:
        wide, narrow = w >= 150, w < 110
        num = 9
        home_w = 0 if narrow else 13
        avg_w = 0 if narrow else 8
        spark_w = 26 if wide else 0
        fixed = 2 + 6 + home_w + 4 + 2 * num + 9 + avg_w + 6 + spark_w + 12
        z_half = max(4, min(12, (w - fixed) // 2))
        hdr = Text(no_wrap=True)
        hdr.append("  " + "ADR".ljust(6) + ("HOME".ljust(home_w) if home_w else "") + "×".rjust(3) + " ", st(P.DIM))
        hdr.append("ADR $".rjust(num) + "PARITY $".rjust(num), st(P.DIM))
        hdr.append("PREM bp".rjust(9) + ("60d avg".rjust(avg_w) if avg_w else "") + "  ", st(P.DIM))
        hdr.append("CHEAP".ljust(z_half) + " " + "RICH".rjust(z_half) + " " * 6, st(P.DIM))
        if spark_w:
            hdr.append("  " + "1y low · avg · high".center(spark_w), st(P.DIM))
        hdr.append("  home", st(P.DIM))
        out = [hdr]
        now = datetime.now(C.session("SPY")[0])
        us_t = now if C.is_open("SPY") else C.last_close("SPY", now)
        for i, r in enumerate(rows):
            sel = i == self.scr.cur
            bg = P.SELECT_BG if sel else None
            t = Text(no_wrap=True)
            t.append("▸ " if sel else "  ", st(P.ACCENT, bg))
            t.append(r["adr"].ljust(6), st(P.ACCENT if sel else P.TEXT, bg, True))
            if home_w:
                t.append(r["home"].ljust(home_w), st(P.MUTED, bg))
            t.append(f"{r['ratio']:g}".rjust(3) + " ", st(P.DIM, bg))
            if "prem" not in r:
                t.append("no data".rjust(num), st(P.DIM, bg))
                out.append(t)
                continue
            t.append(C.px(r["adr_px"]).rjust(num), st(P.TEXT, bg))
            t.append(C.px(r["parity"]).rjust(num), st(P.MUTED, bg))
            z = r.get("z")
            col = P.TEXT if z is None or abs(z) < 1 else C.RICH if z > 0 else C.CHEAP
            t.append(C.signed(r["prem"]).rjust(9), st(col, bg, True))
            t.append(C.signed(r.get("mean")).rjust(avg_w)[:avg_w] + "  ", st(P.DIM, bg))
            if z is None:
                t.append(" " * (2 * z_half + 1), st(None, bg))
            else:
                t.append_text(C.dbar(z, 3.0, z_half, C.RICH, C.CHEAP, thin=True))
                t.append(f"{z:+.1f}σ".replace("-", "−").rjust(6), st(col, bg))
            if spark_w:
                t.append("  ")
                t.append_text(_range_bar(r["hist"], r.get("mean"), spark_w))
            t.append("  ")
            if self.scr.app.demo:
                t.append("demo", st(P.DIM))
            elif C.is_open(r["home"]):
                t.append("open", st(P.ACCENT))
            else:
                gap = (us_t - C.last_close(r["home"], now)).total_seconds() / 3600
                stale = r.get("home_date") and r.get("adr_date") and r["home_date"] < r["adr_date"]
                lab = f"{gap:.0f}h old" if narrow else f"closed {gap:.0f}h"
                t.append(lab if gap >= 1 else "closed", st(P.ACCENT if stale else P.DIM))
            out.append(t)
        return out[: max(1, h)]

    def _chart(self, r: dict, w: int, h: int) -> list[Text]:
        """Premium history (bp) as columns around its mean: above = ADR richer than usual."""
        hist = r.get("hist") or []
        title = Text(no_wrap=True)
        title.append(f" {r['adr']} ", st(P.BG, P.ACCENT, True))
        title.append(f"  vs {r['home']} ×{r['ratio']:g} in {r['ccy']} · premium bp around its average", st(P.MUTED))
        if len(hist) < 10:
            return [title, C.dim("not enough history")]
        lab_w = 7
        pw = w - lab_w - 1
        vals = hist[-pw:]
        mean = sum(vals) / len(vals)
        lo, hi = min(vals), max(vals)
        span = max(hi - mean, mean - lo, 1.0)
        ph = h - 2
        mid = ph // 2
        out = [title]
        for row in range(ph):
            t = Text(no_wrap=True)
            if row == 0:
                lab = f"{mean + span:+.0f}"
            elif row == mid:
                lab = f"{mean:+.0f}"
            elif row == ph - 1:
                lab = f"{mean - span:+.0f}"
            else:
                lab = ""
            t.append(lab.replace("-", "−").rjust(lab_w - 1) + " ", st(P.ACCENT if row == mid else P.DIM))
            for c, v in enumerate(vals):
                dv = (v - mean) / span * (ph / 2)  # cells above (+) / below (-) the mean row
                last = c == len(vals) - 1
                if dv >= 0:
                    fill = dv - (mid - row) + 0.5 if row <= mid else 0
                else:
                    fill = (-dv) - (row - mid) + 0.5 if row >= mid else 0
                col = P.ACCENT if last else (C.lerp(C.RICH, P.PANEL, 0.35) if dv >= 0 else C.lerp(C.CHEAP, P.PANEL, 0.35))
                if fill >= 1:
                    t.append("█", st(col))
                elif fill > 0:
                    t.append("▄" if (dv >= 0) else "▀", st(col))
                elif row == mid:
                    t.append("─", st(C.GUIDE))
                else:
                    t.append(" ")
            out.append(t)
        foot = Text(" " * lab_w, no_wrap=True)
        d = r.get("dates") or []
        if d:
            first = d[-len(vals)]
            foot.append(first.ljust(pw - 10) + d[-1], st(P.DIM))
        out.append(foot)
        return out


class AdrScreen(C.LensScreen):
    FUNC = "ADR"

    def __init__(self, sec) -> None:
        sym = (sec.yahoo or sec.ticker).upper()
        self.cur = next((i for i, p in enumerate(PAIRS) if sym in (p[0], p[1])), 0)
        super().__init__(sec)

    def make_body(self) -> Widget:
        return AdrBody(self, id="adr")

    def title_text(self) -> Text:
        return Text("  ADR vs home listing", st(P.MUTED))

    def hints(self):
        return [("↑↓ j k", "pair"), ("a-z", "command"), ("esc", "back")]

    def on_mount(self) -> None:
        super().on_mount()
        if self.app.demo:
            C.CACHE["adr"] = (time.monotonic(), demo(), "")
        else:
            self.want("adr", fetch, 900)
        self.paint()

    def chips(self, room: int) -> Text:
        rows, _, _ = self.got("adr", 900)
        items = []
        zs = [(r["z"], r["adr"]) for r in rows or [] if r.get("z") is not None]
        if zs:
            hi, lo = max(zs), min(zs)
            items.append(C.chip("richest", f"{hi[1]} {hi[0]:+.1f}σ".replace("-", "−"), C.RICH))
            items.append(C.chip("cheapest", f"{lo[1]} {lo[0]:+.1f}σ".replace("-", "−"), C.CHEAP))
        tag = C.quotes_tag(self.app)
        if tag:
            items.append(C.chip("ADR", tag, P.ACCENT))
        items.append(C.chip("", "daily closes, async", P.DIM))
        return C.chips_row(items, room)
