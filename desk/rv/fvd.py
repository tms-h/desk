"""FVD: index futures fair value and basis.

Fair value F = S e^{(r - q) t} (maths.fair_future) with r the 13-week bill (continuous) and q the
ETF proxy's trailing yield (SPY for SPX ...); t runs to the 09:30 ET special opening quotation on the
expiry date. The implied financing rate (maths.implied_financing) against the bill says whether the
future is rich (sell futures / buy stock) or cheap. Future and index are matched on the same
minute bar, so the after-hours futures session (16:00-17:00 ET) never leaks into the basis.
"""

from __future__ import annotations

import math
import random
import time
from datetime import date, datetime, timedelta

from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from .. import options as O
from .. import palette as P
from . import common as C
from . import feeds as F
from . import maths as M
from .common import st

ROWS = [("ES=F", "^GSPC", "SPY", "S&P 500"), ("NQ=F", "^NDX", "QQQ", "Nasdaq 100"),
        ("RTY=F", "^RUT", "IWM", "Russell 2000"), ("YM=F", "^DJI", "DIA", "Dow")]


def _t(expiry: str, at: datetime) -> float:
    exp = datetime.combine(date.fromisoformat(expiry), datetime.min.time(), O.ET).replace(hour=9, minute=30)
    return max(0.0, (exp - at).total_seconds() / (365 * 86400))


def compute(pairs: dict, meta: dict, ylds: dict, bill: float) -> list[dict]:
    r = M.bill_to_cont(bill)
    out = []
    for fut, idx, etf, name in ROWS:
        row = {"fut": fut, "idx": idx, "name": name, "r": r, "q": ylds.get(etf), "series": []}
        m = meta.get(fut) or {}
        row["contract"] = (m.get("contract") or fut).split(".")[0]
        row["expiry"] = m.get("expiry")
        pts = pairs.get(fut) or []
        if not pts or not row["expiry"] or row["q"] is None:
            out.append(row)
            continue
        q = row["q"]
        for ts, f, s in pts[::15] + [pts[-1]]:
            t = _t(row["expiry"], datetime.fromisoformat(ts))
            ri = M.implied_financing(f, s, q, t)
            if ri is not None:
                row["series"].append((ts, ri))
        ts, f, s = pts[-1]
        at = datetime.fromisoformat(ts)
        t = _t(row["expiry"], at)
        fair = M.fair_future(s, r, q, t)
        row.update(at=ts, f=f, s=s, t=t, dte=(date.fromisoformat(row["expiry"]) - at.date()).days, fair=fair,
                   basis=f - s, fair_basis=fair - s, mis=f - fair, mis_bp=M.premium_bp(f, fair),
                   r_impl=M.implied_financing(f, s, q, t))
        out.append(row)
    return out


def fetch() -> list[dict]:
    pairs = F.minute_pairs([(f, i) for f, i, _, _ in ROWS])
    meta = F.future_meta([f for f, _, _, _ in ROWS])
    ylds = F.yields([e for _, _, e, _ in ROWS])
    import yfinance as yf
    h = yf.Ticker("^IRX").history(period="5d")
    bill = float(h["Close"].dropna().iloc[-1]) / 100.0
    rows = compute(pairs, meta, ylds, bill)
    for r in rows:
        r["bill"] = bill
    return rows


def demo() -> list[dict]:
    now = datetime.now(O.ET).replace(second=0, microsecond=0)
    exp = date.today() + timedelta(days=60)
    pairs, meta, ylds = {}, {}, {}
    for fut, idx, etf, _ in ROWS:
        rnd = random.Random(fut)
        s = {"ES=F": 7600, "NQ=F": 29000, "RTY=F": 2700, "YM=F": 52000}[fut]
        q = 0.005 + rnd.random() * 0.01
        pts = []
        for k in range(600, 0, -1):
            ts = now - timedelta(minutes=k)
            s *= math.exp(rnd.gauss(0, 0.0004))
            t = (exp - ts.date()).days / 365
            prem = 0.0003 + rnd.gauss(0, 0.0002)
            pts.append((ts.isoformat(), s * math.exp((0.0415 - q) * t) * (1 + prem), s))
        pairs[fut], meta[fut], ylds[etf] = pts, {"expiry": exp.isoformat(), "contract": fut[:-2] + "Z6"}, q
    rows = compute(pairs, meta, ylds, 0.0407)
    for r in rows:
        r["bill"] = 0.0407
    return rows


