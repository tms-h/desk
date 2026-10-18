"""LP: the Launchpad. Two to four research views tiled on one screen, each for any ticker; ctrl+arrows
move between them, typing retargets the focused one, layouts save by name into config.toml.

Each tile runs an ordinary research screen object (OmonScreen, HivgScreen, ...) as a controller with
`host` set to its Panel: the screen keeps its data, keys and drawing; the panel shows its body and head."""

from __future__ import annotations

import time

from rich.text import Text
from textual import on
from textual.app import ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal, Vertical
from textual.screen import Screen
from textual.widget import Widget
from textual.widgets import Input, Static

from . import data as D
from . import layout as LY
from . import palette as P
from . import store
from .research import ResearchScreen, _st
from .widgets import HintFooter, crop


def screen_class(func: str):
    """The research screen class for a function, from whichever registries this build has."""
    from . import app as A

    cls = A.RESEARCH_SCREENS.get(func)
    if cls is None:
        try:  # market screens (phase 3) when present
            from . import market as M  # type: ignore

            if func in M.MARKET_FUNCS:
                cls = M.screen_class(func)
        except Exception:
            cls = None
    return cls


class _Dead:
    """Host for a view that was replaced: swallows its late paints."""

    def repaint(self) -> None:
        pass

    def flash(self, msg: str) -> None:
        pass

    def set_view(self, sec, func) -> None:
        pass


class Placeholder(Widget):
    DEFAULT_CSS = "Placeholder { width: 1fr; height: 1fr; }"

    def __init__(self, msg: str) -> None:
        super().__init__()
        self.msg = msg

    def render(self) -> Text:
        return Text(f"  {self.msg}", _st(P.DIM))


class Panel(Vertical):
    """One tile: a one-line head (function, ticker, the view's chips) over the view's body."""

    def __init__(self, lp: "LaunchpadScreen", spec: str) -> None:
        super().__init__(classes="lp-panel")
        self.lp = lp
        self.spec = spec
        self.ctrl: ResearchScreen | None = None
        self.func = ""
        self.sec: D.Security | None = None

    def compose(self) -> ComposeResult:
        yield Static(classes="lp-head")
        yield Vertical(classes="lp-body")

    def on_mount(self) -> None:
        ticker, func = LY.parse_panel(self.spec)
        sec = self.lp.app.sec
        if ticker:
            got = self.lp.security(ticker)
            if got is None and func in LY.MARKET_WIDE:  # market-wide screens don't need the ticker
                got = sec
            if got is None:
                self.func, self.sec = func, None
                self.query_one(".lp-body", Vertical).mount(Placeholder(f"{ticker} · unknown symbol"))
                return
            sec = got
        self.set_view(sec, func)

    def on_resize(self) -> None:
        self.paint_head()

    def set_view(self, sec: D.Security, func: str) -> None:
        self.sec, self.func = sec, func
        if screen_class(func) is not None:  # unknown functions keep the spec as typed
            self.spec = LY.format_panel(None if func in LY.MARKET_WIDE else sec.ticker, func)
        body_box = self.query_one(".lp-body", Vertical)
        body_box.remove_children()
        if self.ctrl is not None:
            self.ctrl.host = _Dead()  # late worker callbacks from the old view go nowhere
            self.ctrl.workers.cancel_node(self.ctrl)
        cls = screen_class(func)
        if cls is None:
            self.ctrl = None
            body_box.mount(Placeholder(f"{func} · not in this build"))
            self.repaint()
            return
        try:
            ctrl = cls(sec)
        except Exception as e:
            self.ctrl = None
            body_box.mount(Placeholder(f"{func} · {str(e)[:40]}"))
            self.repaint()
            return
        ctrl.host = self
        ctrl._embed_app = self.app
        self.ctrl = ctrl
        body_box.mount(ctrl.body)
        self.call_after_refresh(ctrl.on_mount)
        if self.lp.active_panel() is self or self.lp.active_panel() is None:
            self.call_after_refresh(ctrl.body.focus)
        self.lp.layout_changed()

    def repaint(self) -> None:
        if not self.is_mounted:
            return
        self.paint_head()
        if self.ctrl is not None:
            self.ctrl.body.refresh()
        if self.lp.active_panel() is self:
            self.lp.paint_hints()

    def paint_head(self) -> None:
        w = max(10, self.size.width - 2)
        active = self.lp.active_panel() is self
        head = Text(no_wrap=True)
        head.append(f" {self.func} ", _st(P.BG, P.ACCENT, True) if active else _st(P.TEXT, P.RAISED, True))
        if self.func not in LY.MARKET_WIDE and self.sec is not None:
            head.append(f" {self.sec.ticker} ", _st(P.ACCENT if active else P.TEXT, None, True))
        if self.ctrl is not None:
            try:
                chips = self.ctrl.chips(w - head.cell_len - 2)
            except Exception:
                chips = Text()
            head.append(" " * max(1, w - head.cell_len - chips.cell_len))
            head.append_text(chips)
        self.query_one(".lp-head", Static).update(crop(head, w))

    def flash(self, msg: str) -> None:
        self.lp.flash(msg)


