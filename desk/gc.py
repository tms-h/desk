"""GC: US Treasury par curve from FRED's free CSV (H.15 constant maturity), today vs 1M vs 1Y ago."""

from __future__ import annotations

import csv
import io
import threading
import time
import urllib.request
from dataclasses import dataclass
from datetime import date, timedelta

from rich.text import Text
from textual.widget import Widget

from . import palette as P
from .market import Lines, MarketBody, MarketScreen, load_json, save_json, st
from .research import _ticks
from .widgets import crop, spark

TENORS = [("1M", "DGS1MO"), ("3M", "DGS3MO"), ("6M", "DGS6MO"), ("1Y", "DGS1"), ("2Y", "DGS2"), ("3Y", "DGS3"),
          ("5Y", "DGS5"), ("7Y", "DGS7"), ("10Y", "DGS10"), ("20Y", "DGS20"), ("30Y", "DGS30")]
URL = "https://fred.stlouisfed.org/graph/fredgraph.csv?id={ids}&cosd={start}"
TTL = 3600.0


@dataclass
class Curve:
    asof: date
    y: list[float | None]  # percent, one per tenor


@dataclass
class GcData:
    now: Curve
    m1: Curve | None
    y1: Curve | None
    s2s10: list[tuple[date, float]]  # daily 10Y - 2Y, bp, last ~13 months


_STATE: dict = {"at": 0.0, "data": None, "err": "", "busy": False, "stale": False}
_LOCK = threading.Lock()


def _num(s: str) -> float | None:
    try:
        return float(s)
    except ValueError:
        return None


def parse(text: str) -> GcData:
    rows: list[tuple[date, list[float | None]]] = []
    for rec in csv.DictReader(io.StringIO(text)):
        d = date.fromisoformat(rec.get("observation_date") or rec.get("DATE"))
        ys = [_num(rec.get(sid, "")) for _, sid in TENORS]
        if sum(v is not None for v in ys) >= 6:
            rows.append((d, ys))
    if not rows:
        raise ValueError("empty curve")
    rows.sort()
    rows = [r for r in rows if r[0] >= rows[-1][0] - timedelta(days=400)]  # FRED may ignore cosd

    def at_or_before(day: date) -> Curve | None:
        best = [r for r in rows if r[0] <= day]
        return Curve(best[-1][0], best[-1][1]) if best else None

    now = Curve(*rows[-1])
    i2, i10 = 4, 8
    s = [(d, (ys[i10] - ys[i2]) * 100) for d, ys in rows if ys[i2] is not None and ys[i10] is not None]
    return GcData(now, at_or_before(now.asof - timedelta(days=30)), at_or_before(now.asof - timedelta(days=365)), s)


def deltas(now: Curve, ref: Curve | None) -> list[float | None]:
    """Per-tenor change from ref to now, in bp (None where either side is missing)."""
    if ref is None:
        return [None] * len(now.y)
    return [round((v - r) * 100, 1) if v is not None and r is not None else None for v, r in zip(now.y, ref.y)]


def spread_stats(s: list[tuple[date, float]]) -> dict | None:
    """2s10s now, 1M and 1Y ago (bp), and the 13-month low/high."""
    if not s:
        return None

    def back(days: int) -> float | None:
        prev = [v for dd, v in s if dd <= s[-1][0] - timedelta(days=days)]
        return round(prev[-1], 1) if prev else None

    vals = [v for _, v in s]
    return {"now": round(s[-1][1], 1), "m1": back(30), "y1": back(365), "lo": round(min(vals), 1),
            "hi": round(max(vals), 1)}


