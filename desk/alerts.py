"""ALRT: the alert list. One row per rule with its live value on a track around the level (the side
that fires is shaded), the distance to go, armed / past state and the last time it fired; the
selected rule's 6M history sits below with the level drawn across it.

Rules, checking and notify-send live in the app (App.check_alerts); this screen only shows them."""

from __future__ import annotations

import time

from rich.text import Text
from textual import on
from textual.app import ComposeResult
from textual.binding import Binding
from textual.containers import Horizontal
from textual.screen import Screen
from textual.widget import Widget
from textual.widgets import Input, Static

from . import expr as E
from . import palette as P
from .chart import render_chart
from .research import _st
from .widgets import HintFooter, crop


def _fmt(v: float | None, field: str) -> str:
    if v is None:
        return "—"
    if field == "IV30":
        return f"{v * 100:.1f}"
    return f"{v:,.4f}" if abs(v) < 10 else f"{v:,.2f}"


def _away(v: float | None, a: dict) -> tuple[str, str]:
    """('↑2.7%', colour): how far the value must still move to fire, or ('✓', accent) when past."""
    if v is None:
        return "", P.DIM
    if E.holds(v, a["op"], a["level"]):
        return "past", P.ACCENT
    d = a["level"] - v
    arrow = "↑" if d > 0 else "↓"
    if a["field"] == "IV30":
        return f"{arrow}{abs(d) * 100:.1f} vol", P.MUTED
    base = abs(v) or 1.0
    return f"{arrow}{abs(d) / base * 100:.1f}%", P.MUTED


def gauge(v: float | None, a: dict, width: int) -> Text:
    """A track of level ±10%: the firing side shaded, ┃ the level, ● the value (bright when past)."""
    t = Text(no_wrap=True)
    pos = E.alert_gauge(v, a["op"], a["level"])
    mid = width // 2
    fire_right = a["op"] in (">", ">=")
    dot = None if pos is None else min(width - 1, int(round(pos * (width - 1))))
    past = v is not None and E.holds(v, a["op"], a["level"])
    for c in range(width):
        zone = c > mid if fire_right else c < mid
        bg = P.ACCENT_BG if zone else None
        if c == dot:
            t.append("●", _st(P.ACCENT if past else P.TEXT, bg, True))
        elif c == mid:
            t.append("┃", _st(P.ACCENT, bg))
        else:
            t.append("─", _st(P.GRID if not zone else "#5a4520", bg))
    return t


