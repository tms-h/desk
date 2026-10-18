"""Fundamentals, estimates and analyst data from Yahoo (blocking: worker threads only).

Returns plain dicts/lists so screens never see pandas. Quotes and option chains go through
sources.SOURCE; this module is Yahoo-only reference data that changes slowly.
"""

from __future__ import annotations

import math
from datetime import date, datetime

STATEMENTS = {
    "IS": [("Total Revenue", "Revenue"), ("Cost Of Revenue", "Cost of revenue"), ("Gross Profit", "Gross profit"),
           ("Research And Development", "R&D"), ("Selling General And Administration", "SG&A"),
           ("Operating Income", "Operating income"), ("EBITDA", "EBITDA"), ("Net Income", "Net income"),
           ("Diluted EPS", "EPS (diluted)")],
    "BS": [("Cash Cash Equivalents And Short Term Investments", "Cash & ST inv."), ("Total Assets", "Total assets"),
           ("Total Debt", "Total debt"), ("Net Debt", "Net debt"),
           ("Total Liabilities Net Minority Interest", "Total liabilities"), ("Stockholders Equity", "Equity"),
           ("Working Capital", "Working capital"), ("Ordinary Shares Number", "Shares out")],
    "CF": [("Operating Cash Flow", "Operating CF"), ("Capital Expenditure", "Capex"), ("Free Cash Flow", "Free CF"),
           ("Repurchase Of Capital Stock", "Buybacks"), ("Cash Dividends Paid", "Dividends"),
           ("Stock Based Compensation", "SBC")],
}


def _num(x) -> float | None:
    try:
        v = float(x)
    except (TypeError, ValueError):
        return None
    return None if math.isnan(v) or math.isinf(v) else v


def fetch_des(symbol: str) -> dict:
    import yfinance as yf

    info = yf.Ticker(symbol).info or {}
    keys = ["shortName", "longName", "sector", "industry", "country", "fullTimeEmployees", "website", "exchange",
            "marketCap", "enterpriseValue", "trailingPE", "forwardPE", "pegRatio", "trailingPegRatio",
            "priceToSalesTrailing12Months", "priceToBook", "enterpriseToEbitda", "grossMargins", "operatingMargins",
            "profitMargins", "returnOnEquity", "returnOnAssets", "revenueGrowth", "earningsGrowth", "totalCash",
            "totalDebt", "debtToEquity", "currentRatio", "freeCashflow", "trailingEps", "forwardEps",
            "trailingAnnualDividendYield", "payoutRatio", "beta", "fiftyTwoWeekLow", "fiftyTwoWeekHigh",
            "averageVolume", "sharesOutstanding", "floatShares", "shortPercentOfFloat", "shortRatio",
            "heldPercentInsiders", "heldPercentInstitutions", "currentPrice", "regularMarketPrice",
            "longBusinessSummary", "totalRevenue", "ebitda", "industryKey"]
    out = {k: info.get(k) for k in keys}
    for k, v in list(out.items()):
        if k not in ("shortName", "longName", "sector", "industry", "country", "website", "exchange",
                     "longBusinessSummary", "industryKey"):
            out[k] = _num(v)
    return out


PEER_KEYS = ("shortName", "marketCap", "trailingPE", "forwardPE", "grossMargins", "operatingMargins",
             "revenueGrowth", "returnOnEquity")


def fetch_peers(symbol: str, industry_key: str | None, n: int = 4) -> list[dict]:
    """The largest companies in the same Yahoo industry (by market weight), excluding `symbol`."""
    import yfinance as yf

    if not industry_key:
        return []
    tc = yf.Industry(industry_key).top_companies
    if tc is None or tc.empty:
        return []
    out = []
    for sym in tc.index:
        if sym == symbol or len(out) >= n:
            continue
        try:
            info = yf.Ticker(sym).info or {}
        except Exception:
            continue
        if not info.get("marketCap"):
            continue  # foreign listings Yahoo can't quote (e.g. SKHY)
        d = {k: (info.get(k) if k == "shortName" else _num(info.get(k))) for k in PEER_KEYS}
        d["symbol"] = sym
        out.append(d)
    return out


