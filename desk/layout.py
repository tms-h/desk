"""Launchpad (LP) logic: panel specs, tiling, focus moves, LP commands. Pure (no Textual, no I/O);
the Rust port checks itself against tests/vectors_lp.json."""

from __future__ import annotations

MAX_PANELS = 4
# An options / ETF market maker's screen: chain, smile, ETF premium to NAV, Fed odds.
DEFAULT_LAYOUT = ["NVDA OMON", "NVDA SKEW", "SPY ETF", "WIRP"]
# Functions that are about the market, not one security (no ticker in the spec).
MARKET_WIDE = {"WIRP", "GC", "EQS", "MOST", "WEI", "ECO", "TOP", "ETF", "ADR", "FVD", "PNL"}


def parse_panel(spec: str) -> tuple[str | None, str]:
    """'NVDA OMON' -> ('NVDA', 'OMON'); 'WIRP' -> (None, 'WIRP'); 'nvda' -> ('NVDA', 'GP')."""
    toks = spec.upper().split()
    if not toks:
        return None, "GP"
    if len(toks) == 1:
        return (None, toks[0]) if toks[0] in _KNOWN_FUNCS else (toks[0], "GP")
    return toks[0], toks[-1]


def format_panel(ticker: str | None, func: str) -> str:
    return func if ticker is None else f"{ticker} {func}"


_KNOWN_FUNCS: set[str] = set(MARKET_WIDE)


def register_funcs(funcs) -> None:
    """Teach parse_panel which single words are functions (the app passes its command table)."""
    _KNOWN_FUNCS.update(f.upper() for f in funcs)


def grid_rects(n: int, w: int, h: int) -> list[tuple[int, int, int, int]]:
    """Panel rectangles (x, y, w, h) tiling a w x h area: 1 full, 2 side by side, 3 = one big on the
    left and two stacked on the right, 4 = 2 x 2."""
    n = max(1, min(MAX_PANELS, n))
    lw = w // 2
    th = h // 2
    if n == 1:
        return [(0, 0, w, h)]
    if n == 2:
        return [(0, 0, lw, h), (lw, 0, w - lw, h)]
    if n == 3:
        return [(0, 0, lw, h), (lw, 0, w - lw, th), (lw, th, w - lw, h - th)]
    return [(0, 0, lw, th), (lw, 0, w - lw, th), (0, th, lw, h - th), (lw, th, w - lw, h - th)]


def neighbour(rects: list[tuple[int, int, int, int]], i: int, direction: str) -> int:
    """Index of the panel next to rects[i] in direction left/right/up/down (i itself if none).
    Prefers panels that overlap on the other axis, then the nearest."""
    x, y, w, h = rects[i]
    cx, cy = x + w / 2, y + h / 2
    best, best_score = i, None
    for j, (x2, y2, w2, h2) in enumerate(rects):
        if j == i:
            continue
        if direction == "right" and x2 >= x + w:
            gap, overlap = x2 - (x + w), min(y + h, y2 + h2) - max(y, y2)
        elif direction == "left" and x2 + w2 <= x:
            gap, overlap = x - (x2 + w2), min(y + h, y2 + h2) - max(y, y2)
        elif direction == "down" and y2 >= y + h:
            gap, overlap = y2 - (y + h), min(x + w, x2 + w2) - max(x, x2)
        elif direction == "up" and y2 + h2 <= y:
            gap, overlap = y - (y2 + h2), min(x + w, x2 + w2) - max(x, x2)
        else:
            continue
        cx2, cy2 = x2 + w2 / 2, y2 + h2 / 2
        off = abs(cy2 - cy) if direction in ("left", "right") else abs(cx2 - cx)
        score = (0 if overlap > 0 else 1, gap, off)
        if best_score is None or score < best_score:
            best, best_score = j, score
    return best


def parse_lp_command(raw: str) -> tuple:
    """A command typed while the Launchpad is open.

    ('load', name|None)  LP / LP <name>          ('save', name)   LP SAVE <name>
    ('del', name)        LP DEL <name>           ('add', spec)    LP ADD <ticker> <func>
    ('close',)           LP CLOSE                ('list',)        LP LIST
    ('set', ticker|None, func|None)   anything else: retarget the focused panel
        'AMD' -> ('set', 'AMD', None) keeps the function; 'SKEW' -> ('set', None, 'SKEW') keeps the ticker.
    """
    toks = raw.upper().split()
    if not toks:
        return ("none",)
    if toks[0] == "LP":
        rest = toks[1:]
        if not rest:
            return ("load", None)
        op = rest[0]
        if op == "SAVE" and len(rest) >= 2:
            return ("save", rest[1].lower())
        if op in ("DEL", "RM") and len(rest) >= 2:
            return ("del", rest[1].lower())
        if op == "ADD" and len(rest) >= 2:
            return ("add", " ".join(rest[1:]))
        if op == "CLOSE":
            return ("close",)
        if op == "LIST":
            return ("list",)
        return ("load", rest[0].lower())
    if len(toks) == 1:
        t = toks[0]
        return ("set", None, t) if t in _KNOWN_FUNCS else ("set", t, None)
    if len(toks) == 2:
        return ("set", toks[0], toks[1])
    return ("other", raw)
