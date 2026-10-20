//! Pricing, parity and relative-value maths for FWD, EM, ETF, ADR, FVD, OVDV, CONE and OSA. A port of
//! desk/rv/maths.py, golden-tested against tests/vectors_<screen>.json. Pure: no I/O, no clock.
//! Rates are continuous decimals, t in years (ACT/365), bp = 1e-4, positive premium = left side rich.
use crate::options::{Greeks, bs_full, bs_price};
use regex::Regex;
use std::sync::LazyLock;

/// Index options; US single names are American.
pub const EUROPEAN: [&str; 5] = ["^SPX", "^NDX", "^RUT", "^XSP", "^VIX"];

/// Greeks with expired / zero-vol legs as intrinsic delta, the rest 0 (maths.bs_greeks).
pub fn greeks(call: bool, s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> Greeks {
    bs_full(call, s, k, t, r, q, vol).unwrap_or_else(|| {
        let delta = if call { if s > k { 1.0 } else { 0.0 } } else if s < k { -1.0 } else { 0.0 };
        Greeks { delta, ..Default::default() }
    })
}

// ================================================================ FWD: put-call parity

#[derive(Clone, Debug, PartialEq)]
pub struct PRow {
    pub k: f64,
    pub cm: f64,
    pub pm: f64,
    /// K + (Cbid - Pask)/DF
    pub lo: f64,
    pub mid: f64,
    /// K + (Cask - Pbid)/DF
    pub hi: f64,
    pub near: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parity {
    pub rows: Vec<PRow>,
    /// Consensus forward F*.
    pub f: Option<f64>,
    pub s: f64,
    pub t: f64,
    pub r: f64,
    pub q_div: f64,
    pub dte: i64,
}

fn truthy(x: f64) -> Option<f64> {
    (x != 0.0).then_some(x)
}

impl Parity {
    fn fs(&self) -> Option<(f64, f64)> {
        Some((self.f.and_then(truthy)?, truthy(self.s)?))
    }
    pub fn basis_bp(&self) -> Option<f64> {
        self.fs().map(|(f, s)| (f / s - 1.0) * 1e4)
    }
    /// Dividends + borrow: q = r - ln(F/S)/t.
    pub fn q_impl(&self) -> Option<f64> {
        let (f, s) = self.fs()?;
        (self.t > 0.0).then(|| self.r - (f / s).ln() / self.t)
    }
    pub fn borrow(&self) -> Option<f64> {
        self.q_impl().map(|q| q - self.q_div)
    }
    /// F* against S e^{(r - q_div) t}, bp.
    pub fn carry_bp(&self) -> Option<f64> {
        let (f, s) = self.fs()?;
        Some((f / (s * ((self.r - self.q_div) * self.t).exp()) - 1.0) * 1e4)
    }
    pub fn implied_spot(&self) -> Option<f64> {
        let f = self.f.and_then(truthy)?;
        Some(f * (-(self.r - self.q_div) * self.t).exp())
    }
    /// Strikes whose whole band misses F*, with the discounted edge per share (+ = synthetic cheap).
    pub fn breaks(&self) -> Vec<(usize, f64)> {
        let Some(f) = self.f else { return vec![] };
        let df = (-self.r * self.t).exp();
        let mut out = vec![];
        for (i, r) in self.rows.iter().enumerate() {
            if r.hi < f {
                out.push((i, (f - r.hi) * df));
            } else if r.lo > f {
                out.push((i, -(r.lo - f) * df));
            }
        }
        out
    }
}

/// quotes: (K, call bid, call ask, put bid, put ask).
pub fn implied_forward(spot: f64, r: f64, t: f64, q_div: f64, atm_iv: Option<f64>, quotes: &[[f64; 5]], dte: i64) -> Parity {
    let df = (-r * t).exp();
    let band = 0.04f64.max(1.2 * atm_iv.and_then(truthy).unwrap_or(0.4) * t.max(1.0 / 365.0).sqrt());
    let mut q = quotes.to_vec();
    q.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut rows = vec![];
    for [k, cb, ca, pb, pa] in q {
        if cb == 0.0 || ca == 0.0 || pb == 0.0 || pa == 0.0 || cb <= 0.0 || pb <= 0.0 || ca < cb || pa < pb {
            continue;
        }
        let (cm, pm) = (0.5 * (cb + ca), 0.5 * (pb + pa));
        rows.push(PRow { k, cm, pm, lo: k + (cb - pa) / df, mid: k + (cm - pm) / df, hi: k + (ca - pb) / df, near: (k / spot - 1.0).abs() <= band });
    }
    let mut near: Vec<&PRow> = rows.iter().filter(|x| x.near).collect();
    if near.is_empty() {
        near = rows.iter().collect();
        near.sort_by(|a, b| (a.k - spot).abs().total_cmp(&(b.k - spot).abs()));
        near.truncate(6);
    }
    let f = weighted_median(&near.iter().map(|x| (x.mid, 1.0 / (x.hi - x.lo).max(1e-4).powi(2))).collect::<Vec<_>>());
    Parity { rows, f, s: spot, t, r, q_div, dte }
}

/// Smallest value whose cumulative weight reaches half the total.
pub fn weighted_median(pts: &[(f64, f64)]) -> Option<f64> {
    if pts.is_empty() {
        return None;
    }
    let mut p = pts.to_vec();
    p.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let tot: f64 = p.iter().map(|x| x.1).sum();
    let mut acc = 0.0;
    for (v, w) in &p {
        acc += w;
        if acc >= tot / 2.0 {
            return Some(*v);
        }
    }
    Some(p[p.len() - 1].0)
}

// ================================================================ EM: earnings implied move

pub fn straddle_move(call_mid: f64, put_mid: f64, spot: f64) -> f64 {
    (call_mid + put_mid) / spot
}

/// Expected |move| from the event variance alone (None without a clean split).
pub fn event_move(iv_event: f64, t_event: f64, iv_base: Option<f64>) -> Option<f64> {
    let b = iv_base?;
    if iv_event <= b || t_event <= 0.0 {
        return None;
    }
    Some((2.0 / std::f64::consts::PI).sqrt() * ((iv_event.powi(2) - b.powi(2)) * t_event).sqrt())
}

pub fn reaction(prev_close: f64, next_close: f64) -> f64 {
    next_close / prev_close - 1.0
}

/// (before, after) indices into sorted ISO dates around a print on `event`.
pub fn reaction_window(dates: &[String], event: &str, amc: bool) -> Option<(usize, usize)> {
    let (before, after) = if amc {
        let b = dates.iter().rposition(|d| d.as_str() <= event)?;
        (b, b + 1)
    } else {
        let a = dates.iter().position(|d| d.as_str() >= event)?;
        (a.checked_sub(1)?, a)
    };
    (after < dates.len()).then_some((before, after))
}

#[derive(Clone, Debug, PartialEq)]
pub struct MoveStats {
    pub mean_abs: Option<f64>,
    pub median_abs: Option<f64>,
    pub beat: usize,
    pub n: usize,
}

pub fn move_stats(moves: &[f64], implied: Option<f64>) -> MoveStats {
    let mut a: Vec<f64> = moves.iter().map(|m| m.abs()).collect();
    a.sort_by(f64::total_cmp);
    let n = a.len();
    if n == 0 {
        return MoveStats { mean_abs: None, median_abs: None, beat: 0, n: 0 };
    }
    let med = if n % 2 == 1 { a[n / 2] } else { 0.5 * (a[n / 2 - 1] + a[n / 2]) };
    let beat = a.iter().filter(|x| implied.is_some_and(|i| **x > i)).count();
    MoveStats { mean_abs: Some(a.iter().sum::<f64>() / n as f64), median_abs: Some(med), beat, n }
}

// ================================================================ ETF / ADR / FVD

pub fn premium_bp(price: f64, fair: f64) -> f64 {
    (price / fair - 1.0) * 1e4
}

pub fn inav_proxy(nav_prev: f64, weights: &[f64], rets: &[f64]) -> f64 {
    let tw: f64 = weights.iter().sum();
    if tw <= 0.0 {
        return nav_prev;
    }
    nav_prev * (1.0 + weights.iter().zip(rets).map(|(w, r)| w * r).sum::<f64>() / tw)
}

pub fn adr_parity(home_px: f64, ratio: f64, usd_per_local: f64) -> f64 {
    home_px * ratio * usd_per_local
}

/// Yahoo quotes these as USD per unit (AUDUSD=X), the rest as units per USD.
pub const DIRECT_FX: [&str; 4] = ["AUD", "EUR", "GBP", "NZD"];

pub fn usd_per_local(ccy: &str, quote: f64) -> f64 {
    if DIRECT_FX.contains(&ccy) { quote } else { 1.0 / quote }
}

/// (x - mean) / sample sd; None under 5 points or zero sd.
pub fn zscore(xs: &[f64], x: f64) -> Option<f64> {
    if xs.len() < 5 {
        return None;
    }
    let n = xs.len() as f64;
    let m = xs.iter().sum::<f64>() / n;
    let sd = (xs.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    (sd > 0.0).then(|| (x - m) / sd)
}

pub fn fair_future(spot: f64, r: f64, q: f64, t: f64) -> f64 {
    spot * ((r - q) * t).exp()
}

pub fn implied_financing(fut: f64, spot: f64, q: f64, t: f64) -> Option<f64> {
    (t > 0.0 && fut > 0.0 && spot > 0.0).then(|| (fut / spot).ln() / t + q)
}

/// Discount-basis T-bill yield to a continuous ACT/365 rate.
pub fn bill_to_cont(discount_yield: f64, days: i64) -> f64 {
    let price = 1.0 - discount_yield * days as f64 / 360.0;
    -price.ln() / (days as f64 / 365.0)
}

// ================================================================ OVDV: vol surface

pub fn interp(xs: &[f64], ys: &[f64], x: f64) -> Option<f64> {
    if xs.is_empty() || x < xs[0] || x > xs[xs.len() - 1] {
        return None;
    }
    for i in 1..xs.len() {
        if x <= xs[i] {
            let (x0, x1) = (xs[i - 1], xs[i]);
            return Some(ys[i - 1] + (ys[i] - ys[i - 1]) * if x1 > x0 { (x - x0) / (x1 - x0) } else { 0.0 });
        }
    }
    Some(ys[ys.len() - 1])
}

pub fn call_delta(s: f64, k: f64, t: f64, r: f64, q: f64, vol: f64) -> f64 {
    greeks(true, s, k, t, r, q, vol).delta
}

/// One expiry from OTM (strike, iv) points: cols are moneyness K/S-1, or call deltas when by_delta.
pub fn surface_row(points: &[(f64, f64)], s: f64, t: f64, r: f64, q: f64, cols: &[f64], by_delta: bool) -> Vec<Option<f64>> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if pts.len() < 2 {
        return vec![None; cols.len()];
    }
    if !by_delta {
        let xs: Vec<f64> = pts.iter().map(|p| p.0 / s - 1.0).collect();
        let ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
        return cols.iter().map(|c| interp(&xs, &ys, *c)).collect();
    }
    let mut xy: Vec<(f64, f64)> = pts.iter().rev().map(|&(k, v)| (call_delta(s, k, t, r, q, v), v)).collect();
    if xy.windows(2).any(|w| w[1].0 < w[0].0) {
        xy.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    }
    let (xs, ys): (Vec<f64>, Vec<f64>) = xy.into_iter().unzip();
    cols.iter().map(|c| interp(&xs, &ys, *c)).collect()
}

// ================================================================ CONE: realised-vol cone vs implied

/// Trading days of returns matching `dte` calendar days: round(dte × 252/365), halves up, at least 2.
pub fn cone_window(dte: i64) -> usize {
    ((dte.max(0) as f64 * 252.0 / 365.0 + 0.5) as usize).max(2)
}

/// p-quantile of sorted values, linear between ranks (numpy's default): rank p·(n − 1).
pub fn quantile(xs: &[f64], p: f64) -> f64 {
    let pos = p * (xs.len() - 1) as f64;
    let lo = pos as usize;
    let hi = (lo + 1).min(xs.len() - 1);
    xs[lo] + (xs[hi] - xs[lo]) * (pos - lo as f64)
}

/// Every rolling `window`-return realised vol over the closes, oldest first: the same numbers as
/// analytics::rolling_realised (returns of non-positive prices count as 0), from running sums so a
/// whole cone costs O(closes) per horizon.
pub fn rolling_rv(closes: &[f64], window: usize) -> Vec<f64> {
    if window < 2 || closes.len() <= window {
        return vec![];
    }
    let (mut s1, mut s2) = (vec![0.0; closes.len()], vec![0.0; closes.len()]);
    for i in 1..closes.len() {
        let (a, b) = (closes[i - 1], closes[i]);
        let r = if a > 0.0 && b > 0.0 { (b / a).ln() } else { 0.0 };
        s1[i] = s1[i - 1] + r;
        s2[i] = s2[i - 1] + r * r;
    }
    let n = window as f64;
    (window..closes.len())
        .map(|i| {
            let (a, b) = (s1[i] - s1[i - window], s2[i] - s2[i - window]);
            ((b - a * a / n) / (n - 1.0)).max(0.0).sqrt() * crate::analytics::TRADING_DAYS.sqrt()
        })
        .collect()
}

/// One horizon of the cone: the rolling RVs sorted, and the latest one.
#[derive(Clone, Debug)]
pub struct Cone {
    pub window: usize,
    pub sorted: Vec<f64>,
    pub now: f64,
}

impl Cone {
    pub fn new(closes: &[f64], window: usize) -> Option<Cone> {
        let mut v = rolling_rv(closes, window);
        let now = *v.last()?;
        v.sort_by(f64::total_cmp);
        Some(Cone { window, sorted: v, now })
    }
    pub fn q(&self, p: f64) -> f64 {
        quantile(&self.sorted, p)
    }
    pub fn min(&self) -> f64 {
        self.sorted[0]
    }
    pub fn max(&self) -> f64 {
        self.sorted[self.sorted.len() - 1]
    }
    /// How many windows are at or below v.
    pub fn at_or_below(&self, v: f64) -> usize {
        self.sorted.partition_point(|x| *x <= v)
    }
    /// Share of windows at or below iv, 0..1.
    pub fn rank(&self, iv: f64) -> f64 {
        self.at_or_below(iv) as f64 / self.sorted.len() as f64
    }
}

/// desk/rv/maths.py cone_card: the cone's numbers at one horizon, with IV's place in it.
#[derive(Clone, Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub struct ConeCard {
    pub n: usize,
    pub min: f64,
    pub p25: f64,
    pub med: f64,
    pub p75: f64,
    pub max: f64,
    pub now: f64,
    pub iv_pct: Option<f64>,
    pub iv_minus_med: Option<f64>,
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn cone_card(closes: &[f64], window: usize, iv: Option<f64>) -> Option<ConeCard> {
    let c = Cone::new(closes, window)?;
    let med = c.q(0.5);
    Some(ConeCard {
        n: c.sorted.len(),
        min: c.min(),
        p25: c.q(0.25),
        med,
        p75: c.q(0.75),
        max: c.max(),
        now: c.now,
        iv_pct: iv.map(|v| c.rank(v)),
        iv_minus_med: iv.map(|v| v - med),
    })
}

/// IV with one earnings day's variance taken out: (ev_move / √(2/π))² is the event variance
/// (EM's move is an expected absolute move); √((iv²t − that) / t). None when nothing is left.
pub fn ex_event_iv(iv: f64, t: f64, ev_move: Option<f64>) -> Option<f64> {
    let ev = ev_move?;
    if t <= 0.0 {
        return None;
    }
    let e = ev / (2.0 / std::f64::consts::PI).sqrt();
    let left = iv * iv * t - e * e;
    (left > 0.0).then(|| (left / t).sqrt())
}

// ================================================================ OSA: scenario analysis

#[derive(Clone, Debug, PartialEq)]
pub struct Leg {
    /// Contracts (options) or shares (stock); negative = short.
    pub qty: f64,
    /// 'C', 'P' or 'S'.
    pub kind: char,
    pub k: f64,
    pub t: f64,
    pub iv: f64,
    pub mult: f64,
}

pub fn leg_value(g: &Leg, s: f64, r: f64, q: f64, dvol: f64, dt: f64) -> f64 {
    if g.kind == 'S' {
        return g.qty * s;
    }
    g.qty * g.mult * bs_price(g.kind == 'C', s, g.k, (g.t - dt).max(0.0), r, q, (g.iv + dvol).max(1e-4))
}

pub fn scenario_grid(legs: &[Leg], s: f64, r: f64, q: f64, spot_moves: &[f64], vol_moves: &[f64], dt: f64) -> Vec<Vec<f64>> {
    let now: f64 = legs.iter().map(|g| leg_value(g, s, r, q, 0.0, 0.0)).sum();
    spot_moves
        .iter()
        .map(|m| vol_moves.iter().map(|dv| legs.iter().map(|g| leg_value(g, s * (1.0 + m), r, q, *dv, dt)).sum::<f64>() - now).collect())
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetGreeks {
    pub delta: f64,
    pub gamma: f64,
    pub vega: f64,
    pub theta: f64,
    pub dollar_delta: f64,
}

pub fn net_greeks(legs: &[Leg], s: f64, r: f64, q: f64) -> NetGreeks {
    let mut o = NetGreeks::default();
    for g in legs {
        if g.kind == 'S' {
            o.delta += g.qty;
            continue;
        }
        let gr = greeks(g.kind == 'C', s, g.k, g.t, r, q, g.iv);
        let m = g.qty * g.mult;
        o.delta += m * gr.delta;
        o.gamma += m * gr.gamma;
        o.vega += m * gr.vega;
        o.theta += m * gr.theta;
    }
    o.dollar_delta = o.delta * s;
    o
}

#[derive(Clone, Debug, PartialEq)]
pub struct PosLeg {
    pub qty: f64,
    pub kind: char,
    pub k: f64,
    /// ISO date; "" for stock.
    pub expiry: String,
}

const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

static RE_TOK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\s,]+").unwrap());
static RE_QTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[+-]?\d+(\.\d+)?$").unwrap());
static RE_SIGNED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[+-]\d+(\.\d+)?$").unwrap());
static RE_STRIKE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+(?:\.\d+)?)([CP]?)$").unwrap());
static RE_ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap());
static RE_DM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:(\d{1,2})([A-Z]{3})|([A-Z]{3})(\d{1,2}))$").unwrap());

