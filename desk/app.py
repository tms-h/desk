"""desk: a modern Bloomberg-lite terminal mock-up. Fake data only."""

from __future__ import annotations

import random
import time
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

from rich.style import Style
from rich.text import Text
from textual import events, on
from textual.app import App, ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal, Vertical, VerticalScroll
from textual.screen import ModalScreen
from textual.theme import Theme
from textual.widget import Widget
from textual.widgets import Input, Static

from . import data as D
from . import palette as P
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
    "DES": "description",
    "TOP": "top market news",
    "WEI": "world equity indices",
    "ECO": "economic calendar",
    "PORT": "portfolio",
    "HELP": "all keys and commands",
}
SEC_FUNCS = ("GP", "N", "DES")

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
        right = Text("SIMULATED · 15m delayed " if w >= 90 else "SIM ", Style(color=P.DIM))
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

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        out = Text(no_wrap=True, overflow="crop")
        if not self.rows:
            out.append("  no matches", Style(color=P.DIM))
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
        if lst.rows:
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
    desc = D.DESCRIPTIONS.get(s.ticker, f"{s.name}: placeholder description in this mock-up.")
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

    def __init__(self, tick: bool = True) -> None:
        super().__init__()
        self.secs, self.idx = D.load()
        self.lookup = {s.ticker: s for s in self.secs + self.idx}
        self.sec = self.secs[0]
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
        # Resize events go to the Screen, not the App, so poll the size and re-run the
        # breakpoint layout once it settles (debounced: a compositor resize is a burst).
        self._laid_out_for = self.size
        self._pending_size = None
        self.set_interval(0.15, self._check_size)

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
        top_rows = min(len(D.TOP_STORIES), 12 if right_h >= 50 else 7)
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
                              ("GP N DES TOP WEI", "functions")]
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
        self.query_one(NewsFeed).set_items(D.news_for(s))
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
        body.append(" (Story text would load here. This is a look-and-feel mock with no data feed.)\n",
                    Style(color=P.MUTED))
        self.push_screen(FuncScreen(f"{src} · story", body))

    # -------- palette

    def palette_entries(self) -> list[tuple[str, str]]:
        out = []
        for s in self.secs + self.idx:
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
        if isinstance(f, Input) or isinstance(self.screen, ModalScreen):
            return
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
        else:
            head = toks[0]
            typed = "" if new_tok else toks[-1]
            done = toks if new_tok else toks[:-1]
            if head in self.lookup and len(done) == 1:
                s = self.lookup[head]
                for n, k in enumerate(SEC_FUNCS):
                    if s.kind == "index" and k == "DES":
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
        if toks[0] in self.lookup:
            self.load_security(self.lookup[toks[0]])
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
            self.query_one(NewsFeed).set_items([(s, a, h, None) for s, a, h in D.TOP_STORIES])
            self._titles()
            self.set_view("N" if "N" in self.views else "GP")
            self.query_one(NewsFeed).focus()
        elif func == "PORT":
            self.set_view("PORT")
            self.query_one(Portfolio).focus()
        elif func == "WEI":
            self.push_screen(FuncScreen("WEI · world equity indices", wei_body(self.idx)))
        elif func == "DES":
            self.push_screen(FuncScreen(f"{self.sec.ticker} DES", des_body(self.sec)))
        elif func == "ECO":
            eco = EcoCalendar(id="eco-modal")
            eco.styles.height = len(D.ECO) + 1
            self.push_screen(FuncScreen("ECO · economic calendar", eco, width=72))
        elif func == "HELP":
            self.action_help()
        else:
            if not quiet_fail:
                status.flash(f"unknown command: {raw.strip()}  (? for help)")
            return False
        status.flash(f"{self.sec.ticker} {func} {' '.join(args)}".strip())
        return True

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
        if self.sec in ticked:  # only redraw the chart when its own price moved
            for wid in ("#chart-head", "#chart", "#stats"):
                self.query_one(wid).refresh()


def main() -> None:
    DeskApp().run()
