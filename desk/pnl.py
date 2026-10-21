"""PNL: daily P&L attribution for a book of option and stock legs (maths prototype for the Rust screen).

Between two snapshots of one leg (start s0, end s1), the position's P&L is split with the greeks
from the START of the period:

    P&L    = qty · mult · (mark1 − mark0)
    delta  = Δ · ΔS                 Δ = qty · mult · delta        (shares)
    gamma  = ½ · Γ · ΔS²            Γ = qty · mult · gamma        (shares per $1)
    theta  = Θ · days               Θ = qty · mult · theta        ($ per calendar day)
    vega   = ν · ΔIV                ν = qty · mult · vega         ($ per IV point), ΔIV in points
    resid  = P&L − (delta + gamma + theta + vega)

mult is 100 for an option contract and 1 for a share; a stock leg has delta 1 and nothing else, so
its P&L is all delta and its residual is 0. days = calendar days between the two snapshot times
(theta is per calendar day, as in Black-Scholes with t in years of 365 days).

The residual holds everything a second-order Taylor step in spot and first-order steps in time and
vol leave out: vanna (ΔS·ΔIV), volga (ΔIV²), charm (Δ drifting with time), rates and dividends, a
mark that moved inside the bid/ask, and a mid that is not the model price (smile, early exercise).
"""

from __future__ import annotations

import math

PARTS = ("delta", "gamma", "theta", "vega", "resid")


def position_greeks(snap: dict, qty: float, mult: float) -> dict:
    """Per-share greeks of a snapshot -> position units (qty · mult each)."""
    m = qty * mult
    return {"delta": m * snap["delta"], "gamma": m * snap["gamma"], "theta": m * snap["theta"], "vega": m * snap["vega"]}


def attribute(s0: dict, s1: dict, qty: float, mult: float, days: float) -> dict:
    """One leg between two snapshots {spot, mark, iv (decimal), delta, gamma, theta, vega} -> $ parts.

    Returns pnl, delta, gamma, theta, vega, resid ($), the moves (ds in $, div in IV points, days)
    and the position greeks used (pos_delta, pos_gamma, pos_theta, pos_vega)."""
    g = position_greeks(s0, qty, mult)
    ds = s1["spot"] - s0["spot"]
    div = (s1["iv"] - s0["iv"]) * 100.0 if s0["iv"] and s1["iv"] else 0.0
    pnl = qty * mult * (s1["mark"] - s0["mark"])
    out = {
        "pnl": pnl,
        "delta": g["delta"] * ds,
        "gamma": 0.5 * g["gamma"] * ds * ds,
        "theta": g["theta"] * days,
        "vega": g["vega"] * div,
    }
    out["resid"] = pnl - (out["delta"] + out["gamma"] + out["theta"] + out["vega"])
    out.update(ds=ds, div=div, days=days, pos_delta=g["delta"], pos_gamma=g["gamma"], pos_theta=g["theta"],
               pos_vega=g["vega"])
    return out


def total(parts: list[dict]) -> dict:
    """Sum of legs' attributions (pnl and the five parts)."""
    return {k: math.fsum(p[k] for p in parts) for k in ("pnl",) + PARTS}


def days_between(ts0: float, ts1: float) -> float:
    """Calendar days between two unix times."""
    return (ts1 - ts0) / 86400.0


def second_order(s0: dict, s1: dict, qty: float, mult: float, vanna: float, volga: float) -> dict:
    """The cross terms the screen leaves in the residual, for judging whether they are worth a bar:
    vanna · ΔS · ΔIV and ½ · volga · ΔIV², with vanna = dΔ/dσ per IV point and volga = dν/dσ per IV point
    (per share). Not drawn; see the PNL notes in ROADMAP."""
    ds = s1["spot"] - s0["spot"]
    div = (s1["iv"] - s0["iv"]) * 100.0
    m = qty * mult
    return {"vanna": m * vanna * ds * div, "volga": 0.5 * m * volga * div * div}
