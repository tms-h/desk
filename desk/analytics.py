"""Pure maths behind the research screens (no Textual, no network). Stable signatures:
the Rust port checks itself against tests/vectors_*.json generated from these functions."""

from __future__ import annotations

import math

TRADING_DAYS = 252


# ---------------------------------------------------------------- HIVG: realised vs implied

def log_returns(closes: list[float]) -> list[float]:
    """Close-to-close log returns; non-positive prices are skipped."""
    out = []
    for a, b in zip(closes, closes[1:]):
        if a > 0 and b > 0:
            out.append(math.log(b / a))
    return out


def realised_vol(returns: list[float]) -> float | None:
    """Annualised close-to-close vol of a window of log returns (sample stdev, mean removed)."""
    n = len(returns)
    if n < 2:
        return None
    m = sum(returns) / n
    var = sum((r - m) ** 2 for r in returns) / (n - 1)
    return math.sqrt(var * TRADING_DAYS)


def rolling_realised(closes: list[float], window: int) -> list[float | None]:
    """RV over the trailing `window` returns, aligned to closes (None until enough history)."""
    rets = [None] + [math.log(b / a) if a > 0 and b > 0 else 0.0 for a, b in zip(closes, closes[1:])]
    out: list[float | None] = []
    for i in range(len(closes)):
        if i < window:
            out.append(None)
            continue
        out.append(realised_vol([r for r in rets[i - window + 1: i + 1] if r is not None]))
    return out


def percentile_rank(history: list[float], value: float) -> float | None:
    """Share of history at or below value, 0..1 (None if no history)."""
    h = [x for x in history if x is not None]
    if not h:
        return None
    return sum(1 for x in h if x <= value) / len(h)


# ---------------------------------------------------------------- FA: statement helpers

def growth(new: float | None, old: float | None) -> float | None:
    """Fractional change; None when either is missing or the base is zero. Uses |old| so a smaller
    loss reads as growth."""
    if new is None or old is None or old == 0:
        return None
    return (new - old) / abs(old)


def margin(part: float | None, revenue: float | None) -> float | None:
    if part is None or not revenue:
        return None
    return part / revenue


def cagr(first: float | None, last: float | None, years: float) -> float | None:
    if not first or not last or first <= 0 or last <= 0 or years <= 0:
        return None
    return (last / first) ** (1 / years) - 1


# ---------------------------------------------------------------- ANR / EE

RATING_WEIGHTS = {"strongBuy": 1, "buy": 2, "hold": 3, "sell": 4, "strongSell": 5}


def consensus_score(counts: dict[str, int]) -> float | None:
    """Mean rating on Yahoo's 1 (strong buy) .. 5 (strong sell) scale."""
    n = sum(counts.get(k, 0) for k in RATING_WEIGHTS)
    if not n:
        return None
    return sum(RATING_WEIGHTS[k] * counts.get(k, 0) for k in RATING_WEIGHTS) / n


def consensus_label(score: float | None) -> str:
    if score is None:
        return "–"
    for cut, lab in ((1.5, "STRONG BUY"), (2.5, "BUY"), (3.5, "HOLD"), (4.5, "SELL")):
        if score < cut:
            return lab
    return "STRONG SELL"


def upside(target: float | None, price: float | None) -> float | None:
    if not target or not price:
        return None
    return target / price - 1


def surprise(actual: float | None, estimate: float | None) -> float | None:
    return growth(actual, estimate)
