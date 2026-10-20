//! OMON card explanations for beginners, shown only on demand (hover a card label, or `?` then ←→).
//! One table: card key -> (what it means, that number worked out for one leg, per contract).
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

type Worked = fn(&Ex) -> Option<String>;

/// key -> (plain-English meaning, worked line for one leg; "\n" starts another line).
pub static TABLE: [(&str, &str, Worked); 14] = [
    ("mid", "halfway between bid and ask: a fair price per share", |e| {
        let m = e.c.mid?;
        Some(format!("{} a share = {} per contract", usd(m, 2), usd(m * MULT, 0)))
    }),
    ("spread", "the gap between the price you buy at (ask) and sell at (bid)", |e| {
        let s = e.c.spread?;
        Some(format!("buy then sell straight away → {} per contract", signed(-s * MULT)))
    }),
    ("spread_vol", "the bid/ask gap in IV points: under 1 is tight", |e| {
        let v = e.c.spread_vol?;
        Some(format!("bid and ask are {v:.1} IV points apart"))
    }),
    ("iv", "the yearly move this price implies for the stock", |e| {
        let iv = e.c.iv?;
        let sd = e.spot * iv * e.t.sqrt();
        let mut s = format!("{:.1}% a year ≈ {} ±{} by {} (one s.d.)", iv * 100.0, e.sym, usd(sd, 2), e.expiry);
        if e.c.parity {
            let other = if e.call { "put" } else { "call" };
            let me = if e.call { "call" } else { "put" };
            s += &format!("\n{:.1}% = the {} {other}'s IV, the more reliable quote", iv * 100.0, crate::ui_opt::strike(e.strike));
            if let (Some(b), Some(a)) = e.c.iv_ba {
                s += &format!("; this {me}'s own bid/ask IV is {:.1}–{:.1}", b * 100.0, a * 100.0);
            }
        }
        Some(s)
    }),
    ("iv_ba", "the IV you sell at (bid) and buy at (ask)", |e| match e.c.iv_ba {
        (None, None) => None,
        (b, a) => {
            let p = |x: Option<f64>| x.map(|v| format!("{:.1}%", v * 100.0)).unwrap_or_else(|| "–".into());
            Some(format!("sell at bid = {} IV, buy at ask = {} IV", p(b), p(a)))
        }
    }),
    ("delta", "how much the option moves when the stock moves $1", |e| {
        let d = e.c.g?.delta;
        Some(format!("{} +$1 → this option {} ({} per contract)", e.sym, signed2(d), signed(d * MULT)))
    }),
    ("gamma", "how much Δ changes when the stock moves $1", |e| {
        let g = e.c.g?.gamma;
        Some(format!("{} +$1 → Δ {:+.4} ({:+.2} shares per contract)", e.sym, g, g * MULT))
    }),
    ("theta", "what one day of waiting costs, all else equal", |e| {
        let t = e.c.g?.theta;
        Some(format!("one day passes → {} per contract", signed(t * MULT)))
    }),
    ("vega", "what a 1-point rise in IV is worth", |e| {
        let v = e.c.g?.vega;
        Some(format!("IV +1 pt → {} per contract", signed(v * MULT)))
    }),
    ("rho", "what a 1-point rise in interest rates is worth", |e| {
        let r = e.c.g?.rho;
        Some(format!("rates +1 pt → {} per contract", signed(r * MULT)))
    }),
    ("oi", "contracts still open from earlier days", |e| Some(format!("{} contracts open", num(e.c.oi?, 0, true)))),
    ("vol", "contracts traded today", |e| Some(format!("{} contracts traded today", num(e.c.vol?, 0, true)))),
    ("be", "where the stock must finish at expiry for a buyer at mid to profit", |e| {
        let be = e.c.be?;
        Some(format!("{} must end {} {} for a profit", e.sym, if e.call { "above" } else { "below" }, usd(be, 2)))
    }),
    ("lot", "what one contract (100 shares' worth) costs at mid", |e| {
        Some(format!("{} for one contract", usd(e.c.lot?, 0)))
    }),
];

pub fn meaning(key: &str) -> Option<&'static str> {
    TABLE.iter().find(|r| r.0 == key).map(|r| r.1)
}

/// The worked line(s) for one leg; None when the key has no entry or the leg lacks the number.
pub fn worked(key: &str, e: &Ex) -> Option<String> {
    TABLE.iter().find(|r| r.0 == key).and_then(|r| (r.2)(e))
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

    /// NVDA 215 strike, ~31 days, spot 218.12, IV 41.2%.
    fn card(call: bool, parity: bool) -> Card {
        let g = bs_full(call, 218.12, 215.0, 31.0 / 365.0, 0.0408, 0.0002, 0.412);
        Card {
            mid: Some(if call { 11.825 } else { 8.85 }),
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

    fn ex<'a>(c: &'a Card, call: bool) -> Ex<'a> {
        Ex { sym: "NVDA", strike: 215.0, spot: 218.12, t: 31.0 / 365.0, expiry: "20 Nov", call, c }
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
            let e = ex(&c, call);
            let d = numbers(&worked("delta", &e).unwrap());
            // [stock +1, per share, per contract]
            near(d[0], 1.0, 0.0, "stock move");
            near(d[1], g.delta, 0.005, "delta per share");
            near(d[2], g.delta * MULT, 0.5, "delta per contract");
            assert_eq!(d[1] < 0.0, !call, "put delta reads down");
            let th = numbers(&worked("theta", &e).unwrap());
            near(*th.last().unwrap(), g.theta * MULT, 0.5, "theta per contract");
            near(numbers(&worked("vega", &e).unwrap())[1], g.vega * MULT, 0.5, "vega per contract");
            let rho = numbers(&worked("rho", &e).unwrap());
            near(rho[1], g.rho * MULT, 0.5, "rho per contract");
            assert_eq!(rho[1] < 0.0, !call, "put rho reads down");
        }
    }

    #[test]
    fn wording() {
        let c = card(true, false);
        let e = ex(&c, true);
        let d = c.g.unwrap().delta;
        let want = format!("NVDA +$1 → this option +${:.2} (+${:.0} per contract)", d, d * 100.0);
        assert_eq!(worked("delta", &e).unwrap(), want);
        assert_eq!(worked("be", &e).unwrap(), "NVDA must end above $226.83 for a profit");
        assert_eq!(worked("spread", &e).unwrap(), "buy then sell straight away → −$20 per contract");
        let p = card(false, false);
        assert_eq!(worked("be", &ex(&p, false)).unwrap(), "NVDA must end below $206.15 for a profit");
        assert!(worked("delta", &ex(&p, false)).unwrap().starts_with("NVDA +$1 → this option −$0."));
        assert_eq!(worked("oi", &e).unwrap(), "3,900 contracts open");
        assert_eq!(worked("lot", &e).unwrap(), "$1,183 for one contract");
    }

    #[test]
    fn borrowed_iv_says_so_only_when_borrowed() {
        let own = card(true, false);
        assert!(!worked("iv", &ex(&own, true)).unwrap().contains('\n'));
        let b = card(true, true);
        let s = worked("iv", &ex(&b, true)).unwrap();
        assert!(s.ends_with("\n41.2% = the 215 put's IV, the more reliable quote; this call's own bid/ask IV is 34.4–40.7"), "{s}");
        // one s.d. by expiry: spot × IV × √t
        let sd = 218.12 * 0.412 * (31.0f64 / 365.0).sqrt();
        near(numbers(s.lines().next().unwrap())[0], sd, 0.005, "one s.d. move");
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
