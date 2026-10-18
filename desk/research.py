"""Full-screen research functions (OMON, SKEW, ...): one body widget, a command line, hints, status.

Esc goes back to the dashboard. Letters start a command, like the dashboard. All network work runs
on worker threads; results land in module caches so reopening a screen is instant.
"""

from __future__ import annotations

import math
import time
from datetime import date

from rich.style import Style
from rich.text import Text
from textual import on, work
from textual.app import ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal
from textual.screen import Screen
from textual.widget import Widget
from textual.widgets import Input, Static

from . import data as D
from . import options as O
from . import palette as P
from .widgets import HintFooter, crop

RESEARCH_FUNCS = {
    "OMON": "options monitor: chain with IV and greeks",
    "SKEW": "IV smile and term structure",
}

# ---------------------------------------------------------------- caches (shared across screen instances)

_EXPIRIES: dict[str, tuple[float, list[date] | None, str]] = {}  # symbol -> (at, expiries, error)
_CHAINS: dict[tuple[str, date], tuple[float, O.Chain | None, str]] = {}
EXP_TTL, CHAIN_TTL = 3600.0, 300.0


def _st(color=None, bg=None, bold=False) -> Style:
    return Style(color=color, bgcolor=bg, bold=bold)


def _compact(n: float | int | None) -> str:
    if n is None:
        return "–"
    n = float(n)
    if n >= 1e6:
        return f"{n / 1e6:.1f}M"
    if n >= 1e4:
        return f"{n / 1e3:.0f}k"
    if n >= 1e3:
        return f"{n / 1e3:.1f}k"
    return f"{n:.0f}"


def _px(v: float | None) -> str:
    return "–" if v is None else f"{v:.2f}" if v < 1000 else f"{v:,.0f}"


def _strike(k: float) -> str:
    return f"{k:g}" if k == int(k) else f"{k:.2f}".rstrip("0")


def _fmt_exp(d: date, dte: int) -> str:
    return f"{d.strftime('%d %b')} {dte}d"


# ---------------------------------------------------------------- base screen


