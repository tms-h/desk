"""Golden vectors for desk/rv/maths.py (FWD, ETF, ADR, ... maths): tests/vectors_<screen>.json hold
inputs and expected outputs per function call; other ports (Rust) check against them.

    python -m tests.vectors_rv          # check the JSON still matches
    python -m tests.vectors_rv --write  # regenerate tests/vectors_*.json
"""

from __future__ import annotations

import json
import math
import sys
from dataclasses import asdict
from pathlib import Path

from desk.rv import maths as M

OUT = Path(__file__).parent
TOL = 1e-9  # relative tolerance the port should meet


def case(fn: str, args: dict, expect) -> dict:
    return {"fn": fn, "args": args, "expect": expect}


def parity_out(p: M.Parity) -> dict:
    return {"f": p.f, "basis_bp": p.basis_bp, "q_impl": p.q_impl, "borrow": p.borrow, "carry_bp": p.carry_bp,
            "implied_spot": p.implied_spot, "rows": [asdict(r) for r in p.rows],
            "breaks": [{"k": r.k, "edge": e} for r, e in p.breaks()]}


def fwd() -> list[dict]:
    out = []
    for call in (True, False):
        for s, k, t, r, q, v in ((100, 100, 0.25, 0.04, 0.01, 0.3), (214.13, 230, 8 / 365, 0.0407, 0.0013, 0.36),
                                 (50, 40, 1.0, 0.05, 0.0, 0.8), (100, 120, 0.0, 0.04, 0.0, 0.3)):
            a = {"call": call, "s": s, "k": k, "t": t, "r": r, "q": q, "vol": v}
            out.append(case("bs_price", a, M.bs_price(**a)))
            out.append(case("bs_greeks", a, M.bs_greeks(**a)))
    out.append(case("weighted_median", {"pts": [[1, 1], [2, 1], [3, 5]]}, M.weighted_median([(1, 1), (2, 1), (3, 5)])))
    # a clean chain (parity holds to the cent) with one deliberately broken strike (call too cheap at 105)
    s, r, t, q = 100.0, 0.04, 30 / 365, 0.01
    quotes = []
    for k in (85, 90, 95, 100, 105, 110, 115):
        c, p = M.bs_price(True, s, k, t, r, q, 0.3), M.bs_price(False, s, k, t, r, q, 0.3)
        if k == 105:
            c -= 0.40
        quotes.append([k, round(c - 0.05, 2), round(c + 0.05, 2), round(p - 0.05, 2), round(p + 0.05, 2)])
    quotes.append([120, 0.0, 0.05, 19.8, 20.2])  # no call bid: skipped
    a = {"spot": s, "r": r, "t": t, "q_div": q, "atm_iv": 0.3, "quotes": quotes}
    out.append(case("implied_forward", a, parity_out(M.implied_forward(**a))))
    return out


def etf() -> list[dict]:
    out = [case("premium_bp", {"price": p, "fair": f}, M.premium_bp(p, f))
           for p, f in ((763.25, 763.37445), (76.86, 76.84362), (100.0, 100.0))]
    for nav, w, r in ((763.37, [0.0836, 0.0735, 0.0576], [0.012, -0.004, 0.0]), (50.0, [], []),
                      (100.0, [0.5, 0.5], [0.01, -0.03])):
        a = {"nav_prev": nav, "weights": w, "rets": r}
        out.append(case("inav_proxy", a, M.inav_proxy(**a)))
    return out


def adr() -> list[dict]:
    out = []
    for ccy, qt in (("TWD", 32.428001403808594), ("AUD", 0.6949270367622375), ("JPY", 157.98699951171875)):
        out.append(case("usd_per_local", {"ccy": ccy, "quote": qt}, M.usd_per_local(ccy, qt)))
    for h, ratio, ccy, fx, adr_px in ((2420.0, 5, "TWD", 32.428001403808594, 412.61), (60.03, 2, "AUD", 0.69492, 83.29),
                                      (108.8, 8, "HKD", 7.8476, 109.11)):
        par = M.adr_parity(h, ratio, M.usd_per_local(ccy, fx))
        out.append(case("adr_parity", {"home_px": h, "ratio": ratio, "usd_per_local": M.usd_per_local(ccy, fx)}, par))
        out.append(case("premium_bp", {"price": adr_px, "fair": par}, M.premium_bp(adr_px, par)))
    xs = [12.0, -3.0, 5.5, 8.0, 1.0, -7.5, 4.0]
    out.append(case("zscore", {"xs": xs, "x": 20.0}, M.zscore(xs, 20.0)))
    out.append(case("zscore", {"xs": xs[:4], "x": 20.0}, M.zscore(xs[:4], 20.0)))
    return out


