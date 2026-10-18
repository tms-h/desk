"""ECO: the economic calendar from ForexFactory's free weekly JSON (no key).

    https://nfs.faireconomy.media/ff_calendar_thisweek.json
    [{"title": "CPI y/y", "country": "GBP", "date": "2026-10-21T02:00:00-04:00", "impact": "High",
      "forecast": "3.9%", "previous": "3.8%"}, ...]          ("actual" appears only sometimes)

`rows` is pure (the Rust port checks itself against tests/vectors_eco.json); `fetch` caches the raw
week on disk so a restart or a failed request still has something to show."""

from __future__ import annotations

import json
import os
import time
import urllib.request
from datetime import datetime, timedelta
from pathlib import Path

URL = "https://nfs.faireconomy.media/ff_calendar_thisweek.json"
CACHE = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "desk" / "ff_calendar_thisweek.json"
FRESH = 30 * 60  # the feed asks for gentle polling; it only changes when forecasts move

CTY = {"USD": "US", "EUR": "EZ", "GBP": "GB", "JPY": "JP", "AUD": "AU", "NZD": "NZ", "CAD": "CA",
       "CHF": "CH", "CNY": "CN", "ALL": "··"}
IMPACT = {"HIGH": 3, "MEDIUM": 2, "LOW": 1, "HOLIDAY": 0}


def rows(items: list[dict], now: datetime, tz, min_impact: int = 1, max_past: int = 3) -> list[tuple]:
    """Calendar rows in the widget's shape, times in tz:
        (phase, "HH:MM", country, event, actual, forecast, previous, impact 0-3)
    phase is "past" or "next" for events, and marker rows ("now", "tomorrow", "Wed 21") carry only the
    phase. Keeps the last max_past events before now, then everything after; drops events below
    min_impact (holidays, impact 0, are kept only when min_impact is 0)."""
    evs = []
    for it in items:
        try:
            t = datetime.fromisoformat(str(it["date"])).astimezone(tz)
        except (KeyError, ValueError, TypeError):
            continue
        imp = IMPACT.get(str(it.get("impact", "")).upper(), 1)
        if imp < min_impact:
            continue
        cty = str(it.get("country", "")).upper()
        evs.append((t, CTY.get(cty, cty[:2]), str(it.get("title", "")).strip(), str(it.get("actual") or ""),
                    str(it.get("forecast") or ""), str(it.get("previous") or ""), imp))
    evs.sort(key=lambda e: e[0])
    now = now.astimezone(tz)
    past = [e for e in evs if e[0] <= now and e[0].date() == now.date()][-max_past:] if max_past else []  # today only
    out = [("past", e[0].strftime("%H:%M"), *e[1:]) for e in past]
    out.append(("now", "", "", "", "", "", "", 0))
    day = now.date()
    for e in (e for e in evs if e[0] > now):
        d = e[0].date()
        if d != day:
            label = "tomorrow" if d == now.date() + timedelta(days=1) else e[0].strftime("%a %d")
            out.append((label, "", "", "", "", "", "", 0))
            day = d
        out.append(("next", e[0].strftime("%H:%M"), *e[1:]))
    return out


def load_cached() -> tuple[list[dict] | None, float]:
    """(items, age in seconds) from the disk cache, or (None, inf)."""
    try:
        return json.loads(CACHE.read_text()), time.time() - CACHE.stat().st_mtime
    except (OSError, ValueError):
        return None, float("inf")


def fetch(force: bool = False) -> tuple[list[dict] | None, str]:
    """The week's items and a status: "" fresh, "stale" (old cache after a failed request), "no data".
    Blocking: call from a worker thread."""
    items, age = load_cached()
    if items is not None and age < FRESH and not force:
        return items, ""
    try:
        req = urllib.request.Request(URL, headers={"User-Agent": "desk/0.1 (terminal market monitor)"})
        with urllib.request.urlopen(req, timeout=15) as r:
            got = json.loads(r.read())
        if not isinstance(got, list):
            raise ValueError("unexpected payload")
        CACHE.parent.mkdir(parents=True, exist_ok=True)
        tmp = CACHE.with_suffix(".tmp")
        tmp.write_text(json.dumps(got))
        tmp.replace(CACHE)
        return got, ""
    except Exception:
        return (items, "stale") if items is not None else (None, "no data")
