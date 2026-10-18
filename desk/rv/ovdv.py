"""OVDV: the implied vol surface as a heatmap. Rows are expiries, columns are deltas (10Δ put ...
ATM ... 10Δ call) or moneyness; each cell is the OTM-only IV interpolated there (maths.surface_row).
Right of the grid: ATM IV, 25Δ risk reversal and 25Δ butterfly per expiry.
"""

from __future__ import annotations

from datetime import date

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from .. import options as O
from .. import palette as P
from . import common as C
from . import maths as M
from .common import st

DELTAS = [0.90, 0.85, 0.80, 0.75, 0.70, 0.60, 0.50, 0.40, 0.30, 0.25, 0.20, 0.15, 0.10]  # call deltas
DELTA_LABELS = ["10Δp", "15Δp", "20Δp", "25Δp", "30Δp", "40Δp", "ATM", "40Δc", "30Δc", "25Δc", "20Δc", "15Δc", "10Δc"]
MONEY = [x / 100 for x in range(-25, 26, 5)]


def otm_points(ch: O.Chain) -> list[tuple[float, float]]:
    calls, puts, _, _ = O.smile(ch)
    return sorted(puts + calls)


class OvdvBody(Widget, can_focus=True):
    BINDINGS = [Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False)]

    def __init__(self, scr: "OvdvScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def action_move(self, d: int) -> None:
        n = len(self.scr.picks)
        if n:
            self.scr.row = max(0, min(n - 1, self.scr.row + d))
            self.scr.paint()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        if not scr.expiries:
            ex, err, _ = scr.got(f"exp:{scr.symbol}", 3600)
            return C.lines([Text(""), C.dim("no listed options" if err or ex == [] else "loading expiries…")], w)
        cols = DELTAS if scr.by_delta else MONEY
        labels = DELTA_LABELS if scr.by_delta else [("ATM" if m == 0 else f"{m * 100:+.0f}%") for m in MONEY]
        lab_w, side_w = 13, 26 if w >= 110 else 0
        cw = max(4, min(9, (w - lab_w - side_w - 2) // len(cols)))
        grid = []
        for i in scr.picks:
            ch = scr.chain(i)
            if ch is None:
                grid.append((i, None, None))
                continue
            pts = otm_points(ch)
            vals = M.surface_row(pts, ch.spot, ch.t, ch.r, ch.q, cols, scr.by_delta)
            grid.append((i, ch, vals))
        allv = [v for _, _, vs in grid if vs for v in vs if v]
        lo, hi = (min(allv), max(allv)) if allv else (0.2, 0.6)
        out = [Text("")]
        hdr = Text(" " * lab_w, no_wrap=True)
        for lab in labels:
            hdr.append(lab.center(cw), st(P.ACCENT if lab == "ATM" else P.DIM))
        if side_w:
            hdr.append("   " + "ATM".rjust(6) + "RR25".rjust(8) + "FLY25".rjust(8), st(P.DIM))
        out.append(hdr)
        row_h = max(1, min(3, (h - 6) // max(1, len(grid)))) if cw >= 6 else 1
        mid = row_h // 2
        rr_scale = max([abs(self._rr(vs)) for _, _, vs in grid if vs and self._rr(vs) is not None] + [0.01])
        em = (C.CACHE.get(f"em:{scr.symbol}") or (0, None, ""))[1] or {}
        e_exp = em.get("post")  # first expiry after the next earnings print, when EM has looked
        for n, (i, ch, vals) in enumerate(grid):
            sel = n == scr.row
            d = scr.expiries[i]
            dte = (d - date.today()).days
            for sub in range(row_h):
                t = Text(no_wrap=True)
                lab = (f"{d.strftime('%d %b').lstrip('0')}" + f"{dte}d".rjust(5)) if sub == mid else ""
                t.append(("▸" if sel and sub == mid else " ") + lab.ljust(lab_w - 2),
                         st(P.ACCENT if sel else P.MUTED, None, sel))
                t.append("ᴱ" if e_exp == d.isoformat() and sub == mid else " ", st(P.ACCENT))
                if vals is None:
                    t.append(("loading…" if sub == mid else "").ljust(cw * len(cols)), st(P.DIM))
                else:
                    for c, v in enumerate(vals):
                        if v is None:
                            t.append(("·" if sub == mid else " ").center(cw), st(C.GUIDE))
                            continue
                        bg = C.heat(v, lo, hi)
                        txt = f"{v * 100:.0f}" if sub == mid else ""
                        atm_col = cols[c] in (0.5, 0.0)
                        t.append(txt.center(cw), st(P.ACCENT if atm_col else P.TEXT, bg, atm_col or sel))
                if side_w and vals is not None and sub == mid:
                    atm, rr, fly = self._atm(vals), self._rr(vals), self._fly(vals)
                    t.append("   " + (f"{atm * 100:.1f}" if atm else "·").rjust(6), st(P.ACCENT if sel else P.TEXT))
                    t.append(C.signed(rr * 100 if rr is not None else None, "{:+.1f}").rjust(8),
                             st(P.TEXT if rr is None else (P.PUT if rr < 0 else P.CALL)))
                    t.append(C.signed(fly * 100 if fly is not None else None, "{:+.1f}").rjust(8), st(P.MUTED))
                out.append(t)
        # colour key
        key = Text(" " * lab_w, no_wrap=True)
        steps = 24
        for j in range(steps):
            key.append(" ", st(None, C.heat(lo + (hi - lo) * j / (steps - 1), lo, hi)))
        key.append(f"  {lo * 100:.0f}% → {hi * 100:.0f}%", st(P.DIM))
        out += [Text(""), key]
        return C.lines(out, w)

    def _at(self, vals, target):
        cols = DELTAS if self.scr.by_delta else MONEY
        return vals[cols.index(target)] if target in cols else None

    def _atm(self, vals):
        return self._at(vals, 0.5 if self.scr.by_delta else 0.0)

    def _rr(self, vals):
        if not self.scr.by_delta:
            return None
        c, p = self._at(vals, 0.25), self._at(vals, 0.75)
        return c - p if c is not None and p is not None else None

    def _fly(self, vals):
        if not self.scr.by_delta:
            return None
        c, p, a = self._at(vals, 0.25), self._at(vals, 0.75), self._at(vals, 0.5)
        return (c + p) / 2 - a if None not in (c, p, a) else None


class OvdvScreen(C.LensScreen):
    FUNC = "OVDV"
    OPTIONS = True
    SWAP = "SKEW"
    BINDINGS = C.LensScreen.BINDINGS + [Binding("m", "axis", show=False)]

    def __init__(self, sec) -> None:
        self.expiries: list[date] = []
        self.picks: list[int] = []
        self.row = 0
        self.by_delta = True
        super().__init__(sec)

    def make_body(self) -> Widget:
        return OvdvBody(self, id="ovdv")

    def body_keys(self) -> str:
        return "jkm"

    @property
    def symbol(self) -> str:
        return C.opt_symbol(self.sec)

    def hints(self):
        return [("↑↓ j k", "expiry"), ("m", "delta/moneyness"), ("tab", "SKEW"), ("a-z", "command"), ("esc", "back")]

    def on_mount(self) -> None:
        super().on_mount()
        demo, sym = self.app.demo, self.symbol
        self.want(f"exp:{sym}", lambda: C.expiries(sym, demo), 3600, self._got_expiries)
        self._got_expiries()

    def _got_expiries(self) -> None:
        ex, _, _ = self.got(f"exp:{self.symbol}", 3600)
        if ex and not self.expiries:
            self.expiries = ex
            today = date.today()
            self.picks = [i for i, d in enumerate(ex) if 2 <= (d - today).days <= 400][:14]
            spot, demo, last, sym = self.spot, self.app.demo, self.sec.last or 100.0, self.symbol
            for i in self.picks:
                exp = ex[i]
                self.want(f"ch:{sym}:{exp}", lambda exp=exp: C.chain(sym, exp, spot, demo, last), 300)
        self.paint()

    @property
    def spot(self) -> float | None:
        return self.sec.last if (self.sec.has_quote or self.app.demo) and self.sec.last else None

    def chain(self, i: int) -> O.Chain | None:
        v, _, _ = self.got(f"ch:{self.symbol}:{self.expiries[i]}")
        return v

    def action_axis(self) -> None:
        self.by_delta = not self.by_delta
        self.paint()

    def chips(self, room: int) -> Text:
        items = []
        s = self.spot
        if s:
            items.append(C.chip("SPOT", C.px(s)))
        term = []
        for i in self.picks:
            ch = self.chain(i)
            if ch is not None and O.atm_iv(ch):
                term.append((ch.dte, O.atm_iv(ch)))
        cm = O.constant_maturity(term, 30) if term else None
        if cm:
            items.append(C.chip("IV30", f"{cm * 100:.1f}%", P.ACCENT))
        if self.picks:
            items.append(C.chip("loaded", f"{len(term)}/{len(self.picks)}", P.MUTED))
        items.append(C.chip("", "Δ axis" if self.by_delta else "K/S axis", P.MUTED))
        tag = C.quotes_tag(self.app)
        if tag:
            items.append(C.chip("quotes", tag, P.ACCENT))
        return C.chips_row(items, room)
