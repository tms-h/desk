"""desk: a modern Bloomberg-lite terminal mock-up. Fake data only."""

from __future__ import annotations

import random
import time
from datetime import datetime, timedelta
from functools import partial
from zoneinfo import ZoneInfo

from rich.style import Style
from rich.text import Text
from textual import events, on
from textual.app import App, ComposeResult
from textual.binding import Binding
from textual.command import DiscoveryHit, Hit, Hits, Provider
from textual.containers import Horizontal, Vertical
from textual.screen import ModalScreen
from textual.suggester import SuggestFromList
from textual.theme import Theme
from textual.widget import Widget
from textual.widgets import Input, Static

from . import data as D
from . import palette as P
from .widgets import (
    ChartHeader,
    EcoCalendar,
    KeyStats,
    NewsFeed,
    PriceChart,
    TopStories,
    TopStrip,
    Watchlist,
    move_style,
    pct,
)

FUNCS = {
    "GP": "Price graph",
    "N": "News for security",
    "DES": "Description",
    "WEI": "World equity indices",
    "TOP": "Top stories",
    "ECO": "Economic calendar",
    "HELP": "Commands and keys",
}

ET = ZoneInfo("America/New_York")
CLOCKS = [("NY", ET), ("LDN", ZoneInfo("Europe/London")), ("HK", ZoneInfo("Asia/Hong_Kong")),
          ("PER", ZoneInfo("Australia/Perth")), ("SYD", ZoneInfo("Australia/Sydney"))]


def market_status(now_et: datetime) -> tuple[bool, str]:
    open_t = now_et.replace(hour=9, minute=30, second=0, microsecond=0)
    close_t = now_et.replace(hour=16, minute=0, second=0, microsecond=0)
    if now_et.weekday() < 5 and open_t <= now_et < close_t:
        left = close_t - now_et
        return True, f"closes in {left.seconds // 3600}h {left.seconds % 3600 // 60:02d}m"
    nxt = open_t if now_et < open_t and now_et.weekday() < 5 else open_t + timedelta(days=1)
    while nxt.weekday() >= 5:
        nxt += timedelta(days=1)
    return False, f"opens {nxt.strftime('%a')} 09:30 ET"


class Panel(Vertical):
    """Bordered box with a title; border lights up when something inside has focus."""

    def __init__(self, *children: Widget, title: str = "", **kw) -> None:
        super().__init__(*children, **kw)
        self.border_title = title