/// "+1 215C 20NOV, -1 230C 20NOV", "-2 200P", "+100 S", "1 215 STRADDLE" -> (legs, tokens not understood).
pub fn parse_position(text: &str, expiries: &[String], default_expiry: &str) -> (Vec<PosLeg>, Vec<String>) {
    let up = text.to_uppercase();
    let toks: Vec<&str> = RE_TOK.find_iter(&up).map(|m| m.as_str()).collect();
    let (mut legs, mut bad) = (vec![], vec![]);
    let mut i = 0;
    while i < toks.len() {
        if !RE_QTY.is_match(toks[i]) {
            bad.push(toks[i].to_string());
            i += 1;
            continue;
        }
        let qty: f64 = toks[i].parse().unwrap_or(0.0);
        i += 1;
        let (mut kind, mut k, mut exp, mut straddle) = (None::<char>, 0.0, default_expiry.to_string(), false);
        while i < toks.len() && !RE_SIGNED.is_match(toks[i]) {
            let t = toks[i];
            let m = RE_STRIKE.captures(t);
            if matches!(t, "S" | "STK" | "STOCK" | "SH") {
                kind = Some('S');
            } else if matches!(t, "STRADDLE" | "STRAD") {
                straddle = true;
            } else if let Some(m) = m.as_ref().filter(|m| kind.is_none() && !(k != 0.0 && m[2].is_empty())) {
                k = m[1].parse().unwrap_or(0.0);
                kind = m[2].chars().next();
            } else if RE_ISO.is_match(t) && expiries.iter().any(|e| e == t) {
                exp = t.to_string();
            } else if let Some(dm) = RE_DM.captures(t) {
                let day: u32 = dm.get(1).or(dm.get(4)).map_or(0, |x| x.as_str().parse().unwrap_or(0));
                let mon_s = dm.get(2).or(dm.get(3)).map_or("", |x| x.as_str());
                let mon = MONTHS.iter().position(|m| *m == mon_s).map_or(0, |p| p as u32 + 1);
                let hit = expiries.iter().find(|e| e.len() >= 10 && e[8..10].parse::<u32>().ok() == Some(day) && e[5..7].parse::<u32>().ok() == Some(mon));
                match hit {
                    Some(e) => exp = e.clone(),
                    None => bad.push(t.to_string()),
                }
            } else {
                bad.push(t.to_string());
            }
            i += 1;
        }
        match kind {
            Some('S') => legs.push(PosLeg { qty, kind: 'S', k: 0.0, expiry: String::new() }),
            _ if straddle && k != 0.0 => {
                legs.push(PosLeg { qty, kind: 'C', k, expiry: exp.clone() });
                legs.push(PosLeg { qty, kind: 'P', k, expiry: exp });
            }
            Some(c @ ('C' | 'P')) if k != 0.0 => legs.push(PosLeg { qty, kind: c, k, expiry: exp }),
            _ => bad.push(format!("{}{}?", if qty >= 0.0 { "+" } else { "" }, crate::expr::fmt_g(qty))),
        }
    }
    (legs, bad)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn close(a: &Value, b: &Value, tol: f64) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => {
                let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
                (x - y).abs() <= tol * x.abs().max(y.abs()).max(1e-300) || (x - y).abs() < 1e-12
            }
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| close(p, q, tol)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w, tol))),
            _ => a == b,
        }
    }

    fn f(a: &Value, k: &str) -> f64 {
        a[k].as_f64().unwrap()
    }
    fn fv(a: &Value) -> Vec<f64> {
        a.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
    }
    fn of(a: &Value, k: &str) -> Option<f64> {
        a[k].as_f64()
    }
    fn leg(v: &Value) -> Leg {
        Leg { qty: f(v, "qty"), kind: v["kind"].as_str().unwrap().chars().next().unwrap(), k: f(v, "k"), t: f(v, "t"), iv: f(v, "iv"), mult: f(v, "mult") }
    }
    fn legs(v: &Value) -> Vec<Leg> {
        v.as_array().unwrap().iter().map(leg).collect()
    }

    fn run(c: &Value) -> Value {
        let a = &c["args"];
        let g = |gr: Greeks| json!({"delta": gr.delta, "gamma": gr.gamma, "vega": gr.vega, "theta": gr.theta});
        match c["fn"].as_str().unwrap() {
            "bs_price" => json!(bs_price(a["call"].as_bool().unwrap(), f(a, "s"), f(a, "k"), f(a, "t"), f(a, "r"), f(a, "q"), f(a, "vol"))),
            "bs_greeks" => g(greeks(a["call"].as_bool().unwrap(), f(a, "s"), f(a, "k"), f(a, "t"), f(a, "r"), f(a, "q"), f(a, "vol"))),
            "weighted_median" => {
                let pts: Vec<(f64, f64)> = a["pts"].as_array().unwrap().iter().map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect();
                json!(weighted_median(&pts))
            }
            "implied_forward" => {
                let q: Vec<[f64; 5]> = a["quotes"].as_array().unwrap().iter().map(|r| fv(r).try_into().unwrap()).collect();
                let p = implied_forward(f(a, "spot"), f(a, "r"), f(a, "t"), f(a, "q_div"), of(a, "atm_iv"), &q, 0);
                json!({"f": p.f, "basis_bp": p.basis_bp(), "q_impl": p.q_impl(), "borrow": p.borrow(), "carry_bp": p.carry_bp(),
                       "implied_spot": p.implied_spot(),
                       "rows": p.rows.iter().map(|r| json!({"k": r.k, "cm": r.cm, "pm": r.pm, "lo": r.lo, "mid": r.mid, "hi": r.hi, "near": r.near})).collect::<Vec<_>>(),
                       "breaks": p.breaks().iter().map(|(i, e)| json!({"k": p.rows[*i].k, "edge": e})).collect::<Vec<_>>()})
            }
            "straddle_move" => json!(straddle_move(f(a, "call_mid"), f(a, "put_mid"), f(a, "spot"))),
            "event_move" => json!(event_move(f(a, "iv_event"), f(a, "t_event"), of(a, "iv_base"))),
            "reaction" => json!(reaction(f(a, "prev_close"), f(a, "next_close"))),
            "reaction_window" => {
                let d: Vec<String> = a["dates"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
                json!(reaction_window(&d, a["event"].as_str().unwrap(), a["amc"].as_bool().unwrap()).map(|(x, y)| [x, y]))
            }
            "move_stats" => {
                let m = move_stats(&fv(&a["moves"]), of(a, "implied"));
                json!({"mean_abs": m.mean_abs, "median_abs": m.median_abs, "beat": m.beat, "n": m.n})
            }
            "premium_bp" => json!(premium_bp(f(a, "price"), f(a, "fair"))),
            "inav_proxy" => json!(inav_proxy(f(a, "nav_prev"), &fv(&a["weights"]), &fv(&a["rets"]))),
            "usd_per_local" => json!(usd_per_local(a["ccy"].as_str().unwrap(), f(a, "quote"))),
            "adr_parity" => json!(adr_parity(f(a, "home_px"), f(a, "ratio"), f(a, "usd_per_local"))),
            "zscore" => json!(zscore(&fv(&a["xs"]), f(a, "x"))),
            "bill_to_cont" => json!(bill_to_cont(f(a, "discount_yield"), a["days"].as_i64().unwrap())),
            "fair_future" => json!(fair_future(f(a, "spot"), f(a, "r"), f(a, "q"), f(a, "t"))),
            "implied_financing" => json!(implied_financing(f(a, "fut"), f(a, "spot"), f(a, "q"), f(a, "t"))),
            "interp" => json!(interp(&fv(&a["xs"]), &fv(&a["ys"]), f(a, "x"))),
            "call_delta" => json!(call_delta(f(a, "s"), f(a, "k"), f(a, "t"), f(a, "r"), f(a, "q"), f(a, "vol"))),
            "surface_row" => {
                let pts: Vec<(f64, f64)> = a["points"].as_array().unwrap().iter().map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect();
                json!(surface_row(&pts, f(a, "s"), f(a, "t"), f(a, "r"), f(a, "q"), &fv(&a["cols"]), a["by_delta"].as_bool().unwrap()))
            }
            "cone_window" => json!(cone_window(a["dte"].as_i64().unwrap())),
            "quantile" => json!(quantile(&fv(&a["xs"]), f(a, "p"))),
            "cone_card" => match cone_card(&fv(&a["closes"]), a["window"].as_u64().unwrap() as usize, of(a, "iv")) {
                None => Value::Null,
                Some(c) => json!({"n": c.n, "min": c.min, "p25": c.p25, "med": c.med, "p75": c.p75, "max": c.max, "now": c.now,
                                  "iv_pct": c.iv_pct, "iv_minus_med": c.iv_minus_med}),
            },
            "ex_event_iv" => json!(ex_event_iv(f(a, "iv"), f(a, "t"), of(a, "ev_move"))),
            "leg_value" => json!(leg_value(&leg(&a["leg"]), f(a, "s"), f(a, "r"), f(a, "q"), f(a, "dvol"), f(a, "dt"))),
            "scenario_grid" => json!(scenario_grid(&legs(&a["legs"]), f(a, "s"), f(a, "r"), f(a, "q"), &fv(&a["spot_moves"]), &fv(&a["vol_moves"]), of(a, "dt").unwrap_or(0.0))),
            "net_greeks" => {
                let n = net_greeks(&legs(&a["legs"]), f(a, "s"), f(a, "r"), f(a, "q"));
                json!({"delta": n.delta, "gamma": n.gamma, "vega": n.vega, "theta": n.theta, "dollar_delta": n.dollar_delta})
            }
            "parse_position" => {
                let ex: Vec<String> = a["expiries"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
                let (l, b) = parse_position(a["text"].as_str().unwrap(), &ex, a["default_expiry"].as_str().unwrap());
                json!({"legs": l.iter().map(|g| json!({"qty": g.qty, "kind": g.kind.to_string(), "k": g.k, "expiry": g.expiry})).collect::<Vec<_>>(), "bad": b})
            }
            other => panic!("no runner for {other}"),
        }
    }

    #[test]
    fn rv_maths_matches_python() {
        let mut n = 0;
        for name in ["fwd", "etf", "adr", "em", "fvd", "ovdv", "cone", "osa"] {
            let p = format!("{}/../tests/vectors_{name}.json", env!("CARGO_MANIFEST_DIR"));
            let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
            let tol = v["rel_tol"].as_f64().unwrap_or(1e-9);
            for c in v["cases"].as_array().unwrap() {
                let got = run(c);
                assert!(close(&got, &c["expect"], tol), "{name} {}\n got {got}\nwant {}", c["args"], c["expect"]);
                n += 1;
            }
        }
        assert!(n >= 80, "only {n} cases");
    }

    #[test]
    fn rolling_rv_is_the_two_pass_rv() {
        // running sums give analytics::rolling_realised's numbers, flat and zero prices included
        let mut closes: Vec<f64> = (0..300).map(|i| 100.0 * (0.02 * (i as f64 * 0.9).sin() + 0.0005 * i as f64).exp()).collect();
        closes[40] = closes[39];
        closes[90] = 0.0;
        for w in [2, 5, 21, 63, 252, 299] {
            let slow: Vec<f64> = crate::analytics::rolling_realised(&closes, w).into_iter().flatten().collect();
            let fast = rolling_rv(&closes, w);
            assert_eq!(slow.len(), fast.len(), "window {w}");
            for (a, b) in slow.iter().zip(&fast) {
                assert!((a - b).abs() <= 1e-9 * a.abs().max(1e-6), "window {w}: {a} vs {b}");
            }
        }
        assert!(rolling_rv(&closes, 300).is_empty());
        let c = Cone::new(&closes, 21).unwrap();
        assert_eq!(c.at_or_below(c.max()), c.sorted.len());
        assert_eq!(c.at_or_below(c.min() - 1.0), 0);
    }
}
