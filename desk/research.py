"""Full-screen research functions (OMON, SKEW, ...): one body widget, a command line, hints, status.

Esc goes back to the dashboard. Letters start a command, like the dashboard. All network work runs
on worker threads; results land in module caches so reopening a screen is instant.
"""

from __future__ import annotations

import math
import time
from datetime import date, datetime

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
from . import sources as S
from .widgets import HintFooter, crop

RESEARCH_FUNCS = {
    "OMON": "options monitor: chain with IV and greeks",
    "SKEW": "IV smile and term structure",
    "HIVG": "implied vs realised vol",
    "DES": "description and fundamentals",
    "FA": "financial statements",
    "EE": "earnings estimates",
    "ANR": "analyst ratings and price targets",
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
        self.host = None  # a Launchpad panel when this screen runs as a tile instead of full screen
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
        if self.host is not None:  # embedded: the Launchpad owns the head, command line and status
            self.paint()
            return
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
        if self.host is not None:
            self.host.repaint()
            return
        self.paint_head()
        self.query_one("#rs-panel").border_subtitle = self.subtitle()
        self.query_one("#rs-hints", HintFooter).show(self.FUNC, self.hints())
        self.body.refresh()

    def paint_head(self) -> None:
        w = self.size.width or self.app.size.width
        head = Text(no_wrap=True)
        head.append(f" {self.FUNC} ", _st(P.BG, P.ACCENT, True))
        head.append(f"  {self.sec.ticker} ", _st(P.ACCENT, None, True))
        head.append(f"{self.sec.name}", _st(P.MUTED))
        chips = self.chips(w - head.cell_len - 6)
        head.append(" " * max(2, w - 2 - head.cell_len - chips.cell_len))
        head.append_text(chips)
        self.query_one("#rs-head", Static).update(crop(head, w - 2))

    def subtitle(self) -> str:
        return "SIMULATED" if self.app.demo else ""

    def chips(self, room: int) -> Text:
        return Text()

    def _status(self) -> None:
        if self.host is not None:
            return
        self.paint_head()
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
        if self.host is not None:
            self.host.flash(msg)
            return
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
            self.goto(other)

    def goto(self, func: str) -> None:
        """Switch this view to another function on the same security (in place when tiled)."""
        if self.host is not None:
            self.host.set_view(self.sec, func)
        else:
            self.app.open_research(func, self.sec, switch=True)

    @property
    def app(self):
        # A tiled (Launchpad) view is never mounted, so Textual can't find the app by walking parents
        # from a worker thread; the panel hands it over.
        embed = self.__dict__.get("_embed_app")
        return embed if embed is not None else super().app

    @property
    def view_size(self):
        return self.body.size if self.host is not None else self.size

    def on_resize(self) -> None:
        self.paint()


# ---------------------------------------------------------------- options data plumbing (shared by OMON/SKEW)


# ---------------------------------------------------------------- options data plumbing (shared by OMON/SKEW)

from .chart import _lerp_hex  # noqa: E402

TERM_MAX = 14
TICKS = " ▁▂▃▄▅▆▇█"
GUIDE = "#1a1f28"
WIDE = "#9a6a34"  # bid/ask cell tint at a spread of MAX_SPREAD_VOL vol points
WIDE_MIX = 0.4   # how far the widest spread pulls the cell toward WIDE


def chip(label: str, value: str, colour: str = P.TEXT) -> Text:
    t = Text(no_wrap=True)
    t.append(f" {label} ", _st(P.DIM, P.RAISED))
    t.append(f"{value} ", _st(colour, P.RAISED, True))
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


def _delta_txt(d: float | None) -> str:
    if d is None:
        return ""
    a = abs(d)
    return "1.0" if a >= 0.995 else f".{round(a * 100):02d}"


class OptionsScreen(ResearchScreen):
    BINDINGS = ResearchScreen.BINDINGS + [
        Binding("left_square_bracket", "expiry(-1)", show=False),
        Binding("right_square_bracket", "expiry(1)", show=False),
    ]

    def __init__(self, sec: D.Security) -> None:
        self.expiries: list[date] = []
        self.exp_i = 0
        self.exp_note = "loading expiries…"
        self._term_picks: list[int] = []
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
        self.flash: dict[tuple[float, bool, str], tuple[float, int]] = {}
        self.body.set_interval(60, self._auto_refresh)  # the body: alive in a full screen and a tile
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
            ex, err = S.SOURCE.expiries(symbol), ""
        except Exception as e:
            ex, err = None, str(e)[:60]
        _EXPIRIES[symbol] = (time.monotonic(), ex, err)
        self.app.call_from_thread(self._got_expiries, ex, err)

    def _got_expiries(self, ex: list[date] | None, err: str) -> None:
        if not ex:
            self.exp_note = "no listed options" if not err else "no data"
            self.paint()
            return
        self.expiries = ex
        self.exp_note = ""
        today = date.today()
        self.exp_i = next((i for i, d in enumerate(ex) if (d - today).days >= 7), 0)
        self.want_chain(self.exp_i)
        # ATM IV for every expiry out to ~a year: the term ticks above the expiry strip
        self._term_picks = [i for i, d in enumerate(ex) if (d - today).days <= 400][:TERM_MAX]
        if self.app.demo:
            for i in self._term_picks:
                self.want_chain(i, then_paint=False)
        else:
            self._load_term(self.symbol, [ex[i] for i in self._term_picks], self.spot)
        self.paint()

    @work(thread=True, group="term", exclusive=True)
    def _load_term(self, symbol: str, exps: list[date], spot: float | None) -> None:
        for exp in exps:
            got = _CHAINS.get((symbol, exp))
            if got and got[1] is not None and time.monotonic() - got[0] < CHAIN_TTL:
                continue
            try:
                ch, err = S.SOURCE.chain(symbol, exp, spot), ""
            except Exception:
                ch, err = None, "no data"
            if (symbol, exp) not in _CHAINS or ch is not None:
                _CHAINS[(symbol, exp)] = (time.monotonic(), ch, err)
            self.app.call_from_thread(self.paint)

    def chain_for(self, i: int) -> tuple[O.Chain | None, str]:
        if not (0 <= i < len(self.expiries)):
            return None, self.exp_note
        got = _CHAINS.get((self.symbol, self.expiries[i]))
        if got is None:
            return None, "loading…"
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
            _CHAINS[key] = (time.monotonic(), O.demo_chain(self.sec.ticker, self.sec.last or 100.0, exp), "")
            if then_paint:
                self.on_chain(exp)
            return
        self._fetch_chain(self.symbol, exp, self.spot)

    def _auto_refresh(self) -> None:
        """Re-fetch the selected expiry every minute while the US market is open; never when shut."""
        if self.app.demo or not self.expiries or not self.app.market_open():
            return
        self._fetch_chain(self.symbol, self.expiries[self.exp_i], self.spot)

    def _diff(self, old: O.Chain | None, new: O.Chain | None) -> None:
        if old is None or new is None:
            return
        prev = {r.strike: r for r in old.rows}
        now = time.monotonic()
        for r in new.rows:
            o = prev.get(r.strike)
            if o is None:
                continue
            for call, a, b in ((True, o.call, r.call), (False, o.put, r.put)):
                if a is None or b is None:
                    continue
                for f in ("bid", "ask"):
                    va, vb = getattr(a, f), getattr(b, f)
                    if va and vb and va != vb:
                        self.flash[(r.strike, call, f)] = (now, 1 if vb > va else -1)
        if self.flash:
            self.body.set_timer(0.9, self.body.refresh)

    @work(thread=True, group="chain")
    def _fetch_chain(self, symbol: str, exp: date, spot: float | None) -> None:
        try:
            ch, err = S.SOURCE.chain(symbol, exp, spot), ""
            if not ch.rows:
                ch, err = None, "no strikes"
        except Exception:
            ch, err = None, "no data"
        old = _CHAINS.get((symbol, exp))
        if ch is None and old and old[1] is not None:
            _CHAINS[(symbol, exp)] = (old[0], old[1], "stale")
        else:
            _CHAINS[(symbol, exp)] = (time.monotonic(), ch, err)
        self.app.call_from_thread(self._diff, old[1] if old else None, ch)
        self.app.call_from_thread(self.on_chain, exp)

    def on_chain(self, exp: date) -> None:
        self.paint()

    def action_expiry(self, d: int) -> None:
        if not self.expiries:
            return
        self.exp_i = max(0, min(len(self.expiries) - 1, self.exp_i + d))
        self.want_chain(self.exp_i)
        self.paint()

    def term(self) -> list[tuple[int, int, float | None]]:
        """[(expiry index, dte, atm iv)] for the term picks."""
        today = date.today()
        out = []
        for i in self._term_picks:
            got = _CHAINS.get((self.symbol, self.expiries[i]))
            out.append((i, (self.expiries[i] - today).days, O.atm_iv(got[1]) if got and got[1] else None))
        return out

    def chips(self, room: int) -> Text:
        ch, _ = self.chain_for(self.exp_i)
        items = []
        spot = (ch.spot if ch else None) or self.spot
        if spot:
            mv = self.sec.chg_pct if (self.sec.has_quote or self.app.demo) else None
            val = _px(spot) + (f" {'▲' if mv >= 0 else '▼'}{abs(mv):.1f}%" if mv is not None else "")
            items.append(chip("SPOT", val, P.TEXT if mv is None else P.UP if mv >= 0 else P.DOWN))
        if ch:
            atm, rr = O.atm_iv(ch), O.rr25(ch)
            items.append(chip("ATM IV", f"{atm * 100:.0f}%" if atm else "–", P.ACCENT))
            items.append(chip("RR", f"{rr * 100:+.1f}".replace("-", "−") if rr is not None else "–"))
            items.append(chip("", f"{ch.dte}d", P.TEXT))
        tag = "" if self.app.demo else self.app.quotes_tag()
        if tag:
            items.append(chip("quotes", tag, P.ACCENT))
        elif ch and ch.fetched and not self.app.demo:
            age = int((datetime.now(O.ET) - ch.fetched).total_seconds())
            items.append(chip("updated", f"{age}s ago" if age < 120 else f"{age // 60}m ago", P.MUTED))
        return chips_row(items, room)

    def expiry_strip(self, w: int) -> Text:
        """Two lines: an ATM-IV tick above each expiry (term structure at a glance), then the dates."""
        ticks, labs = Text(no_wrap=True), Text(no_wrap=True)
        if not self.expiries:
            labs.append(f" {self.exp_note}", _st(P.DIM))
            return Text("\n").join([ticks, labs])
        today = date.today()
        term = {i: v for i, _, v in self.term()}
        vals = [v for v in term.values() if v]
        lo, hi = (min(vals), max(vals)) if vals else (0, 1)
        labels = [d.strftime("%d %b").lstrip("0") for d in self.expiries]
        cell = max(len(x) for x in labels) + 2
        n_fit = max(1, (w - 4) // cell)
        start = max(0, min(self.exp_i - n_fit // 2, len(labels) - n_fit))
        ticks.append("  ")
        labs.append("‹ " if start > 0 else "  ", _st(P.DIM))
        for i in range(start, min(len(labels), start + n_fit)):
            sel = i == self.exp_i
            v = term.get(i)
            g = TICKS[1 + int(round((v - lo) / (hi - lo) * 7)) if hi > lo else 4] if v else " "
            ticks.append(g.center(cell), _st(P.ACCENT if sel else P.DIM))
            labs.append(labels[i].center(cell), _st(P.BG, P.ACCENT, True) if sel else _st(P.DIM))
        if start + n_fit < len(labels):
            labs.append(" ›", _st(P.DIM))
        _ = today
        return Text("\n", no_wrap=True).join([ticks, labs])


# ---------------------------------------------------------------- OMON


def _hbar(frac: float, width: int, colour: str, toward_left: bool, bg: str | None = None) -> Text:
    """Solid bar with eighth-cell ends. toward_left: anchored on the right, grows leftwards."""
    frac = max(0.0, min(1.0, frac))
    eighths = int(round(frac * width * 8))
    full, part = divmod(eighths, 8)
    t = Text(no_wrap=True)
    cells: list[tuple[str, Style]] = []
    for j in range(width):  # j = distance from the anchor
        if j < full:
            cells.append(("█", _st(colour, bg)))
        elif j == full and part:
            if toward_left:  # right-aligned partial: left block in bg colour over a bar-coloured cell
                cells.append((" ▏▎▍▌▋▊▉"[8 - part], _st(bg or P.PANEL, colour)))
            else:
                cells.append((" ▏▎▍▌▋▊▉"[part], _st(colour, bg)))
        else:
            cells.append((" ", _st(None, bg)))
    if toward_left:
        cells.reverse()
    for ch_, st in cells:
        t.append(ch_, st)
    return t


class OmonBody(Widget, can_focus=True):
    BINDINGS = [
        Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False),
        Binding("pageup", "move(-10)", show=False), Binding("pagedown", "move(10)", show=False),
        Binding("home", "centre", show=False),
        Binding("0", "centre", show=False),
    ]

    def __init__(self, scr: "OmonScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr
        self.cursor_k: float | None = None  # selected strike (kept across refreshes); None = ATM

    def index(self, ch: O.Chain) -> int:
        if self.cursor_k is not None:
            for i, r in enumerate(ch.rows):
                if r.strike >= self.cursor_k - 1e-9:
                    return i
        return O.atm_index(ch)

    def action_move(self, d: int) -> None:
        ch, _ = self.scr.chain_for(self.scr.exp_i)
        if not ch or not ch.rows:
            return
        i = max(0, min(len(ch.rows) - 1, self.index(ch) + d))
        self.cursor_k = ch.rows[i].strike
        self.refresh()

    def action_centre(self) -> None:
        self.cursor_k = None
        self.refresh()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        ch, note = scr.chain_for(scr.exp_i)
        out = Text(no_wrap=True, overflow="crop")
        out.append_text(scr.expiry_strip(w))
        out.append("\n\n")
        if ch is None:
            out.append(f"  {note or 'loading…'}", _st(P.DIM))
            return crop(out, w)
        card_right = w >= 150 and h >= 6 + len(self.ROWS)
        card_w = 34 if card_right else 0
        card_h = 0 if card_right else 4
        tw = w - card_w - (2 if card_right else 0)
        th = h - 3 - card_h - (1 if card_h else 0)
        cur = self.index(ch)
        table = self._table(ch, tw, th, cur)
        if card_right:
            card = self._card_v(ch, ch.rows[cur], card_w)
            tl, cl = table.split("\n"), card.split("\n")
            for i in range(max(len(tl), len(cl))):
                left = tl[i] if i < len(tl) else Text(" " * tw)
                left = crop(left, tw)
                left.append(" " * max(0, tw - left.cell_len) + "  ")
                out.append_text(left)
                if i < len(cl):
                    out.append_text(cl[i])
                out.append("\n")
        else:
            out.append_text(table)
            out.append("\n")
            out.append_text(self._card_h(ch, ch.rows[cur], w))
        return crop(out, w)

    # -------- the chain table

    LIQ_MAX = 26

    def _specs(self, side: int) -> list[tuple[str, int]]:
        """Columns for one side, outermost first: liquidity bars, delta bar, IV, bid, ask."""
        num_w, iv_w, d_w = 7, 4, 9
        fixed = 2 * num_w + iv_w + d_w + 4
        specs = [("d", d_w), ("iv", iv_w), ("bid", num_w), ("ask", num_w)]
        room = side - fixed
        if room < 6:
            specs = [("iv", iv_w), ("bid", num_w), ("ask", num_w)]
            room = side - (2 * num_w + iv_w + 3)
        if room >= 4:
            specs = [("liq", min(self.LIQ_MAX, room))] + specs
        return specs

    def _table(self, ch: O.Chain, w: int, h: int, cur: int) -> Text:
        strike_w = 8
        side = (w - strike_w) // 2
        specs = self._specs(side)
        rows = ch.rows
        legs = [leg for r in rows for leg in (r.call, r.put) if leg is not None]
        ivs = sorted(leg.iv for leg in legs if leg.usable and not leg.parity)
        iv_lo = ivs[len(ivs) // 10] if ivs else 0.2
        iv_hi = ivs[min(len(ivs) - 1, len(ivs) * 9 // 10)] if ivs else 0.6
        liq_max = max([max(leg.oi, leg.vol) for leg in legs] or [1]) or 1
        ctx = (ch, specs, side, strike_w, iv_lo, iv_hi, liq_max)
        out = Text(no_wrap=True)
        labels = {"liq": "OI ━VOL", "d": "Δ", "iv": "IV", "bid": "BID", "ask": "ASK"}
        for call in (True, False):
            hdr = Text(no_wrap=True)
            order = specs
            if not call:
                order = [specs[-2], specs[-1], specs[-3]] + specs[:-3][::-1]
            for k, (name, wd) in enumerate(order):
                lab = labels[name]
                if name == "liq" and wd < len(lab):
                    lab = "OI"
                txt = lab.rjust(wd) if (call or name in ("bid", "ask", "iv")) else lab.ljust(wd)
                col = (P.CALL if call else P.PUT) if name == "liq" else P.DIM
                hdr.append(txt, _st(col))
                if k < len(order) - 1:
                    hdr.append(" ")
            pad = side - hdr.cell_len
            if call:
                out.append(" " * max(0, pad))
                out.append_text(hdr)
                out.append(" " * strike_w)
            else:
                out.append_text(hdr)
        out.append("\n")
        body_h = max(1, h - 2)
        top = max(0, min(cur - body_h // 2, len(rows) - body_h))
        spot_drawn = False
        lines = 0
        atm = O.atm_index(ch)
        for i in range(top, len(rows)):
            if lines >= body_h:
                break
            r = rows[i]
            if not spot_drawn and r.strike > ch.spot and (i == 0 or rows[i - 1].strike <= ch.spot):
                spot_drawn = True
                if i > top:
                    lab = f" {_px(ch.spot)} "
                    pad = (w - len(lab)) // 2
                    out.append("╌" * pad, _st(GUIDE))
                    out.append(lab, _st(P.ACCENT))
                    out.append("╌" * (w - pad - len(lab)), _st(GUIDE))
                    out.append("\n")
                    lines += 1
                    if lines >= body_h:
                        break
            out.append_text(self._row(r, ctx, i == atm, i == cur))
            out.append("\n")
            lines += 1
        return out

    def _row(self, r: O.Row, ctx, is_atm: bool, sel: bool) -> Text:
        ch, specs, side, strike_w, iv_lo, iv_hi, liq_max = ctx
        flash = getattr(self.scr, "flash", {})
        now = time.monotonic()
        t = Text(no_wrap=True)
        for call in (True, False):
            leg = r.call if call else r.put
            itm = (r.strike < ch.spot) if call else (r.strike > ch.spot)
            bg = P.SELECT_BG if sel else (P.ITM_BG if itm else None)
            col = P.CALL if call else P.PUT
            ok = leg is not None and leg.usable
            cells: dict[str, Text] = {}
            for name, wd in specs:
                c = Text(no_wrap=True)
                if name == "liq":
                    # OI as a dim solid bar, VOL as a thin bright line inside it; both grow outward
                    if leg is not None and (leg.oi or leg.vol):
                        oi_c = leg.oi / liq_max * wd
                        vol_c = round(leg.vol / liq_max * wd)
                        oi_bg = _lerp_hex(col, P.PANEL, 0.78 if ok else 0.9)
                        vol_fg = _lerp_hex(col, P.PANEL, 0.1 if ok else 0.6)
                        seq = []
                        for j in range(wd):
                            cbg = oi_bg if j < round(oi_c) or (j == 0 and leg.oi) else bg
                            seq.append(("━" if j < vol_c else " ", _st(vol_fg, cbg)))
                        if call:
                            seq.reverse()
                        for g, st in seq:
                            c.append(g, st)
                    else:
                        c.append(" " * wd, _st(None, bg))
                elif name == "d":
                    d = leg.delta if leg is not None else None
                    num = _delta_txt(d).rjust(3)
                    bar_w = wd - 4
                    filled = abs(d) * bar_w if d is not None else 0
                    full, half = int(filled), (filled - int(filled)) >= 0.5
                    barc = _lerp_hex(col, P.PANEL, 0.25 if ok else 0.7)
                    seq = ["━"] * full + (["╺" if call else "╸"] if half else [])
                    seq += [" "] * (bar_w - len(seq))
                    if call:
                        c.append(num, _st(P.DIM, bg))
                        c.append(" " + "".join(reversed(seq)), _st(barc, bg))
                    else:
                        c.append("".join(seq) + " ", _st(barc, bg))
                        c.append(num, _st(P.DIM, bg))
                elif name == "iv":
                    if leg is not None and leg.iv and (ok or leg.parity):
                        x = (leg.iv - iv_lo) / (iv_hi - iv_lo) if iv_hi > iv_lo else 0.5
                        x = max(0.0, min(1.0, x))
                        if leg.parity:  # ITM leg: the OTM leg's IV, shown dim and untinted
                            c.append(f"{leg.iv * 100:.0f}".rjust(wd), _st(P.DIM, bg))
                        else:
                            c.append(f"{leg.iv * 100:.0f}".rjust(wd), _st(P.TEXT, _lerp_hex("#12263a", "#3d2412", x)))
                    else:
                        c.append("·".rjust(wd), _st(P.DIM, bg))
                else:  # bid / ask, tinted warm by the spread in vol points
                    v = getattr(leg, name) if leg is not None else None
                    heat = O.spread_heat(leg.spread_vol) if leg is not None else 0.0
                    fg = P.TEXT if ok else P.DIM
                    fbg = _lerp_hex(bg or P.PANEL, WIDE, WIDE_MIX * heat) if heat else bg
                    fl = flash.get((r.strike, call, name))
                    if fl and now - fl[0] < 0.8:
                        fbg = _lerp_hex(P.UP if fl[1] > 0 else P.DOWN, P.PANEL, 0.55)
                    c.append(("–" if not v else _px(v)).rjust(wd), _st(fg, fbg))
                cells[name] = c
            order = [n for n, _ in specs] if call else [specs[-2][0], specs[-1][0], specs[-3][0]] + \
                [n for n, _ in specs[:-3]][::-1]
            seg = Text(no_wrap=True)
            for k, name in enumerate(order):
                seg.append_text(cells[name])
                if k < len(order) - 1:
                    seg.append(" ", _st(None, bg))
            pad = side - seg.cell_len
            if call:
                t.append(" " * max(0, pad), _st(None, bg))
                t.append_text(seg)
                k = _strike(r.strike)
                if is_atm:
                    t.append(k.center(strike_w), _st(P.BG, P.ACCENT, True))
                else:
                    t.append(k.center(strike_w), _st(P.ACCENT if sel else P.TEXT, P.SELECT_BG if sel else P.RAISED, True))
            else:
                t.append_text(seg)
                t.append(" " * max(0, pad), _st(None, bg))
        return t

    # -------- detail card for the selected strike

    def _greeks(self, ch: O.Chain, r: O.Row, call: bool) -> dict:
        leg = r.call if call else r.put
        if leg is None:
            return {}
        vol = leg.iv or leg.yiv
        g = O.bs_full(call, ch.spot, r.strike, ch.t, ch.r, ch.q, vol) if vol else {}
        mid = leg.mid or leg.last
        be = (r.strike + mid if call else r.strike - mid) if mid else None
        ivs = O.quote_ivs(ch, r, call)
        return {"mid": mid, "iv": leg.iv, **g, "oi": leg.oi, "vol": leg.vol, "be": be,
                "spread_vol": leg.spread_vol, "iv_ba": ivs if any(ivs) else None,
                "spread": leg.spread, "spread_pct": leg.spread_pct * 100 if leg.spread_pct is not None else None,
                "be_pct": (be / ch.spot - 1) * 100 if be else None, "lot": mid * 100 if mid else None}

    def _fmt(self, key: str, g: dict) -> str:
        v = g.get(key)
        if v is None:
            return "–"
        return {
            "mid": lambda: _px(v), "iv": lambda: f"{v * 100:.1f}%", "delta": lambda: f"{v:+.2f}",
            "gamma": lambda: f"{v:.4f}", "theta": lambda: f"{v:+.2f}", "vega": lambda: f"{v:.2f}", "rho": lambda: f"{v:+.2f}",
            "oi": lambda: _compact(v), "vol": lambda: _compact(v), "be": lambda: _px(v),
            "be_pct": lambda: f"{v:+.1f}%", "lot": lambda: f"${v:,.0f}",
            "spread": lambda: _px(v), "spread_pct": lambda: f"{v:.1f}%", "spread_vol": lambda: f"{v:.1f}",
            "iv_ba": lambda: "/".join(f"{x * 100:.1f}" if x else "–" for x in v),
        }[key]()

    ROWS = [("mid", "mid"), ("spread", "spread"), ("spread_pct", ""), ("spread_vol", "spread σ"), ("iv", "IV"), ("iv_ba", "IV b/a"), ("delta", "Δ"), ("gamma", "Γ"), ("theta", "Θ /day"), ("vega", "vega"), ("rho", "ρ"),
            ("oi", "OI"), ("vol", "VOL"), ("be", "breakeven"), ("be_pct", ""), ("lot", "1 contract")]

    # (key, label, width); a narrow card drops the lowest CARD_H_KEEP first
    CARD_H = [("mid", "mid", 8), ("spread", "sprd", 7), ("spread_vol", "σ sprd", 7), ("iv", "IV", 7), ("iv_ba", "IV b/a", 11),
              ("delta", "Δ", 7), ("gamma", "Γ", 8), ("theta", "Θ/d", 7), ("vega", "vega", 6), ("rho", "ρ", 7), ("oi", "OI", 7),
              ("vol", "VOL", 7), ("be", "b/e", 8), ("be_pct", "", 7), ("lot", "1 lot", 9)]
    CARD_H_KEEP = {"iv_ba": 0, "be_pct": 1, "theta": 2, "vega": 3, "rho": 4, "oi": 5, "vol": 6, "be": 7, "lot": 8,
                   "gamma": 9, "spread_vol": 10, "delta": 11, "iv": 12, "spread": 13, "mid": 14}

    def _card_v(self, ch: O.Chain, r: O.Row, w: int) -> Text:
        gc, gp = self._greeks(ch, r, True), self._greeks(ch, r, False)
        out = Text(no_wrap=True)
        out.append(f" {_strike(r.strike)} ", _st(P.BG, P.ACCENT, True))
        out.append(f"  {ch.expiry.strftime('%d %b').lstrip('0')} · {ch.dte}d", _st(P.MUTED))
        out.append("\n\n")
        lab_w, col_w = w - 22, 11
        out.append(" " * lab_w + "CALL".rjust(col_w), _st(P.CALL, None, True))
        out.append("PUT".rjust(col_w), _st(P.PUT, None, True))
        out.append("\n")
        for key, lab in self.ROWS:
            out.append(lab.ljust(lab_w), _st(P.DIM))
            for g in (gc, gp):
                out.append(self._fmt(key, g).rjust(col_w), _st(P.MUTED if key in ("be_pct", "spread_pct") else P.TEXT))
            out.append("\n")
        return out

    def _card_h(self, ch: O.Chain, r: O.Row, w: int) -> Text:
        gc, gp = self._greeks(ch, r, True), self._greeks(ch, r, False)
        keys = [k[:3] for k in self.CARD_H]
        lead = 12
        while sum(k[2] for k in keys) + lead > w and len(keys) > 4:
            keys.remove(min(keys, key=lambda k: self.CARD_H_KEEP[k[0]]))
        out = Text(no_wrap=True)
        out.append("─" * w, _st(GUIDE))
        out.append("\n")
        out.append(f" {_strike(r.strike)} ".ljust(lead), _st(P.ACCENT, None, True))
        for _, lab, kw in keys:
            out.append(lab.rjust(kw), _st(P.DIM))
        out.append("\n")
        for name, g, col in (("CALL", gc, P.CALL), ("PUT", gp, P.PUT)):
            out.append(f" {name}".ljust(lead), _st(col, None, True))
            for key, _, kw in keys:
                out.append(self._fmt(key, g).rjust(kw), _st(P.MUTED if key == "be_pct" else P.TEXT))
            out.append("\n")
        return out


class OmonScreen(OptionsScreen):
    FUNC = "OMON"

    def make_body(self) -> Widget:
        return OmonBody(self, id="omon")

    def hints(self) -> list[tuple[str, str]]:
        return [("↑↓ j k", "strike"), ("[ ]", "expiry"), ("0", "ATM"), ("tab", "SKEW"),
                ("a-z", "command"), ("esc", "back")]

    def action_expiry(self, d: int) -> None:
        self.body.cursor_k = None  # new expiry: back to ATM
        super().action_expiry(d)


# ---------------------------------------------------------------- SKEW


def _smooth(vals: list[float]) -> list[float]:
    if len(vals) < 3:
        return vals
    return [vals[0]] + [0.25 * vals[i - 1] + 0.5 * vals[i] + 0.25 * vals[i + 1] for i in range(1, len(vals) - 1)] + [vals[-1]]


def _interp(xs: list[float], ys: list[float], x: float) -> float | None:
    if not xs or x < xs[0] or x > xs[-1]:
        return None
    for i in range(1, len(xs)):
        if x <= xs[i]:
            x0, x1 = xs[i - 1], xs[i]
            return ys[i - 1] + (ys[i] - ys[i - 1]) * ((x - x0) / (x1 - x0) if x1 > x0 else 0)
    return ys[-1]


def _strike_at_delta(ch: O.Chain, target: float, call: bool) -> tuple[float, float] | None:
    best = None
    for row in ch.rows:
        leg = row.call if call else row.put
        if leg is None or not leg.usable or leg.delta is None:
            continue
        d = abs(leg.delta - target)
        if best is None or d < best[0]:
            best = (d, row.strike, leg.iv)
    return (best[1], best[2]) if best and best[0] < 0.12 else None


class _Canvas:
    """Half-block pixel canvas: two pixels per cell vertically, plus per-cell glyph overlays."""

    def __init__(self, w: int, h: int) -> None:
        self.w, self.h = w, h
        self.px: dict[tuple[int, int], str] = {}
        self.shade: dict[tuple[int, int], str] = {}  # cell -> bg tint
        self.glyph: dict[tuple[int, int], tuple[str, str]] = {}

    def line(self, pts: list[tuple[int, int, str]]) -> None:
        """pts: (col, pixel row from top, colour), one per column; joins columns vertically."""
        prev = None
        for c, p, col in pts:
            if prev is not None and prev[0] == c - 1:
                a, b = sorted((prev[1], p))
                mid = (a + b) // 2
                for q in range(a, b + 1):
                    self.px[(c if q >= mid else c - 1, q) if p < prev[1] else (c if q <= mid else c - 1, q)] = col
            self.px[(c, p)] = col
            prev = (c, p)

    def render(self, guides: dict[int, str] | None = None) -> list[Text]:
        rows = []
        for r in range(self.h):
            t = Text(no_wrap=True)
            run, run_st = "", None
            for c in range(self.w):
                if (c, r) in self.glyph:
                    g, col = self.glyph[(c, r)]
                    ch_, st = g, _st(col, self.shade.get((c, r)))
                else:
                    a, b = self.px.get((c, 2 * r)), self.px.get((c, 2 * r + 1))
                    sh = self.shade.get((c, r))
                    if a and b:
                        ch_, st = ("█", _st(a)) if a == b else ("▀", _st(a, b))
                    elif a:  # line in the top half: the bottom half is under the curve, so shaded
                        ch_, st = "▀", _st(a, sh)
                    elif b:
                        ch_, st = "▄", _st(b)
                    elif sh:
                        ch_, st = " ", _st(None, sh)
                    elif guides and r in guides:
                        ch_, st = "─", _st(GUIDE)
                    else:
                        ch_, st = " ", _st()
                if st != run_st and run:
                    t.append(run, run_st)
                    run = ""
                run_st = st
                run += ch_
            if run:
                t.append(run, run_st)
            rows.append(t)
        return rows


class SkewBody(Widget, can_focus=True):
    def __init__(self, scr: "SkewScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        ch, note = scr.chain_for(scr.exp_i)
        out = Text(no_wrap=True, overflow="crop")
        out.append_text(scr.expiry_strip(w))
        out.append("\n\n")
        term_h = 7 if h >= 24 else 0
        plot_h = max(4, h - 3 - term_h - 1)
        if ch is None:
            out.append(f"  {note or 'loading…'}", _st(P.DIM))
            out.append("\n" * plot_h)
        else:
            out.append_text(self._smile(ch, w, plot_h))
        if term_h:
            out.append("\n")
            out.append_text(self._term(w, term_h))
        return crop(out, w)

    def _smile(self, ch: O.Chain, w: int, ph: int) -> Text:
        scr = self.scr
        curve = O.smile_curve(ch)
        out = Text(no_wrap=True)
        if len(curve) < 3:
            out.append("  too few clean strikes", _st(P.DIM))
            return out + Text("\n" * ph)
        spot = ch.spot
        cmp_ch = None
        if scr.compare is not None:
            cmp_ch, _ = scr.chain_for(scr.compare)

        def xv(k: float, s: float = spot) -> float:
            return (k / s - 1) * 100 if scr.moneyness else k

        ks = [k for k, _, _ in curve]
        ys = _smooth([v for _, v, _ in curve])
        xs = [xv(k) for k in ks]
        x0, x1 = xs[0], xs[-1]
        allv = list(ys)
        cmp_xy = None
        if cmp_ch is not None:
            cc = O.smile_curve(cmp_ch)
            if len(cc) >= 3:
                cmp_xy = ([xv(k, cmp_ch.spot) for k, _, _ in cc], _smooth([v for _, v, _ in cc]))
                allv += [v for x, v in zip(*cmp_xy) if x0 <= x <= x1]
        y0, y1 = min(allv), max(allv)
        pad = (y1 - y0) * 0.12 or 0.02
        y0, y1 = max(0.0, y0 - pad), y1 + pad
        axis_w = 7
        pw = max(10, w - axis_w)
        cv = _Canvas(pw, ph)
        py = ph * 2

        def col_x(c: int) -> float:
            return x0 + (x1 - x0) * c / (pw - 1)

        def cx(x: float) -> int:
            return max(0, min(pw - 1, round((x - x0) / (x1 - x0) * (pw - 1))))

        def pix(v: float) -> int:
            return max(0, min(py - 1, py - 1 - round((v - y0) / (y1 - y0) * (py - 1))))

        sx = xv(spot)
        if cmp_xy:
            pts = []
            for c in range(pw):
                v = _interp(cmp_xy[0], cmp_xy[1], col_x(c))
                if v is not None:
                    pts.append((c, pix(v), "#4b5363"))
            cv.line(pts)
        pts = []
        for c in range(pw):
            x = col_x(c)
            v = _interp(xs, ys, x)
            if v is None:
                continue
            colour = P.PUT if x < sx else P.CALL
            p = pix(v)
            pts.append((c, p, colour))
            tint = _lerp_hex(colour, P.PANEL, 0.9)
            for r in range(p // 2, ph):
                cv.shade[(c, r)] = tint
        cv.line(pts)

        def label(k: float, v: float, text: str, colour: str, marker: str) -> None:
            c, r = cx(xv(k)), pix(v) // 2
            cv.glyph[(c, r)] = (marker, colour)
            lr = r - 1 if r >= 1 else r + 1
            start = max(0, min(pw - len(text), c - len(text) // 2))
            if all((cc, lr) not in cv.glyph for cc in range(start, start + len(text))):
                for j, chr_ in enumerate(text):
                    cv.glyph[(start + j, lr)] = (chr_, colour)

        atm = O.atm_iv(ch)
        imin = min(range(len(ys)), key=lambda i: ys[i])
        if abs(xs[imin] - sx) > (x1 - x0) * 0.06:
            label(ks[imin], ys[imin], f"min {ys[imin] * 100:.0f}%", P.MUTED, "•")
        for target, is_call, name in ((-0.25, False, "25Δp"), (0.25, True, "25Δc")):
            got = _strike_at_delta(ch, target, is_call)
            if got and x0 <= xv(got[0]) <= x1:
                v = _interp(xs, ys, xv(got[0])) or got[1]
                label(got[0], v, f"{name} {got[1] * 100:.0f}%", P.CALL if is_call else P.PUT, "◆")
        if atm and x0 <= sx <= x1:
            label(spot, _interp(xs, ys, sx) or atm, f"ATM {atm * 100:.0f}%", P.ACCENT, "●")

        guides = {}
        for t in _ticks(y0, y1, 3)[:4]:
            guides[pix(t) // 2] = f"{t * 100:.0f}%"
        lines = cv.render(set(guides) and {r: "" for r in guides})
        for r, row in enumerate(lines):
            out.append_text(row)
            out.append(f" {guides[r]:>{axis_w - 1}}" if r in guides else " " * axis_w, _st(P.DIM))
            out.append("\n")
        axis = [" "] * pw
        for x in _ticks(x0, x1, max(2, pw // 24)):
            lab = (f"{x:+.0f}%" if round(x) else "0%") if scr.moneyness else _strike(round(x, 2))
            pos = min(pw - len(lab), max(0, cx(x) - len(lab) // 2))
            if all(a == " " for a in axis[max(0, pos - 2): pos + len(lab) + 2]):
                axis[pos: pos + len(lab)] = list(lab)
        out.append("".join(axis), _st(P.DIM))
        return out

    def _term(self, w: int, th: int) -> Text:
        scr = self.scr
        term = [(i, d, v) for i, d, v in scr.term() if v and d > 0]
        out = Text(no_wrap=True)
        title = Text(" TERM", _st(P.MUTED, None, True))
        loaded = sum(1 for _, _, v in scr.term() if v)
        if scr._term_picks and loaded < len(scr._term_picks):
            title.append(f"  {loaded}/{len(scr._term_picks)}", _st(P.DIM))
        out.append_text(title)
        out.append("\n")
        ph = th - 2
        if len(term) < 2:
            out.append("\n" * ph)
            return out
        lab_w = 7
        pw = max(10, w - 2 * lab_w)
        xs = [math.sqrt(d) for _, d, _ in term]
        vs = [v for _, _, v in term]
        x0, x1 = xs[0], xs[-1]
        lo, hi = min(vs), max(vs)
        pad = (hi - lo) * 0.15 or 0.01
        lo, hi = lo - pad, hi + pad
        py = ph * 2
        cv = _Canvas(pw, ph)

        def cx(x: float) -> int:
            return max(0, min(pw - 1, round((x - x0) / (x1 - x0) * (pw - 1)))) if x1 > x0 else 0

        def pix(v: float) -> int:
            return max(0, min(py - 1, py - 1 - round((v - lo) / (hi - lo) * (py - 1))))

        pts = []
        for c in range(pw):
            x = x0 + (x1 - x0) * c / (pw - 1)
            v = _interp(xs, vs, x)
            if v is not None:
                pts.append((c, pix(v), P.MUTED))
        cv.line(pts)
        sel = next(((x, d, v) for (i, d, v), x in zip(term, xs) if i == scr.exp_i), None)
        for x, v in ((xs[0], vs[0]), (xs[-1], vs[-1])):
            cv.glyph[(cx(x), pix(v) // 2)] = ("•", P.MUTED)
        if sel:
            cv.glyph[(cx(sel[0]), pix(sel[2]) // 2)] = ("●", P.ACCENT)
        rows = cv.render()
        first_r, last_r = pix(vs[0]) // 2, pix(vs[-1]) // 2
        for r, row in enumerate(rows):
            out.append(f"{vs[0] * 100:.0f}% ".rjust(lab_w) if r == first_r else " " * lab_w, _st(P.MUTED))
            out.append_text(row)
            out.append(f" {vs[-1] * 100:.0f}%".ljust(lab_w) if r == last_r else " " * lab_w, _st(P.MUTED))
            out.append("\n")
        axis = [" "] * pw
        marks = [(xs[0], f"{term[0][1]}d", P.DIM), (xs[-1], f"{term[-1][1]}d", P.DIM)]
        for x, lab, _ in marks:
            pos = min(pw - len(lab), max(0, cx(x) - len(lab) // 2))
            axis[pos: pos + len(lab)] = list(lab)
        line = Text(" " * lab_w, no_wrap=True)
        line.append("".join(axis), _st(P.DIM))
        if sel:
            lab = f"{sel[2] * 100:.0f}% · {sel[1]}d"
            pos = min(pw - len(lab), max(0, cx(sel[0]) - len(lab) // 2))
            line = Text(" " * lab_w, no_wrap=True)
            ax = "".join(axis)
            line.append(ax[:pos], _st(P.DIM))
            line.append(lab, _st(P.ACCENT, None, True))
            line.append(ax[pos + len(lab):], _st(P.DIM))
        out.append_text(line)
        return out


def _ticks(lo: float, hi: float, n: int) -> list[float]:
    span = hi - lo
    if span <= 0:
        return [lo]
    raw = span / max(1, n)
    mag = 10 ** math.floor(math.log10(raw))
    step = min((m * mag for m in (1, 2, 2.5, 5, 10) if m * mag >= raw), default=raw)
    t = math.ceil(lo / step) * step
    out = []
    while t <= hi + 1e-12:
        out.append(t)
        t += step
    return out


class SkewScreen(OptionsScreen):
    FUNC = "SKEW"
    BINDINGS = OptionsScreen.BINDINGS + [Binding("m", "moneyness", show=False), Binding("c", "compare", show=False)]

    def __init__(self, sec: D.Security) -> None:
        self.moneyness = True
        self.compare: int | None = None
        super().__init__(sec)

    def make_body(self) -> Widget:
        return SkewBody(self, id="skew")

    def body_keys(self) -> str:
        return "mc"

    def hints(self) -> list[tuple[str, str]]:
        return [("[ ]", "expiry"), ("c", "compare"), ("m", "strike/%"), ("tab", "OMON"), ("a-z", "command"),
                ("esc", "back")]

    def chips(self, room: int) -> Text:
        base = super().chips(room)
        if self.compare is not None and self.expiries:
            d = self.expiries[self.compare]
            base.append(" ")
            base.append_text(chip("vs", d.strftime("%d %b").lstrip("0"), P.MUTED))
        return base

    def action_moneyness(self) -> None:
        self.moneyness = not self.moneyness
        self.body.refresh()

    def action_compare(self) -> None:
        """Overlay the expiry about a month further out (or the next one) for comparison; again to clear."""
        if self.compare is not None or not self.expiries:
            self.compare = None
        else:
            cur = self.expiries[self.exp_i]
            later = [i for i, d in enumerate(self.expiries) if (d - cur).days >= 25]
            self.compare = later[0] if later else (self.exp_i - 1 if self.exp_i > 0 else None)
            if self.compare is not None:
                self.want_chain(self.compare)
        self.paint()
