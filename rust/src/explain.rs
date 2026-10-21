//! OMON card explanations for beginners, shown only on demand (hover a card label, or `?` then ←→).
//! One table: card key -> (what it means, that number worked out for one leg, per contract).
//! Each worked line says where its number came from: a live quote, the last trade (no quote), the
//! other leg's IV (put-call parity), Yahoo's IV, or "— why" when there is nothing to work out.
use crate::model::num;
use crate::ui_opt::Card;

/// Shares per listed equity option contract.
pub const MULT: f64 = 100.0;

/// What one leg's worked line needs.
pub struct Ex<'a> {
    pub sym: &'a str,
    pub strike: f64,
    pub spot: f64,
    /// Years to expiry.
    pub t: f64,
    /// Expiry as the card shows it ("20 Nov").
    pub expiry: &'a str,
    pub call: bool,
    pub c: &'a Card,
}

type Worked = fn(&Ex) -> String;

/// key -> (plain-English meaning, worked line for one leg; "\n" starts another line).
/// Every line fits [`MAX_LINE`] with its "CALL  " lead, so a box never wraps in an 80-column window.
pub static TABLE: [(&str, &str, Worked); 14] = [
    ("mid", "price per share: mid of bid/ask, or last trade if no quote", |e| {
        let c = e.c;
        match (c.mid, c.mid_last) {
            _ if !c.listed => none("no contract at this strike"),
            (Some(m), true) => format!("no quote: last trade {} = {} per contract", usd(m, 2), usd(m * MULT, 0)),
            (Some(m), false) => format!("{} a share = {} per contract", usd(m, 2), usd(m * MULT, 0)),
            (None, _) => none("no quote and no trade"),
        }
    }),
    ("spread", "gap between the buy price (ask) and sell price (bid)", |e| match e.c.spread {
        Some(s) => format!("buy then sell at once → {} per contract", signed(-s * MULT)),
        None => no_spread(e.c),
    }),
    ("spread_vol", "the bid/ask gap in IV points; under 1 is tight", |e| match (e.c.spread_vol, e.c.spread) {
        (Some(v), _) => format!("bid and ask are {v:.1} IV points apart"),
        (None, None) => no_spread(e.c),
        (None, Some(_)) => none("no IV to measure the gap with"),
    }),
    ("iv", "the yearly move this price implies for the stock", |e| {
        let c = e.c;
        let Some(iv) = c.iv else {
            return match c.yahoo_iv {
                _ if !c.listed => none("no contract at this strike"),
                Some(y) => none(&format!("none of ours; the greeks use Yahoo's {:.1}%", y * 100.0)),
                None => none("no price to solve an IV from"),
            };
        };
        let sd = e.spot * iv * e.t.sqrt();
        let mut s = format!("{:.1}% a year ≈ {} ±{} by {} (1 s.d.)", iv * 100.0, e.sym, usd(sd, 2), e.expiry);
        if c.parity {
            s += &format!("\n↳ from the {} {}: the more reliable quote", crate::ui_opt::strike(e.strike), side(!e.call));
            if let (Some(b), Some(a)) = c.iv_ba {
                s += &format!("\n↳ own bid/ask IV: {:.1}–{:.1}", b * 100.0, a * 100.0);
            }
        }
        if c.from_last {
            s += "\n↳ solved from the last trade (no live quote)";
        }
        s
    }),
    ("iv_ba", "the IV you sell at (bid) and buy at (ask)", |e| {
        let c = e.c;
        if !c.listed {
            return none("no contract at this strike");
        }
        if c.bid.is_none() && c.ask.is_none() {
            return none("no bid or ask");
        }
        let one = |what: &str, verb: &str, px: Option<f64>, iv: Option<f64>| match (px, iv) {
            (None, _) => format!("no {what}"),
            (Some(_), None) => format!("{what} under intrinsic, no IV"),
            (Some(_), Some(v)) => format!("{verb} at {what} {:.1}% IV", v * 100.0),
        };
        format!("{}; {}", one("bid", "sell", c.bid, c.iv_ba.0), one("ask", "buy", c.ask, c.iv_ba.1))
    }),
    ("delta", "how much the option moves when the stock moves $1", |e| {
        greek(e, |g| format!("{} +$1 → this option {} ({} per contract)", e.sym, signed2(g.delta), signed(g.delta * MULT)))
    }),
    ("gamma", "how much Δ changes when the stock moves $1", |e| {
        greek(e, |g| format!("{} +$1 → Δ {} ({} shares per contract)", e.sym, crate::model::sgn(g.gamma, 4), crate::model::sgn(g.gamma * MULT, 2)))
    }),
    ("theta", "what one day of waiting costs, all else equal", |e| {
        greek(e, |g| format!("one day passes → {} per contract", signed(g.theta * MULT)))
    }),
    ("vega", "what a 1-point rise in IV is worth", |e| greek(e, |g| format!("IV +1 pt → {} per contract", signed(g.vega * MULT)))),
    ("rho", "what a 1-point rise in interest rates is worth", |e| {
        greek(e, |g| format!("rates +1 pt → {} per contract", signed(g.rho * MULT)))
    }),
    ("oi", "contracts still open from earlier days", |e| match e.c.oi {
        _ if !e.c.listed => none("no contract at this strike"),
        Some(0.0) => "none open".into(),
        Some(n) => format!("{} contracts open", num(n, 0, true)),
        None => none("not reported now (Yahoo zeroes it off-hours)"),
    }),
    ("vol", "contracts traded today", |e| match e.c.vol {
        _ if !e.c.listed => none("no contract at this strike"),
        Some(0.0) | None => "none traded today".into(),
        Some(n) => format!("{} contracts traded today", num(n, 0, true)),
    }),
    ("be", "where the stock must end at expiry for a buyer to profit", |e| match e.c.be {
        Some(be) => {
            let at = if e.c.mid_last { "\n↳ buying at the last trade" } else { "" };
            format!("{} must end {} {} for a profit{at}", e.sym, if e.call { "above" } else { "below" }, usd(be, 2))
        }
        None => none("no price to work it out from"),
    }),
    ("lot", "what one contract (100 shares' worth) costs", |e| match e.c.lot {
        Some(l) => format!("{} for one contract{}", usd(l, 0), if e.c.mid_last { " at the last trade" } else { "" }),
        None => none("no price to work it out from"),
    }),
];

/// Longest line in a box, counting the 6-cell "CALL  " lead: fits an 80-column window unwrapped.
pub const MAX_LINE: usize = 60;
/// The "CALL  " / "PUT   " lead before each worked line.
pub const LEAD: usize = 6;

pub fn meaning(key: &str) -> Option<&'static str> {
    TABLE.iter().find(|r| r.0 == key).map(|r| r.1)
}

/// The worked line(s) for one leg; None only when the key has no entry.
pub fn worked(key: &str, e: &Ex) -> Option<String> {
    TABLE.iter().find(|r| r.0 == key).map(|r| (r.2)(e))
}

/// A line with nothing to work out: "— why".
fn none(why: &str) -> String {
    format!("— {why}")
}

fn side(call: bool) -> &'static str {
    if call { "call" } else { "put" }
}

/// Why there is no spread: which side of the quote is missing.
fn no_spread(c: &Card) -> String {
    none(match (c.listed, c.bid, c.ask) {
        (false, ..) => "no contract at this strike",
        (_, None, None) => "no bid or ask",
        (_, None, Some(_)) => "no bid, only an ask",
        (_, Some(_), None) => "no ask, only a bid",
        (_, Some(_), Some(_)) => "bid above ask: a bad quote",
    })
}

