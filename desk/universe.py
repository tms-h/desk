"""S&P 500 + ASX 200 universe for EQS and MOST: constituent list (cached a week) and bulk quotes.

Quotes come from Yahoo's batch quote endpoint (100 symbols a request, via yfinance's session/crumb) on one
daemon thread. Every chunk lands in ROWS as it arrives, so screens fill in incrementally; the last full
snapshot is kept on disk so reopening is instant and a failed refresh shows the old numbers marked stale.
"""

from __future__ import annotations

import csv
import io
import random
import threading
import time
import urllib.request

from .market import load_json, save_json

SPX_URL = "https://raw.githubusercontent.com/datasets/s-and-p-500-companies/main/data/constituents.csv"
ASX_URL = "https://en.wikipedia.org/wiki/S%26P/ASX_200"
QUOTE_URL = "https://query1.finance.yahoo.com/v7/finance/quote"
FIELDS = ("symbol,shortName,regularMarketPrice,regularMarketChangePercent,regularMarketVolume,"
          "averageDailyVolume3Month,marketCap,trailingPE,fiftyTwoWeekLow,fiftyTwoWeekHigh,currency,regularMarketTime")
LIST_TTL = 7 * 86400
QUOTE_TTL = 300.0
CHUNK = 100

SECTORS = {  # GICS sector -> short label
    "Information Technology": "Tech", "Health Care": "Health", "Financials": "Fin", "Consumer Discretionary": "Disc",
    "Communication Services": "Comm", "Industrials": "Indu", "Consumer Staples": "Stapl", "Energy": "Energy",
    "Utilities": "Util", "Real Estate": "RE", "Materials": "Mater",
}

# sym -> {"code","name","sector","mkt"} ; sym -> quote dict
MEMBERS: dict[str, dict] = {}
ROWS: dict[str, dict] = {}
STATE: dict = {"busy": False, "at": 0.0, "err": "", "stale": False, "done": 0, "total": 0, "audusd": 0.65,
               "cached_age": None}
_LOCK = threading.Lock()


def _short_sector(s: str) -> str:
    return SECTORS.get(s.strip(), s.strip()[:6] or "–")


def fetch_members() -> dict[str, dict]:
    out: dict[str, dict] = {}
    req = urllib.request.Request(SPX_URL, headers={"User-Agent": "desk/0.1"})
    with urllib.request.urlopen(req, timeout=20) as r:
        for rec in csv.DictReader(io.StringIO(r.read().decode())):
            code = rec["Symbol"].strip()
            out[code.replace(".", "-")] = {"code": code, "name": rec["Security"], "sector": _short_sector(rec["GICS Sector"]),
                                          "mkt": "US"}
    import pandas as pd

    req = urllib.request.Request(ASX_URL, headers={"User-Agent": "desk/0.1"})
    with urllib.request.urlopen(req, timeout=20) as r:
        tables = pd.read_html(io.StringIO(r.read().decode()))
    asx = next(t for t in tables if "Code" in t.columns and len(t) >= 150)
    for _, row in asx.iterrows():
        code = str(row["Code"]).strip()
        out[f"{code}.AX"] = {"code": f"{code}.AX", "name": str(row["Company"]), "sector": _short_sector(str(row["Sector"])),
                             "mkt": "ASX"}
    return out


def fetch_quotes(symbols: list[str]) -> list[dict]:
    from yfinance.data import YfData

    r = YfData().get_raw_json(QUOTE_URL, params={"symbols": ",".join(symbols), "fields": FIELDS})
    return (r.get("quoteResponse") or {}).get("result") or []


def _row(q: dict) -> dict:
    return {k: q.get(k) for k in ("regularMarketPrice", "regularMarketChangePercent", "regularMarketVolume",
                                  "averageDailyVolume3Month", "marketCap", "trailingPE", "fiftyTwoWeekLow",
                                  "fiftyTwoWeekHigh", "currency", "regularMarketTime", "shortName")}


