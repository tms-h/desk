//! Options maths: Black-Scholes with dividend yield, our own IV and greeks, smile and term helpers.
//! A line-for-line port of desk/options.py; golden vectors in tests/vectors_options.json keep the
//! two in step (see the test at the bottom). Pure: no I/O here.
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use chrono_tz::America::New_York as ET;

/// Strikes with less open interest than this are too thin to trust for IV.
pub const MIN_OI: i64 = 10;
/// Bid/ask wider than this many vol points: the mid is a guess (stale closing quotes).
pub const MAX_SPREAD_VOL: f64 = 8.0;

fn ncdf(x: f64) -> f64 {
    0.5 * (1.0 + libm::erf(x / std::f64::consts::SQRT_2))
}

fn npdf(x: f64) -> f64 {
    (-0.5 * x * x).exp() / (2.0 * std::f64::consts::PI).sqrt()
}

fn d1(s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> (f64, f64) {
    let sq = vol * t.sqrt();
    (((s / k).ln() + (r - q + 0.5 * vol * vol) * t) / sq, sq)
}

pub fn bs_price(call: bool, s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> f64 {
    if t <= 0.0 || vol <= 0.0 {
        return (if call { s - k } else { k - s }).max(0.0);
    }
    let (d1, sq) = d1(s, k, t, r, q, vol);
    let d2 = d1 - sq;
    if call {
        s * (-q * t).exp() * ncdf(d1) - k * (-r * t).exp() * ncdf(d2)
    } else {
        k * (-r * t).exp() * ncdf(-d2) - s * (-q * t).exp() * ncdf(-d1)
    }
}

/// (delta, gamma).
pub fn bs_greeks(call: bool, s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> (f64, f64) {
    if t <= 0.0 || vol <= 0.0 {
        let d = if call { if s > k { 1.0 } else { 0.0 } } else if s < k { -1.0 } else { 0.0 };
        return (d, 0.0);
    }
    let (d1, sq) = d1(s, k, t, r, q, vol);
    let disc = (-q * t).exp();
    let delta = if call { disc * ncdf(d1) } else { disc * (ncdf(d1) - 1.0) };
    (delta, disc * npdf(d1) / (s * sq))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Greeks {
    pub delta: f64,
    pub gamma: f64,
    /// Per calendar day.
    pub theta: f64,
    /// Per vol point.
    pub vega: f64,
}

pub fn bs_full(call: bool, s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> Option<Greeks> {
    if t <= 0.0 || vol <= 0.0 {
        return None;
    }
    let (d1, sq) = d1(s, k, t, r, q, vol);
    let d2 = d1 - sq;
    let (dq, dr) = ((-q * t).exp(), (-r * t).exp());
    let pdf = npdf(d1);
    let delta = if call { dq * ncdf(d1) } else { dq * (ncdf(d1) - 1.0) };
    let gamma = dq * pdf / (s * sq);
    let vega = s * dq * pdf * t.sqrt() / 100.0;
    let common = -s * dq * pdf * vol / (2.0 * t.sqrt());
    let theta = if call {
        common - r * k * dr * ncdf(d2) + q * s * dq * ncdf(d1)
    } else {
        common + r * k * dr * ncdf(-d2) - q * s * dq * ncdf(-d1)
    };
    Some(Greeks { delta, gamma, theta: theta / 365.0, vega })
}

/// Bisection; None if the price is outside no-arbitrage bounds.
pub fn implied_vol(call: bool, price: f64, s: f64, k: f64, t: f64, r: f64, q: f64) -> Option<f64> {
    if price <= 0.0 || t <= 0.0 {
        return None;
    }
    if price <= bs_price(call, s, k, t, r, q, 1e-4) + 1e-6 {
        return None;
    }
    let (mut lo, mut hi) = (1e-4, 5.0);
    if bs_price(call, s, k, t, r, q, hi) < price {
        return None;
    }
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if bs_price(call, s, k, t, r, q, mid) < price {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Leg {
    pub bid: Option<f64>,
    pub ask: Option<f64>,
    pub last: Option<f64>,
    pub vol: i64,
    pub oi: i64,
    /// Ours: solved from the OTM leg's mid at this strike.
    pub iv: Option<f64>,
    /// Yahoo's, for reference.
    pub yiv: Option<f64>,
    pub delta: Option<f64>,
    pub gamma: Option<f64>,
    /// ITM leg: IV borrowed from the OTM leg (put-call parity).
    pub parity: bool,
    /// Spread wider than MAX_SPREAD_VOL vol points.
    pub wide: bool,
}

/// Python truthiness for an optional float: Some and non-zero.
fn truthy(x: Option<f64>) -> Option<f64> {
    x.filter(|v| *v != 0.0)
}

impl Leg {
    pub fn spread(&self) -> Option<f64> {
        match (truthy(self.bid), truthy(self.ask)) {
            (Some(b), Some(a)) if a >= b && b > 0.0 => Some(a - b),
            _ => None,
        }
    }
    pub fn mid(&self) -> Option<f64> {
        match (truthy(self.bid), truthy(self.ask)) {
            (Some(b), Some(a)) if b > 0.0 && a >= b => Some(0.5 * (b + a)),
            _ => None,
        }
    }
    pub fn spread_pct(&self) -> Option<f64> {
        let m = truthy(self.mid())?;
        Some(self.spread()? / m)
    }
    /// Good enough to put on a smile: two-sided, not too wide, some open interest, solvable IV.
    pub fn usable(&self) -> bool {
        truthy(self.bid).is_some_and(|b| b > 0.0) && !self.wide && self.oi >= MIN_OI && truthy(self.iv).is_some()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub strike: f64,
    pub call: Option<Leg>,
    pub put: Option<Leg>,
}

impl Row {
    pub fn leg(&self, call: bool) -> Option<&Leg> {
        if call { self.call.as_ref() } else { self.put.as_ref() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub symbol: String,
    pub expiry: NaiveDate,
    pub spot: f64,
    pub r: f64,
    pub q: f64,
    /// Years to expiry.
    pub t: f64,
    pub rows: Vec<Row>,
}

/// Calendar days from today (New York) to `expiry`, floored at 0.
pub fn dte(expiry: NaiveDate, now: DateTime<Utc>) -> i64 {
    (expiry - now.with_timezone(&ET).date_naive()).num_days().max(0)
}

/// Years from `now` to 16:00 New York on the expiry date, at least one hour.
pub fn year_frac(expiry: NaiveDate, now: DateTime<Utc>) -> f64 {
    let close = ET
        .with_ymd_and_hms(expiry.year(), expiry.month(), expiry.day(), 16, 0, 0)
        .earliest()
        .map(|d| d.with_timezone(&Utc))
        .unwrap_or(now);
    let secs = (close - now).num_microseconds().unwrap_or(0) as f64 / 1e6;
    (1.0f64 / (365.0 * 24.0)).max(secs / (365.0 * 86400.0))
}

/// IV the way a trader quotes it: solve only from the OTM leg at each strike (puts below spot,
/// calls at or above) and give the ITM leg that same IV, flagged `parity`.
pub fn enrich(ch: &mut Chain) {
    let (s, t, r, q) = (ch.spot, ch.t, ch.r, ch.q);
    for row in ch.rows.iter_mut() {
        let k = row.strike;
        let otm_call = k >= s;
        let (otm, itm) = if otm_call { (&mut row.call, &mut row.put) } else { (&mut row.put, &mut row.call) };
        let mut iv = None;
        if let Some(o) = otm.as_mut() {
            if let Some(m) = truthy(o.mid()) {
                iv = implied_vol(otm_call, m, s, k, t, r, q);
            }
            o.iv = iv;
        }
        if let Some(i) = itm.as_mut() {
            i.iv = iv;
            i.parity = iv.is_some();
        }
        for (call, leg) in [(true, &mut row.call), (false, &mut row.put)] {
            let Some(leg) = leg.as_mut() else { continue };
            let vol = truthy(leg.iv).or(leg.yiv);
            if let Some(vol) = vol.filter(|v| 0.01 < *v && *v < 5.0) {
                let (d, g) = bs_greeks(call, s, k, t, r, q, vol);
                leg.delta = Some(d);
                leg.gamma = Some(g);
                let vega = g * s * s * vol * t / 100.0;
                leg.wide = matches!(leg.spread(), Some(sp) if vega > 0.0 && sp / vega > MAX_SPREAD_VOL);
            }
        }
        let otm_wide = if otm_call { row.call.as_ref() } else { row.put.as_ref() }.is_some_and(|l| l.wide);
        let itm = if otm_call { &mut row.put } else { &mut row.call };
        if otm_wide && let Some(i) = itm.as_mut() {
            i.wide = true;
        }
    }
}

pub fn atm_index(ch: &Chain) -> usize {
    let mut best = 0;
    for (i, row) in ch.rows.iter().enumerate() {
        if (row.strike - ch.spot).abs() < (ch.rows[best].strike - ch.spot).abs() {
            best = i;
        }
    }
    best
}

pub struct Smile {
    pub calls: Vec<(f64, f64)>,
    pub puts: Vec<(f64, f64)>,
    pub kept: usize,
    pub dropped: usize,
}

/// OTM wings only within about four standard deviations of spot; junk legs dropped and counted.
pub fn smile(ch: &Chain) -> Smile {
    let atm = truthy(atm_iv(ch)).unwrap_or(0.5);
    let band = (4.0 * atm * ch.t.sqrt()).max(0.1).min(0.6);
    let mut out = Smile { calls: vec![], puts: vec![], kept: 0, dropped: 0 };
    for row in &ch.rows {
        if (row.strike / ch.spot - 1.0).abs() > band {
            continue;
        }
        let call = row.strike >= ch.spot;
        let Some(leg) = row.leg(call) else { continue };
        if leg.usable() {
            let v = leg.iv.unwrap_or(0.0);
            if call { out.calls.push((row.strike, v)) } else { out.puts.push((row.strike, v)) }
            out.kept += 1;
        } else {
            out.dropped += 1;
        }
    }
    out
}

/// Clean OTM smile points sorted by strike: (strike, iv, is_call).
pub fn smile_curve(ch: &Chain) -> Vec<(f64, f64, bool)> {
    let sm = smile(ch);
    let mut v: Vec<(f64, f64, bool)> =
        sm.puts.iter().map(|&(k, iv)| (k, iv, false)).chain(sm.calls.iter().map(|&(k, iv)| (k, iv, true))).collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v
}

/// IV at the spot: linear in strike between the usable strikes either side, averaging call and
/// put where both exist.
pub fn atm_iv(ch: &Chain) -> Option<f64> {
    let mut pts: Vec<(f64, f64)> = vec![];
    for row in &ch.rows {
        let ivs: Vec<f64> =
            [&row.call, &row.put].iter().filter_map(|l| l.as_ref()).filter(|l| l.usable()).filter_map(|l| l.iv).collect();
        if !ivs.is_empty() {
            pts.push((row.strike, ivs.iter().sum::<f64>() / ivs.len() as f64));
        }
    }
    if pts.is_empty() {
        return None;
    }
    let below = pts.iter().rfind(|p| p.0 <= ch.spot);
    let above = pts.iter().find(|p| p.0 >= ch.spot);
    if let (Some(&(k0, v0)), Some(&(k1, v1))) = (below, above) {
        if k1 == k0 {
            return Some(v0);
        }
        let w = (ch.spot - k0) / (k1 - k0);
        return Some(v0 + w * (v1 - v0));
    }
    let mut best = pts[0];
    for p in &pts {
        if (p.0 - ch.spot).abs() < (best.0 - ch.spot).abs() {
            best = *p;
        }
    }
    Some(best.1)
}

/// The usable strike whose delta is closest to `target`: (strike, iv, |delta - target|).
pub fn nearest_delta(ch: &Chain, target: f64, call: bool) -> Option<(f64, f64, f64)> {
    let mut best: Option<(f64, f64, f64)> = None;
    for row in &ch.rows {
        let Some(leg) = row.leg(call) else { continue };
        if !leg.usable() {
            continue;
        }
        let Some(d) = leg.delta else { continue };
        let d = (d - target).abs();
        if best.is_none_or(|b| d < b.2) {
            best = Some((row.strike, leg.iv.unwrap_or(0.0), d));
        }
    }
    best
}

/// IV of the usable strike whose delta is closest to `target` (0.25 calls, -0.25 puts).
pub fn iv_at_delta(ch: &Chain, target: f64, call: bool) -> Option<f64> {
    nearest_delta(ch, target, call).filter(|b| b.2 < 0.12).map(|b| b.1)
}

pub fn rr25(ch: &Chain) -> Option<f64> {
    Some(iv_at_delta(ch, 0.25, true)? - iv_at_delta(ch, -0.25, false)?)
}

#[allow(dead_code)] // IV30 for HIVG (next phase)
/// ATM IV at `days` by linear interpolation in total variance between bracketing expiries.
pub fn constant_maturity(term: &[(i64, f64)], days: i64) -> Option<f64> {
    let mut term: Vec<(i64, f64)> = term.iter().copied().filter(|&(d, v)| v != 0.0 && d > 0).collect();
    term.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if term.is_empty() {
        return None;
    }
    for w in term.windows(2) {
        let ((d0, v0), (d1, v1)) = (w[0], w[1]);
        if d0 <= days && days <= d1 {
            if d1 == d0 {
                return Some(v0); // Python divides by zero here; duplicate expiries never reach it
            }
            let (w0, w1) = (v0 * v0 * d0 as f64, v1 * v1 * d1 as f64);
            let wv = w0 + (w1 - w0) * (days - d0) as f64 / (d1 - d0) as f64;
            return Some((wv / days as f64).sqrt());
        }
    }
    let mut best = term[0];
    for p in &term {
        if (p.0 - days).abs() < (best.0 - days).abs() {
            best = *p;
        }
    }
    Some(best.1)
}

// ---------------------------------------------------------------- demo chains

/// Fridays: the next six, then the 8th, 10th and 14th.
pub fn demo_expiries(today: NaiveDate) -> Vec<NaiveDate> {
    let mut out = vec![];
    let mut d = today;
    while out.len() < 14 {
        d = d.succ_opt().unwrap_or(d);
        if d.weekday() == chrono::Weekday::Fri {
            out.push(d);
        }
    }
    let mut v: Vec<NaiveDate> = out[..6].to_vec();
    v.extend([out[7], out[9], out[13]]);
    v
}

/// A plausible chain (skewed smile, OI peaking at the money). Deterministic per symbol and expiry.
pub fn demo_chain(symbol: &str, spot: f64, expiry: NaiveDate, now: DateTime<Utc>) -> Chain {
    let mut seed = 0xcbf29ce484222325u64;
    for b in format!("{symbol}{expiry}").bytes() {
        seed = (seed ^ b as u64).wrapping_mul(0x100000001b3);
    }
    let mut rnd = crate::demo::Rng::new(seed);
    let t = year_frac(expiry, now);
    let base = 0.32 + 0.1 * rnd.uniform() + 0.04 / t.max(0.02).sqrt() * 0.1;
    let step = if spot < 150.0 { 2.5 } else if spot < 600.0 { 5.0 } else { 10.0 };
    let k0 = (spot / step).round() * step;
    let mut rows = vec![];
    for i in -24i32..25 {
        let k = k0 + i as f64 * step;
        if k <= 0.0 {
            continue;
        }
        let m = (k / spot).ln() / 0.15f64.max(t.sqrt());
        let vol = base - 0.08 * m + 0.12 * m * m;
        let mut legs = vec![];
        for call in [true, false] {
            let px = bs_price(call, spot, k, t, 0.04, 0.005, vol);
            let spread = (px * 0.03).max(0.01);
            let oi = if px > 0.02 {
                (4000.0 * (-(i.abs() as f64) / 8.0).exp() * (0.5 + rnd.uniform())) as i64
            } else {
                rnd.below(7) as i64
            };
            let bid = ((px - spread / 2.0).max(0.0) * 100.0).round() / 100.0;
            legs.push(Leg {
                bid: truthy(Some(bid)),
                ask: Some(((px + spread / 2.0) * 100.0).round() / 100.0),
                last: Some((px * 100.0).round() / 100.0),
                vol: (oi as f64 * rnd.uniform() * 0.4) as i64,
                oi,
                yiv: Some(vol),
                ..Default::default()
            });
        }
        let put = legs.pop();
        rows.push(Row { strike: k, call: legs.pop(), put });
    }
    let mut ch = Chain { symbol: symbol.into(), expiry, spot, r: 0.04, q: 0.005, t, rows };
    enrich(&mut ch);
    ch
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const TOL: f64 = 1e-6;

    fn f(v: &Value) -> Option<f64> {
        v.as_f64()
    }
    fn close(a: Option<f64>, b: Option<f64>, what: &str) {
        match (a, b) {
            (None, None) => {}
            (Some(x), Some(y)) => {
                let tol = TOL * 1f64.max(y.abs());
                assert!((x - y).abs() <= tol, "{what}: rust {x} python {y}");
            }
            _ => panic!("{what}: rust {a:?} python {b:?}"),
        }
    }

    fn vectors() -> Value {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vectors_options.json");
        serde_json::from_str(&std::fs::read_to_string(p).expect("run tools/export_option_vectors.py")).unwrap()
    }

    fn leg_of(v: &Value) -> Option<Leg> {
        if v.is_null() {
            return None;
        }
        Some(Leg {
            bid: f(&v["bid"]),
            ask: f(&v["ask"]),
            last: f(&v["last"]),
            vol: v["vol"].as_i64().unwrap_or(0),
            oi: v["oi"].as_i64().unwrap_or(0),
            yiv: f(&v["yiv"]),
            ..Default::default()
        })
    }

    #[test]
    fn black_scholes_matches_python() {
        let v = vectors();
        let cases = v["bs"].as_array().unwrap();
        assert!(cases.len() > 100);
        for c in cases {
            let a: Vec<f64> = c["in"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
            let call = c["call"].as_bool().unwrap();
            let (s, k, t, r, q, vol) = (a[0], a[1], a[2], a[3], a[4], a[5]);
            let tag = format!("{call} {a:?}");
            close(Some(bs_price(call, s, k, t, r, q, vol)), f(&c["price"]), &format!("price {tag}"));
            let (d, g) = bs_greeks(call, s, k, t, r, q, vol);
            close(Some(d), f(&c["delta"]), &format!("delta {tag}"));
            close(Some(g), f(&c["gamma"]), &format!("gamma {tag}"));
            let full = bs_full(call, s, k, t, r, q, vol);
            close(full.map(|g| g.theta), f(&c["full"]["theta"]), &format!("theta {tag}"));
            close(full.map(|g| g.vega), f(&c["full"]["vega"]), &format!("vega {tag}"));
            close(full.map(|g| g.delta), f(&c["full"]["delta"]), &format!("full delta {tag}"));
            close(full.map(|g| g.gamma), f(&c["full"]["gamma"]), &format!("full gamma {tag}"));
            if let Some(px) = f(&c["iv_price"]) {
                close(implied_vol(call, px, s, k, t, r, q), f(&c["iv"]), &format!("iv {tag} px {px}"));
            }
        }
    }

    #[test]
    fn chains_match_python() {
        let v = vectors();
        let chains = v["chains"].as_array().unwrap();
        assert!(chains.len() >= 4);
        for c in chains {
            let name = c["name"].as_str().unwrap();
            let mut ch = Chain {
                symbol: name.into(),
                expiry: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
                spot: f(&c["spot"]).unwrap(),
                r: f(&c["r"]).unwrap(),
                q: f(&c["q"]).unwrap(),
                t: f(&c["t"]).unwrap(),
                rows: c["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| Row { strike: f(&r["strike"]).unwrap(), call: leg_of(&r["call"]), put: leg_of(&r["put"]) })
                    .collect(),
            };
            enrich(&mut ch);
            check_chain(name, &ch, c);
        }
    }

    fn check_chain(name: &str, ch: &Chain, c: &Value) {
        for (row, want) in ch.rows.iter().zip(c["out"].as_array().unwrap()) {
            for (call, key) in [(true, "call"), (false, "put")] {
                assert_eq!(row.leg(call).is_some(), !want[key].is_null(), "{name} {} {key} present", row.strike);
                let (Some(leg), w) = (row.leg(call), &want[key]) else { continue };
                let tag = format!("{name} {} {key}", row.strike);
                close(leg.iv, f(&w["iv"]), &format!("{tag} iv"));
                close(leg.delta, f(&w["delta"]), &format!("{tag} delta"));
                close(leg.gamma, f(&w["gamma"]), &format!("{tag} gamma"));
                assert_eq!(leg.parity, w["parity"].as_bool().unwrap(), "{tag} parity");
                assert_eq!(leg.wide, w["wide"].as_bool().unwrap(), "{tag} wide");
                assert_eq!(leg.usable(), w["usable"].as_bool().unwrap(), "{tag} usable");
            }
        }
        assert_eq!(atm_index(ch) as i64, c["atm_index"].as_i64().unwrap(), "{name} atm_index");
        close(atm_iv(ch), f(&c["atm_iv"]), &format!("{name} atm_iv"));
        close(rr25(ch), f(&c["rr25"]), &format!("{name} rr25"));
        close(iv_at_delta(ch, 0.25, true), f(&c["c25"]), &format!("{name} c25"));
        close(iv_at_delta(ch, -0.25, false), f(&c["p25"]), &format!("{name} p25"));
        let sm = smile(ch);
        assert_eq!(sm.kept as i64, c["smile"]["kept"].as_i64().unwrap(), "{name} kept");
        assert_eq!(sm.dropped as i64, c["smile"]["dropped"].as_i64().unwrap(), "{name} dropped");
        let curve = smile_curve(ch);
        let want = c["smile_curve"].as_array().unwrap();
        assert_eq!(curve.len(), want.len(), "{name} curve len");
        for (got, w) in curve.iter().zip(want) {
            close(Some(got.0), f(&w[0]), &format!("{name} curve k"));
            close(Some(got.1), f(&w[1]), &format!("{name} curve iv"));
            assert_eq!(got.2, w[2].as_bool().unwrap());
        }
    }

    #[test]
    fn yahoo_fixture_matches_python() {
        let v = vectors();
        let c = &v["fixture"];
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nvda_options.json");
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let now = DateTime::parse_from_rfc3339(c["now"].as_str().unwrap()).unwrap().with_timezone(&Utc);
        let od = crate::live::parse_options("NVDA", &raw, None, f(&c["r"]).unwrap(), now).unwrap();
        let got: Vec<String> = od.expiries.iter().map(|d| d.to_string()).collect();
        let want: Vec<String> = c["expiries"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().into()).collect();
        assert_eq!(got, want);
        assert_eq!(od.chain.expiry.to_string(), c["expiry"].as_str().unwrap());
        close(Some(od.chain.spot), f(&c["spot"]), "spot");
        close(Some(od.chain.q), f(&c["q"]), "q");
        close(Some(od.chain.t), f(&c["t"]), "t");
        assert_eq!(od.chain.rows.len(), c["rows"].as_array().unwrap().len());
        check_chain("fixture", &od.chain, c);
    }

    #[test]
    fn term_and_calendar_match_python() {
        let v = vectors();
        for c in v["constant_maturity"].as_array().unwrap() {
            let term: Vec<(i64, f64)> = c["term"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].as_i64().unwrap(), p[1].as_f64().unwrap_or(0.0)))
                .collect();
            let days = c["days"].as_i64().unwrap();
            close(constant_maturity(&term, days), f(&c["out"]), &format!("cm {term:?} {days}"));
        }
        for c in v["year_frac"].as_array().unwrap() {
            let exp = NaiveDate::parse_from_str(c["expiry"].as_str().unwrap(), "%Y-%m-%d").unwrap();
            let now = DateTime::parse_from_rfc3339(c["now"].as_str().unwrap()).unwrap().with_timezone(&Utc);
            close(Some(year_frac(exp, now)), f(&c["out"]), &format!("year_frac {exp} {now}"));
        }
        for c in v["demo_expiries"].as_array().unwrap() {
            let today = NaiveDate::parse_from_str(c["today"].as_str().unwrap(), "%Y-%m-%d").unwrap();
            let got: Vec<String> = demo_expiries(today).iter().map(|d| d.to_string()).collect();
            let want: Vec<String> = c["out"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect();
            assert_eq!(got, want, "demo_expiries {today}");
        }
    }
}