/// A greek's line, tagged with where its IV came from when that is not this leg's own quote.
fn greek(e: &Ex, f: impl Fn(crate::options::Greeks) -> String) -> String {
    let c = e.c;
    let Some(g) = c.g else {
        return none(if c.listed { "no IV, so no greeks" } else { "no contract at this strike" });
    };
    let src = if c.iv.is_none() {
        "\n↳ using Yahoo's IV".to_string()
    } else if c.parity {
        format!("\n↳ at the {}'s IV{}", side(!e.call), if c.from_last { " (its last trade)" } else { "" })
    } else if c.from_last {
        "\n↳ IV from the last trade".to_string()
    } else {
        String::new()
    };
    f(g) + &src
}

/// $ amount with a sign: cents under $10 so small numbers don't round to nothing.
fn signed(v: f64) -> String {
    let dp = if v.abs() >= 10.0 { 0 } else { 2 };
    sign_of(v, dp) + &usd(v.abs(), dp)
}

/// Per-share $ change with a sign, always cents.
fn signed2(v: f64) -> String {
    sign_of(v, 2) + &usd(v.abs(), 2)
}

/// "+", "−", or nothing when `v` rounds to zero at `dp` decimals (never "+$0.00" / "−$0").
fn sign_of(v: f64, dp: usize) -> String {
    if format!("{:.dp$}", v.abs()).bytes().all(|b| b == b'0' || b == b'.') {
        String::new()
    } else if v < 0.0 {
        "−".into()
    } else {
        "+".into()
    }
}

fn usd(v: f64, dp: usize) -> String {
    format!("${}", num(v, dp, true))
}

/// Greedy word wrap to `w` cells (chars); a word longer than `w` is cut.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let mut out = vec![];
    for para in s.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let n = line.chars().count();
            if n > 0 && n + 1 + word.chars().count() > w {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        out.push(line.chars().take(w.max(1)).collect());
    }
    out
}

// ================================================================ every other screen

/// Label exactly as a screen shows it -> one plain-English line (≤ MAX_LINE). States what the code
/// computes; a screen adds the selected row's worked numbers with [`set_worked`] while drawing.
pub static GLOSSARY: &[(&str, &str)] = &[
    // options, shared
    ("ATM IV", "IV of the strike nearest the stock price, this expiry"),
    ("ATM", "IV at the money (50Δ) for this expiry"),
    ("RR", "25Δ call IV − 25Δ put IV; below 0 = puts dearer"),
    ("RR25", "25Δ call IV − 25Δ put IV; below 0 = puts dearer"),
    ("FLY25", "avg of the 25Δ call and put IV, minus ATM IV"),
    ("IV30", "ATM IV for a constant 30 days, blended across expiries"),
    ("loaded", "expiry chains fetched so far, of those shown"),
    ("Δ axis", "columns are deltas: 25Δp = the put with Δ −0.25"),
    ("m axis", "columns are strikes as % from the stock price"),
    ("10Δp", "IV of the put with delta −0.10"),
    ("15Δp", "IV of the put with delta −0.15"),
    ("20Δp", "IV of the put with delta −0.20"),
    ("25Δp", "IV of the put with delta −0.25"),
    ("30Δp", "IV of the put with delta −0.30"),
    ("40Δp", "IV of the put with delta −0.40"),
    ("40Δc", "IV of the call with delta +0.40"),
    ("30Δc", "IV of the call with delta +0.30"),
    ("25Δc", "IV of the call with delta +0.25"),
    ("20Δc", "IV of the call with delta +0.20"),
    ("15Δc", "IV of the call with delta +0.15"),
    ("10Δc", "IV of the call with delta +0.10"),
    // HIVG
    ("RV20", "how much the stock really moved: 20-day, yearly %"),
    ("RV60", "how much the stock really moved: 60-day, yearly %"),
    ("IV−RV", "IV30 minus RV20 in vol points; above 0 = options rich"),
    ("RV20 pctl 1y", "where today's RV20 ranks in the past year, 0–100"),
    ("IV hist", "days of IV history recorded so far"),
    // FWD
    ("FWD", "forward the options imply (F*), see F*"),
    ("F*", "median over strikes of K + (C − P)·e^(rT)"),
    ("S impl", "spot the options imply: F*·e^(−(r−q)T)"),
    ("vs carry", "F* vs S·e^((r−q)T) from rates and dividends, in bp"),
    ("breaks", "strikes whose bid/ask can't reach F*: parity breaks"),
    ("American", "early exercise allowed, so parity is approximate"),
    ("F−F* bp", "this strike's K + (C − P)·e^(rT) minus F*, in bp"),
    ("edge", "how far the quotes miss F*, $ per share, discounted"),
    ("q impl", "yield the options imply: r − ln(F*/S)/T"),
    ("C mid", "call mid price at this strike"),
    ("P mid", "put mid price at this strike"),
    // OSA
    ("Δ", "the position moves like this many shares"),
    ("$Δ", "stock exposure in $: Δ shares × stock price"),
    ("Γ", "shares Δ changes by when the stock moves $1"),
    ("vega", "P&L if IV rises 1 point"),
    ("θ", "P&L from one day passing"),
    ("cost", "what the position is worth now at mid"),
    ("vol =", "IV unchanged"),
    // EM
    ("EARNINGS", "next earnings date (Yahoo)"),
    ("IMPLIED", "(call + put) ÷ stock: the move priced by expiry"),
    ("event-only", "the move priced for earnings day alone"),
    ("avg |move|", "average size of the last 8 earnings-day moves"),
    ("realised/implied", "past moves ÷ priced moves; under 1 = priced rich"),
    // ETF
    ("NAV", "value of the fund's holdings per share (published)"),
    ("DISC PREM", "price vs NAV: left = discount, right = premium"),
    ("bp", "basis points: 1bp = 0.01%"),
    ("AUM", "money in the fund"),
    // ADR
    ("×", "home shares per ADR"),
    ("ADR $", "the ADR's price in US$"),
    ("PARITY $", "home price × ratio × FX: what the ADR should cost"),
    ("PREM bp", "(ADR ÷ parity − 1) × 10,000"),
    ("home", "age of the home market's last price"),
    // FVD
    ("BASIS", "future − cash index"),
    ("FAIR", "basis from carry: S·e^((r−q)T) − S"),
    ("RICH/CHEAP pt", "basis − fair basis, in index points"),
    ("IMPL r", "rate the future implies: ln(F/S)/T + q"),
    ("vs bill", "implied rate − T-bill rate"),
    ("DTE", "days to expiry"),
    ("bill", "3-month T-bill rate, continuous"),
    // WIRP, GC
    ("EFFR", "the overnight rate banks actually paid (NY Fed)"),
    ("target", "the Fed's target range for overnight rates"),
    ("NEXT FOMC", "the next Fed rate decision"),
    ("implied after", "rate the futures price in after the meeting"),
    ("par curve", "yield a bond priced at par pays, by maturity"),
    // EQS, MOST, dashboard
    ("P/E", "price ÷ last 12 months' earnings per share"),
    ("MKT CAP", "price × shares outstanding"),
    ("$VOL", "dollars traded today: price × volume"),
    ("52W RANGE", "where the price sits in its 1-year low–high"),
    ("CHG", "change since the previous close"),
    ("ACTIVE", "most dollars traded today"),
    ("GAINERS", "biggest rises since the previous close"),
    ("LOSERS", "biggest falls since the previous close"),
    ("1M", "1 month: a sparkline in lists, a range on the chart"),
    // DES, FA, EE, ANR
    ("P/E ttm", "price ÷ last 12 months' earnings per share"),
    ("P/E fwd", "price ÷ next 12 months' expected earnings per share"),
    ("PEG", "P/E ÷ expected yearly earnings growth (%)"),
    ("EV/EBITDA", "firm value ÷ profit before interest, tax, depreciation"),
    ("P/S", "price ÷ sales per share"),
    ("Gross margin", "share of revenue left after the cost of goods"),
    ("Op margin", "share of revenue left after running costs"),
    ("Net margin", "share of revenue left as profit"),
    ("ROE", "yearly profit ÷ shareholders' equity"),
    ("Rev growth", "revenue vs a year earlier"),
    ("Net cash", "cash − debt"),
    ("Debt/Equity", "debt ÷ shareholders' equity"),
    ("Current ratio", "short-term assets ÷ short-term debts"),
    ("Float", "shares free to trade"),
    ("Shares out", "all shares issued"),
    ("Avg volume", "shares traded on an average day"),
    ("YoY", "vs the same period a year earlier"),
    ("Net debt", "debt − cash"),
    ("EPS est", "analysts' expected earnings per share"),
    ("beats", "quarters EPS beat the estimate, of the last 4"),
    ("90d revision", "change in the estimate over 90 days"),
    ("score", "average rating: 1 strong buy … 5 strong sell"),
    ("PT mean", "average analyst target price"),
    ("RATINGS", "analysts' buy/hold/sell counts, now and 1–3 months ago"),
    ("LAST", "latest trade price"),
];

