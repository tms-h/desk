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
    /// Per rate point, signed (calls up, puts down).
    pub rho: f64,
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
    let rho = k * t * dr * (if call { ncdf(d2) } else { -ncdf(-d2) }) / 100.0;
    Some(Greeks { delta, gamma, theta: theta / 365.0, vega, rho })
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
    /// Bid/ask spread in vol points (spread ÷ vega).
    pub spread_vol: Option<f64>,
    /// When `last` traded (unix seconds).
    pub last_t: Option<i64>,
    /// `iv` was solved from the last trade (markets shut, no quotes), not a mid.
    pub from_last: bool,
    /// The whole chain reports no open interest (Yahoo zeroes it out of hours): OI says nothing.
    pub no_oi: bool,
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
    /// Some bid or ask. Off-hours Yahoo zeroes both and sends placeholder IVs (0.00001, 0.0156, 0.125…).
    pub fn quoted(&self) -> bool {
        truthy(self.bid).or(truthy(self.ask)).is_some()
    }
    /// Yahoo's IV, only while the leg is quoted.
    pub fn yahoo_iv(&self) -> Option<f64> {
        self.yiv.filter(|_| self.quoted())
    }
    pub fn spread_pct(&self) -> Option<f64> {
        let m = truthy(self.mid())?;
        Some(self.spread()? / m)
    }
    /// Good enough to put on a smile: two-sided, not too wide, some open interest, solvable IV.
    pub fn usable(&self) -> bool {
        if self.from_last {
            return truthy(self.iv).is_some();
        }
        truthy(self.bid).is_some_and(|b| b > 0.0) && !self.wide && (self.no_oi || self.oi >= MIN_OI) && truthy(self.iv).is_some()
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
    /// Where the prices came from.
    pub quotes: Quotes,
}

/// Where a chain's prices came from. Out of US hours Yahoo zeroes every bid, ask and OI.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Quotes {
    /// Yahoo's quotes as fetched.
    #[default]
    Live,
    /// Two-sided quotes kept on disk from the last time they were live (unix seconds).
    Saved(i64),
    /// No quotes: IV from last trades in the session that closed at this time (unix seconds).
    Last(i64),
}

impl Chain {
    pub fn legs(&self) -> impl Iterator<Item = &Leg> {
        self.rows.iter().flat_map(|r| [r.call.as_ref(), r.put.as_ref()]).flatten()
    }
    /// A quarter of the legs with a bid or ask (shut, Yahoo keeps a stray few: ~1-8%).
    pub fn quoted(&self) -> bool {
        4 * self.legs().filter(|l| l.quoted()).count() >= self.legs().count().max(1)
    }
    pub fn has_oi(&self) -> bool {
        self.legs().any(|l| l.oi > 0)
    }
}

/// The US session whose prices are the latest: today once 09:30 ET has passed on a weekday, else the
/// previous weekday (holidays not handled). Returns (ET date, its 16:00 ET close as unix seconds).
pub fn last_session(now: DateTime<Utc>) -> (NaiveDate, i64) {
    let et = now.with_timezone(&ET);
    let weekday = |d: NaiveDate| !matches!(d.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun);
    let mut d = et.date_naive();
    if !(weekday(d) && et.time() >= chrono::NaiveTime::from_hms_opt(9, 30, 0).unwrap()) {
        d -= chrono::Duration::days(1);
        while !weekday(d) {
            d -= chrono::Duration::days(1);
        }
    }
    let close = ET.with_ymd_and_hms(d.year(), d.month(), d.day(), 16, 0, 0).earliest().map(|c| c.timestamp()).unwrap_or(0);
    (d, close)
}

/// Did a trade at `t` (unix seconds) happen on the ET date `session`?
pub fn traded_in(t: Option<i64>, session: NaiveDate) -> bool {
    t.and_then(|t| DateTime::from_timestamp(t, 0)).is_some_and(|d| d.with_timezone(&ET).date_naive() == session)
}

