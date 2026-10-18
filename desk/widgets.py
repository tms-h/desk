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

# Capped at ▆ so stacked rows never touch and read as one blob.
SPARK = "▁▂▃▄▅▆"


def move_style(x: float, bold: bool = False) -> Style:
    return Style(color=P.UP if x >= 0 else P.DOWN, bold=bold)


def pct(x: float) -> str:
    return f"{x:+.2f}%"


def spark(values: list[float], width: int) -> str:
    """Solid block sparkline, lightly smoothed."""
    if width <= 0:
        return ""
    raw = _resample(values, width)
    v = [sum(raw[max(0, i - 1) : i + 1]) / len(raw[max(0, i - 1) : i + 1]) for i in range(len(raw))]
    lo, hi = min(v), max(v)
    rng = hi - lo or 1
    n = len(SPARK)
    return "".join(SPARK[min(n - 1, int((x - lo) / rng * (n - 0.001)))] for x in v)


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
    """Shorten to w cells, cutting at a word boundary when one is reasonably close."""
    if len(s) <= w:
        return s
    if w <= 1:
        return s[:w]
    cut = s[: w - 1]
    sp = cut.rstrip(",;:·-").rfind(" ")
    if sp >= w * 0.5:
        cut = cut[:sp].rstrip(",;:·-")
    return cut + "…"


def fmt_px(s: D.Security, v: float | None = None) -> str:
    if v is None and not s.has_quote:
        return "—"
    return s.fmt.format(s.last if v is None else v)


def chg(s: D.Security) -> str:
    return pct(s.chg_pct) if s.has_quote else "—"


SHORT = {"AUDUSD": "AUD"}  # compact codes for the narrow strip


class Pick(Message):
    """A widget wants this security loaded everywhere."""

    def __init__(self, sec: D.Security) -> None:
        super().__init__()
        self.sec = sec


# ---------------------------------------------------------------- index strip


