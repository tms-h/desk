"""Pricing, parity and relative-value maths for FWD, EM, ETF, ADR, FVD, OVDV, CONE and OSA.

Pure functions: plain numbers in, plain numbers out. No Textual, no network, no clock (time to
expiry is always an argument, in years). This module is the spec the Rust port golden-tests against
(tests/vectors_<screen>.json). Conventions:
  - rates and yields are continuously compounded decimals (0.04 = 4%)
  - t is in years (ACT/365)
  - bp = basis points = 1e-4
  - premium/basis signs: positive = the thing on the left is rich (above fair)
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field

EUROPEAN = {"^SPX", "^NDX", "^RUT", "^XSP", "^VIX"}  # index options; US single names are American


def _ncdf(x: float) -> float:
    return 0.5 * (1.0 + math.erf(x / math.sqrt(2.0)))


def _npdf(x: float) -> float:
    return math.exp(-0.5 * x * x) / math.sqrt(2.0 * math.pi)


def bs_price(call: bool, s: float, k: float, t: float, r: float, q: float, vol: float) -> float:
    """Black-Scholes-Merton with continuous yield q.
    call = S e^{-qt} N(d1) - K e^{-rt} N(d2);  put = K e^{-rt} N(-d2) - S e^{-qt} N(-d1)
    d1 = (ln(S/K) + (r - q + vol^2/2) t) / (vol sqrt t),  d2 = d1 - vol sqrt t.
    t <= 0 or vol <= 0: intrinsic value."""
    if t <= 0 or vol <= 0:
        return max(0.0, (s - k) if call else (k - s))
    sq = vol * math.sqrt(t)
    d1 = (math.log(s / k) + (r - q + 0.5 * vol * vol) * t) / sq
    d2 = d1 - sq
    if call:
        return s * math.exp(-q * t) * _ncdf(d1) - k * math.exp(-r * t) * _ncdf(d2)
    return k * math.exp(-r * t) * _ncdf(-d2) - s * math.exp(-q * t) * _ncdf(-d1)


def bs_greeks(call: bool, s: float, k: float, t: float, r: float, q: float, vol: float) -> dict:
    """delta (per $1 spot), gamma (per $1), vega (per 1 vol point = 0.01), theta (per calendar day).
    Expired or zero vol: delta of intrinsic, the rest 0."""
    if t <= 0 or vol <= 0:
        d = (1.0 if s > k else 0.0) if call else (-1.0 if s < k else 0.0)
        return {"delta": d, "gamma": 0.0, "vega": 0.0, "theta": 0.0}
    sq = vol * math.sqrt(t)
    d1 = (math.log(s / k) + (r - q + 0.5 * vol * vol) * t) / sq
    d2 = d1 - sq
    dq, dr = math.exp(-q * t), math.exp(-r * t)
    pdf = _npdf(d1)
    delta = dq * _ncdf(d1) if call else dq * (_ncdf(d1) - 1.0)
    gamma = dq * pdf / (s * sq)
    vega = s * dq * pdf * math.sqrt(t) / 100.0
    common = -s * dq * pdf * vol / (2 * math.sqrt(t))
    if call:
        theta = common - r * k * dr * _ncdf(d2) + q * s * dq * _ncdf(d1)
    else:
        theta = common + r * k * dr * _ncdf(-d2) - q * s * dq * _ncdf(-d1)
    return {"delta": delta, "gamma": gamma, "vega": vega, "theta": theta / 365.0}


# ================================================================ FWD: put-call parity


@dataclass
class PRow:
    k: float
    cm: float   # call mid
    pm: float   # put mid
    lo: float   # forward implied by crossing the spread the bad way: K + (Cbid - Pask)/DF
    mid: float  # K + (Cmid - Pmid)/DF
    hi: float   # K + (Cask - Pbid)/DF
    near: bool  # within the near-the-money band used for the consensus forward


@dataclass
class Parity:
    rows: list[PRow]
    f: float | None  # consensus forward F*
    s: float
    t: float
    r: float
    q_div: float
    dte: int = 0

    @property
    def basis_bp(self) -> float | None:
        """(F*/S - 1) * 1e4."""
        return (self.f / self.s - 1) * 1e4 if self.f and self.s else None

    @property
    def q_impl(self) -> float | None:
        """Implied carry yield (dividends + borrow): F = S e^{(r - q)t}  =>  q = r - ln(F/S)/t."""
        if not self.f or not self.s or self.t <= 0:
            return None
        return self.r - math.log(self.f / self.s) / self.t

    @property
    def borrow(self) -> float | None:
        """q_impl - trailing dividend yield: positive = more carry than dividends explain (borrow/specials)."""
        q = self.q_impl
        return None if q is None else q - self.q_div

    @property
    def carry_bp(self) -> float | None:
        """F* against the textbook forward S e^{(r - q_div) t}, in bp: what is left after rates and
        the trailing dividend (borrow, a special dividend, or a stale spot print)."""
        if not self.f or not self.s:
            return None
        return (self.f / (self.s * math.exp((self.r - self.q_div) * self.t)) - 1) * 1e4

    @property
    def implied_spot(self) -> float | None:
        """Spot the options imply: F* e^{-(r - q_div) t}. Differs from the last print when the stock is
        stale (closed, halted, after-hours) or the dividend assumption is off."""
        return self.f * math.exp(-(self.r - self.q_div) * self.t) if self.f else None

    def breaks(self) -> list[tuple[PRow, float]]:
        """Strikes whose whole bid/ask band misses F*. Edge per share, discounted:
        hi < F*: +(F* - hi) DF  -> synthetic long is cheap here (buy call, sell put, short the forward)
        lo > F*: -(lo - F*) DF  -> synthetic long is rich here (sell call, buy put)."""
        out = []
        if self.f is None:
            return out
        df = math.exp(-self.r * self.t)
        for r in self.rows:
            if r.hi < self.f:
                out.append((r, (self.f - r.hi) * df))
            elif r.lo > self.f:
                out.append((r, -(r.lo - self.f) * df))
        return out


def implied_forward(spot: float, r: float, t: float, q_div: float, atm_iv: float | None,
                    quotes: list[tuple[float, float, float, float, float]], dte: int = 0) -> Parity:
    """Put-call parity strike by strike: C - P = DF (F - K), DF = e^{-rt}, so F_k = K + (C - P)/DF.
    quotes: (K, call bid, call ask, put bid, put ask). Pairs without a two-sided market on both legs
    are skipped. Near band: |K/S - 1| <= max(4%, 1.2 * atm_iv * sqrt(t)) (atm_iv None -> 0.4).
    F* = weighted median of near-band F_k mids, weight 1/(hi - lo)^2 (tight strikes decide); if no
    strike is in the band, the 6 strikes nearest spot."""
    df = math.exp(-r * t)
    band = max(0.04, 1.2 * (atm_iv or 0.4) * math.sqrt(max(t, 1 / 365)))
    rows = []
    for k, cb, ca, pb, pa in sorted(quotes):
        if not (cb and ca and pb and pa) or cb <= 0 or pb <= 0 or ca < cb or pa < pb:
            continue
        cm, pm = 0.5 * (cb + ca), 0.5 * (pb + pa)
        rows.append(PRow(k, cm, pm, k + (cb - pa) / df, k + (cm - pm) / df, k + (ca - pb) / df,
                         abs(k / spot - 1) <= band))
    near = [x for x in rows if x.near] or sorted(rows, key=lambda x: abs(x.k - spot))[:6]
    f = weighted_median([(x.mid, 1.0 / max(1e-4, x.hi - x.lo) ** 2) for x in near])
    return Parity(rows, f, spot, t, r, q_div, dte)


def weighted_median(pts: list[tuple[float, float]]) -> float | None:
    """Smallest value v such that the weights of values <= v reach half the total."""
    if not pts:
        return None
    pts = sorted(pts)
    tot, acc = sum(w for _, w in pts), 0.0
    for v, w in pts:
        acc += w
        if acc >= tot / 2:
            return v
    return pts[-1][0]


# ================================================================ EM: earnings implied move


def straddle_move(call_mid: float, put_mid: float, spot: float) -> float:
    """The desk's quick implied move: ATM straddle / spot (about 0.8 sigma sqrt t, i.e. the expected
    absolute move to expiry under a normal)."""
    return (call_mid + put_mid) / spot


def event_move(iv_event: float, t_event: float, iv_base: float | None) -> float | None:
    """Earnings-day move isolated from normal diffusion, as an expected absolute move.
    Total variance to the post-earnings expiry iv_event^2 t = base diffusion iv_base^2 t + event var,
    so event sd = sqrt((iv_event^2 - iv_base^2) t); expected |move| = sqrt(2/pi) * sd.
    iv_base: an expiry before the event (None or >= iv_event: no clean split -> None)."""
    if iv_base is None or iv_event <= iv_base or t_event <= 0:
        return None
    return math.sqrt(2 / math.pi) * math.sqrt((iv_event ** 2 - iv_base ** 2) * t_event)


def reaction(prev_close: float, next_close: float) -> float:
    """Earnings reaction: close after the print / close before - 1. AMC report on day D:
    close(D+1)/close(D). BMO: close(D)/close(D-1)."""
    return next_close / prev_close - 1


def reaction_window(dates: list[str], event: str, amc: bool) -> tuple[int, int] | None:
    """Indices (before, after) into sorted ISO trading dates for an earnings print on ISO date `event`.
    AMC: before = last date <= event, after = the next date. BMO: before = last date < event,
    after = first date >= event. None if the window is not fully inside the data."""
    if amc:
        before = max((i for i, d in enumerate(dates) if d <= event), default=None)
        after = None if before is None else before + 1
    else:
        after = next((i for i, d in enumerate(dates) if d >= event), None)
        before = None if after is None else after - 1
    if before is None or after is None or before < 0 or after >= len(dates):
        return None
    return before, after


def move_stats(moves: list[float], implied: float | None) -> dict:
    """mean |move|, median |move|, and how many of the moves beat the implied move."""
    a = sorted(abs(m) for m in moves)
    if not a:
        return {"mean_abs": None, "median_abs": None, "beat": 0, "n": 0}
    n = len(a)
    med = a[n // 2] if n % 2 else 0.5 * (a[n // 2 - 1] + a[n // 2])
    beat = sum(1 for x in a if implied is not None and x > implied)
    return {"mean_abs": sum(a) / n, "median_abs": med, "beat": beat, "n": n}


# ================================================================ ETF: premium / discount to NAV


def premium_bp(price: float, fair: float) -> float:
    """(price / fair - 1) * 1e4. Used for ETF vs NAV, ADR vs home parity, futures vs fair value."""
    return (price / fair - 1) * 1e4


def inav_proxy(nav_prev: float, weights: list[float], rets: list[float]) -> float:
    """Roll the last published NAV forward with today's moves of the top holdings:
    iNAV ~ NAV_prev * (1 + sum(w_i r_i) / sum(w_i)). Holdings outside the top list are assumed to
    move like the ones inside it (fine for SPY/QQQ, rough for bond ETFs)."""
    tw = sum(weights)
    if tw <= 0:
        return nav_prev
    return nav_prev * (1 + sum(w * r for w, r in zip(weights, rets)) / tw)


# ================================================================ ADR: cross-listing parity


def adr_parity(home_px: float, ratio: float, usd_per_local: float) -> float:
    """USD value of the home shares one ADR represents: home price (major units) * shares per ADR *
    USD per 1 local unit."""
    return home_px * ratio * usd_per_local


DIRECT_FX = {"AUD", "EUR", "GBP", "NZD"}  # Yahoo quotes these as USD per unit (AUDUSD=X), the rest as units per USD


def usd_per_local(ccy: str, quote: float) -> float:
    """USD per 1 unit of ccy from Yahoo's FX quote: AUDUSD=X is already USD/AUD; JPY=X is JPY/USD -> 1/q."""
    return quote if ccy in DIRECT_FX else 1.0 / quote