/// Markets shut, no quotes: solve each OTM leg's IV from its last trade, but only a trade from
/// `session` (older lasts stay blank), and give the ITM leg that IV by parity. The caller sets spot
/// to that session's close and `t` from it. Legs are flagged `from_last`; they are never mids.
pub fn enrich_last(ch: &mut Chain, session: NaiveDate) {
    let (s, t, r, q) = (ch.spot, ch.t, ch.r, ch.q);
    for row in ch.rows.iter_mut() {
        let k = row.strike;
        let otm_call = k >= s;
        let (otm, itm) = if otm_call { (&mut row.call, &mut row.put) } else { (&mut row.put, &mut row.call) };
        let mut iv = None;
        if let Some(o) = otm.as_mut() {
            if let Some(px) = truthy(o.last).filter(|_| traded_in(o.last_t, session)) {
                iv = implied_vol(otm_call, px, s, k, t, r, q).filter(|v| 0.01 < *v && *v < 5.0);
            }
            o.iv = iv;
            o.from_last = iv.is_some();
        }
        if let Some(i) = itm.as_mut() {
            i.iv = iv;
            i.parity = iv.is_some();
            i.from_last = iv.is_some();
        }
        for (call, leg) in [(true, &mut row.call), (false, &mut row.put)] {
            let Some(leg) = leg.as_mut() else { continue };
            (leg.delta, leg.gamma) = match leg.iv {
                Some(v) => {
                    let (d, g) = bs_greeks(call, s, k, t, r, q, v);
                    (Some(d), Some(g))
                }
                None => (None, None),
            };
        }
    }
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
/// calls at or above) and give the ITM leg that same IV, flagged `parity`. Mids only; with no
/// quotes see `enrich_last`.
pub fn enrich(ch: &mut Chain) {
    let (s, t, r, q) = (ch.spot, ch.t, ch.r, ch.q);
    let no_oi = !ch.has_oi();
    for row in ch.rows.iter_mut() {
        for leg in [&mut row.call, &mut row.put].into_iter().flatten() {
            leg.no_oi = no_oi;
        }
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
            let vol = truthy(leg.iv).or(leg.yahoo_iv());
            if let Some(vol) = vol.filter(|v| 0.01 < *v && *v < 5.0) {
                let (d, g) = bs_greeks(call, s, k, t, r, q, vol);
                leg.delta = Some(d);
                leg.gamma = Some(g);
                let vega = g * s * s * vol * t / 100.0;
                leg.spread_vol = leg.spread().filter(|_| vega > 0.0).map(|sp| sp / vega);
                leg.wide = leg.spread_vol.is_some_and(|sv| sv > MAX_SPREAD_VOL);
            }
        }
        let otm_wide = if otm_call { row.call.as_ref() } else { row.put.as_ref() }.is_some_and(|l| l.wide);
        let itm = if otm_call { &mut row.put } else { &mut row.call };
        if otm_wide && let Some(i) = itm.as_mut() {
            i.wide = true;
        }
    }
}

/// 0..1 tint for a spread of `sv` vol points: 0 at 1 point or tighter, 1 at MAX_SPREAD_VOL (log scale).
pub fn spread_heat(sv: Option<f64>) -> f64 {
    match sv {
        Some(v) if v > 1.0 => (v.ln() / MAX_SPREAD_VOL.ln()).min(1.0),
        _ => 0.0,
    }
}