def em() -> list[dict]:
    out = [case("straddle_move", {"call_mid": 10.3, "put_mid": 10.88, "spot": 214.13}, M.straddle_move(10.3, 10.88, 214.13))]
    for a in ({"iv_event": 0.41, "t_event": 33 / 365, "iv_base": 0.37}, {"iv_event": 0.41, "t_event": 33 / 365, "iv_base": None},
              {"iv_event": 0.35, "t_event": 0.1, "iv_base": 0.4}):
        out.append(case("event_move", a, M.event_move(**a)))
    out.append(case("reaction", {"prev_close": 181.6, "next_close": 197.5}, M.reaction(181.6, 197.5)))
    dates = ["2026-08-24", "2026-08-25", "2026-08-26", "2026-08-27", "2026-08-28"]
    for ev, amc in (("2026-08-26", True), ("2026-08-26", False), ("2026-08-29", True), ("2026-08-22", False)):
        out.append(case("reaction_window", {"dates": dates, "event": ev, "amc": amc}, M.reaction_window(dates, ev, amc)))
    for mv, imp in (([0.087, -0.018, -0.055, -0.032, -0.008, 0.032, -0.085, 0.005], 0.044), ([], 0.05), ([0.01, -0.02], None)):
        out.append(case("move_stats", {"moves": mv, "implied": imp}, M.move_stats(mv, imp)))
    return out


def fvd() -> list[dict]:
    out = [case("bill_to_cont", {"discount_yield": d, "days": 91}, M.bill_to_cont(d, 91)) for d in (0.0407, 0.0, 0.05)]
    for s_, r, q, t in ((7658.74, 0.0415, 0.0099, 63 / 365), (2721.87, 0.0415, 0.0098, 0.5)):
        out.append(case("fair_future", {"spot": s_, "r": r, "q": q, "t": t}, M.fair_future(s_, r, q, t)))
    for f, s_, q, t in ((7703.0, 7658.74, 0.0099, 63 / 365), (100.0, 100.0, 0.01, 0.25), (100.0, 100.0, 0.0, 0.0)):
        out.append(case("implied_financing", {"fut": f, "spot": s_, "q": q, "t": t}, M.implied_financing(f, s_, q, t)))
    return out


def ovdv() -> list[dict]:
    s_, t, r, q = 100.0, 30 / 365, 0.04, 0.005
    pts = [(80.0, 0.48), (90.0, 0.40), (95.0, 0.36), (100.0, 0.33), (105.0, 0.31), (110.0, 0.30), (120.0, 0.31)]
    out = [case("interp", {"xs": [0.0, 1.0, 3.0], "ys": [1.0, 3.0, 2.0], "x": x}, M.interp([0.0, 1.0, 3.0], [1.0, 3.0, 2.0], x))
           for x in (-0.5, 0.0, 0.5, 2.0, 3.0, 3.5)]
    out.append(case("call_delta", {"s": s_, "k": 105.0, "t": t, "r": r, "q": q, "vol": 0.31}, M.call_delta(s_, 105.0, t, r, q, 0.31)))
    for by_delta, cols in ((True, [0.9, 0.75, 0.5, 0.25, 0.1]), (False, [-0.2, -0.1, 0.0, 0.1, 0.25])):
        a = {"points": [list(p) for p in pts], "s": s_, "t": t, "r": r, "q": q, "cols": cols, "by_delta": by_delta}
        out.append(case("surface_row", a, M.surface_row(pts, s_, t, r, q, cols, by_delta)))
    return out


