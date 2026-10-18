"""Phase 4: the relative-value, arbitrage and pricing lens. Pure maths in maths.py; one screen per module."""

from .adr import AdrScreen
from .etf import EtfScreen
from .fwd import FwdScreen

SCREENS = {"FWD": FwdScreen, "ETF": EtfScreen, "ADR": AdrScreen}
FUNCS = {
    "FWD": "implied forward from put-call parity, carry, parity breaks",
    "ETF": "ETF premium/discount to NAV, top-holdings basket check",
    "ADR": "ADR vs home listing parity: premium bp, z-score vs history",
}
SEC_FUNCS = ("FWD",)  # offered after a ticker in autocomplete