class LaunchpadScreen(Screen):
    BINDINGS = [
        Binding("escape", "back", show=False),
        Binding("ctrl+left", "move('left')", show=False, priority=True),
        Binding("ctrl+right", "move('right')", show=False, priority=True),
        Binding("ctrl+up", "move('up')", show=False, priority=True),
        Binding("ctrl+down", "move('down')", show=False, priority=True),
    ]

    def __init__(self, name: str = "default", specs: list[str] | None = None) -> None:
        super().__init__()
        self.layout_name = name
        self.specs = (specs or LY.DEFAULT_LAYOUT)[:LY.MAX_PANELS]
        self._flash = ("", 0.0)

    # -------- layout

    def compose(self) -> ComposeResult:
        yield Static(id="lp-title")
        yield Vertical(id="lp-grid")
        with Horizontal(id="rs-cmdbar"):
            yield Static(id="rs-loaded")
            yield Input(placeholder="command:  AMD · SKEW · NVDA HIVG · LP SAVE name · LP ADD SPY OMON · LP CLOSE",
                        id="rs-cmd", select_on_focus=False)
        yield HintFooter(id="rs-hints")
        yield Static(id="rs-status")

    def on_mount(self) -> None:
        loaded = Text(no_wrap=True)
        loaded.append(" LP ", _st(P.BG, P.ACCENT, True))
        loaded.append(" ❯", _st(P.ACCENT))
        self.query_one("#rs-loaded", Static).update(loaded)
        self.build(self.specs)
        self.set_interval(1, self._tick)

    def build(self, specs: list[str]) -> None:
        """Tile panels in the shapes of layout.grid_rects: 1, 2 side by side, 1 + 2 stacked, 2 x 2."""
        grid = self.query_one("#lp-grid", Vertical)
        grid.remove_children()
        panels = [Panel(self, s) for s in specs[:LY.MAX_PANELS]] or [Panel(self, "NVDA OMON")]
        self._panels = panels
        n = len(panels)
        if n == 1:
            grid.mount(panels[0])
        elif n == 2:
            grid.mount(Horizontal(*panels, classes="lp-row"))
        elif n == 3:
            grid.mount(Horizontal(panels[0], Vertical(panels[1], panels[2], classes="lp-col"), classes="lp-row"))
        else:
            grid.mount(Horizontal(panels[0], panels[1], classes="lp-row"),
                       Horizontal(panels[2], panels[3], classes="lp-row"))
        self.active = 0
        self.call_after_refresh(self.paint_title)

    def panels(self) -> list[Panel]:
        return list(getattr(self, "_panels", []))

    def active_panel(self) -> Panel | None:
        ps = self.panels() if self.is_mounted else []
        return ps[self.active] if ps and 0 <= getattr(self, "active", 0) < len(ps) else None

    def layout_changed(self) -> None:
        self.specs = [p.spec for p in self.panels()]
        self.paint_title()

    def focus_panel(self, i: int) -> None:
        ps = self.panels()
        if not ps:
            return
        self.active = max(0, min(len(ps) - 1, i))
        p = ps[self.active]
        if p.ctrl is not None:
            p.ctrl.body.focus()
        for q in ps:
            q.set_class(q is p, "active")
            q.repaint()
        self.paint_hints()

    def on_descendant_focus(self, ev) -> None:
        w = self.focused
        for i, p in enumerate(self.panels()):
            if w is not None and w in p.walk_children():
                if i != self.active:
                    self.active = i
                    for q in self.panels():
                        q.set_class(q is p, "active")
                        q.paint_head()
                    self.paint_hints()
                break

    def action_move(self, direction: str) -> None:
        ps = self.panels()
        if len(ps) < 2:
            return
        rects = [(p.region.x, p.region.y, p.region.width, p.region.height) for p in ps]
        self.focus_panel(LY.neighbour(rects, self.active, direction))

    def action_back(self) -> None:
        cmd = self.query_one("#rs-cmd", Input)
        if self.focused is cmd:
            cmd.value = ""
            self.focus_panel(self.active)
            return
        app = self.app
        app.pop_screen()
        app.call_after_refresh(app.action_focus_list)

    # -------- painting

    def paint_title(self) -> None:
        if not self.is_mounted:
            return
        t = Text(no_wrap=True)
        t.append(" LP ", _st(P.BG, P.ACCENT, True))
        t.append(f"  {self.layout_name}  ", _st(P.ACCENT, None, True))
        t.append(" · ".join(p.spec for p in self.panels()), _st(P.MUTED))
        if self.app.demo:
            t.append("   SIMULATED", _st(P.DIM))
        self.query_one("#lp-title", Static).update(crop(t, max(10, self.size.width - 2)))
        for i, p in enumerate(self.panels()):
            p.set_class(i == self.active, "active")
        self.paint_hints()

    def paint_hints(self) -> None:
        p = self.active_panel()
        h = [("ctrl+←→↑↓", "panel")]
        if p is not None and p.ctrl is not None:
            h += [x for x in p.ctrl.hints() if x[1] not in ("command", "back")]
        h += [("a-z", "retarget"), ("LP SAVE", "name"), ("esc", "back")]
        self.query_one("#rs-hints", HintFooter).show("LP", h)

    def _tick(self) -> None:
        for p in self.panels():
            p.paint_head()
        w = max(10, self.size.width - 2)
        t = Text(no_wrap=True)
        if time.monotonic() < self._flash[1]:
            t.append(" " + self._flash[0], _st(P.ACCENT))
        right = self.app.data_label(w)
        t.append(" " * max(1, w - t.cell_len - right.cell_len))
        t.append_text(right)
        self.query_one("#rs-status", Static).update(crop(t, w))

    def flash(self, msg: str) -> None:
        self._flash = (msg, time.monotonic() + 4)
        self._tick()

    def on_resize(self) -> None:
        self.call_after_refresh(self.paint_title)

    # -------- keys: letters start a command; the focused view's own keys pass through

    async def on_key(self, ev) -> None:
        cmd = self.query_one("#rs-cmd", Input)
        if self.focused is cmd:
            return
        p = self.active_panel()
        ctrl = p.ctrl if p is not None else None
        ch = ev.character
        if cmd.value:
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
        if ctrl is not None:  # the view's screen-level keys: [ ] expiry, m c, p, tab swap
            for b in ctrl.BINDINGS:
                keys = b.key.split(",") if isinstance(b, Binding) else str(b[0]).split(",")
                action = b.action if isinstance(b, Binding) else b[1]
                if ev.key in [k.strip() for k in keys] and not action.startswith("back"):
                    ev.stop()
                    ev.prevent_default()
                    await self.app.run_action(action, ctrl)
                    return
        if ch and ch.isalpha() and (ctrl is None or ch not in ctrl.body_keys()):
            ev.stop()
            ev.prevent_default()
            cmd.focus()
            cmd.insert_text_at_cursor(ch.upper())
        elif ch == "/":
            ev.stop()
            cmd.focus()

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
        self.focus_panel(self.active)
        if raw:
            self.command(raw)

    def security(self, ticker: str) -> D.Security | None:
        app = self.app
        return app.resolve(ticker) or (app.ensure_security(ticker) if app.looks_like_symbol(ticker, []) else None)

    def command(self, raw: str) -> None:
        op = LY.parse_lp_command(raw)
        p = self.active_panel()
        layouts = store.load_layouts()
        if op[0] == "load":
            name = op[1] or "default"
            specs = layouts.get(name) or (LY.DEFAULT_LAYOUT if name == "default" else None)
            if specs is None:
                self.flash(f"no layout {name}  ·  saved: {', '.join(sorted(layouts)) or 'none'}")
                return
            self.layout_name = name
            self.build(specs)
            self.flash(f"layout {name}")
        elif op[0] == "save":
            layouts[op[1]] = [q.spec for q in self.panels()]
            store.save_layouts(layouts)
            self.layout_name = op[1]
            self.paint_title()
            self.flash(f"saved layout {op[1]}")
        elif op[0] == "del":
            if layouts.pop(op[1], None) is None:
                self.flash(f"no layout {op[1]}")
                return
            store.save_layouts(layouts)
            self.flash(f"deleted layout {op[1]}")
        elif op[0] == "list":
            self.flash("layouts: " + (", ".join(sorted(layouts)) or "none saved") + "  ·  LP <name> loads")
        elif op[0] == "add":
            if len(self.panels()) >= LY.MAX_PANELS:
                self.flash(f"at most {LY.MAX_PANELS} panels  ·  LP CLOSE one first")
                return
            self.build([q.spec for q in self.panels()] + [op[1]])
            self.call_after_refresh(self.focus_panel, LY.MAX_PANELS)
        elif op[0] == "close":
            specs = [q.spec for q in self.panels()]
            if len(specs) <= 1:
                return
            specs.pop(self.active)
            self.build(specs)
        elif op[0] == "set" and p is not None:
            ticker, func = op[1], op[2]
            sec = p.sec or self.app.sec
            if ticker:
                got = self.security(ticker)
                if got is None:
                    self.flash(f"unknown symbol {ticker}")
                    return
                sec = got
            func = func or (p.func if p.func not in LY.MARKET_WIDE else "GP")
            if screen_class(func) is None:
                self.app.pop_screen()
                self.app.call_after_refresh(self.app.run_command, raw)
                return
            p.set_view(sec, func)
        else:
            self.app.pop_screen()
            self.app.call_after_refresh(self.app.run_command, raw)
