"""Golden vectors for desk.analytics (HIVG, FA, EE/ANR maths). Other ports check against these.

    python -m tests.vectors_phase2          # check the JSON still matches
    python -m tests.vectors_phase2 --write  # regenerate tests/vectors_*.json
"""

import json
import math
import sys
from pathlib import Path

from desk import analytics as A

HERE = Path(__file__).parent
CLOSES = [100 * math.exp(0.02 * math.sin(i * 0.7) + 0.001 * i) for i in range(80)]


def hivg() -> dict:
    rets = A.log_returns(CLOSES)
    return {"closes": CLOSES, "log_returns": rets, "realised_vol_all": A.realised_vol(rets),
            "rolling_realised_20": A.rolling_realised(CLOSES, 20), "rolling_realised_60": A.rolling_realised(CLOSES, 60),
            "percentile_rank": [{"history": [0.2, 0.3, 0.4, 0.5], "value": v, "out": A.percentile_rank([0.2, 0.3, 0.4, 0.5], v)}
                                for v in (0.1, 0.3, 0.45, 0.9)],
            "edge": {"realised_vol_one": A.realised_vol([0.01]), "log_returns_nonpositive": A.log_returns([1, 0, 2, 4])}}


def fa() -> dict:
    cases = [(120, 100), (-50, -100), (10, 0), (None, 5)]
    return {"growth": [{"new": n, "old": o, "out": A.growth(n, o)} for n, o in cases],
            "margin": [{"part": p, "revenue": r, "out": A.margin(p, r)} for p, r in [(30, 120), (5, 0), (None, 10)]],
            "cagr": [{"first": f, "last": l, "years": y, "out": A.cagr(f, l, y)} for f, l, y in [(100, 200, 3), (-1, 5, 2)]]}


def ee_anr() -> dict:
    counts = [{"strongBuy": 10, "buy": 49, "hold": 2, "sell": 1, "strongSell": 0},
              {"strongBuy": 0, "buy": 0, "hold": 0, "sell": 0, "strongSell": 0}]
    return {"consensus": [{"counts": c, "score": A.consensus_score(c),
                           "label": A.consensus_label(A.consensus_score(c))} for c in counts],
            "upside": [{"target": t, "price": p, "out": A.upside(t, p)} for t, p in [(328.7, 183.2), (100, 0)]],
            "surprise": [{"actual": a, "estimate": e, "out": A.surprise(a, e)} for a, e in [(1.05, 1.0), (-0.2, -0.25), (1, 0)]]}


FILES = {"vectors_hivg.json": hivg, "vectors_fa.json": fa, "vectors_ee_anr.json": ee_anr}


def close(a, b) -> bool:
    if isinstance(a, float) and isinstance(b, (int, float)):
        return math.isclose(a, b, rel_tol=1e-12, abs_tol=1e-15)
    if isinstance(a, list):
        return isinstance(b, list) and len(a) == len(b) and all(close(x, y) for x, y in zip(a, b))
    if isinstance(a, dict):
        return isinstance(b, dict) and a.keys() == b.keys() and all(close(a[k], b[k]) for k in a)
    return a == b


def main() -> int:
    bad = 0
    for name, fn in FILES.items():
        got = json.loads(json.dumps(fn()))
        path = HERE / name
        if "--write" in sys.argv:
            path.write_text(json.dumps(got, indent=1) + "\n")
            print("wrote", path)
        elif not close(got, json.loads(path.read_text())):
            print("MISMATCH", name)
            bad += 1
        else:
            print("ok", name)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