class TopStrip(Widget, can_focus=True):
    """Markets strip. Selectable: ←/→ (h/l) load an index into chart and news."""

    BINDINGS = [
        Binding("left", "move(-1)", show=False),
        Binding("right", "move(1)", show=False),
        Binding("down,enter", "leave", show=False),
    ]
    cursor: reactive[int] = reactive(0, init=False)

    def __init__(self, idx: list[D.Security], **kw) -> None:
        super().__init__(**kw)
        self.idx = idx

    def action_move(self, d: int) -> None:
        self.cursor = (self.cursor + d) % len(self.idx)
        self.post_message(Pick(self.idx[self.cursor]))

    def action_leave(self) -> None:
        self.app.action_focus_list()

    def enter(self) -> None:
        """Explicit move into the strip (↑ from the list): load the strip's current index."""
        cur = self.app.sec
        if cur in self.idx:
            self.set_reactive(TopStrip.cursor, self.idx.index(cur))
        else:
            self.post_message(Pick(self.idx[self.cursor]))
        self.focus()

    def on_focus(self) -> None:
        # Focus can also land here by itself (e.g. after a layout change); never change
        # the loaded security on plain focus.
        self.refresh()

    def on_blur(self) -> None:
        self.refresh()

    def _tile_style(self, i: int) -> tuple[Style | None, bool]:
        sel = self.app.sec is self.idx[i]
        return (P.SELECT_BG if sel else None), sel

    def render(self) -> Text:
        w = self.size.width
        n = len(self.idx)
        out = Text(no_wrap=True, overflow="crop")
        foc = self.has_focus
        if w // n >= 16:
            tw = w // n
            l1, l2 = Text(), Text()
            for i, ix in enumerate(self.idx):
                tile_w = tw if i < n - 1 else w - tw * (n - 1)
                inner = tile_w - 4
                bg, sel = self._tile_style(i)
                code, p = ix.ticker, chg(ix)
                mark = "▍" if sel and foc else " "
                l1.append(mark, Style(color=P.ACCENT, bgcolor=bg))
                l1.append(code, Style(color=P.ACCENT if sel else P.MUTED, bold=sel, bgcolor=bg))
                l1.append(" " * max(1, inner - len(code) - len(p)), Style(bgcolor=bg))
                l1.append(p + " ", move_style(ix.chg_pct) + Style(bgcolor=bg))
                l2.append(mark, Style(color=P.ACCENT, bgcolor=bg))
                l2.append(fmt_px(ix).ljust(inner + 1), Style(color=P.TEXT, bold=True, bgcolor=bg))
                sep = " │" if i < n - 1 else "  "
                l1.append(sep, Style(color=P.BORDER))
                l2.append(sep, Style(color=P.BORDER))
            out.append_text(l1)
            out.append("\n")
            out.append_text(l2)
            return crop(out, w)
        # narrow: a 2-row grid of equal tiles; rotate so the selected one is shown
        def need(ix) -> int:
            val = f"{ix.last:,.0f}" if ix.last >= 1_000 and ix.has_quote else fmt_px(ix)
            return len(SHORT.get(ix.ticker, ix.ticker)) + len(val) + len(pct(ix.chg_pct)) + 6

        per_row = max(1, min(-(-n // 2), w // max(need(ix) for ix in self.idx)))
        tw = w // per_row
        shown = min(n, per_row * 2)
        cur = self.idx.index(self.app.sec) if self.app.sec in self.idx else 0
        start = 0 if cur < shown else cur - shown + 1
        order = [(start + k) % n for k in range(shown)]
        for ri in range(2):
            line = Text()
            row = order[ri * per_row : (ri + 1) * per_row]
            for k, i in enumerate(row):
                ix = self.idx[i]
                val = f"{ix.last:,.0f}" if ix.last >= 1_000 and ix.has_quote else fmt_px(ix)
                p = chg(ix)
                bg, sel = self._tile_style(i)
                cell = tw - 2  # room before the separator
                line.append("▍" if sel and foc else " ", Style(color=P.ACCENT, bgcolor=bg))
                code = SHORT.get(ix.ticker, ix.ticker)
                line.append(f"{code} ", Style(color=P.ACCENT if sel else P.MUTED, bold=sel, bgcolor=bg))
                line.append(val, Style(color=P.TEXT, bold=True, bgcolor=bg))
                pad = cell - 1 - len(code) - 1 - len(val) - len(p) - 1
                line.append(" " * max(1, pad), Style(bgcolor=bg))
                line.append(p + " ", move_style(ix.chg_pct) + Style(bgcolor=bg))
                line.append("│ " if k < len(row) - 1 else "", Style(color=P.BORDER))
            out.append_text(line)
            if ri == 0:
                out.append("\n")
        return crop(out, w)


# ---------------------------------------------------------------- lists with a cursor


class CursorList(Widget, can_focus=True):
    """Shared up/down/j/k behaviour; the app routes j/k here when the command bar is empty."""

    BINDINGS = [
        Binding("up", "move(-1)", show=False),
        Binding("down", "move(1)", show=False),
        Binding("home", "jump(0)", show=False),
        Binding("end", "jump(-1)", show=False),
        Binding("enter", "enter", show=False),
    ]
    cursor: reactive[int] = reactive(0, init=False)
    top = 0  # first visible row

    def count(self) -> int:
        return 0

    def action_move(self, d: int) -> None:
        if self.count():
            self.cursor = max(0, min(self.count() - 1, self.cursor + d))

    def action_jump(self, i: int) -> None:
        if self.count():
            self.cursor = i % self.count()

    def action_activate(self) -> None:
        pass

    def action_enter(self) -> None:
        # Enter that finishes a fast-typed command belongs to the command bar, not this list.
        try:
            if self.app.query_one("#cmd").value:
                return
        except Exception:
            pass
        self.action_activate()

    def window(self, visible: int) -> range:
        visible = max(1, visible)
        if self.cursor < self.top:
            self.top = self.cursor
        elif self.cursor >= self.top + visible:
            self.top = self.cursor - visible + 1
        self.top = max(0, min(self.top, max(0, self.count() - visible)))
        return range(self.top, min(self.count(), self.top + visible))

    def on_focus(self) -> None:
        self.refresh()

    def on_blur(self) -> None:
        self.refresh()


class Watchlist(CursorList):
    def __init__(self, secs: list[D.Security], **kw) -> None:
        super().__init__(**kw)
        self.secs = secs
        self.flash: dict[str, tuple[float, int]] = {}

    def count(self) -> int:
        return len(self.secs)

    def action_move(self, d: int) -> None:
        if d < 0 and self.cursor == 0:
            self.app.action_focus_strip()
            return
        super().action_move(d)

    def watch_cursor(self, _old: int, new: int) -> None:
        self.post_message(Pick(self.secs[new]))

    def action_activate(self) -> None:
        self.app.run_command("GP")

    def sync(self, sec: D.Security) -> None:
        if sec in self.secs and self.secs.index(sec) != self.cursor:
            self.set_reactive(Watchlist.cursor, self.secs.index(sec))
        self.refresh()

    def on_click(self, ev) -> None:
        i = self.top + ev.y - 1
        if 0 <= i < len(self.secs):
            self.cursor = i

    def render(self) -> Text:
        w = self.size.width
        show_vol = w >= 44
        tk_w, last_w, chg_w, vol_w = 6, 9, 8, (7 if show_vol else 0)
        sp_w = max(0, w - 1 - tk_w - last_w - chg_w - vol_w - 3)
        if sp_w < 4:
            sp_w = 0
        out = Text(no_wrap=True, overflow="crop")
        hdr = " " + "TICKER".ljust(tk_w) + "LAST".rjust(last_w) + "CHG".rjust(chg_w)
        if show_vol:
            hdr += "VOL".rjust(vol_w)
        if sp_w:
            hdr += "   " + "1M".ljust(sp_w)
        out.append(hdr.ljust(w) + "\n", Style(color=P.DIM))
        now = time.monotonic()
        for i in self.window(self.size.height - 1):
            s = self.secs[i]
            sel = s is self.app.sec
            bg = P.SELECT_BG if sel else None
            base = Style(bgcolor=bg)
            row = Text(style=base)
            row.append("▍" if sel and self.has_focus else " ", Style(color=P.ACCENT, bgcolor=bg))
            row.append(s.ticker.ljust(tk_w), Style(color=P.ACCENT if sel else P.TEXT, bold=True, bgcolor=bg))
            fl = self.flash.get(s.ticker)
            last_style = Style(color=P.TEXT, bgcolor=bg)
            if fl and now - fl[0] < 0.7:
                last_style = Style(color=P.UP if fl[1] > 0 else P.DOWN, bgcolor=bg, bold=True)
            row.append(fmt_px(s).rjust(last_w), last_style)
            row.append(chg(s).rjust(chg_w), move_style(s.chg_pct) + base)
            if show_vol:
                row.append(D.fmt_big(s.volume).rjust(vol_w), Style(color=P.MUTED, bgcolor=bg))
            if sp_w and len(s.spark) > 1:
                row.append("   ")
                trend = s.spark[-1] - s.spark[0]
                col = _lerp_hex(P.UP if trend >= 0 else P.DOWN, P.PANEL, 0.25)
                row.append(spark(s.spark, sp_w), Style(color=col, bgcolor=bg))
            row.append(" " * max(0, w - row.cell_len), base)
            out.append_text(row)
            out.append("\n")
        return crop(out, w)


class WatchStrip(Widget, can_focus=True):
    """One-line watchlist for narrow terminals."""

    BINDINGS = [
        Binding("left", "move(-1)", show=False),
        Binding("right", "move(1)", show=False),
        Binding("up", "strip", show=False),
    ]

    def __init__(self, secs: list[D.Security], **kw) -> None:
        super().__init__(**kw)
        self.secs = secs

    def action_strip(self) -> None:
        self.app.action_focus_strip()

    def action_move(self, d: int) -> None:
        cur = self.secs.index(self.app.sec) if self.app.sec in self.secs else 0
        self.post_message(Pick(self.secs[(cur + d) % len(self.secs)]))

    def on_focus(self) -> None:
        self.refresh()

    def on_blur(self) -> None:
        self.refresh()

    def render(self) -> Text:
        w = self.size.width
        cur = self.secs.index(self.app.sec) if self.app.sec in self.secs else -1
        items = []
        for i, s in enumerate(self.secs):
            t = Text()
            sel = i == cur
            bg = P.SELECT_BG if sel else None
            t.append(" " + s.ticker + " ", Style(color=P.ACCENT if sel else P.TEXT, bold=True, bgcolor=bg))
            t.append(pct(s.chg_pct) + " ", move_style(s.chg_pct) + Style(bgcolor=bg))
            items.append(t)
        # start so that the selected item is visible, preferring to show it near the left third
        start = 0
        if cur >= 0:
            start = cur
            used = items[cur].cell_len
            while start > 0 and used + items[start - 1].cell_len + 1 <= w * 0.4:
                start -= 1
                used += items[start].cell_len + 1
        out = Text(no_wrap=True, overflow="crop")
        out.append("‹ " if start > 0 else "  ", Style(color=P.DIM))
        for t in items[start:]:
            if out.cell_len + t.cell_len + 3 > w:
                out.append(" " * max(0, w - out.cell_len - 1))
                out.append("›", Style(color=P.DIM))
                break
            out.append_text(t)
            out.append(" ")
        return crop(out, w)


class Portfolio(CursorList):
    def __init__(self, lookup: dict[str, D.Security], **kw) -> None:
        super().__init__(**kw)
        self.lookup = lookup

    def count(self) -> int:
        return len(D.PORTFOLIO)

    def watch_cursor(self, _old: int, new: int) -> None:
        self.post_message(Pick(self.lookup[D.PORTFOLIO[new][0]]))

    def action_activate(self) -> None:
        self.app.run_command("GP")

    def render(self) -> Text:
        w = self.size.width
        cols = [("TICKER", 6, "l"), ("QTY", 5, "r"), ("AVG", 9, "r"), ("LAST", 9, "r"), ("P&L", 9, "r"), ("%", 8, "r")]
        # drop less important columns until the table fits
        for drop in ("AVG", "QTY", "LAST"):
            if sum(c[1] for c in cols) + 1 <= w:
                break
            cols = [c for c in cols if c[0] != drop]
        spare = w - 1 - sum(c[1] for c in cols)
        if spare > 0:  # spread spare width over the numeric columns
            num = len(cols) - 1
            cols = [cols[0]] + [(n, cw + spare // num + (1 if k < spare % num else 0), a)
                                for k, (n, cw, a) in enumerate(cols[1:])]
        out = Text(no_wrap=True, overflow="crop")
        hdr = " " + "".join(n.ljust(cw) if a == "l" else n.rjust(cw) for n, cw, a in cols)
        out.append(hdr + "\n", Style(color=P.DIM))
        tot_cost = tot_val = 0.0
        rows = []
        for t, qty, avg in D.PORTFOLIO:
            s = self.lookup[t]
            cost, val = qty * avg, qty * (s.last if s.has_quote else avg)
            tot_cost += cost
            tot_val += val
            rows.append((s, qty, avg, val - cost, (val / cost - 1) * 100))
        visible = max(0, self.size.height - 3)
        for i in self.window(visible):
            s, qty, avg, pnl, pp = rows[i]
            sel = s is self.app.sec
            bg = P.SELECT_BG if sel else None
            line = Text(style=Style(bgcolor=bg))
            line.append("▍" if sel and self.has_focus else " ", Style(color=P.ACCENT, bgcolor=bg))
            vals = {"TICKER": (s.ticker, Style(color=P.ACCENT if sel else P.TEXT, bold=True)),
                    "QTY": (f"{qty:,g}", Style(color=P.MUTED)),
                    "AVG": (f"{avg:,.2f}", Style(color=P.MUTED)),
                    "LAST": (f"{s.last:,.2f}", Style(color=P.TEXT)),
                    "P&L": (f"{pnl:+,.0f}", move_style(pnl)),
                    "%": (pct(pp), move_style(pp))}
            for n, cw, a in cols:
                v, st = vals[n]
                line.append(v.ljust(cw) if a == "l" else v.rjust(cw), st + Style(bgcolor=bg))
            line.append(" " * max(0, w - line.cell_len), Style(bgcolor=bg))
            out.append_text(line)
            out.append("\n")
        out.append(" " + "─" * (w - 2) + "\n", Style(color=P.GRID))
        pnl, pp = tot_val - tot_cost, (tot_val / tot_cost - 1) * 100
        tot = Text()
        tot.append(" TOTAL", Style(color=P.MUTED, bold=True))
        right = Text()
        right.append(f"{D.fmt_big(tot_val)}  ", Style(color=P.TEXT, bold=True))
        right.append(f"{pnl:+,.0f}", move_style(pnl, bold=True))
        right.append(pct(pp).rjust(8), move_style(pp, bold=True))
        tot.append(" " * max(1, w - tot.cell_len - right.cell_len))
        tot.append_text(right)
        out.append_text(tot)
        return crop(out, w)

    def content_rows(self) -> int:
        return len(D.PORTFOLIO) + 3


# ---------------------------------------------------------------- economic calendar


class EcoCalendar(Widget):
    """Calendar rows from app.eco_rows (desk.eco.rows): dot colour = impact, actual bold when known.
    The dashboard panel keeps medium and high impact; the ECO modal shows everything."""

    def __init__(self, *a, min_impact: int = 2, **kw) -> None:
        super().__init__(*a, **kw)
        self.min_impact = min_impact

    def _rows(self) -> list[tuple]:
        rows = [r for r in getattr(self.app, "eco_rows", D.ECO)
                if r[0] not in ("past", "next") or r[7] >= self.min_impact]
        out: list[tuple] = []
        for r in rows:  # a day marker with nothing under it goes
            marker = r[0] not in ("past", "next")
            if marker and out and out[-1][0] not in ("past", "next", "now"):
                out[-1] = r
            else:
                out.append(r)
        while out and out[-1][0] not in ("past", "next", "now"):
            out.pop()
        return out

    def render(self) -> Text:
        w = self.size.width
        wide = w >= 44
        val_w = 7 if wide else 6
        pre = 14 if wide else 9  # " 08:30 AU ● " vs " 08:30 ● "
        ev_w = w - pre - val_w * 2
        out = Text(no_wrap=True, overflow="crop")
        hdr = " TIME  " + ("CTY  " if wide else "") + "  " + "EVENT".ljust(ev_w)
        hdr += "ACT".rjust(val_w) + "FCST".rjust(val_w)
        out.append(hdr + "\n", Style(color=P.DIM))
        rows = 0
        data = self._rows()
        if not any(r[0] in ("past", "next") for r in data):
            st = getattr(self.app, "eco_status", "")
            out.append(f" {'loading…' if st == 'loading' else 'no data'}", Style(color=P.DIM))
            return crop(out, w)
        for day, t, c, ev, act, fc, pr, imp in data:
            if rows >= self.size.height - 1:
                break
            if day not in ("past", "next"):
                lab = f" {day} "
                col = _lerp_hex(P.ACCENT, P.PANEL, 0.45) if day == "now" else P.DIM
                out.append(" ───" + lab + "─" * max(0, w - len(lab) - 5) + "\n", Style(color=col))
                rows += 1
                continue
            past = day == "past"
            out.append(f" {t} ", Style(color=P.DIM if past else P.MUTED))
            if wide:
                out.append(f" {c} ", Style(color=P.DIM if past else P.MUTED))
            dot_col = {3: P.ACCENT, 2: P.MUTED, 1: P.GRID, 0: P.DIM}.get(imp, P.GRID)
            dot = "○" if imp == 0 else "●"  # hollow: holiday, markets shut
            out.append(f" {dot} " if wide else f"{dot} ", Style(color=dot_col))
            out.append(fit(ev, ev_w - 1).ljust(ev_w), Style(color=P.MUTED if past else P.TEXT))
            out.append((act or "—").rjust(val_w), Style(color=P.TEXT if act else P.GRID, bold=bool(act)))
            out.append((fc or "—").rjust(val_w), Style(color=P.MUTED if fc else P.GRID))
            out.append("\n")
            rows += 1
        return crop(out, w)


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
        if s.kind == "index":
            yk_long, yk_short = "Index", "Index"
        elif s.kind == "expr":
            yk_long, yk_short = "Expression", "Expr"
        else:
            cc = "AU" if s.exchange == "ASX" else "US"
            yk_long, yk_short = f"{cc} Equity", cc
        tabs = Text()
        for tf in D.TIMEFRAMES:
            if tf == self.tf:
                tabs.append(f" {tf} ", Style(color=P.BG, bgcolor=P.ACCENT, bold=True))
            else:
                tabs.append(f" {tf} ", Style(color=P.MUTED))
            if w >= 50:
                tabs.append(" ")
        l1 = Text()
        for variant in range(4):
            l1 = Text()
            l1.append(s.ticker, Style(color=P.ACCENT, bold=True))
            l1.append(" " + (yk_long if variant < 2 else yk_short) + "   ", Style(color=P.DIM))
            if variant < 3:
                l1.append(s.name, Style(color=P.TEXT))
            if variant < 1:
                l1.append(f"  ·  {s.sector}", Style(color=P.DIM))
            if l1.cell_len + tabs.cell_len + 1 <= w:
                break
        l1.append(" " * max(1, w - l1.cell_len - tabs.cell_len))
        l1.append_text(tabs)
        out.append_text(l1)
        out.append("\n")
        ser = s.series.get(self.tf) or [s.prev_close, s.last]
        ref = s.prev_close if self.tf == "1D" else ser[0]
        ch = s.last - ref
        chp = ch / ref * 100 if ref else 0.0
        l2 = Text()
        l2.append(fmt_px(s), Style(color=P.TEXT, bold=True))
        chs = fmt_px(s, abs(ch))
        # A % move only means something for a ratio or a price; on a spread it flips sign at zero.
        spread = s.kind == "expr" and s.expr_node[0] == "bin" and s.expr_node[1] in "+-"
        l2.append(f"  {'+' if ch >= 0 else '-'}{chs}" + ("" if spread else f"  {chp:+.2f}%"),
                  move_style(ch, bold=True))
        l2.append(f"  {self.tf}", Style(color=P.DIM))
        z, mu, sd = getattr(s, "z", (None, None, None))
        if s.kind == "expr" and z is not None:
            zc = P.ACCENT if abs(z) >= 2 else P.TEXT
            l2.append("   ")
            l2.append(" z ", Style(color=P.DIM, bgcolor=P.RAISED))
            l2.append(f"{z:+.2f}σ ", Style(color=zc, bgcolor=P.RAISED, bold=True))
            l2.append(f"  1Y μ {fmt_px(s, mu)}  σ {fmt_px(s, sd)}", Style(color=P.DIM))
        for stats in (f"O {fmt_px(s, ser[0])}   H {fmt_px(s, max(ser))}   L {fmt_px(s, min(ser))}",
                      f"H {fmt_px(s, max(ser))}  L {fmt_px(s, min(ser))}"):
            if w - l2.cell_len - len(stats) - 2 >= 0:
                l2.append(" " * (w - l2.cell_len - len(stats)))
                l2.append(stats, Style(color=P.MUTED))
                break
        out.append_text(l2)
        return crop(out, w)


class PriceChart(Widget):
    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.sec: D.Security | None = None
        self.tf = "1D"
        self.now = datetime.now()
        self.note = ""

    def render(self) -> Text:
        s = self.sec
        if s is None or self.size.height < 4:
            return Text()
        prices = s.series.get(self.tf)
        if not prices or len(prices) < 2:
            msg = self.note or "loading chart…"
            t = Text(no_wrap=True)
            t.append("\n" * (self.size.height // 2) + msg.center(self.size.width), Style(color=P.DIM))
            return t
        times = s.times.get(self.tf) or D.axis_times(self.tf, len(prices), self.now)
        ref = s.prev_close if self.tf == "1D" and s.has_quote else None
        return crop(render_chart(self.size.width, self.size.height, prices, s.volumes[self.tf], times,
                                 self.tf, ref), self.size.width)


class KeyStats(Widget):
    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.sec: D.Security | None = None

    @staticmethod
    def _range(s: D.Security, lo: float, hi: float, w: int) -> Text:
        t = Text()
        a, b = fmt_px(s, lo), fmt_px(s, hi)
        bar_w = max(4, w - len(a) - len(b) - 2)
        pos = int((s.last - lo) / ((hi - lo) or 1) * (bar_w - 1))
        t.append(a + " ", Style(color=P.MUTED))
        t.append("━" * pos, Style(color=P.GRID))
        t.append("●", Style(color=P.ACCENT))
        t.append("━" * (bar_w - pos - 1), Style(color=P.GRID))
        t.append(" " + b, Style(color=P.MUTED))
        return t

    def lines_needed(self, w: int) -> int:
        return len(self._lines(w)) if self.sec else 2

    def _lines(self, w: int) -> list[Text]:
        s = self.sec
        lo52, hi52 = s.wk52
        if s.kind == "expr":
            z, mu, sd = getattr(s, "z", (None, None, None))
            cells = [(sym, f"{leg.fmt.format(leg.last)}") for sym, leg in s.legs]
            if z is not None:
                cells += [("z 1Y", f"{z:+.2f}σ"), ("μ", fmt_px(s, mu)), ("σ", fmt_px(s, sd))]
        elif s.kind == "index":
            cells = [("Open", fmt_px(s, s.day_open)), ("Prev", fmt_px(s, s.prev_close)),
                     ("High", fmt_px(s, s.day_high)), ("Low", fmt_px(s, s.day_low)),
                     ("Chg", pct(s.chg_pct))]
        else:
            cells = [("Open", f"{s.day_open:,.2f}"), ("Prev", f"{s.prev_close:,.2f}"),
                     ("Vol", D.fmt_big(s.volume)), ("Avg", D.fmt_big(s.avg_volume)),
                     ("Mkt cap", D.fmt_big(s.mkt_cap)), ("P/E", f"{s.pe:.1f}")]
        per = len(cells)
        while per > 1 and sum(len(l) + len(v) + 2 for l, v in cells[:per]) + 3 * (per - 1) > w:
            per -= 1
        per = -(-len(cells) // -(-len(cells) // per))  # balance rows
        grid = [cells[i : i + per] for i in range(0, len(cells), per)]
        lab_w = [max(len(r[c][0]) for r in grid if c < len(r)) for c in range(per)]
        val_w = [max(len(r[c][1]) for r in grid if c < len(r)) for c in range(per)]
        spare = max(0, w - sum(lab_w) - sum(val_w) - 2 * per)
        lines: list[Text] = []
        for chunk in grid:
            line = Text()
            for k, (label, val) in enumerate(chunk):
                extra = spare // per + (1 if k < spare % per else 0)
                line.append(f" {label.ljust(lab_w[k])} ", Style(color=P.DIM))
                line.append(val.ljust(val_w[k]) + " " * extra, Style(color=P.TEXT))
            lines.append(line)
        ranges = [("Day", s.day_low, s.day_high), ("52w", lo52, hi52)]
        if w >= 80:
            half = w // 2
            line = Text()
            for label, lo, hi in ranges:
                line.append(f" {label} ", Style(color=P.DIM))
                line.append_text(self._range(s, lo, hi, half - len(label) - 4))
                line.append("   ")
            lines.append(line)
        else:
            for label, lo, hi in ranges:
                line = Text()
                line.append(f" {label} ", Style(color=P.DIM))
                line.append_text(self._range(s, lo, hi, w - len(label) - 3))
                lines.append(line)
        return lines

    def render(self) -> Text:
        out = Text(no_wrap=True, overflow="crop")
        if self.sec is None:
            return out
        for i, line in enumerate(self._lines(self.size.width)):
            if i:
                out.append("\n")
            out.append_text(line)
        return crop(out, self.size.width)


# ---------------------------------------------------------------- news


SENT = {1: ("▲ POS", P.UP), -1: ("▼ NEG", P.DOWN), 0: ("• NEU", P.DIM), None: ("", P.DIM)}


def wrap(text: str, w: int, max_lines: int) -> list[str]:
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


class NewsFeed(CursorList):
    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.items: list[tuple[str, int, str, int]] = []
        self.empty = ""

    def count(self) -> int:
        return len(self.items)

    def set_items(self, items) -> None:
        self.items = items
        self.set_reactive(NewsFeed.cursor, 0)
        self.top = 0
        self.refresh()

    def watch_cursor(self) -> None:
        self.refresh()

    def action_activate(self) -> None:
        if self.items:
            self.app.open_story(self.items[self.cursor])

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        out = Text(no_wrap=True, overflow="crop")
        focused = self.has_focus
        compact = h < 12 or w < 34  # one line per headline when space is tight
        if not self.items and self.empty:
            out.append(f"  {self.empty}", Style(color=P.DIM))
        wrapped = [wrap(it[2], w - 3, 1 if compact else 2) for it in self.items]
        heights = [1 + len(ls) + (0 if compact else 1) for ls in wrapped]
        # scroll so the cursor item is fully visible
        self.top = min(self.top, self.cursor)
        while self.top < self.cursor and sum(heights[self.top : self.cursor + 1]) > h + (0 if compact else 1):
            self.top += 1
        used = 0
        for i in range(self.top, len(self.items)):
            if used + heights[i] - (0 if compact else 1) > h:
                break
            used += heights[i]
            src, age, head, sent = self.items[i]
            sel = focused and i == self.cursor
            bg = P.SELECT_BG if sel else None
            bar = Style(color=P.ACCENT, bgcolor=bg)
            tag, col = SENT[sent]
            meta = Text(style=Style(bgcolor=bg))
            meta.append("▍" if sel else " ", bar)
            meta.append(f"{D.fmt_age(age):>3}  ", Style(color=P.MUTED, bgcolor=bg))
            meta.append(src, Style(color=P.ACCENT if sel else P.MUTED, bold=True, bgcolor=bg))
            meta.append(" " * max(1, w - meta.cell_len - len(tag) - 1), Style(bgcolor=bg))
            meta.append(tag + " ", Style(color=col, bgcolor=bg))
            out.append_text(meta)
            out.append("\n")
            for ln in wrapped[i]:
                row = Text(style=Style(bgcolor=bg))
                row.append("▍" if sel else " ", bar)
                row.append("  " + ln, Style(color=P.TEXT, bgcolor=bg))
                row.append(" " * max(0, w - row.cell_len), Style(bgcolor=bg))
                out.append_text(row)
                out.append("\n")
            if not compact:
                out.append("\n")
        return crop(out, w)


class TopStories(Widget):
    def render(self) -> Text:
        w = self.size.width
        out = Text(no_wrap=True, overflow="crop")
        if not D.TOP_STORIES:
            out.append(" loading market headlines…", Style(color=P.DIM))
        for i, (src, age, head) in enumerate(D.TOP_STORIES[: self.size.height]):
            meta = f"{src} {D.fmt_age(age)}"
            num = f" {i + 1:>2} " if len(D.TOP_STORIES) > 9 else f" {i + 1} "
            out.append(num, Style(color=P.ACCENT, bold=True))
            hw = w - len(num) - len(meta) - 2
            out.append(fit(head, hw).ljust(hw + 1), Style(color=P.TEXT))
            out.append(meta + " ", Style(color=P.DIM))
            out.append("\n")
        return crop(out, w)


# ---------------------------------------------------------------- footer + completions


class HintFooter(Widget):
    """Context hints, lazygit/helix style: a mode pill, then key/meaning pairs that fit."""

    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.mode = "WATCH"
        self.hints: list[tuple[str, str]] = []

    def show(self, mode: str, hints: list[tuple[str, str]]) -> None:
        self.mode, self.hints = mode, hints
        self.refresh()

    def render(self) -> Text:
        w = self.size.width
        out = Text(no_wrap=True, overflow="crop")
        out.append(f" {self.mode} ", Style(color=P.BG, bgcolor=P.ACCENT, bold=True))
        out.append(" ")
        for k, v in self.hints:
            piece = Text()
            piece.append(" " + k, Style(color=P.TEXT, bold=True))
            piece.append(" " + v + " ", Style(color=P.DIM))
            if out.cell_len + piece.cell_len > w:
                break
            out.append_text(piece)
        return crop(out, w)


class Completions(Widget):
    """Drop-up list under the command bar while typing."""

    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.items: list[tuple[str, str, list[int]]] = []
        self.cursor = 0

    def set_items(self, items) -> None:
        self.items = items
        self.cursor = 0
        self.display = bool(items)
        self.styles.height = min(len(items), 8) + 2
        self.refresh()

    def move(self, d: int) -> None:
        if self.items:
            self.cursor = (self.cursor + d) % len(self.items)
            self.refresh()

    def current(self) -> str | None:
        return self.items[self.cursor][0] if self.items else None

    def render(self) -> Text:
        w = self.size.width
        out = Text(no_wrap=True, overflow="crop")
        n = min(len(self.items), 8)
        start = max(0, min(self.cursor - n + 1, len(self.items) - n)) if self.cursor >= n else 0
        cmd_w = max((len(c) for c, _, _ in self.items), default=4) + 3
        for i in range(start, start + n):
            cmd, desc, hits = self.items[i]
            sel = i == self.cursor
            bg = P.SELECT_BG if sel else None
            line = Text(style=Style(bgcolor=bg))
            line.append("❯ " if sel else "  ", Style(color=P.ACCENT, bgcolor=bg))
            for j, ch in enumerate(cmd):
                line.append(ch, Style(color=P.ACCENT if j in hits else P.TEXT, bold=j in hits or sel, bgcolor=bg))
            line.append(" " * (cmd_w - len(cmd)), Style(bgcolor=bg))
            line.append(fit(desc, max(0, w - line.cell_len - 1)), Style(color=P.MUTED, bgcolor=bg))
            line.append(" " * max(0, w - line.cell_len), Style(bgcolor=bg))
            out.append_text(line)
            if i < start + n - 1:
                out.append("\n")
        return crop(out, w)
