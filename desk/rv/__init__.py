"""Phase 4: the relative-value, arbitrage and pricing lens. Pure maths in maths.py; one screen per module."""

from .fwd import FwdScreen

SCREENS = {"FWD": FwdScreen}
FUNCS = {
    "FWD": "implied forward from put-call parity, carry, parity breaks",
}
SEC_FUNCS = ("FWD",)  # offered after a ticker in autocomplete
