"""Shared plumbing for the relative-value screens (FWD, EM, ETF, ADR, FVD, OVDV, OSA).

LensScreen: a ResearchScreen with a chips header and a tiny background-fetch helper. Every fetch
runs on a worker thread and lands in the module cache `CACHE`, so reopening a screen is instant.
"""

from __future__ import annotations

import math
import time
from datetime import date, datetime
from typing import Any, Callable

from rich.style import Style
from rich.text import Text

from .. import options as O
from .. import palette as P
from ..chart import _lerp_hex
from ..research import _CHAINS, _EXPIRIES, CHAIN_TTL, EXP_TTL, ResearchScreen
from ..widgets import crop

CACHE: dict[str, tuple[float, Any, str]] = {}  # key -> (fetched monotonic, value, error)
GUIDE = "#1a1f28"
RICH, CHEAP = P.DOWN, P.UP  # rich = sell (red), cheap = buy (green)


def st(color=None, bg=None, bold=False) -> Style:
    return Style(color=color, bgcolor=bg, bold=bold)


def chip(label: str, value: str, colour: str = P.TEXT) -> Text:
    t = Text(no_wrap=True)
    if label:
        t.append(f" {label} ", st(P.DIM, P.RAISED))
    t.append(f"{'' if label else ' '}{value} ", st(colour, P.RAISED, True))
    return t


def chips_row(items: list[Text], room: int) -> Text:
    out = Text(no_wrap=True)
    for c in items:
        if out.cell_len + c.cell_len + 1 > room:
            break
        if out.cell_len:
            out.append(" ")
        out.append_text(c)
    return out


def px(v: float | None, dp: int = 2) -> str:
    if v is None or (isinstance(v, float) and math.isnan(v)):
        return "–"
    return f"{v:,.0f}" if abs(v) >= 10000 else f"{v:,.{dp}f}"


def signed(v: float | None, fmt: str = "{:+.0f}") -> str:
    if v is None:
        return "–"
    s = fmt.format(v)
    try:
        if float(s) == 0:
            s = fmt.format(0.0).replace("+", "")
    except ValueError:
        pass
    return s.replace("-", "−")


def lerp(a: str, b: str, x: float) -> str:
    return _lerp_hex(a, b, max(0.0, min(1.0, x)))


def heat(v: float, lo: float, hi: float) -> str:
    """Cool-to-warm background for a value in [lo, hi] (IV, P&L magnitude...)."""
    x = (v - lo) / (hi - lo) if hi > lo else 0.5
    x = max(0.0, min(1.0, x))
    stops = ["#10233a", "#163a4a", "#3a3a1c", "#5a3a14", "#6e2a1a"]
    i = min(len(stops) - 2, int(x * (len(stops) - 1)))
    return _lerp_hex(stops[i], stops[i + 1], x * (len(stops) - 1) - i)


def tint(v: float, scale: float) -> str | None:
    """Green/red background, stronger with |v|/scale. Positive = green."""
    if v == 0 or scale <= 0:
        return None
    a = min(1.0, abs(v) / scale)
    return _lerp_hex(P.PANEL, P.UP_FILL if v > 0 else P.DOWN_FILL, 0.35 + 0.65 * a)


def dbar(v: float, scale: float, half: int, pos: str = P.UP, neg: str = P.DOWN, thin: bool = False) -> Text:
    """Diverging bar around a centre tick: 2*half+1 cells, eighth-cell ends (thin: a line, whole cells)."""
    t = Text(no_wrap=True)
    if thin:
        n = 0 if scale <= 0 else round(min(1.0, abs(v) / scale) * half)
        col = pos if v >= 0 else neg
        t.append((" " * (half - n) + "━" * n) if v < 0 else " " * half, st(col))
        t.append("┃", st(P.GRID))
        t.append(("━" * n + " " * (half - n)) if v >= 0 else " " * half, st(col))
        return t
    frac = 0.0 if scale <= 0 else max(-1.0, min(1.0, v / scale))
    cells = abs(frac) * half
    full, part = int(cells), int((cells - int(cells)) * 8)
    col = pos if v >= 0 else neg
    left = [" "] * half
    right = [" "] * half
    if v < 0:
        for j in range(full):
            left[half - 1 - j] = "█"
        if part and full < half:
            left[half - 1 - full] = "▕" if part < 3 else "▐" if part < 6 else "█"
    else:
        for j in range(full):
            right[j] = "█"
        if part and full < half:
            right[full] = " ▏▎▍▌▋▊▉"[part]
    t.append("".join(left), st(col if v < 0 else P.DIM))
    t.append("│", st(P.GRID))
    t.append("".join(right), st(col if v >= 0 else P.DIM))
    return t


SPARK = "▁▂▃▄▅▆▇█"


