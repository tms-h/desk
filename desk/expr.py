"""Expressions over tickers (`NVDA/AMD`, `SPY-IVV`, `2*XLK-QQQ`) and alert rules. Pure: no Textual,
no network. The Rust port checks itself against tests/vectors_expr.json and tests/vectors_alrt.json.

Grammar (usual precedence, left associative):
    expr   := term (('+' | '-') term)*
    term   := factor (('*' | '/') factor)*
    factor := NUMBER | TICKER | '(' expr ')' | '-' factor
A ticker is Yahoo-style: letters, digits, '.', '^', '='; a hyphen followed by exactly one letter stays
in the ticker (BRK-B, BF-B), any other hyphen is a minus (SPY-IVV). Spaces force a minus: 'T - V'."""

from __future__ import annotations

import math
import re

Node = tuple  # ("num", v) | ("sym", "NVDA") | ("neg", node) | ("bin", op, a, b)

_TOKEN = re.compile(r"\s*(?:(\d+(?:\.\d+)?|\.\d+)|([A-Z^][A-Z0-9.^=]*(?:-[A-Z](?![A-Z0-9.^=]))?)|(.))")


_ONE_LETTER = re.compile(r"[A-Z](?![A-Z0-9.^=])")


class ExprError(ValueError):
    pass


def tokenize(text: str) -> list[tuple[str, str]]:
    """[('num'|'sym'|'op', text)]."""
    out = []
    s = text.upper().strip()
    pos = 0
    while pos < len(s):
        m = _TOKEN.match(s, pos)
        if not m or m.end() == pos:
            break
        pos = m.end()
        num, sym, op = m.groups()
        if num is not None:
            out.append(("num", num))
        elif sym is not None:
            out.append(("sym", sym))
        elif op is not None and op.strip():
            if op not in "+-*/()":
                raise ExprError(f"unexpected '{op}'")
            out.append(("op", op))
    return out


def parse(text: str) -> Node:
    toks = tokenize(text)
    i = 0

    def peek() -> tuple[str, str] | None:
        return toks[i] if i < len(toks) else None

    def take() -> tuple[str, str]:
        nonlocal i
        if i >= len(toks):
            raise ExprError("unexpected end")
        i += 1
        return toks[i - 1]

    def factor() -> Node:
        kind, val = take()
        if kind == "num":
            return ("num", float(val))
        if kind == "sym":
            return ("sym", val)
        if val == "(":
            node = expr()
            if take() != ("op", ")"):
                raise ExprError("missing )")
            return node
        if val == "-":
            return ("neg", factor())
        raise ExprError(f"unexpected '{val}'")

    def term() -> Node:
        node = factor()
        while peek() in (("op", "*"), ("op", "/")):
            op = take()[1]
            node = ("bin", op, node, factor())
        return node

    def expr() -> Node:
        node = term()
        while peek() in (("op", "+"), ("op", "-")):
            op = take()[1]
            node = ("bin", op, node, term())
        return node

    if not toks:
        raise ExprError("empty")
    node = expr()
    if i != len(toks):
        raise ExprError(f"unexpected '{toks[i][1]}'")
    return node


def symbols(node: Node) -> list[str]:
    """Tickers in first-seen order, without repeats."""
    out: list[str] = []

    def walk(n: Node) -> None:
        if n[0] == "sym":
            if n[1] not in out:
                out.append(n[1])
        elif n[0] == "neg":
            walk(n[1])
        elif n[0] == "bin":
            walk(n[2])
            walk(n[3])

    walk(node)
    return out


def is_expression(text: str) -> bool:
    """True when text is an expression with at least one ticker and one operator (not a lone ticker)."""
    try:
        node = parse(text)
    except ExprError:
        return False
    return node[0] in ("bin", "neg") and bool(symbols(node))


def to_text(node: Node) -> str:
    """Canonical text: NVDA/AMD, 2*XLK-QQQ, (A+B)/2."""
    prec = {"+": 1, "-": 1, "*": 2, "/": 2}

    def go(n: Node, parent: int = 0, right: bool = False) -> str:
        if n[0] == "num":
            v = n[1]
            return str(int(v)) if v == int(v) else repr(v)
        if n[0] == "sym":
            return n[1]
        if n[0] == "neg":
            return "-" + go(n[1], 3)
        p = prec[n[1]]
        a, b = go(n[2], p), go(n[3], p, True)
        # 'T - V' needs spaces, or it reads back as the ticker T-V (like BRK-B).
        op = " - " if n[1] == "-" and a[-1:].isalpha() and _ONE_LETTER.match(b) else n[1]
        s = a + op + b
        return f"({s})" if p < parent or (right and p == parent) else s

    return go(node)


def evaluate(node: Node, values: dict[str, float | None]) -> float | None:
    """Value of the expression; None when a ticker is missing or a division by zero happens."""
    k = node[0]
    if k == "num":
        return node[1]
    if k == "sym":
        v = values.get(node[1])
        return None if v is None or (isinstance(v, float) and math.isnan(v)) else float(v)
    if k == "neg":
        v = evaluate(node[1], values)
        return None if v is None else -v
    a, b = evaluate(node[2], values), evaluate(node[3], values)
    if a is None or b is None:
        return None
    op = node[1]
    if op == "+":
        return a + b
    if op == "-":
        return a - b
    if op == "*":
        return a * b
    return None if b == 0 else a / b


