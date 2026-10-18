"""Phase 4: the relative-value, arbitrage and pricing lens. Pure maths in maths.py; one screen per module."""

from .etf import EtfScreen
from .fwd import FwdScreen

SCREENS = {"FWD": FwdScreen, "ETF": EtfScreen}
FUNCS = {
    "FWD": "implied forward from put-call parity, carry, parity breaks",
    "ETF": "ETF premium/discount to NAV, top-holdings basket check",
}
SEC_FUNCS = ("FWD",)  # offered after a ticker in autocomplete
