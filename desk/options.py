"""Options: chains from yfinance, our own Black-Scholes IV and greeks, smile/term helpers.

Network functions block and must run on a worker thread. Maths functions are pure.
"""

from __future__ import annotations

import math
import random
from dataclasses import dataclass, field
from datetime import date, datetime, time as dtime, timedelta
from zoneinfo import ZoneInfo

ET = ZoneInfo("America/New_York")
MIN_OI = 10  # strikes with less open interest than this are too thin to trust for IV
MAX_SPREAD_VOL = 8.0  # bid/ask wider than this many vol points: the mid is a guess (e.g. stale closing quotes)


# ---------------------------------------------------------------- Black-Scholes (with dividend yield)

def _ncdf(x: float) -> float:
    return 0.5 * (1.0 + math.erf(x / math.sqrt(2.0)))


def _npdf(x: float) -> float:
    return math.exp(-0.5 * x * x) / math.sqrt(2.0 * math.pi)


def bs_price(call: bool, s: float, k: float, t: float, r: float, q: float, vol: float) -> float:
    if t <= 0 or vol <= 0:
        return max(0.0, (s - k) if call else (k - s))
    sq = vol * math.sqrt(t)
    d1 = (math.log(s / k) + (r - q + 0.5 * vol * vol) * t) / sq
    d2 = d1 - sq
    if call:
        return s * math.exp(-q * t) * _ncdf(d1) - k * math.exp(-r * t) * _ncdf(d2)
    return k * math.exp(-r * t) * _ncdf(-d2) - s * math.exp(-q * t) * _ncdf(-d1)


def bs_greeks(call: bool, s: float, k: float, t: float, r: float, q: float, vol: float) -> tuple[float, float]:
    """(delta, gamma)."""
    if t <= 0 or vol <= 0:
        return ((1.0 if s > k else 0.0) if call else (-1.0 if s < k else 0.0)), 0.0
    sq = vol * math.sqrt(t)
    d1 = (math.log(s / k) + (r - q + 0.5 * vol * vol) * t) / sq
    disc = math.exp(-q * t)
    delta = disc * _ncdf(d1) if call else disc * (_ncdf(d1) - 1.0)
    gamma = disc * _npdf(d1) / (s * sq)
    return delta, gamma


def implied_vol(call: bool, price: float, s: float, k: float, t: float, r: float, q: float) -> float | None:
    """Bisection; None if the price is outside no-arbitrage bounds."""
    if price <= 0 or t <= 0:
        return None
    lo_px = bs_price(call, s, k, t, r, q, 1e-4)
    if price <= lo_px + 1e-6:
        return None
    lo, hi = 1e-4, 5.0
    if bs_price(call, s, k, t, r, q, hi) < price:
        return None
    for _ in range(60):
        mid = 0.5 * (lo + hi)
        if bs_price(call, s, k, t, r, q, mid) < price:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)


# ---------------------------------------------------------------- data shapes

@dataclass
class Leg:
    bid: float | None
    ask: float | None
    last: float | None
    vol: int
    oi: int
    iv: float | None = None      # ours: solved from the OTM leg's mid at this strike
    yiv: float | None = None     # Yahoo's, for reference
    delta: float | None = None
    gamma: float | None = None
    parity: bool = False         # ITM leg: IV borrowed from the OTM leg (put-call parity)
    wide: bool = False           # spread wider than MAX_SPREAD_VOL vol points
    spread_vol: float | None = None  # bid/ask spread in vol points (spread ÷ vega)

    @property
    def spread(self) -> float | None:
        if self.bid and self.ask and self.ask >= self.bid > 0:
            return self.ask - self.bid
        return None

    @property
    def spread_pct(self) -> float | None:
        m = self.mid
        return self.spread / m if m and self.spread is not None else None

    @property
    def mid(self) -> float | None:
        if self.bid and self.ask and self.bid > 0 and self.ask >= self.bid:
            return 0.5 * (self.bid + self.ask)
        return None

    @property
    def usable(self) -> bool:
        """Good enough to put on a smile: real two-sided market, not too wide, some open interest, solvable IV."""
        return bool(self.bid and self.bid > 0 and not self.wide and self.oi >= MIN_OI and self.iv)


@dataclass
class Row:
    strike: float
    call: Leg | None
    put: Leg | None


@dataclass
class Chain:
    symbol: str
    expiry: date
    spot: float
    r: float
    q: float
    t: float  # years to expiry
    rows: list[Row] = field(default_factory=list)
    fetched: datetime | None = None

    @property
    def dte(self) -> int:
        return max(0, (self.expiry - datetime.now(ET).date()).days)


def year_frac(expiry: date, now: datetime | None = None) -> float:
    now = now or datetime.now(ET)
    close = datetime.combine(expiry, dtime(16, 0), ET)
    return max(1.0 / (365 * 24), (close - now).total_seconds() / (365.0 * 86400))