def spark(vals: list[float], w: int, colour: str = P.MUTED, lo: float | None = None,
          hi: float | None = None) -> Text:
    vals = [v for v in vals if v is not None and not math.isnan(v)]
    t = Text(no_wrap=True)
    if len(vals) < 2:
        return t.append(" " * w)
    step = max(1, math.ceil(len(vals) / w))
    pts = [vals[min(len(vals) - 1, i)] for i in range(0, len(vals), step)][-w:]
    lo = min(pts) if lo is None else lo
    hi = max(pts) if hi is None else hi
    for i, v in enumerate(pts):
        g = SPARK[int(round((v - lo) / (hi - lo) * 7))] if hi > lo else SPARK[3]
        t.append(g, st(P.ACCENT if i == len(pts) - 1 else colour))
    return t.append(" " * (w - len(pts)))


def dim(msg: str) -> Text:
    return Text(f"  {msg}", st(P.DIM))


def cell(s: str, w: int, colour: str = P.TEXT, bg: str | None = None, left: bool = False,
         bold: bool = False) -> Text:
    s = s[:w]
    return Text(s.ljust(w) if left else s.rjust(w), st(colour, bg, bold), no_wrap=True)


def join(parts: list[Text], sep: str = " ") -> Text:
    out = Text(no_wrap=True)
    for i, p in enumerate(parts):
        if i:
            out.append(sep)
        out.append_text(p)
    return out


def lines(rows: list[Text], w: int) -> Text:
    out = Text(no_wrap=True, overflow="crop")
    for i, r in enumerate(rows):
        if i:
            out.append("\n")
        out.append_text(r)
    return crop(out, w)


def side_by_side(left: list[Text], right: list[Text], lw: int, gap: int = 2) -> list[Text]:
    out = []
    for i in range(max(len(left), len(right))):
        a = crop(left[i], lw) if i < len(left) else Text("")
        row = Text(no_wrap=True)
        row.append_text(a)
        row.append(" " * (lw - a.cell_len + gap))
        if i < len(right):
            row.append_text(right[i])
        out.append(row)
    return out


# ---------------------------------------------------------------- options chains (shared OMON cache)


def expiries(symbol: str, demo: bool) -> list[date]:
    if demo:
        return O.demo_expiries()
    got = _EXPIRIES.get(symbol)
    if got and got[1] and time.monotonic() - got[0] < EXP_TTL:
        return got[1]
    ex = O.expiries(symbol)
    _EXPIRIES[symbol] = (time.monotonic(), ex, "")
    return ex


def chain(symbol: str, exp: date, spot: float | None, demo: bool, spot_demo: float = 100.0) -> O.Chain | None:
    got = _CHAINS.get((symbol, exp))
    if got and got[1] is not None and time.monotonic() - got[0] < CHAIN_TTL:
        return got[1]
    if demo:
        ch = O.demo_chain(symbol, spot_demo, exp)
    else:
        ch = O.fetch_chain(symbol, exp, spot)
        if not ch.rows:
            return None
    _CHAINS[(symbol, exp)] = (time.monotonic(), ch, "")
    return ch


def cached_chain(symbol: str, exp: date) -> O.Chain | None:
    got = _CHAINS.get((symbol, exp))
    return got[1] if got else None


def opt_symbol(sec) -> str:
    sym = sec.yahoo or sec.ticker
    return {"^GSPC": "^SPX"}.get(sym, sym)


# ---------------------------------------------------------------- base screen


