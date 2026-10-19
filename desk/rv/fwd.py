"""FWD screen: implied forward from put-call parity, strike by strike (maths in maths.py).

C - P = DF * (F - K)  =>  F_k = K + (C - P) / DF, with a bid/ask band
[K + (Cbid - Pask)/DF, K + (Cask - Pbid)/DF]. The consensus forward F* is the width-weighted median
near the money. A strike whose band misses F* is a parity break (net of the spread). F* against spot
gives the implied carry: q_impl = r - ln(F*/S)/T, i.e. dividends plus borrow.
"""

from __future__ import annotations

from datetime import date

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from .. import options as O
from .. import palette as P
from . import common as C
from .maths import EUROPEAN, Parity, implied_forward
from .common import st
from ..research import _strike

def parity(ch: O.Chain) -> Parity:
    """A chain's parity table: the quotes go through maths.implied_forward."""
    quotes = [(r.strike, r.call.bid, r.call.ask, r.put.bid, r.put.ask) for r in ch.rows
              if r.call is not None and r.put is not None]
    return implied_forward(ch.spot, ch.r, ch.t, ch.q, O.atm_iv(ch), quotes, ch.dte)


def split_breaks(pr: Parity, american: bool) -> tuple[list, list]:
    """(unexplained breaks, breaks early exercise explains). American puts above spot are worth more
    than European ones, which pulls F_k down there: a 'cheap synthetic' at K > S is that, not an arb."""
    real, am = [], []
    for r, e in pr.breaks():
        (am if american and e > 0 and r.k > pr.s else real).append((r, e))
    return real, am


