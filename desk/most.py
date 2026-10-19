"""MOST: most active (by $ volume), top gainers and top losers, ranked within the S&P 500 or ASX 200."""

from __future__ import annotations

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from . import palette as P
from . import universe as U
from .eqs import _age
from .market import MarketBody, MarketScreen, compact, hbar, heat_bg, st
from .widgets import crop, fit

MARKETS = [("US", "S&P 500"), ("ASX", "ASX 200")]
PANES = [("ACTIVE", "most active · $ volume"), ("GAINERS", "top gainers"), ("LOSERS", "top losers")]


class MostBody(MarketBody):
    BINDINGS = [
        Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False),
        Binding("left,h", "pane(-1)", show=False), Binding("right,l", "pane(1)", show=False),
        Binding("left_square_bracket,right_square_bracket", "market", show=False),
        Binding("enter", "load", show=False),
    ]

    def __init__(self, scr, **kw) -> None:
        super().__init__(scr, **kw)
        self.mkt, self.pane, self.cursor = 0, 0, 0
        self._lists: list[list[dict]] = [[], [], []]

    def lists(self) -> list[list[dict]]:
        mkt = MARKETS[self.mkt][0]
        rows = [r for r in (U.demo_rows() if self.app.demo else U.rows()) if r["mkt"] == mkt]
        active = sorted(rows, key=lambda r: -r["turnover"])
        gain = sorted((r for r in rows if r["chg"] > 0), key=lambda r: -r["chg"])
        lose = sorted((r for r in rows if r["chg"] < 0), key=lambda r: r["chg"])
        return [active, gain, lose]

    def action_move(self, d: int) -> None:
        n = len(self._lists[self.pane])
        self.cursor = max(0, min(n - 1, self.cursor + d))
        self.refresh()

    def action_pane(self, d: int) -> None:
        self.pane = (self.pane + d) % 3
        self.cursor = min(self.cursor, max(0, len(self._lists[self.pane]) - 1))
        self.refresh()

    def action_market(self) -> None:
        self.mkt = 1 - self.mkt
        self.cursor = 0
        self.scr.paint()

    def action_load(self) -> None:
        lst = self._lists[self.pane]
        if lst:
            self.app.run_from_research(lst[min(self.cursor, len(lst) - 1)]["sym"])

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        out = Text(no_wrap=True, overflow="crop")
        self._lists = lists = self.lists()
        if not any(lists):
            out.append(f"\n  {'loading quotes…' if U.STATE['busy'] else 'no data'}", st(P.DIM))
            return out
        # market tabs
        tabs = Text(no_wrap=True)
        for i, (_, lab) in enumerate(MARKETS):
            tabs.append(f" {lab} ", st(P.BG, P.ACCENT, True) if i == self.mkt else st(P.MUTED))
            tabs.append(" ")
        tabs.append(" [ ]", st(P.DIM))
        out.append_text(tabs)
        out.append("\n\n")
        gap = 2
        pw = (w - 2 * gap) // 3
        n = max(1, h - 4)
        panes = [self._pane(i, lists[i], pw, n) for i in range(3)]
        for r in range(n + 1):
            line = Text(no_wrap=True)
            for i, p in enumerate(panes):
                line.append_text(p[r] if r < len(p) else Text(" " * pw))
                if i < 2:
                    line.append(" " * gap)
            out.append_text(line)
            out.append("\n")
        return crop(out, w)

    def _pane(self, i: int, rows: list[dict], pw: int, n: int) -> list[Text]:
        title, _ = PANES[i]
        focused = i == self.pane
        head = Text(no_wrap=True)
        head.append(f" {title} ", st(P.BG, P.ACCENT, True) if focused else st(P.TEXT, P.RAISED, True))
        head.append(f" {len(rows)}", st(P.DIM))
        head.append(" " * max(0, pw - head.cell_len))
        out = [head]
        rows = rows[:n]
        show_name = pw >= 52
        code_w, px_w, chg_w = 7, 10, 8
        val_w = 7 if i == 0 else 0
        name_w = max(0, min(22, pw - code_w - px_w - chg_w - val_w - 12)) if show_name else 0
        bar_w = max(4, pw - code_w - name_w - px_w - chg_w - val_w - 1)
        top = rows[0] if rows else None
        scale = (top["turnover"] if i == 0 else abs(top["chg"])) if top else 1
        for k, r in enumerate(rows):
            sel = focused and k == self.cursor
            bg = P.SELECT_BG if sel else None
            t = Text(no_wrap=True)
            code = r["code"].replace(".AX", "")
            t.append(f" {code:<{code_w - 1}}", st(P.ACCENT if sel else P.TEXT, bg, True))
            if name_w:
                t.append(f"{fit(r['name'], name_w - 1):<{name_w}}", st(P.MUTED, bg))
            px = f"{'A$' if r['mkt'] == 'ASX' else ''}{r['px']:,.2f}"
            t.append(f"{px:>{px_w - 1}} ", st(P.TEXT, bg))
            x = r["chg"]
            t.append(f"{x:+.2f}%".rjust(chg_w - 1) + " ", st(P.UP if x >= 0 else P.DOWN, bg or heat_bg(x, 5.0), True))
            if i == 0:
                frac = (r["turnover"] / scale) ** 0.5 if scale else 0  # sqrt: the leader doesn't flatten the rest
                t.append(" " + hbar(frac, bar_w - 1), st(P.MUTED if sel else P.VOL, bg))
                t.append(f"{compact(r['turnover']):>{val_w - 1}} ", st(P.MUTED, bg))
            else:
                frac = abs(x) / scale if scale else 0
                t.append(" " + hbar(frac, bar_w - 1), st(P.UP if x >= 0 else P.DOWN, bg))
            out.append(crop(t, pw))
        return out


class MostScreen(MarketScreen):
    FUNC = "MOST"

    def make_body(self) -> Widget:
        return MostBody(self, id="most")

    def on_mount(self) -> None:
        super().on_mount()
        if not self.app.demo:
            U.ensure(self.refresh_soon)
            self.paint()

    def body_keys(self) -> str:
        return "jkhl"

    def market_chips(self) -> list[tuple[str, str]]:
        mkt = MARKETS[self.body.mkt][1] if hasattr(self.body, "mkt") else "S&P 500"
        out = [(f"{mkt} members only", P.TEXT)]
        if self.app.demo:
            return out + [("SAMPLE", P.DIM)]
        s = U.STATE
        if s["busy"] and s["total"]:
            out.append((f"loading {s['done']}/{s['total']}", P.ACCENT))
        if s["cached_age"] is not None:
            out.append((f"cached {_age(s['cached_age'])} ago", P.DIM))
        elif s["at"]:
            out.append(("Yahoo ~15m delayed", P.DIM))
        if s["stale"]:
            out.append(("stale", P.ACCENT))
        return out

    def hints(self) -> list[tuple[str, str]]:
        return [("← → h l", "list"), ("↑↓ j k", "row"), ("⏎", "load"), ("[ ]", "US / ASX")]