class FvdBody(Widget, can_focus=True):
    BINDINGS = [Binding("up,k", "move(-1)", show=False), Binding("down,j", "move(1)", show=False)]

    def __init__(self, scr: "FvdScreen", **kw) -> None:
        super().__init__(**kw)
        self.scr = scr

    def action_move(self, d: int) -> None:
        self.scr.cur = max(0, min(len(ROWS) - 1, self.scr.cur + d))
        self.refresh()

    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        rows, err, _ = self.scr.got("fvd", 300)
        if rows is None:
            return C.lines([Text(""), C.dim("no data" if err else "loading futures, index minutes, yields…")], w)
        out = [Text("")] + self._table(rows, w)
        room = h - len(out) - 2
        if room >= 6:
            out += [Text(""), Text("─" * w, st(C.GUIDE))] + self._chart(rows[self.scr.cur], w, room - 1)
        return C.lines(out, w)

    def _table(self, rows: list[dict], w: int) -> list[Text]:
        narrow = w < 120
        cols = [("", 2), ("FUT", 7), ("INDEX", 8 if not narrow else 0), ("FUTURE", 11), ("CASH", 11),
                ("BASIS", 8), ("FAIR", 8), ("RICH/CHEAP pt", 14), ("bp", 7), ("IMPL r", 8), ("vs bill", 9), ("DTE", 5)]
        hdr = Text(no_wrap=True)
        for lab, wd in cols:
            if wd:
                hdr.append(lab.rjust(wd) if lab not in ("FUT", "INDEX") else lab.ljust(wd), st(P.DIM))
        bar_half = max(3, min(12, (w - hdr.cell_len - 4) // 2))
        hdr.append("   " + "cheap".ljust(bar_half) + " " + "rich".rjust(bar_half), st(P.DIM))
        out = [hdr]
        scale = max([abs(r.get("mis_bp") or 0) for r in rows] + [3.0])
        for i, r in enumerate(rows):
            sel = i == self.scr.cur
            bg = P.SELECT_BG if sel else None
            t = Text(no_wrap=True)
            t.append("▸ " if sel else "  ", st(P.ACCENT, bg))
            t.append(r["contract"][:7].ljust(7), st(P.ACCENT if sel else P.TEXT, bg, True))
            if not narrow:
                t.append(r["idx"].ljust(8), st(P.MUTED, bg))
            if "f" not in r:
                t.append("no data".rjust(11), st(P.DIM, bg))
                out.append(t)
                continue
            mis, mbp = r["mis"], r["mis_bp"]
            col = C.RICH if mbp > 1 else C.CHEAP if mbp < -1 else P.TEXT
            t.append(C.px(r["f"]).rjust(11) + C.px(r["s"]).rjust(11), st(P.TEXT, bg))
            t.append(C.signed(r["basis"], "{:+.2f}").rjust(8), st(P.TEXT, bg))
            t.append(C.signed(r["fair_basis"], "{:+.2f}").rjust(8), st(P.MUTED, bg))
            t.append(C.signed(mis, "{:+.2f}").rjust(14), st(col, bg, True))
            t.append(C.signed(mbp, "{:+.1f}").rjust(7), st(col, bg))
            t.append(f"{r['r_impl'] * 100:.2f}%".rjust(8), st(P.ACCENT if sel else P.TEXT, bg))
            spread = (r["r_impl"] - r["r"]) * 1e4
            t.append(C.signed(spread).rjust(7) + "bp", st(col, bg))
            t.append(f"{r['dte']}".rjust(5), st(P.DIM, bg))
            t.append("   ")
            t.append_text(C.dbar(mbp, scale, bar_half, C.RICH, C.CHEAP, thin=True))
            out.append(t)
        r0 = next((r for r in rows if "f" in r), None)
        if r0:
            foot = Text(no_wrap=True)
            foot.append("\n  bill ", st(P.DIM))
            foot.append(f"{r0['bill'] * 100:.2f}% disc → {r0['r'] * 100:.2f}% cont", st(P.MUTED))
            foot.append("   q ", st(P.DIM))
            foot.append("  ".join(f"{e} {rr['q'] * 100:.2f}%" for (_, _, e, _), rr in zip(ROWS, rows) if rr.get("q") is not None),
                        st(P.MUTED))
            out += foot.split("\n")
        return out

    def _chart(self, r: dict, w: int, h: int) -> list[Text]:
        """Implied financing rate over the last sessions (synchronous minutes), bill rate dashed."""
        title = Text(no_wrap=True)
        title.append(f" {r['contract']} ", st(P.BG, P.ACCENT, True))
        title.append("  implied financing, last 5 sessions, vs the bill", st(P.MUTED))
        ser = [v for _, v in r.get("series") or []]
        if len(ser) < 5:
            return [title, C.dim("not enough synchronous minutes")]
        lab_w = 8
        pw = w - lab_w - 1
        # stretch (or average) the series onto exactly pw columns
        n = len(ser)
        vals = [ser[min(n - 1, int(c * n / pw))] if n < pw else
                sum(ser[int(c * n / pw): max(int(c * n / pw) + 1, int((c + 1) * n / pw))]) /
                max(1, int((c + 1) * n / pw) - int(c * n / pw)) for c in range(pw)]
        bill = r["r"]
        lo, hi = min(vals + [bill]), max(vals + [bill])
        pad = (hi - lo) * 0.1 or 0.001
        lo, hi = lo - pad, hi + pad
        ph = h - 2
        py = ph * 2

        def pix(v: float) -> int:
            return max(0, min(py - 1, py - 1 - round((v - lo) / (hi - lo) * (py - 1))))

        bill_r = pix(bill) // 2
        grid = [[(" ", None) for _ in range(pw)] for _ in range(ph)]
        for c in range(pw):
            grid[bill_r][c] = ("╌", C.lerp(P.ACCENT, P.PANEL, 0.4))
        px_on: dict[tuple[int, int], str] = {}
        prev = None
        for c, v in enumerate(vals):
            p = pix(v)
            colr = C.lerp(C.RICH if v > bill else C.CHEAP, P.PANEL, 0.1)
            a, b = (p, p) if prev is None else (min(p, prev), max(p, prev))
            for q in range(a, b + 1):  # join to the previous column so the line never breaks
                px_on[(c, q)] = colr
            prev = p
        for (c, q), colr in px_on.items():
            r_, top = q // 2, q % 2 == 0
            other = (c, q + 1) if top else (c, q - 1)
            if other in px_on:
                grid[r_][c] = ("█", colr)
            else:
                grid[r_][c] = ("▀" if top else "▄", colr)
        out = [title]
        for i, row in enumerate(grid):
            t = Text(no_wrap=True)
            lab = f"{hi * 100:.2f}%" if i == 0 else f"{lo * 100:.2f}%" if i == ph - 1 else \
                f"{bill * 100:.2f}%" if i == bill_r else ""
            t.append(lab.rjust(lab_w - 1) + " ", st(P.ACCENT if i == bill_r else P.DIM))
            for g, colr in row:
                t.append(g, st(colr))
            out.append(t)
        ts = r.get("series") or []
        foot = Text(" " * lab_w, no_wrap=True)
        a, b = ts[0][0][5:16].replace("T", " "), ts[-1][0][5:16].replace("T", " ")
        foot.append(a.ljust(pw - len(b)) + b, st(P.DIM))
        out.append(foot)
        return out


class FvdScreen(C.LensScreen):
    FUNC = "FVD"

    def __init__(self, sec) -> None:
        sym = (sec.yahoo or sec.ticker).upper()
        self.cur = next((i for i, r in enumerate(ROWS) if sym in r[:3]), 0)
        super().__init__(sec)

    def make_body(self) -> Widget:
        return FvdBody(self, id="fvd")

    def title_text(self) -> Text:
        return Text("  index futures fair value", st(P.MUTED))

    def hints(self):
        return [("↑↓ j k", "contract"), ("a-z", "command"), ("esc", "back")]

    def on_mount(self) -> None:
        super().on_mount()
        if self.app.demo:
            C.CACHE["fvd"] = (time.monotonic(), demo(), "")
        else:
            self.want("fvd", fetch, 300)
            self.set_interval(120, lambda: self.want("fvd", fetch, 120))
        self.paint()

    def chips(self, room: int) -> Text:
        rows, _, _ = self.got("fvd", 300)
        items = []
        r = next((x for x in rows or [] if "at" in x), None)
        if r:
            at = datetime.fromisoformat(r["at"]).astimezone(O.ET)
            items.append(C.chip("synced at", at.strftime("%a %H:%M ET"), P.ACCENT))
            items.append(C.chip("bill", f"{r['r'] * 100:.2f}%"))
            items.append(C.chip("expiry", f"{r['expiry'][5:]} · {r['dte']}d"))
        items.append(C.chip("", "q = ETF trailing yield", P.DIM))
        return C.chips_row(items, room)
