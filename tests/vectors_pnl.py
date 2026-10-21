"""Golden vectors for desk/pnl.py (PNL attribution): tests/vectors_pnl.json, checked by rust/src/pnl.rs.

    python -m tests.vectors_pnl          # check the JSON still matches
    python -m tests.vectors_pnl --write  # regenerate tests/vectors_pnl.json
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

from desk import pnl as P
from desk.rv import maths as M
from tests.vectors_rv import _close, case

PATH = Path(__file__).parent / "vectors_pnl.json"
TOL = 1e-9


def snap(call: bool | None, s: float, k: float, dte: float, iv: float, r: float = 0.04, q: float = 0.0,
         mark_off: float = 0.0) -> dict:
    """A leg snapshot priced by Black-Scholes (call None = a share), mark nudged by mark_off."""
    if call is None:
        return {"spot": s, "mark": s, "iv": 0.0, "delta": 1.0, "gamma": 0.0, "theta": 0.0, "vega": 0.0}
    g = M.bs_greeks(call, s, k, dte / 365, r, q, iv)
    return {"spot": s, "mark": M.bs_price(call, s, k, dte / 365, r, q, iv) + mark_off, "iv": iv, **g}


def cases() -> list[dict]:
    out = []
    legs = [
        # call, k, qty, mult, (s0, iv0, dte0), (s1, iv1), days, mark_off
        (True, 215.0, 2, 100, (207.10, 0.382, 31), (210.20, 0.406), 0.89, 0.0),
        (True, 215.0, 2, 100, (207.10, 0.40, 31), (217.50, 0.36), 1.0, 0.05),
        (False, 190.0, -1, 100, (207.10, 0.38, 31), (192.0, 0.50), 1.0, -0.12),
        (True, 207.0, 1, 100, (207.10, 0.38, 10), (206.0, 0.385), 3.0, 0.0),
        (False, 640.0, 1, 100, (668.40, 0.21, 58), (668.10, 0.205), 1.0, 0.02),
        (None, 0.0, 10, 1, (207.10, 0.0, 0), (210.20, 0.0), 0.89, 0.0),
        (None, 0.0, -50, 1, (100.0, 0.0, 0), (98.75, 0.0), 3.0, 0.0),
        (True, 100.0, 3, 100, (100.0, 0.30, 1), (101.0, 0.30), 1.0, 0.0),  # expiring: time runs out
    ]
    parts = []
    for call, k, qty, mult, (s0, iv0, dte0), (s1, iv1), days, off in legs:
        a = snap(call, s0, k, dte0, iv0)
        b = snap(call, s1, k, max(dte0 - days, 0.0), iv1, mark_off=off)
        res = P.attribute(a, b, qty, mult, days)
        parts.append(res)
        out.append(case("attribute", {"s0": a, "s1": b, "qty": qty, "mult": mult, "days": days}, res))
    out.append(case("total", {"parts": parts}, P.total(parts)))
    out.append(case("days_between", {"ts0": 1792958700.0, "ts1": 1793035620.0}, P.days_between(1792958700.0, 1793035620.0)))
    return out


def main() -> None:
    fresh = json.loads(json.dumps({"module": "desk/pnl.py", "rel_tol": TOL, "cases": cases()}))
    if "--write" in sys.argv:
        PATH.write_text(json.dumps(fresh, indent=1) + "\n")
        print("wrote", PATH)
        return
    ok = _close(json.loads(PATH.read_text()), fresh)
    print("pnl vectors ok" if ok else "MISMATCH " + str(PATH))
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