def enrich(ch: Chain) -> Chain:
    """IV the way a trader quotes it: solve only from the OTM leg at each strike (puts below spot,
    calls at or above), and give the ITM leg that same IV (put-call parity), flagged `parity`.
    Deep ITM mids are wide and noisy; their own IVs jump around between neighbouring strikes."""
    for row in ch.rows:
        otm_call = row.strike >= ch.spot
        otm, itm = (row.call, row.put) if otm_call else (row.put, row.call)
        iv = None
        if otm is not None and otm.mid:
            iv = implied_vol(otm_call, otm.mid, ch.spot, row.strike, ch.t, ch.r, ch.q)
        if otm is not None:
            otm.iv = iv
        if itm is not None:
            itm.iv, itm.parity = iv, iv is not None
        for call, leg in ((True, row.call), (False, row.put)):
            if leg is None:
                continue
            vol = leg.iv or leg.yiv
            if vol and 0.01 < vol < 5:
                leg.delta, leg.gamma = bs_greeks(call, ch.spot, row.strike, ch.t, ch.r, ch.q, vol)
                vega = leg.gamma * ch.spot ** 2 * vol * ch.t / 100  # per vol point (vega = gamma S^2 vol T)
                leg.spread_vol = leg.spread / vega if leg.spread is not None and vega > 0 else None
                leg.wide = leg.spread_vol is not None and leg.spread_vol > MAX_SPREAD_VOL
        if itm is not None and otm is not None and otm.wide:
            itm.wide = True  # its IV came from that unreliable mid
    return ch


def spread_heat(sv: float | None) -> float:
    """0..1 tint for a spread of `sv` vol points: 0 at 1 point or tighter, 1 at MAX_SPREAD_VOL (log scale)."""
    if sv is None or sv <= 1:
        return 0.0
    return min(1.0, math.log(sv) / math.log(MAX_SPREAD_VOL))


def quote_ivs(ch: Chain, row: Row, call: bool) -> tuple[float | None, float | None]:
    """(bid IV, ask IV): each side of the quote solved on its own; None where it has no price or no IV."""
    leg = row.call if call else row.put
    if leg is None:
        return None, None
    return tuple(implied_vol(call, p, ch.spot, row.strike, ch.t, ch.r, ch.q) if p else None for p in (leg.bid, leg.ask))


def atm_index(ch: Chain) -> int:
    if not ch.rows:
        return 0
    return min(range(len(ch.rows)), key=lambda i: abs(ch.rows[i].strike - ch.spot))


def smile(ch: Chain) -> tuple[list[tuple[float, float]], list[tuple[float, float]], int, int]:
    """OTM wings only (puts below spot, calls above), the standard clean smile, within about
    four standard deviations of spot. Returns (call points, put points, kept, dropped) as (strike, iv);
    junk legs (no bid, spread too wide, thin OI, no IV) are dropped and counted."""
    atm = atm_iv(ch) or 0.5
    band = min(0.6, max(0.1, 4 * atm * math.sqrt(ch.t)))
    calls, puts, kept, dropped = [], [], 0, 0
    for row in ch.rows:
        if abs(row.strike / ch.spot - 1) > band:
            continue
        leg, out = (row.call, calls) if row.strike >= ch.spot else (row.put, puts)
        if leg is None:
            continue
        if leg.usable:
            out.append((row.strike, leg.iv))
            kept += 1
        else:
            dropped += 1
    return calls, puts, kept, dropped


def atm_iv(ch: Chain) -> float | None:
    """IV at the spot: linear in strike between the two usable OTM-ish strikes around spot,
    averaging call and put where both exist."""
    pts = []
    for row in ch.rows:
        ivs = [leg.iv for leg in (row.call, row.put) if leg is not None and leg.usable]
        if ivs:
            pts.append((row.strike, sum(ivs) / len(ivs)))
    if not pts:
        return None
    below = [p for p in pts if p[0] <= ch.spot]
    above = [p for p in pts if p[0] >= ch.spot]
    if below and above:
        (k0, v0), (k1, v1) = below[-1], above[0]
        if k1 == k0:
            return v0
        w = (ch.spot - k0) / (k1 - k0)
        return v0 + w * (v1 - v0)
    return min(pts, key=lambda p: abs(p[0] - ch.spot))[1]


def iv_at_delta(ch: Chain, target: float, call: bool) -> float | None:
    """IV of the usable strike whose delta is closest to `target` (0.25 calls, -0.25 puts)."""
    best = None
    for row in ch.rows:
        leg = row.call if call else row.put
        if leg is None or not leg.usable or leg.delta is None:
            continue
        d = abs(leg.delta - target)
        if best is None or d < best[0]:
            best = (d, leg.iv)
    return best[1] if best and best[0] < 0.12 else None


def rr25(ch: Chain) -> float | None:
    c, p = iv_at_delta(ch, 0.25, True), iv_at_delta(ch, -0.25, False)
    return c - p if c is not None and p is not None else None


def constant_maturity(term: list[tuple[int, float]], days: int = 30) -> float | None:
    """ATM IV at `days` by linear interpolation in total variance between bracketing expiries."""
    term = sorted((d, v) for d, v in term if v and d > 0)
    if not term:
        return None
    for (d0, v0), (d1, v1) in zip(term, term[1:]):
        if d0 <= days <= d1:
            w0, w1 = v0 * v0 * d0, v1 * v1 * d1
            w = w0 + (w1 - w0) * (days - d0) / (d1 - d0)
            return math.sqrt(w / days)
    return min(term, key=lambda x: abs(x[0] - days))[1]


