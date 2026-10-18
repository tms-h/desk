"""Golden vectors for the Bloomberg-core logic the Rust port copies: Launchpad (desk.layout),
expression charts and alerts (desk.expr). Same convention as tests/vectors_phase2.py:

    python -m tests.vectors_core          # check
    python -m tests.vectors_core --write  # regenerate tests/vectors_{lp,expr,alrt}.json
"""

import json
import sys
from pathlib import Path

from desk import expr as E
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


def _err(fn, *a):
    try:
        return fn(*a)
    except E.ExprError as e:
        return {"error": str(e)}


def expr() -> dict:
    texts = ["NVDA/AMD", "SPY-IVV", "2*XLK-QQQ", "brk-b/spy", "BRK-B - SPY", "(A+B)/2", "-A+B", "A-B-C", "A - B - C", "T - V", "A/(B/C)",
             "A-(B-C)", "2*(A+B)*C", "^GSPC/^NDX", "EURUSD=X*100", "1.5*A-.5*B", "NVDA", "A/", "(A+B", "A$B", "",
             "2*3", "A--B"]
    out = {"tokenize": [{"text": t, "out": _err(lambda x: [list(k) for k in E.tokenize(x)], t)} for t in texts],
           "parse": [], "is_expression": [{"text": t, "out": E.is_expression(t)} for t in texts]}
    for t in texts:
        node = _err(E.parse, t)
        row = {"text": t, "out": node}
        if not isinstance(node, dict):
            row["to_text"] = E.to_text(node)
            row["symbols"] = E.symbols(node)
        out["parse"].append(row)
    vals = {"A": 10.0, "B": 4.0, "C": 0.0, "NVDA": 180.0, "AMD": 450.0, "XLK": 280.0, "QQQ": 600.0}
    out["evaluate"] = [{"text": t, "values": vals, "out": E.evaluate(E.parse(t), vals)}
                       for t in ["NVDA/AMD", "2*XLK-QQQ", "A/C", "A/(B-4)", "-A+B", "A-B-C", "(A+B)/2", "A*D", "A/B/2"]]
    series = {"A": [[1, 10.0], [2, 11.0], [3, None], [4, 12.0], [5, 13.0]],
              "B": [[0, 5.0], [2, 5.5], [3, 6.0], [4, 6.0], [5, 6.5]]}
    keys, al = E.align({k: [tuple(p) for p in v] for k, v in series.items()})
    out["align"] = [{"series": series, "keys": keys, "out": al},
                    {"series": {"A": [[1, 1.0]], "B": [[2, 2.0]]}, "keys": [], "out": {"A": [], "B": []}}]
    node = E.parse("A/B")
    out["evaluate_series"] = [{"text": "A/B", "aligned": {"A": [1.0, 2.0, 3.0], "B": [2.0, 0.0, 4.0]}, "n": 3,
                               "out": E.evaluate_series(node, {"A": [1.0, 2.0, 3.0], "B": [2.0, 0.0, 4.0]}, 3)}]
    zs = [[1.0, 2.0, 3.0, 4.0, 10.0], [5.0, 5.0, 5.0], [1.0, None, 2.0], [float(i % 7) for i in range(300)],
          [1.0, 2.0, None, 4.0, 3.0]]
    out["zscore"] = [{"values": v, "window": w, "out": list(E.zscore(v, w))} for v in zs for w in (252, 3)]
    return out


def alrt() -> dict:
    texts = ["NVDA > 220", "NVDA/AMD < 0.4", "NVDA IV30 > 45", "nvda iv30 >= 45.5", "2*XLK-QQQ <= -300",
             "BRK-B > 500", "SPY >= 650", "NVDA/AMD IV30 > 40", "NVDA", "NVDA > x", "NVDA = 3"]
    out = {"parse_alert": [{"text": t, "out": _err(E.parse_alert, t)} for t in texts]}
    out["alert_text"] = [{"alert": a, "out": E.alert_text(a)} for a in
                         [r["out"] for r in out["parse_alert"] if "error" not in r["out"]]]
    out["holds"] = [{"value": v, "op": op, "level": 1.0, "out": E.holds(v, op, 1.0)}
                    for op in (">", "<", ">=", "<=") for v in (0.5, 1.0, 1.5)]
    cmds = ["ALRT", "ALRT DEL 2", "ALRT RM 1", "ALRT DEL", "ALRT DEL 0", "ALRT DEL X", "ALRT CLEAR",
            "ALRT NVDA > 220", "alrt nvda iv30 > 45", "ALRT NVDA", "ALRT T - V < -300"]
    out["parse_alrt_command"] = [{"raw": c, "out": list(E.parse_alrt_command(c))} for c in cmds]
    out["alert_gauge"] = [{"value": v, "op": op, "level": lv, "out": E.alert_gauge(v, op, lv)}
                          for v, op, lv in [(214.13, ">", 220.0), (220.0, ">", 220.0), (250.0, ">", 220.0),
                                            (0.405, "<", 0.4), (None, ">", 1.0), (-342.86, "<=", -300.0),
                                            (0.5, ">", 0.0)]]
    # A price path checked against 'X > 10': each step feeds the armed state into the next one.
    path = [9.0, 11.0, 12.0, None, 9.5, 10.5, 10.5, 8.0]
    for start in (None, True, False):
        armed, steps = start, []
        for v in path:
            fire, armed = E.step(armed, v, ">", 10.0)
            steps.append({"value": v, "fire": fire, "armed": armed})
        out.setdefault("step", []).append({"op": ">", "level": 10.0, "start": start, "steps": steps})
    armed, steps = None, []
    for v in [12.0, 11.0, 9.0, 8.0, 12.0]:
        fire, armed = E.step(armed, v, "<", 10.0)
        steps.append({"value": v, "fire": fire, "armed": armed})
    out["step"].append({"op": "<", "level": 10.0, "start": None, "steps": steps})
    return out


FILES = {"vectors_lp.json": lp, "vectors_expr.json": expr, "vectors_alrt.json": alrt}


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