class ResearchScreen(Screen):
    """Bloomberg-style function screen. Subclasses provide FUNC, make_body() and hints()."""

    FUNC = ""
    BINDINGS = [
        Binding("escape", "back", show=False),
        Binding("tab", "swap", show=False),
    ]

    def __init__(self, sec: D.Security) -> None:
        super().__init__()
        self.sec = sec
        self.body: Widget = self.make_body()

    def make_body(self) -> Widget:
        raise NotImplementedError

    def hints(self) -> list[tuple[str, str]]:
        return []

    def compose(self) -> ComposeResult:
        yield Static(id="rs-head")
        with Horizontal(id="rs-panel"):
            yield self.body
        with Horizontal(id="rs-cmdbar"):
            yield Static(id="rs-loaded")
            yield Input(placeholder="command:  NVDA OMON  ·  SKEW  ·  GP  ·  esc back", id="rs-cmd",
                        select_on_focus=False)
        yield HintFooter(id="rs-hints")
        yield Static(id="rs-status")

    def on_mount(self) -> None:
        self.body.focus()
        loaded = Text(no_wrap=True)
        loaded.append(f" {self.sec.ticker} ", _st(P.BG, P.ACCENT, True))
        loaded.append(" ❯", _st(P.ACCENT))
        self.query_one("#rs-loaded", Static).update(loaded)
        self.paint()
        self.set_interval(1, self._status)
        self._status()

    def paint(self) -> None:
        """Title bar, panel subtitle and hints. Called whenever data or state changes."""
        w = self.size.width or self.app.size.width
        head = Text(no_wrap=True)
        head.append(f" {self.FUNC} ", _st(P.BG, P.ACCENT, True))
        head.append(f"  {self.sec.ticker} ", _st(P.ACCENT, None, True))
        head.append(f"{self.sec.name}", _st(P.TEXT))
        head.append(f"   ·  {RESEARCH_FUNCS.get(self.FUNC, '')}", _st(P.DIM))
        self.query_one("#rs-head", Static).update(crop(head, w))
        self.query_one("#rs-panel").border_subtitle = self.subtitle()
        self.query_one("#rs-hints", HintFooter).show(self.FUNC, self.hints())
        self.body.refresh()

    def subtitle(self) -> str:
        return ""

    def _status(self) -> None:
        w = self.query_one("#rs-status").size.width or max(10, self.size.width - 2)
        t = Text(no_wrap=True)
        msg = getattr(self.app, "_flash_msg", ("", 0.0))
        if time.monotonic() < msg[1]:
            t.append(" " + msg[0], _st(P.ACCENT))
        right = self.app.data_label(w)
        t.append(" " * max(1, w - t.cell_len - right.cell_len))
        t.append_text(right)
        self.query_one("#rs-status", Static).update(crop(t, w))

    def flash(self, msg: str) -> None:
        self.app._flash_msg = (msg, time.monotonic() + 4)
        self._status()

    # -------- keys: letters start a command, esc back

    def on_key(self, ev) -> None:
        cmd = self.query_one("#rs-cmd", Input)
        if self.focused is cmd:
            if ev.key == "escape":
                cmd.value = ""
                self.body.focus()
                ev.stop()
            return
        ch = ev.character
        if cmd.value:  # typing faster than focus moves: keep feeding the command line
            ev.stop()
            ev.prevent_default()
            cmd.focus()
            if ev.key == "enter":
                cmd.action_submit()
            elif ev.key == "backspace":
                cmd.action_delete_left()
            elif ch and ch.isprintable():
                cmd.insert_text_at_cursor(ch.upper())
            return
        if ch and ch.isalpha() and ch not in self.body_keys():
            ev.stop()
            ev.prevent_default()
            cmd.focus()
            cmd.insert_text_at_cursor(ch.upper())
        elif ch == "/":
            ev.stop()
            cmd.focus()

    def body_keys(self) -> str:
        return "jk"

    @on(Input.Changed, "#rs-cmd")
    def _upper(self, ev: Input.Changed) -> None:
        if ev.value != ev.value.upper():
            pos = ev.input.cursor_position
            ev.input.value = ev.value.upper()
            ev.input.cursor_position = pos

    @on(Input.Submitted, "#rs-cmd")
    def _run(self, ev: Input.Submitted) -> None:
        raw = ev.value.strip()
        ev.input.value = ""
        self.body.focus()
        if not raw:
            return
        toks = raw.upper().split()
        if len(toks) == 1 and toks[0] in RESEARCH_FUNCS:
            raw = f"{self.sec.yahoo or self.sec.ticker} {toks[0]}"
        self.app.run_from_research(raw)

    def action_back(self) -> None:
        app = self.app
        app.pop_screen()
        app.call_after_refresh(app.action_focus_list)  # back on the watchlist, not the command bar

    def action_swap(self) -> None:
        other = {"OMON": "SKEW", "SKEW": "OMON"}.get(self.FUNC)
        if other:
            self.app.open_research(other, self.sec, switch=True)

    def on_resize(self) -> None:
        self.paint()


# ---------------------------------------------------------------- options data plumbing (shared by OMON/SKEW)


