"""EQS: equity screener over the S&P 500 + ASX 200. Sector heat tiles, filter chips, a sortable table."""

from __future__ import annotations

import math
import time

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from . import palette as P
from . import universe as U
from .market import MarketBody, MarketScreen, compact, heat_bg, hbar, rbar, st
from .widgets import crop, fit

UNIVERSES = ["ALL", "US", "ASX"]
SECTOR_OPTS = ["all"] + list(U.SECTORS.values())
PE_OPTS = [("any", None), ("<15", (0, 15)), ("15-25", (15, 25)), ("25-40", (25, 40)), (">40", (40, 1e9))]
CAP_OPTS = [("any", None), (">200B", (200e9, 1e15)), ("50-200B", (50e9, 200e9)), ("10-50B", (10e9, 50e9)),
            ("<10B", (0, 10e9))]
MOVE_OPTS = [("any", None), ("≥+2%", (2, 1e9)), ("up", (0, 1e9)), ("down", (-1e9, 0)), ("≤−2%", (-1e9, -2))]
# sort key, header, default descending
SORTS = [("code", "TICKER", False), ("chg", "CHG", True), ("cap", "MKT CAP", True), ("pe", "P/E", False),
         ("turnover", "$VOL", True), ("r52", "52W", True)]


class EqsBody(MarketBody):
    BINDINGS = [
        Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False),
        Binding("pageup", "move(-15)", show=False), Binding("pagedown", "move(15)", show=False),
        Binding("home", "move(-100000)", show=False),
        Binding("left", "sort(-1)", show=False), Binding("right", "sort(1)", show=False),
        Binding("minus", "flip", show=False), Binding("enter", "load", show=False),
        Binding("1", "cycle('uni')", show=False), Binding("2", "cycle('sector')", show=False),
        Binding("3", "cycle('pe')", show=False), Binding("4", "cycle('cap')", show=False),
        Binding("5", "cycle('move')", show=False), Binding("0", "reset", show=False),
    ]

    def __init__(self, scr, **kw) -> None:
        super().__init__(scr, **kw)
        self.f = {"uni": 0, "sector": 0, "pe": 0, "cap": 0, "move": 0}
        self.sort_i, self.desc = 2, True
        self.cursor, self.top = 0, 0
        self._rows: list[dict] = []

    # -------- data

    def all_rows(self) -> list[dict]:
        return U.demo_rows() if self.app.demo else U.rows()

    def filtered(self) -> list[dict]:
        uni = UNIVERSES[self.f["uni"]]
        sector = SECTOR_OPTS[self.f["sector"]]
        pe, cap, mv = PE_OPTS[self.f["pe"]][1], CAP_OPTS[self.f["cap"]][1], MOVE_OPTS[self.f["move"]][1]
        out = []
        for r in self.all_rows():
            if uni != "ALL" and r["mkt"] != uni:
                continue
            if sector != "all" and r["sector"] != sector:
                continue
            if pe and not (r["pe"] is not None and pe[0] <= r["pe"] < pe[1]):
                continue
            if cap and not (r["cap"] is not None and cap[0] <= r["cap"] < cap[1]):
                continue
            if mv and not (mv[0] <= r["chg"] <= mv[1]) or mv and mv == (0, 1e9) and r["chg"] <= 0:
                continue
            out.append(r)
        key, _, _ = SORTS[self.sort_i]
        missing = [r for r in out if r[key] is None]
        have = sorted((r for r in out if r[key] is not None), key=lambda r: r[key], reverse=self.desc)
        return have + missing  # no P/E etc. always sinks

    # -------- keys

    def action_move(self, d: int) -> None:
        self.cursor = max(0, min(len(self._rows) - 1, self.cursor + d))
        self.refresh()

    def action_sort(self, d: int) -> None:
        self.sort_i = (self.sort_i + d) % len(SORTS)
        self.desc = SORTS[self.sort_i][2]
        self.cursor = 0
        self.refresh()

    def action_flip(self) -> None:
        self.desc = not self.desc
        self.cursor = 0
        self.refresh()

    def action_cycle(self, name: str) -> None:
        n = {"uni": len(UNIVERSES), "sector": len(SECTOR_OPTS), "pe": len(PE_OPTS), "cap": len(CAP_OPTS),
             "move": len(MOVE_OPTS)}[name]
        self.f[name] = (self.f[name] + 1) % n
        self.cursor = 0
        self.scr.paint()

    def action_reset(self) -> None:
        self.f = dict.fromkeys(self.f, 0)
        self.cursor = 0
        self.scr.paint()

    def action_load(self) -> None:
        if self._rows:
            self.app.run_from_research(self._rows[self.cursor]["sym"])

    # -------- render

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        out = Text(no_wrap=True, overflow="crop")
        everything = self.all_rows()
        if not everything:
            busy = U.STATE["busy"]
            out.append(f"\n  {'loading constituents…' if busy else 'no data'}", st(P.DIM))
            return out
        out.append_text(self._tiles(everything, w))
        out.append("\n")
        self._rows = rows = self.filtered()
        self.cursor = min(self.cursor, max(0, len(rows) - 1))
        out.append_text(self._filters(len(rows), w))
        out.append("\n")
        cols = self._layout(w)
        out.append_text(self._header(cols))
        out.append("\n")
        body_h = max(1, h - 3)
        if self.cursor < self.top:
            self.top = self.cursor
        elif self.cursor >= self.top + body_h:
            self.top = self.cursor - body_h + 1
        self.top = max(0, min(self.top, max(0, len(rows) - body_h)))
        cap_hi = max((r["cap"] for r in rows if r["cap"]), default=1) or 1
        cap_lo = 0
        tmax = max((r["turnover"] for r in rows), default=1) or 1
        for i in range(self.top, min(len(rows), self.top + body_h)):
            out.append_text(self._row(rows[i], cols, i == self.cursor, cap_lo, cap_hi, tmax))
            out.append("\n")
        if not rows:
            out.append("  nothing matches · 0 resets filters", st(P.DIM))
        return crop(out, w)

    def _tiles(self, rows: list[dict], w: int) -> Text:
        """Sector heat tiles: average move per sector; the sector filter is the amber tile."""
        uni = UNIVERSES[self.f["uni"]]
        by: dict[str, list[float]] = {}
        for r in rows:
            if uni == "ALL" or r["mkt"] == uni:
                by.setdefault(r["sector"], []).append(r["chg"])
        avg = sorted(((sum(v) / len(v), s) for s, v in by.items()), reverse=True)
        t = Text(no_wrap=True)
        sel = SECTOR_OPTS[self.f["sector"]]
        for a, s in avg:
            label = f" {s} {a:+.1f} "
            if t.cell_len + len(label) + 1 > w:
                break
            if s == sel:
                t.append(label, st(P.BG, P.ACCENT, True))
            else:
                t.append(f" {s} ", st(P.TEXT, heat_bg(a, 2.0)))
                t.append(f"{a:+.1f} ", st(P.UP if a >= 0 else P.DOWN, heat_bg(a, 2.0), True))
            t.append(" ")
        return t

    def _filters(self, n: int, w: int) -> Text:
        t = Text(no_wrap=True)
        vals = [("1", UNIVERSES[self.f["uni"]]), ("2", SECTOR_OPTS[self.f["sector"]]),
                ("3", "P/E " + PE_OPTS[self.f["pe"]][0]), ("4", "cap " + CAP_OPTS[self.f["cap"]][0]),
                ("5", "move " + MOVE_OPTS[self.f["move"]][0])]
        defaults = ["ALL", "all", "P/E any", "cap any", "move any"]
        for (k, v), d in zip(vals, defaults):
            t.append(f" {k}", st(P.DIM))
            t.append(f" {v} ", st(P.ACCENT if v != d else P.MUTED, P.RAISED if v != d else None, v != d))
        right = Text(f"{n} match ", st(P.TEXT, None, True))
        t.append(" " * max(1, w - t.cell_len - right.cell_len))
        t.append_text(right)
        return t

    def _layout(self, w: int) -> list[tuple[str, int]]:
        # (column, width); name absorbs the slack, optional columns drop when narrow
        cols = [("code", 8), ("name", 0), ("sector", 7), ("px", 11), ("chg", 7), ("chgbar", 11), ("cap", 15),
                ("pe", 6), ("turnover", 14), ("r52", 12)]
        for drop in ("turnover", "sector", "r52", "chgbar"):
            if sum(c[1] for c in cols) + 12 <= w:
                break
            cols = [c for c in cols if c[0] != drop]
        spare = w - 1 - sum(c[1] for c in cols)
        name_w = max(6, min(30, spare))
        spare -= name_w
        widths = dict(cols)
        widths["name"] = name_w
        for c in ("chgbar", "cap", "r52", "turnover") * 12:  # wide screens: longer bars, not empty space
            if spare >= 2 and c in widths:
                widths[c] += 2
                spare -= 2
        return [(c, widths[c]) for c, _ in cols]

    def _header(self, cols) -> Text:
        key = SORTS[self.sort_i][0]
        names = {"code": "TICKER", "name": "", "sector": "SECTOR", "px": "PRICE", "chg": "CHG", "chgbar": "",
                 "cap": "MKT CAP", "pe": "P/E", "turnover": "$VOL", "r52": "52W RANGE"}
        t = Text(no_wrap=True)
        for c, wd in cols:
            lab = names[c] + ((" ▼" if self.desc else " ▲") if c == key else "")
            right = c in ("px", "chg", "pe")
            s = lab.rjust(wd - 1) + " " if right else " " + lab.ljust(wd - 1)
            t.append(s[:wd], st(P.ACCENT if c == key else P.DIM, None, c == key))
        return t

    def _row(self, r: dict, cols, sel: bool, cap_lo: float, cap_hi: float, tmax: float) -> Text:
        bg = P.SELECT_BG if sel else None
        t = Text(no_wrap=True)
        for c, wd in cols:
            if c == "code":
                code = r["code"].replace(".AX", "")
                t.append(f" {code:<{wd - 1}}"[:wd], st(P.ACCENT if sel else P.TEXT, bg, True))
            elif c == "name":
                t.append(f" {fit(r['name'], wd - 2):<{wd - 1}}"[:wd], st(P.MUTED, bg))
            elif c == "sector":
                t.append(f" {r['sector']:<{wd - 1}}"[:wd], st(P.DIM, bg))
            elif c == "px":
                ccy = "A$" if r["mkt"] == "ASX" else ""
                px = f"{ccy}{r['px']:,.2f}" if r["px"] < 10000 else f"{ccy}{r['px']:,.0f}"
                t.append(f"{px:>{wd - 1}} ", st(P.TEXT, bg))
            elif c == "chg":
                x = r["chg"]
                t.append(f"{x:+.2f}%".rjust(wd - 1) + " ", st(P.UP if x >= 0 else P.DOWN, heat_bg(x, 4.0) if not sel else bg, True))
            elif c == "chgbar":  # diverging bar, ±5% full scale
                half = (wd - 1) // 2
                x = r["chg"]
                left = rbar(-x / 5, half) if x < 0 else " " * half
                right = hbar(x / 5, half) if x > 0 else " " * half
                t.append(left, st(P.DOWN, bg))
                t.append("│", st(P.GRID, bg))
                t.append(right, st(P.UP, bg))
                t.append(" " * (wd - 2 * half - 1), st(None, bg))
            elif c == "cap":  # log-scaled bar + compact value
                v = r["cap"]
                bw = wd - 8
                frac = math.sqrt(v / cap_hi) if v else 0  # sqrt: megacaps don't flatten everything else
                t.append(" " + hbar(frac, bw - 1) if v else " " * bw, st(P.MUTED if sel else P.VOL, bg))
                t.append(f"{compact(v):>6}  " if v else "     –  ", st(P.TEXT if v else P.DIM, bg))
            elif c == "pe":
                pe = r["pe"]
                t.append((f"{pe:.1f}" if pe and pe < 1000 else "–").rjust(wd - 1) + " ", st(P.TEXT if pe else P.DIM, bg))
            elif c == "turnover":  # dollar volume bar (sqrt scale) + value
                v = r["turnover"]
                bw = wd - 7
                t.append(" " + hbar(math.sqrt(v / tmax) if tmax else 0, bw - 1), st(P.VOL if not sel else P.MUTED, bg))
                t.append(f"{compact(v):>6} ", st(P.MUTED, bg))
            elif c == "r52":  # 52-week range with today's spot as a dot
                f = r["r52"]
                bw = wd - 2
                if f is None:
                    t.append(" " + "·" * bw + " ", st(P.DIM, bg))
                else:
                    pos = max(0, min(bw - 1, int(round(f * (bw - 1)))))
                    t.append(" " + "─" * pos, st(P.GRID, bg))
                    t.append("●", st(P.ACCENT, bg))
                    t.append("─" * (bw - 1 - pos) + " ", st(P.GRID, bg))
        return t


