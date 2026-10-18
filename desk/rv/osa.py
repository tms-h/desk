"""OSA: scenario analysis for a hand-typed option/stock position. P&L grid over spot ±10% x vol
±10 points at a chosen horizon (now, +1 week, first expiry), net greeks, and the P&L curve now vs at
the horizon. Pricing is Black-Scholes on each leg's own IV from the chain (maths.scenario_grid)."""

from __future__ import annotations

from datetime import date, datetime

from rich.text import Text
from textual.binding import Binding
from textual.containers import Vertical
from textual.widget import Widget
from textual.widgets import Input

from .. import options as O
from .. import palette as P
from . import common as C
from . import maths as M
from .common import st

SPOT_MOVES = [x / 100 for x in range(10, -11, -2)]
VOL_MOVES = [-0.10, -0.05, -0.02, 0.0, 0.02, 0.05, 0.10]
HORIZONS = ["now", "+1w", "expiry"]


class OsaGrid(Widget, can_focus=True):
    BINDINGS = [Binding("t", "horizon", show=False), Binding("e", "edit", show=False)]

    def __init__(self, scr: "OsaScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def action_horizon(self) -> None:
        self.scr.h_i = (self.scr.h_i + 1) % len(HORIZONS)
        self.scr.paint()

    def action_edit(self) -> None:
        self.scr.pos_input.focus()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        book = scr.book()
        if book is None:
            return C.lines([C.dim(scr.note())], w)
        legs, s, r, q, rows = book
        dt = scr.horizon_years(legs)
        grid = M.scenario_grid(legs, s, r, q, SPOT_MOVES, VOL_MOVES, dt)
        out: list[Text] = []
        # the legs
        for lab, g, px_ in rows:
            t = Text(no_wrap=True)
            t.append(f"  {g.qty:+g} ".rjust(8), st(C.CHEAP if g.qty > 0 else C.RICH, None, True))
            t.append(lab.ljust(22), st(P.TEXT))
            if g.kind != "S":
                t.append(f"IV {g.iv * 100:.1f}  ".rjust(10), st(P.MUTED))
                t.append(f"mid {C.px(px_)}", st(P.DIM))
            out.append(t)
        out.append(Text(""))
        # grid
        lab_w, cw = 9, max(8, min(12, (w - 9 - 2) // (len(VOL_MOVES) + 1)))
        mx = max([abs(v) for row in grid for v in row] + [1.0])
        hdr = Text(" " * lab_w, no_wrap=True)
        for dv in VOL_MOVES:
            hdr.append((f"{dv * 100:+.0f} vol" if dv else "vol =").rjust(cw), st(P.ACCENT if dv == 0 else P.DIM))
        hdr.append(f"   at {HORIZONS[scr.h_i]}", st(P.ACCENT))
        out.append(hdr)
        for i, m in enumerate(SPOT_MOVES):
            t = Text(no_wrap=True)
            t.append((f"{m * 100:+.0f}%" if m else "spot").rjust(lab_w - 1) + " ", st(P.ACCENT if m == 0 else P.DIM))
            for j, v in enumerate(grid[i]):
                centre = m == 0 and VOL_MOVES[j] == 0
                t.append(_money(v).rjust(cw), st(P.TEXT if abs(v) > mx * 0.05 else P.MUTED, C.tint(v, mx), centre))
            t.append(f"  {C.px(s * (1 + m))}", st(P.DIM))
            out.append(t)
        out.append(Text(""))
        room = h - len(out) - 1
        if room >= 5:
            out += self._curve(legs, s, r, q, dt, w, room)
        return C.lines(out, w)

    def _curve(self, legs, s, r, q, dt, w: int, h: int) -> list[Text]:
        """P&L across spot -15%..+15%: now (dim) and at the horizon (amber), zero line dashed."""
        lab_w = 9
        pw = w - lab_w - 2
        xs = [-0.15 + 0.30 * c / (pw - 1) for c in range(pw)]
        now = sum(M.leg_value(g, s, r, q) for g in legs)
        cur = [sum(M.leg_value(g, s * (1 + x), r, q) for g in legs) - now for x in xs]
        hor = [sum(M.leg_value(g, s * (1 + x), r, q, 0.0, dt) for g in legs) - now for x in xs]
        lo, hi = min(cur + hor + [0.0]), max(cur + hor + [0.0])
        pad = (hi - lo) * 0.08 or 1.0
        lo, hi = lo - pad, hi + pad
        ph = h - 1
        py = 2 * ph

        def pix(v):
            return max(0, min(py - 1, py - 1 - round((v - lo) / (hi - lo) * (py - 1))))

        cells: dict[tuple[int, int], str] = {}
        for series, colour in ((cur, P.MUTED), (hor, P.ACCENT)):
            prev = None
            for c, v in enumerate(series):
                p = pix(v)
                a, b = (p, p) if prev is None else (min(p, prev), max(p, prev))
                for y in range(a, b + 1):
                    cells[(c, y)] = colour
                prev = p
        zr = pix(0.0) // 2
        sc = round(0.15 / 0.30 * (pw - 1))
        out = []
        for row in range(ph):
            t = Text(no_wrap=True)
            lab = _money(hi) if row == 0 else _money(lo) if row == ph - 1 else "0" if row == zr else ""
            t.append(lab.rjust(lab_w - 1) + " ", st(P.DIM))
            for c in range(pw):
                a, b = cells.get((c, 2 * row)), cells.get((c, 2 * row + 1))
                if a and b:
                    t.append("█" if a == b else "▀", st(a, None if a == b else b))
                elif a:
                    t.append("▀", st(a))
                elif b:
                    t.append("▄", st(b))
                elif c == sc:
                    t.append("│", st(C.GUIDE))
                elif row == zr:
                    t.append("╌", st(C.GUIDE))
                else:
                    t.append(" ")
            out.append(t)
        foot = Text(" " * lab_w, no_wrap=True)
        foot.append("−15%".ljust(pw // 2 - 2) + "spot" + "+15%".rjust(pw - pw // 2 - 2), st(P.DIM))
        foot.append("   ", st(P.DIM))
        out.append(foot)
        key = Text(" " * lab_w, no_wrap=True)
        key.append("━ now  ", st(P.MUTED))
        key.append(f"━ at {HORIZONS[self.scr.h_i]}", st(P.ACCENT))
        return [key] + out


def _money(v: float) -> str:
    a = abs(v)
    s = f"{a / 1e6:.1f}M" if a >= 1e6 else f"{a / 1e3:.1f}k" if a >= 1e4 else f"{a:,.0f}"
    return ("−" if v < 0 else "+" if v > 0 else "") + s


class OsaBody(Vertical, can_focus=False):
    DEFAULT_CSS = """
    OsaBody { height: 1fr; }
    OsaBody > Input { height: 1; border: none; padding: 0 1; background: #151922; color: #d7dce4; }
    OsaBody > Input:focus { border: none; background: #1b2130; }
    OsaBody > OsaGrid { height: 1fr; margin-top: 1; }
    """

    def __init__(self, scr: "OsaScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr
        self.grid = OsaGrid(scr)

    def compose(self):
        yield self.scr.pos_input
        yield self.grid

    def focus(self, scroll_visible: bool = True):  # the base screen focuses the body: focus the grid
        self.grid.focus(scroll_visible)
        return self



class OsaScreen(C.LensScreen):
    FUNC = "OSA"
    OPTIONS = True

    def __init__(self, sec) -> None:
        self.expiries: list[date] = []
        self.h_i = 0
        self.text = ""
        self.pos_input = Input(placeholder="position:  +1 215C 20NOV, -1 230C 20NOV, +100 S   (e to edit, ⏎ apply)",
                               id="osa-pos", select_on_focus=False)
        super().__init__(sec)

    def make_body(self) -> Widget:
        return OsaBody(self, id="osa")

    def paint(self) -> None:
        super().paint()
        self.body.grid.refresh()

    def body_keys(self) -> str:
        return "jket"

    @property
    def symbol(self) -> str:
        return C.opt_symbol(self.sec)

    @property
    def spot(self) -> float | None:
        return self.sec.last if (self.sec.has_quote or self.app.demo) and self.sec.last else None

    def hints(self):
        return [("e", "edit position"), ("t", "horizon"), ("⏎", "apply"), ("a-z", "command"), ("esc", "back")]

    def on_mount(self) -> None:
        super().on_mount()
        demo, sym = self.app.demo, self.symbol
        self.want(f"exp:{sym}", lambda: C.expiries(sym, demo), 3600, self._got_expiries)
        self._got_expiries()

    def on_key(self, ev) -> None:
        if self.focused is self.pos_input:
            if ev.key == "escape":
                self.body.grid.focus()
                ev.stop()
            return
        super().on_key(ev)

    def on_input_submitted(self, ev: Input.Submitted) -> None:
        if ev.input is not self.pos_input:
            return
        ev.stop()
        self.text = ev.value.strip().upper()
        self._want_legs()
        self.body.grid.focus()
        self.paint()

    def default_expiry(self) -> date | None:
        today = date.today()
        return next((d for d in self.expiries if (d - today).days >= 20), self.expiries[-1] if self.expiries else None)

    def _got_expiries(self) -> None:
        ex, _, _ = self.got(f"exp:{self.symbol}", 3600)
        if ex and not self.expiries:
            self.expiries = ex
            if not self.text:
                self._load(self.default_expiry())
                self._chain_in()  # chain already cached (second visit): want() won't call back
        self._want_legs()
        self.paint()

    def _load(self, exp: date) -> None:
        sym, spot, demo, last = self.symbol, self.spot, self.app.demo, self.sec.last or 100.0
        self.want(f"ch:{sym}:{exp}", lambda: C.chain(sym, exp, spot, demo, last), 300, self._chain_in)

    def _chain_in(self) -> None:
        if not self.text and self.expiries:  # default: long the ATM straddle on the first ~month expiry
            exp = self.default_expiry()
            ch, _, _ = self.got(f"ch:{self.symbol}:{exp}")
            if ch is not None and ch.rows:
                k = ch.rows[O.atm_index(ch)].strike
                self.text = f"+1 {k:g} STRADDLE {exp.strftime('%d%b').upper()}"
                self.pos_input.value = self.text
        self.paint()

    def _want_legs(self) -> None:
        legs, _ = self.parsed()
        for e in {g["expiry"] for g in legs if g["expiry"]}:
            self._load(date.fromisoformat(e))

    def parsed(self):
        if not self.expiries:
            return [], []
        d = self.default_expiry()
        return M.parse_position(self.text, [e.isoformat() for e in self.expiries], d.isoformat() if d else "")

    def note(self) -> str:
        if not self.expiries:
            ex, err, _ = self.got(f"exp:{self.symbol}", 3600)
            return "no listed options" if err or ex == [] else "loading expiries…"
        legs, bad = self.parsed()
        if bad:
            return "not understood: " + " ".join(bad)
        return "loading chains…" if legs or not self.text else "type a position (e)"

    def book(self):
        """(legs as maths.Leg, spot, r, q, display rows) once every chain is in, else None."""
        legs, bad = self.parsed()
        if not legs or bad:
            return None
        out, rows = [], []
        s = r = q = None
        for g in legs:
            if g["kind"] == "S":
                out.append(M.Leg(g["qty"], "S", mult=1.0))
                rows.append(("shares", out[-1], None))
                continue
            ch, _, _ = self.got(f"ch:{self.symbol}:{g['expiry']}")
            if ch is None:
                return None
            s, r, q = ch.spot, ch.r, ch.q
            row = next((x for x in ch.rows if abs(x.strike - g["k"]) < 1e-9), None)
            leg = None if row is None else (row.call if g["kind"] == "C" else row.put)
            iv = (leg.iv if leg is not None and leg.iv else None) or O.atm_iv(ch) or 0.4
            mid = leg.mid if leg is not None else None
            out.append(M.Leg(g["qty"], g["kind"], g["k"], ch.t, iv))
            d = date.fromisoformat(g["expiry"])
            rows.append((f"{g['k']:g}{g['kind']} {d.strftime('%d %b').lstrip('0')}" + ("" if row else " (no strike)"),
                         out[-1], mid))
        if s is None:  # stock only
            s, r, q = self.spot or 100.0, 0.04, 0.0
        return out, s, r, q, rows

    def horizon_years(self, legs) -> float:
        h = HORIZONS[self.h_i]
        if h == "now":
            return 0.0
        if h == "+1w":
            return 7 / 365
        ts = [g.t for g in legs if g.kind != "S"]
        return min(ts) if ts else 0.0

    def chips(self, room: int) -> Text:
        items = []
        b = self.book()
        if b:
            legs, s, r, q, _ = b
            g = M.net_greeks(legs, s, r, q)
            cost = sum(M.leg_value(x, s, r, q) for x in legs)
            items.append(C.chip("Δ", f"{g['delta']:+,.0f} sh", P.TEXT))
            items.append(C.chip("$Δ", _money(g["dollar_delta"]), P.TEXT))
            items.append(C.chip("Γ", f"{g['gamma']:+,.1f}", P.TEXT))
            items.append(C.chip("vega", _money(g["vega"]) + "/pt", P.ACCENT))
            items.append(C.chip("θ", _money(g["theta"]) + "/d", C.RICH if g["theta"] < 0 else C.CHEAP))
            items.append(C.chip("cost", _money(cost), P.MUTED))
        tag = C.quotes_tag(self.app)
        if tag:
            items.append(C.chip("quotes", tag, P.ACCENT))
        return C.chips_row(items, room)
