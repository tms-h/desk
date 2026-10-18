"""EM: earnings implied move vs what the stock actually did.

Implied move = ATM straddle / spot on the first expiry after the print (maths.straddle_move). The
event-only move strips normal diffusion out using the last expiry before the print
(maths.event_move). History: close-to-close reactions over the last 8 prints (maths.reaction_window).
"""

from __future__ import annotations

import math
import random
import time
from datetime import date, timedelta

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from .. import options as O
from .. import palette as P
from . import common as C
from . import feeds as F
from . import maths as M
from .common import st

N_PAST = 8


def _atm_straddle(ch: O.Chain) -> tuple[float, float, float] | None:
    """(strike, call mid, put mid) at the strike nearest spot with both mids."""
    best = None
    for r in ch.rows:
        if r.call is None or r.put is None or not r.call.mid or not r.put.mid:
            continue
        d = abs(r.strike - ch.spot)
        if best is None or d < best[0]:
            best = (d, r.strike, r.call.mid, r.put.mid)
    return best[1:] if best else None


def analyse(symbol: str, spot: float | None, demo: bool, demo_spot: float = 100.0) -> dict:
    if demo:
        return _demo(symbol, demo_spot)
    eds = F.earnings_dates(symbol, 14)
    today = date.today().isoformat()
    nxt = next((e for e in reversed(eds) if e["date"] >= today and e["eps"] is None), None)
    past = [e for e in eds if e["date"] < today and e["eps"] is not None][:N_PAST]
    out: dict = {"symbol": symbol, "next": nxt, "past": []}
    closes = F.daily_closes([symbol], "3y").get(symbol) or []
    ds, cs = [d for d, _ in closes], [c for _, c in closes]
    for e in past:
        w = M.reaction_window(ds, e["date"], e["amc"])
        if w:
            out["past"].append({**e, "move": M.reaction(cs[w[0]], cs[w[1]])})
    spot = spot or (cs[-1] if cs else None)
    out["spot"] = spot
    if nxt is None or not spot:
        return out
    exps = C.expiries(symbol, False)
    ev = date.fromisoformat(nxt["date"])
    first_ok = ev + timedelta(days=1) if nxt["amc"] else ev
    post = next((d for d in exps if d >= first_ok), None)
    pre = max((d for d in exps if d < first_ok and (d - date.today()).days >= 2), default=None)
    if post is None:
        return out
    ch = C.chain(symbol, post, spot, False)
    if ch is None:
        return out
    st_ = _atm_straddle(ch)
    out.update(post=post.isoformat(), post_dte=ch.dte, iv_post=O.atm_iv(ch), t_post=ch.t)
    if st_:
        k, cm, pm = st_
        out.update(k=k, straddle=cm + pm, move=M.straddle_move(cm, pm, ch.spot))
    if pre is not None:
        chp = C.chain(symbol, pre, spot, False)
        if chp is not None:
            out.update(pre=pre.isoformat(), iv_pre=O.atm_iv(chp))
    if out.get("iv_post"):
        out["ev_move"] = M.event_move(out["iv_post"], ch.t, out.get("iv_pre"))
    return out


def _demo(symbol: str, spot: float) -> dict:
    rnd = random.Random(symbol + "em")
    today = date.today()
    nxt = today + timedelta(days=rnd.randint(3, 40))
    move = 0.03 + rnd.random() * 0.06
    past = []
    d = nxt
    for _ in range(N_PAST):
        d -= timedelta(days=91)
        past.append({"date": d.isoformat(), "amc": True, "eps_est": 1.0, "eps": 1.0 + rnd.gauss(0.05, 0.05),
                     "move": rnd.gauss(0, move * 1.1)})
    post = nxt + timedelta(days=(4 - nxt.weekday()) % 7 or 7)
    return {"symbol": symbol, "next": {"date": nxt.isoformat(), "amc": True}, "past": past, "spot": spot,
            "post": post.isoformat(), "post_dte": (post - today).days, "k": round(spot), "straddle": spot * move,
            "move": move, "iv_post": 0.45, "iv_pre": 0.38, "ev_move": move * 0.7, "t_post": (post - today).days / 365}


