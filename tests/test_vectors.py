"""Pure-maths checks for GC and WIRP against tests/vectors_*.json (also the Rust port's fixtures).

Run: .venv/bin/python -m unittest discover tests
"""

import json
import unittest
from datetime import date
from pathlib import Path

from desk import gc as G
from desk import wirp as W

HERE = Path(__file__).parent


class GcVectors(unittest.TestCase):
    def test_curve_maths(self):
        v = json.loads((HERE / "vectors_gc.json").read_text())
        g, e = G.parse(v["csv"]), v["expect"]
        self.assertEqual(g.now.asof.isoformat(), e["asof"])
        self.assertEqual(g.m1.asof.isoformat(), e["m1_asof"])
        self.assertEqual(g.y1.asof.isoformat(), e["y1_asof"])
        self.assertEqual(G.deltas(g.now, g.m1), e["d1m_bp"])
        self.assertEqual(G.deltas(g.now, g.y1), e["d1y_bp"])
        self.assertEqual(G.spread_stats(g.s2s10), e["spread"])


class WirpVectors(unittest.TestCase):
    def setUp(self):
        self.v = json.loads((HERE / "vectors_wirp.json").read_text())
        self.fomc = [date.fromisoformat(d) for d in self.v["fomc"]]

    @staticmethod
    def _implied(j):
        return {tuple(map(int, k.split("-"))): x for k, x in j.items()}

    def test_contract_codes(self):
        for k, sym in self.v["contracts"].items():
            y, m = map(int, k.split("-"))
            self.assertEqual(W.contract(y, m), sym)

    def test_odds(self):
        for c in self.v["odds_only"]:
            got = [[bp, round(p, 6)] for bp, p in W.odds(c["pre"], c["post"])]
            self.assertEqual(got, c["odds"])

    def test_meetings(self):
        for c in self.v["cases"]:
            implied = self._implied(c.get("implied") or self.v["implied"])
            post, src = W.post_meeting_rate(date.fromisoformat(c["meeting"]), c["pre"], implied, self.fomc)
            self.assertAlmostEqual(post, c["post"], places=6)
            self.assertEqual(src, c["source"])
            got = [[bp, round(p, 6)] for bp, p in W.odds(c["pre"], post)]
            self.assertEqual(got, c["odds"])


if __name__ == "__main__":
    unittest.main()