def align(series: dict[str, list[tuple[object, float]]]) -> tuple[list[object], dict[str, list[float]]]:
    """Keep only the keys (dates or timestamps) every series has, in order."""
    if not series:
        return [], {}
    common = None
    maps = {}
    for sym, pts in series.items():
        m = {k: v for k, v in pts if v is not None}
        maps[sym] = m
        common = set(m) if common is None else common & set(m)
    keys = sorted(common or [])
    return keys, {sym: [maps[sym][k] for k in keys] for sym in series}


def evaluate_series(node: Node, aligned: dict[str, list[float]], n: int) -> list[float | None]:
    return [evaluate(node, {s: v[i] for s, v in aligned.items()}) for i in range(n)]


def zscore(values: list[float | None], window: int = 252) -> tuple[float | None, float | None, float | None]:
    """(z of the last value, mean, sample sd) over the trailing window (last value included)."""
    xs = [v for v in values[-window:] if v is not None]
    if len(xs) < 3:
        return None, None, None
    m = sum(xs) / len(xs)
    sd = math.sqrt(sum((x - m) ** 2 for x in xs) / (len(xs) - 1))
    z = (xs[-1] - m) / sd if sd > 0 else None
    return z, m, sd


# ---------------------------------------------------------------- alerts

ALERT_FIELDS = ("PX", "IV30")
_ALERT = re.compile(r"^\s*(.+?)\s*(>=|<=|>|<)\s*(-?\d+(?:\.\d+)?)\s*(%?)\s*$")


def parse_alert(text: str) -> dict:
    """'NVDA > 220' -> {'expr': 'NVDA', 'field': 'PX', 'op': '>', 'level': 220.0}
    'NVDA IV30 > 45' -> field IV30, level 0.45 (vol levels are in vol points)
    'NVDA/AMD < 0.4' -> expr 'NVDA/AMD'."""
    m = _ALERT.match(text.upper())
    if not m:
        raise ExprError("use: ALRT NVDA > 220  ·  ALRT NVDA/AMD < 0.4  ·  ALRT NVDA IV30 > 45")
    lhs, op, level = m.group(1), m.group(2), float(m.group(3))
    field = "PX"
    parts = lhs.split()
    if len(parts) >= 2 and parts[-1] in ALERT_FIELDS:
        field, lhs = parts[-1], " ".join(parts[:-1])
    node = parse(lhs)
    if field == "IV30":
        if node[0] != "sym":
            raise ExprError("IV30 alerts take one ticker")
        level = level / 100
    return {"expr": to_text(node), "field": field, "op": op, "level": level}


def alert_text(a: dict) -> str:
    lvl = a["level"] * 100 if a.get("field") == "IV30" else a["level"]
    lv = f"{lvl:g}"
    return f"{a['expr']}{' IV30' if a.get('field') == 'IV30' else ''} {a['op']} {lv}"


def holds(value: float, op: str, level: float) -> bool:
    return {">": value > level, "<": value < level, ">=": value >= level, "<=": value <= level}[op]


def step(armed: bool | None, value: float | None, op: str, level: float) -> tuple[bool, bool | None]:
    """One check of an alert: returns (fire, armed). Fires once when the condition becomes true from
    false; re-arms only after it is false again. armed=None is a new alert: the first value only sets
    the state (already past the level is not a crossing). A missing value changes nothing."""
    if value is None:
        return False, armed
    now = holds(value, op, level)
    if armed is None:
        return False, not now
    if now and armed:
        return True, False
    return False, armed if now else True


def parse_alrt_command(raw: str) -> tuple:
    """An ALRT command:  ('list',)  ALRT       ('del', n)  ALRT DEL n (1-based, as listed)
    ('clear',)  ALRT CLEAR       ('add', alert)  ALRT NVDA > 220       ('error', message)."""
    toks = raw.upper().split()
    if toks[:1] == ["ALRT"]:
        toks = toks[1:]
    if not toks:
        return ("list",)
    if toks[0] in ("DEL", "RM"):
        if len(toks) == 2 and toks[1].isdigit() and int(toks[1]) >= 1:
            return ("del", int(toks[1]))
        return ("error", "use: ALRT DEL <number from the list>")
    if toks == ["CLEAR"]:
        return ("clear",)
    try:
        return ("add", parse_alert(" ".join(toks)))
    except ExprError as e:
        return ("error", str(e))


def alert_gauge(value: float | None, op: str, level: float, span: float = 0.10) -> float | None:
    """Where value sits against the level on a track of level ± span (as a fraction of |level|),
    0 = left end, 0.5 = the level, 1 = right end; None when unknown. The firing side is right of
    the level for > and >=, left for < and <=."""
    if value is None:
        return None
    width = abs(level) * span or span
    return max(0.0, min(1.0, 0.5 + (value - level) / (2 * width)))
