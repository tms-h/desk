"""desk: a modern Bloomberg-lite terminal mock-up. Fake data only."""

from __future__ import annotations

import math
import random
import time
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

from rich.style import Style
from rich.text import Text
from textual import events, on, work
from textual.app import App, ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal, Vertical, VerticalScroll
from textual.screen import ModalScreen
from textual.theme import Theme
from textual.widget import Widget
from textual.widgets import Input, Static

from . import data as D
from . import live as L
from . import palette as P
from . import expr as E
from . import sources as S
from .alerts import AlertsScreen
from .market import MARKET_FUNCS, open_market
from .research import OmonScreen, ResearchScreen, SkewScreen

from .research_fund import AnrScreen, DesScreen, EeScreen, FaScreen, HivgScreen

RESEARCH_SCREENS = {"OMON": OmonScreen, "SKEW": SkewScreen, "HIVG": HivgScreen, "DES": DesScreen,
                    "FA": FaScreen, "EE": EeScreen, "ANR": AnrScreen}
OPTION_FUNCS = ("OMON", "SKEW", "HIVG")
from . import rv as RV  # noqa: E402  phase 4 screens (FWD, ETF, ADR, ...)

RESEARCH_SCREENS.update(RV.SCREENS)
from .widgets import (
    ChartHeader,
    Completions,
    CursorList,
    EcoCalendar,
    HintFooter,
    KeyStats,
    NewsFeed,
    Pick,
    Portfolio,
    PriceChart,
    TopStories,
    TopStrip,
    Watchlist,
    WatchStrip,
    crop,
    fit,
    fmt_px,
    move_style,
    pct,
)

FUNCS = {
    "GP": "price graph",
    "N": "news for the loaded security",
    "DES": "description and fundamentals",
    "TOP": "top market news",
    "WEI": "world equity indices",
    "ECO": "economic calendar",
    "PORT": "portfolio",
    "OMON": "options monitor: chain with IV and greeks",
    "SKEW": "IV smile and term structure",
    "HIVG": "implied vs 20/60-day realised vol",
    "FA": "financial statements: income, balance sheet, cash flow",
    "EE": "earnings estimates and surprises",
    "ANR": "analyst ratings and price targets",
    "ALRT": "alerts: ALRT NVDA > 220, ALRT NVDA/AMD < 0.4, ALRT NVDA IV30 > 45; ALRT lists, ALRT DEL n",
    "LP": "launchpad: tile 2-4 views (LP SAVE name, LP name, LP ADD NVDA HIVG, LP CLOSE)",
    **RV.FUNCS,
    "ADD": "add the loaded security to the watchlist (saved)",
    "RM": "remove the loaded security from the watchlist (saved)",
    "HELP": "all keys and commands",
}
SEC_FUNCS = ("GP", "N", "DES", "OMON", "SKEW", "HIVG", "FA", "EE", "ANR") + RV.SEC_FUNCS
from . import layout as _LY  # noqa: E402

FUNCS.update(MARKET_FUNCS)
_LY.register_funcs(list(FUNCS) + list(RESEARCH_SCREENS))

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
    local = nxt.astimezone()  # the user's own clock (Perth: 21:30 AWST while the US is on daylight time)
    return False, f"opens {local.strftime('%a %H:%M')} {local.tzname()}"


def last_close(now_et: datetime) -> str:
    """Which session's close the quotes are from while the market is shut, e.g. 'Fri close'."""
    d = now_et
    if d.weekday() < 5 and (d.hour, d.minute) >= (16, 0):
        return f"{d.strftime('%a')} close"
    d -= timedelta(days=1)
    while d.weekday() >= 5:
        d -= timedelta(days=1)
    return f"{d.strftime('%a')} close"