class StatusLine(Static):
    def on_mount(self) -> None:
        self.message = ""
        self.message_until = 0.0
        self.set_interval(1, self.refresh)

    def flash(self, msg: str) -> None:
        self.message = msg
        self.message_until = time.monotonic() + 4
        self.refresh()

    def render(self) -> Text:
        w = self.size.width
        now = datetime.now(ET)
        is_open, detail = market_status(now)
        left = Text()
        left.append(" ● ", Style(color=P.UP if is_open else P.DIM))
        left.append("NYSE OPEN" if is_open else "NYSE CLOSED", Style(color=P.TEXT, bold=True))
        left.append(f"  {detail}", Style(color=P.MUTED))
        if time.monotonic() < self.message_until:
            left.append("   ")
            left.append(self.message, Style(color=P.ACCENT))
        clocks = Text()
        for i, (lab, tz) in enumerate(CLOCKS):
            if i:
                clocks.append("   ")
            clocks.append(lab + " ", Style(color=P.DIM))
            clocks.append(datetime.now(tz).strftime("%H:%M:%S" if lab == "NY" else "%H:%M"), Style(color=P.TEXT))
        right = Text("SIMULATED · 15m delayed ", Style(color=P.DIM))
        free = w - left.cell_len - clocks.cell_len - right.cell_len
        if free < 4:  # drop secondary clocks when tight
            clocks = Text()
            clocks.append("NY ", Style(color=P.DIM))
            clocks.append(now.strftime("%H:%M:%S"), Style(color=P.TEXT))
            free = w - left.cell_len - clocks.cell_len - right.cell_len
        out = Text(no_wrap=True, overflow="crop")
        out.append_text(left)
        out.append(" " * max(1, free // 2))
        out.append_text(clocks)
        out.append(" " * max(1, free - free // 2))
        out.append_text(right)
        return out


# ---------------------------------------------------------------- modal function screens


class FuncScreen(ModalScreen):
    BINDINGS = [Binding("escape,q,enter", "dismiss", "Close")]

    def __init__(self, title: str, body: Text) -> None:
        super().__init__()
        self.title_text = title
        self.body = body

    def compose(self) -> ComposeResult:
        p = Panel(Static(self.body, id="func-body"), title=self.title_text, id="func-panel")
        p.border_subtitle = "esc to close"
        yield p


def wei_body() -> Text:
    t = Text(no_wrap=True)
    t.append(f" {'CODE':<8}{'NAME':<18}{'LAST':>12}{'CHG':>9}\n", Style(color=P.DIM))
    for ix in D.INDICES:
        t.append(f" {ix.code:<8}", Style(color=P.ACCENT, bold=True))
        t.append(f"{D.INDEX_NAMES[ix.code]:<18}", Style(color=P.TEXT))
        t.append(f"{ix.fmt.format(ix.last):>12}", Style(color=P.TEXT))
        t.append(f"{pct(ix.chg_pct):>9}\n", move_style(ix.chg_pct))
    return t


def des_body(s: D.Security) -> Text:
    t = Text()
    t.append(f" {s.name}\n", Style(color=P.TEXT, bold=True))
    t.append(f" {s.exchange} · {s.sector}\n\n", Style(color=P.MUTED))
    desc = D.DESCRIPTIONS.get(s.ticker, f"{s.name} is a placeholder company description in this mock-up.")
    t.append(f" {desc}\n\n", Style(color=P.TEXT))
    for k, v in (("Mkt cap", D.fmt_big(s.mkt_cap)), ("P/E", f"{s.pe:.1f}"), ("Avg vol", D.fmt_big(s.avg_volume))):
        t.append(f" {k:<10}", Style(color=P.DIM))
        t.append(f"{v}\n", Style(color=P.TEXT))
    return t


def help_body() -> Text:
    t = Text()
    t.append(" Commands  ", Style(color=P.DIM))
    t.append("[TICKER] [FUNC] [RANGE] <Enter>\n\n", Style(color=P.TEXT))
    for k, v in FUNCS.items():
        t.append(f" {k:<6}", Style(color=P.ACCENT, bold=True))
        t.append(f"{v}\n", Style(color=P.TEXT))
    t.append("\n e.g. ", Style(color=P.DIM))
    t.append("NVDA GP 6M", Style(color=P.TEXT))
    t.append("   TSLA N   WEI\n\n", Style(color=P.TEXT))
    for k, v in (("type", "any letter starts a command"), ("↑ ↓", "move in watchlist / news"),
                 ("1–5", "1D 5D 1M 6M 1Y"), ("tab", "next panel"), ("ctrl+p", "fuzzy search"),
                 ("esc", "back to watchlist"), ("ctrl+q", "quit")):
        t.append(f" {k:<8}", Style(color=P.MUTED))
        t.append(f"{v}\n", Style(color=P.TEXT))
    return t


# ---------------------------------------------------------------- fuzzy palette


class DeskCommands(Provider):
    def _entries(self):
        app: DeskApp = self.app  # type: ignore[assignment]
        for s in app.secs:
            yield f"{s.ticker} GP", f"{s.name} · price graph", f"{s.ticker} GP"
            yield f"{s.ticker} N", f"{s.name} · news", f"{s.ticker} N"
            yield f"{s.ticker} DES", f"{s.name} · description", f"{s.ticker} DES"
        for code, desc in FUNCS.items():
            yield code, desc, code
        for tf in D.TIMEFRAMES:
            yield f"GP {tf}", f"Chart range {tf}", f"GP {tf}"

    async def discover(self) -> Hits:
        app: DeskApp = self.app  # type: ignore[assignment]
        for code in ("WEI", "TOP", "ECO", "HELP"):
            yield DiscoveryHit(f"{code}", partial(app.run_command, code), help=FUNCS[code])
        for s in app.secs[:6]:
            yield DiscoveryHit(f"{s.ticker} GP", partial(app.run_command, f"{s.ticker} GP"), help=s.name)

    async def search(self, query: str) -> Hits:
        m = self.matcher(query)
        app: DeskApp = self.app  # type: ignore[assignment]
        for text, help_, cmd in self._entries():
            score = max(m.match(text), m.match(help_) * 0.8)
            if score > 0:
                yield Hit(score, m.highlight(text), partial(app.run_command, cmd), help=help_)


# ---------------------------------------------------------------- app


class DeskApp(App):
    CSS_PATH = "app.tcss"
    TITLE = "desk"
    COMMANDS = {DeskCommands}
    COMMAND_PALETTE_BINDING = "ctrl+p"
    BINDINGS = [
        Binding("1", "tf('1D')", show=False),
        Binding("2", "tf('5D')", show=False),
        Binding("3", "tf('1M')", show=False),
        Binding("4", "tf('6M')", show=False),
        Binding("5", "tf('1Y')", show=False),
        Binding("escape", "home", show=False),
        Binding("ctrl+q", "quit", show=False),
    ]

    def __init__(self, tick: bool = True) -> None:
        super().__init__()
        self.secs = D.load()
        self.sec = self.secs[0]
        self.tf = "1D"
        self.tick = tick
        self.rng = random.Random(1)

    def compose(self) -> ComposeResult:
        yield TopStrip(id="strip")
        with Horizontal(id="main"):
            with Vertical(id="left"):
                yield Panel(Watchlist(self.secs, id="watch"), title="WATCHLIST", id="watch-panel")
                yield Panel(EcoCalendar(id="eco"), title="ECO · today", id="eco-panel")
            with Vertical(id="centre"):
                yield Panel(ChartHeader(id="chart-head"), PriceChart(id="chart"), title="GP", id="chart-panel")
                yield Panel(KeyStats(id="stats"), title="KEY STATS", id="stats-panel")
            with Vertical(id="right"):
                yield Panel(NewsFeed(id="news"), title="NEWS", id="news-panel")
                yield Panel(TopStories(id="top"), title="TOP STORIES", id="top-panel")
        with Horizontal(id="cmdbar"):
            yield Static(id="loaded")
            suggestions = [f"{s.ticker} {f}" for s in self.secs for f in ("GP", "N", "DES")] + list(FUNCS)
            yield Input(placeholder="NVDA GP 6M   ·   TSLA N   ·   WEI   ·   HELP", id="cmd", select_on_focus=False,
                        suggester=SuggestFromList(suggestions, case_sensitive=False))
            yield Static(self._hints(), id="hints")
        yield StatusLine(id="status")

    def _hints(self) -> Text:
        t = Text(no_wrap=True)
        for k, v in (("↑↓", "select"), ("1-5", "range"), ("⇥", "panel"), ("^P", "search")):
            t.append(k, Style(color=P.TEXT))
            t.append(f" {v}   ", Style(color=P.DIM))
        return t

    def on_mount(self) -> None:
        self.register_theme(Theme(
            name="desk", primary=P.ACCENT, secondary=P.MUTED, accent=P.ACCENT, warning=P.ACCENT,
            error=P.DOWN, success=P.UP, foreground=P.TEXT, background=P.BG, surface=P.PANEL,
            panel=P.RAISED, dark=True,
            variables={"border": P.ACCENT, "border-blurred": P.BORDER, "input-selection-background": P.ACCENT_BG,
                       "footer-background": P.BG, "block-cursor-background": P.SELECT_BG, "block-cursor-foreground": P.ACCENT,
                       "block-cursor-blurred-background": P.SELECT_BG},
        ))
        self.theme = "desk"
        self.query_one("#watch").focus()
        self.load_security(self.sec)
        self._sync_width()
        if self.tick:
            self.set_interval(0.9, self._tick)

    def on_resize(self, _ev: events.Resize) -> None:
        self._sync_width()

    def _sync_width(self) -> None:
        w, h = self.size
        self.screen.set_class(w < 160, "-narrow")
        self.screen.set_class(h < 42, "-short")

    # -------- selection

    @on(Watchlist.Selected)
    def _selected(self, ev: Watchlist.Selected) -> None:
        self.load_security(ev.sec)

    def load_security(self, s: D.Security) -> None:
        self.sec = s
        for wid in ("#chart-head", "#chart", "#stats"):
            w = self.query_one(wid)
            w.sec = s
            if hasattr(w, "tf"):
                w.tf = self.tf
            w.refresh()
        self.query_one("#chart-panel").border_title = f"{s.ticker} GP"
        self.query_one("#news-panel").border_title = f"NEWS · {s.ticker}"
        self.query_one(NewsFeed).set_items(D.news_for(s))
        loaded = Text(no_wrap=True)
        loaded.append(f" {s.ticker} ", Style(color=P.BG, bgcolor=P.ACCENT, bold=True))
        loaded.append(" ❯", Style(color=P.ACCENT))
        self.query_one("#loaded", Static).update(loaded)

    def action_tf(self, tf: str) -> None:
        self.tf = tf
        self.load_security(self.sec)

    def action_home(self) -> None:
        inp = self.query_one("#cmd", Input)
        inp.value = ""
        self.query_one("#watch").focus()

    # -------- command line

    def on_key(self, ev: events.Key) -> None:
        if isinstance(self.focused, Input) or not ev.character or not ev.character.isalpha():
            return
        if isinstance(self.screen, ModalScreen):
            return
        inp = self.query_one("#cmd", Input)
        inp.focus()
        inp.insert_text_at_cursor(ev.character.upper())
        ev.stop()
        ev.prevent_default()

    @on(Input.Changed, "#cmd")
    def _upper(self, ev: Input.Changed) -> None:
        if ev.value != ev.value.upper():
            pos = ev.input.cursor_position
            ev.input.value = ev.value.upper()
            ev.input.cursor_position = pos

    @on(Input.Submitted, "#cmd")
    def _submit(self, ev: Input.Submitted) -> None:
        self.run_command(ev.value)
        ev.input.value = ""

    def run_command(self, raw: str) -> None:
        toks = raw.upper().split()
        status = self.query_one(StatusLine)
        if not toks:
            return
        tickers = {s.ticker: s for s in self.secs}
        if toks[0] in tickers:
            self.query_one(Watchlist).select_ticker(toks[0])
            toks = toks[1:] or ["GP"]
        func, args = toks[0], toks[1:]
        if func in D.TIMEFRAMES:
            func, args = "GP", [func]
        if func == "GP":
            if args and args[0] in D.TIMEFRAMES:
                self.action_tf(args[0])
            self.query_one("#watch").focus()
        elif func == "N":
            self.query_one(NewsFeed).focus()
        elif func == "TOP":
            self.query_one(NewsFeed).focus()
        elif func == "ECO":
            self.query_one("#watch").focus()
        elif func == "WEI":
            self.push_screen(FuncScreen("WEI · World equity indices", wei_body()))
        elif func == "DES":
            self.push_screen(FuncScreen(f"{self.sec.ticker} DES", des_body(self.sec)))
        elif func == "HELP":
            self.push_screen(FuncScreen("HELP", help_body()))
        else:
            status.flash(f"unknown command: {raw.strip()}")
            return
        status.flash(f"{self.sec.ticker} {func} {' '.join(args)}".strip())

    # -------- fake ticks

    def _tick(self) -> None:
        watch = self.query_one(Watchlist)
        for s in self.rng.sample(self.secs, 3):
            prev = s.prev_close
            new = s.last * (1 + self.rng.gauss(0, s.daily_vol * 0.03))
            d = 1 if new >= s.last else -1
            s.last = round(new, 2)
            s.chg_pct = (s.last / prev - 1) * 100
            for tf in D.TIMEFRAMES:
                s.series[tf][-1] = s.last
            watch.flash[s.ticker] = (time.monotonic(), d)
        watch.refresh()
        self.set_timer(0.75, watch.refresh)
        for wid in ("#chart-head", "#chart", "#stats"):
            self.query_one(wid).refresh()


def main() -> None:
    DeskApp().run()
