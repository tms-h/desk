"""`desk record`: save today's implied-vol snapshot for every watchlist ticker.

One row per (date, ticker): spot, 30-day constant-maturity ATM IV, 25-delta risk reversal on the
expiry nearest 30 days, and the ATM term structure (JSON). HIVG reads this history.
Run daily after the US close by a systemd user timer (see systemd/).
"""

from __future__ import annotations

import json
import sqlite3
import sys
import time
from datetime import date, datetime, timedelta
from pathlib import Path

from . import live as L
from . import options as O
from . import sources as S

DB_PATH = Path.home() / ".local" / "share" / "desk" / "iv.sqlite"
MAX_DTE = 400
MAX_EXPIRIES = 10

SCHEMA = """
CREATE TABLE IF NOT EXISTS iv (
    day     TEXT NOT NULL,      -- US trading date the quotes belong to (ET)
    ticker  TEXT NOT NULL,      -- Yahoo symbol
    ts      TEXT NOT NULL,      -- when recorded (UTC ISO)
    spot    REAL,
    atm30   REAL,               -- 30-day constant-maturity ATM IV (decimal)
    rr25    REAL,               -- 25-delta call IV minus put IV, expiry nearest 30d
    rr_dte  INTEGER,
    term    TEXT,               -- JSON [[dte, atm_iv], ...]
    PRIMARY KEY (day, ticker)
);
"""


def connect(path: Path = DB_PATH) -> sqlite3.Connection:
    path.parent.mkdir(parents=True, exist_ok=True)
    db = sqlite3.connect(path)
    db.executescript(SCHEMA)
    return db


def snapshot(symbol: str) -> dict | None:
    exps = [d for d in S.SOURCE.expiries(symbol) if 0 < (d - date.today()).days <= MAX_DTE][:MAX_EXPIRIES]
    if not exps:
        return None
    term, chains = [], []
    for exp in exps:
        try:
            ch = S.SOURCE.chain(symbol, exp)
        except Exception:
            continue
        v = O.atm_iv(ch)
        if v:
            term.append((ch.dte, round(v, 5)))
            chains.append(ch)
    if not chains:
        return None
    near = min(chains, key=lambda c: abs(c.dte - 30))
    rr = O.rr25(near)
    return {"spot": chains[0].spot, "atm30": O.constant_maturity(term, 30), "rr25": rr,
            "rr_dte": near.dte, "term": term}


def history(symbol: str, path: Path = DB_PATH) -> list[tuple[str, float | None, float | None]]:
    """[(day, atm30, rr25)] oldest first; empty if nothing recorded yet."""
    if not path.exists():
        return []
    with sqlite3.connect(path) as db:
        return db.execute("SELECT day, atm30, rr25 FROM iv WHERE ticker = ? ORDER BY day", (symbol,)).fetchall()


def trading_day(now: datetime | None = None) -> date:
    """The US session whose prices a snapshot taken now holds: today from the 09:30 ET open on a
    weekday (intraday until the evening run replaces it), else the previous weekday (holidays not
    handled: a holiday run just repeats the prior close). Before the open the quotes are the last close."""
    now = now or datetime.now(O.ET)
    d = now.date()
    if d.weekday() < 5 and (now.hour, now.minute) >= (9, 30):
        return d
    d -= timedelta(days=1)
    while d.weekday() >= 5:
        d -= timedelta(days=1)
    return d


def main(argv: list[str] | None = None) -> int:
    cfg = L.load_config()
    symbols = [s for s in cfg.watchlist]
    db = connect()
    day = trading_day().isoformat()
    ok = 0
    for sym in symbols:
        t0 = time.monotonic()
        try:
            snap = snapshot(sym)
        except Exception as e:
            print(f"{sym:10} error: {str(e)[:80]}", flush=True)
            continue
        if not snap:
            print(f"{sym:10} no options", flush=True)
            continue
        db.execute("INSERT OR REPLACE INTO iv VALUES (?,?,?,?,?,?,?,?)",
                   (day, sym, datetime.utcnow().isoformat(timespec="seconds"), snap["spot"], snap["atm30"],
                    snap["rr25"], snap["rr_dte"], json.dumps(snap["term"])))
        db.commit()
        ok += 1
        a = snap["atm30"]
        rr = snap["rr25"]
        print(f"{sym:10} atm30 {a * 100 if a else float('nan'):5.1f}%  rr25 "
              f"{rr * 100 if rr is not None else float('nan'):+5.1f}  {len(snap['term'])} expiries  "
              f"{time.monotonic() - t0:.1f}s", flush=True)
    print(f"recorded {ok}/{len(symbols)} into {DB_PATH}", flush=True)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