class EqsScreen(MarketScreen):
    FUNC = "EQS"

    def make_body(self) -> Widget:
        return EqsBody(self, id="eqs")

    def on_mount(self) -> None:
        super().on_mount()
        if not self.app.demo:
            U.ensure(self.refresh_soon)
            self.paint()

    def body_keys(self) -> str:
        return "jk"

    def market_chips(self) -> list[tuple[str, str]]:
        out = [("S&P 500 + ASX 200", P.TEXT)]
        if self.app.demo:
            return out + [("SAMPLE", P.DIM)]
        s = U.STATE
        n = len(U.ROWS)
        if s["busy"] and s["total"]:
            out.append((f"loading {s['done']}/{s['total']}", P.ACCENT))
        elif U.MEMBERS:
            out.append((f"{n}/{len(U.MEMBERS)} quoted", P.DIM if n >= len(U.MEMBERS) * 0.95 else P.ACCENT))
        if s["cached_age"] is not None:
            out.append((f"cached {_age(s['cached_age'])} ago", P.DIM))
        elif s["at"]:
            out.append((f"Yahoo ~15m delayed · {_age(time.monotonic() - s['at'])} ago", P.DIM))
        if s["stale"]:
            out.append(("stale", P.ACCENT))
        if s["err"] and not s["busy"]:
            out.append(("no data" if not n else "partial", P.DIM))
        out.append(("ASX cap in US$", P.DIM))
        return out

    def hints(self) -> list[tuple[str, str]]:
        return [("↑↓ j k", "row"), ("⏎", "load"), ("← →", "sort"), ("-", "flip"), ("1-5", "filters"), ("0", "reset")]


def _age(sec: float) -> str:
    if sec < 90:
        return f"{int(sec)}s"
    if sec < 5400:
        return f"{int(sec / 60)}m"
    if sec < 86400 * 2:
        return f"{int(sec / 3600)}h"
    return f"{int(sec / 86400)}d"