/// (bid IV, ask IV): each side of the quote solved on its own; None where it has no price or no IV.
pub fn quote_ivs(ch: &Chain, row: &Row, call: bool) -> (Option<f64>, Option<f64>) {
    let Some(leg) = row.leg(call) else { return (None, None) };
    let iv = |p: Option<f64>| truthy(p).and_then(|p| implied_vol(call, p, ch.spot, row.strike, ch.t, ch.r, ch.q));
    (iv(leg.bid), iv(leg.ask))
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

/// One quoted IV behind the fitted smile.
#[derive(Clone, Debug, PartialEq)]
pub struct SmilePt {
    pub strike: f64,
    pub iv: f64,
    /// The leg it was solved from.
    pub call: bool,
    pub w: f64,
}

/// Weighted least-squares polynomial smile in standardised moneyness z = ln(K/S) / (atm·√t).
#[derive(Clone, Debug)]
pub struct SmileFit {
    pub pts: Vec<SmilePt>,
    coef: Vec<f64>,
    spot: f64,
    scale: f64,
}

/// Both legs are fitted within this many standard deviations of spot; OTM only beyond.
const BLEND_Z: f64 = 1.0;
/// Vol points added to every leg's bid/ask width in vol, so tight quotes do not swamp the rest.
const W_FLOOR_VOL: f64 = 1.0;

impl SmileFit {
    pub fn z(&self, k: f64) -> f64 {
        (k / self.spot).ln() / self.scale
    }
    pub fn iv_z(&self, z: f64) -> f64 {
        self.coef.iter().rev().fold(0.0, |acc, c| acc * z + c)
    }
    pub fn iv(&self, k: f64) -> f64 {
        self.iv_z(self.z(k))
    }
    pub fn atm(&self) -> f64 {
        self.coef[0]
    }
    /// Strike range the quotes cover; the curve is not drawn beyond it.
    pub fn range(&self) -> (f64, f64) {
        let ks = self.pts.iter().map(|p| p.strike);
        (ks.clone().fold(f64::INFINITY, f64::min), ks.fold(f64::NEG_INFINITY, f64::max))
    }
}

/// Weighted least squares for a polynomial of degree `deg` (normal equations, partial pivoting).
fn polyfit(xs: &[f64], ys: &[f64], ws: &[f64], deg: usize) -> Option<Vec<f64>> {
    let n = deg + 1;
    let mut a = vec![vec![0.0; n + 1]; n];
    for ((&x, &y), &w) in xs.iter().zip(ys).zip(ws) {
        let pw: Vec<f64> = (0..n).map(|i| x.powi(i as i32)).collect();
        for i in 0..n {
            for j in 0..n {
                a[i][j] += w * pw[i] * pw[j];
            }
            a[i][n] += w * pw[i] * y;
        }
    }
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, p);
        let pivot = a[c].clone();
        for (r, row) in a.iter_mut().enumerate() {
            if r != c {
                let f = row[c] / pivot[c];
                for (x, p) in row.iter_mut().zip(&pivot).skip(c) {
                    *x -= f * p;
                }
            }
        }
    }
    Some((0..n).map(|i| a[i][n] / a[i][i]).collect())
}

/// The smile a trader reads: every usable OTM leg, plus the ITM leg near spot (its own IV, so puts
/// and calls are blended where both trade), weighted by open interest over bid/ask width in vol;
/// fitted with a cubic (quadratic when thin) in standardised moneyness, then refitted twice with
/// outliers down-weighted (Huber). None below four clean strikes.
pub fn smile_fit(ch: &Chain) -> Option<SmileFit> {
    let (s, t) = (ch.spot, ch.t);
    if s <= 0.0 || t <= 0.0 {
        return None;
    }
    let atm0 = truthy(atm_iv(ch)).unwrap_or(0.5);
    let scale = atm0 * t.sqrt();
    let band = (4.0 * scale).clamp(0.1, 0.6);
    let mut pts = vec![];
    for row in &ch.rows {
        let k = row.strike;
        if (k / s - 1.0).abs() > band {
            continue;
        }
        let z = (k / s).ln() / scale;
        for call in [true, false] {
            let otm = call == (k >= s);
            let Some(leg) = row.leg(call) else { continue };
            if !otm && z.abs() > BLEND_Z {
                continue;
            }
            let iv = if otm {
                if !leg.usable() {
                    continue;
                }
                leg.iv
            } else {
                let ok = truthy(leg.bid).is_some_and(|b| b > 0.0) && (leg.no_oi || leg.oi >= MIN_OI);
                leg.mid().filter(|_| ok).and_then(|m| implied_vol(call, m, s, k, t, ch.r, ch.q))
            };
            let Some(iv) = iv.filter(|v| 0.01 < *v && *v < 5.0) else { continue };
            let (_, g) = bs_greeks(call, s, k, t, ch.r, ch.q, iv);
            let vega = g * s * s * iv * t / 100.0;
            let w = if leg.from_last {
                // a last trade: no width to weigh by, so volume and a flat 3-vol-point doubt
                (2.0 + leg.vol as f64).ln() / (3.0 + W_FLOOR_VOL)
            } else {
                let Some(sv) = leg.spread().filter(|_| vega > 0.0).map(|sp| sp / vega) else { continue };
                if sv > MAX_SPREAD_VOL {
                    continue;
                }
                (2.0 + leg.oi as f64).ln() / (sv + W_FLOOR_VOL)
            };
            pts.push(SmilePt { strike: k, iv, call, w });
        }
    }
    let strikes = {
        let mut v: Vec<u64> = pts.iter().map(|p| p.strike.to_bits()).collect();
        v.dedup();
        v.len()
    };
    if strikes < 4 {
        return None;
    }
    let deg = if strikes >= 8 { 3 } else { 2 };
    let zs: Vec<f64> = pts.iter().map(|p| (p.strike / s).ln() / scale).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p.iv).collect();
    let mut ws: Vec<f64> = pts.iter().map(|p| p.w).collect();
    let mut coef = polyfit(&zs, &ys, &ws, deg)?;
    for _ in 0..2 {
        let fit = SmileFit { pts: vec![], coef: coef.clone(), spot: s, scale };
        let res: Vec<f64> = zs.iter().zip(&ys).map(|(z, y)| (y - fit.iv_z(*z)).abs()).collect();
        let mut sorted = res.clone();
        sorted.sort_by(f64::total_cmp);
        let c = (1.5 * sorted[sorted.len() / 2]).max(0.003);
        ws = pts.iter().zip(&res).map(|(p, r)| p.w * (c / r.max(1e-12)).min(1.0)).collect();
        coef = polyfit(&zs, &ys, &ws, deg)?;
    }
    if coef.iter().any(|c| !c.is_finite()) {
        return None;
    }
    Some(SmileFit { pts, coef, spot: s, scale })
}

