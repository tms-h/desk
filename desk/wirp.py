"""WIRP-lite: what 30-day fed funds futures (ZQ, CBOT via Yahoo) imply for the policy rate.

Each ZQ contract settles on 100 minus the month's average effective fed funds rate (EFFR). Odds are
computed only for the next FOMC meeting, the CME FedWatch way, and only when the needed contracts and
today's EFFR are all present; later months show the implied rate path without odds.
"""

from __future__ import annotations

import calendar
import csv
import io
import threading
import time
import urllib.request
from dataclasses import dataclass
from datetime import date, timedelta

from rich.text import Text
from textual.widget import Widget

from . import palette as P
from .market import MarketBody, MarketScreen, hbar, load_json, mix, rbar, save_json, st
from .widgets import crop

# FOMC decision days (second day of each meeting), from the Fed's published 2026 calendar.
FOMC = [date(2026, 1, 28), date(2026, 3, 18), date(2026, 4, 29), date(2026, 6, 17), date(2026, 7, 29),
        date(2026, 9, 16), date(2026, 10, 28), date(2026, 12, 9)]
CODES = "FGHJKMNQUVXZ"
MONTHS = 14
FRED = "https://fred.stlouisfed.org/graph/fredgraph.csv?id={sid}&cosd={start}"
TTL = 900.0

# ---------------------------------------------------------------- pure maths (ported as-is; see tests/vectors_wirp.json)


def contract(y: int, m: int) -> str:
    return f"ZQ{CODES[m - 1]}{y % 100:02d}.CBT"


def months_from(d: date, n: int) -> list[tuple[int, int]]:
    out, y, m = [], d.year, d.month
    for _ in range(n):
        out.append((y, m))
        y, m = (y + 1, 1) if m == 12 else (y, m + 1)
    return out


def meeting_in(y: int, m: int, meetings: list[date]) -> date | None:
    return next((d for d in meetings if d.year == y and d.month == m), None)


def post_meeting_rate(meet: date, pre: float, implied: dict[tuple[int, int], float],
                      meetings: list[date]) -> tuple[float, str] | None:
    """Rate implied for after `meet` (percent), and which contract gave it.

    Prefer the next month's contract when that month has no meeting (its average is the post rate);
    otherwise back it out of the meeting month: avg = (pre*d + post*(N-d)) / N, new rate from day d+1."""
    y, m = meet.year, meet.month
    ny, nm = (y + 1, 1) if m == 12 else (y, m + 1)
    if (ny, nm) in implied and meeting_in(ny, nm, meetings) is None:
        return implied[(ny, nm)], contract(ny, nm)
    if (y, m) in implied:
        n = calendar.monthrange(y, m)[1]
        d = meet.day
        if n - d >= 1:
            return (implied[(y, m)] * n - pre * d) / (n - d), contract(y, m)
    return None


