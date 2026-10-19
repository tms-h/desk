"""Market screens (EQS, MOST, GC, WIRP): full-screen like the research screens, but not tied to one security.

The header is a row of compact chips; tab cycles the market screens; esc goes back. Each screen module
does its own fetching on daemon threads and keeps results in module caches (and on disk where useful).
"""

from __future__ import annotations

import json
import time
from pathlib import Path

from rich.style import Style
from rich.text import Text
from textual import on
from textual.widget import Widget
from textual.widgets import Input

from . import palette as P
from .research import ResearchScreen
from .widgets import crop

MARKET_FUNCS = {
    "EQS": "equity screener: S&P 500 + ASX 200, filter and sort",
    "MOST": "most active, top gainers and losers",
    "GC": "US Treasury curve: today vs 1M vs 1Y ago",
    "WIRP": "Fed rate odds from fed funds futures",
}
ORDER = list(MARKET_FUNCS)
CACHE = Path.home() / ".cache" / "desk"


def st(color=None, bg=None, bold=False) -> Style:
    return Style(color=color, bgcolor=bg, bold=bold)


# ---------------------------------------------------------------- disk cache


def load_json(name: str) -> tuple[float, object] | None:
    """(age seconds, payload) from ~/.cache/desk/<name>, or None."""
    p = CACHE / name
    try:
        return time.time() - p.stat().st_mtime, json.loads(p.read_text())
    except Exception:
        return None


def save_json(name: str, payload: object) -> None:
    try:
        CACHE.mkdir(parents=True, exist_ok=True)
        tmp = CACHE / (name + ".tmp")
        tmp.write_text(json.dumps(payload))
        tmp.replace(CACHE / name)
    except Exception:
        pass


# ---------------------------------------------------------------- drawing helpers


def mix(a: str, b: str, t: float) -> str:
    """Blend hex colour a toward b by t in [0, 1]."""
    t = max(0.0, min(1.0, t))
    ca = [int(a[i:i + 2], 16) for i in (1, 3, 5)]
    cb = [int(b[i:i + 2], 16) for i in (1, 3, 5)]
    return "#" + "".join(f"{round(x + (y - x) * t):02x}" for x, y in zip(ca, cb))


def heat_bg(x: float, full: float) -> str:
    """Background tint for a move: near-black at 0, saturating at |x| = full."""
    return mix(P.BG, P.UP if x >= 0 else P.DOWN, min(1.0, abs(x) / full) * 0.38)


EIGHTHS = " ▏▎▍▌▋▊▉█"


def hbar(frac: float, width: int) -> str:
    """Left-anchored bar with 1/8 cell resolution."""
    frac = max(0.0, min(1.0, frac))
    units = int(round(frac * width * 8))
    full, part = divmod(units, 8)
    s = "█" * full + (EIGHTHS[part] if part and full < width else "")
    return s.ljust(width)


def rbar(frac: float, width: int) -> str:
    """Right-anchored bar (grows leftward), whole cells plus a half block."""
    frac = max(0.0, min(1.0, frac))
    units = int(round(frac * width * 2))
    full, half = divmod(units, 2)
    s = ("▐" if half and full < width else "") + "█" * full
    return s.rjust(width)


def compact(n: float | None, money: bool = False) -> str:
    if n is None:
        return "–"
    a = abs(n)
    for div, suf in ((1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "k")):
        if a >= div:
            v = n / div
            return f"{v:.1f}{suf}" if abs(v) < 100 else f"{v:.0f}{suf}"
    return f"{n:.0f}"