/// ATM IV off the fitted smile, else the strike-interpolated one.
pub fn fit_atm(ch: &Chain) -> Option<f64> {
    smile_fit(ch).map(|f| f.atm()).filter(|v| *v > 0.0).or_else(|| atm_iv(ch))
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
    let mut ch = Chain { symbol: symbol.into(), expiry, spot, r: 0.04, q: 0.005, t, rows, quotes: Quotes::Live };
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
            close(full.map(|g| g.rho), f(&c["full"]["rho"]), &format!("rho {tag}"));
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
                quotes: Quotes::Live,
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
                close(leg.spread_vol, f(&w["spread_vol"]), &format!("{tag} spread_vol"));
                let (biv, aiv) = quote_ivs(ch, row, call);
                close(biv, f(&w["bid_iv"]), &format!("{tag} bid_iv"));
                close(aiv, f(&w["ask_iv"]), &format!("{tag} ask_iv"));
                close(Some(spread_heat(leg.spread_vol)), f(&w["heat"]), &format!("{tag} heat"));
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

    // ---- fitted smile

    const T30: f64 = 30.0 / 365.0;

    /// The smile the synthetic chains are priced off: skewed, curved, 30% at the money.
    fn true_vol(k: f64) -> f64 {
        let z = (k / 100.0).ln() / (0.3 * T30.sqrt());
        0.30 - 0.03 * z + 0.01 * z * z
    }

    fn leg_at(call: bool, k: f64, vol: f64) -> Leg {
        let p = bs_price(call, 100.0, k, T30, 0.04, 0.0, vol);
        let half = (0.005 * p).max(0.01);
        Leg { bid: Some(p - half), ask: Some(p + half), oi: 500, ..Default::default() }
    }

    /// Strikes 80..120 by 2.5; `bump(i, call)` adds vol to that leg's price.
    fn synth(bump: impl Fn(usize, bool) -> f64) -> Chain {
        let rows = (0..17)
            .map(|i| {
                let k = 80.0 + 2.5 * i as f64;
                let v = true_vol(k);
                Row { strike: k, call: Some(leg_at(true, k, v + bump(i, true))), put: Some(leg_at(false, k, v + bump(i, false))) }
            })
            .collect();
        let mut ch = Chain {
            symbol: "X".into(),
            expiry: NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(),
            spot: 100.0,
            r: 0.04,
            q: 0.0,
            t: T30,
            rows,
            quotes: Quotes::Live,
        };
        enrich(&mut ch);
        ch
    }

    #[test]
    fn polyfit_recovers_a_cubic() {
        let xs: Vec<f64> = (0..12).map(|i| i as f64 * 0.5 - 3.0).collect();
        let ys: Vec<f64> = xs.iter().map(|x| 0.4 - 0.05 * x + 0.02 * x * x - 0.003 * x * x * x).collect();
        let c = polyfit(&xs, &ys, &vec![1.0; xs.len()], 3).unwrap();
        for (got, want) in c.iter().zip([0.4, -0.05, 0.02, -0.003]) {
            assert!((got - want).abs() < 1e-9, "{c:?}");
        }
    }

    #[test]
    fn clean_chain_fit_matches_the_true_smile() {
        let fit = smile_fit(&synth(|_, _| 0.0)).unwrap();
        for k in [85.0, 92.5, 100.0, 107.5, 115.0] {
            assert!((fit.iv(k) - true_vol(k)).abs() < 0.003, "{k}: {} vs {}", fit.iv(k), true_vol(k));
        }
        assert!((fit.atm() - 0.30).abs() < 0.002, "atm {}", fit.atm());
    }

    #[test]
    fn jitter_is_smoothed_not_followed() {
        // ±2.5 vol points strike to strike, the weekend-close pattern
        let ch = synth(|i, _| if i % 2 == 0 { 0.025 } else { -0.025 });
        let fit = smile_fit(&ch).unwrap();
        for k in [85.0, 95.0, 100.0, 105.0, 115.0] {
            assert!((fit.iv(k) - true_vol(k)).abs() < 0.01, "{k}: {} vs {}", fit.iv(k), true_vol(k));
        }
    }

    #[test]
    fn one_bad_strike_does_not_bend_the_curve() {
        let ch = synth(|i, _| if i == 6 { 0.15 } else { 0.0 });
        let fit = smile_fit(&ch).unwrap();
        assert!((fit.iv(95.0) - true_vol(95.0)).abs() < 0.005, "{}", fit.iv(95.0));
    }

    #[test]
    fn puts_and_calls_blend_at_spot() {
        // OTM puts quoted 2 vol points low, calls 2 high: the curve sits between, with both legs
        // near spot in the fit and no jump at the money
        let ch = synth(|_, call| if call { 0.02 } else { -0.02 });
        let fit = smile_fit(&ch).unwrap();
        let at_100: Vec<bool> = fit.pts.iter().filter(|p| p.strike == 100.0).map(|p| p.call).collect();
        assert_eq!(at_100.len(), 2, "both legs at the money");
        assert!(fit.pts.iter().any(|p| p.strike == 97.5 && p.call), "ITM call near spot is blended");
        assert!(!fit.pts.iter().any(|p| p.strike == 80.0 && p.call), "deep ITM call is not");
        assert!((fit.atm() - 0.30).abs() < 0.01, "atm {}", fit.atm());
        assert!((fit.iv(99.9) - fit.iv(100.1)).abs() < 0.001);
        assert_eq!(fit_atm(&ch), Some(fit.atm()));
    }

    #[test]
    fn zero_quotes_ignore_yahoo_placeholder_iv() {
        // off-hours Yahoo: bid = ask = 0, placeholder IVs, last still real
        let mut ch = synth(|_, _| 0.0);
        for row in ch.rows.iter_mut() {
            for (leg, yiv) in [(row.call.as_mut(), 0.0156), (row.put.as_mut(), 0.125)] {
                let l = leg.unwrap();
                // traded Friday 15:00 ET
                *l = Leg { bid: Some(0.0), ask: Some(0.0), last: l.mid(), last_t: Some(1_760_641_200), oi: 500, yiv: Some(yiv), ..Default::default() };
            }
        }
        enrich(&mut ch);
        for row in &ch.rows {
            for leg in [row.call.as_ref(), row.put.as_ref()].into_iter().flatten() {
                assert_eq!((leg.iv, leg.delta, leg.gamma), (None, None, None), "{}", row.strike);
            }
        }
        assert!(atm_iv(&ch).is_none() && smile_fit(&ch).is_none());
        assert!(!ch.quoted());
        // nothing remembered: IV and greeks off the last trade, when it is from the session
        enrich_last(&mut ch, NaiveDate::from_ymd_opt(2025, 10, 16).unwrap());
        let atm = &ch.rows[8];
        assert!((atm.call.as_ref().unwrap().iv.unwrap() - true_vol(100.0)).abs() < 1e-3);
        assert!(atm.put.as_ref().unwrap().parity && atm.call.as_ref().unwrap().delta.is_some_and(|d| (0.4..0.6).contains(&d)));
    }

    #[test]
    fn too_few_strikes_is_none() {
        let mut ch = synth(|_, _| 0.0);
        ch.rows.retain(|r| (97.5..=102.5).contains(&r.strike));
        assert!(smile_fit(&ch).is_none());
        assert!(fit_atm(&ch).is_some(), "falls back to the strike-interpolated ATM");
    }
}