def fetch() -> str:
    ids = ",".join(sid for _, sid in TENORS)
    start = (date.today() - timedelta(days=400)).isoformat()
    req = urllib.request.Request(URL.format(ids=ids, start=start), headers={"User-Agent": "desk/0.1"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return r.read().decode()


def demo() -> GcData:
    base = [4.05, 3.98, 3.86, 3.70, 3.55, 3.53, 3.62, 3.78, 4.02, 4.52, 4.58]
    m1 = [4.18, 4.10, 3.97, 3.79, 3.66, 3.62, 3.70, 3.84, 4.08, 4.57, 4.63]
    y1 = [5.30, 5.12, 4.83, 4.45, 4.02, 3.88, 3.82, 3.92, 4.10, 4.48, 4.40]
    today = date.today()
    s = [(today - timedelta(days=400 - i), 8 + 40 * i / 400 + 6 * ((i * 7919) % 13 - 6) / 6) for i in range(0, 400, 1)]
    return GcData(Curve(today, base), Curve(today - timedelta(days=30), m1), Curve(today - timedelta(days=365), y1), s)


def want(scr: GcScreen) -> None:
    """Fill _STATE from the disk cache at once, then refresh from FRED on a daemon thread."""
    with _LOCK:
        if _STATE["data"] is None:
            got = load_json("gc.csv.json")
            if got:
                try:
                    _STATE.update(data=parse(got[1]), at=time.monotonic() - got[0], stale=got[0] > 86400 * 2)
                except Exception:
                    pass
        if _STATE["busy"] or (_STATE["data"] and time.monotonic() - _STATE["at"] < TTL):
            return
        _STATE["busy"] = True

    def run() -> None:
        try:
            text = fetch()
            data = parse(text)
            save_json("gc.csv.json", text)
            _STATE.update(data=data, at=time.monotonic(), err="", stale=False)
        except Exception as e:
            _STATE.update(err=str(e)[:60], stale=_STATE["data"] is not None)
        finally:
            _STATE["busy"] = False
        scr.refresh_soon()

    threading.Thread(target=run, daemon=True).start()


# ---------------------------------------------------------------- screen


def _bp(x: float | None) -> str:
    return "–" if x is None else f"{x:+.0f}"


class GcBody(MarketBody):
    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        d: GcData | None = self.scr.data()
        out = Text(no_wrap=True, overflow="crop")
        if d is None:
            msg = "loading curve…" if _STATE["busy"] else "no data"
            out.append(f"\n  {msg}", st(P.DIM))
            return out
        curves = [(d.y1, P.DIM, 1, "1Y ago"), (d.m1, P.MUTED, 2, "1M ago"), (d.now, P.ACCENT, 3, "today")]
        strip_h = 3 if h >= 22 else 0
        table_h = 4
        left, right = 6, 9  # y-axis labels | line-end labels
        ph = max(4, h - table_h - strip_h - 1)
        pw = max(20, w - left - right)
        vals = [v for c, *_ in curves if c for v in c.y if v is not None]
        y0, y1 = min(vals), max(vals)
        pad = (y1 - y0) * 0.12 or 0.1
        y0, y1 = y0 - pad, y1 + pad
        n = len(TENORS)
        xs = [1 + i * (pw - 3) / (n - 1) for i in range(n)]

        def yp(v: float) -> float:  # pixel row, 0 = top
            return (y1 - v) / (y1 - y0) * (ph * 2 - 1)

        cv = Lines(pw, ph)
        ticks = _ticks(y0, y1, 3)
        for t in ticks:  # a few faint guides
            cv.guide(int(round(yp(t))))
        ends: dict[int, tuple[str, str]] = {}
        for c, col, prio, lab in curves:
            if not c:
                continue
            pts = [(xs[i], yp(v)) for i, v in enumerate(c.y) if v is not None]
            cv.polyline(pts, col, prio)
            r = int(pts[-1][1]) // 2
            while r in ends and r + 1 < ph:  # labels never overwrite each other
                r += 1 if prio < 3 else -1
            ends[r] = (lab, col)
        tick_rows = {int(round(yp(t))) // 2: t for t in ticks}
        for r, row in enumerate(cv.rows()):
            line = Text(no_wrap=True)
            line.append(f"{tick_rows[r]:>5.2f} " if r in tick_rows else " " * left, st(P.DIM))
            line.append_text(row)
            if r in ends:
                lab, col = ends[r]
                line.append(f" {lab}", st(col, None, col == P.ACCENT))
            out.append_text(line)
            out.append("\n")

        def at_x(cells: list[tuple[str, object]]) -> Text:
            """Strings centred under each tenor's x position."""
            line = [(" ", None)] * pw
            for i, (s, style) in enumerate(cells):
                cx = int(round(xs[i]))
                pos = max(0, min(pw - len(s), cx - len(s) // 2))
                for j, ch in enumerate(s):
                    line[pos + j] = (ch, style)
            t = Text(" " * left, no_wrap=True)
            for ch, style in line:
                t.append(ch, style)
            return t

        out.append("\n")
        out.append_text(at_x([(lab, st(P.TEXT, None, True)) for lab, _ in TENORS]))
        out.append("\n")
        out.append_text(at_x([(f"{v:.2f}" if v is not None else "–", st(P.ACCENT)) for v in d.now.y]))
        out.append(" yield", st(P.DIM))
        out.append("\n")
        for ref, lab in ((d.m1, "Δ1M bp"), (d.y1, "Δ1Y bp")):
            cells = []
            for x in deltas(d.now, ref):
                cells.append((_bp(x), st(P.DIM if x is None or abs(x) < 0.5 else P.UP if x > 0 else P.DOWN)))
            out.append_text(at_x(cells))
            out.append(f" {lab}", st(P.DIM))
            out.append("\n")
        if strip_h:
            out.append_text(self._spread(d, w))
        return crop(out, w)

    def _spread(self, d: GcData, w: int) -> Text:
        """2s10s: now, 1M, 1Y and a 13-month sparkline with the zero line called out."""
        out = Text(no_wrap=True)
        ss = spread_stats(d.s2s10)
        if ss is None:
            return out
        now = ss["now"]
        out.append("\n")
        out.append(" 2s10s ", st(P.BG, P.ACCENT, True))
        out.append(f" {now:+.0f}bp ", st(P.ACCENT, None, True))
        out.append("inverted " if now < 0 else "", st(P.DOWN))
        for key, lab in (("m1", "1M"), ("y1", "1Y")):
            v = ss[key]
            if v is not None:
                out.append(f"  {lab} ", st(P.DIM))
                out.append(f"{v:+.0f}", st(P.MUTED))
        sw = max(10, w - out.cell_len - 12)
        line = spark([v for _, v in d.s2s10], sw)
        out.append("   ")
        out.append(line, st(P.ACCENT))
        lo, hi = ss["lo"], ss["hi"]
        out.append(f" {lo:+.0f}…{hi:+.0f}", st(P.DIM))
        return out


class GcScreen(MarketScreen):
    FUNC = "GC"

    def make_body(self) -> Widget:
        return GcBody(self, id="gc")

    def data(self) -> GcData | None:
        if self.app.demo:
            return demo()
        return _STATE["data"]

    def on_mount(self) -> None:
        super().on_mount()
        if not self.app.demo:
            want(self)
            self.paint()

    def market_chips(self) -> list[tuple[str, str]]:
        d = self.data()
        if self.app.demo:
            return [("US Treasury par curve", P.TEXT), ("SAMPLE", P.DIM)] + self._dates(d)
        out = [("US Treasury par curve", P.TEXT), ("FRED H.15 daily", P.DIM)]
        if d is None:
            out.append(("loading…" if _STATE["busy"] else "no data", P.DIM))
            return out
        out += self._dates(d)
        if _STATE["stale"]:
            out.append(("stale", P.ACCENT))
        if _STATE["busy"]:
            out.append(("refreshing…", P.DIM))
        return out

    @staticmethod
    def _dates(d: GcData) -> list[tuple[str, str]]:
        out = [(f"today = {d.now.asof.strftime('%d %b %y')}", P.ACCENT)]
        for c, lab, col in ((d.m1, "1M", P.MUTED), (d.y1, "1Y", P.MUTED)):
            if c:
                out.append((f"{lab} = {c.asof.strftime('%d %b %y')}", col))
        return out

    def hints(self) -> list[tuple[str, str]]:
        return [("a-z", "command")]
