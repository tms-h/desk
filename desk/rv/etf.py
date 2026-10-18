"""ETF: premium/discount to NAV, by group, with a top-holdings basket check for the selected fund.

Yahoo's navPrice is the last published NAV (yesterday's 4pm strike while the fund trades), so the
premium is only like-for-like when the fund's market is shut. While it trades, the screen rolls the
NAV forward with the top holdings' moves (maths.inav_proxy) and labels it.
"""

from __future__ import annotations

import random

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from .. import palette as P
from . import common as C
from . import feeds as F
from . import maths as M
from .common import st

GROUPS = [
    ("US EQUITY", ["SPY", "QQQ", "IWM", "DIA"]),
    ("SECTOR", ["XLF", "XLK", "XLE", "SMH", "XLU"]),
    ("CREDIT & RATES", ["HYG", "JNK", "LQD", "TLT", "EMB", "BKLN"]),
    ("INTL & COMMOD", ["EEM", "EWJ", "FXI", "GLD"]),
    ("ASX", ["STW.AX", "IOZ.AX", "VAS.AX", "VGS.AX"]),
]


# funds whose NAV is struck at a different time from the US close the price is from: the "premium"
# is mostly the move since the NAV strike (fair value), not a mispricing
ASYNC = {"EWJ": "Tokyo close", "FXI": "HK close", "EEM": "Asia/EM closes", "GLD": "London fix",
         "VGS.AX": "overseas closes"}
ASYNC = {k: v for k, v in ASYNC.items() if v}


def _short(name: str) -> str:
    for pre in ("State Street SPDR ", "State Street ", "SPDR ", "iShares ", "Invesco ", "VanEck ", "Vanguard "):
        if name.startswith(pre):
            return name[len(pre):]
    return name


def _demo_snapshot(symbols: list[str]) -> dict[str, dict]:
    out = {}
    for s in symbols:
        rnd = random.Random(s)
        px = 20 + rnd.random() * 600
        bond = s in ("HYG", "JNK", "LQD", "EMB", "BKLN")
        prem = rnd.gauss(0, 35 if bond else 4) / 1e4
        out[s] = {"symbol": s, "name": s + " Demo Fund", "type": "ETF", "nav": px / (1 + prem), "price": px,
                  "prev": px * (1 + rnd.gauss(0, 0.01)), "bid": px - 0.01, "ask": px + 0.01, "aum": rnd.random() * 5e11,
                  "ccy": "AUD" if s.endswith(".AX") else "USD", "tz": "", "time": None}
    return out