def zscore(xs: list[float], x: float) -> float | None:
    """(x - mean) / sample sd of xs; None with fewer than 5 points or zero sd."""
    if len(xs) < 5:
        return None
    m = sum(xs) / len(xs)
    sd = math.sqrt(sum((v - m) ** 2 for v in xs) / (len(xs) - 1))
    return (x - m) / sd if sd > 0 else None


# ================================================================ FVD: index futures fair value


def fair_future(spot: float, r: float, q: float, t: float) -> float:
    """Cost of carry: F = S e^{(r - q) t}."""
    return spot * math.exp((r - q) * t)


def implied_financing(fut: float, spot: float, q: float, t: float) -> float | None:
    """Rate that makes the future fair: r = ln(F/S)/t + q. Compare with the T-bill: above = the
    future is rich (sell futures, buy the basket), below = cheap."""
    if t <= 0 or fut <= 0 or spot <= 0:
        return None
    return math.log(fut / spot) / t + q


def bill_to_cont(discount_yield: float, days: int = 91) -> float:
    """T-bill quoted on a discount basis (^IRX: 4.07 means 4.07%) to a continuous ACT/365 rate:
    price = 1 - d * days/360, r = -ln(price) / (days/365)."""
    price = 1 - discount_yield * days / 360
    return -math.log(price) / (days / 365)


