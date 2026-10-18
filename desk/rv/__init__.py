"""Phase 4: the relative-value, arbitrage and pricing lens. Pure maths in maths.py; one screen per module."""

from .adr import AdrScreen
from .em import EmScreen
from .etf import EtfScreen
from .fvd import FvdScreen
from .fwd import FwdScreen
from .ovdv import OvdvScreen

SCREENS = {"FWD": FwdScreen, "ETF": EtfScreen, "ADR": AdrScreen, "EM": EmScreen, "FVD": FvdScreen, "OVDV": OvdvScreen}
FUNCS = {
    "FWD": "implied forward from put-call parity, carry, parity breaks",
    "EM": "earnings implied move vs past reactions; watchlist earnings calendar",
    "ETF": "ETF premium/discount to NAV, top-holdings basket check",
    "FVD": "index futures fair value, basis, implied financing vs T-bill",
    "OVDV": "implied vol surface heatmap: delta or moneyness x expiry, RR and fly",
    "ADR": "ADR vs home listing parity: premium bp, z-score vs history",
}
SEC_FUNCS = ("FWD", "EM", "OVDV")  # offered after a ticker in autocomplete