class Lines:
    """Solid, continuous line chart at half-cell vertical resolution (▀ ▄ with fg/bg colours).

    x is in cells (0..w-1, float), y in pixels (0 = top, 2h-1 = bottom). Higher prio wins a shared pixel."""

    def __init__(self, w: int, h: int) -> None:
        self.w, self.h = w, h
        self.px: dict[tuple[int, int], tuple[int, str]] = {}
        self.guides: set[int] = set()

    def set(self, c: int, p: int, color: str, prio: int) -> None:
        if 0 <= c < self.w and 0 <= p < self.h * 2:
            cur = self.px.get((c, p))
            if cur is None or prio >= cur[0]:
                self.px[(c, p)] = (prio, color)

    def polyline(self, pts: list[tuple[float, float]], color: str, prio: int) -> None:
        """Each column covers from the midpoint with its left neighbour to the midpoint with its right one,
        so steep segments stay joined."""
        if not pts:
            return
        pts = sorted(pts)
        c0, c1 = int(round(pts[0][0])), int(round(pts[-1][0]))

        def y_at(c: float) -> float:
            if c <= pts[0][0]:
                return pts[0][1]
            for (xa, ya), (xb, yb) in zip(pts, pts[1:]):
                if xa <= c <= xb:
                    return ya + (yb - ya) * ((c - xa) / (xb - xa) if xb > xa else 0)
            return pts[-1][1]

        for c in range(c0, c1 + 1):
            y = y_at(c)
            lo = (y + y_at(c - 1)) / 2 if c > c0 else y
            hi = (y + y_at(c + 1)) / 2 if c < c1 else y
            a, b = sorted((lo, hi))
            for p in range(int(round(min(a, y))), int(round(max(b, y))) + 1):
                self.set(c, p, color, prio)

    def guide(self, p: int) -> None:
        """A faint dotted guide on the cell row holding pixel p (drawn only where no line is)."""
        self.guides.add(p // 2)

    def rows(self) -> list[Text]:
        out = []
        for r in range(self.h):
            t = Text(no_wrap=True)
            for c in range(self.w):
                a, b = self.px.get((c, 2 * r)), self.px.get((c, 2 * r + 1))
                if a and b:
                    t.append("█" if a[1] == b[1] else "▀", st(a[1], None if a[1] == b[1] else b[1]))
                elif a:
                    t.append("▀", st(a[1]))
                elif b:
                    t.append("▄", st(b[1]))
                elif r in self.guides and c % 3 == 0:
                    t.append("·", st(P.GRID))
                else:
                    t.append(" ")
            out.append(t)
        return out


# ---------------------------------------------------------------- base screen


class MarketBody(Widget, can_focus=True):
    DEFAULT_CSS = "MarketBody { width: 1fr; height: 1fr; }"

    def __init__(self, scr: MarketScreen, **kw) -> None:
        super().__init__(**kw)
        self.scr = scr


class MarketScreen(ResearchScreen):
    """Subclasses set FUNC and implement make_body(), chips() and hints()."""

    def __init__(self, sec) -> None:
        super().__init__(sec)

    def market_chips(self) -> list[tuple[str, str]]:
        """(text, colour) chips after the function pill. Colour DIM marks delayed / sample / partial."""
        return []

    def on_mount(self) -> None:
        super().on_mount()
        self.query_one("#rs-cmd").placeholder = "command:  EQS · MOST · GC · WIRP · NVDA GP · esc back"

    def paint(self) -> None:
        if not self.is_mounted:
            return
        self.paint_head()
        self.query_one("#rs-panel").border_subtitle = ""
        self.query_one("#rs-hints").show(self.FUNC, self.hints() + [("tab", "next screen"), ("esc", "back")])
        self.body.refresh()

    def paint_head(self) -> None:
        """Function pill, then chips; called by paint() and the base screen's 1s status tick."""
        w = self.size.width or self.app.size.width
        head = Text(no_wrap=True)
        head.append(f" {self.FUNC} ", st(P.BG, P.ACCENT, True))
        for text, color in self.market_chips():
            if head.cell_len + len(text) + 3 > w:
                break
            head.append(" ")
            head.append(f" {text} ", st(color, P.RAISED))
        self.query_one("#rs-head").update(crop(head, w))

    def refresh_soon(self) -> None:
        """Thread-safe repaint request from a fetch thread."""
        try:
            self.app.call_from_thread(self.paint)
        except Exception:
            pass

    def action_swap(self) -> None:
        nxt = ORDER[(ORDER.index(self.FUNC) + 1) % len(ORDER)]
        open_market(self.app, nxt)

    @on(Input.Submitted, "#rs-cmd")
    def _market_run(self, ev: Input.Submitted) -> None:
        """Market functions swap in place; anything else falls through to the research handler."""
        raw = ev.value.strip().upper()
        if raw in MARKET_FUNCS:
            ev.prevent_default()
            ev.input.value = ""
            self.body.focus()
            open_market(self.app, raw)


SCREEN_CLASSES = {"EQS": ("eqs", "EqsScreen"), "MOST": ("most", "MostScreen"), "GC": ("gc", "GcScreen"),
                  "WIRP": ("wirp", "WirpScreen")}


def screen_class(func: str) -> type[MarketScreen]:
    import importlib

    mod, cls = SCREEN_CLASSES[func]
    return getattr(importlib.import_module(f"desk.{mod}"), cls)


def open_market(app, func: str) -> None:
    scr = screen_class(func)(app.sec)
    if isinstance(app.screen, ResearchScreen):
        app.switch_screen(scr)
    else:
        app.query_one("#cmd").value = ""
        app.action_focus_list()  # what esc comes back to
        app.push_screen(scr)
