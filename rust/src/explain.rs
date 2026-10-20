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
        greek(e, |g| format!("{} +$1 → Δ {:+.4} ({:+.2} shares per contract)", e.sym, g.gamma, g.gamma * MULT))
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
    format!("{}{}", if v < 0.0 { "−" } else { "+" }, usd(v.abs(), dp))
}

/// Per-share $ change with a sign, always cents.
fn signed2(v: f64) -> String {
    format!("{}{}", if v < 0.0 { "−" } else { "+" }, usd(v.abs(), 2))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::bs_full;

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
}