class LensScreen(ResearchScreen):
    """ResearchScreen with compact header chips and cached background fetches."""

    OPTIONS = False  # True: needs a listed-options underlying (the app checks before opening)
    SWAP = ""  # tab goes here

    def paint(self) -> None:
        if getattr(self, "host", None) is not None:  # a Launchpad tile: the panel draws head and hints
            self.host.repaint()
            return
        w = self.size.width or self.app.size.width
        head = Text(no_wrap=True)
        head.append(f" {self.FUNC} ", st(P.BG, P.ACCENT, True))
        title = self.title_text()
        head.append_text(title)
        chips = self.chips(w - head.cell_len - 6)
        head.append(" " * max(2, w - 2 - head.cell_len - chips.cell_len))
        head.append_text(chips)
        self.query_one("#rs-head").update(crop(head, w - 2))
        self.query_one("#rs-panel").border_subtitle = "SIMULATED" if self.app.demo else self.subtitle()
        self.query_one("#rs-hints").show(self.FUNC, self.hints())
        self.body.refresh()

    def title_text(self) -> Text:
        t = Text(no_wrap=True)
        t.append(f"  {self.sec.ticker} ", st(P.ACCENT, None, True))
        t.append(self.sec.name if self.sec.name != self.sec.ticker else "", st(P.MUTED))
        return t

    def chips(self, room: int) -> Text:
        return Text()

    def subtitle(self) -> str:
        return ""

    def paint_head(self) -> None:  # the base screen repaints the head every second through this
        self.paint_chips_only()

    def _status(self) -> None:  # keep the head chips (ages, stale flags) ticking too
        if getattr(self, "host", None) is not None:
            return
        try:
            self.paint_chips_only()
        except Exception:
            pass
        super()._status()

    def paint_chips_only(self) -> None:
        if getattr(self, "host", None) is not None:
            return
        w = self.size.width or self.app.size.width
        head = Text(no_wrap=True)
        head.append(f" {self.FUNC} ", st(P.BG, P.ACCENT, True))
        head.append_text(self.title_text())
        chips = self.chips(w - head.cell_len - 6)
        head.append(" " * max(2, w - 2 - head.cell_len - chips.cell_len))
        head.append_text(chips)
        self.query_one("#rs-head").update(crop(head, w - 2))

    def action_swap(self) -> None:
        if self.SWAP:
            goto = getattr(self, "goto", None)
            if goto:
                goto(self.SWAP)  # in place when tiled in the Launchpad
            else:
                self.app.open_research(self.SWAP, self.sec, switch=True)

    # -------- background fetch into CACHE

    def got(self, key: str, ttl: float = 300.0):
        """(value, error, fresh). value None while loading or failed."""
        c = CACHE.get(key)
        if c is None:
            return None, "", False
        return c[1], c[2], time.monotonic() - c[0] < ttl

    def want(self, key: str, fn: Callable[[], Any], ttl: float = 300.0, then: Callable | None = None) -> None:
        """Fetch fn() on a worker thread unless cached and fresh (or already in flight)."""
        val, _, fresh = self.got(key, ttl)
        if val is not None and fresh:
            return
        inflight = getattr(self, "_inflight", set())
        self._inflight = inflight
        if key in inflight:
            return
        inflight.add(key)

        def job() -> None:
            try:
                v, err = fn(), ""
            except Exception as e:  # network down, Yahoo hiccup, odd symbol
                v, err = None, (str(e) or type(e).__name__)[:60]
            old = CACHE.get(key)
            if v is None and old and old[1] is not None:
                CACHE[key] = (old[0], old[1], "stale")
            else:
                CACHE[key] = (time.monotonic(), v, err)
            inflight.discard(key)
            try:
                self.app.call_from_thread(then or self.paint)
            except Exception:
                pass

        self.run_worker(job, thread=True, group=f"lens-{key}", exclusive=False)


def quotes_tag(app) -> str:
    """'' while the US cash market is open, else which close the quotes are from ('Fri close')."""
    if getattr(app, "demo", False):
        return ""
    f = getattr(app, "quotes_tag", None)
    if f:
        return f()
    from datetime import timedelta
    d = now_et()
    if d.weekday() < 5 and (9, 30) <= (d.hour, d.minute) < (16, 0):
        return ""
    if not (d.weekday() < 5 and (d.hour, d.minute) >= (16, 0)):
        d -= timedelta(days=1)
        while d.weekday() >= 5:
            d -= timedelta(days=1)
    return f"{d.strftime('%a')} close"


# exchange sessions by Yahoo suffix: (timezone, open h:m, close h:m). Holidays are not modelled.
SESSIONS = {
    "": ("America/New_York", (9, 30), (16, 0)), ".AX": ("Australia/Sydney", (10, 0), (16, 0)),
    ".TW": ("Asia/Taipei", (9, 0), (13, 30)), ".HK": ("Asia/Hong_Kong", (9, 30), (16, 0)),
    ".T": ("Asia/Tokyo", (9, 0), (15, 30)), ".AS": ("Europe/Amsterdam", (9, 0), (17, 30)),
    ".DE": ("Europe/Berlin", (9, 0), (17, 30)), ".CO": ("Europe/Copenhagen", (9, 0), (17, 0)),
    ".L": ("Europe/London", (8, 0), (16, 30)), ".NS": ("Asia/Kolkata", (9, 15), (15, 30)),
}


def session(symbol: str):
    from zoneinfo import ZoneInfo
    suf = "." + symbol.rsplit(".", 1)[1] if "." in symbol else ""
    tz, o, c = SESSIONS.get(suf, SESSIONS[""])
    return ZoneInfo(tz), o, c


def is_open(symbol: str, now: datetime | None = None) -> bool:
    tz, o, c = session(symbol)
    t = (now or datetime.now(tz)).astimezone(tz)
    return t.weekday() < 5 and o <= (t.hour, t.minute) < c


def last_close(symbol: str, now: datetime | None = None) -> datetime:
    """The most recent session close at or before now (weekends skipped, holidays not)."""
    from datetime import timedelta
    tz, _, c = session(symbol)
    t = (now or datetime.now(tz)).astimezone(tz)
    d = t.replace(hour=c[0], minute=c[1], second=0, microsecond=0)
    if d > t:
        d -= timedelta(days=1)
    while d.weekday() >= 5:
        d -= timedelta(days=1)
    return d


def now_et() -> datetime:
    return datetime.now(O.ET)
