"""Golden vectors for the Bloomberg-core logic the Rust port copies: Launchpad (desk.layout),
expression charts and alerts (desk.expr). Same convention as tests/vectors_phase2.py:

    python -m tests.vectors_core          # check
    python -m tests.vectors_core --write  # regenerate tests/vectors_{lp,expr,alrt}.json
"""

import json
import sys
from pathlib import Path

from desk import layout as LY

from .vectors_phase2 import close

HERE = Path(__file__).parent
FUNCS = ["GP", "N", "DES", "OMON", "SKEW", "HIVG", "FA", "EE", "ANR", "ETF", "WIRP", "LP"]


def lp() -> dict:
    LY.register_funcs(FUNCS)
    specs = ["NVDA OMON", "WIRP", "nvda", "SPY ETF", "OMON", "", "BHP.AX DES"]
    cmds = ["LP", "LP mm", "LP SAVE mm", "LP DEL mm", "LP ADD SPY OMON", "LP CLOSE", "LP LIST", "AMD", "SKEW",
            "AMD SKEW", "NVDA GP 6M", ""]
    sizes = [(1, 200, 44), (2, 200, 44), (3, 200, 44), (4, 200, 44), (4, 121, 31), (7, 80, 24)]
    out = {"known_funcs": FUNCS,
           "parse_panel": [{"spec": s, "out": list(LY.parse_panel(s))} for s in specs],
           "parse_lp_command": [{"raw": c, "out": list(LY.parse_lp_command(c))} for c in cmds],
           "grid_rects": [{"n": n, "w": w, "h": h, "out": [list(r) for r in LY.grid_rects(n, w, h)]}
                          for n, w, h in sizes],
           "neighbour": []}
    for n in (2, 3, 4):
        rects = LY.grid_rects(n, 200, 44)
        for i in range(n):
            for d in ("left", "right", "up", "down"):
                out["neighbour"].append({"rects": [list(r) for r in rects], "i": i, "dir": d,
                                         "out": LY.neighbour(rects, i, d)})
    return out


FILES = {"vectors_lp.json": lp}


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
