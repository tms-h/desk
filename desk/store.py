"""Saved Launchpad layouts and alerts in ~/.config/desk/config.toml, next to the watchlist.

    [layouts]
    default = ["NVDA OMON", "NVDA SKEW", "SPY ETF", "WIRP"]

    [[alert]]
    expr = "NVDA/AMD"
    op = "<"
    level = 0.4
    fired = "2026-10-19 13:05"      # last time it fired (shown in ALRT)

    [[alert]]
    expr = "NVDA"
    field = "IV30"                  # PX (default) or IV30 (level as a fraction: 0.45 = 45 vol)
    op = ">"
    level = 0.45

Writes replace only these tables and keep the rest of the file as written."""

from __future__ import annotations

import re
import tomllib

from . import live as L


def _read() -> dict:
    try:
        return tomllib.loads(L.CONFIG_PATH.read_text()) if L.CONFIG_PATH.exists() else {}
    except Exception:
        return {}


def strip_tables(text: str, header: str) -> str:
    """Remove every `[header]` / `[[header]]` table (up to the next table header) from TOML text."""
    pat = re.compile(r"(?ms)^\[\[?" + re.escape(header) + r"\]\]?[ \t]*\n.*?(?=^\[|\Z)")
    return pat.sub("", text).rstrip() + "\n"


def _write(header: str, block: str) -> None:
    L.CONFIG_PATH.parent.mkdir(parents=True, exist_ok=True)
    text = L.CONFIG_PATH.read_text() if L.CONFIG_PATH.exists() else "# desk config\n"
    text = strip_tables(text, header)
    if block:
        text = text.rstrip() + "\n\n" + block.rstrip() + "\n"
    tmp = L.CONFIG_PATH.with_suffix(".tmp")
    tmp.write_text(text)
    tmp.replace(L.CONFIG_PATH)


def _q(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


# ---------------------------------------------------------------- layouts

def load_layouts() -> dict[str, list[str]]:
    raw = _read().get("layouts", {})
    return {str(k): [str(p) for p in v] for k, v in raw.items() if isinstance(v, list) and v}


def save_layouts(layouts: dict[str, list[str]]) -> None:
    lines = ["[layouts]"] + [f"{_q(k) if not re.fullmatch(r'[A-Za-z0-9_-]+', k) else k} = ["
                             + ", ".join(_q(p) for p in v) + "]" for k, v in sorted(layouts.items())]
    _write("layouts", "\n".join(lines) if layouts else "")


# ---------------------------------------------------------------- alerts

def load_alerts() -> list[dict]:
    out = []
    for a in _read().get("alert", []):
        try:
            field = str(a.get("field", "PX")).upper()
            if field not in ("PX", "IV30") or str(a["op"]) not in (">", "<", ">=", "<="):
                continue
            out.append({"expr": str(a["expr"]), "field": field, "op": str(a["op"]), "level": float(a["level"]),
                        "fired": str(a.get("fired", ""))})
        except (KeyError, TypeError, ValueError):
            continue
    return out


def save_alerts(alerts: list[dict]) -> None:
    blocks = []
    for a in alerts:
        b = f"[[alert]]\nexpr = {_q(a['expr'])}"
        if a.get("field", "PX") != "PX":
            b += f"\nfield = {_q(a['field'])}"
        b += f"\nop = {_q(a['op'])}\nlevel = {float(a['level'])!r}"
        if a.get("fired"):
            b += f"\nfired = {_q(a['fired'])}"
        blocks.append(b)
    _write("alert", "\n\n".join(blocks))