class OptionsScreen(ResearchScreen):
    BINDINGS = ResearchScreen.BINDINGS + [
        Binding("left_square_bracket", "expiry(-1)", show=False),
        Binding("right_square_bracket", "expiry(1)", show=False),
    ]

    def __init__(self, sec: D.Security) -> None:
        self.expiries: list[date] = []
        self.exp_i = 0
        self.exp_note = "loading expiries…"
        super().__init__(sec)

    @property
    def symbol(self) -> str:
        sym = self.sec.yahoo or self.sec.ticker
        return {"^GSPC": "^SPX"}.get(sym, sym)  # S&P options trade on ^SPX

    @property
    def spot(self) -> float | None:
        return self.sec.last if (self.sec.has_quote or self.app.demo) and self.sec.last else None

    def on_mount(self) -> None:
        super().on_mount()
        if self.app.demo:
            self._got_expiries(O.demo_expiries(), "")
        else:
            cached = _EXPIRIES.get(self.symbol)
            if cached and cached[1] and time.monotonic() - cached[0] < EXP_TTL:
                self._got_expiries(cached[1], "")
            else:
                self._fetch_expiries(self.symbol)

    @work(thread=True, exclusive=True, group="expiries")
    def _fetch_expiries(self, symbol: str) -> None:
        try:
            ex, err = O.expiries(symbol), ""
        except Exception as e:
            ex, err = None, str(e)[:60]
        _EXPIRIES[symbol] = (time.monotonic(), ex, err)
        self.app.call_from_thread(self._got_expiries, ex, err)

    def _got_expiries(self, ex: list[date] | None, err: str) -> None:
        if not ex:
            self.exp_note = "no listed options" if not err else "no data (options fetch failed)"
            self.paint()
            return
        self.expiries = ex
        self.exp_note = ""
        today = date.today()
        # default: first expiry at least a week out (weeklies a day away are mostly noise)
        self.exp_i = next((i for i, d in enumerate(ex) if (d - today).days >= 7), 0)
        self.on_expiries()
        self.want_chain(self.exp_i)

    def on_expiries(self) -> None:
        pass

    def chain_for(self, i: int) -> tuple[O.Chain | None, str]:
        """(chain, note) for expiry index i from the cache."""
        if not (0 <= i < len(self.expiries)):
            return None, self.exp_note
        got = _CHAINS.get((self.symbol, self.expiries[i]))
        if got is None:
            return None, "loading chain…"
        return got[1], got[2]

    def want_chain(self, i: int, then_paint: bool = True) -> None:
        if not (0 <= i < len(self.expiries)):
            return
        exp = self.expiries[i]
        key = (self.symbol, exp)
        got = _CHAINS.get(key)
        if got and got[1] is not None and time.monotonic() - got[0] < CHAIN_TTL:
            if then_paint:
                self.on_chain(exp)
            return
        if self.app.demo:
            spot = self.sec.last or 100.0
            _CHAINS[key] = (time.monotonic(), O.demo_chain(self.sec.ticker, spot, exp), "")
            self.on_chain(exp)
            return
        self._fetch_chain(self.symbol, exp, self.spot)
        self.paint()

    @work(thread=True, group="chain")
    def _fetch_chain(self, symbol: str, exp: date, spot: float | None) -> None:
        try:
            ch, err = O.fetch_chain(symbol, exp, spot), ""
            if not ch.rows:
                ch, err = None, "no strikes listed"
        except Exception as e:
            ch, err = None, f"no data ({str(e)[:50]})"
        old = _CHAINS.get((symbol, exp))
        if ch is None and old and old[1] is not None:  # keep the last good chain, mark it stale
            _CHAINS[(symbol, exp)] = (old[0], old[1], "stale: refresh failed")
        else:
            _CHAINS[(symbol, exp)] = (time.monotonic(), ch, err)
        self.app.call_from_thread(self.on_chain, exp)

    def on_chain(self, exp: date) -> None:
        self.paint()

    def action_expiry(self, d: int) -> None:
        if not self.expiries:
            return
        self.exp_i = max(0, min(len(self.expiries) - 1, self.exp_i + d))
        self.want_chain(self.exp_i)
        self.paint()

    def expiry_tabs(self, w: int) -> Text:
        """One line of expiry tabs centred on the selection, '[ ]' hint on the right."""
        t = Text(no_wrap=True)
        if not self.expiries:
            t.append(f" {self.exp_note}", _st(P.DIM))
            return t
        today = date.today()
        labels = [_fmt_exp(d, (d - today).days) for d in self.expiries]
        hint = Text(f"  [ ] expiry  {self.exp_i + 1}/{len(labels)}", _st(P.DIM))
        room = w - hint.cell_len - 2
        lo = hi = self.exp_i
        used = len(labels[self.exp_i]) + 3
        while True:  # grow the window both ways while it fits
            grew = False
            if hi + 1 < len(labels) and used + len(labels[hi + 1]) + 3 <= room:
                hi += 1
                used += len(labels[hi]) + 3
                grew = True
            if lo - 1 >= 0 and used + len(labels[lo - 1]) + 3 <= room:
                lo -= 1
                used += len(labels[lo]) + 3
                grew = True
            if not grew:
                break
        t.append("‹ " if lo > 0 else "  ", _st(P.DIM))
        for i in range(lo, hi + 1):
            if i == self.exp_i:
                t.append(f" {labels[i]} ", _st(P.BG, P.ACCENT, True))
            else:
                t.append(f" {labels[i]} ", _st(P.MUTED))
            t.append(" ")
        t.append("›" if hi < len(labels) - 1 else " ", _st(P.DIM))
        t.append(" " * max(0, w - t.cell_len - hint.cell_len))
        t.append_text(hint)
        return t

    def market_line(self, ch: O.Chain | None, w: int) -> Text:
        t = Text(no_wrap=True)
        spot = (ch.spot if ch else None) or self.spot
        t.append(" spot ", _st(P.DIM))
        t.append(_px(spot), _st(P.TEXT, None, True))
        if self.sec.has_quote or self.app.demo:
            t.append(f" {self.sec.chg_pct:+.2f}%", _st(P.UP if self.sec.chg_pct >= 0 else P.DOWN))
        if ch:
            t.append("    r ", _st(P.DIM))
            t.append(f"{ch.r * 100:.2f}%", _st(P.MUTED))
            t.append(" 13w T-bill" if w >= 110 and not self.app.demo else "", _st(P.DIM))
            t.append("    q ", _st(P.DIM))
            t.append(f"{ch.q * 100:.2f}%", _st(P.MUTED))
            t.append("    T ", _st(P.DIM))
            t.append(f"{ch.t * 365:.1f}d", _st(P.MUTED))
            atm = O.atm_iv(ch)
            t.append("    ATM IV ", _st(P.DIM))
            t.append(f"{atm * 100:.1f}%" if atm else "–", _st(P.ACCENT, None, True))
            rr = O.rr25(ch)
            if w >= 100:
                t.append("    25Δ RR ", _st(P.DIM))
                t.append(f"{rr * 100:+.1f}" if rr is not None else "–", _st(P.MUTED))
            if ch.fetched and w >= 130:
                t.append(f"    fetched {ch.fetched.strftime('%H:%M')} ET", _st(P.DIM))
        return t