class FwdBody(Widget, can_focus=True):
    BINDINGS = [
        Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False),
        Binding("pageup", "move(-10)", show=False), Binding("pagedown", "move(10)", show=False),
        Binding("home", "centre", show=False),
        Binding("0", "centre", show=False),
    ]

    def __init__(self, scr: "FwdScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr
        self.top: int | None = None

    def action_move(self, d: int) -> None:
        self.top = max(0, (self.top if self.top is not None else self._auto_top) + d)
        self.refresh()

    def action_centre(self) -> None:
        self.top = None
        self.refresh()

    _auto_top = 0

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        out: list[Text] = [scr.strip(w), Text("")]
        pr, note = scr.parity_for(scr.exp_i)
        if pr is None:
            out.append(C.dim(note))
            return C.lines(out, w)
        right_w = 40 if w >= 150 else 0
        lw = w - right_w - (3 if right_w else 0)
        body_h = h - 2
        bottom_h = 0 if right_w else min(9, max(0, body_h - 12))
        table = self._table(pr, lw, body_h - bottom_h - (1 if bottom_h else 0))
        left_room = body_h - bottom_h - (1 if bottom_h else 0) - len(table)
        if left_room >= 5:  # short chain: the rest of the height maps parity residuals for every expiry
            table += [Text("")] + self._resid_map(lw, left_room - 1)
        if right_w:
            out += C.side_by_side(table, self._carry(right_w, body_h), lw, 3)
        else:
            out += table
            if bottom_h:
                out.append(Text("─" * w, st(C.GUIDE)))
                out += self._carry(w, bottom_h)[:bottom_h]
        return C.lines(out, w)

    # -------- strike table with a band plot around F*

    def _table(self, pr: Parity, w: int, h: int) -> list[Text]:
        rows = pr.rows
        if not rows or pr.f is None:
            return [C.dim("no two-sided call/put pairs")]
        kw, mw, ew = 8, 8, 8
        plot_w = max(12, w - kw - 2 * mw - ew - 9 - 6)
        near = [r for r in rows if r.near]
        widths = sorted(r.hi - r.lo for r in near) or [pr.f * 0.002]
        span = max(widths[len(widths) // 2] * 2.5, pr.f * 0.0008)  # half-width of the plot, in $
        breaks = {id(r): e for r, e in pr.breaks()}
        hdr = Text(no_wrap=True)
        hdr.append("STRIKE".rjust(kw) + " ", st(P.DIM))
        hdr.append("C mid".rjust(mw) + " " + "P mid".rjust(mw) + "  ", st(P.DIM))
        lab = f"F*  {C.px(pr.f)}"
        axis = Text(no_wrap=True)
        lpad = (plot_w - len(lab)) // 2
        axis.append(f"−{C.px(span)}".ljust(lpad), st(P.DIM))
        axis.append(lab, st(P.ACCENT, None, True))
        axis.append(f"+{C.px(span)}".rjust(plot_w - lpad - len(lab)), st(P.DIM))
        hdr.append_text(axis)
        hdr.append(" " + "F−F* bp".rjust(9) + "edge".rjust(ew), st(P.DIM))
        out = [hdr]
        body_h = max(1, h - 1)
        atm = min(range(len(rows)), key=lambda i: abs(rows[i].k - pr.s))
        auto = max(0, min(atm - body_h // 2, len(rows) - body_h))
        self._auto_top = auto
        top = auto if self.top is None else max(0, min(self.top, len(rows) - body_h))
        mid_c = plot_w // 2

        def col(x: float) -> int:
            return round(mid_c + (x - pr.f) / span * (plot_w // 2))

        spot_drawn = False
        for i in range(top, min(len(rows), top + body_h)):
            r = rows[i]
            if not spot_drawn and r.k > pr.s and (i == 0 or rows[i - 1].k <= pr.s):
                spot_drawn = True
                if i > top and len(out) < body_h:
                    sl = Text(no_wrap=True)
                    sl.append(f" {C.px(pr.s)} ".rjust(kw + 1), st(P.ACCENT))
                    sl.append("╌" * (w - kw - 1), st(C.GUIDE))
                    out.append(sl)
            edge = breaks.get(id(r))
            hue = None if edge is None else C.CHEAP if edge > 0 else C.RICH
            bg = P.ITM_BG if not r.near else None
            t = Text(no_wrap=True)
            t.append(_strike(r.k).rjust(kw - 1) + "  ", st(P.ACCENT if abs(r.k - pr.s) == min(abs(x.k - pr.s) for x in rows) else P.TEXT, P.RAISED, True))
            t.append(C.px(r.cm).rjust(mw) + " ", st(P.CALL if r.near else C.lerp(P.CALL, P.PANEL, 0.5)))
            t.append(C.px(r.pm).rjust(mw) + "  ", st(P.PUT if r.near else C.lerp(P.PUT, P.PANEL, 0.5)))
            cells = [" "] * plot_w
            styles = [st(None, bg)] * plot_w
            a, b, m = col(r.lo), col(r.hi), col(r.mid)
            bar_col = hue or (P.MUTED if r.near else P.DIM)
            for c in range(max(0, a), min(plot_w, b + 1)):
                cells[c] = "━"
                styles[c] = st(bar_col, bg)
            if a < 0:
                cells[0], styles[0] = "‹", st(bar_col, bg)
            if b >= plot_w:
                cells[-1], styles[-1] = "›", st(bar_col, bg)
            if 0 <= mid_c < plot_w and cells[mid_c] == " ":
                cells[mid_c], styles[mid_c] = "│", st(C.lerp(P.ACCENT, P.PANEL, 0.55), bg)
            elif 0 <= mid_c < plot_w:
                styles[mid_c] = st(P.ACCENT if hue is None else hue, bg)
            if 0 <= m < plot_w:
                cells[m], styles[m] = "●", st(hue or (P.TEXT if r.near else P.MUTED), bg, True)
            for g, s in zip(cells, styles):
                t.append(g, s)
            dev = (r.mid / pr.f - 1) * 1e4
            t.append(" " + C.signed(dev, "{:+.1f}").rjust(9), st(P.MUTED if abs(dev) < 5 else P.TEXT))
            if edge is not None:
                t.append(f"{edge * 100:+.0f}¢".replace("-", "−").rjust(ew), st(hue, None, True))
            else:
                t.append("".rjust(ew))
            out.append(t)
        return out

    # -------- residual map: F_k - F* (bp) by moneyness x expiry

    def _resid_map(self, w: int, h: int) -> list[Text]:
        scr = self.scr
        out = [Text(" F−F* BY STRIKE, EVERY EXPIRY", st(P.MUTED, None, True))]
        lab_w, cw = 9, 4
        rng, n_max = 0.15, max(5, (w - lab_w) // cw)
        step = next((x for x in (0.01, 0.02, 0.025, 0.05) if 2 * rng / x + 1 <= n_max), 0.05)
        n = int(round(2 * rng / step)) + 1
        hdr = Text(" " * lab_w, no_wrap=True)
        for j in range(n):
            m = -rng + j * step
            lab = "ATM" if abs(m) < 1e-9 else f"{m * 100:+.0f}%" if abs(m * 100 % 5) < 1e-6 or abs(m * 100 % 5 - 5) < 1e-6 else ""
            hdr.append(lab.center(cw), st(P.ACCENT if abs(m) < 1e-9 else P.DIM))
        out.append(hdr)
        for i in scr.term_picks[: max(1, h - 2)]:
            pr, _ = scr.parity_for(i)
            sel = i == scr.exp_i
            t = Text(no_wrap=True)
            t.append(("▸" if sel else " ") + scr.expiries[i].strftime("%d %b").lstrip("0").ljust(lab_w - 1),
                     st(P.ACCENT if sel else P.MUTED, None, sel))
            if pr is None or not pr.f:
                t.append("·".center(cw) * n, st(P.DIM))
                out.append(t)
                continue
            brk = {r.k for r, _ in pr.breaks()}
            for j in range(n):
                m = -rng + j * step
                best = min(pr.rows, key=lambda r: abs(r.k / pr.s - 1 - m), default=None)
                if best is None or abs(best.k / pr.s - 1 - m) > step / 2:
                    t.append("  ·".ljust(cw), st(C.GUIDE))
                    continue
                dev = (best.mid / pr.f - 1) * 1e4
                bg = C.tint(-dev, 25.0)  # F_k above F*: synthetic rich here (red)
                txt = f"{dev:+.0f}".replace("-", "−") if abs(dev) >= 0.5 else "0"
                if best.k in brk:
                    t.append(("◆" + txt).rjust(cw - 1) + " ", st(P.TEXT, bg, True))
                else:
                    t.append(txt.rjust(cw - 1) + " ", st(P.TEXT if abs(dev) >= 10 else P.MUTED, bg))
            out.append(t)
        return out

    # -------- implied carry by expiry

    def _carry(self, w: int, h: int) -> list[Text]:
        """Per expiry: F* - S, F* vs the textbook carry forward (bp), and the implied yield once t is
        long enough for it to mean something (a 1bp forward error is 4.6% of yield at 8 days)."""
        scr = self.scr
        out = [Text(" CARRY BY EXPIRY", st(P.MUTED, None, True))]
        hdr = Text(no_wrap=True)
        hdr.append("  exp".ljust(10) + "F−S".rjust(6) + "vs carry".rjust(10) + "q impl".rjust(8), st(P.DIM))
        out.append(hdr)
        pts = []
        for i in scr.term_picks:
            pr, _ = scr.parity_for(i)
            if pr is not None and pr.carry_bp is not None:
                pts.append((i, pr))
        if not pts:
            out.append(C.dim("loading…" if scr.term_picks else "no data"))
            return out
        bar_w = max(4, w - 36)
        scale = max([abs(pr.carry_bp) for _, pr in pts] + [5.0])
        room = max(1, h - 5)
        at = next((j for j, (i, _) in enumerate(pts) if i == scr.exp_i), 0)
        start = max(0, min(at - room // 2, len(pts) - room))
        for i, pr in pts[start: start + room]:
            sel = i == scr.exp_i
            t = Text(no_wrap=True)
            lab = scr.expiries[i].strftime("%d %b").lstrip("0")
            t.append(("▸ " if sel else "  ") + lab.ljust(8), st(P.ACCENT if sel else P.MUTED, None, sel))
            t.append(C.signed(pr.basis_bp).rjust(6), st(P.MUTED))
            t.append(C.signed(pr.carry_bp, "{:+.1f}").rjust(10) + " ", st(P.ACCENT if sel else P.TEXT))
            q = pr.q_impl
            long_enough = pr.t >= 30 / 365
            t.append((f"{q * 100:.2f}%".replace("-", "−") if q is not None and long_enough else "·").rjust(7) + " ",
                     st(P.TEXT if long_enough else P.DIM))
            t.append_text(C.dbar(pr.carry_bp, scale, min(12, bar_w // 2), P.ACCENT if sel else P.MUTED, P.ACCENT if sel else P.MUTED, thin=True))
            out.append(t)
        foot = Text(no_wrap=True)
        foot.append("  div ", st(P.DIM))
        foot.append(f"{pts[0][1].q_div * 100:.2f}%", st(P.MUTED))
        foot.append("  r ", st(P.DIM))
        foot.append(f"{pts[0][1].r * 100:.2f}%", st(P.MUTED))
        out.append(Text(""))
        out.append(foot)
        return out


class FwdScreen(C.LensScreen):
    FUNC = "FWD"
    OPTIONS = True
    SWAP = "OMON"
    BINDINGS = C.LensScreen.BINDINGS + [
        Binding("left_square_bracket", "expiry(-1)", show=False),
        Binding("right_square_bracket", "expiry(1)", show=False),
    ]

    def __init__(self, sec) -> None:
        self.expiries: list[date] = []
        self.exp_i = 0
        self.term_picks: list[int] = []
        super().__init__(sec)

    def make_body(self) -> Widget:
        return FwdBody(self, id="fwd")

    @property
    def symbol(self) -> str:
        return C.opt_symbol(self.sec)

    @property
    def spot(self) -> float | None:
        return self.sec.last if (self.sec.has_quote or self.app.demo) and self.sec.last else None

    def hints(self):
        return [("[ ]", "expiry"), ("↑↓ j k", "scroll"), ("0", "ATM"), ("tab", "OMON"),
                ("a-z", "command"), ("esc", "back")]

    def on_mount(self) -> None:
        super().on_mount()
        demo = self.app.demo
        self.want(f"exp:{self.symbol}", lambda: C.expiries(self.symbol, demo), 3600, self._got_expiries)
        self._got_expiries()

    def _got_expiries(self) -> None:
        ex, err, _ = self.got(f"exp:{self.symbol}", 3600)
        if not ex:
            self.paint()
            return
        if not self.expiries:
            self.expiries = ex
            from datetime import date as _d
            today = _d.today()
            self.exp_i = next((i for i, d in enumerate(ex) if (d - today).days >= 7), 0)
            self.term_picks = [i for i, d in enumerate(ex) if (d - today).days <= 400][:12]
            self.want_chain(self.exp_i)
            for i in self.term_picks:
                self.want_chain(i)
        self.paint()

    def want_chain(self, i: int) -> None:
        if not (0 <= i < len(self.expiries)):
            return
        exp, sym, spot, demo = self.expiries[i], self.symbol, self.spot, self.app.demo
        last = self.sec.last or 100.0
        self.want(f"ch:{sym}:{exp}", lambda: C.chain(sym, exp, spot, demo, last), 300)

    def parity_for(self, i: int) -> tuple[Parity | None, str]:
        ex, err, _ = self.got(f"exp:{self.symbol}", 3600)
        if not self.expiries:
            return None, ("no listed options" if err or ex == [] else "loading expiries…")
        ch, err, _ = self.got(f"ch:{self.symbol}:{self.expiries[i]}")
        if ch is None:
            return None, "no data" if err else "loading…"
        key = (id(ch), "parity")
        cache = getattr(self, "_pcache", {})
        self._pcache = cache
        if key not in cache:
            cache[key] = parity(ch)
        return cache[key], ""

    def action_expiry(self, d: int) -> None:
        if self.expiries:
            self.exp_i = max(0, min(len(self.expiries) - 1, self.exp_i + d))
            self.want_chain(self.exp_i)
            self.body.top = None
            self.paint()

    def strip(self, w: int) -> Text:
        t = Text(no_wrap=True)
        if not self.expiries:
            return t
        labels = [d.strftime("%d %b").lstrip("0") for d in self.expiries]
        cell = max(len(x) for x in labels) + 2
        n_fit = max(1, (w - 4) // cell)
        start = max(0, min(self.exp_i - n_fit // 2, len(labels) - n_fit))
        t.append("‹ " if start > 0 else "  ", st(P.DIM))
        for i in range(start, min(len(labels), start + n_fit)):
            sel = i == self.exp_i
            t.append(labels[i].center(cell), st(P.BG, P.ACCENT, True) if sel else st(P.DIM))
        if start + n_fit < len(labels):
            t.append(" ›", st(P.DIM))
        return t

    def chips(self, room: int) -> Text:
        items = []
        pr, _ = self.parity_for(self.exp_i) if self.expiries else (None, "")
        s = (pr.s if pr else None) or self.spot
        tag = C.quotes_tag(self.app)
        if s:
            items.append(C.chip("SPOT", C.px(s) + (f" {tag}" if tag else "")))
        if pr and pr.f:
            items.append(C.chip("FWD", C.px(pr.f), P.ACCENT))
            si = pr.implied_spot
            if si:
                gap = (si / pr.s - 1) * 1e4
                items.append(C.chip("S impl", f"{C.px(si)} {C.signed(gap)}bp",
                                    P.TEXT if abs(gap) < 10 else P.ACCENT))
            items.append(C.chip("vs carry", f"{C.signed(pr.carry_bp, '{:+.1f}')}bp"))
            q = pr.q_impl
            if q is not None and pr.t >= 30 / 365:
                items.append(C.chip("q impl", f"{q * 100:.2f}%".replace("-", "−"), P.ACCENT))
            real, am = split_breaks(pr, self.symbol not in EUROPEAN)
            items.append(C.chip("breaks", str(len(real)) + (f" +{len(am)} Am" if am else ""),
                                P.DOWN if real else P.MUTED))
            items.append(C.chip("", f"{pr.dte}d"))
        items.append(C.chip("", "European" if self.symbol in EUROPEAN else "American", P.MUTED))
        return C.chips_row(items, room)
