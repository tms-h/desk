"""Export golden vectors from desk/options.py (the Python reference) for the Rust port's tests.

    PYTHONPATH=~/Work/desk ~/Work/desk/.venv/bin/python rust/tools/export_option_vectors.py

Writes rust/tests/vectors_options.json. Imports desk.options read-only.
"""

import json
import math
import random
import sys
from dataclasses import replace
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

from desk import options as O

OUT = Path(__file__).resolve().parent.parent / "tests" / "vectors_options.json"
rnd = random.Random(7)


def bs_cases():
    out = []
    grid = []
    for s in (25.0, 100.0, 214.13, 5800.0):
        for m in (0.6, 0.85, 0.97, 1.0, 1.03, 1.2, 1.6):
            for t in (0.0, 1 / (365 * 24), 3 / 365, 0.08, 0.5, 2.0):
                for vol in (0.0, 0.05, 0.38, 1.2):
                    grid.append((s, round(s * m, 2), t, 0.043, 0.006, vol))
    for _ in range(150):
        s = math.exp(rnd.uniform(1, 9))
        grid.append((s, s * math.exp(rnd.gauss(0, 0.3)), rnd.uniform(0.002, 3), rnd.uniform(0, 0.08),
                     rnd.uniform(0, 0.05), rnd.uniform(0.03, 2.5)))
    for s, k, t, r, q, vol in grid:
        for call in (True, False):
            px = O.bs_price(call, s, k, t, r, q, vol)
            d, g = O.bs_greeks(call, s, k, t, r, q, vol)
            full = O.bs_full(call, s, k, t, r, q, vol)
            # IV round trip on a perturbed price, plus out-of-bounds prices
            iv_px = rnd.choice([px, px * 1.01 + 0.003, px * 0.5, -1.0, s * 3])
            out.append({"call": call, "in": [s, k, t, r, q, vol], "price": px, "delta": d, "gamma": g,
                        "full": full, "iv_price": iv_px, "iv": O.implied_vol(call, iv_px, s, k, t, r, q)})
    return out


def leg_in(leg):
    if leg is None:
        return None
    return {"bid": leg.bid, "ask": leg.ask, "last": leg.last, "vol": leg.vol, "oi": leg.oi, "yiv": leg.yiv}


def leg_out(ch, row, call):
    leg = row.call if call else row.put
    if leg is None:
        return None
    bid_iv, ask_iv = O.quote_ivs(ch, row, call)
    return {"iv": leg.iv, "delta": leg.delta, "gamma": leg.gamma, "parity": leg.parity, "wide": leg.wide,
            "spread_vol": leg.spread_vol, "bid_iv": bid_iv, "ask_iv": ask_iv, "heat": O.spread_heat(leg.spread_vol),
            "usable": leg.usable}


def raw(leg):
    """A fresh leg with only the market inputs, as fetch_chain builds it."""
    return None if leg is None else O.Leg(leg.bid, leg.ask, leg.last, leg.vol, leg.oi, yiv=leg.yiv)


def messy(ch: O.Chain) -> O.Chain:
    """Junk a real chain has: missing bids, crossed or wide quotes, thin OI, missing legs."""
    rows = []
    for row in ch.rows:
        legs = []
        for leg in (row.call, row.put):
            leg = raw(leg)
            u = rnd.random()
            if leg is None or u < 0.05:
                legs.append(None)
                continue
            if u < 0.12:
                leg.bid = None
            elif u < 0.18:
                leg.ask = round((leg.ask or 0) * 3 + 0.5, 2)
            elif u < 0.22:
                leg.oi = rnd.randint(0, 9)
            elif u < 0.25 and leg.bid:
                leg.bid, leg.ask = leg.ask, leg.bid  # crossed
            elif u < 0.28:
                leg.bid = 0.0
            legs.append(leg)
        rows.append(O.Row(row.strike, legs[0], legs[1]))
    return replace(ch, rows=rows)


def chain_case(name, ch):
    src = replace(ch, rows=[O.Row(r.strike, raw(r.call), raw(r.put)) for r in ch.rows])
    inp = {"name": name, "spot": src.spot, "r": src.r, "q": src.q, "t": src.t,
           "rows": [{"strike": r.strike, "call": leg_in(r.call), "put": leg_in(r.put)} for r in src.rows]}
    O.enrich(src)
    sm = O.smile(src)
    inp.update({
        "out": [{"call": leg_out(src, r, True), "put": leg_out(src, r, False)} for r in src.rows],
        "atm_index": O.atm_index(src), "atm_iv": O.atm_iv(src), "rr25": O.rr25(src),
        "c25": O.iv_at_delta(src, 0.25, True), "p25": O.iv_at_delta(src, -0.25, False),
        "smile": {"kept": sm[2], "dropped": sm[3]}, "smile_curve": O.smile_curve(src),
    })
    return inp