def _pct(v: float | None, dp: int = 1) -> str:
    return "–" if v is None else f"{v * 100:+.{dp}f}%".replace("-", "−")


class EmBody(Widget, can_focus=True):
    BINDINGS = [Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False),
                Binding("enter", "open", show=False)]

    def __init__(self, scr: "EmScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def action_move(self, d: int) -> None:
        rows = self.scr.calendar()
        if rows:
            self.scr.cal_i = max(0, min(len(rows) - 1, self.scr.cal_i + d))
            self.refresh()

    def action_open(self) -> None:
        rows = self.scr.calendar()
        if rows:
            self.scr.app.run_from_research(f"{rows[self.scr.cal_i][0]} EM")

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        a, err, _ = scr.got(scr.key, 1800)
        right_w = 50 if w >= 150 else 0
        lw = w - right_w - (3 if right_w else 0)
        cal_h = 0 if right_w else max(0, min(12, h - 20))
        left = self._main(a, err, lw, h - (cal_h + 1 if cal_h else 0))
        if right_w:
            return C.lines(C.side_by_side(left, self._calendar(right_w, h), lw, 3), w)
        if cal_h >= 4:
            left = left[: h - cal_h - 1] + [Text("─" * w, st(C.GUIDE))] + self._calendar(w, cal_h)
        return C.lines(left, w)

    def _main(self, a: dict | None, err: str, w: int, h: int) -> list[Text]:
        if a is None:
            return [Text(""), C.dim("no data" if err else "loading earnings, closes and chains…")]
        out = [Text("")]
        nxt = a.get("next")
        if not nxt:
            out.append(C.dim("no upcoming earnings date on Yahoo"))
        move = a.get("move")
        spot = a.get("spot")
        # headline: the range the options price in
        if move and spot:
            t = Text(no_wrap=True)
            t.append("  ±", st(P.ACCENT))
            t.append(f"{move * 100:.1f}%", st(P.ACCENT, None, True))
            t.append("  implied by the ", st(P.DIM))
            t.append(f"{C.px(a.get('k'))} straddle {C.px(a.get('straddle'))}", st(P.TEXT))
            t.append(f"  ·  {a.get('post', '')[5:]} expiry {a.get('post_dte', '')}d", st(P.MUTED))
            out.append(t)
            t = Text(no_wrap=True)
            t.append("  range ", st(P.DIM))
            t.append(f"{C.px(spot * (1 - move))}", st(C.CHEAP))
            t.append(" ─── ", st(P.DIM))
            t.append(f"{C.px(spot)}", st(P.TEXT, None, True))
            t.append(" ─── ", st(P.DIM))
            t.append(f"{C.px(spot * (1 + move))}", st(C.RICH))
            ev = a.get("ev_move")
            if ev:
                t.append("     event-only ", st(P.DIM))
                t.append(f"±{ev * 100:.1f}%", st(P.TEXT, None, True))
                t.append(f"  (IV {a['iv_post'] * 100:.0f} vs {a['iv_pre'] * 100:.0f} pre)", st(P.DIM))
            out.append(t)
        elif nxt:
            out.append(C.dim("no options straddle for the post-earnings expiry"))
        past = list(reversed(a.get("past") or []))
        out.append(Text(""))
        if not past:
            out.append(C.dim("no past reactions"))
            return out
        # 1-day reactions compare with the event-only move; the straddle also prices the other days
        basis = a.get("ev_move") or move
        stats = M.move_stats([p["move"] for p in past], basis)
        t = Text(no_wrap=True)
        t.append(f"  LAST {len(past)} PRINTS", st(P.MUTED, None, True))
        t.append("   avg |move| ", st(P.DIM))
        t.append(f"{stats['mean_abs'] * 100:.1f}%", st(P.TEXT, None, True))
        if basis:
            t.append("   beat " + ("event-only" if a.get("ev_move") else "implied") + " ", st(P.DIM))
            t.append(f"{stats['beat']}/{stats['n']}", st(P.ACCENT, None, True))
            ratio = stats["mean_abs"] / basis
            t.append("   realised/implied ", st(P.DIM))
            t.append(f"{ratio:.2f}×", st(C.CHEAP if ratio > 1.05 else C.RICH if ratio < 0.85 else P.TEXT, None, True))
        out.append(t)
        out.append(Text(""))
        out += self._bars(past, basis, w, max(6, h - len(out) - 3))
        return out

    def _bars(self, past: list[dict], move: float | None, w: int, h: int) -> list[Text]:
        """One column group per print: up green, down red, amber guides at ±implied."""
        n = len(past)
        lab_w = 7
        col_w = max(3, min(16, (w - lab_w - 2) // n))
        bar_w = max(1, min(6, col_w - 2))
        scale = max([abs(p["move"]) for p in past] + [move or 0.0, 0.01]) * 1.05
        ph = h - 2
        ph -= 1 - ph % 2  # odd: the zero line in the middle, the same room up and down
        half = ph // 2
        rows = []
        guide = None if not move else round(move / scale * half)
        for r in range(ph):
            t = Text(no_wrap=True)
            level = half - r  # +half at top .. -half at bottom (0 = the zero line)
            lab = ""
            if guide and level == guide:
                lab = f"+{move * 100:.1f}"
            elif guide and level == -guide:
                lab = f"−{move * 100:.1f}"
            elif level == 0:
                lab = "0"
            t.append(lab.rjust(lab_w - 1) + " ", st(P.ACCENT if lab and lab != "0" else P.DIM))
            for p in past:
                v = p["move"] / scale * half
                up = v >= 0
                filled = (0 < level <= v + 0.5) if up else (v - 0.5 <= level < 0)
                cell = "█" * bar_w if filled else ("─" if level == 0 else " ") * bar_w
                gl = guide and abs(level) == guide and not filled
                colr = (P.UP if up else P.DOWN) if filled else (C.lerp(P.ACCENT, P.PANEL, 0.4) if gl else C.GUIDE)
                if gl:
                    cell = "╌" * bar_w
                lpad = (col_w - bar_w) // 2
                t.append(("─" if level == 0 else " ") * lpad, st(C.GUIDE))
                t.append(cell, st(colr))
                t.append(("─" if level == 0 else " ") * (col_w - bar_w - lpad), st(C.GUIDE))
            rows.append(t)
        vals = Text(" " * lab_w, no_wrap=True)
        dates = Text(" " * lab_w, no_wrap=True)
        for p in past:
            beat = move is not None and abs(p["move"]) > move
            vals.append(_pct(p["move"]).center(col_w)[:col_w], st(P.TEXT if beat else P.MUTED, None, beat))
            d = date.fromisoformat(p["date"])
            dates.append(d.strftime("%b%y").center(col_w)[:col_w], st(P.DIM))
        return rows + [vals, dates]

    def _calendar(self, w: int, h: int) -> list[Text]:
        scr = self.scr
        out = [Text(" WATCHLIST EARNINGS", st(P.MUTED, None, True))]
        rows = scr.calendar()
        pending = scr.cal_pending()
        if not rows:
            out.append(C.dim("loading…" if pending else "no upcoming dates"))
            return out
        hdr = Text(no_wrap=True)
        bar_w = max(6, min(40, w - 30))
        hdr.append("  " + "".ljust(6) + "date".ljust(8) + "in".rjust(4) + "  ", st(P.DIM))
        hdr.append("━ event move", st(P.ACCENT))
        hdr.append("  ┃ avg past".ljust(bar_w - 12) + "%".rjust(6), st(P.DIM))
        out.append(hdr)
        mx = max([r[4] or 0 for r in rows] + [r[5] or 0 for r in rows] + [0.02])
        for i, (sym, d, days, amc, mv, avg) in enumerate(rows[: max(1, h - 3)]):
            sel = i == scr.cal_i
            bg = P.SELECT_BG if sel else None
            t = Text(no_wrap=True)
            t.append("▸ " if sel else "  ", st(P.ACCENT, bg))
            t.append(sym[:6].ljust(6), st(P.ACCENT if sel else P.TEXT, bg, True))
            t.append(date.fromisoformat(d).strftime("%a %d").ljust(8), st(P.MUTED, bg))
            t.append(f"{days}d".rjust(4) + ("ᴬ" if amc else "ᴮ") + " ", st(P.DIM, bg))
            cells = [" "] * bar_w
            sty = [st(None, bg)] * bar_w
            if mv:
                n = max(1, round(mv / mx * (bar_w - 1)))
                for j in range(n):
                    cells[j], sty[j] = "━", st(P.ACCENT, bg)
            if avg:
                j = min(bar_w - 1, round(avg / mx * (bar_w - 1)))
                cells[j], sty[j] = "┃", st(P.TEXT, bg, True)
            for g, s_ in zip(cells, sty):
                t.append(g, s_)
            t.append((f"{mv * 100:.1f}" if mv else "·").rjust(6), st(P.ACCENT if mv else P.DIM, bg, bool(mv)))
            out.append(t)
        if pending:
            out.append(Text(f"  +{pending} loading", st(P.DIM)))
        return out


class EmScreen(C.LensScreen):
    FUNC = "EM"
    OPTIONS = True

    def __init__(self, sec) -> None:
        self.cal_i = 0
        super().__init__(sec)

    def make_body(self) -> Widget:
        return EmBody(self, id="em")

    @property
    def symbol(self) -> str:
        return C.opt_symbol(self.sec)

    @property
    def key(self) -> str:
        return f"em:{self.symbol}"

    def hints(self):
        return [("↑↓ j k", "calendar"), ("⏎", "open name"), ("a-z", "command"), ("esc", "back")]

    def _spot(self, s) -> float | None:
        return s.last if (s.has_quote or self.app.demo) and s.last else None

    def on_mount(self) -> None:
        super().on_mount()
        sym, spot, demo, last = self.symbol, self._spot(self.sec), self.app.demo, self.sec.last or 100.0
        self.want(self.key, lambda: analyse(sym, spot, demo, last), 1800)
        names = [(s.yahoo or s.ticker, self._spot(s), s.last or 100.0) for s in self.app.secs if s.kind == "equity"]
        self._cal_names = [n for n, _, _ in names]

        def run_all() -> int:
            for n, sp, ls in names:
                k = f"em:{n}"
                c = C.CACHE.get(k)
                if c and c[1] is not None and time.monotonic() - c[0] < 1800:
                    continue
                try:
                    C.CACHE[k] = (time.monotonic(), analyse(n, sp, demo, ls), "")
                except Exception as e:
                    C.CACHE[k] = (time.monotonic(), None, str(e)[:40])
                try:
                    self.app.call_from_thread(self.paint)
                except Exception:
                    return 0
            return len(names)

        self.want("emcal:" + ",".join(self._cal_names), run_all, 1800)

    def calendar(self) -> list[tuple]:
        out = []
        today = date.today()
        for n in getattr(self, "_cal_names", []):
            a = (C.CACHE.get(f"em:{n}") or (0, None, ""))[1]
            if not a or not a.get("next"):
                continue
            d = a["next"]["date"]
            past = a.get("past") or []
            avg = sum(abs(p["move"]) for p in past) / len(past) if past else None
            out.append((n.replace(".AX", ""), d, (date.fromisoformat(d) - today).days, a["next"]["amc"],
                        a.get("ev_move") or a.get("move"), avg))
        return sorted(out, key=lambda r: r[1])

    def cal_pending(self) -> int:
        return sum(1 for n in getattr(self, "_cal_names", []) if f"em:{n}" not in C.CACHE)

    def chips(self, room: int) -> Text:
        a, _, _ = self.got(self.key, 1800)
        items = []
        if a and a.get("next"):
            nx = a["next"]
            d = date.fromisoformat(nx["date"])
            when = "after close" if nx["amc"] else "before open"
            if nx.get("guess_time"):
                when = "time tbc"
            items.append(C.chip("EARNINGS", f"{d.strftime('%a %d %b')} {when}", P.ACCENT))
            items.append(C.chip("in", f"{(d - date.today()).days}d"))
        if a and a.get("move"):
            items.append(C.chip("IMPLIED", f"±{a['move'] * 100:.1f}%", P.ACCENT))
        tag = C.quotes_tag(self.app)
        if tag:
            items.append(C.chip("quotes", tag, P.ACCENT))
        return C.chips_row(items, room)