# ================================================================ OVDV: vol surface


def interp(xs: list[float], ys: list[float], x: float) -> float | None:
    """Linear interpolation on sorted xs; None outside [xs[0], xs[-1]]."""
    if not xs or x < xs[0] or x > xs[-1]:
        return None
    for i in range(1, len(xs)):
        if x <= xs[i]:
            x0, x1 = xs[i - 1], xs[i]
            return ys[i - 1] + (ys[i] - ys[i - 1]) * ((x - x0) / (x1 - x0) if x1 > x0 else 0.0)
    return ys[-1]


def call_delta(s: float, k: float, t: float, r: float, q: float, vol: float) -> float:
    return bs_greeks(True, s, k, t, r, q, vol)["delta"]


def surface_row(points: list[tuple[float, float]], s: float, t: float, r: float, q: float,
                cols: list[float], by_delta: bool) -> list[float | None]:
    """One expiry of the surface from OTM-only (strike, iv) points (puts below S, calls above).
    by_delta False: cols are moneyness K/S - 1, interpolated linearly in moneyness.
    by_delta True: cols are call deltas (0.9 = deep ITM call = 10-delta put side ... 0.1 = 10d call),
    interpolated in call delta (which falls as K rises)."""
    pts = sorted(points)
    if len(pts) < 2:
        return [None] * len(cols)
    if not by_delta:
        xs = [k / s - 1 for k, _ in pts]
        return [interp(xs, [v for _, v in pts], c) for c in cols]
    ds = [call_delta(s, k, t, r, q, v) for k, v in pts]
    xs, ys = ds[::-1], [v for _, v in pts][::-1]
    if any(b < a for a, b in zip(xs, xs[1:])):  # non-monotone deltas (odd smile): sort them
        xs, ys = map(list, zip(*sorted(zip(xs, ys))))
    return [interp(xs, ys, c) for c in cols]