def chains():
    out = []
    today = date(2026, 10, 19)
    for sym, spot in (("NVDA", 214.13), ("SPY", 671.4), ("F", 11.37), ("^SPX", 6705.0), ("AMD", 149.9)):
        for exp in O.demo_expiries(today)[::3]:
            ch = O.demo_chain(sym, spot, exp)
            out.append(chain_case(f"{sym} {exp}", ch))
            out.append(chain_case(f"{sym} {exp} messy", messy(ch)))
    return out


FIXTURE = Path(__file__).resolve().parent.parent / "tests" / "fixtures" / "nvda_options.json"
FIXTURE_NOW = "2026-10-19T13:00:00+00:00"
FIXTURE_R = 0.0407


def fixture_case():
    """A real Yahoo v7 options response, built into a Chain the way fetch_chain does it."""
    v = json.loads(FIXTURE.read_text())
    und, o = v["quote"], v["options"][0]
    s = O._num(und.get("regularMarketPrice")) or 0.0
    q = O._num(und.get("trailingAnnualDividendYield"))
    if q is None:
        rate = O._num(und.get("dividendRate"))
        q = rate / s if rate and s else 0.0
    legs = {}
    for idx, key in ((0, "calls"), (1, "puts")):
        for rec in o.get(key, []):
            k = float(rec["strike"])
            leg = O.Leg(bid=O._num(rec.get("bid")), ask=O._num(rec.get("ask")), last=O._num(rec.get("lastPrice")),
                        vol=int(O._num(rec.get("volume")) or 0), oi=int(O._num(rec.get("openInterest")) or 0),
                        yiv=O._num(rec.get("impliedVolatility")))
            legs.setdefault(k, [None, None])[idx] = leg
    expiry = datetime.fromtimestamp(o["expirationDate"], timezone.utc).date()
    t = O.year_frac(expiry, datetime.fromisoformat(FIXTURE_NOW))
    ch = O.Chain("NVDA", expiry, s, FIXTURE_R, q, t, [O.Row(k, c, p) for k, (c, p) in sorted(legs.items())])
    case = chain_case("NVDA fixture", ch)
    case.update({"now": FIXTURE_NOW, "expiry": expiry.isoformat(),
                 "expiries": [datetime.fromtimestamp(e, timezone.utc).date().isoformat() for e in v["expirationDates"]]})
    return case


def term_cases():
    out = []
    terms = [[(2, 0.45), (7, 0.40), (14, 0.41), (35, 0.43), (63, 0.44)], [(40, 0.3), (90, 0.32)],
             [(3, 0.5)], [], [(0, 0.4), (10, 0.0), (20, 0.35), (45, 0.37)]]
    for term in terms:
        for days in (1, 7, 30, 60, 365):
            out.append({"term": term, "days": days, "out": O.constant_maturity(term, days)})
    return out


def year_fracs():
    out = []
    for now in ("2026-10-19T13:30:00+00:00", "2026-10-23T19:59:00+00:00", "2026-03-06T15:00:00+00:00",
                "2026-11-02T04:00:00+00:00", "2026-10-23T21:00:00+00:00"):
        n = datetime.fromisoformat(now)
        for d in (0, 1, 4, 20, 140, 400):
            exp = (n.astimezone(O.ET).date() + timedelta(days=d))
            out.append({"expiry": exp.isoformat(), "now": now, "out": O.year_frac(exp, n)})
    return out


def main():
    data = {
        "bs": bs_cases(), "chains": chains(), "constant_maturity": term_cases(), "year_frac": year_fracs(),
        "fixture": fixture_case(),
        "demo_expiries": [{"today": d.isoformat(), "out": [x.isoformat() for x in O.demo_expiries(d)]}
                          for d in (date(2026, 10, 19), date(2026, 10, 23), date(2026, 12, 31))],
    }
    OUT.parent.mkdir(exist_ok=True)
    OUT.write_text(json.dumps(data, separators=(",", ":")))
    print(f"{OUT}: {len(data['bs'])} BS cases, {len(data['chains'])} chains", file=sys.stderr)


if __name__ == "__main__":
    main()