/// Labels that mean something else on one screen (scope = the screen's function name). They win over
/// [`GLOSSARY`] there; plain words that would match news text live here, not in the global table.
pub static SCOPED: &[(&str, &str, &str)] = &[
    ("OMON", "Δ", "option delta: price change per $1 in the stock"),
    ("OMON", "IV", "implied vol: the yearly move the mid price implies"),
    ("OMON", "BID", "best price a buyer offers, per share"),
    ("OMON", "ASK", "best price a seller asks, per share"),
    ("OMON", "OI", "open interest: contracts still open"),
    ("OMON", "VOL", "contracts traded today"),
    ("SKEW", "min", "the lowest IV on this smile"),
    ("SKEW", "TERM", "ATM IV by expiry: the term structure"),
    ("SKEW", "Δ", "option delta: price change per $1 in the stock"),
    ("CONE", "IV", "ATM implied vol of this expiry, yearly %"),
    ("CONE", "IVᴱ", "ATM IV of an expiry past earnings: includes the event"),
    ("CONE", "IV exE", "IVᴱ with the earnings day's variance (EM) taken out"),
    ("CONE", "RV max", "highest realised vol of any past window this long"),
    ("CONE", "RV 75%", "3 in 4 past windows this long realised at most this"),
    ("CONE", "RV med", "median realised vol of past windows this long"),
    ("CONE", "RV 25%", "1 in 4 past windows this long realised at most this"),
    ("CONE", "RV min", "lowest realised vol of any past window this long"),
    ("CONE", "RV now", "realised vol of the latest window this long"),
    ("CONE", "IV pct", "share of past windows that realised at most the IV"),
    ("CONE", "IV−med", "IV minus the median realised vol, in vol points"),
    ("CONE", "window", "trading days per window: days to expiry × 252/365"),
    ("CONE", "min–max", "range of realised vol over 2 years at each horizon"),
    ("CONE", "25–75%", "middle half of past realised vols at each horizon"),
    ("CONE", "median", "median realised vol at each horizon"),
    ("CONE", "×", "realised vol of the latest window (RV now)"),
    ("CONE", "hist", "daily closes behind the cone (Yahoo, up to 2 years)"),
    ("CONE", "clipped", "a marker past the chart's range; the card has its number"),
    ("PNL", "P&L", "what the position made: qty × 100 × change in mark"),
    ("PNL", "Δ delta", "P&L from the stock moving: Δ × ΔS"),
    ("PNL", "Γ gamma", "extra P&L from Δ changing as it moved: ½ × Γ × ΔS²"),
    ("PNL", "Θ theta", "P&L from time passing: Θ × days"),
    ("PNL", "ν vega", "P&L from IV changing: ν × ΔIV (points)"),
    ("PNL", "ε resid", "P&L the four greeks don't explain: P&L − their sum"),
    ("PNL", "net", "the day's P&L: the parts added up"),
    ("PNL", "Δ", "the position moves like this many shares (at the start)"),
    ("PNL", "Γ", "shares Δ grows by per $1 up (at the start)"),
    ("PNL", "Θ", "$ the position loses per day passing (at the start)"),
    ("PNL", "ν", "$ the position makes per IV point up (at the start)"),
    ("PNL", "ε", "vanna, volga, rates, quotes moving in the spread"),
    ("PNL", "S", "the stock: start snapshot → end, and the move ΔS"),
    ("PNL", "IV", "the option's own IV: start → end, and ΔIV in points"),
    ("PNL", "mark", "option mid per share (last trade if no quote)"),
    ("PNL", "days", "calendar days between the two snapshots"),
    ("PNL", "live", "the last snapshot against live marks now"),
    ("PNL", "snap", "the latest daily snapshot (desk record, 16:20 ET)"),
    ("PNL", "SAMPLE", "made-up book: add yours with PNL ADD"),
    ("PNL", "BOOK", "legs saved in config.toml ([[book]])"),
    ("PNL", "moomoo", "legs read from your moomoo account (OpenD); orange numbers"),
    ("PNL", "offline", "OpenD isn't running: start it, then PNL SYNC"),
    ("PNL", "skipped", "moomoo positions not in the book, and why"),
    ("PNL", "Σ", "P&L over the closed days shown"),
    ("PNL", "leg", "one contract or share line in the book"),
    ("PNL", "intraday", "ends on a snapshot taken before today's close"),
];

fn sep_char(c: char) -> bool {
    // whitespace, box drawing and block elements (frames, bars, plot pixels), plot markers
    c.is_whitespace() || ('\u{2500}'..='\u{259F}').contains(&c) || "●◆•·▸‹›".contains(c)
}

type ByFirst = std::collections::HashMap<char, Vec<(&'static str, &'static str, usize)>>;

/// The labels a screen can explain, indexed by first char, longest first, the screen's own first.
fn table(scope: &str) -> &'static ByFirst {
    static BY_SCOPE: std::sync::OnceLock<std::collections::HashMap<&'static str, ByFirst>> = std::sync::OnceLock::new();
    let all = BY_SCOPE.get_or_init(|| {
        let mut scopes: Vec<&'static str> = SCOPED.iter().map(|s| s.0).collect();
        scopes.push("");
        let mut out = std::collections::HashMap::new();
        for sc in scopes {
            let mut m: ByFirst = Default::default();
            let own = SCOPED.iter().filter(|s| s.0 == sc).map(|s| (s.1, s.2));
            let global = GLOSSARY.iter().filter(|g| !SCOPED.iter().any(|s| s.0 == sc && s.1 == g.0)).copied();
            for (lab, def) in own.chain(global) {
                let n = lab.chars().count();
                m.entry(lab.chars().next().unwrap()).or_default().push((lab, def, n));
            }
            for v in m.values_mut() {
                v.sort_by_key(|x| std::cmp::Reverse(x.2)); // longest first: "RV20 pctl 1y" before "RV20"
            }
            out.insert(sc, m);
        }
        out
    });
    all.get(scope).unwrap_or(&all[""])
}

/// A label's definition on a screen (`scope` = its function name, "" = dashboard).
#[cfg(test)]
pub fn define(scope: &str, label: &str) -> Option<&'static str> {
    let first = label.chars().next()?;
    table(scope).get(&first)?.iter().find(|x| x.0 == label).map(|x| x.1)
}

#[cfg(test)]
pub fn glossary(label: &str) -> Option<&'static str> {
    define("", label)
}

