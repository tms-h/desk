"""Panels. Each renders Rich Text sized to its own box, so columns never wrap."""

from __future__ import annotations

import time
from datetime import datetime

from rich.style import Style
from rich.text import Text
from textual.binding import Binding
from textual.message import Message
from textual.reactive import reactive
from textual.widget import Widget

from . import data as D
from . import palette as P
from .chart import _lerp_hex, _resample, render_chart

SPARK = "▁▂▃▄▅▆▇█"


def move_style(x: float, bold: bool = False) -> Style:
    return Style(color=P.UP if x >= 0 else P.DOWN, bold=bold)


def pct(x: float) -> str:
    return f"{x:+.2f}%"


_DOTS = ((0x01, 0x08), (0x02, 0x10), (0x04, 0x20), (0x40, 0x80))


def spark(values: list[float], width: int) -> str:
    """One-row braille line: 2 points per cell, 4 levels, steps joined vertically."""
    if width <= 0:
        return ""
    v = _resample(values, width * 2)
    lo, hi = min(v), max(v)
    rng = hi - lo or 1
    rows = [3 - min(3, int((x - lo) / rng * 3.999)) for x in v]
    cells = [0] * width
    for x, r in enumerate(rows):
        prev = rows[x - 1] if x else r
        for y in range(min(r, prev), max(r, prev) + 1):
            cells[x // 2] |= _DOTS[y][x % 2]
    return "".join(chr(0x2800 + c) for c in cells)


def crop(t: Text, w: int) -> Text:
    """Hard-crop every line to w cells so nothing ever wraps."""
    out = Text(no_wrap=True, overflow="crop")
    for i, ln in enumerate(t.split("\n", allow_blank=True)):
        ln.truncate(w)
        if i:
            out.append("\n")
        out.append_text(ln)
    return out


def fit(s: str, w: int) -> str:
    return s if len(s) <= w else s[: max(0, w - 1)] + "…"


# ---------------------------------------------------------------- top strip


class TopStrip(Widget):
    def render(self) -> Text:
        w = self.size.width
        n = len(D.INDICES)
        out = Text(no_wrap=True, overflow="crop")
        if w // n >= 16:
            tw = w // n
            l1, l2 = Text(), Text()
            for i, ix in enumerate(D.INDICES):
                tile_w = tw if i < n - 1 else w - tw * (n - 1)
                inner = tile_w - 4
                code, p = ix.code, pct(ix.chg_pct)
                l1.append(" " + code, Style(color=P.MUTED))
                l1.append(" " * max(1, inner - len(code) - len(p)))
                l1.append(p, move_style(ix.chg_pct))
                l2.append(" " + ix.fmt.format(ix.last).ljust(inner), Style(color=P.TEXT, bold=True))
                sep = "  │" if i < n - 1 else "   "
                l1.append(sep, Style(color=P.BORDER))
                l2.append(sep, Style(color=P.BORDER))
            out.append_text(l1)
            out.append("\n")
            out.append_text(l2)
            return crop(out, w)
        # narrow: two rows of single-line items
        per_row = (n + 1) // 2
        tw = w // per_row
        for row in range(2):
            line = Text()
            for ix in D.INDICES[row * per_row : (row + 1) * per_row]:
                p = pct(ix.chg_pct)
                val = ix.fmt.format(ix.last)
                if ix.last >= 10_000:
                    val = f"{ix.last:,.0f}"
                body_w = tw - 2
                left = f" {ix.code} "
                pad = max(1, body_w - len(left) - len(val) - len(p) - 1)
                line.append(left, Style(color=P.MUTED))
                line.append(val, Style(color=P.TEXT, bold=True))
                line.append(" " * pad + p, move_style(ix.chg_pct))
                line.append(" │", Style(color=P.BORDER))
            out.append_text(line)
            if row == 0:
                out.append("\n")
        return crop(out, self.size.width)


# ---------------------------------------------------------------- watchlist


class Watchlist(Widget, can_focus=True):
    BINDINGS = [
        Binding("up", "move(-1)", "Up", show=False),
        Binding("down", "move(1)", "Down", show=False),
        Binding("home", "jump(0)", show=False),
        Binding("end", "jump(-1)", show=False),
    ]

    cursor: reactive[int] = reactive(0)

    class Selected(Message):
        def __init__(self, sec: D.Security) -> None:
            super().__init__()
            self.sec = sec

    def __init__(self, secs: list[D.Security], **kw) -> None:
        super().__init__(**kw)
        self.secs = secs
        self.flash: dict[str, tuple[float, int]] = {}

    def action_move(self, d: int) -> None:
        self.cursor = (self.cursor + d) % len(self.secs)

    def action_jump(self, i: int) -> None:
        self.cursor = i % len(self.secs)

    def select_ticker(self, t: str) -> bool:
        for i, s in enumerate(self.secs):
            if s.ticker == t:
                self.cursor = i
                return True
        return False

    def watch_cursor(self, _old: int, new: int) -> None:
        self.post_message(self.Selected(self.secs[new]))

    def on_click(self, ev) -> None:
        i = ev.y - 1
        if 0 <= i < len(self.secs):
            self.cursor = i

    def render(self) -> Text:
        w = self.size.width
        show_vol = w >= 42
        tk_w, last_w, chg_w, vol_w = 6, 9, 8, (7 if show_vol else 0)
        sp_w = max(0, w - 2 - tk_w - last_w - chg_w - vol_w - 2)
        out = Text(no_wrap=True, overflow="crop")
        hdr = " " + "TICKER".ljust(tk_w) + "LAST".rjust(last_w) + "CHG".rjust(chg_w)
        if show_vol:
            hdr += "VOL".rjust(vol_w)
        hdr += "  " + "1M".ljust(sp_w)
        out.append(hdr.ljust(w) + "\n", Style(color=P.DIM))
        now = time.monotonic()
        for i, s in enumerate(self.secs):
            sel = i == self.cursor
            bg = P.SELECT_BG if sel else None
            base = Style(bgcolor=bg)
            row = Text(style=base)
            row.append("▍" if sel else " ", Style(color=P.ACCENT, bgcolor=bg))
            row.append(s.ticker.ljust(tk_w), Style(color=P.ACCENT if sel else P.TEXT, bold=True, bgcolor=bg))
            fl = self.flash.get(s.ticker)
            last_style = Style(color=P.TEXT, bgcolor=bg)
            if fl and now - fl[0] < 0.7:
                last_style = Style(color=P.UP if fl[1] > 0 else P.DOWN, bgcolor=bg, bold=True)
            row.append(f"{s.last:,.2f}".rjust(last_w), last_style)
            row.append(pct(s.chg_pct).rjust(chg_w), move_style(s.chg_pct) + base)
            if show_vol:
                row.append(D.fmt_big(s.volume).rjust(vol_w), Style(color=P.MUTED, bgcolor=bg))
            row.append("  ")
            trend = s.spark[-1] - s.spark[0]
            col = _lerp_hex(P.UP if trend >= 0 else P.DOWN, P.PANEL, 0.35)
            row.append(spark(s.spark, sp_w), Style(color=col, bgcolor=bg))
            row.append(" " * max(0, w - row.cell_len), base)
            out.append_text(row)
            out.append("\n")
        return crop(out, self.size.width)


# ---------------------------------------------------------------- economic calendar


class EcoCalendar(Widget):
    def render(self) -> Text:
        w = self.size.width
        show_prior = w >= 44
        val_w = 7
        ev_w = w - 15 - val_w * (3 if show_prior else 2)
        out = Text(no_wrap=True, overflow="crop")
        hdr = " TIME   CTY    " + "EVENT".ljust(ev_w) + "ACT".rjust(val_w) + "FCST".rjust(val_w)
        if show_prior:
            hdr += "PRIOR".rjust(val_w)
        out.append(hdr + "\n", Style(color=P.DIM))
        now_idx = 4
        for i, (t, c, ev, act, fc, pr, imp) in enumerate(D.ECO):
            if i == now_idx:
                lab = " now "
                side = (w - len(lab)) // 2
                out.append("╶" + "─" * (side - 1) + lab + "─" * (w - side - len(lab) - 1) + "╴\n",
                           Style(color=_lerp_hex(P.ACCENT, P.PANEL, 0.45)))
            past = i < now_idx
            tcol = P.DIM if past else P.MUTED
            out.append(f" {t} ", Style(color=tcol))
            out.append(f" {c} ", Style(color=P.MUTED))
            out.append("●" * imp, Style(color=P.ACCENT if imp == 3 else P.MUTED))
            out.append("·" * (3 - imp) + " ", Style(color=P.GRID))
            out.append(fit(ev, ev_w - 1).ljust(ev_w), Style(color=P.MUTED if past else P.TEXT))
            out.append((act or "—").rjust(val_w), Style(color=P.TEXT if act else P.GRID, bold=bool(act)))
            out.append((fc or "—").rjust(val_w), Style(color=P.MUTED if fc else P.GRID))
            if show_prior:
                out.append((pr or "—").rjust(val_w), Style(color=P.DIM if pr else P.GRID))
            out.append("\n")
        return crop(out, self.size.width)


# ---------------------------------------------------------------- chart header / chart / stats


class ChartHeader(Widget):
    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.sec: D.Security | None = None
        self.tf = "1D"

    def render(self) -> Text:
        s = self.sec
        out = Text(no_wrap=True, overflow="crop")
        if s is None:
            return out
        w = self.size.width
        # line 1: identity + timeframe tabs
        l1 = Text()
        l1.append(s.ticker, Style(color=P.ACCENT, bold=True))
        l1.append(f" {'AU' if s.exchange == 'ASX' else 'US'} Equity   ", Style(color=P.DIM))
        l1.append(s.name, Style(color=P.TEXT))
        l1.append(f"  ·  {s.sector}", Style(color=P.DIM))
        tabs = Text()
        for tf in D.TIMEFRAMES:
            if tf == self.tf:
                tabs.append(f" {tf} ", Style(color=P.BG, bgcolor=P.ACCENT, bold=True))
            else:
                tabs.append(f" {tf} ", Style(color=P.MUTED))
            tabs.append(" ")
        gap = w - l1.cell_len - tabs.cell_len
        if gap < 2:
            l1.truncate(max(0, w - tabs.cell_len - 2))
            gap = w - l1.cell_len - tabs.cell_len
        l1.append(" " * max(1, gap))
        l1.append_text(tabs)
        out.append_text(l1)
        out.append("\n")
        # line 2: price, change over the selected window, OHLC for window
        ser = s.series[self.tf]
        ref = s.prev_close if self.tf == "1D" else ser[0]
        ch = s.last - ref
        chp = ch / ref * 100
        l2 = Text()
        l2.append(f"{s.last:,.2f}", Style(color=P.TEXT, bold=True))
        l2.append(f"  {ch:+,.2f}  {chp:+.2f}%", move_style(ch, bold=True))
        l2.append(f"  {self.tf}", Style(color=P.DIM))
        stats = f"O {ser[0]:,.2f}   H {max(ser):,.2f}   L {min(ser):,.2f}"
        if w - l2.cell_len - len(stats) - 2 > 0:
            l2.append(" " * (w - l2.cell_len - len(stats) - 1))
            l2.append(stats, Style(color=P.MUTED))
        out.append_text(l2)
        return crop(out, self.size.width)


class PriceChart(Widget):
    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.sec: D.Security | None = None
        self.tf = "1D"
        self.now = datetime.now()

    def render(self) -> Text:
        s = self.sec
        if s is None:
            return Text()
        prices = s.series[self.tf]
        times = D.axis_times(self.tf, len(prices), self.now)
        ref = s.prev_close if self.tf == "1D" else None
        return render_chart(self.size.width, self.size.height, prices, s.volumes[self.tf], times, self.tf, ref)


class KeyStats(Widget):
    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.sec: D.Security | None = None

    @staticmethod
    def _range(lo: float, hi: float, v: float, w: int) -> Text:
        t = Text()
        a, b = f"{lo:,.2f}", f"{hi:,.2f}"
        bar_w = max(4, w - len(a) - len(b) - 2)
        pos = int((v - lo) / ((hi - lo) or 1) * (bar_w - 1))
        t.append(a + " ", Style(color=P.MUTED))
        t.append("━" * pos, Style(color=P.GRID))
        t.append("●", Style(color=P.ACCENT))
        t.append("━" * (bar_w - pos - 1), Style(color=P.GRID))
        t.append(" " + b, Style(color=P.MUTED))
        return t

    def render(self) -> Text:
        s = self.sec
        out = Text(no_wrap=True, overflow="crop")
        if s is None:
            return out
        w = self.size.width
        lo52, hi52 = s.wk52
        cells = [
            ("Open", f"{s.day_open:,.2f}"),
            ("Prev", f"{s.prev_close:,.2f}"),
            ("Vol", D.fmt_big(s.volume)),
            ("Avg", D.fmt_big(s.avg_volume)),
            ("Mkt cap", D.fmt_big(s.mkt_cap)),
            ("P/E", f"{s.pe:.1f}"),
        ]
        # pack label/value cells into as few lines as fit, evenly spread
        per = len(cells)
        while per > 1 and sum(len(l) + len(v) + 2 for l, v in cells[:per]) + 3 * (per - 1) > w:
            per -= 1
        per = -(-len(cells) // -(-len(cells) // per))  # balance rows
        lines: list[Text] = []
        for i in range(0, len(cells), per):
            chunk = cells[i : i + per]
            cw = w // per
            line = Text()
            for label, val in chunk:
                line.append(f" {label} ", Style(color=P.DIM))
                line.append(val.ljust(cw - len(label) - 2), Style(color=P.TEXT))
            lines.append(line)
        ranges = [("Day", s.day_low, s.day_high), ("52w", lo52, hi52)]
        if w >= 80:
            half = w // 2
            line = Text()
            for label, lo, hi in ranges:
                line.append(f" {label} ", Style(color=P.DIM))
                line.append_text(self._range(lo, hi, s.last, half - len(label) - 4))
                line.append("   ")
            lines.append(line)
        else:
            for label, lo, hi in ranges:
                line = Text()
                line.append(f" {label} ", Style(color=P.DIM))
                line.append_text(self._range(lo, hi, s.last, w - len(label) - 3))
                lines.append(line)
        for i, line in enumerate(lines):
            if i:
                out.append("\n")
            out.append_text(line)
        return crop(out, w)


# ---------------------------------------------------------------- news


SENT = {1: ("▲ POS", P.UP), -1: ("▼ NEG", P.DOWN), 0: ("• NEU", P.DIM)}


class NewsFeed(Widget, can_focus=True):
    BINDINGS = [
        Binding("up", "move(-1)", show=False),
        Binding("down", "move(1)", show=False),
    ]
    cursor: reactive[int] = reactive(0)

    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.items: list[tuple[str, int, str, int]] = []

    def set_items(self, items) -> None:
        self.items = items
        self.cursor = 0
        self.refresh()

    def action_move(self, d: int) -> None:
        if self.items:
            self.cursor = max(0, min(len(self.items) - 1, self.cursor + d))

    def _wrap(self, text: str, w: int, max_lines: int) -> list[str]:
        words, lines, cur = text.split(), [], ""
        for word in words:
            if len(cur) + len(word) + (1 if cur else 0) <= w:
                cur = f"{cur} {word}" if cur else word
            else:
                lines.append(cur)
                cur = word
        if cur:
            lines.append(cur)
        if len(lines) > max_lines:
            lines = lines[:max_lines]
            last = lines[-1]
            while len(last) + 2 > w and " " in last:
                last = last.rsplit(" ", 1)[0]
            lines[-1] = last + " …"
        return lines

    def render(self) -> Text:
        w = self.size.width
        h = self.size.height
        out = Text(no_wrap=True, overflow="crop")
        used = 0
        focused = self.has_focus
        for i, (src, age, head, sent) in enumerate(self.items):
            lines = self._wrap(head, w - 3, 2)
            need = 1 + len(lines) + 1
            if used + need - 1 > h:
                break
            sel = focused and i == self.cursor
            bg = P.SELECT_BG if sel else None
            bar = Style(color=P.ACCENT if sel else P.GRID, bgcolor=bg)
            meta = Text(style=Style(bgcolor=bg))
            meta.append("▍" if sel else " ", bar)
            meta.append(f"{D.fmt_age(age):>3}  ", Style(color=P.MUTED, bgcolor=bg))
            meta.append(src, Style(color=P.ACCENT if sel else P.MUTED, bold=True, bgcolor=bg))
            tag, col = SENT[sent]
            meta.append(" " * max(1, w - meta.cell_len - len(tag) - 1), Style(bgcolor=bg))
            meta.append(tag, Style(color=col, bgcolor=bg))
            meta.append(" ", Style(bgcolor=bg))
            out.append_text(meta)
            out.append("\n")
            for ln in lines:
                row = Text(style=Style(bgcolor=bg))
                row.append("▍" if sel else " ", bar)
                row.append("  " + ln, Style(color=P.TEXT, bgcolor=bg))
                row.append(" " * max(0, w - row.cell_len), Style(bgcolor=bg))
                out.append_text(row)
                out.append("\n")
            out.append("\n")
            used += need
        return crop(out, self.size.width)


class TopStories(Widget):
    def render(self) -> Text:
        w = self.size.width
        out = Text(no_wrap=True, overflow="crop")
        for i, (src, age, head) in enumerate(D.TOP_STORIES[: self.size.height]):
            meta = f"{src} {D.fmt_age(age)}"
            out.append(f" {i + 1} ", Style(color=P.ACCENT, bold=True))
            out.append(fit(head, w - 5 - len(meta) - 1).ljust(w - 5 - len(meta)), Style(color=P.TEXT))
            out.append(meta + " ", Style(color=P.DIM))
            out.append("\n")
        return crop(out, self.size.width)