# ================================================================ CONE: realised-vol cone vs implied


def cone_window(dte: int) -> int:
    """Trading days of returns that match `dte` calendar days to expiry: round(dte * 252 / 365),
    halves up, at least 2 (a vol needs two returns)."""
    return max(2, int(dte * 252 / 365 + 0.5))


def quantile(xs_sorted: list[float], p: float) -> float:
    """p-quantile of sorted values, linear between ranks (numpy's default): rank p * (n - 1)."""
    pos = p * (len(xs_sorted) - 1)
    lo = int(pos)
    hi = min(lo + 1, len(xs_sorted) - 1)
    return xs_sorted[lo] + (xs_sorted[hi] - xs_sorted[lo]) * (pos - lo)


def cone_card(closes: list[float], window: int, iv: float | None) -> dict | None:
    """One horizon of the vol cone: every rolling `window`-return realised vol over the closes
    (analytics.rolling_realised: annualised, sample stdev), summarised as min / 25th / median /
    75th / max, `now` = the latest window, n = how many windows. With an implied vol `iv`:
    iv_pct = share of windows at or below iv (0..1), iv_minus_med = iv - median.
    None when the history has no full window."""
    from desk.analytics import rolling_realised

    xs = sorted(v for v in rolling_realised(closes, window) if v is not None)
    if not xs:
        return None
    out = {"n": len(xs), "min": xs[0], "p25": quantile(xs, 0.25), "med": quantile(xs, 0.5),
           "p75": quantile(xs, 0.75), "max": xs[-1], "now": rolling_realised(closes, window)[-1],
           "iv_pct": None, "iv_minus_med": None}
    if iv is not None:
        out["iv_pct"] = sum(1 for x in xs if x <= iv) / len(xs)
        out["iv_minus_med"] = iv - out["med"]
    return out


def ex_event_iv(iv: float, t: float, ev_move: float | None) -> float | None:
    """An expiry's IV with one earnings day's variance taken out. ev_move is EM's event move as an
    expected absolute move, so its variance is (ev_move / sqrt(2/pi))^2; total variance iv^2 t
    minus that, over t. None without an event move or when nothing would be left."""
    if ev_move is None or t <= 0:
        return None
    left = iv * iv * t - (ev_move / math.sqrt(2 / math.pi)) ** 2
    return math.sqrt(left / t) if left > 0 else None


# ================================================================ OSA: scenario analysis


@dataclass
class Leg:
    qty: float           # contracts (options) or shares (stock); negative = short
    kind: str            # "C", "P" or "S"
    k: float = 0.0
    t: float = 0.0       # years to expiry now
    iv: float = 0.0
    mult: float = 100.0  # shares per contract (stock legs: 1)