def ensure(on_update) -> None:
    """Load the disk caches at once, then refresh constituents (weekly) and quotes (5 min) on a daemon thread.
    on_update() is called from that thread after each chunk."""
    with _LOCK:
        if not MEMBERS:
            got = load_json("members.json")
            if got:
                MEMBERS.update(got[1])
        if not ROWS:
            got = load_json("universe-quotes.json")
            if got:
                ROWS.update(got[1].get("rows", {}))
                STATE["audusd"] = got[1].get("audusd", STATE["audusd"])
                STATE["at"] = time.monotonic() - got[0]
                STATE["cached_age"] = got[0]
        if STATE["busy"] or (ROWS and time.monotonic() - STATE["at"] < QUOTE_TTL):
            return
        STATE["busy"] = True

    def run() -> None:
        try:
            got = load_json("members.json")
            if not MEMBERS or not got or got[0] > LIST_TTL:
                try:
                    m = fetch_members()
                    if len(m) > 400:
                        MEMBERS.clear()
                        MEMBERS.update(m)
                        save_json("members.json", m)
                except Exception as e:
                    if not MEMBERS:
                        raise
                    STATE["err"] = f"list: {str(e)[:40]}"
            syms = list(MEMBERS)
            STATE.update(total=len(syms), done=0)
            failed = 0
            fx = fetch_quotes(["AUDUSD=X"])
            if fx and fx[0].get("regularMarketPrice"):
                STATE["audusd"] = float(fx[0]["regularMarketPrice"])
            for i in range(0, len(syms), CHUNK):
                part = syms[i:i + CHUNK]
                try:
                    for q in fetch_quotes(part):
                        if q.get("symbol") in MEMBERS:
                            ROWS[q["symbol"]] = _row(q)
                except Exception:
                    failed += 1
                STATE["done"] = min(len(syms), i + CHUNK)
                on_update()
            if failed * CHUNK >= len(syms):
                raise RuntimeError("every quote request failed")
            STATE.update(at=time.monotonic(), err="" if not failed else f"{failed} chunks failed", stale=False,
                         cached_age=None)
            save_json("universe-quotes.json", {"rows": ROWS, "audusd": STATE["audusd"]})
        except Exception as e:
            STATE.update(err=str(e)[:60], stale=bool(ROWS))
        finally:
            STATE["busy"] = False
            on_update()

    threading.Thread(target=run, daemon=True).start()


def rows() -> list[dict]:
    """Joined member + quote rows with market cap in USD; members without a quote are skipped."""
    fx = STATE["audusd"] or 0.65
    out = []
    for sym, m in MEMBERS.items():
        q = ROWS.get(sym)
        if not q or q.get("regularMarketPrice") is None:
            continue
        cap = q.get("marketCap")
        if cap and m["mkt"] == "ASX":
            cap *= fx
        lo, hi, px = q.get("fiftyTwoWeekLow"), q.get("fiftyTwoWeekHigh"), q["regularMarketPrice"]
        out.append({
            "sym": sym, "code": m["code"], "name": m["name"], "sector": m["sector"], "mkt": m["mkt"],
            "px": px, "chg": q.get("regularMarketChangePercent") or 0.0, "vol": q.get("regularMarketVolume") or 0,
            "avgvol": q.get("averageDailyVolume3Month") or 0, "cap": cap, "pe": q.get("trailingPE"),
            "r52": (px - lo) / (hi - lo) if lo is not None and hi and hi > lo else None,
            "turnover": px * (q.get("regularMarketVolume") or 0) * (fx if m["mkt"] == "ASX" else 1.0),
        })
    return out


_DEMO: list[dict] = []


def demo_rows() -> list[dict]:
    if _DEMO:
        return _DEMO
    rng = random.Random(7)
    names = {"US": ["Apex", "Northwind", "Contoso", "Globex", "Initech", "Umbrella", "Hooli", "Vandelay", "Stark",
                    "Wayne", "Tyrell", "Cyberdyne", "Soylent", "Wonka", "Acme", "Gringotts", "Monarch", "Oscorp"],
             "ASX": ["Koala", "Wattle", "Opal", "Banksia", "Dingo", "Pilbara", "Murray", "Uluru", "Barrier", "Kimberley"]}
    sectors = list(SECTORS.values())
    for mkt, n in (("US", 120), ("ASX", 50)):
        for i in range(n):
            base = rng.choice(names[mkt])
            code = (base[:3] + chr(65 + i % 26)).upper()
            code = code if mkt == "US" else code[:3] + ".AX"
            px = rng.lognormvariate(4, 0.9) if mkt == "US" else rng.lognormvariate(2.5, 0.9)
            vol = rng.lognormvariate(15, 1.1)
            cap = rng.lognormvariate(24, 1.2)
            _DEMO.append({
                "sym": code, "code": code, "name": f"{base} {['Corp', 'Holdings', 'Group', 'Ltd'][i % 4]}",
                "sector": rng.choice(sectors), "mkt": mkt, "px": px, "chg": rng.gauss(0.2, 1.8), "vol": vol,
                "avgvol": vol * rng.lognormvariate(0, 0.4), "cap": cap,
                "pe": rng.lognormvariate(3.1, 0.5) if rng.random() > 0.1 else None, "r52": rng.random(),
                "turnover": px * vol,
            })
    return _DEMO