/// Glossary labels standing alone in `text` (a separator or edge either side), longest first, no
/// overlaps: (char offset, char len, label, definition).
pub fn tokens_in(text: &str, scope: &str) -> Vec<(usize, usize, &'static str, &'static str)> {
    let by_first = table(scope);
    let sep = |c: Option<char>| c.is_none_or(sep_char);
    // one pass: a label can only start right after a separator
    let mut out = vec![];
    let (mut ci, mut prev_sep) = (0usize, true);
    let mut it = text.char_indices();
    'chars: while let Some((bi, c)) = it.next() {
        if prev_sep && let Some(cands) = by_first.get(&c) {
            for &(lab, def, n) in cands {
                if text[bi..].starts_with(lab) && sep(text[bi + lab.len()..].chars().next()) {
                    out.push((ci, n, lab, def));
                    for _ in 1..n {
                        it.next();
                    }
                    ci += n;
                    prev_sep = false;
                    continue 'chars;
                }
            }
        }
        prev_sep = sep(Some(c));
        ci += 1;
    }
    out
}

#[cfg(test)]
pub fn tokens(text: &str) -> Vec<(usize, usize, &'static str)> {
    tokens_in(text, "").into_iter().map(|t| (t.0, t.1, t.2)).collect()
}

// ---- targets: found in the last drawn frame, only when asked (pointer moved, `?`, a box open).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

#[derive(Default)]
struct Scan {
    frame: u64,
    labels: Vec<(&'static str, &'static str, Rect)>,
    /// rows showing a selection (cursor background or ▸): a box never covers them
    selected: Vec<u16>,
}

thread_local! {
    static FRAME: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static SCAN: std::cell::RefCell<Scan> = std::cell::RefCell::new(Scan::default());
}

/// Read the labels and selected rows off the drawn buffer.
pub fn scan(buf: &Buffer, area: Rect, scope: &str) {
    let mut labels = vec![];
    let mut selected = vec![];
    let (mut text, mut xs) = (String::new(), Vec::<u16>::new());
    for y in area.top()..area.bottom() {
        text.clear();
        xs.clear();
        let mut sel = false;
        for x in area.left()..area.right() {
            let c = &buf[(x, y)];
            let s = c.symbol();
            sel |= is_selection(c);
            for ch in s.chars() {
                text.push(ch);
                xs.push(x);
            }
        }
        if sel {
            selected.push(y);
        }
        for (ci, n, lab, def) in tokens_in(&text, scope) {
            let (x0, x1) = (xs[ci], xs[ci + n - 1]);
            labels.push((lab, def, Rect::new(x0, y, x1 - x0 + 1, 1)));
        }
    }
    let frame = FRAME.with(|f| f.get());
    SCAN.with(|s| *s.borrow_mut() = Scan { frame, labels, selected });
}

fn is_selection(c: &ratatui::buffer::Cell) -> bool {
    c.bg == crate::theme::SELECT_BG || c.symbol() == "▸"
}

/// Rows of `area` drawn so far that show a selection.
pub fn selected_in(buf: &Buffer, area: Rect) -> Vec<u16> {
    (area.top()..area.bottom()).filter(|&y| (area.left()..area.right()).any(|x| is_selection(&buf[(x, y)]))).collect()
}

/// The scan is of the frame on screen now.
pub fn fresh() -> bool {
    SCAN.with(|s| s.borrow().frame) == FRAME.with(|f| f.get())
}

/// Labels of the last scan, top to bottom, left to right.
pub fn labels() -> Vec<(&'static str, &'static str, Rect)> {
    SCAN.with(|s| s.borrow().labels.clone())
}

pub fn label_at(x: u16, y: u16) -> Option<(&'static str, Rect)> {
    SCAN.with(|s| s.borrow().labels.iter().find(|l| l.2.contains((x, y).into())).map(|l| (l.0, l.2)))
}

pub fn selected_rows() -> Vec<u16> {
    SCAN.with(|s| s.borrow().selected.clone())
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    Below,
    Above,
    Left,
}

/// Where a w×h box goes so it covers neither its target nor any `keep` row: on the preferred side,
/// sliding away from the target past kept rows, else the other side, else the preferred side as is.
pub fn place(area: Rect, at: Rect, w: u16, h: u16, keep: &[u16], prefer: Side) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    let clear = |y: u16| !keep.iter().any(|&k| k >= y && k < y + h);
    let x_under = at.x.min(area.right().saturating_sub(w)).max(area.x);
    let below = (at.bottom()..=area.bottom().saturating_sub(h)).find(|&y| clear(y));
    let above = (area.y..=at.y.saturating_sub(h)).rev().find(|&y| y + h <= at.y && clear(y));
    let left = || {
        let x = at.x.checked_sub(w + 1).filter(|x| *x >= area.x)?;
        let top = at.y.min(area.bottom().saturating_sub(h)).max(area.y);
        let y = (top..=area.bottom().saturating_sub(h)).chain((area.y..top).rev()).find(|&y| clear(y))?;
        Some(Rect::new(x, y, w, h))
    };
    let vert = |y: Option<u16>| y.map(|y| Rect::new(x_under, y, w, h));
    let r = match prefer {
        Side::Below => vert(below).or(vert(above)),
        Side::Above => vert(above).or(vert(below)),
        Side::Left => left().or(vert(below)).or(vert(above)),
    };
    r.unwrap_or_else(|| {
        let y = if at.bottom() + h <= area.bottom() { at.bottom() } else { at.y.saturating_sub(h).max(area.y) };
        Rect::new(x_under, y, w, h)
    })
    .intersection(area)
}