# ---------------------------------------------------------------- network (worker threads only)

_RATE: tuple[float, float] | None = None  # (fetched monotonic, r)


def risk_free() -> float:
    """13-week T-bill yield (^IRX, in percent) as a decimal; cached for an hour."""
    global _RATE
    import time

    if _RATE and time.monotonic() - _RATE[0] < 3600:
        return _RATE[1]
    import yfinance as yf

    h = yf.Ticker("^IRX").history(period="5d")
    r = float(h["Close"].dropna().iloc[-1]) / 100.0
    _RATE = (time.monotonic(), r)
    return r


def expiries(symbol: str) -> list[date]:
    import yfinance as yf

    return [date.fromisoformat(x) for x in yf.Ticker(symbol).options]


def _num(x) -> float | None:
    try:
        v = float(x)
    except (TypeError, ValueError):
        return None
    return None if math.isnan(v) else v


def fetch_chain(symbol: str, expiry: date, spot: float | None = None) -> Chain:
    import yfinance as yf

    oc = yf.Ticker(symbol).option_chain(expiry.isoformat())
    und = getattr(oc, "underlying", None) or {}
    s = spot or _num(und.get("regularMarketPrice")) or 0.0
    q = _num(und.get("trailingAnnualDividendYield"))
    if q is None:
        rate = _num(und.get("dividendRate"))
        q = rate / s if rate and s else 0.0
    try:
        r = risk_free()
    except Exception:
        r = 0.04
    legs: dict[float, list] = {}
    for idx, df in ((0, oc.calls), (1, oc.puts)):
        for rec in df.to_dict("records"):
            k = float(rec["strike"])
            leg = Leg(bid=_num(rec.get("bid")), ask=_num(rec.get("ask")), last=_num(rec.get("lastPrice")),
                      vol=int(_num(rec.get("volume")) or 0), oi=int(_num(rec.get("openInterest")) or 0),
                      yiv=_num(rec.get("impliedVolatility")))
            legs.setdefault(k, [None, None])[idx] = leg
    rows = [Row(k, c, p) for k, (c, p) in sorted(legs.items())]
    ch = Chain(symbol, expiry, s, r, q, year_frac(expiry), rows, datetime.now(ET))
    return enrich(ch)


# ---------------------------------------------------------------- demo chains

def demo_expiries(today: date | None = None) -> list[date]:
    today = today or date.today()
    out, d = [], today
    while len(out) < 14:
        d += timedelta(days=1)
        if d.weekday() == 4:  # Fridays
            out.append(d)
    return out[:6] + [out[i] for i in (7, 9, 13)]


def demo_chain(symbol: str, spot: float, expiry: date) -> Chain:
    rnd = random.Random(f"{symbol}{expiry}")
    t = year_frac(expiry)
    base = 0.32 + 0.1 * rnd.random() + 0.04 / math.sqrt(max(t, 0.02)) * 0.1
    step = 2.5 if spot < 150 else 5.0 if spot < 600 else 10.0
    k0 = round(spot / step) * step
    rows = []
    for i in range(-24, 25):
        k = k0 + i * step
        if k <= 0:
            continue
        m = math.log(k / spot) / max(0.15, math.sqrt(t))
        vol = base - 0.08 * m + 0.12 * m * m
        legs = []
        for call in (True, False):
            px = bs_price(call, spot, k, t, 0.04, 0.005, vol)
            spread = max(0.01, px * 0.03)
            oi = int(4000 * math.exp(-abs(i) / 8) * (0.5 + rnd.random())) if px > 0.02 else rnd.randint(0, 6)
            bid = round(max(0.0, px - spread / 2), 2)
            legs.append(Leg(bid=bid or None, ask=round(px + spread / 2, 2), last=round(px, 2),
                            vol=int(oi * rnd.random() * 0.4), oi=oi, yiv=vol))
        rows.append(Row(k, legs[0], legs[1]))
    return enrich(Chain(symbol, expiry, spot, 0.04, 0.005, t, rows, datetime.now(ET)))


def bs_full(call: bool, s: float, k: float, t: float, r: float, q: float, vol: float) -> dict:
    """delta, gamma, theta (per calendar day), vega (per 1 vol point), rho (per 1 rate point)."""
    if t <= 0 or vol <= 0:
        return {"delta": None, "gamma": None, "theta": None, "vega": None, "rho": None}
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
    rho = (k * t * dr * (_ncdf(d2) if call else -_ncdf(-d2))) / 100.0
    return {"delta": delta, "gamma": gamma, "theta": theta / 365.0, "vega": vega, "rho": rho}


def smile_curve(ch: Chain) -> list[tuple[float, float, bool]]:
    """Clean OTM smile points sorted by strike: (strike, iv, is_call)."""
    calls, puts, _, _ = smile(ch)
    return sorted([(k, v, False) for k, v in puts] + [(k, v, True) for k, v in calls])