def fetch_fa(symbol: str, quarterly: bool) -> dict:
    """{'IS'|'BS'|'CF': {'periods': [date...] oldest first, 'rows': [(label, [values...])]}}"""
    import yfinance as yf

    t = yf.Ticker(symbol)
    frames = {
        "IS": t.quarterly_income_stmt if quarterly else t.income_stmt,
        "BS": t.quarterly_balance_sheet if quarterly else t.balance_sheet,
        "CF": t.quarterly_cashflow if quarterly else t.cashflow,
    }
    out = {}
    for key, df in frames.items():
        if df is None or df.empty:
            out[key] = {"periods": [], "rows": []}
            continue
        cols = sorted(df.columns)
        periods = [c.date() if hasattr(c, "date") else c for c in cols]
        rows = []
        for field, label in STATEMENTS[key]:
            if field in df.index:
                rows.append((label, [_num(df.at[field, c]) for c in cols]))
        # drop periods where every row is empty (Yahoo pads old years with NaN)
        keep = [i for i in range(len(cols)) if any(v[i] is not None for _, v in rows)]
        out[key] = {"periods": [periods[i] for i in keep], "rows": [(lab, [v[i] for i in keep]) for lab, v in rows]}
    return out


def _records(df) -> list[dict]:
    if df is None or getattr(df, "empty", True):
        return []
    df = df.reset_index()
    return [{k: (_num(v) if not isinstance(v, str) else v) if k not in ("period", "quarter", "index", "GradeDate")
             else v for k, v in r.items()} for r in df.to_dict("records")]


def fetch_ee(symbol: str) -> dict:
    import yfinance as yf

    t = yf.Ticker(symbol)
    out = {"eps": _records(t.earnings_estimate), "rev": _records(t.revenue_estimate),
           "trend": _records(t.eps_trend), "history": _records(t.earnings_history), "next": None}
    try:
        cal = t.calendar or {}
        nxt = cal.get("Earnings Date")
        out["next"] = nxt[0] if isinstance(nxt, list) and nxt else nxt
    except Exception:
        pass
    for r in out["history"]:
        q = r.get("quarter")
        r["quarter"] = q.date() if hasattr(q, "date") else q
    out["dates"] = []  # longer reported-vs-estimate history, oldest first
    try:
        ed = t.get_earnings_dates(limit=20)
        if ed is not None and not ed.empty:
            for when, r in ed.sort_index().iterrows():
                act, est = _num(r.get("Reported EPS")), _num(r.get("EPS Estimate"))
                if act is not None:
                    out["dates"].append({"date": when.date(), "actual": act, "estimate": est})
    except Exception:
        pass
    return out


def fetch_anr(symbol: str) -> dict:
    import yfinance as yf

    t = yf.Ticker(symbol)
    recs = _records(t.recommendations)
    try:
        tg = t.analyst_price_targets or {}
    except Exception:
        tg = {}
    acts = []
    try:
        ud = t.upgrades_downgrades
        if ud is not None and not ud.empty:
            for when, r in ud.head(40).iterrows():
                acts.append({"date": when.date() if hasattr(when, "date") else when, "firm": r.get("Firm", ""),
                             "to": r.get("ToGrade", ""), "from": r.get("FromGrade", ""), "action": r.get("Action", ""),
                             "pt": _num(r.get("currentPriceTarget")), "pt_prev": _num(r.get("priorPriceTarget"))})
    except Exception:
        pass
    return {"recs": recs, "targets": {k: _num(v) for k, v in tg.items()}, "actions": acts}


def fetch_daily(symbol: str) -> tuple[list[date], list[float]]:
    """About two years of daily closes (enough for a year of 60-day realised vol)."""
    import yfinance as yf

    h = yf.Ticker(symbol).history(period="2y", interval="1d", auto_adjust=True).dropna(subset=["Close"])
    return [d.date() for d in h.index], [float(c) for c in h["Close"]]


def today() -> date:
    return datetime.now().date()