class AlertsBody(Widget, can_focus=True):
    def __init__(self, scr: "AlertsScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def render(self) -> Text:
        return self.scr.draw(self.size.width, self.size.height)


class AlertsScreen(Screen):
    BINDINGS = [
        Binding("escape", "back", show=False),
        Binding("j,down", "move(1)", show=False),
        Binding("k,up", "move(-1)", show=False),
        Binding("delete,backspace", "delete", show=False),
    ]

    def __init__(self) -> None:
        super().__init__()
        self.sel = 0
        self._flash = ("", 0.0)

    def compose(self) -> ComposeResult:
        yield Static(id="lp-title")
        yield AlertsBody(self, id="al-body")
        with Horizontal(id="rs-cmdbar"):
            yield Static(id="rs-loaded")
            yield Input(placeholder="command:  ALRT NVDA > 220 · ALRT NVDA/AMD < 0.4 · ALRT NVDA IV30 > 45 · ALRT DEL 2",
                        id="rs-cmd", select_on_focus=False)
        yield HintFooter(id="rs-hints")
        yield Static(id="rs-status")

    def on_mount(self) -> None:
        loaded = Text(no_wrap=True)
        loaded.append(" ALRT ", _st(P.BG, P.ACCENT, True))
        loaded.append(" ❯", _st(P.ACCENT))
        self.query_one("#rs-loaded", Static).update(loaded)
        self.query_one("#rs-hints", HintFooter).show("ALRT", [
            ("↑↓ j k", "select"), ("del", "delete"), ("ALRT …", "add"), ("a-z", "command"), ("esc", "back")])
        self.query_one("#al-body").focus()
        self.set_interval(1, self._tick)
        self.repaint()

    # -------- state

    def alerts(self) -> list[dict]:
        return self.app.alerts

    def repaint(self) -> None:
        if not self.is_mounted:
            return
        n = len(self.alerts())
        self.sel = max(0, min(self.sel, n - 1))
        t = Text(no_wrap=True)
        t.append(" ALRT ", _st(P.BG, P.ACCENT, True))
        armed = sum(1 for a in self.alerts() if self.app.alert_state(a)[1] is True)
        t.append(f"  {n} rules  ", _st(P.ACCENT, None, True))
        t.append(f"{armed} armed", _st(P.MUTED))
        if self.app.demo:
            t.append("   SIMULATED", _st(P.DIM))
        self.query_one("#lp-title", Static).update(crop(t, max(10, self.size.width - 2)))
        self.query_one("#al-body").refresh()
        self._tick()

    def _tick(self) -> None:
        self.query_one("#al-body").refresh()
        w = max(10, self.size.width - 2)
        t = Text(no_wrap=True)
        if time.monotonic() < self._flash[1]:
            t.append(" " + self._flash[0], _st(P.ACCENT))
        right = self.app.data_label(w)
        t.append(" " * max(1, w - t.cell_len - right.cell_len))
        t.append_text(right)
        self.query_one("#rs-status", Static).update(crop(t, w))

    def flash(self, msg: str) -> None:
        self._flash = (msg, time.monotonic() + 5)
        self._tick()

    # -------- drawing

    def draw(self, w: int, h: int) -> Text:
        out = Text(no_wrap=True, overflow="crop")
        alerts = self.alerts()
        if not alerts:
            out.append("\n  no alerts    ", _st(P.DIM))
            for ex in ("ALRT NVDA > 220", "ALRT NVDA/AMD < 0.4", "ALRT NVDA IV30 > 45"):
                out.append(ex, _st(P.MUTED))
                out.append("    ")
            return out
        rows = [(a, *self.app.alert_state(a)) for a in alerts]
        rule_w = max(10, max(len(E.alert_text(a)) for a in alerts) + 2)
        now_w = max(8, max(len(_fmt(v, a["field"])) for a, v, _ in rows) + 2)
        tail_w = 12 + 9 + 14  # away · state · fired
        gw = max(9, min(61, w - 5 - rule_w - now_w - tail_w - 4))
        gw -= 1 - gw % 2  # odd: the level sits in the middle
        hdr = Text(no_wrap=True)
        hdr.append(f"  {'#':<3}{'RULE':<{rule_w}}{'NOW':>{now_w}}  ", _st(P.DIM))
        track = [" "] * gw
        for pos, lab in ((0, "−10%"), (gw // 2 - 2, "level"), (gw - 4, "+10%")):
            track[pos:pos + len(lab)] = lab
        hdr.append("".join(track[:gw]) + "  ", _st(P.DIM))
        hdr.append(f"{'TO GO':<10}  {'STATE':<9}{'FIRED':<14}", _st(P.DIM))
        out.append_text(crop(hdr, w))
        out.append("\n")
        for i, (a, v, armed) in enumerate(rows):
            line = Text(no_wrap=True)
            selected = i == self.sel
            line.append("▌ " if selected else "  ", _st(P.ACCENT))
            line.append(f"{i + 1:<3}", _st(P.DIM))
            rule = E.alert_text(a)
            line.append(f"{rule:<{rule_w}}", _st(P.ACCENT if selected else P.TEXT, None, True))
            line.append(f"{_fmt(v, a['field']):>{now_w}}  ", _st(P.TEXT))
            line.append_text(gauge(v, a, gw))
            away, col = _away(v, a)
            line.append(f"  {away:<10}", _st(col, None, away == "past"))
            if v is None:
                state, scol = "no data", P.DIM
            elif armed:
                state, scol = "● armed", P.UP
            else:
                state, scol = "○ reset", P.MUTED  # past the level: fires again after it crosses back
            line.append(f"{state:<9}", _st(scol))
            fired = a.get("fired") or "—"
            today = time.strftime("%Y-%m-%d")
            fired = fired[11:] if fired.startswith(today) else fired[5:] if len(fired) > 5 else fired
            line.append(fired, _st(P.ACCENT if a.get("fired", "").startswith(today) else P.DIM))
            if selected:
                line.stylize(_st(None, P.SELECT_BG))
            out.append_text(crop(line, w))
            out.append("\n")
        used = 1 + len(rows)
        ch = h - used - 2
        if ch >= 6:
            out.append("\n")
            out.append_text(self._chart(rows[self.sel][0], w, ch))
        return out

    def _chart(self, a: dict, w: int, h: int) -> Text:
        out = Text(no_wrap=True)
        title = f" {E.alert_text(a)}  ·  " + ("IV30 recorded history" if a["field"] == "IV30" else "6M")
        out.append(title, _st(P.MUTED, None, True))
        out.append("─" * max(0, w - len(title) - 2), _st("#1a1f28"))
        out.append("\n")
        prices, times, tf = self.app.alert_history(a)
        if len(prices) < 2:
            out.append("\n  no history yet", _st(P.DIM))
            return out
        level = a["level"]
        out.append_text(render_chart(w, h - 1, prices, [], times, tf, level, ref_label="level"))
        return out

    # -------- keys

    def action_move(self, d: int) -> None:
        self.sel = max(0, min(len(self.alerts()) - 1, self.sel + d))
        self.query_one("#al-body").refresh()

    def action_delete(self) -> None:
        if self.alerts():
            self.flash(self.app.alert_command(f"ALRT DEL {self.sel + 1}"))
            self.repaint()

    def action_back(self) -> None:
        cmd = self.query_one("#rs-cmd", Input)
        if self.focused is cmd:
            cmd.value = ""
            self.query_one("#al-body").focus()
            return
        self.app.pop_screen()
        self.app.call_after_refresh(self.app.action_focus_list)

    async def on_key(self, ev) -> None:
        cmd = self.query_one("#rs-cmd", Input)
        if self.focused is cmd:
            return
        ch = ev.character
        if cmd.value or (ch and ch.isalpha() and ch not in "jk"):
            ev.stop()
            ev.prevent_default()
            cmd.focus()
            if ev.key == "enter":
                cmd.action_submit()
            elif ev.key == "backspace":
                cmd.action_delete_left()
            elif ch and ch.isprintable():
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
        self.query_one("#al-body").focus()
        if not raw:
            return
        if raw.upper().split()[0] == "ALRT":
            self.flash(self.app.alert_command(raw))
            self.repaint()
        else:
            self.app.pop_screen()
            self.app.call_after_refresh(self.app.run_command, raw)