# ---------------------------------------------------------------- OMON


_COLS = [  # name, width, priority (higher drops first)
    ("BID", 7, 0), ("ASK", 7, 0), ("LAST", 7, 3), ("IV", 6, 1), ("Δ", 6, 1), ("Γ", 7, 4), ("OI", 7, 2), ("VOL", 7, 5),
]


class OmonBody(Widget, can_focus=True):
    BINDINGS = [
        Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False),
        Binding("pageup", "move(-10)", show=False), Binding("pagedown", "move(10)", show=False),
        Binding("home", "centre", show=False),
    ]

    def __init__(self, scr: OmonScreen, **kw) -> None:
        super().__init__(**kw)
        self.scr = scr
        self.cursor: int | None = None  # row index into chain.rows
        self.top = 0

    def action_move(self, d: int) -> None:
        ch, _ = self.scr.chain_for(self.scr.exp_i)
        if not ch or not ch.rows:
            return
        if self.cursor is None:
            self.cursor = O.atm_index(ch)
        self.cursor = max(0, min(len(ch.rows) - 1, self.cursor + d))
        self.refresh()

    def action_centre(self) -> None:
        self.cursor = None
        self.refresh()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        ch, note = scr.chain_for(scr.exp_i)
        out = Text(no_wrap=True, overflow="crop")
        out.append_text(scr.market_line(ch, w))
        out.append("\n")
        out.append_text(scr.expiry_tabs(w))
        out.append("\n")
        if ch is None:
            out.append(f"\n  {note or 'loading chain…'}", _st(P.DIM))
            return crop(out, w)

        # columns that fit on each side of the strike
        strike_w = 10
        side = (w - strike_w) // 2
        cols = list(_COLS)
        while sum(c[1] for c in cols) > side and len(cols) > 2:
            worst = max(cols, key=lambda c: c[2])
            cols.remove(worst)
        spare = side - sum(c[1] for c in cols)
        widths = [c[1] + spare // len(cols) for c in cols]
        strike_w = w - 2 * side  # strike column absorbs the odd cell

        def side_title(label: str, col: str) -> Text:
            t = Text(label.center(side), _st(col, None, True))
            return t

        hdr = Text(no_wrap=True)
        hdr.append_text(side_title("CALLS", P.CALL))
        hdr.append("STRIKE".center(strike_w), _st(P.MUTED, None, True))
        hdr.append_text(side_title("PUTS", P.PUT))
        out.append("\n")
        out.append_text(hdr)
        out.append("\n")
        names = Text(no_wrap=True)
        cn = "".join(c[0].rjust(wd) for c, wd in zip(cols, widths))
        names.append(cn, _st(P.DIM))
        names.append(" " * strike_w)
        names.append(cn, _st(P.DIM))
        out.append_text(names)
        out.append("\n")

        rows = ch.rows
        atm = O.atm_index(ch)
        cur = self.cursor if self.cursor is not None else atm
        body_h = max(1, h - 6 - 1)  # minus header lines and the spot divider
        # keep the cursor visible, centred when possible
        top = max(0, min(cur - body_h // 2, len(rows) - body_h))
        spot = ch.spot
        focused = self.has_focus
        spot_drawn = False
        lines = 0
        for i in range(top, len(rows)):
            if lines >= body_h + (0 if spot_drawn else 1):
                break
            r = rows[i]
            if not spot_drawn and r.strike > spot and i > 0 and rows[i - 1].strike <= spot or \
                    not spot_drawn and i == 0 and r.strike > spot:
                lab = f" spot {_px(spot)} "
                line = Text(no_wrap=True)
                pad = (w - len(lab)) // 2
                line.append("╌" * pad, _st(P.ACCENT_BG))
                line.append(lab, _st(P.ACCENT))
                line.append("╌" * (w - pad - len(lab)), _st(P.ACCENT_BG))
                out.append_text(line)
                out.append("\n")
                spot_drawn = True
                lines += 1
                if lines >= body_h + 1:
                    break
            sel = i == cur and (focused or self.cursor is not None)
            out.append_text(self._row(r, cols, widths, strike_w, i == atm, sel, spot))
            out.append("\n")
            lines += 1
        return crop(out, w)

    def _row(self, r: O.Row, cols, widths, strike_w, is_atm: bool, sel: bool, spot: float) -> Text:
        t = Text(no_wrap=True)
        for call, leg in ((True, r.call), (False, r.put)):
            itm = (r.strike < spot) if call else (r.strike > spot)
            bg = P.SELECT_BG if sel else P.ITM_BG if itm else None
            usable = leg is not None and leg.usable
            for (name, _, _), wd in zip(cols, widths):
                txt, col = self._cell(name, leg, call)
                if not usable and col != P.DIM:
                    col = P.DIM
                t.append(txt.rjust(wd)[-wd:], _st(col, bg))
            if call:
                k = _strike(r.strike)
                if is_atm:
                    t.append(k.center(strike_w), _st(P.BG, P.ACCENT, True))
                else:
                    t.append(k.center(strike_w), _st(P.ACCENT if sel else P.TEXT, P.SELECT_BG if sel else P.RAISED, True))
        return t

    @staticmethod
    def _cell(name: str, leg: O.Leg | None, call: bool) -> tuple[str, str]:
        if leg is None:
            return "", P.DIM
        if name == "BID":
            return _px(leg.bid) if leg.bid else "–", P.TEXT
        if name == "ASK":
            return _px(leg.ask) if leg.ask else "–", P.TEXT
        if name == "LAST":
            return _px(leg.last), P.MUTED
        if name == "IV":
            if leg.iv:
                return f"{leg.iv * 100:.1f}", P.CALL if call else P.PUT
            return (f"{leg.yiv * 100:.0f}*" if leg.yiv else "–"), P.DIM
        if name == "Δ":
            return ("–" if leg.delta is None else f"{leg.delta:+.2f}"), P.MUTED
        if name == "Γ":
            return ("–" if leg.gamma is None else f"{leg.gamma:.4f}"), P.MUTED
        if name == "OI":
            return _compact(leg.oi), P.MUTED
        if name == "VOL":
            return _compact(leg.vol), P.MUTED
        return "", P.DIM


class OmonScreen(OptionsScreen):
    FUNC = "OMON"

    def make_body(self) -> Widget:
        return OmonBody(self, id="omon")

    def hints(self) -> list[tuple[str, str]]:
        return [("↑↓ j k", "strike"), ("[ ]", "expiry"), ("home", "ATM"), ("tab", "SKEW"),
                ("a-z", "command"), ("esc", "back")]

    def subtitle(self) -> str:
        if self.app.demo:
            return "SIMULATED chain · IV ours from mid, Black-Scholes Δ Γ"
        return "IV: ours from bid/ask mid (Black-Scholes, r ^IRX, q trailing) · * = Yahoo IV · dim = no bid or OI<10"

    def on_chain(self, exp: date) -> None:
        if self.expiries and exp == self.expiries[self.exp_i]:
            self.body.cursor = None
        self.paint()


# ---------------------------------------------------------------- SKEW


class SkewBody(Widget, can_focus=True):
    def __init__(self, scr: SkewScreen, **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        ch, note = scr.chain_for(scr.exp_i)
        out = Text(no_wrap=True, overflow="crop")
        out.append_text(scr.market_line(ch, w))
        out.append("\n")
        out.append_text(scr.expiry_tabs(w))
        out.append("\n")
        term_h = 6 if h >= 22 else 0
        plot_h = max(4, h - 2 - 3 - term_h)  # header 2, legend+axis 3
        if ch is None:
            out.append(f"\n  {note or 'loading chain…'}", _st(P.DIM))
        else:
            out.append_text(self._smile(ch, w, plot_h))
        if term_h:
            out.append_text(self._term(w))
        return crop(out, w)

    # -------- smile

    def _smile(self, ch: O.Chain, w: int, ph: int) -> Text:
        scr = self.scr
        calls, puts, kept, dropped = O.smile(ch)
        out = Text(no_wrap=True)
        legend = Text(no_wrap=True)
        legend.append(" ● OTM calls", _st(P.CALL))
        legend.append("  ● OTM puts", _st(P.PUT))
        legend.append("  ┊ spot", _st(P.MUTED))
        legend.append(f"     {kept} strikes · dropped {dropped}", _st(P.TEXT))
        legend.append(f" (no bid, OI<{O.MIN_OI}, or no IV)" if w >= 110 else "", _st(P.DIM))
        mode = "moneyness" if scr.moneyness else "strike"
        hint = Text(f"x: {mode}  m toggles ", _st(P.DIM))
        legend.append(" " * max(1, w - legend.cell_len - hint.cell_len))
        legend.append_text(hint)
        out.append_text(legend)
        out.append("\n")
        pts = [(k, v, True) for k, v in calls] + [(k, v, False) for k, v in puts]
        if len(pts) < 3:
            out.append("\n  not enough clean strikes to draw a smile", _st(P.DIM))
            out.append("\n" * max(0, ph))
            return out
        spot = ch.spot

        def xval(k: float) -> float:
            return (k / spot - 1) * 100 if scr.moneyness else k

        # x range: clean points, trimmed to the 2nd..98th percentile so a stray far wing doesn't squash it
        ks = sorted(p[0] for p in pts)
        lo_k = ks[int(len(ks) * 0.02)]
        hi_k = ks[min(len(ks) - 1, int(len(ks) * 0.98))]
        pts = [p for p in pts if lo_k <= p[0] <= hi_k]
        x0, x1 = xval(lo_k), xval(hi_k)
        if x1 <= x0:
            x1 = x0 + 1
        ivs = [p[1] for p in pts]
        y0, y1 = min(ivs), max(ivs)
        pad = (y1 - y0) * 0.1 or 0.02
        y0, y1 = max(0.0, y0 - pad), y1 + pad
        axis_w = 8
        pw = max(10, w - axis_w)
        grid: list[list[tuple[str, str | None]]] = [[(" ", None) for _ in range(pw)] for _ in range(ph)]

        def cx(x: float) -> int:
            return max(0, min(pw - 1, int(round((x - x0) / (x1 - x0) * (pw - 1)))))

        def ry(v: float) -> int:
            return max(0, min(ph - 1, ph - 1 - int(round((v - y0) / (y1 - y0) * (ph - 1)))))

        # spot line
        sx = cx(xval(spot)) if x0 <= xval(spot) <= x1 else None
        if sx is not None:
            for r in range(ph):
                grid[r][sx] = ("┊", P.MUTED)
        # y ticks
        ticks = _ticks(y0, y1, max(2, ph // 3))
        tick_rows = {ry(t): t for t in ticks}
        for r in tick_rows:
            for c in range(0, pw, 4):
                if grid[r][c][0] == " ":
                    grid[r][c] = ("·", P.GRID)
        # points: calls/puts, overlap shown white
        for k, v, is_call in pts:
            r, c = ry(v), cx(xval(k))
            prev = grid[r][c]
            colr = P.CALL if is_call else P.PUT
            if prev[0] == "●" and prev[1] != colr:
                grid[r][c] = ("●", P.TEXT)
            else:
                grid[r][c] = ("●", colr)
        for r in range(ph):
            row = Text(no_wrap=True)
            run, run_col = "", None
            for ch_, col in grid[r]:
                if col != run_col and run:
                    row.append(run, _st(run_col))
                    run = ""
                run_col = col
                run += ch_
            if run:
                row.append(run, _st(run_col))
            if r in tick_rows:
                row.append(f"┤{tick_rows[r] * 100:>6.1f}%", _st(P.MUTED))
            else:
                row.append("│", _st(P.GRID))
            out.append_text(row)
            out.append("\n")
        # x axis labels
        axis = [" "] * pw
        n_lab = max(2, pw // 14)
        for x in _ticks(x0, x1, n_lab):
            lab = (f"{x:+.0f}%" if round(x) else "0%") if scr.moneyness else _strike(round(x, 2))
            pos = min(pw - len(lab), max(0, cx(x) - len(lab) // 2))
            if all(a == " " for a in axis[max(0, pos - 1): pos + len(lab) + 1]):
                axis[pos: pos + len(lab)] = list(lab)
        out.append("".join(axis), _st(P.MUTED))
        out.append("└" + "─" * (axis_w - 1), _st(P.GRID))
        out.append("\n")
        return out

    # -------- term structure strip

    def _term(self, w: int) -> Text:
        scr = self.scr
        out = Text(no_wrap=True)
        term = scr.term()
        title = Text(no_wrap=True)
        title.append(" TERM STRUCTURE", _st(P.MUTED, None, True))
        title.append("  ATM IV by expiry", _st(P.DIM))
        done = sum(1 for _, v, _ in term if v is not None)
        if scr.term_target and done < scr.term_target:
            title.append(f"   loading {done}/{scr.term_target}…", _st(P.DIM))
        out.append_text(title)
        out.append("\n")
        if not term:
            out.append("  " + (scr.exp_note or "waiting for expiries…"), _st(P.DIM))
            out.append("\n" * 5)
            return out
        col_w = 8
        n = max(1, min(len(term), (w - 2) // col_w))
        term = term[:n]
        vals = [v for _, v, _ in term if v]
        vmax = max(vals) if vals else 1
        vmin = min(vals) if vals else 0
        base = max(0.0, vmin - (vmax - vmin) * 0.6 - 0.01)
        bar_rows = 3
        for br in range(bar_rows):
            row = Text(no_wrap=True)
            row.append(" ")
            for i, (dte, v, sel) in enumerate(term):
                if v is None:
                    row.append(" " * col_w)
                    continue
                level = (v - base) / (vmax - base) * bar_rows * 8 if vmax > base else 8
                cell = int(max(0, min(8, level - (bar_rows - 1 - br) * 8)))
                glyph = D_EIGHTHS[cell]
                col = P.ACCENT if sel else P.MUTED
                row.append(f"  {glyph * 4}  ", _st(col))
            out.append_text(row)
            out.append("\n")
        vals_row = Text(" ", no_wrap=True)
        labs_row = Text(" ", no_wrap=True)
        for dte, v, sel in term:
            vals_row.append((f"{v * 100:.1f}%" if v else "…").center(col_w), _st(P.ACCENT if sel else P.TEXT, None, sel))
            labs_row.append(f"{dte}d".center(col_w), _st(P.ACCENT if sel else P.DIM))
        out.append_text(vals_row)
        out.append("\n")
        out.append_text(labs_row)
        return out


D_EIGHTHS = " ▁▂▃▄▅▆▇█"


def _ticks(lo: float, hi: float, n: int) -> list[float]:
    span = hi - lo
    if span <= 0:
        return [lo]
    raw = span / max(1, n)
    mag = 10 ** math.floor(math.log10(raw))
    step = min((m * mag for m in (1, 2, 2.5, 5, 10) if m * mag >= raw), default=raw)
    t = math.ceil(lo / step) * step
    out = []
    while t <= hi:
        out.append(t)
        t += step
    return out


class SkewScreen(OptionsScreen):
    FUNC = "SKEW"
    TERM_MAX = 12
    BINDINGS = OptionsScreen.BINDINGS + [Binding("m", "moneyness", show=False)]

    def __init__(self, sec: D.Security) -> None:
        self.moneyness = True
        self.term_target = 0
        super().__init__(sec)

    def make_body(self) -> Widget:
        return SkewBody(self, id="skew")

    def body_keys(self) -> str:
        return "m"

    def hints(self) -> list[tuple[str, str]]:
        return [("[ ]", "expiry"), ("m", "strike / moneyness"), ("tab", "OMON"), ("a-z", "command"),
                ("esc", "back")]

    def subtitle(self) -> str:
        if self.app.demo:
            return "SIMULATED · IV ours from mid"
        return "IV ours from bid/ask mid · ATM = IV interpolated at spot (call/put average)"

    def action_moneyness(self) -> None:
        self.moneyness = not self.moneyness
        self.body.refresh()

    def on_expiries(self) -> None:
        # term structure: expiries out to ~1 year, at most TERM_MAX, fetched one by one
        today = date.today()
        picks = [i for i, d in enumerate(self.expiries) if (d - today).days <= 400][: self.TERM_MAX]
        self.term_target = len(picks)
        self._term_picks = picks
        if self.app.demo:
            for i in picks:
                self.want_chain(i, then_paint=False)
            return
        self._load_term(self.symbol, [self.expiries[i] for i in picks], self.spot)

    @work(thread=True, group="term", exclusive=True)
    def _load_term(self, symbol: str, exps: list[date], spot: float | None) -> None:
        for exp in exps:
            got = _CHAINS.get((symbol, exp))
            if got and got[1] is not None and time.monotonic() - got[0] < CHAIN_TTL:
                continue
            try:
                ch, err = O.fetch_chain(symbol, exp, spot), ""
            except Exception as e:
                ch, err = None, f"no data ({str(e)[:40]})"
            _CHAINS[(symbol, exp)] = (time.monotonic(), ch, err)
            self.app.call_from_thread(self.body.refresh)

    def term(self) -> list[tuple[int, float | None, bool]]:
        today = date.today()
        out = []
        for i in getattr(self, "_term_picks", []):
            exp = self.expiries[i]
            got = _CHAINS.get((self.symbol, exp))
            v = O.atm_iv(got[1]) if got and got[1] else None
            out.append(((exp - today).days, v, i == self.exp_i))
        return out