thread_local! {
    /// A box is open this frame: screens fill in worked lines only then.
    static ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static WORKED: std::cell::RefCell<Vec<(&'static str, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub fn begin_frame(active: bool) {
    FRAME.with(|f| f.set(f.get() + 1));
    ACTIVE.with(|a| a.set(active));
    WORKED.with(|w| w.borrow_mut().clear());
}

pub fn active() -> bool {
    ACTIVE.with(|a| a.get())
}

/// A screen's worked line for `label` (the selected row's numbers), when a box is open.
/// `None` = the numbers don't add up as shown: the box shows only the definition.
pub fn set_worked(label: &'static str, line: impl FnOnce() -> Option<String>) {
    if active()
        && let Some(l) = line()
    {
        WORKED.with(|w| w.borrow_mut().push((label, l)));
    }
}

pub fn worked_for(label: &str) -> Option<String> {
    WORKED.with(|w| w.borrow().iter().rev().find(|x| x.0 == label).map(|x| x.1.clone()))
}

// ---- worked lines. The result is the exact string the screen shows; each input is written in the
// screen's style (sign, separators, %) with just enough extra decimals that the line adds up exactly.

/// A number as a screen shows it: "+1,542", "−6.5", "40%", "$763.25", "±7.9%", "+1.2k", "-15".
/// (value, size of one unit in its last place)
pub fn shown(s: &str) -> Option<(f64, f64)> {
    let mut neg = false;
    let mut body = String::new();
    let mut mult = 1.0;
    let mut started = false;
    for c in s.chars() {
        match c {
            '0'..='9' | '.' => {
                started = true;
                body.push(c)
            }
            ',' if started => {}
            '-' | '−' if !started => neg = true,
            'k' if started => {
                mult = 1e3;
                break;
            }
            'M' if started => {
                mult = 1e6;
                break;
            }
            _ if started => break,
            _ => {}
        }
    }
    let v: f64 = body.parse().ok()?;
    let dp = body.split_once('.').map_or(0, |x| x.1.len());
    Some((if neg { -v } else { v } * mult, 10f64.powi(-(dp as i32)) * mult))
}

/// `from_inputs` rounds to the shown result at the result's precision.
pub fn adds_up(from_inputs: f64, result: &str) -> bool {
    shown(result).is_some_and(|(v, unit)| (from_inputs - v).abs() <= unit / 2.0 + 1e-9 * v.abs().max(1.0))
}

/// How an input is written on its screen.
#[derive(Clone, Copy)]
pub enum Style {
    /// 37.5
    Plain,
    /// +40.96 / −1.2 (unicode minus)
    Signed,
    /// 39.4%
    Pct,
    /// 1,234.56
    Price,
}

fn style(v: f64, dp: usize, s: Style) -> String {
    match s {
        Style::Plain => format!("{v:.dp$}").replace('-', "−"),
        Style::Signed => crate::model::signed(v, dp).replace('-', "−"),
        Style::Pct => format!("{v:.dp$}%").replace('-', "−"),
        Style::Price => format!("{}{}", if v < 0.0 { "−" } else { "" }, num(v.abs(), dp, true)),
    }
}

/// The inputs written with the fewest extra decimals (0..=4 beyond each one's screen decimals) for
/// `calc` on the written values to give `result` exactly; `None` when no choice does (the result was
/// not worked from these inputs), so a line never shows a false "=". Inputs of one kind (same group number:
/// call and put IV, price and fair value) always share their decimals; groups vary independently.
fn finer<const N: usize>(inputs: [(f64, usize, Style, usize); N], calc: impl Fn([f64; N]) -> f64, result: &str) -> Option<[String; N]> {
    const MAX: usize = 4;
    let groups = inputs.iter().map(|x| x.3 + 1).max().unwrap_or(1);
    let write = |extra: &[usize]| inputs.map(|(v, dp, s, g)| style(v, dp + extra[g], s));
    let mut best: Option<(usize, Vec<usize>)> = None;
    for code in 0..(MAX + 1).pow(groups as u32) {
        let extra: Vec<usize> = (0..groups).map(|i| code / (MAX + 1).pow(i as u32) % (MAX + 1)).collect();
        let total: usize = extra.iter().sum();
        if best.as_ref().is_some_and(|b| b.0 <= total) {
            continue;
        }
        if adds_up(calc(write(&extra).map(|s| shown(&s).map_or(f64::NAN, |x| x.0))), result) {
            best = Some((total, extra));
        }
    }
    best.map(|b| write(&b.1))
}

/// An input written in a screen's style.
pub fn styled(v: f64, dp: usize, s: Style) -> String {
    style(v, dp, s)
}

/// [`finer`] for several results that share inputs (ΔS feeds both Δ·ΔS and ½·Γ·ΔS²): the inputs
/// written with the fewest extra decimals (0..=4 per group) for every check to add up; a "·" result
/// (nothing there) adds up only to an exact 0. `None` when no choice makes them all add up.
pub fn fit(inputs: &[(f64, usize, Style, usize)], checks: &[(&dyn Fn(&[f64]) -> f64, &str)]) -> Option<Vec<String>> {
    const MAX: usize = 4;
    let groups = inputs.iter().map(|x| x.3 + 1).max().unwrap_or(1);
    let write = |extra: &[usize]| -> Vec<String> { inputs.iter().map(|&(v, dp, s, g)| style(v, dp + extra[g], s)).collect() };
    let mut best: Option<(usize, Vec<usize>)> = None;
    for code in 0..(MAX + 1).pow(groups as u32) {
        let extra: Vec<usize> = (0..groups).map(|i| code / (MAX + 1).pow(i as u32) % (MAX + 1)).collect();
        let total: usize = extra.iter().sum();
        if best.as_ref().is_some_and(|b| b.0 <= total) {
            continue;
        }
        let vals: Vec<f64> = write(&extra).iter().map(|s| shown(s).map_or(f64::NAN, |x| x.0)).collect();
        if checks.iter().all(|(calc, result)| if *result == "·" { calc(&vals) == 0.0 } else { adds_up(calc(&vals), result) }) {
            best = Some((total, extra));
        }
    }
    best.map(|b| write(&b.1))
}

/// RR from 25Δ IVs in percent: "call 37.47 − put 43.94 = −6.5".
pub fn rr_line(c: f64, p: f64, dp: usize, result: &str) -> Option<String> {
    let [c, p] = finer([(c, dp, Style::Plain, 0), (p, dp, Style::Plain, 0)], |[c, p]| c - p, result)?;
    Some(format!("call {c} − put {p} = {result}"))
}

/// FLY from 25Δ IVs and ATM in percent: "(37.5 + 43.9)/2 − 39.4 = +1.3".
pub fn fly_line(c: f64, p: f64, atm: f64, dp: usize, atm_dp: usize, result: &str) -> Option<String> {
    let [c, p, a] = finer([(c, dp, Style::Plain, 0), (p, dp, Style::Plain, 0), (atm, atm_dp, Style::Plain, 1)], |[c, p, a]| (c + p) / 2.0 - a, result)?;
    Some(format!("({c} + {p})/2 − {a} = {result}"))
}

/// One strike's forward: "215 + (5.38 − 6.50)·1.0033 = 213.88".
pub fn fwd_line(k: &str, cm: f64, pm: f64, growth: f64, result: &str) -> Option<String> {
    let kv = shown(k).map_or(f64::NAN, |x| x.0);
    let [cm, pm, g] = finer([(cm, 2, Style::Price, 0), (pm, 2, Style::Price, 0), (growth, 4, Style::Plain, 1)], |[c, p, g]| kv + (c - p) * g, result)?;
    Some(format!("{k} + ({cm} − {pm})·{g} = {result}"))
}

/// "+14.07 sh × 216.98 = +3,052".
pub fn dollar_delta_line(delta: f64, spot: f64, result: &str) -> Option<String> {
    let [d, s] = finer([(delta, 0, Style::Signed, 0), (spot, 2, Style::Price, 1)], |[d, s]| d * s, result)?;
    Some(format!("{d} sh × {s} = {result}"))
}

/// "straddle 20.25 ÷ 217.02 = ±9.3%".
pub fn straddle_line(straddle: f64, spot: f64, result: &str) -> Option<String> {
    let [st, s] = finer([(straddle, 2, Style::Price, 0), (spot, 2, Style::Price, 0)], |[st, s]| st / s * 100.0, result)?;
    Some(format!("straddle {st} ÷ {s} = {result}"))
}

/// IV30 and RV20 in percent: "IV30 39.4% − RV20 23.6% = +16".
pub fn iv_rv_line(iv: f64, rv: f64, result: &str) -> Option<String> {
    let [i, r] = finer([(iv, 0, Style::Pct, 0), (rv, 0, Style::Pct, 0)], |[i, r]| i - r, result)?;
    Some(format!("IV30 {i} − RV20 {r} = {result}"))
}

/// Price vs a fair value in bp: "SPY 763.25 ÷ NAV 763.37 − 1 = −1.6bp".
pub fn prem_line(name: &str, px: f64, fair_name: &str, fair: f64, result: &str) -> Option<String> {
    let [p, f] = finer([(px, 2, Style::Price, 0), (fair, 2, Style::Price, 0)], |[p, f]| (p / f - 1.0) * 1e4, result)?;
    Some(format!("{name} {p} ÷ {fair_name} {f} − 1 = {result}bp"))
}

/// Future vs fair: "basis +44.26 − fair +41.71 = +2.55 pt".
pub fn rich_line(basis: f64, fair: f64, result: &str) -> Option<String> {
    let [b, f] = finer([(basis, 2, Style::Signed, 0), (fair, 2, Style::Signed, 0)], |[b, f]| b - f, result)?;
    Some(format!("basis {b} − fair {f} = {result} pt"))
}

/// CONE IV percentile: "278 of 480 windows ≤ IV: 278 ÷ 480 = 58%".
pub fn share_line(k: usize, n: usize, result: &str) -> Option<String> {
    (n > 0 && adds_up(k as f64 / n as f64 * 100.0, result)).then(|| format!("{k} of {n} windows ≤ IV: {k} ÷ {n} = {result}"))
}

/// Two vols in percent: "IV 39.7 − RV med 37.8 = +1.9".
pub fn diff_line(a_name: &str, a: f64, b_name: &str, b: f64, result: &str) -> Option<String> {
    let [a, b] = finer([(a, 1, Style::Plain, 0), (b, 1, Style::Plain, 0)], |[a, b]| a - b, result)?;
    Some(format!("{a_name} {a} − {b_name} {b} = {result}"))
}

/// IV less the earnings day, in percent: "√(39.7² − 9.0² × 365/30) = 24.2" (event sd, days to expiry).
pub fn ex_event_line(iv: f64, sd: f64, days: f64, result: &str) -> Option<String> {
    let [i, s, d] = finer(
        [(iv, 1, Style::Plain, 0), (sd, 1, Style::Plain, 1), (days, 0, Style::Plain, 2)],
        |[i, s, d]| (i * i - s * s * 365.0 / d).sqrt(),
        result,
    )?;
    Some(format!("√({i}² − {s}² × 365/{d}) = {result}"))
}

/// RV of the latest window: "21 days to 20 Oct: 1.47%/day × √252 = 23.3".
pub fn rv_now_line(window: usize, last: &str, daily_sd: f64, result: &str) -> Option<String> {
    let [s] = finer([(daily_sd, 2, Style::Pct, 0)], |[s]| s * 252f64.sqrt(), result)?;
    Some(format!("{window} days to {last}: {s}/day × √252 = {result}"))
}

/// Days to expiry in trading days: "30 days × 252/365 = 20.7 → 21".
pub fn window_line(dte: i64, window: usize) -> Option<String> {
    let x = dte as f64 * 252.0 / 365.0;
    let floor = if (x + 0.5) as usize == window { "" } else { " (at least 2)" };
    Some(format!("{dte} days × 252/365 = {x:.1} → {window}{floor}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::bs_full;

    #[test]
    fn cone_lines_add_up_and_fit() {
        let sq = |s: &str| -> f64 { shown(s).unwrap().0 };
        let ex = (39.71f64 * 39.71 - 9.023 * 9.023 * 365.0 / 29.6).sqrt();
        let l = ex_event_line(39.71, 9.023, 29.6, &format!("{ex:.1}")).unwrap();
        let (lhs, rhs) = l.split_once(" = ").unwrap();
        let n: Vec<f64> = lhs.split(['(', ')', ' ', '²', '/', '√']).filter_map(|w| shown(w).map(|x| x.0)).collect();
        assert_eq!(n.len(), 4, "{l}");
        assert!(adds_up((n[0] * n[0] - n[1] * n[1] * n[2] / n[3]).sqrt(), rhs), "{l}");
        assert_eq!(diff_line("IV", 39.52, "RV med", 37.81, "+1.7").unwrap(), "IV 39.5 − RV med 37.8 = +1.7");
        let l = diff_line("IV", 39.74, "RV med", 37.86, "+1.9").unwrap();
        assert_eq!(l, "IV 39.74 − RV med 37.86 = +1.9", "39.7 − 37.9 would read 1.8: one more decimal");
        assert!(adds_up(sq("39.74") - sq("37.86"), "+1.9"), "{l}");
        let l = rv_now_line(21, "20 Oct", 23.3 / 252f64.sqrt(), "23.3").unwrap();
        let s = l.split(": ").nth(1).unwrap().split('/').next().unwrap();
        assert!(adds_up(sq(s) * 252f64.sqrt(), "23.3"), "{l}");
        assert_eq!(share_line(278, 480, "58%").unwrap(), "278 of 480 windows ≤ IV: 278 ÷ 480 = 58%");
        assert_eq!(share_line(278, 480, "60%"), None, "never a false =");
        assert_eq!(diff_line("IV", 39.5, "RV med", 37.8, "+5.0"), None);
        assert!(adds_up(278.0 / 480.0 * 100.0, "58%"));
        assert_eq!(window_line(30, crate::rvmath::cone_window(30)).unwrap(), "30 days × 252/365 = 20.7 → 21");
        assert_eq!(window_line(2, crate::rvmath::cone_window(2)).unwrap(), "2 days × 252/365 = 1.4 → 2 (at least 2)");
        let long = [ex_event_line(139.71, 19.023, 92.6, "134.5"), rv_now_line(276, "20 Oct", 5.3, "84.1"), window_line(400, 276), share_line(500, 500, "100%")];
        for l in long {
            let l = l.expect("adds up");
            assert!(l.chars().count() <= MAX_LINE, "{l}");
        }
        for s in SCOPED {
            assert!(s.2.chars().count() <= MAX_LINE, "{}: {}", s.1, s.2);
        }
        let labs: Vec<&str> = tokens_in("IVᴱ  39.7  IV exE 24.2  RV 75% 44.3  IV−med +1.9  × RV now  25–75%", "CONE").iter().map(|t| t.2).collect();
        assert_eq!(labs, ["IVᴱ", "IV exE", "RV 75%", "IV−med", "×", "RV now", "25–75%"]);
        assert_eq!(define("CONE", "×"), Some("realised vol of the latest window (RV now)"));
    }

    /// NVDA 215 strike, ~31 days, spot 218.12, IV 41.2%, live two-sided quote.
    fn card(call: bool, parity: bool) -> Card {
        let g = bs_full(call, 218.12, 215.0, 31.0 / 365.0, 0.0408, 0.0002, 0.412);
        Card {
            listed: true,
            bid: Some(if call { 11.725 } else { 8.75 }),
            ask: Some(if call { 11.925 } else { 8.95 }),
            mid: Some(if call { 11.83 } else { 8.85 }),
            spread: Some(0.2),
            spread_vol: Some(1.5),
            iv: Some(0.412),
            iv_ba: (Some(0.344), Some(0.407)),
            parity,
            g,
            oi: Some(3900.0),
            vol: Some(523.0),
            be: Some(if call { 226.83 } else { 206.15 }),
            lot: Some(if call { 1183.0 } else { 885.0 }),
            ..Default::default()
        }
    }

    impl Card {
        fn clone_with(&self, f: impl Fn(&mut Card)) -> Card {
            let mut c = self.clone();
            f(&mut c);
            c
        }
    }

    fn ex<'a>(c: &'a Card, call: bool) -> Ex<'a> {
        Ex { sym: "NVDA", strike: 215.0, spot: 218.12, t: 31.0 / 365.0, expiry: "20 Nov", call, c }
    }

    fn w(key: &str, c: &Card, call: bool) -> String {
        worked(key, &ex(c, call)).unwrap()
    }

    /// Every number after a '$' or a sign in `s`, in order, sign applied ("−$0.48" -> -0.48).
    fn numbers(s: &str) -> Vec<f64> {
        let mut out = vec![];
        let cs: Vec<char> = s.chars().collect();
        let mut i = 0;
        while i < cs.len() {
            let neg = cs[i] == '−' || cs[i] == '-';
            let start = if matches!(cs[i], '−' | '-' | '+' | '±') { i + 1 } else { i };
            let j0 = if cs.get(start) == Some(&'$') { start + 1 } else { start };
            if (j0 > i || cs[i] == '$') && cs.get(j0).is_some_and(|c| c.is_ascii_digit()) {
                let mut j = j0;
                while j < cs.len() && (cs[j].is_ascii_digit() || cs[j] == '.' || cs[j] == ',') {
                    j += 1;
                }
                let t: String = cs[j0..j].iter().filter(|c| **c != ',').collect();
                let v: f64 = t.trim_end_matches('.').parse().unwrap();
                out.push(if neg { -v } else { v });
                i = j;
            } else {
                i += 1;
            }
        }
        out
    }

    fn near(got: f64, want: f64, tol: f64, what: &str) {
        assert!((got - want).abs() <= tol, "{what}: text says {got}, greeks say {want}");
    }

    #[test]
    fn greek_lines_match_the_greeks() {
        for call in [true, false] {
            let c = card(call, false);
            let g = c.g.unwrap();
            let d = numbers(&w("delta", &c, call));
            // [stock +1, per share, per contract]
            near(d[0], 1.0, 0.0, "stock move");
            near(d[1], g.delta, 0.005, "delta per share");
            near(d[2], g.delta * MULT, 0.5, "delta per contract");
            assert_eq!(d[1] < 0.0, !call, "put delta reads down");
            near(*numbers(&w("theta", &c, call)).last().unwrap(), g.theta * MULT, 0.5, "theta per contract");
            near(numbers(&w("vega", &c, call))[1], g.vega * MULT, 0.5, "vega per contract");
            let rho = numbers(&w("rho", &c, call));
            near(rho[1], g.rho * MULT, 0.5, "rho per contract");
            assert_eq!(rho[1] < 0.0, !call, "put rho reads down");
        }
    }

    #[test]
    fn wording_live_quote() {
        let c = card(true, false);
        let d = c.g.unwrap().delta;
        assert_eq!(w("delta", &c, true), format!("NVDA +$1 → this option +${:.2} (+${:.0} per contract)", d, d * 100.0));
        assert_eq!(w("mid", &c, true), "$11.83 a share = $1,183 per contract");
        assert_eq!(w("be", &c, true), "NVDA must end above $226.83 for a profit");
        assert_eq!(w("spread", &c, true), "buy then sell at once → −$20 per contract");
        assert_eq!(w("iv_ba", &c, true), "sell at bid 34.4% IV; buy at ask 40.7% IV");
        let p = card(false, false);
        assert_eq!(w("be", &p, false), "NVDA must end below $206.15 for a profit");
        assert!(w("delta", &p, false).starts_with("NVDA +$1 → this option −$0."));
        assert_eq!(w("oi", &c, true), "3,900 contracts open");
        assert_eq!(w("lot", &c, true), "$1,183 for one contract");
    }

    #[test]
    fn fallback_last_trade_off_hours() {
        // no quote: mid is the last trade, and the IV was solved from it
        let c = Card {
            bid: None,
            ask: None,
            spread: None,
            spread_vol: None,
            iv_ba: (None, None),
            mid_last: true,
            from_last: true,
            oi: None,
            ..card(true, false)
        };
        assert_eq!(w("mid", &c, true), "no quote: last trade $11.83 = $1,183 per contract");
        assert!(w("iv", &c, true).ends_with("\n↳ solved from the last trade (no live quote)"));
        assert!(w("delta", &c, true).ends_with("\n↳ IV from the last trade"));
        assert_eq!(w("be", &c, true), "NVDA must end above $226.83 for a profit\n↳ buying at the last trade");
        assert_eq!(w("lot", &c, true), "$1,183 for one contract at the last trade");
        assert_eq!(w("spread", &c, true), "— no bid or ask");
        assert_eq!(w("spread_vol", &c, true), "— no bid or ask");
        assert_eq!(w("iv_ba", &c, true), "— no bid or ask");
        assert_eq!(w("oi", &c, true), "— not reported now (Yahoo zeroes it off-hours)");
    }

    #[test]
    fn fallback_borrowed_iv() {
        let own = card(true, false);
        assert!(!w("iv", &own, true).contains('\n'));
        assert!(!w("vega", &own, true).contains('↳'));
        let b = card(true, true);
        let s = w("iv", &b, true);
        assert!(s.ends_with("\n↳ from the 215 put: the more reliable quote\n↳ own bid/ask IV: 34.4–40.7"), "{s}");
        let sd = 218.12 * 0.412 * (31.0f64 / 365.0).sqrt();
        near(numbers(s.lines().next().unwrap())[0], sd, 0.005, "one s.d. move");
        assert!(w("delta", &b, true).ends_with("\n↳ at the put's IV"));
        let bl = Card { from_last: true, ..card(false, true) };
        assert!(w("gamma", &bl, false).ends_with("\n↳ at the call's IV (its last trade)"));
    }

    #[test]
    fn fallback_yahoo_iv() {
        // our IV failed (no usable mid), the greeks ran on Yahoo's
        let c = Card { iv: None, yahoo_iv: Some(0.4), ..card(true, false) };
        assert_eq!(w("iv", &c, true), "— none of ours; the greeks use Yahoo's 40.0%");
        assert!(w("theta", &c, true).ends_with("\n↳ using Yahoo's IV"));
    }

    #[test]
    fn fallback_missing_bid_or_ask() {
        let no_bid = Card { bid: None, spread: None, spread_vol: None, iv_ba: (None, Some(0.407)), ..card(true, false) };
        assert_eq!(w("spread", &no_bid, true), "— no bid, only an ask");
        assert_eq!(w("spread_vol", &no_bid, true), "— no bid, only an ask");
        assert_eq!(w("iv_ba", &no_bid, true), "no bid; buy at ask 40.7% IV");
        let no_ask = Card { ask: None, spread: None, spread_vol: None, iv_ba: (Some(0.344), None), ..card(true, false) };
        assert_eq!(w("spread", &no_ask, true), "— no ask, only a bid");
        let crossed = Card { spread: None, spread_vol: None, ..card(true, false) };
        assert_eq!(w("spread", &crossed, true), "— bid above ask: a bad quote");
        // a bid under intrinsic has no IV
        let deep = Card { iv_ba: (None, Some(0.5)), ..card(true, false) };
        assert_eq!(w("iv_ba", &deep, true), "bid under intrinsic, no IV; buy at ask 50.0% IV");
        // a spread but no IV to convert it
        let no_iv = Card { spread_vol: None, ..card(true, false) };
        assert_eq!(w("spread_vol", &no_iv, true), "— no IV to measure the gap with");
    }

    #[test]
    fn fallback_no_quote_or_no_contract() {
        // listed, but nothing quoted, traded or solvable: every line is a dash with its reason
        let dead = Card { listed: true, vol: Some(0.0), oi: Some(0.0), ..Default::default() };
        let missing = Card::default();
        for (key, ..) in &TABLE {
            for c in [&dead, &missing] {
                let s = w(key, c, true);
                assert!(!s.contains('$') || s.starts_with('—'), "{key}: {s}");
            }
            assert!(w(key, &missing, false).starts_with('—'), "{key} with no contract: {}", w(key, &missing, false));
        }
        assert_eq!(w("mid", &dead, true), "— no quote and no trade");
        assert_eq!(w("delta", &dead, true), "— no IV, so no greeks");
        assert_eq!(w("iv", &dead, true), "— no price to solve an IV from");
        assert_eq!(w("oi", &dead, true), "none open");
        assert_eq!(w("vol", &dead, true), "none traded today");
        assert_eq!(w("mid", &missing, true), "— no contract at this strike");
    }

    #[test]
    fn every_line_fits_an_80_column_box() {
        // worst cases: a 5-letter ticker, a 4-digit strike, big prices and counts, every fallback
        let g = bs_full(true, 6705.0, 6705.0, 2.4, 0.0408, 0.0002, 0.412);
        let big = Card {
            listed: true,
            bid: Some(1234.5),
            ask: Some(1299.5),
            mid: Some(1267.0),
            spread: Some(65.0),
            spread_vol: Some(12.3),
            iv: Some(1.234),
            iv_ba: (Some(1.111), Some(1.333)),
            g: g.map(|g| crate::options::Greeks { theta: -123.45, vega: 98.76, rho: -87.65, ..g }),
            oi: Some(1_234_567.0),
            vol: Some(987_654.0),
            be: Some(17_972.5),
            lot: Some(126_700.0),
            yahoo_iv: Some(1.2),
            ..Default::default()
        };
        let cases = [
            big.clone_with(|c| c.parity = true),
            big.clone_with(|c| {
                c.parity = true;
                c.from_last = true;
                c.mid_last = true
            }),
            big.clone_with(|c| c.iv = None),
            big.clone_with(|c| {
                c.bid = None;
                c.iv_ba.0 = None
            }),
            card(true, true),
            Card::default(),
            Card { listed: true, ..Default::default() },
        ];
        for (key, meaning, _) in &TABLE {
            assert!(meaning.chars().count() <= MAX_LINE, "{key} meaning: {} chars", meaning.chars().count());
            for c in &cases {
                for call in [true, false] {
                    let e = Ex { sym: "GOOGL", strike: 6705.5, spot: 6705.0, t: 2.4, expiry: "17 Dec", call, c };
                    for line in worked(key, &e).unwrap().split('\n') {
                        let n = LEAD + line.chars().count();
                        assert!(n <= MAX_LINE, "{key}: {n} cells: {line}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_card_label_has_wording() {
        for (key, lab, _, _) in crate::ui_opt::CARD_H {
            assert!(lab.is_empty() || meaning(key).is_some(), "{key} has a label but no explanation");
        }
    }

    #[test]
    fn wrap_fits() {
        let s = "47.2% = the 190 put's IV, the more reliable quote; this call's own bid/ask IV is 34.4–40.7";
        for w in [10, 30, 76] {
            assert!(wrap(s, w).iter().all(|l| l.chars().count() <= w));
        }
    }

    /// Re-does a worked line's arithmetic from the numbers it shows (rounded as displayed).
    fn nums(s: &str) -> Vec<f64> {
        let s = s.replace('−', "-").replace(['$', ',', '±', '(', ')', '/'], " ").replace('·', " ");
        s.split(|c: char| c.is_whitespace() || c == '%')
            .filter_map(|w| w.trim_end_matches("bp").trim_end_matches("pts").parse::<f64>().ok())
            .collect()
    }

    #[test]
    fn worked_lines_add_up_as_shown() {
        // result = the screen's string; the written inputs give it exactly at its precision
        let cases: Vec<String> = [
            rr_line(37.47, 43.94, 0, "−6.5"),
            rr_line(39.449, 40.951, 0, "−1.5"),
            fly_line(37.47, 43.94, 39.40, 0, 1, "+1.3"),
            fly_line(38.6, 39.71, 40.62, 0, 1, "−1.5"),
            fwd_line("215", 5.38, 6.505, 1.00334, "213.87"),
            dollar_delta_line(14.07, 216.98, "+3,053"),
            dollar_delta_line(295.4, 214.13, "+63.3k"),
            straddle_line(16.89, 214.13, "±7.9%"),
            iv_rv_line(39.43, 23.62, "+16"),
            prem_line("SPY", 763.25, "NAV", 763.37, "−1.6"),
            prem_line("TSM", 427.444, "parity", 370.991, "+1522"),
            rich_line(44.26, 41.71, "+2.55"),
        ]
        .into_iter()
        .map(|l| l.expect("these inputs give their result"))
        .collect();
        for line in &cases {
            assert!(!line.contains('≈'), "{line}");
            let (lhs, rhs) = line.split_once(" = ").unwrap_or_else(|| panic!("{line}"));
            let n: Vec<f64> = lhs.split([' ', '(', ')', '·']).filter(|w| !w.starts_with(char::is_alphabetic)).filter_map(|w| shown(w).map(|x| x.0)).collect();
            let got = if line.starts_with("call") || line.starts_with("IV30") || line.starts_with("basis") {
                n[0] - n[1]
            } else if line.starts_with('(') {
                (n[0] + n[1]) / n[2] - n[3]
            } else if line.contains("sh ×") {
                n[0] * n[1]
            } else if line.starts_with("straddle") {
                n[0] / n[1] * 100.0
            } else if line.contains(" − 1 ") {
                (n[0] / n[1] - 1.0) * 1e4
            } else {
                n[0] + (n[1] - n[2]) * n[3]
            };
            assert!(adds_up(got, rhs), "{line}: inputs give {got}");
        }
        assert_eq!(rr_line(39.449, 40.951, 0, "−1.5").unwrap(), "call 39.45 − put 40.95 = −1.5");
        assert_eq!(dollar_delta_line(13.46, 216.8401, "+2,919").unwrap(), "+13.46 sh × 216.84 = +2,919", "only the input that needs it gets finer");
        assert_eq!(iv_rv_line(39.43, 23.62, "+16").unwrap(), "IV30 39.4% − RV20 23.6% = +16");
        // a result not worked from these inputs: no decimals make it add up, so no line at all
        assert_eq!(iv_rv_line(39.43, 23.62, "-16"), None);
        assert_eq!(prem_line("TSM", 427.44, "parity", 370.99, "+900"), None);
        assert_eq!(shown("+1,542"), Some((1542.0, 1.0)));
        assert_eq!(shown("-15").unwrap().0, -15.0);
        assert_eq!(shown("±7.9%").unwrap().0, 7.9);
    }

    #[test]
    fn glossary_lines_fit_and_tokens_stand_alone() {
        for (lab, def) in GLOSSARY {
            assert!(def.chars().count() <= MAX_LINE, "{lab}: {} chars", def.chars().count());
        }
        let t = tokens(" RR25   FLY25  $Δ +631  Δ +3 sh  −0.8σ  10Δp ATM");
        let labs: Vec<&str> = t.iter().map(|x| x.2).collect();
        assert!(labs.contains(&"RR25") && labs.contains(&"FLY25") && labs.contains(&"$Δ") && labs.contains(&"Δ") && labs.contains(&"ATM"));
        assert_eq!(labs.iter().filter(|l| **l == "Δ").count(), 1, "Δ inside $Δ or 10Δp is not a label");
        assert_eq!(tokens("RV20 pctl 1y 3")[0].2, "RV20 pctl 1y");
    }

    #[test]
    fn a_box_never_covers_its_label_or_a_selected_row() {
        let area = Rect::new(0, 0, 200, 50);
        let at = Rect::new(150, 3, 4, 1); // OVDV's RR25 header, selected expiry on row 5
        let b = place(area, at, 50, 4, &[3, 5], Side::Below);
        assert!(b.y > 5 && b.height == 4, "{b:?}");
        // bottom of the screen: goes above, past a selected row there too
        let at = Rect::new(10, 47, 4, 1);
        let b = place(area, at, 30, 5, &[47, 44], Side::Below);
        assert!(b.bottom() <= 44 && b.height == 5, "{b:?}");
        // side card: to the left, never on the selected row
        let at = Rect::new(120, 10, 4, 1);
        let b = place(area, at, 40, 6, &[12], Side::Left);
        assert!(b.right() < 120 && !(b.y..b.bottom()).contains(&12), "{b:?}");
        // no room anywhere: still clear of the label itself
        let b = place(Rect::new(0, 0, 80, 6), Rect::new(5, 2, 4, 1), 30, 3, &[0, 1, 2, 3, 4, 5], Side::Below);
        assert!(!(b.y..b.bottom()).contains(&2), "{b:?}");
    }

    #[test]
    fn screen_labels_drawn_by_hand_are_found() {
        let labs: Vec<&str> = tokens_in("  OI ━VOL   Δ   IV   BID   ASK  ", "OMON").iter().map(|t| t.2).collect();
        assert_eq!(labs, ["OI", "VOL", "Δ", "IV", "BID", "ASK"]);
        assert_eq!(define("OMON", "Δ"), Some("option delta: price change per $1 in the stock"));
        let labs: Vec<&str> = tokens_in("▀▀  ▀▄25Δp 38%───  ▀ATM 36%  ▄▄25Δc 34%   min 34%", "SKEW").iter().map(|t| t.2).collect();
        assert_eq!(labs, ["25Δp", "ATM", "25Δc", "min"]);
        assert!(tokens_in("min", "").is_empty(), "screen words stay on their screen");
    }
}