def odds(pre: float, post: float, step: float = 0.25) -> list[tuple[int, float]]:
    """Probabilities over moves in bp, splitting the implied change between the two nearest
    multiples of `step` (FedWatch style). [(move_bp, prob)], probs sum to 1."""
    move = (post - pre) / step
    lo = int(move // 1)
    frac = move - lo
    out = [(lo * round(step * 100), 1 - frac)]
    if frac > 1e-9:
        out.append(((lo + 1) * round(step * 100), frac))
    return out


# ---------------------------------------------------------------- data


@dataclass
class WirpData:
    effr: float | None
    effr_day: date | None
    lo: float | None
    hi: float | None
    implied: dict[tuple[int, int], float]  # (y, m) -> 100 - price
    settle_day: date | None


_STATE: dict = {"at": 0.0, "data": None, "err": "", "busy": False, "stale": False}
_LOCK = threading.Lock()


def _fred_last(sid: str) -> tuple[date, float] | None:
    start = (date.today() - timedelta(days=20)).isoformat()
    req = urllib.request.Request(FRED.format(sid=sid, start=start), headers={"User-Agent": "desk/0.1"})
    with urllib.request.urlopen(req, timeout=20) as r:
        rows = list(csv.reader(io.StringIO(r.read().decode())))[1:]
    for d, v in reversed(rows):
        try:
            return date.fromisoformat(d), float(v)
        except ValueError:
            continue
    return None


def fetch() -> WirpData:
    import yfinance as yf

    keys = months_from(date.today(), MONTHS)
    syms = [contract(y, m) for y, m in keys]
    df = yf.download(syms, period="5d", progress=False, auto_adjust=False, threads=True)["Close"]
    implied, settle = {}, None
    for k, s in zip(keys, syms):
        if s in df:
            col = df[s].dropna()
            if len(col):
                implied[k] = round(100 - float(col.iloc[-1]), 4)
                settle = max(settle, col.index[-1].date()) if settle else col.index[-1].date()
    effr = lo = hi = None
    try:
        e = _fred_last("EFFR")
        effr, eday = (e[1], e[0]) if e else (None, None)
        lo = (_fred_last("DFEDTARL") or (None, None))[1]
        hi = (_fred_last("DFEDTARU") or (None, None))[1]
    except Exception:
        eday = None
    return WirpData(effr, eday, lo, hi, implied, settle)


def _to_json(d: WirpData) -> dict:
    return {"effr": d.effr, "effr_day": d.effr_day.isoformat() if d.effr_day else None, "lo": d.lo, "hi": d.hi,
            "implied": {f"{y}-{m}": v for (y, m), v in d.implied.items()},
            "settle_day": d.settle_day.isoformat() if d.settle_day else None}


def _from_json(j: dict) -> WirpData:
    return WirpData(j["effr"], date.fromisoformat(j["effr_day"]) if j["effr_day"] else None, j["lo"], j["hi"],
                    {tuple(map(int, k.split("-"))): v for k, v in j["implied"].items()},
                    date.fromisoformat(j["settle_day"]) if j["settle_day"] else None)


def demo() -> WirpData:
    t = date.today()
    keys = months_from(t, MONTHS)
    path = [3.885, 3.80, 3.72, 3.66, 3.60, 3.55, 3.50, 3.47, 3.45, 3.44, 3.43, 3.43, 3.42, 3.42]
    return WirpData(3.88, t - timedelta(days=1), 3.75, 4.00, dict(zip(keys, path)), t - timedelta(days=1))


def want(scr) -> None:
    with _LOCK:
        if _STATE["data"] is None:
            got = load_json("wirp.json")
            if got:
                try:
                    _STATE.update(data=_from_json(got[1]), at=time.monotonic() - got[0], stale=got[0] > 86400 * 3)
                except Exception:
                    pass
        if _STATE["busy"] or (_STATE["data"] and time.monotonic() - _STATE["at"] < TTL):
            return
        _STATE["busy"] = True

    def run() -> None:
        try:
            d = fetch()
            if not d.implied:
                raise RuntimeError("no ZQ quotes")
            save_json("wirp.json", _to_json(d))
            _STATE.update(data=d, at=time.monotonic(), err="", stale=False)
        except Exception as e:
            _STATE.update(err=str(e)[:60], stale=_STATE["data"] is not None)
        finally:
            _STATE["busy"] = False
        scr.refresh_soon()

    threading.Thread(target=run, daemon=True).start()


# ---------------------------------------------------------------- screen


def _mlabel(y: int, m: int) -> str:
    return f"{calendar.month_abbr[m]} {y % 100:02d}"


class WirpBody(MarketBody):
    def render(self) -> Text:
        w, h = self.size.width, self.size.height
        d: WirpData | None = self.scr.data()
        out = Text(no_wrap=True, overflow="crop")
        if d is None:
            out.append(f"\n  {'loading ZQ futures…' if _STATE['busy'] else 'no data'}", st(P.DIM))
            return out
        today = date.today()
        nxt = next((m for m in FOMC if m >= today), None)
        out.append_text(self._next(d, nxt, today, w))
        out.append("\n\n")
        out.append_text(self._path(d, w, max(3, h - 7)))
        return crop(out, w)

    def _next(self, d: WirpData, meet: date | None, today: date, w: int) -> Text:
        t = Text(no_wrap=True)
        if meet is None:
            t.append(" next FOMC date not in calendar", st(P.DIM))
            return t
        t.append(" NEXT FOMC ", st(P.BG, P.ACCENT, True))
        t.append(f" {meet.strftime('%a %d %b')} ", st(P.ACCENT, None, True))
        t.append(f" {(meet - today).days}d", st(P.DIM))
        t.append("\n")
        if d.effr is None:
            t.append("\n  no EFFR · odds not computed", st(P.DIM))
            return t
        got = post_meeting_rate(meet, d.effr, d.implied, FOMC)
        if got is None:
            t.append("\n  contract for that month missing · odds not computed", st(P.DIM))
            return t
        post, src = got
        probs = sorted(odds(d.effr, post), key=lambda x: x[0])
        bw = max(20, w - 30)
        bar = Text(no_wrap=True)
        bar.append(" ")
        used = 0
        for i, (bp, p) in enumerate(probs):
            cells = bw - used if i == len(probs) - 1 else int(round(p * bw))
            used += cells
            lab = "hold" if bp == 0 else f"{'cut' if bp < 0 else 'hike'} {abs(bp)}"
            text = f" {lab} {p * 100:.0f}% "
            col = P.MUTED if bp == 0 else P.DOWN if bp < 0 else P.UP
            fill = P.RAISED if bp == 0 else P.DOWN_FILL if bp < 0 else P.UP_FILL
            seg = text.center(cells) if cells >= len(text) else " " * cells
            bar.append(seg, st(col, fill, True))
        t.append("\n")
        t.append_text(bar)
        t.append("\n\n")
        t.append(" implied after ", st(P.DIM))
        t.append(f"{post:.3f}%", st(P.ACCENT, None, True))
        t.append(f"  {(post - d.effr) * 100:+.1f}bp", st(P.UP if post > d.effr else P.DOWN if post < d.effr else P.MUTED))
        t.append(f" vs EFFR {d.effr:.2f}", st(P.DIM))
        t.append(f"   from {src}", st(P.DIM))
        return t

    def _path(self, d: WirpData, w: int, rows: int) -> Text:
        """Implied monthly average rate per contract month, as bp from today's EFFR on a centred scale."""
        t = Text(no_wrap=True)
        t.append(" IMPLIED PATH ", st(P.TEXT, P.RAISED, True))
        t.append("  bp vs EFFR", st(P.DIM))
        t.append("\n")
        if d.effr is None:
            t.append("  no EFFR", st(P.DIM))
            return t
        keys = sorted(d.implied)[:rows]
        moves = [(d.implied[k] - d.effr) * 100 for k in keys]
        span = max(25.0, max((abs(x) for x in moves), default=25))
        lab_w = 18
        total = max(12, min(80, w - lab_w - 22))
        neg, pos = any(x < -0.5 for x in moves), any(x > 0.5 for x in moves)
        # one-sided when every month moves the same way; centred only when the path crosses EFFR
        left = total // 2 if neg and pos else total if neg else 0
        right = total - left
        down, up = mix(P.DOWN, P.BG, 0.4), mix(P.UP, P.BG, 0.4)
        for k, x in zip(keys, moves):
            meet = meeting_in(k[0], k[1], FOMC)
            line = Text(no_wrap=True)
            line.append(f" {_mlabel(*k)}", st(P.TEXT, None, True))
            line.append(f" ◆ FOMC {meet.day:>2}" if meet else " " * 11, st(P.ACCENT))
            line.append(" " * max(0, lab_w - line.cell_len))
            if left:
                line.append(rbar(-x / span, left) if x < 0 else " " * left, st(down))
            line.append("│", st(P.GRID))
            if right:
                line.append(hbar(x / span, right) if x > 0 else " " * right, st(up))
            line.append(f" {x:+5.1f}", st(P.DOWN if x < -0.5 else P.UP if x > 0.5 else P.MUTED, None, True))
            line.append(f"  {d.implied[k]:.3f}%", st(P.MUTED))
            t.append_text(line)
            t.append("\n")
        return t


class WirpScreen(MarketScreen):
    FUNC = "WIRP"

    def make_body(self) -> Widget:
        return WirpBody(self, id="wirp")

    def data(self) -> WirpData | None:
        return demo() if self.app.demo else _STATE["data"]

    def on_mount(self) -> None:
        super().on_mount()
        if not self.app.demo:
            want(self)
            self.paint()

    def market_chips(self) -> list[tuple[str, str]]:
        d = self.data()
        out = [("fed funds futures (ZQ)", P.TEXT)]
        if self.app.demo:
            out.append(("SAMPLE", P.DIM))
        if d is None:
            return out + [("loading…" if _STATE["busy"] else "no data", P.DIM)]
        if d.lo is not None and d.hi is not None:
            out.append((f"target {d.lo:.2f}–{d.hi:.2f}", P.TEXT))
        if d.effr is not None:
            out.append((f"EFFR {d.effr:.2f} ({d.effr_day.strftime('%d %b') if d.effr_day else '?'})", P.ACCENT))
        if d.settle_day:
            out.append((f"ZQ close {d.settle_day.strftime('%d %b')} · delayed", P.DIM))
        out.append(("odds: next meeting only", P.DIM))
        if _STATE["stale"]:
            out.append(("stale", P.ACCENT))
        return out

    def hints(self) -> list[tuple[str, str]]:
        return [("a-z", "command")]