def leg_value(g: Leg, s: float, r: float, q: float, dvol: float = 0.0, dt: float = 0.0) -> float:
    """Position value of one leg at spot s, vol shifted by dvol (decimal), dt years later."""
    if g.kind == "S":
        return g.qty * s
    return g.qty * g.mult * bs_price(g.kind == "C", s, g.k, max(0.0, g.t - dt), r, q, max(1e-4, g.iv + dvol))


def scenario_grid(legs: list[Leg], s: float, r: float, q: float, spot_moves: list[float],
                  vol_moves: list[float], dt: float = 0.0) -> list[list[float]]:
    """P&L[i][j] = value(s (1 + spot_moves[i]), iv + vol_moves[j], dt later) - value now."""
    now = sum(leg_value(g, s, r, q) for g in legs)
    return [[sum(leg_value(g, s * (1 + m), r, q, dv, dt) for g in legs) - now for dv in vol_moves]
            for m in spot_moves]


def net_greeks(legs: list[Leg], s: float, r: float, q: float) -> dict:
    """Position greeks: delta in shares, gamma in shares per $1, vega $ per vol point, theta $ per day,
    plus dollar delta (delta * S)."""
    out = {"delta": 0.0, "gamma": 0.0, "vega": 0.0, "theta": 0.0}
    for g in legs:
        if g.kind == "S":
            out["delta"] += g.qty
            continue
        gr = bs_greeks(g.kind == "C", s, g.k, g.t, r, q, g.iv)
        for key in out:
            out[key] += g.qty * g.mult * gr[key]
    out["dollar_delta"] = out["delta"] * s
    return out


_MONTHS = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"]


def parse_position(text: str, expiries: list[str], default_expiry: str) -> tuple[list[dict], list[str]]:
    """Hand-typed position -> ([{qty, kind, k, expiry}], [tokens not understood]).

    Legs are separated by commas or start with a signed quantity:
        "+1 215C 20NOV, -1 230C 20NOV"   "-2 200P"   "+100 S"   "1 215 STRADDLE"
    kind: C, P or S (stock; also STK). A strike without C/P plus STRADDLE gives a call and a put.
    Expiry: 20NOV / NOV20 / 2026-11-20, matched to the listed ISO expiries by day and month;
    missing -> default_expiry. Quantities are contracts (options) or shares (stock)."""
    import re

    legs, bad = [], []
    toks = re.findall(r"[^\s,]+", text.upper())
    i = 0
    while i < len(toks):
        if not re.fullmatch(r"[+-]?\d+(\.\d+)?", toks[i]):
            bad.append(toks[i])
            i += 1
            continue
        qty = float(toks[i])
        i += 1
        kind, k, exp, straddle = None, 0.0, default_expiry, False
        while i < len(toks) and not re.fullmatch(r"[+-]\d+(\.\d+)?", toks[i]):
            t = toks[i]
            m = re.fullmatch(r"(\d+(?:\.\d+)?)([CP]?)", t)
            if t in ("S", "STK", "STOCK", "SH"):
                kind = "S"
            elif t in ("STRADDLE", "STRAD"):
                straddle = True
            elif m and kind is None and not (k and m.group(2) == ""):
                k = float(m.group(1))
                kind = m.group(2) or None
            elif re.fullmatch(r"\d{4}-\d{2}-\d{2}", t) and t in expiries:
                exp = t
            else:
                dm = re.fullmatch(r"(\d{1,2})([A-Z]{3})|([A-Z]{3})(\d{1,2})", t)
                if dm:
                    day = int(dm.group(1) or dm.group(4))
                    mon = _MONTHS.index(dm.group(2) or dm.group(3)) + 1 if (dm.group(2) or dm.group(3)) in _MONTHS else 0
                    hit = [e for e in expiries if int(e[8:10]) == day and int(e[5:7]) == mon]
                    if hit:
                        exp = hit[0]
                    else:
                        bad.append(t)
                else:
                    bad.append(t)
            i += 1
        if kind == "S":
            legs.append({"qty": qty, "kind": "S", "k": 0.0, "expiry": ""})
        elif straddle and k:
            legs += [{"qty": qty, "kind": "C", "k": k, "expiry": exp}, {"qty": qty, "kind": "P", "k": k, "expiry": exp}]
        elif kind in ("C", "P") and k:
            legs.append({"qty": qty, "kind": kind, "k": k, "expiry": exp})
        else:
            bad.append(f"{qty:+g}?")
    return legs, bad