def cone() -> list[dict]:
    closes = [100 * math.exp(0.03 * math.sin(i * 0.37) + 0.012 * math.sin(i * 1.9 + 0.4) * (1 + (i % 7) / 3) + 0.0007 * i)
              for i in range(140)]
    closes[60] = closes[59]  # a flat day
    out = [case("cone_window", {"dte": d}, M.cone_window(d)) for d in (0, 1, 2, 3, 7, 30, 45, 92, 365, 400)]
    xs = [0.1, 0.2, 0.25, 0.4, 0.9]
    out += [case("quantile", {"xs": xs, "p": p}, M.quantile(xs, p)) for p in (0.0, 0.25, 0.5, 0.6, 1.0)]
    out.append(case("quantile", {"xs": [0.3], "p": 0.5}, M.quantile([0.3], 0.5)))
    for w, iv in ((5, 0.31), (21, 0.45), (21, None), (63, 0.2), (63, 9.0), (139, 0.3), (140, 0.3)):
        out.append(case("cone_card", {"closes": closes, "window": w, "iv": iv}, M.cone_card(closes, w, iv)))
    for iv, t, mv in ((0.55, 30 / 365, 0.06), (0.55, 30 / 365, None), (0.30, 3 / 365, 0.08), (0.4, 0.0, 0.05)):
        out.append(case("ex_event_iv", {"iv": iv, "t": t, "ev_move": mv}, M.ex_event_iv(iv, t, mv)))
    return out


def osa() -> list[dict]:
    s_, r, q = 185.0, 0.04, 0.0
    legs = [M.Leg(1, "C", 185.0, 25 / 365, 0.42), M.Leg(1, "P", 185.0, 25 / 365, 0.42),
            M.Leg(-2, "C", 200.0, 53 / 365, 0.38), M.Leg(100, "S", mult=1.0)]
    lj = [asdict(g) for g in legs]
    out = [case("leg_value", {"leg": asdict(g), "s": s_, "r": r, "q": q, "dvol": dv, "dt": dt},
                M.leg_value(g, s_, r, q, dv, dt)) for g in legs for dv, dt in ((0.0, 0.0), (0.05, 7 / 365), (-0.02, 1.0))]
    out.append(case("net_greeks", {"legs": lj, "s": s_, "r": r, "q": q}, M.net_greeks(legs, s_, r, q)))
    sm, vm = [-0.1, -0.02, 0.0, 0.04, 0.1], [-0.05, 0.0, 0.1]
    for dt in (0.0, 7 / 365, 25 / 365):
        out.append(case("scenario_grid", {"legs": lj, "s": s_, "r": r, "q": q, "spot_moves": sm, "vol_moves": vm, "dt": dt},
                        M.scenario_grid(legs, s_, r, q, sm, vm, dt)))
    exps = ["2026-10-23", "2026-11-13", "2026-11-20", "2026-12-18"]
    for text in ("+1 185 STRADDLE 13NOV", "+1 215C 20NOV, -1 230C 20NOV, +100 S", "-2 180P", "+1 185 STRANGLE 13NOV 10",
                 "+1 185C 13NOV junk", ""):
        legs_, bad = M.parse_position(text, exps, "2026-11-13")
        out.append(case("parse_position", {"text": text, "expiries": exps, "default_expiry": "2026-11-13"},
                        {"legs": legs_, "bad": bad}))
    return out


SCREENS = {"fwd": fwd, "etf": etf, "adr": adr, "em": em, "fvd": fvd, "ovdv": ovdv, "cone": cone, "osa": osa}


def _close(a, b) -> bool:
    if isinstance(a, dict):
        return isinstance(b, dict) and a.keys() == b.keys() and all(_close(a[k], b[k]) for k in a)
    if isinstance(a, list):
        return isinstance(b, list) and len(a) == len(b) and all(_close(x, y) for x, y in zip(a, b))
    if isinstance(a, float) or isinstance(b, float):
        return a is not None and b is not None and math.isclose(a, b, rel_tol=TOL, abs_tol=1e-12)
    return a == b


def main() -> None:
    write = "--write" in sys.argv
    bad = 0
    for name, fn in SCREENS.items():
        path = OUT / f"vectors_{name}.json"
        fresh = json.loads(json.dumps({"module": "desk/rv/maths.py", "rel_tol": TOL, "cases": fn()}))
        if write:
            path.write_text(json.dumps(fresh, indent=1) + "\n")
            print("wrote", path)
        elif not _close(json.loads(path.read_text()), fresh):
            bad += 1
            print("MISMATCH", path)
    if not write:
        print("rv vectors ok" if not bad else f"{bad} file(s) differ")
        sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