class EtfBody(Widget, can_focus=True):
    BINDINGS = [Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False)]

    def __init__(self, scr: "EtfScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def action_move(self, d: int) -> None:
        syms = self.scr.symbols()
        if syms:
            i = syms.index(self.scr.selected()) if self.scr.selected() in syms else 0
            self.scr.sel = syms[max(0, min(len(syms) - 1, i + d))]
            self.scr.want_holdings()
            self.scr.paint()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        scr = self.scr
        snap, err, _ = scr.got(scr.key, 600)
        if snap is None:
            return C.lines([Text(""), C.dim("no data" if err else "loading NAVs…")], w)
        right_w = 46 if w >= 150 else 0
        lw = w - right_w - (3 if right_w else 0)
        rows = self._table(snap, lw)
        room_t = h if right_w else max(10, h - 9)
        if len(rows) > room_t:  # keep the selected fund in view, header pinned
            sel_line = next((i for i, r in enumerate(rows) if r.plain.startswith("▸")), 0)
            top = max(1, min(sel_line - room_t // 2, len(rows) - room_t + 1))
            rows = [rows[0]] + rows[top: top + room_t - 1]
        if right_w:
            return C.lines(C.side_by_side(rows, self._detail(snap, right_w, h), lw, 3), w)
        room = h - len(rows) - 1
        if room >= 6:
            rows += [Text("─" * w, st(C.GUIDE))] + self._detail(snap, w, room)[:room]
        return C.lines(rows, w)

    def _table(self, snap: dict, w: int) -> list[Text]:
        scr = self.scr
        name_w = 24 if w >= 130 else 14 if w >= 100 else 0
        num = 9
        bar_half = max(4, (w - 8 - name_w - 3 * num - 8 - 8 - 6) // 2)
        out = []
        hdr = Text(no_wrap=True)
        hdr.append("  " + "ETF".ljust(8) + "".ljust(name_w) + "PRICE".rjust(num) + "NAV".rjust(num) + "  ", st(P.DIM))
        hdr.append("DISC".rjust(bar_half) + " " + "PREM".ljust(bar_half), st(P.DIM))
        hdr.append("bp".rjust(8) + "1D".rjust(8) + "AUM".rjust(num), st(P.DIM))
        out.append(hdr)
        sel = scr.selected()
        for title, syms in scr.groups():
            prems = [scr.premium(snap.get(s))[0] for s in syms]
            prems = [p for p in prems if p is not None]
            scale = max([abs(p) for p in prems] + [5.0])
            gh = Text(no_wrap=True)
            gh.append(f" {title}", st(P.MUTED, None, True))
            gh.append(f"  ±{scale:.0f}bp", st(P.DIM))
            out.append(Text(""))
            out.append(gh)
            for s in syms:
                d = snap.get(s)
                is_sel = s == sel
                bg = P.SELECT_BG if is_sel else None
                t = Text(no_wrap=True)
                t.append("▸ " if is_sel else "  ", st(P.ACCENT, bg))
                t.append(s.replace(".AX", "").ljust(8), st(P.ACCENT if is_sel else P.TEXT, bg, True))
                if name_w:
                    t.append(_short((d or {}).get("name") or "")[: name_w - 1].ljust(name_w), st(P.MUTED, bg))
                if not d or not d.get("price"):
                    t.append("no data".rjust(num), st(P.DIM, bg))
                    out.append(t)
                    continue
                prem, how = scr.premium(d)
                t.append(C.px(d["price"]).rjust(num), st(P.TEXT, bg))
                t.append(C.px(d.get("nav")).rjust(num) + "  ", st(P.MUTED, bg))
                if prem is None:
                    t.append(" " * (2 * bar_half + 1), st(None, bg))
                    t.append("no NAV".rjust(8), st(P.DIM, bg))
                else:
                    t.append_text(C.dbar(prem, scale, bar_half, C.RICH, C.CHEAP, thin=True))
                    col = C.RICH if prem > 0.5 else C.CHEAP if prem < -0.5 else P.MUTED
                    t.append((C.signed(prem, "{:+.1f}") + ("~" if how == "proxy" else "")).rjust(7), st(col, bg, True))
                    t.append("⧗" if s in ASYNC else " ", st(P.DIM, bg))
                chg = d["price"] / d["prev"] - 1 if d.get("prev") else None
                t.append((f"{chg * 100:+.2f}%".replace("-", "−") if chg is not None else "–").rjust(8),
                         st(P.MUTED if chg is None else P.UP if chg >= 0 else P.DOWN, bg))
                aum = d.get("aum")
                t.append((f"{aum / 1e9:,.0f}B" if aum and aum >= 1e9 else f"{aum / 1e6:,.0f}M" if aum else "–").rjust(num),
                         st(P.DIM, bg))

                out.append(t)
        return out

    def _detail(self, snap: dict, w: int, h: int) -> list[Text]:
        scr = self.scr
        s = scr.selected()
        d = snap.get(s) or {}
        out = [Text(no_wrap=True)]
        out[0].append(f" {s} ", st(P.BG, P.ACCENT, True))
        out[0].append(f"  top holdings vs the fund", st(P.MUTED))
        if s in ASYNC:
            out.append(Text(f" ⧗ NAV struck at {ASYNC[s]}: premium is mostly timing", st(P.DIM)))
        hold, err, _ = scr.got(f"hold:{s}", 1800)
        if hold is None:
            out.append(C.dim("no holdings data" if err else "loading holdings…"))
            return out
        hs, mv = hold["holdings"], hold["moves"]
        if not hs:
            out.append(C.dim("no holdings on Yahoo"))
            return out
        wmax = max(wt for _, _, wt in hs) or 1
        bar_w = max(4, w - 26)
        out.append(Text(""))
        for sym, _, wt in hs[: max(1, h - 8)]:
            t = Text(no_wrap=True)
            t.append(f" {sym[:8]:<8}", st(P.TEXT))
            t.append(f"{wt * 100:5.1f}% ", st(P.MUTED))
            n = max(1, round(wt / wmax * bar_w * 0.6))
            t.append("━" * n + " " * (int(bar_w * 0.6) - n + 1), st(C.lerp(P.ACCENT, P.PANEL, 0.4)))
            m = mv.get(sym)
            t.append((f"{m * 100:+.1f}%".replace("-", "−") if m is not None else "·").rjust(7),
                     st(P.DIM if m is None else P.UP if m >= 0 else P.DOWN))
            out.append(t)
        priced = [(wt, mv[sym]) for sym, _, wt in hs if sym in mv]
        if d.get("ccy") not in ("USD", None) or s.endswith(".AX") or s in ASYNC:
            out.append(Text(""))
            out.append(C.dim("basket trades in another session/currency"))
            return out
        cover = sum(wt for wt, _ in priced)
        out.append(Text(""))
        if priced:
            bret = sum(wt * r for wt, r in priced) / cover
            fret = mv.get(s)
            t = Text(no_wrap=True)
            t.append(" basket 1D ", st(P.DIM))
            t.append(f"{bret * 100:+.2f}%".replace("-", "−"), st(P.TEXT, None, True))
            if fret is not None:
                t.append("  fund ", st(P.DIM))
                t.append(f"{fret * 100:+.2f}%".replace("-", "−"), st(P.TEXT, None, True))
                t.append("  gap ", st(P.DIM))
                t.append(f"{(fret - bret) * 1e4:+.0f}bp".replace("-", "−"), st(P.ACCENT))
            out.append(t)
            t = Text(no_wrap=True)
            t.append(f" covers {cover * 100:.0f}% of the fund", st(P.DIM))
            out.append(t)
            if d.get("nav") and scr.trading(s):
                t = Text(" iNAV~ ", st(P.DIM))
                t.append(C.px(M.inav_proxy(d["nav"], [w_ for w_, _ in priced], [r for _, r in priced])),
                         st(P.ACCENT, None, True))
                out.append(t)
        else:
            out.append(C.dim("holdings not priced (bonds/other venues)"))
        return out


class EtfScreen(C.LensScreen):
    FUNC = "ETF"
    SWAP = ""

    def __init__(self, sec) -> None:
        self.sel = "SPY"
        super().__init__(sec)
        self._extra = []
        sym = (sec.yahoo or sec.ticker).upper()
        if sym and all(sym not in g for _, g in GROUPS) and sec.kind != "index":
            self._extra = [sym]

    def make_body(self) -> Widget:
        return EtfBody(self, id="etf")

    def title_text(self) -> Text:
        return Text("  premium / discount to NAV", st(P.MUTED))

    def hints(self):
        return [("↑↓ j k", "fund"), ("a-z", "command"), ("esc", "back")]

    def groups(self):
        snap, _, _ = self.got(self.key, 600)
        extra = [s for s in self._extra if snap is None or (snap.get(s) or {}).get("nav")]
        return GROUPS + ([("LOADED", extra)] if extra else [])

    def symbols(self) -> list[str]:
        return [s for _, g in self.groups() for s in g]

    def selected(self) -> str:
        syms = self.symbols()
        return self.sel if self.sel in syms else (syms[0] if syms else "")

    @property
    def key(self) -> str:
        return "etf:" + ",".join(self.symbols_all())

    def symbols_all(self) -> list[str]:
        return [s for _, g in GROUPS for s in g] + self._extra

    def on_mount(self) -> None:
        super().on_mount()
        syms = self.symbols_all()
        sym = (self.sec.yahoo or self.sec.ticker).upper()
        if sym in syms:  # start on the fund that was loaded
            self.sel = sym
        if self.app.demo:
            from .common import CACHE
            import time
            CACHE[self.key] = (time.monotonic(), _demo_snapshot([s for s in syms if s not in self._extra]), "")  # no fake NAV for a loaded stock
        else:
            self.want(self.key, lambda: self._merged(F.etf_snapshot(syms)), 600, self._loaded)
        self.want_holdings()
        self.set_interval(120, lambda: None if self.app.demo else self.want(self.key, lambda: self._merged(F.etf_snapshot(syms)), 600))

    def _merged(self, new: dict) -> dict:
        """Keep the last good NAV row for funds this fetch came back without one."""
        old, _, _ = self.got(self.key, 1e9)
        for s, d in (old or {}).items():
            if d.get("nav") and d.get("price") and not ((new.get(s) or {}).get("nav") and (new.get(s) or {}).get("price")):
                new[s] = {**d, "stale": True}
        return new

    def _loaded(self) -> None:
        snap, _, _ = self.got(self.key, 600)
        if snap and self._extra and not (snap.get(self._extra[0]) or {}).get("nav"):
            self.flash(f"{self._extra[0]}: no NAV on Yahoo (not an ETF?)")
        self.want_holdings()
        self.paint()

    def want_holdings(self) -> None:
        s = self.selected()
        if not s:
            return
        if self.app.demo:
            from .common import CACHE
            import time
            rnd = random.Random(s)
            hs = [(f"H{i}", f"Holding {i}", 0.08 / (1 + i * 0.4)) for i in range(10)]
            mv = {h: rnd.gauss(0, 0.012) for h, _, _ in hs}
            mv[s] = sum(w * mv[h] for h, _, w in hs) / sum(w for _, _, w in hs) + rnd.gauss(0, 0.0005)
            CACHE[f"hold:{s}"] = (time.monotonic(), {"holdings": hs, "moves": mv}, "")
            return
        self.want(f"hold:{s}", lambda: F.etf_holdings(s), 1800)

    def trading(self, s: str) -> bool:
        return not self.app.demo and C.is_open(s)

    def premium(self, d: dict | None) -> tuple[float | None, str]:
        """(bp, 'nav' | 'proxy'). While the fund trades, the published NAV is a day old: roll it with the
        basket when we have the holdings, otherwise no premium (it would compare today to yesterday)."""
        if not d or not d.get("nav") or not d.get("price"):
            return None, ""
        if self.trading(d["symbol"]):
            hold, _, _ = self.got(f"hold:{d['symbol']}", 1800)
            if hold:
                pr = [(w, hold["moves"][s]) for s, _, w in hold["holdings"] if s in hold["moves"]]
                if pr:
                    return M.premium_bp(d["price"], M.inav_proxy(d["nav"], [w for w, _ in pr], [r for _, r in pr])), "proxy"
            return None, ""
        return M.premium_bp(d["price"], d["nav"]), "nav"

    def chips(self, room: int) -> Text:
        snap, err, _ = self.got(self.key, 600)
        items = []
        if snap:
            prems = [(self.premium(snap.get(s))[0], s) for s in self.symbols() if s not in ASYNC]
            prems = [(p, s) for p, s in prems if p is not None]
            if prems:
                lo, hi = min(prems), max(prems)
                items.append(C.chip("widest disc", f"{lo[1].replace('.AX', '')} {C.signed(lo[0])}bp", C.CHEAP))
                items.append(C.chip("prem", f"{hi[1].replace('.AX', '')} {C.signed(hi[0])}bp", C.RICH))
        us_open = not self.app.demo and C.is_open("SPY")
        items.append(C.chip("NAV", "rolled by basket ~" if us_open else "last published", P.MUTED))
        tag = C.quotes_tag(self.app)
        if tag:
            items.append(C.chip("quotes", tag, P.ACCENT))
        items.append(C.chip("", "no NAV history", P.DIM))
        return C.chips_row(items, room)
