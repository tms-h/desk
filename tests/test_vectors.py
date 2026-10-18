"""The Python maths still reproduces every golden vector (run: .venv/bin/python -m pytest tests)."""

import json
import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(HERE := Path(__file__).parent))
import make_vectors as MV  # noqa: E402

HERE = Path(__file__).parent


def close(a, b, tol) -> bool:
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(close(a[k], b[k], tol) for k in a)
    if isinstance(a, list):
        return len(a) == len(b) and all(close(x, y, tol) for x, y in zip(a, b))
    if isinstance(a, float) or isinstance(b, float):
        return a is not None and b is not None and math.isclose(a, b, rel_tol=tol, abs_tol=1e-12)
    return a == b


def test_vectors() -> None:
    for name, fn in MV.SCREENS.items():
        saved = json.loads((HERE / f"vectors_{name}.json").read_text())
        fresh = json.loads(json.dumps(fn()))
        assert len(saved["cases"]) == len(fresh)
        for a, b in zip(saved["cases"], fresh):
            assert close(a["expect"], b["expect"], 1e-9), (name, a["fn"])


if __name__ == "__main__":
    test_vectors()
    print("vectors ok")