def fuzzy(query: str, text: str) -> tuple[float, list[int]] | None:
    """Subsequence match; rewards word starts and runs. Returns (score, matched positions)."""
    q = query.lower().replace(" ", "")
    t = text.lower()
    if not q:
        return 0.0, []
    pos, score, prev, j = [], 0.0, -2, 0
    for i, ch in enumerate(t):
        if j < len(q) and ch == q[j]:
            bonus = 1.0
            if i == 0 or t[i - 1] in " ·/&":
                bonus += 4
            if i == prev + 1:
                bonus += 3
            score += bonus
            pos.append(i)
            prev = i
            j += 1
    if j < len(q):
        return None
    return score - pos[0] * 0.1, pos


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
        self.app._flash_msg = (msg, self.message_until)  # research screens show it too
        self.refresh()

    def render(self) -> Text:
        w = self.size.width
        now = datetime.now(ET)
        is_open, detail = market_status(now)
        left = Text()
        left.append(" ● ", Style(color=P.UP if is_open else P.DIM))
        left.append("NYSE OPEN" if is_open else "NYSE CLOSED", Style(color=P.TEXT, bold=True))
        if w >= 70:
            left.append(f"  {detail}", Style(color=P.MUTED))
        if time.monotonic() < self.message_until:
            left.append("   ")
            left.append(self.message, Style(color=P.ACCENT))
        right = self.app.data_label(w)
        for n_clocks in (5, 3, 1, 0):
            clocks = Text()
            for i, (lab, tz) in enumerate(CLOCKS[:n_clocks] if n_clocks != 3 else
                                         [CLOCKS[0], CLOCKS[2], CLOCKS[3]]):
                if i:
                    clocks.append("   ")
                clocks.append(lab + " ", Style(color=P.DIM))
                clocks.append(datetime.now(tz).strftime("%H:%M:%S" if lab == "NY" else "%H:%M"),
                              Style(color=P.TEXT))
            free = w - left.cell_len - clocks.cell_len - right.cell_len
            if free >= 4:
                break
        out = Text(no_wrap=True, overflow="crop")
        out.append_text(left)
        out.append(" " * max(1, free // 2))
        out.append_text(clocks)
        out.append(" " * max(1, free - free // 2))
        out.append_text(right)
        return crop(out, w)


# ---------------------------------------------------------------- modal screens


class FuncScreen(ModalScreen):
    BINDINGS = [Binding("escape,q,enter,question_mark", "dismiss", "Close")]

    def __init__(self, title: str, body: Text | Widget, width: int = 66) -> None:
        super().__init__()
        self.title_text = title
        self.body = body
        self.want_w = width

    def compose(self) -> ComposeResult:
        body = self.body if isinstance(self.body, Widget) else Static(self.body, id="func-body")
        p = Panel(VerticalScroll(body, id="func-scroll"), title=self.title_text, id="func-panel")
        p.border_subtitle = "esc close"
        yield p

    def on_mount(self) -> None:
        w, h = self.app.size
        panel = self.query_one("#func-panel")
        panel.styles.width = min(self.want_w, w - 4)
        panel.styles.max_height = h - 4


class PalList(Widget):
    def __init__(self, **kw) -> None:
        super().__init__(**kw)
        self.rows: list[tuple[str, str, list[int], list[int]]] = []
        self.cursor = 0
        self.searching = False

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        out = Text(no_wrap=True, overflow="crop")
        if not self.rows:
            out.append("  searching all symbols…" if self.searching else "  no matches", Style(color=P.DIM))
            return out
        start = max(0, self.cursor - h + 1)
        for i in range(start, min(len(self.rows), start + h)):
            cmd, desc, ch, dh = self.rows[i]
            sel = i == self.cursor
            bg = P.SELECT_BG if sel else None
            line = Text(style=Style(bgcolor=bg))
            line.append(" ▍" if sel else "  ", Style(color=P.ACCENT, bgcolor=bg))
            for j, c in enumerate(cmd):
                line.append(c, Style(color=P.ACCENT if j in ch else P.TEXT, bold=True, bgcolor=bg))
            d = fit(desc, max(0, w - line.cell_len - 4))
            line.append(" " * max(2, w - line.cell_len - len(d) - 1), Style(bgcolor=bg))
            for j, c in enumerate(d):
                line.append(c, Style(color=P.ACCENT if j in dh else P.DIM, bgcolor=bg))
            line.append(" ", Style(bgcolor=bg))
            out.append_text(line)
            out.append("\n")
        return crop(out, w)


class PaletteScreen(ModalScreen):
    """Fuzzy search over every security x function. One row per result."""

    BINDINGS = [
        Binding("escape", "dismiss", show=False),
        Binding("up,ctrl+k", "move(-1)", show=False, priority=True),
        Binding("down,ctrl+j", "move(1)", show=False, priority=True),
    ]

    def __init__(self, entries: list[tuple[str, str]]) -> None:
        super().__init__()
        self.entries = entries
        self._timer = None

    def search_done_key(self, key: str) -> None:
        q = self.query_one("#pal-in", Input).value
        if q.strip().upper() == key:
            if self.app.search_cache(q) is None:  # failed: stop the spinner
                self.query_one(PalList).searching = False
                self._failed = True
            self._search(q)

    def compose(self) -> ComposeResult:
        with Vertical(id="pal"):
            with Horizontal(id="pal-row"):
                yield Static(Text("❯ ", Style(color=P.ACCENT, bold=True)), id="pal-prompt")
                yield Input(placeholder="ticker, function or name…", id="pal-in", select_on_focus=False)
            yield Static(id="pal-rule")
            yield PalList(id="pal-list")
            yield Static(id="pal-foot")

    def on_mount(self) -> None:
        w, h = self.app.size
        pal = self.query_one("#pal")
        pal.styles.width = min(84, w - 4)
        self.max_rows = max(3, min(12, h - 10))
        self.query_one("#pal-rule", Static).update(Text("─" * 200, Style(color=P.BORDER)))
        foot = Text()
        for k, v in (("↑↓", "choose"), ("⏎", "run"), ("esc", "close")):
            foot.append(f" {k}", Style(color=P.TEXT, bold=True))
            foot.append(f" {v}  ", Style(color=P.DIM))
        self.query_one("#pal-foot", Static).update(foot)
        self._search("")
        self.query_one("#pal-in").focus()

    def _search(self, q: str) -> None:
        lst = self.query_one(PalList)
        remote: list = []
        if q.strip() and not self.app.demo:
            hits = self.app.search_cache(q)
            if hits is None and getattr(self, "_failed", False):
                self._failed, hits = False, []
            if hits is None:
                lst.searching = True
                if self._timer:
                    self._timer.stop()
                self._timer = self.set_timer(0.25, lambda: self.app.want_search(q))
            else:
                lst.searching = False
                remote = hits
        else:
            lst.searching = False
        if not q.strip():
            rows = [(c, d, [], []) for c, d in self.entries[:40]]
        else:
            scored = []
            for c, d in self.entries:
                m = fuzzy(q, c)
                if m:
                    scored.append((m[0] + 5, c, d, m[1], []))
                    continue
                m = fuzzy(q, d)
                if m:
                    scored.append((m[0], c, d, [], m[1]))
            scored.sort(key=lambda x: -x[0])  # stable: ties keep entry order (GP, N, DES)
            rows = [(c, d, ch, dh) for _, c, d, ch, dh in scored[:60]]
            have = {c.split()[0] for c, *_ in rows}
            for h in remote:  # every other listed symbol, from Yahoo search
                code = self.app.code_for(h.symbol)
                if code in have or h.symbol in have:
                    continue
                rows.append((f"{h.symbol} GP", f"{h.name} · {h.exchange}" +
                             (f" · {h.kind}" if h.kind not in ("Equity", "") else ""), [], []))
            if lst.searching and rows:
                rows.append(("", "searching all symbols…", [], []))
        lst.rows, lst.cursor = rows, 0
        lst.styles.height = max(1, min(len(rows), self.max_rows))
        lst.refresh()

    @on(Input.Changed, "#pal-in")
    def _changed(self, ev: Input.Changed) -> None:
        self._search(ev.value)

    def action_move(self, d: int) -> None:
        lst = self.query_one(PalList)
        if lst.rows:
            lst.cursor = (lst.cursor + d) % len(lst.rows)
            lst.refresh()

    @on(Input.Submitted, "#pal-in")
    def _run(self) -> None:
        lst = self.query_one(PalList)
        if lst.rows and lst.rows[lst.cursor][0]:
            self.dismiss(lst.rows[lst.cursor][0])


class CmdInput(Input):
    BINDINGS = [
        Binding("tab", "complete", show=False),
        Binding("up", "pick(-1)", show=False),
        Binding("down", "pick(1)", show=False),
    ]

    def action_complete(self) -> None:
        self.app.accept_completion()

    def action_pick(self, d: int) -> None:
        self.app.query_one(Completions).move(d)


def help_body() -> Text:
    t = Text()

    def head(s: str) -> None:
        t.append(f"\n {s}\n", Style(color=P.ACCENT, bold=True))

    def row(k: str, v: str) -> None:
        t.append(f"   {k:<14}", Style(color=P.TEXT, bold=True))
        t.append(f"{v}\n", Style(color=P.MUTED))

    t.append(" Every panel follows one loaded security, shown left of the command bar.\n",
             Style(color=P.DIM))
    head("Anywhere")
    row("a–z", "start typing a command (j/k move instead when on a list)")
    row("/", "focus the command bar, even for J… or K… tickers")
    row("1 2 3 4 5", "chart range 1D 5D 1M 6M 1Y")
    row("tab ⇧tab", "next / previous panel")
    row("[  ]", "previous / next view (narrow layouts)")
    row("ctrl+p", "fuzzy search every ticker and function")
    row("?", "this help")
    row("OMON SKEW", "full-screen research: esc back, tab swaps, [ ] expiry")
    row("HIVG", "implied vs realised vol (tab: SKEW)")
    row("GP A/B", "expression chart: GP NVDA/AMD, GP SPY-IVV, GP 2*XLK-QQQ (z vs 1Y)")
    row("ALRT", "alerts: ALRT NVDA > 220 · NVDA/AMD < 0.4 · NVDA IV30 > 45; ALRT lists, DEL n")
    row("LP", "launchpad: 2-4 views tiled, ctrl+arrows move, LP SAVE name / LP name")
    row("DES FA", "fundamentals; FA: [ ] statement, p annual/quarterly")
    row("EE ANR", "estimates; analyst ratings and targets (tab swaps)")
    row(" ".join(RV.FUNCS), "relative value: forwards, events, NAV, ADR, futures basis")
    row("EQS MOST GC", "market screens (and WIRP): esc back, tab cycles them")
    row("esc", "clear command, back to the watchlist")
    row("ctrl+q", "quit")
    head("Lists (watchlist, portfolio, news)")
    row("↑ ↓  j k", "move; the selection loads everywhere")
    row("↑ at top", "jump up to the market indices strip")
    row("⏎", "chart it (news: read the story)")
    head("Market strip")
    row("← →  h l", "select an index, FX, commodity or crypto")
    row("↓  ⏎", "back down to the watchlist")
    head("Command bar")
    row("⏎", "run;  tab completes;  ↑ ↓ pick a suggestion")
    head("Commands  [TICKER] FUNC [RANGE]")
    for k, v in FUNCS.items():
        row(k, v)
    t.append("\n   e.g.  ", Style(color=P.DIM))
    t.append("NVDA GP 6M    SPX N    TOP    WEI\n", Style(color=P.TEXT))
    return t


def wei_body(idx: list[D.Security]) -> Text:
    t = Text(no_wrap=True)
    t.append(f" {'CODE':<8}{'NAME':<18}{'LAST':>12}{'CHG':>9}\n", Style(color=P.DIM))
    for s in idx:
        t.append(f" {s.ticker:<8}", Style(color=P.ACCENT, bold=True))
        t.append(f"{s.name:<18}", Style(color=P.TEXT))
        t.append(f"{fmt_px(s):>12}", Style(color=P.TEXT))
        t.append(f"{pct(s.chg_pct):>9}\n", move_style(s.chg_pct))
    t.append("\n type the code (e.g. SPX) to chart it", Style(color=P.DIM))
    return t


def des_body(s: D.Security) -> Text:
    t = Text()
    t.append(f" {s.name}\n", Style(color=P.TEXT, bold=True))
    t.append(f" {s.exchange} · {s.sector}\n\n", Style(color=P.MUTED))
    desc = s.summary or D.DESCRIPTIONS.get(s.ticker, f"{s.name}: no description loaded.")
    if len(desc) > 600:
        desc = desc[:600].rsplit(" ", 1)[0] + " …"
    t.append(f" {desc}\n\n", Style(color=P.TEXT))
    if s.kind == "equity":
        for k, v in (("Mkt cap", D.fmt_big(s.mkt_cap)), ("P/E", f"{s.pe:.1f}"), ("Avg vol", D.fmt_big(s.avg_volume))):
            t.append(f" {k:<10}", Style(color=P.DIM))
            t.append(f"{v}\n", Style(color=P.TEXT))
    return t


# ---------------------------------------------------------------- app


class DeskApp(App):
    CSS_PATH = "app.tcss"
    TITLE = "desk"
    ENABLE_COMMAND_PALETTE = False
    AUTO_FOCUS = None
    BINDINGS = [
        Binding("1", "tf('1D')", show=False),
        Binding("2", "tf('5D')", show=False),
        Binding("3", "tf('1M')", show=False),
        Binding("4", "tf('6M')", show=False),
        Binding("5", "tf('1Y')", show=False),
        Binding("escape", "home", show=False),
        Binding("question_mark", "help", show=False),
        Binding("slash", "command", show=False),
        Binding("left_square_bracket", "view(-1)", show=False),
        Binding("right_square_bracket", "view(1)", show=False),
        Binding("ctrl+p", "palette", show=False, priority=True),
        Binding("ctrl+q", "quit", show=False, priority=True),
    ]

    def __init__(self, tick: bool = True, demo: bool = True) -> None:
        super().__init__()
        self.demo = demo
        self.extra: list[D.Security] = []  # portfolio names not on the watchlist
        self.eco_rows: list[tuple] = list(D.ECO) if demo else []  # ECO calendar rows (desk.eco.rows)
        self.eco_status = "" if demo else "loading"
        self.exprs: dict[str, D.Security] = {}  # GP NVDA/AMD and friends, by canonical text
        from . import store as _store

        self.alerts: list[dict] = _store.load_alerts()  # ALRT rules, saved in config.toml
        self._armed: dict[str, bool | None] = {}  # per rule text: True = fires on the next crossing
        self._alert_val: dict[str, float | None] = {}
        self._iv30: dict[str, tuple[float, float | None]] = {}  # symbol -> (monotonic time, atm 30d IV)
        self._iv30_inflight: set[str] = set()
        if demo:
            self.secs, self.idx = D.load()
        else:
            self._build_live()
            tick = False
        self.lookup = {s.ticker: s for s in self.secs + self.idx + self.extra}
        self.sec = self.secs[0]
        # live-mode state
        self.quotes_at: float = 0.0
        self.quote_err = ""
        self.btc_live = False
        self._hist_at: dict[tuple[str, str], float] = {}
        self._hist_inflight: set[tuple[str, str]] = set()
        self._hist_note: dict[tuple[str, str], str] = {}
        self._news: dict[str, tuple[float, list]] = {}
        self._news_inflight: set[str] = set()
        self._news_err: dict[str, str] = {}
        self._btc_paint = 0.0
        self._search: dict[str, list] = {}  # query (upper) -> [L.Hit]
        self._search_inflight: set[str] = set()
        self._names: dict[str, str] = {}  # yahoo symbol -> name from search
        self._cmd_timer = None
        self.tf = "1D"
        self.tick = tick
        self.rng = random.Random(1)
        self.news_mode = "sec"
        self.view = "GP"
        self.views: list[str] = []
        self.mode = "wide"

    # -------- layout

    def compose(self) -> ComposeResult:
        yield TopStrip(self.idx, id="strip")
        yield WatchStrip(self.secs, id="wstrip")
        with Horizontal(id="main"):
            with Vertical(id="left"):
                yield Panel(Watchlist(self.secs, id="watch"), title="WATCHLIST", id="watch-panel")
                yield Panel(Portfolio(self.lookup, id="port"), title="PORTFOLIO", id="port-panel")
                yield Panel(EcoCalendar(id="eco"), title="ECO · today", id="eco-panel")
            with Horizontal(id="work"):
                with Vertical(id="centre"):
                    yield Panel(ChartHeader(id="chart-head"), PriceChart(id="chart"), id="chart-panel")
                    yield Panel(KeyStats(id="stats"), title="KEY STATS", id="stats-panel")
                with Vertical(id="right"):
                    yield Panel(NewsFeed(id="news"), id="news-panel")
                    yield Panel(TopStories(id="top"), title="TOP STORIES", id="top-panel")
        yield Completions(id="complete")
        with Horizontal(id="cmdbar"):
            yield Static(id="loaded")
            yield CmdInput(placeholder="type a command:  NVDA GP 6M  ·  SPX N  ·  TOP  ·  ? help",
                           id="cmd", select_on_focus=False)
        yield HintFooter(id="hints")
        yield StatusLine(id="status")

    def on_mount(self) -> None:
        self.register_theme(Theme(
            name="desk", primary=P.ACCENT, secondary=P.MUTED, accent=P.ACCENT, warning=P.ACCENT,
            error=P.DOWN, success=P.UP, foreground=P.TEXT, background=P.BG, surface=P.PANEL,
            panel=P.RAISED, dark=True,
            variables={"border": P.ACCENT, "border-blurred": P.BORDER,
                       "input-selection-background": P.ACCENT_BG, "footer-background": P.BG,
                       "block-cursor-background": P.SELECT_BG, "block-cursor-foreground": P.ACCENT,
                       "block-cursor-blurred-background": P.SELECT_BG},
        ))
        self.theme = "desk"
        self.query_one(Completions).display = False
        self.load_security(self.sec)
        self._apply_layout()
        self.action_focus_list()
        if self.tick:
            self.set_interval(2.0, self._tick)
        if not self.demo:
            self.refresh_quotes()
            self.set_interval(60, self.refresh_quotes)
            self.set_interval(300, lambda: self._want_news(None, force=True))
            self._want_news(None)
            self.btc_stream()
            self._eco_items: list[dict] | None = None
            self.eco_rows, self.eco_status = [], "loading"
            self.query_one("#eco-panel").border_title = "ECO · loading"
            self._fetch_eco()
            self.set_interval(30 * 60, self._fetch_eco)
            self.set_interval(60, self._eco_rebuild)  # move the "now" line along
        # Resize events go to the Screen, not the App, so poll the size and re-run the
        # breakpoint layout once it settles (debounced: a compositor resize is a burst).
        self._laid_out_for = self.size
        self._pending_size = None
        self.set_interval(0.15, self._check_size)

    # -------- ECO (ForexFactory weekly calendar)

    @work(thread=True, group="eco")
    def _fetch_eco(self) -> None:
        from . import eco

        items, status = eco.fetch()
        self.call_from_thread(self._apply_eco, items, status)

    def _apply_eco(self, items, status: str) -> None:
        self._eco_items, self.eco_status = items, status
        self._eco_rebuild()

    def _eco_rebuild(self) -> None:
        from . import eco

        if self.demo:
            return
        items = getattr(self, "_eco_items", None)
        now = datetime.now().astimezone()
        self.eco_rows = eco.rows(items, now, now.tzinfo, min_impact=0) if items else []
        if not items:
            self.eco_status = self.eco_status if self.eco_status == "loading" else "no data"
        self.query_one("#eco-panel").border_title = "ECO" + self._eco_label()
        self.query_one("#eco").refresh()

    def _eco_label(self) -> str:
        st = getattr(self, "eco_status", "")
        if self.demo:
            return " · sample data"
        return {"": " · this week", "stale": " · stale", "no data": " · no data", "loading": " · loading"}.get(st, "")

    def _check_size(self) -> None:
        size = self.size
        if size == self._laid_out_for:
            self._pending_size = None
            return
        if size != self._pending_size:  # still changing: wait one more beat
            self._pending_size = size
            return
        self._laid_out_for = size
        self._pending_size = None
        self._apply_layout()

    def _apply_layout(self) -> None:
        prev_focus = self.focused
        W, H = self.size
        mode = "wide" if W >= 140 else "mid" if W >= 100 else "narrow"
        short = H < 32
        self.mode = mode
        chrome = 2 + (0 if short else 1) + (1 if mode == "narrow" else 0) + (1 if short else 3) + 2
        main_h = H - chrome
        stack = mode != "wide" and main_h >= 40
        if mode == "wide":
            self.views = []
        elif mode == "mid":
            self.views = [] if stack else ["GP", "N"]
        else:
            self.views = ["GP", "PORT"] if stack else ["GP", "N", "PORT"]
        if self.views and self.view not in self.views:
            self.view = "GP"
        view = self.view if self.views else None

        scr = self.screen
        for cls, on_ in (("-wide", mode == "wide"), ("-mid", mode == "mid"), ("-narrow", mode == "narrow"),
                         ("-short", short), ("-stack", stack)):
            scr.set_class(on_, cls)

        def show(sel: str, on_: bool) -> None:
            self.query_one(sel).display = on_

        left, right = self.query_one("#left"), self.query_one("#right")
        if mode == "wide":
            lw = 38 if W < 180 else 50 if W < 240 else 56
            rw = 40 if W < 180 else 56 if W < 240 else 64
        else:
            lw, rw = 38, 0
        left.styles.width = lw if not (mode == "narrow") else "1fr"
        right.styles.width = rw if mode == "wide" else "1fr"

        show("#wstrip", mode == "narrow")
        show("#left", mode != "narrow" or view == "PORT")
        show("#watch-panel", mode != "narrow")
        show("#work", not (mode == "narrow" and view == "PORT"))
        show("#centre", stack or mode == "wide" or view == "GP")
        show("#right", stack or mode == "wide" or view == "N")
        self.query_one("#work").styles.layout = "vertical" if stack else "horizontal"
        self.query_one("#centre").styles.height = "3fr" if stack else "1fr"
        right.styles.height = "2fr" if stack else "1fr"

        # left column: watchlist + portfolio fixed; ECO fills real spare room, else nothing
        watch_need, port_need = len(self.secs) + 3, Portfolio.content_rows(None) + 2
        lp_h = main_h
        watch_p, port_p = self.query_one("#watch-panel"), self.query_one("#port-panel")
        if mode == "narrow":
            watch_need = 0
        if lp_h >= watch_need + port_need + (6 if mode == "narrow" else 10):
            show("#eco-panel", True)
            watch_p.styles.height, port_p.styles.height = watch_need or None, port_need
        elif lp_h >= watch_need + port_need:
            show("#eco-panel", False)
            watch_p.styles.height, port_p.styles.height = watch_need or None, "1fr"
        else:
            show("#eco-panel", False)
            watch_p.styles.height, port_p.styles.height = "1fr", min(port_need, max(5, lp_h // 2))

        # centre: stats strip only when there is room for a real chart above it
        centre_w = (W - 2 - (lw if mode != "narrow" else 0) - (rw if mode == "wide" else 0)) - 4
        st = self.query_one(KeyStats)
        st.sec = self.sec
        stats_lines = st.lines_needed(max(20, centre_w))
        centre_h = main_h * 3 // 5 if stack else main_h
        show("#stats-panel", centre_h >= 22)
        self.query_one("#stats-panel").styles.height = stats_lines + 2

        # right: top stories only with room to spare
        right_h = main_h - centre_h if stack else main_h
        top_rows = 12 if right_h >= 50 else 7
        show("#top-panel", right_h >= 30)
        self.query_one("#top-panel").styles.height = top_rows + 2

        comp = self.query_one(Completions)
        comp.styles.width = min(70, W - 4)
        comp.styles.margin = (0, 0, (1 if short else 3) + 2 - (0 if short else 1), 2)
        self._titles()
        self._hints()
        self.call_after_refresh(self._fix_focus, prev_focus)

    @staticmethod
    def _hidden(w) -> bool:
        return w is None or any(not getattr(n, "display", True) for n in w.ancestors_with_self)

    def _fix_focus(self, prev) -> None:
        """If a layout change hid the focused panel, put focus back on the list (not wherever
        Textual's fallback landed, e.g. the market strip or the command bar)."""
        cmd = self.query_one("#cmd", Input)
        if self.focused is cmd and cmd.value:
            return
        if self._hidden(prev) or self._hidden(self.focused):
            self.action_focus_list()

    def _tab_title(self, active: str, label: str) -> str:
        if active not in self.views:
            return label
        parts = []
        for v in self.views:
            if v == active:
                parts.append(f"[b {P.ACCENT}]{label}[/]")
            else:
                parts.append(f"[{P.DIM}]{v}[/]")
        return f"[{P.GRID}] │ [/]".join(parts) + f"[{P.DIM}]   [ ][/]"

    def _titles(self) -> None:
        t = self.sec.ticker
        news_label = "TOP · market" if self.news_mode == "top" else f"NEWS · {t}"
        self.query_one("#chart-panel").border_title = self._tab_title("GP", f"{t} GP")
        self.query_one("#news-panel").border_title = self._tab_title("N", news_label)
        self.query_one("#port-panel").border_title = self._tab_title("PORT", "PORTFOLIO")

    # -------- hints

    def on_descendant_focus(self, _ev) -> None:
        self._hints()

    def _hints(self) -> None:
        f = self.focused
        tail = [("?", "help"), ("^P", "search")]
        view = [("[ ]", "view")] if self.views else []
        if isinstance(f, Input):
            mode, h = "CMD", [("⏎", "run"), ("tab", "complete"), ("↑↓", "pick"), ("esc", "cancel"),
                              ("GP N DES OMON SKEW LP EQS MOST TOP", "functions")]
        elif isinstance(f, TopStrip):
            mode, h = "MARKETS", [("←→ h l", "index"), ("↓ ⏎", "watchlist"), ("1-5", "range"),
                                  ("N⏎", "its news"), ("TOP⏎", "top news")] + view + tail
        elif isinstance(f, WatchStrip):
            mode, h = "WATCH", [("←→ j k", "ticker"), ("↑", "indices"), ("1-5", "range")] + view + \
                [("/", "command")] + tail
        elif isinstance(f, NewsFeed):
            mode, h = "NEWS", [("↑↓ j k", "story"), ("⏎", "read"), ("esc", "back")] + view + \
                [("tab", "panel")] + tail
        elif isinstance(f, Portfolio):
            mode, h = "PORT", [("↑↓ j k", "position"), ("⏎", "chart")] + view + [("tab", "panel")] + tail
        else:
            mode, h = "WATCH", [("↑↓ j k", "ticker"), ("↑ at top", "indices"), ("1-5", "range")] + view + \
                [("tab", "panel"), ("a-z", "command"), ("/", "cmd w/ j k")] + tail
        self.query_one(HintFooter).show(mode, h)

    # -------- selection

    @on(Pick)
    def _picked(self, ev: Pick) -> None:
        self.load_security(ev.sec)

    def load_security(self, s: D.Security) -> None:
        self.sec = s
        self.news_mode = "sec"
        for wid in ("#chart-head", "#chart", "#stats"):
            w = self.query_one(wid)
            w.sec = s
            if hasattr(w, "tf"):
                w.tf = self.tf
            w.refresh()
        if self.demo:
            self.query_one(NewsFeed).set_items(D.news_for(s.legs[0][1] if s.kind == "expr" else s))
        else:
            self._want_history(s, self.tf)
            self._want_info(s)
            key = self._news_key(s)
            cached = self._news.get(key)
            self.query_one(NewsFeed).set_items(cached[1] if cached else [])
            self._want_news(key)
            self._notes()
        self.query_one(Watchlist).sync(s)
        for wid in (TopStrip, WatchStrip, Portfolio):
            self.query_one(wid).refresh()
        loaded = Text(no_wrap=True)
        loaded.append(f" {s.ticker} ", Style(color=P.BG, bgcolor=P.ACCENT, bold=True))
        loaded.append(" ❯", Style(color=P.ACCENT))
        self.query_one("#loaded", Static).update(loaded)
        self._titles()

    def action_tf(self, tf: str) -> None:
        self.tf = tf
        self.load_security(self.sec)

    def action_focus_list(self) -> None:
        if self.mode == "narrow":
            self.query_one(WatchStrip).focus()
        else:
            self.query_one(Watchlist).focus()

    def action_focus_strip(self) -> None:
        self.query_one(TopStrip).enter()

    def action_home(self) -> None:
        self.query_one("#cmd", Input).value = ""
        self.query_one(Completions).set_items([])
        if self.views:
            self.view = "GP"
            self._apply_layout()
        self.action_focus_list()

    def action_command(self) -> None:
        self.query_one("#cmd").focus()

    def action_help(self) -> None:
        self.push_screen(FuncScreen("HELP · keys and commands", help_body(), width=78))

    def action_view(self, d: int) -> None:
        if not self.views:
            return
        i = (self.views.index(self.view) + d) % len(self.views)
        self.set_view(self.views[i])

    def set_view(self, v: str) -> None:
        if self.views and v in self.views:
            self.view = v
            self._apply_layout()
        target = {"GP": None, "N": NewsFeed, "PORT": Portfolio}.get(v)
        if target is not None:
            self.query_one(target).focus()
        else:
            self.action_focus_list()

    def open_story(self, item) -> None:
        src, age, head, sent = item
        body = Text()
        body.append(f" {head}\n\n", Style(color=P.TEXT, bold=True))
        body.append(f" {src} · {D.fmt_age(age)} ago · {self.sec.ticker}\n\n", Style(color=P.DIM))
        body.append(" (Full story text isn't fetched: headlines only.)\n" if not self.demo else
                    " (Story text would load here. This is a look-and-feel mock with no data feed.)\n",
                    Style(color=P.MUTED))
        self.push_screen(FuncScreen(f"{src} · story", body))

    # -------- palette

    def palette_entries(self) -> list[tuple[str, str]]:
        out = []
        for s in self.secs + self.idx + self.extra:
            out.append((f"{s.ticker} GP", f"{s.name} · price graph"))
            out.append((f"{s.ticker} N", f"{s.name} · news"))
            if s.kind == "equity":
                out.append((f"{s.ticker} DES", f"{s.name} · description"))
        for k, v in FUNCS.items():
            out.append((k, v))
        for tf in D.TIMEFRAMES:
            out.append((f"GP {tf}", f"chart range {tf}"))
        return out

    def action_palette(self) -> None:
        if isinstance(self.screen, ModalScreen):
            return

        def done(cmd: str | None) -> None:
            if cmd:
                self.run_command(cmd)

        self.push_screen(PaletteScreen(self.palette_entries()), done)

    # -------- command line

    def on_key(self, ev: events.Key) -> None:
        f = self.focused
        if isinstance(f, Input) or isinstance(self.screen, (ModalScreen, ResearchScreen, AlertsScreen)):
            return  # research screens route their own keys
        ch = ev.character
        cmd = self.query_one("#cmd", Input)
        if cmd.value:
            # Typing faster than focus moves: keep feeding the command bar until it has focus.
            if ev.key == "enter":
                ev.stop()
                cmd.focus()
                self.post_message(Input.Submitted(cmd, cmd.value))
                return
            if ev.key == "backspace":
                ev.stop()
                cmd.focus()
                cmd.action_delete_left()
                return
            if ch and ch.isprintable():
                ev.stop()
                ev.prevent_default()
                cmd.focus()
                cmd.insert_text_at_cursor(ch.upper())
                return
        if not ch:
            return
        if not cmd.value:
            if isinstance(f, (CursorList, WatchStrip)) and ch in "jk":
                f.action_move(1 if ch == "j" else -1)
                ev.stop()
                return
            if isinstance(f, (TopStrip, WatchStrip)) and ch in "hl":
                f.action_move(1 if ch == "l" else -1)
                ev.stop()
                return
            if isinstance(f, TopStrip) and ch == "j":
                self.action_focus_list()
                ev.stop()
                return
        if ch.isalpha():
            cmd.focus()
            cmd.insert_text_at_cursor(ch.upper())
            ev.stop()
            ev.prevent_default()

    def _completions(self, raw: str) -> list[tuple[str, str, list[int]]]:
        up = raw.upper()
        toks = up.split()
        if not toks:
            return []
        new_tok = up.endswith(" ")
        out: list[tuple[float, str, str, list[int]]] = []

        def prefix_hits(full: str, typed: str, offset: int = 0) -> list[int] | None:
            return list(range(offset, offset + len(typed))) if full.startswith(typed) else None

        if len(toks) == 1 and not new_tok:
            q = toks[0]
            for k, v in FUNCS.items():
                h = prefix_hits(k, q)
                if h is not None:
                    out.append((3, k, v, h))
            for s in self.secs + self.idx:
                h = prefix_hits(s.ticker, q)
                if h is not None:
                    out.append((2, s.ticker, f"{s.name} · load it", h))
                elif len(q) >= 2 and s.name.upper().startswith(q):
                    out.append((1, s.ticker, f"{s.name} · load it", []))
            for tf in D.TIMEFRAMES:
                h = prefix_hits(tf, q)
                if h is not None:
                    out.append((1, tf, f"chart range {tf}", h))
            if len(q) >= 2 and not self.demo:
                hits = self.search_cache(q)
                if hits is None:
                    if self._cmd_timer:
                        self._cmd_timer.stop()
                    self._cmd_timer = self.set_timer(0.25, lambda q=q: self.want_search(q))
                else:
                    have = {c for _, c, _, _ in out}
                    for n, hit in enumerate(hits):
                        code = self.code_for(hit.symbol)
                        if code in have or hit.symbol in have:
                            continue
                        h = prefix_hits(hit.symbol, q)
                        out.append((0.5 - n * 0.01, hit.symbol, f"{hit.name} · {hit.exchange}", h or []))
        else:
            head = toks[0]
            typed = "" if new_tok else toks[-1]
            done = toks if new_tok else toks[:-1]
            if head in self.lookup and len(done) == 1:
                s = self.lookup[head]
                for n, k in enumerate(SEC_FUNCS):
                    if s.kind == "index" and k in ("DES", "FA", "EE", "ANR"):
                        continue
                    h = prefix_hits(k, typed, len(head) + 1)
                    if h is not None:
                        out.append((3 - n * 0.1, f"{head} {k}", f"{FUNCS[k]} · {s.name}", h))
            elif done and done[-1] == "GP":
                for tf in D.TIMEFRAMES:
                    h = prefix_hits(tf, typed, len(" ".join(done)) + 1)
                    if h is not None:
                        out.append((3, " ".join(done + [tf]), f"chart range {tf}", h))
        out.sort(key=lambda x: (-x[0], x[1]))
        return [(c, d, h) for _, c, d, h in out[:12]]

    @on(Input.Changed, "#cmd")
    def _changed(self, ev: Input.Changed) -> None:
        if ev.value != ev.value.upper():
            pos = ev.input.cursor_position
            ev.input.value = ev.value.upper()
            ev.input.cursor_position = pos
            return
        self.query_one(Completions).set_items(self._completions(ev.value))

    def accept_completion(self) -> None:
        c = self.query_one(Completions).current()
        if c:
            inp = self.query_one("#cmd", Input)
            inp.value = c + " "
            inp.cursor_position = len(inp.value)

    @on(Input.Submitted, "#cmd")
    def _submit(self, ev: Input.Submitted) -> None:
        comp = self.query_one(Completions)
        alt = comp.current()
        toks = ev.value.upper().split()
        if toks and alt and self.resolve(toks[0]) is None and toks[0] not in FUNCS and len(toks) == 1:
            hits = self.search_cache(toks[0])
            # "FIGMA" is a name, not a symbol: take the search pick unless the typed text is itself a listed symbol
            if hits is not None and not any(h.symbol == toks[0] for h in hits):
                self.run_command(alt)
                ev.input.value = ""
                comp.set_items([])
                return
        if not self.run_command(ev.value, quiet_fail=bool(alt)) and alt:
            self.run_command(alt)
        ev.input.value = ""
        comp.set_items([])

    def run_command(self, raw: str, quiet_fail: bool = False) -> bool:
        toks = raw.upper().split()
        status = self.query_one(StatusLine)
        if not toks:
            self.action_focus_list()
            return True
        if toks[0] == "WATCH" and toks[1:2] in (["ADD"], ["RM"]):
            toks = toks[1:]
        if toks[0] == "LP":
            self.open_launchpad(raw)
            return True
        if toks[0] == "ALRT":
            msg = self.alert_command(raw)
            if msg:
                status.flash(msg)
            return True
        legs = [t for t in toks if t != "GP" and t not in D.TIMEFRAMES]
        if legs and any(c in "".join(legs) for c in "/*+()") and not E.is_expression(" ".join(legs)):
            try:
                E.parse(" ".join(legs))
                status.flash("expression needs a ticker and an operator: GP NVDA/AMD")
            except E.ExprError as e:
                status.flash(f"expression: {e}  ·  e.g. GP NVDA/AMD  GP SPY-IVV  GP 2*XLK-QQQ")
            return True
        if legs and E.is_expression(" ".join(legs)):  # GP NVDA/AMD, SPY-IVV, 2*XLK-QQQ 1Y
            try:
                ex = self.ensure_expression(" ".join(legs))
            except E.ExprError as e:
                status.flash(f"expression: {e}")
                return True
            tf = next((t for t in toks if t in D.TIMEFRAMES), None)
            if tf:
                self.tf = tf
            self.load_security(ex)
            self.set_view("GP")
            status.flash(f"{ex.ticker}  {ex.name}")
            return True
        sec = self.resolve(toks[0])
        if sec is None and self.looks_like_symbol(toks[0], toks[1:]):
            sec = self.ensure_security(toks[0])
        if sec is not None:
            self.load_security(sec)
            toks = toks[1:] or ["GP"]
        func, args = toks[0], toks[1:]
        if func in D.TIMEFRAMES:
            func, args = "GP", [func]
        if func == "GP":
            if args and args[0] in D.TIMEFRAMES:
                self.action_tf(args[0])
            self.set_view("GP")
            if self.sec in self.idx:
                self.action_focus_strip()
        elif func == "N":
            self.load_security(self.sec)
            self.set_view("N" if "N" in self.views else "GP")
            self.query_one(NewsFeed).focus()
        elif func == "TOP":
            self.news_mode = "top"
            if self.demo:
                self.query_one(NewsFeed).set_items([(s, a, h, None) for s, a, h in D.TOP_STORIES])
            else:
                cached = self._news.get("__market__")
                self.query_one(NewsFeed).set_items(cached[1] if cached else [])
                self._want_news(None)
                self._notes()
            self._titles()
            self.set_view("N" if "N" in self.views else "GP")
            self.query_one(NewsFeed).focus()
        elif func == "PORT":
            self.set_view("PORT")
            self.query_one(Portfolio).focus()
        elif func == "WEI":
            self.push_screen(FuncScreen("WEI · world equity indices", wei_body(self.idx)))
        elif func == "DES" and self.sec.kind == "index":
            self.push_screen(FuncScreen(f"{self.sec.ticker} DES", des_body(self.sec)))
        elif func == "ECO":
            eco = EcoCalendar(id="eco-modal", min_impact=0)
            eco.styles.height = max(3, min(len(self.eco_rows) + 1, self.size.height - 8))
            self.push_screen(FuncScreen(f"ECO · economic calendar{self._eco_label()}", eco, width=78))
        elif func in RESEARCH_SCREENS:
            if func in RV.SCREENS:
                if RV.SCREENS[func].OPTIONS and self.sec.kind != "equity" and self.sec.yahoo not in ("^GSPC", "^NDX"):
                    status.flash(f"{self.sec.ticker} has no listed options here (stocks, ETFs, SPX, NDX)")
                    return True
                self.open_research(func, self.sec)
                status.flash(f"{self.sec.ticker} {func}")
                return True
            if func not in OPTION_FUNCS and self.sec.kind != "equity":
                status.flash(f"{self.sec.ticker} has no company fundamentals")
                return True
            if func in ("OMON", "SKEW") and self.sec.kind != "equity" and self.sec.yahoo not in ("^GSPC", "^NDX"):
                status.flash(f"{self.sec.ticker} has no listed options here (stocks, ETFs, SPX, NDX)")
                return True
            self.open_research(func, self.sec)
        elif func in MARKET_FUNCS:
            open_market(self, func)
            return True
        elif func == "ADD":
            self.watch_add(self.sec)
            return True
        elif func == "RM":
            self.watch_rm(self.sec)
            return True
        elif func == "HELP":
            self.action_help()
        else:
            if not quiet_fail:
                status.flash(f"unknown command: {raw.strip()}  (? for help)")
            return False
        status.flash(f"{self.sec.ticker} {func} {' '.join(args)}".strip())
        return True

    # -------- any symbol: lookup, on-the-fly securities, Yahoo search, watchlist edits

    def market_open(self) -> bool:
        return market_status(datetime.now(ET))[0]

    def quotes_tag(self) -> str:
        """'' while the US is open, else e.g. 'Fri close' (wide after-hours spreads are normal then)."""
        now = datetime.now(ET)
        return "" if market_status(now)[0] else last_close(now)

    def open_launchpad(self, raw: str = "LP") -> None:
        from . import layout as LY
        from . import store
        from .launchpad import LaunchpadScreen

        op = LY.parse_lp_command(raw)
        name = op[1] if op[0] == "load" and op[1] else "default"
        specs = store.load_layouts().get(name) or LY.DEFAULT_LAYOUT
        scr = LaunchpadScreen(name, specs)
        self.query_one("#cmd", Input).value = ""
        self.action_focus_list()
        self.push_screen(scr)
        if op[0] not in ("load", "none"):
            self.call_after_refresh(scr.command, raw)

    def open_research(self, func: str, sec: D.Security, switch: bool = False) -> None:
        scr = RESEARCH_SCREENS[func](sec)
        if isinstance(self.screen, ResearchScreen):
            self.switch_screen(scr)
        else:
            self.query_one("#cmd", Input).value = ""
            self.action_focus_list()  # what esc comes back to (not the command bar)
            self.push_screen(scr)

    def run_from_research(self, raw: str) -> None:
        """A command typed on a research screen. Another research function swaps screens in place;
        anything else goes back to the dashboard and runs there."""
        toks = raw.upper().split()
        if toks and toks[-1] in RESEARCH_SCREENS and len(toks) <= 2:
            sec = self.sec
            if len(toks) == 2:
                sec = self.resolve(toks[0]) or (self.ensure_security(toks[0])
                                                 if self.looks_like_symbol(toks[0], []) else None)
                if sec is None:
                    self.screen.flash(f"unknown symbol {toks[0]}")
                    return
                self.load_security(sec)
            self.switch_screen(RESEARCH_SCREENS[toks[-1]](sec))
            return
        while isinstance(self.screen, ResearchScreen):
            self.pop_screen()
        self.call_after_refresh(self.run_command, raw)

    def code_for(self, symbol: str) -> str:
        sym = symbol.upper()
        for s in self.lookup.values():
            if s.yahoo and s.yahoo.upper() == sym:
                return s.ticker
        code = L.display_code(sym)
        taken = self.lookup.get(code)
        return code if taken is None or (taken.yahoo or "").upper() == sym else sym

    def resolve(self, tok: str) -> D.Security | None:
        tok = tok.upper()
        if tok in self.lookup:
            return self.lookup[tok]
        for s in self.lookup.values():
            if s.yahoo and s.yahoo.upper() == tok:
                return s
        return None

    def looks_like_symbol(self, tok: str, rest: list[str]) -> bool:
        import re

        if self.demo or tok in FUNCS or tok in D.TIMEFRAMES or not re.fullmatch(r"[A-Z0-9^][A-Z0-9.\-=^]{0,14}", tok):
            return False
        return True

    def ensure_expression(self, text: str) -> D.Security:
        """An expression over tickers as a chartable security: legs quote and chart like any symbol,
        the expression's last, change and history are computed from them."""
        node = E.parse(text)
        canon = E.to_text(node)
        if canon in self.exprs:
            return self.exprs[canon]
        legs = []
        for sym in E.symbols(node):
            leg = self.resolve(sym) or (self.ensure_security(sym) if self.looks_like_symbol(sym, []) else None)
            if leg is None:
                raise E.ExprError(f"unknown symbol {sym}")
            legs.append((sym, leg))
        kind = {"/": "ratio", "-": "spread", "+": "sum", "*": "product"}.get(node[1] if node[0] == "bin" else "", "")
        s = D.Security(canon, kind or "expression", "", 0.0, 0.0, 0, 0, 0, 0, "", 0.01, kind="expr", yahoo="",
                       has_quote=False)
        s.expr_node, s.legs, s.z = node, legs, (None, None, None)
        s.sector = "legs " + " ".join(sym for sym, _ in legs)
        self.exprs[canon] = s
        self._expr_quote(s)
        if self.demo:  # synthetic legs share their bar grid: combine bar by bar
            for tf in D.TIMEFRAMES:
                ser = {sym: leg.series.get(tf) or [] for sym, leg in legs}
                n = min(len(v) for v in ser.values())
                vals = [E.evaluate(node, {k: v[i] for k, v in ser.items()}) for i in range(n)]
                s.series[tf] = [v for v in vals if v is not None]
                s.volumes[tf] = [0.0] * len(s.series[tf])
            s.z = E.zscore(s.series.get("1Y") or [])
        return s

    # -------- alerts (ALRT)

    def alert_command(self, raw: str) -> str:
        """Run an ALRT command; returns the message to flash."""
        from . import store

        op = E.parse_alrt_command(raw)
        msg = ""
        if op[0] == "error":
            return op[1]
        if op[0] == "add":
            a = op[1]
            a["fired"] = ""
            if a["field"] == "PX" and self.alert_security(a) is None:
                return f"unknown symbol in {a['expr']}"
            if a["field"] == "IV30" and self.resolve(a["expr"]) is None and not self.looks_like_symbol(a["expr"], []):
                return f"unknown symbol {a['expr']}"
            text = E.alert_text(a)
            if any(E.alert_text(b) == text for b in self.alerts):
                msg = f"already set: {text}"
            else:
                self.alerts.append(a)
                store.save_alerts(self.alerts)
                self.check_alerts()
                msg = f"alert set: {text}  ·  fires once per crossing"
        elif op[0] == "del":
            if not 1 <= op[1] <= len(self.alerts):
                return f"no alert {op[1]}  ·  {len(self.alerts)} set"
            a = self.alerts.pop(op[1] - 1)
            self._armed.pop(E.alert_text(a), None)
            store.save_alerts(self.alerts)
            msg = f"deleted: {E.alert_text(a)}"
        elif op[0] == "clear":
            n = len(self.alerts)
            self.alerts.clear()
            self._armed.clear()
            store.save_alerts(self.alerts)
            msg = f"deleted {n} alerts"
        self.open_alerts()
        return msg

    def open_alerts(self) -> None:
        if isinstance(self.screen, AlertsScreen):
            self.screen.repaint()
            return
        self.query_one("#cmd", Input).value = ""
        self.action_focus_list()
        self.push_screen(AlertsScreen())

    def alert_security(self, a: dict) -> D.Security | None:
        """The security (or expression) whose last price a PX rule watches."""
        try:
            if E.is_expression(a["expr"]):
                return self.ensure_expression(a["expr"])
        except E.ExprError:
            return None
        sym = a["expr"]
        return self.resolve(sym) or (self.ensure_security(sym) if self.looks_like_symbol(sym, []) else None)

    def alert_value(self, a: dict) -> float | None:
        if a["field"] == "IV30":
            return self._iv30_value(a["expr"])
        s = self.alert_security(a)
        return s.last if s is not None and (s.has_quote or self.demo) else None

    def alert_state(self, a: dict) -> tuple[float | None, bool | None]:
        """(current value, armed) as of the last check."""
        k = E.alert_text(a)
        return self._alert_val.get(k), self._armed.get(k)

    def alert_history(self, a: dict) -> tuple[list[float], list, str]:
        """What the ALRT screen charts under the selected rule: 6M of the price or expression, or
        the recorded IV30 history."""
        if a["field"] == "IV30":
            from datetime import date as _date

            from . import record as R

            if self.demo:
                rnd = random.Random(a["expr"])
                days = [datetime.now() - timedelta(days=60 - i) for i in range(60)]
                return [0.4 + 0.04 * math.sin(i / 7) + rnd.gauss(0, 0.005) for i in range(60)], days, "6M"
            s = self.resolve(a["expr"])
            rows = [(d, v) for d, v, _ in R.history(s.yahoo if s else a["expr"]) if v]
            return ([v for _, v in rows], [datetime.combine(_date.fromisoformat(d), datetime.min.time())
                                           for d, _ in rows], "1Y")
        s = self.alert_security(a)
        if s is None:
            return [], [], "6M"
        if not self.demo:
            self._want_history(s, "6M")
        return list(s.series.get("6M") or []), list(s.times.get("6M") or []), "6M"

    def _iv30_value(self, sym: str) -> float | None:
        if self.demo:
            v = self._iv30.get(sym, (0, 0.40 + random.Random(sym).uniform(-0.05, 0.05)))[1]
            v = max(0.05, v + self.rng.gauss(0, 0.002))
            self._iv30[sym] = (time.monotonic(), v)
            return v
        got = self._iv30.get(sym)
        if (got is None or time.monotonic() - got[0] > 300) and sym not in self._iv30_inflight:
            self._iv30_inflight.add(sym)
            s = self.resolve(sym)
            self._fetch_iv30(sym, s.yahoo if s is not None and s.yahoo else sym)
        return got[1] if got else None

    @work(thread=True, group="iv30")
    def _fetch_iv30(self, sym: str, yahoo: str) -> None:
        from . import record as R

        try:
            snap = R.snapshot({"^GSPC": "^SPX"}.get(yahoo, yahoo))
            v = snap["atm30"] if snap else None
        except Exception:
            v = None
        self.call_from_thread(self._apply_iv30, sym, v)

    def _apply_iv30(self, sym: str, v: float | None) -> None:
        self._iv30_inflight.discard(sym)
        old = self._iv30.get(sym)
        self._iv30[sym] = (time.monotonic(), v if v is not None else (old[1] if old else None))
        self.check_alerts()

    def check_alerts(self) -> None:
        """One check of every rule against the latest values: notify-send once per crossing."""
        for a in list(self.alerts):
            k = E.alert_text(a)
            v = self.alert_value(a)
            self._alert_val[k] = v
            fire, self._armed[k] = E.step(self._armed.get(k), v, a["op"], a["level"])
            if fire:
                self._fire(a, v)
        if isinstance(self.screen, AlertsScreen):
            self.screen.repaint()

    def _fire(self, a: dict, v: float) -> None:
        import os
        import subprocess

        from . import store

        text = E.alert_text(a)
        now = v * 100 if a["field"] == "IV30" else v
        body = f"now {now:,.4g}  ·  {datetime.now().strftime('%H:%M')}"
        log = os.environ.get("DESK_NOTIFY_LOG")  # tests: write the notification here instead
        try:
            if log:
                with open(log, "a") as f:
                    f.write(f"desk · {text}\t{body}\n")
            else:
                subprocess.Popen(["notify-send", "-a", "desk", "-u", "critical", f"desk · {text}", body],
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        except OSError:
            pass
        a["fired"] = datetime.now().strftime("%Y-%m-%d %H:%M")
        store.save_alerts(self.alerts)
        msg = f"ALERT {text}  ·  {body}"
        scr = self.screen
        if hasattr(scr, "flash") and scr is not self.screen_stack[0]:
            scr.flash(msg)
        else:
            self.query_one(StatusLine).flash(msg)

    def _expr_quote(self, s: D.Security) -> None:
        last = E.evaluate(s.expr_node, {sym: leg.last for sym, leg in s.legs})
        prev = E.evaluate(s.expr_node, {sym: leg.prev_close for sym, leg in s.legs})
        if last is None:
            return
        s.last = last
        s.chg_pct = (last - prev) / abs(prev) * 100 if prev else 0.0  # sign follows the move
        s.has_quote = all(leg.has_quote for _, leg in s.legs) or self.demo
        s.fmt = "{:,.4f}" if abs(last) < 10 else "{:,.2f}"

    def ensure_security(self, symbol: str, name: str = "") -> D.Security:
        """Any Yahoo symbol becomes a loadable security (chart, news, DES), on or off the watchlist."""
        sym = symbol.upper()
        found = self.resolve(sym)
        if found:
            return found
        code = self.code_for(sym)
        nm = name or self._names.get(sym) or code
        s = D.Security(code, nm, "", 0.0, 0.0, 0, 0, 0, 0, "", 0.01, yahoo=sym, has_quote=False)
        self.extra.append(s)
        self.lookup[code] = s
        self.refresh_quotes()
        return s

    def watch_add(self, s: D.Security) -> None:
        st = self.query_one(StatusLine)
        if s in self.secs:
            st.flash(f"{s.ticker} is already on the watchlist")
            return
        if s.kind != "equity" or not s.yahoo:
            st.flash(f"only stocks and ETFs go on the watchlist ({s.ticker} is in the market strip)")
            return
        if s in self.extra:
            self.extra.remove(s)
        self.secs.append(s)
        self._save_watch(f"added {s.ticker} to the watchlist")

    def watch_rm(self, s: D.Security) -> None:
        if s not in self.secs:
            self.query_one(StatusLine).flash(f"{s.ticker} isn't on the watchlist")
            return
        self.secs.remove(s)
        self.extra.append(s)
        self._save_watch(f"removed {s.ticker} from the watchlist")

    def _save_watch(self, msg: str) -> None:
        st = self.query_one(StatusLine)
        if not self.demo:
            try:
                path = L.save_watchlist([s.yahoo for s in self.secs], self.cfg.portfolio)
                msg += f" · saved to {path.replace(str(L.Path.home()), '~')}"
            except Exception as e:
                msg += f" · not saved: {str(e)[:40]}"
        else:
            msg += " · demo, not saved"
        self.query_one(Watchlist).sync(self.sec)
        self._apply_layout()
        self._refresh_all()
        st.flash(msg)

    def search_cache(self, q: str) -> list | None:
        return self._search.get(q.strip().upper())

    def want_search(self, q: str) -> None:
        key = q.strip().upper()
        if self.demo or len(key) < 1 or key in self._search or key in self._search_inflight:
            return
        self._search_inflight.add(key)
        self._search_worker(key)

    @work(thread=True, group="search")
    def _search_worker(self, key: str) -> None:
        try:
            hits = L.search_symbols(key)
        except Exception:
            hits = None
        self.call_from_thread(self._search_done, key, hits)

    def _search_done(self, key: str, hits) -> None:
        self._search_inflight.discard(key)
        if hits is None:
            hits = []  # network failure: show "no matches" rather than spin forever; retry on next keystroke
        else:
            self._search[key] = hits
        for h in hits:
            self._names.setdefault(h.symbol, h.name)
        if isinstance(self.screen, PaletteScreen):
            self.screen.search_done_key(key)
        cmd = self.query_one("#cmd", Input)
        if cmd.value.strip().upper() == key:
            self.query_one(Completions).set_items(self._completions(cmd.value))

    # -------- live data (all network work runs in worker threads)

    def _build_live(self) -> None:
        cfg = L.load_config()
        self.cfg = cfg
        fmts = {ix.code: ix.fmt for ix in D.INDICES}

        def eq(sym: str) -> D.Security:
            code = L.display_code(sym)
            return D.Security(code, code, "", 0.0, 0.0, 0, 0, 0, 0, "", 0.01, yahoo=sym, has_quote=False)

        self.secs = [eq(sym) for sym in cfg.watchlist]
        self.idx = [D.Security(code, name, "INDEX", 0.0, 0.0, 0, 0, 0, 0, label, 0.01, kind="index",
                               fmt=fmts.get(code, "{:,.2f}"), yahoo=sym, has_quote=False)
                    for code, (sym, name, label) in L.INDEX_SYMBOLS.items()]
        have = {s.ticker for s in self.secs}
        self.extra = [eq(t) for t, _, _ in cfg.portfolio if L.display_code(t) not in have]
        D.PORTFOLIO[:] = [(L.display_code(t), q, a) for t, q, a in cfg.portfolio]
        D.TOP_STORIES[:] = []

    def data_label(self, w: int) -> Text:
        t = Text()
        if self.demo:
            t.append("SIMULATED · 15m delayed " if w >= 90 else "SIM ", Style(color=P.DIM))
            return t
        if not self.quotes_at:
            t.append("loading quotes… " if not self.quote_err else "quotes: no data ", Style(color=P.DIM))
        else:
            age = (time.monotonic() - self.quotes_at) / 60
            stale = age > 5
            label = f"{S.SOURCE.name} {S.SOURCE.delay} · {int(age)}m ago " if w >= 110 else "delayed "
            t.append(label, Style(color=P.ACCENT if stale else P.DIM))
        t.append("BTC ", Style(color=P.DIM))
        t.append("● LIVE " if self.btc_live else "○ stale ", Style(color=P.UP if self.btc_live else P.DIM))
        return t

    @work(thread=True, group="quotes", exclusive=True)
    def refresh_quotes(self) -> None:
        syms = [s.yahoo for s in self.secs + self.idx + self.extra if s.yahoo]
        try:
            q, err = S.SOURCE.quotes(syms), ""
        except Exception as e:  # network down, Yahoo hiccup...
            q, err = {}, str(e)[:60]
        self.call_from_thread(self._apply_quotes, q, err)

    def _apply_quotes(self, quotes: dict, err: str) -> None:
        if quotes:
            self.quotes_at, self.quote_err = time.monotonic(), ""
        else:
            self.quote_err = err or "no data"
        for s in self.secs + self.idx + self.extra:
            qt = quotes.get(s.yahoo)
            if not qt:
                continue
            if not (s.ticker == "BTC" and self.btc_live):
                s.last = qt.last
                s.chg_pct = (qt.last / qt.prev - 1) * 100 if qt.prev else 0.0
            s.volume, s.spark, s.lo52, s.hi52 = qt.volume, qt.spark, qt.lo52, qt.hi52
            s.has_quote = True
        for ex in self.exprs.values():
            self._expr_quote(ex)
        self._notes()
        self._refresh_all()
        self.check_alerts()

    def _refresh_all(self) -> None:
        for wid in ("#strip", "#wstrip", "#watch", "#port", "#chart-head", "#chart", "#stats", "#status"):
            self.query_one(wid).refresh()

    def _want_history(self, s: D.Security, tf: str) -> None:
        key = (s.ticker, tf)
        fresh = 120 if tf in ("1D", "5D") else 1800
        if key in self._hist_inflight or time.monotonic() - self._hist_at.get(key, -1e9) < fresh:
            return
        self._hist_inflight.add(key)
        self._fetch_history(s, tf)

    @work(thread=True, group="history")
    def _fetch_history(self, s: D.Security, tf: str) -> None:
        if s.kind == "expr":
            self._expr_history(s, tf)
            return
        try:
            res, err = S.SOURCE.history(s.yahoo, tf), ""
        except Exception as e:
            res, err = None, str(e)[:60]
        self.call_from_thread(self._apply_history, s, tf, res, err)

    def _expr_history(self, s: D.Security, tf: str) -> None:  # worker thread
        """Each leg's bars, matched on timestamp, combined bar by bar; plus a year of daily values for
        the z-score chip."""
        def combined(t: str):
            legs = {}
            for sym, leg in s.legs:
                prices, _, times = S.SOURCE.history(leg.yahoo, t)
                legs[sym] = list(zip(times, prices))
            keys, aligned = E.align(legs)
            vals = E.evaluate_series(s.expr_node, aligned, len(keys))
            pts = [(k, v) for k, v in zip(keys, vals) if v is not None]
            return [v for _, v in pts], [k for k, _ in pts]

        try:
            prices, times = combined(tf)
            err = "" if len(prices) >= 2 else "no common bars (legs trade at different times)"
            daily = prices if tf == "1Y" else combined("1Y")[0]
            s.z = E.zscore(daily)
            if daily:
                s.lo52, s.hi52 = min(daily), max(daily)
            res = (prices, [0.0] * len(prices), times) if prices else None
        except Exception as e:
            res, err = None, str(e)[:60]
        self.call_from_thread(self._apply_history, s, tf, res, err)

    def _apply_history(self, s: D.Security, tf: str, res, err: str) -> None:
        key = (s.ticker, tf)
        self._hist_inflight.discard(key)
        self._hist_at[key] = time.monotonic()
        if res and len(res[0]) >= 2:
            prices, vols, times = res
            if s.has_quote:
                prices[-1] = s.last if tf == "1D" or s.ticker == "BTC" else prices[-1]
            s.series[tf], s.volumes[tf], s.times[tf] = prices, vols, times
            self._hist_note.pop(key, None)
        else:
            self._hist_note[key] = "no data" + (f" ({err})" if err else "")
        if s is self.sec and tf == self.tf:
            self._notes()
            for wid in ("#chart-head", "#chart", "#stats"):
                self.query_one(wid).refresh()

    def _want_info(self, s: D.Security) -> None:
        if s.kind == "equity" and not s.info_loaded:
            s.info_loaded = True
            self._fetch_info(s)

    @work(thread=True, group="info")
    def _fetch_info(self, s: D.Security) -> None:
        try:
            info = L.fetch_info(s.yahoo)
        except Exception:
            info = None
        self.call_from_thread(self._apply_info, s, info)

    def _apply_info(self, s: D.Security, info: dict | None) -> None:
        if not info:
            s.info_loaded = False  # retry next time it is selected
            return
        s.name, s.sector, s.exchange = info["name"], info["sector"], info["exchange"]
        s.mkt_cap, s.pe, s.avg_volume, s.summary = info["mkt_cap"], info["pe"], info["avg_volume"], info["summary"]
        if s is self.sec:
            for wid in ("#chart-head", "#stats"):
                self.query_one(wid).refresh()

    def _news_key(self, s: D.Security) -> str:
        if s.kind == "expr":
            return self._news_key(s.legs[0][1])
        return s.yahoo if s.kind == "equity" or s.ticker in ("BTC", "WTI", "XAU", "AUDUSD", "NKY", "HSI", "AS51") \
            else "__market__"

    def _want_news(self, key: str | None, force: bool = False) -> None:
        key = key or "__market__"
        cached = self._news.get(key)
        if key in self._news_inflight or (cached and not force and time.monotonic() - cached[0] < 300):
            return
        self._news_inflight.add(key)
        self._fetch_news(key)

    @work(thread=True, group="news")
    def _fetch_news(self, key: str) -> None:
        try:
            if key == "__market__":
                items = L.fetch_news(None)
            else:
                s = next((x for x in self.lookup.values() if x.yahoo == key), None)
                items = L.fetch_news(key, s.ticker if s else "", s.name if s else "")
            err = ""
        except Exception as e:
            items, err = [], str(e)[:50]
        self.call_from_thread(self._apply_news, key, items, err)

    def _apply_news(self, key: str, items: list, err: str) -> None:
        self._news_inflight.discard(key)
        if items:
            self._news[key] = (time.monotonic(), items)
            self._news_err.pop(key, None)
        else:
            self._news_err[key] = err or "no headlines"
        if key == "__market__" and items:
            D.TOP_STORIES[:] = [(src, age, head) for src, age, head, _ in items[:12]]
            self.query_one(TopStories).refresh()
        showing = "__market__" if self.news_mode == "top" else self._news_key(self.sec)
        if key == showing:
            self.query_one(NewsFeed).set_items(items)
        self._notes()

    def _notes(self) -> None:
        """Dim status notes in panel borders: loading / no data / stale."""
        if self.demo:
            return
        key = (self.sec.ticker, self.tf)
        note = self._hist_note.get(key, "")
        if not note and key in self._hist_inflight:
            note = "loading…"
        if self.quotes_at and time.monotonic() - self.quotes_at > 300:
            note = (note + " · " if note else "") + "stale"
        self.query_one(PriceChart).note = note
        self.query_one("#chart-panel").border_subtitle = note
        nkey = "__market__" if self.news_mode == "top" else self._news_key(self.sec)
        nnote = ""
        if nkey in self._news_inflight and nkey not in self._news:
            nnote = "loading…"
        elif nkey in self._news_err and nkey not in self._news:
            nnote = "no feed" if self._news_err[nkey] != "no headlines" else ""
        feed = self.query_one(NewsFeed)
        feed.empty = ("loading headlines…" if nnote == "loading…" else
                      "no recent market news" if nkey == "__market__" else "no recent company news")
        self.query_one("#news-panel").border_subtitle = nnote
        self.query_one("#watch-panel").border_subtitle = "" if self.quotes_at else (
            "no data" if self.quote_err else "loading…")

    @work(group="ws", exclusive=True)
    async def btc_stream(self) -> None:
        """Live BTC from Binance's public websocket; reconnects forever, never blocks the UI."""
        import asyncio
        import json

        import websockets

        btc = self.lookup.get("BTC")
        if btc is None:
            return
        while True:
            for url in L.BINANCE_WS:
                try:
                    async with websockets.connect(url, open_timeout=8, ping_interval=20) as ws:
                        async for msg in ws:
                            d = json.loads(msg)
                            c, o = float(d["c"]), float(d["o"])
                            btc.last, btc.chg_pct, btc.has_quote = c, (c / o - 1) * 100, True
                            self.btc_live = True
                            for tf in ("1D",):
                                if btc.series.get(tf):
                                    btc.series[tf][-1] = c
                            now = time.monotonic()
                            if now - self._btc_paint > 1.0:  # repaint at most once a second
                                self._btc_paint = now
                                self.query_one("#strip").refresh()
                                if self.sec is btc:
                                    for wid in ("#chart-head", "#chart", "#stats"):
                                        self.query_one(wid).refresh()
                except Exception:
                    pass
                self.btc_live = False
                await asyncio.sleep(3)

    # -------- fake ticks

    def _tick(self) -> None:
        watch = self.query_one(Watchlist)
        ticked = self.rng.sample(self.secs + self.idx, 4)
        for s in ticked:
            prev = s.prev_close
            new = s.last * (1 + self.rng.gauss(0, s.daily_vol * 0.03))
            d = 1 if new >= s.last else -1
            s.last = new if s.kind == "index" else round(new, 2)
            s.chg_pct = (s.last / prev - 1) * 100
            for tf in D.TIMEFRAMES:
                s.series[tf][-1] = s.last
            watch.flash[s.ticker] = (time.monotonic(), d)
        watch.refresh()
        self.set_timer(0.75, watch.refresh)
        for wid in ("#strip", "#wstrip", "#port"):
            self.query_one(wid).refresh()
        for ex in self.exprs.values():
            self._expr_quote(ex)
        if self.alerts:
            self.check_alerts()
        if self.sec in ticked:  # only redraw the chart when its own price moved
            for wid in ("#chart-head", "#chart", "#stats"):
                self.query_one(wid).refresh()


def main() -> None:
    import argparse

    ap = argparse.ArgumentParser(prog="desk", description="Bloomberg-lite terminal")
    ap.add_argument("--demo", action="store_true", help="fake data, no network")
    ap.add_argument("command", nargs="?", choices=["record"],
                    help="record: save today's IV snapshot for the watchlist (for HIVG)")
    args = ap.parse_args()
    if args.command == "record":
        from .record import main as record_main

        raise SystemExit(record_main())
    DeskApp(demo=args.demo).run()
