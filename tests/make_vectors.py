"""Write tests/vectors_<screen>.json: inputs and expected outputs of every pure function in
desk/rv/maths.py, so another implementation (the Rust port) can golden-test against them.

Run: .venv/bin/python tests/make_vectors.py      (test_vectors.py checks Python still agrees)
"""

from __future__ import annotations

import json
import sys
from dataclasses import asdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from desk.rv import maths as M  # noqa: E402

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


SCREENS = {"fwd": fwd, "etf": etf, "adr": adr}


def main() -> None:
    for name, fn in SCREENS.items():
        path = OUT / f"vectors_{name}.json"
        path.write_text(json.dumps({"module": "desk/rv/maths.py", "rel_tol": TOL, "cases": fn()}, indent=1) + "\n")
        print(path)


if __name__ == "__main__":
    main()
