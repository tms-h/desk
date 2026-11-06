//! `desk-rs serve`: http://127.0.0.1:8050 (finance.localhost through Caddy), one page plus
//! `/api/portfolio`. Holdings come from moomoo's OpenD through desk's read-only client
//! ([`crate::moomoo::account`]); every holding is priced from Yahoo the way the rest of desk is.
//!
//! All money is in AUD: USD and HKD convert at Yahoo's AUDUSD=X and AUDHKD=X. History stats replay
//! today's holdings over the last year of Yahoo daily closes ("today's weights replayed"), because
//! the real account curve only exists from the day `serve` started writing it (table `nav` in
//! iv.sqlite; the page says how many days it holds).
//!
//! The maths ([`build`]) is pure: holdings + market data in, one JSON object out, so the sample
//! portfolio (`--demo`, `?demo=1`) and the tests run the same code with no network.
use crate::live::Yahoo;
use crate::moomoo::{self, Fail};
use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 8050;
const PAGE: &str = include_str!("finance.html");
/// Trading days in the stats window (1 year) and the annualisation factor.
const DAYS: usize = 252;
const ANN: f64 = 252.0;
/// A good snapshot is reused this long; an offline answer only briefly, so a restarted OpenD shows fast.
const TTL_OK: Duration = Duration::from_secs(60);
const TTL_FAIL: Duration = Duration::from_secs(8);
/// Days of real account curve before its own vol and drawdown are shown.
pub const REAL_MIN_DAYS: usize = 20;

pub const BENCH_US: &str = "SPY";
pub const BENCH_AU: &str = "^AXJO";
pub const FX_USD: &str = "AUDUSD=X";
pub const FX_HKD: &str = "AUDHKD=X";
pub const RF_SYM: &str = "^IRX";

pub use crate::holdings::{Holding, holding_from};

// ================================================================ market data

/// Everything [`build`] needs that isn't the account.
#[derive(Clone, Debug, Default)]
pub struct Mkt {
    /// Yahoo symbol → (last, previous close).
    pub px: HashMap<String, (f64, f64)>,
    /// Yahoo symbol → daily (date, adjusted close), oldest first. Holdings, benchmarks and FX.
    pub hist: HashMap<String, Vec<(NaiveDate, f64)>>,
    /// Yahoo symbol → sector (stocks) or fund category (ETFs).
    pub group: HashMap<String, String>,
    /// Risk-free rate, annual decimal.
    pub rf: f64,
    pub rf_src: String,
    /// When the prices were fetched (local time text).
    pub asof: String,
}

impl Mkt {
    /// AUD per one unit of `ccy` now, and its symbol.
    pub fn fx(&self, ccy: &str) -> f64 {
        let inv = |s: &str| self.px.get(s).map(|x| x.0).filter(|x| *x > 0.0).map_or(f64::NAN, |x| 1.0 / x);
        match ccy {
            "AUD" => 1.0,
            "USD" => inv(FX_USD),
            "HKD" => inv(FX_HKD),
            _ => f64::NAN,
        }
    }
    fn fx_sym(ccy: &str) -> Option<&'static str> {
        match ccy {
            "USD" => Some(FX_USD),
            "HKD" => Some(FX_HKD),
            _ => None,
        }
    }
}

/// The account side: holdings and cash (AUD) per currency, plus moomoo's own total for a check.
#[derive(Clone, Debug, Default)]
pub struct Book {
    pub holdings: Vec<Holding>,
    /// (currency, cash in that currency).
    pub cash: Vec<(String, f64)>,
    /// moomoo's own total assets, in AUD when it gave AUD.
    pub broker_total_aud: Option<f64>,
    pub notes: Vec<String>,
}

pub fn book_from(acc: &moomoo::Account) -> Book {
    let holdings = acc.positions.iter().map(|(m, p)| holding_from(*m, p)).collect();
    let mut cash: BTreeMap<String, f64> = BTreeMap::new();
    let mut total = Some(0.0);
    for f in &acc.funds {
        if f.cash_by_ccy.is_empty() {
            *cash.entry(moomoo::ccy_name(f.currency).to_string()).or_default() += f.cash;
        } else {
            for (c, v) in &f.cash_by_ccy {
                *cash.entry(moomoo::ccy_name(*c).to_string()).or_default() += v;
            }
        }
        total = match (total, f.currency) {
            (Some(t), moomoo::CCY_AUD) => Some(t + f.total),
            _ => None,
        };
    }
    let mut notes = acc.notes.clone();
    if acc.funds.is_empty() {
        notes.push("no funds reply: cash counted as 0".into());
        total = None;
    }
    Book { holdings, cash: cash.into_iter().filter(|x| x.1.abs() > 0.005).collect(), broker_total_aud: total, notes }
}

// ================================================================ maths (pure)

pub fn mean(x: &[f64]) -> f64 {
    if x.is_empty() { f64::NAN } else { x.iter().sum::<f64>() / x.len() as f64 }
}

/// Sample covariance (n − 1).
pub fn cov(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    if n < 2 {
        return f64::NAN;
    }
    let (ma, mb) = (mean(&a[..n]), mean(&b[..n]));
    (0..n).map(|i| (a[i] - ma) * (b[i] - mb)).sum::<f64>() / (n - 1) as f64
}

pub fn sd(a: &[f64]) -> f64 {
    cov(a, a).sqrt()
}

pub fn corr(a: &[f64], b: &[f64]) -> f64 {
    cov(a, b) / (sd(a) * sd(b))
}

/// Historical VaR and expected shortfall at `level` (0.95) as positive loss fractions: VaR = minus
/// the k-th worst return with k = floor(n × (1 − level)), at least 1; ES = minus the mean of the k
/// worst. Also returns k.
pub fn var_es(r: &[f64], level: f64) -> (f64, f64, usize) {
    let mut s: Vec<f64> = r.iter().copied().filter(|x| x.is_finite()).collect();
    if s.is_empty() {
        return (f64::NAN, f64::NAN, 0);
    }
    s.sort_by(|a, b| a.total_cmp(b));
    let k = ((s.len() as f64 * (1.0 - level)).floor() as usize).max(1);
    (-s[k - 1], -mean(&s[..k]), k)
}

/// Max drawdown of a value curve: (depth as a positive fraction, peak index, trough index).
pub fn max_drawdown(curve: &[f64]) -> (f64, usize, usize) {
    let (mut peak, mut pi, mut best) = (f64::MIN, 0, (0.0, 0, 0));
    for (i, &v) in curve.iter().enumerate() {
        if v > peak {
            peak = v;
            pi = i;
        }
        let dd = 1.0 - v / peak;
        if dd > best.0 {
            best = (dd, pi, i);
        }
    }
    best
}

/// Euler risk shares: w_i (Σw)_i / wᵀΣw. They sum to 1 (cash, with no risk, gets 0).
pub fn risk_shares(w: &[f64], cov: &[Vec<f64>]) -> Vec<f64> {
    let sw: Vec<f64> = (0..w.len()).map(|i| (0..w.len()).map(|j| cov[i][j] * w[j]).sum()).collect();
    let var: f64 = (0..w.len()).map(|i| w[i] * sw[i]).sum();
    (0..w.len()).map(|i| w[i] * sw[i] / var).collect()
}

/// 1 / Σ s_i² over shares normalised to sum to 1: how many equal holdings the book behaves like.
pub fn effective_n(w: &[f64]) -> f64 {
    let t: f64 = w.iter().map(|x| x.abs()).sum();
    1.0 / w.iter().map(|x| (x.abs() / t).powi(2)).sum::<f64>()
}

/// Put every series on one calendar: the union of their dates over the last `days`+1 dates on which
/// all of them already have a price, each carried forward over days its market was shut.
pub fn align(series: &[&[(NaiveDate, f64)]], days: usize) -> (Vec<NaiveDate>, Vec<Vec<f64>>) {
    if series.is_empty() || series.iter().any(|s| s.is_empty()) {
        return (vec![], vec![]);
    }
    let start = series.iter().map(|s| s[0].0).max().unwrap();
    let mut cal: Vec<NaiveDate> = series.iter().flat_map(|s| s.iter().map(|x| x.0)).filter(|d| *d >= start).collect();
    cal.sort();
    cal.dedup();
    let cal: Vec<NaiveDate> = cal[cal.len().saturating_sub(days + 1)..].to_vec();
    let cols = series
        .iter()
        .map(|s| {
            let mut j = 0;
            let mut last = f64::NAN;
            cal.iter()
                .map(|d| {
                    while j < s.len() && s[j].0 <= *d {
                        last = s[j].1;
                        j += 1;
                    }
                    last
                })
                .collect()
        })
        .collect();
    (cal, cols)
}

/// Returns over non-overlapping 5-day steps ending on the last day (oldest first).
pub fn weekly(p: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..p.len()).rev().step_by(5).collect();
    idx.reverse();
    idx.windows(2).map(|w| p[w[1]] / p[w[0]] - 1.0).collect()
}

fn rets(p: &[f64]) -> Vec<f64> {
    p.windows(2).map(|w| w[1] / w[0] - 1.0).collect()
}

/// A number for the page: 9 significant digits (enough for every worked line), null when undefined.
fn r4(x: f64) -> Value {
    if x.is_finite() { json!(format!("{x:.8e}").parse::<f64>().unwrap_or(x)) } else { Value::Null }
}

/// The whole page's numbers. `sample` = the demo book (the page says SAMPLE).
pub fn build(book: &Book, mkt: &Mkt, real: &[(NaiveDate, f64)], sample: bool) -> Value {
    struct Row<'a> {
        h: &'a Holding,
        last: f64,
        prev: f64,
        fx: f64,
        value: f64,
        priced_by: &'static str,
    }
    let mut rows: Vec<Row> = vec![];
    let mut notes = book.notes.clone();
    for h in &book.holdings {
        let fx = mkt.fx(h.ccy);
        let (last, prev, by) = match mkt.px.get(&h.ysym) {
            Some(&(l, p)) if l > 0.0 && !h.option => (l, if p > 0.0 { p } else { l }, "Yahoo"),
            _ => (h.broker_px, h.broker_px, "moomoo"),
        };
        let mult = if h.option { 100.0 } else { 1.0 };
        if by == "moomoo" {
            notes.push(format!("{}: no Yahoo price, moomoo's {} used", h.code, last));
        }
        rows.push(Row { h, last, prev, fx, value: h.qty * last * mult * fx, priced_by: by });
    }
    rows.sort_by(|a, b| b.value.total_cmp(&a.value));
    let cash_aud: f64 = book.cash.iter().map(|(c, v)| v * mkt.fx(c)).filter(|x| x.is_finite()).sum();
    let invested: f64 = rows.iter().map(|r| r.value).filter(|x| x.is_finite()).sum();
    let nav = invested + cash_aud;

    // ---- history: holdings with daily closes, in AUD, on one calendar with both benchmarks
    let fx_hist = |ccy: &str| Mkt::fx_sym(ccy).and_then(|s| mkt.hist.get(s));
    let risky: Vec<&Row> = rows.iter().filter(|r| !r.h.option && mkt.hist.get(&r.h.ysym).is_some_and(|v| v.len() > 30)).collect();
    for r in rows.iter().filter(|r| !risky.iter().any(|x| std::ptr::eq(*x, *r))) {
        notes.push(format!("{}: no daily history, left out of risk stats", r.h.code));
    }
    let mut series: Vec<&[(NaiveDate, f64)]> = risky.iter().map(|r| mkt.hist[&r.h.ysym].as_slice()).collect();
    let n_h = series.len();
    let empty = vec![];
    let bus = mkt.hist.get(BENCH_US).unwrap_or(&empty);
    let bau = mkt.hist.get(BENCH_AU).unwrap_or(&empty);
    let fxu = mkt.hist.get(FX_USD).unwrap_or(&empty);
    let fxh = mkt.hist.get(FX_HKD).unwrap_or(&empty);
    series.extend([bus.as_slice(), bau.as_slice(), fxu.as_slice(), fxh.as_slice()]);
    let have_hist = n_h > 0 && series.iter().all(|s| s.len() > 30);
    let (cal, cols) = if have_hist { align(&series, DAYS) } else { (vec![], vec![]) };
    let aud = |col: &[f64], ccy: &str| -> Vec<f64> {
        let fxc: Option<&Vec<f64>> = match ccy {
            "USD" => Some(&cols[n_h + 2]),
            "HKD" => Some(&cols[n_h + 3]),
            _ => None,
        };
        col.iter().enumerate().map(|(t, p)| fxc.map_or(*p, |f| p / f[t])).collect()
    };
    let _ = fx_hist;
    let mut stats = json!(null);
    let mut per: Vec<Value> = vec![Value::Null; rows.len()];
    let mut corr_out = json!(null);
    if cal.len() > 40 {
        let r_h: Vec<Vec<f64>> = risky.iter().enumerate().map(|(i, r)| rets(&aud(&cols[i], r.h.ccy))).collect();
        let r_us = rets(&aud(&cols[n_h], "USD"));
        let r_au = rets(&cols[n_h + 1]);
        let w: Vec<f64> = risky.iter().map(|r| r.value / nav).collect();
        let t = r_us.len();
        let rp: Vec<f64> = (0..t).map(|k| (0..n_h).map(|i| w[i] * r_h[i][k]).sum()).collect();
        // co-movement (covariance, beta, correlation) on weekly returns: ASX and HK close before New
        // York opens, so same-day daily returns miss most of the link between markets
        let p_h: Vec<Vec<f64>> = risky.iter().enumerate().map(|(i, r)| aud(&cols[i], r.h.ccy)).collect();
        let wk = |p: &[f64]| weekly(p);
        let w_h: Vec<Vec<f64>> = p_h.iter().map(|p| wk(p)).collect();
        let w_us = wk(&aud(&cols[n_h], "USD"));
        let w_au = wk(&cols[n_h + 1]);
        let tw = w_us.len();
        let wp: Vec<f64> = (0..tw).map(|k| (0..n_h).map(|i| w[i] * w_h[i][k]).sum()).collect();
        let c: Vec<Vec<f64>> = (0..n_h).map(|i| (0..n_h).map(|j| cov(&w_h[i], &w_h[j])).collect()).collect();
        let rs = risk_shares(&w, &c);
        let (sd_d, mu_d) = (sd(&rp), mean(&rp));
        let vol = sd_d * ANN.sqrt();
        let rf_d = mkt.rf / ANN;
        let down: Vec<f64> = rp.iter().map(|x| (x - rf_d).min(0.0)).collect();
        let dd_d = (down.iter().map(|x| x * x).sum::<f64>() / t as f64).sqrt();
        let mut curve = vec![1.0];
        for x in &rp {
            curve.push(curve.last().unwrap() * (1.0 + x));
        }
        let (mdd, pk, tr) = max_drawdown(&curve);
        let (var, es, k) = var_es(&rp, 0.95);
        let idx = |r: &[f64]| {
            let mut v = vec![100.0];
            for x in r {
                v.push(v.last().unwrap() * (1.0 + x));
            }
            v
        };
        let sum_ws: f64 = risky.iter().enumerate().map(|(i, _)| w[i] * sd(&r_h[i])).sum();
        // the same book measured in US$: each A$ price × AUDUSD on the day (cash stays at 0 return
        // in either unit); the gap to the A$ return is the FX effect of holding mostly US$ assets
        let fx_us = &cols[n_h + 2];
        let r_hu: Vec<Vec<f64>> = (0..n_h).map(|i| rets(&aud(&cols[i], risky[i].h.ccy).iter().zip(fx_us).map(|(p, f)| p * f).collect::<Vec<_>>())).collect();
        let rpu: Vec<f64> = (0..t).map(|k| (0..n_h).map(|i| w[i] * r_hu[i][k]).sum()).collect();
        let curve_u: f64 = rpu.iter().fold(1.0, |c, x| c * (1.0 + x));
        let (sd_u, mu_u) = (sd(&rpu), mean(&rpu));
        let fx_move = fx_us[fx_us.len() - 1] / fx_us[0] - 1.0;
        let ann_ret = curve.last().unwrap().powf(ANN / t as f64) - 1.0;
        stats = json!({
            "from": cal[0].to_string(), "to": cal.last().unwrap().to_string(), "n": t,
            "sd_d": r4(sd_d), "mu_d": r4(mu_d), "vol": r4(vol), "ann_ret": r4(ann_ret), "total_ret": r4(curve.last().unwrap() - 1.0),
            "rf": r4(mkt.rf), "rf_src": mkt.rf_src,
            "sharpe": r4((mu_d * ANN - mkt.rf) / vol), "mu_ann": r4(mu_d * ANN),
            "dd_d": r4(dd_d), "sortino": r4((mu_d * ANN - mkt.rf) / (dd_d * ANN.sqrt())),
            "mdd": r4(mdd), "mdd_peak": cal[pk].to_string(), "mdd_trough": cal[tr].to_string(),
            "var95": r4(var), "es95": r4(es), "var_k": k,
            "weeks": tw, "vol_wk": r4(sd(&wp) * 52f64.sqrt()),
            "beta_spy": r4(cov(&wp, &w_us) / cov(&w_us, &w_us)), "corr_spy": r4(corr(&wp, &w_us)),
            "cov_spy": r4(cov(&wp, &w_us)), "var_spy": r4(cov(&w_us, &w_us)),
            "beta_asx": r4(cov(&wp, &w_au) / cov(&w_au, &w_au)), "corr_asx": r4(corr(&wp, &w_au)),
            "cov_asx": r4(cov(&wp, &w_au)), "var_asx": r4(cov(&w_au, &w_au)),
            "spy_vol": r4(sd(&r_us) * ANN.sqrt()), "asx_vol": r4(sd(&r_au) * ANN.sqrt()),
            "div_ratio": r4(sum_ws / sd_d), "sum_wsd": r4(sum_ws),
            "eff_n": r4(effective_n(&w)), "eff_n_risk": r4(1.0 / rs.iter().map(|x| x * x).sum::<f64>()),
            "w_risky": r4(w.iter().sum()),
        });
        stats["usd"] = json!({ "total_ret": r4(curve_u - 1.0), "mu_ann": r4(mu_u * ANN), "vol": r4(sd_u * ANN.sqrt()), "sharpe": r4((mu_u * ANN - mkt.rf) / (sd_u * ANN.sqrt())), "audusd_move": r4(fx_move), "audusd_from": r4(fx_us[0]), "audusd_to": r4(fx_us[fx_us.len() - 1]) });
        stats["dates"] = json!(cal.iter().map(|d| d.to_string()).collect::<Vec<_>>());
        stats["curve"] = json!(idx(&rp).into_iter().map(r4).collect::<Vec<_>>());
        stats["spy"] = json!(idx(&r_us).into_iter().map(r4).collect::<Vec<_>>());
        stats["asx"] = json!(idx(&r_au).into_iter().map(r4).collect::<Vec<_>>());
        stats["rets"] = json!(rp.iter().map(|x| r4(*x)).collect::<Vec<_>>());
        for (i, r) in risky.iter().enumerate() {
            let at = rows.iter().position(|x| std::ptr::eq(x, *r)).unwrap();
            per[at] = json!({
                "vol": r4(sd(&r_h[i]) * ANN.sqrt()), "beta_spy": r4(cov(&w_h[i], &w_us) / cov(&w_us, &w_us)),
                "corr_port": r4(corr(&w_h[i], &wp)), "risk": r4(rs[i]),
            });
        }
        let m: Vec<Vec<Value>> = (0..n_h).map(|i| (0..n_h).map(|j| r4(corr(&w_h[i], &w_h[j]))).collect()).collect();
        corr_out = json!({ "codes": risky.iter().map(|r| r.h.code.clone()).collect::<Vec<_>>(), "m": m });
    } else {
        notes.push("not enough daily history for risk stats".into());
    }

    let holdings: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mult = if r.h.option { 100.0 } else { 1.0 };
            let day = r.h.qty * (r.last - r.prev) * mult * r.fx;
            let pl = r.h.cost.map(|c| r.h.qty * (r.last - c) * mult * r.fx);
            json!({
                "code": r.h.code, "name": r.h.name, "ysym": r.h.ysym, "market": r.h.market, "ccy": r.h.ccy,
                "group": mkt.group.get(&r.h.ysym).cloned().unwrap_or_else(|| if r.h.option { "option".into() } else { "unknown".into() }),
                "qty": r4(r.h.qty), "last": r4(r.last), "prev": r4(r.prev), "cost": r.h.cost.map_or(Value::Null, r4), "fx": r4(r.fx),
                "value": r4(r.value), "weight": r4(r.value / nav), "day": r4(day), "day_pct": r4(r.last / r.prev - 1.0),
                "pl": pl.map_or(Value::Null, r4), "pl_pct": r.h.cost.map_or(Value::Null, |c| r4(r.last / c - 1.0)),
                "priced_by": r.priced_by, "option": r.h.option, "risk": per[i].clone(),
            })
        })
        .collect();
    let day: f64 = holdings.iter().filter_map(|h| h["day"].as_f64()).sum();
    let pl: f64 = holdings.iter().filter_map(|h| h["pl"].as_f64()).sum();
    let cost_aud: f64 = rows.iter().filter_map(|r| r.h.cost.map(|c| r.h.qty * c * r.fx * if r.h.option { 100.0 } else { 1.0 })).sum();
    let real_n = real.len();
    json!({
        "ok": true, "sample": sample, "asof": mkt.asof,
        "fx": { "USD": r4(mkt.fx("USD")), "HKD": r4(mkt.fx("HKD")), "src": format!("Yahoo {FX_USD}, {FX_HKD}") },
        "nav": r4(nav), "invested": r4(invested), "cash": r4(cash_aud), "day": r4(day), "day_pct": r4(day / (nav - day)),
        "pl": r4(pl), "cost": r4(cost_aud), "pl_pct": r4(pl / cost_aud),
        "broker_total": book.broker_total_aud.map_or(Value::Null, r4),
        "cash_by_ccy": book.cash.iter().map(|(c, v)| json!({"ccy": c, "amt": r4(*v), "aud": r4(v * mkt.fx(c))})).collect::<Vec<_>>(),
        "holdings": holdings, "stats": stats, "corr": corr_out,
        "real": { "n": real_n, "min": REAL_MIN_DAYS, "from": real.first().map(|x| x.0.to_string()),
                  "dates": real.iter().map(|x| x.0.to_string()).collect::<Vec<_>>(), "nav": real.iter().map(|x| r4(x.1)).collect::<Vec<_>>() },
        "notes": notes,
    })
}

// ================================================================ fetching

/// Prices, a year of daily closes, sectors and the risk-free rate for these holdings.
pub async fn fetch(y: &Yahoo, book: &Book, groups: &Mutex<HashMap<String, String>>) -> Mkt {
    let mut syms: Vec<String> = book.holdings.iter().filter(|h| !h.option).map(|h| h.ysym.clone()).collect();
    syms.extend([BENCH_US, BENCH_AU, FX_USD, FX_HKD, RF_SYM].map(String::from));
    syms.sort();
    syms.dedup();
    let mut m = Mkt { asof: chrono::Local::now().format("%-I:%M%P").to_string(), ..Default::default() };
    if let Ok(q) = y.quotes(&syms).await {
        for (k, v) in q {
            m.px.insert(k, (v.last, v.prev));
        }
    }
    let hist_syms: Vec<&String> = syms.iter().filter(|s| s.as_str() != RF_SYM).collect();
    let got = futures_util::future::join_all(hist_syms.iter().map(|s| y.daily_bars(s))).await;
    for (s, r) in hist_syms.iter().zip(got) {
        if let Ok(v) = r {
            let pts = daily_points(&v);
            // one bar per date (Yahoo can repeat today's)
            let mut out: Vec<(NaiveDate, f64)> = vec![];
            for p in pts {
                match out.last_mut() {
                    Some(l) if l.0 == p.0 => *l = p,
                    _ => out.push(p),
                }
            }
            m.hist.insert((*s).clone(), out);
        }
    }
    match m.px.get(RF_SYM) {
        Some(&(l, _)) if l > 0.0 => {
            m.rf = l / 100.0;
            m.rf_src = "US 13-week bill (^IRX)".into();
        }
        _ => m.rf_src = "none (rf = 0)".into(),
    }
    // sectors (stocks) and fund categories (ETFs), cached for the life of the server
    let need: Vec<String> = book.holdings.iter().filter(|h| !h.option).map(|h| h.ysym.clone()).filter(|s| !groups.lock().unwrap().contains_key(s)).collect();
    let got = futures_util::future::join_all(need.iter().map(|s| {
        let url = format!("https://query2.finance.yahoo.com/v10/finance/quoteSummary/{}?modules=assetProfile,fundProfile,quoteType", crate::live::enc(s));
        async move { y.get_crumbed(&url).await }
    }))
    .await;
    for (s, r) in need.iter().zip(got) {
        if let Ok(v) = r {
            let q = &v["quoteSummary"]["result"][0];
            let txt = |x: &Value| x.as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
            let g = txt(&q["assetProfile"]["sector"])
                .or_else(|| txt(&q["fundProfile"]["categoryName"]).map(|c| format!("ETF: {c}")))
                .or_else(|| txt(&q["quoteType"]["quoteType"]).map(|t| if t == "ETF" { "ETF".to_string() } else { t }));
            if let Some(g) = g {
                groups.lock().unwrap().insert(s.clone(), g);
            }
        }
    }
    m.group = groups.lock().unwrap().clone();
    m
}

/// Daily (date, adjusted close) from a Yahoo chart. The date is the exchange's local date two hours
/// after the bar's stamp: FX bars are stamped at London midnight with the winter offset, so in
/// summer they read 23:00 the day before and would shift every FX return a day early.
pub fn daily_points(v: &Value) -> Vec<(NaiveDate, f64)> {
    let off = v["meta"]["gmtoffset"].as_i64().unwrap_or(0);
    let ts = v["timestamp"].as_array().cloned().unwrap_or_default();
    let adj = &v["indicators"]["adjclose"][0]["adjclose"];
    let close = if adj.is_array() { adj } else { &v["indicators"]["quote"][0]["close"] };
    ts.iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let (t, c) = (t.as_i64()?, close[i].as_f64()?);
            let d = chrono::DateTime::from_timestamp(t + off + 7200, 0)?.date_naive();
            (c.is_finite() && c > 0.0 && d.weekday().num_days_from_monday() < 5).then_some((d, c))
        })
        .collect()
}

// ================================================================ the real curve

fn nav_db() -> rusqlite::Result<rusqlite::Connection> {
    let c = rusqlite::Connection::open(crate::record::db_path())?;
    c.execute_batch("CREATE TABLE IF NOT EXISTS nav (day TEXT PRIMARY KEY, nav_aud REAL, cash_aud REAL, at TEXT);")?;
    Ok(c)
}

/// Today's (Perth date) account value, last write of the day wins.
fn record_nav(nav: f64, cash: f64) {
    if !nav.is_finite() || nav <= 0.0 {
        return;
    }
    if let Ok(c) = nav_db() {
        let now = chrono::Local::now();
        let _ = c.execute(
            "INSERT INTO nav(day, nav_aud, cash_aud, at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(day) DO UPDATE SET nav_aud = ?2, cash_aud = ?3, at = ?4",
            rusqlite::params![now.date_naive().to_string(), nav, cash, now.to_rfc3339()],
        );
    }
}

fn real_curve() -> Vec<(NaiveDate, f64)> {
    let Ok(c) = nav_db() else { return vec![] };
    let Ok(mut st) = c.prepare("SELECT day, nav_aud FROM nav ORDER BY day") else { return vec![] };
    st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?)))
        .map(|it| it.filter_map(Result::ok).filter_map(|(d, v)| d.parse().ok().map(|d| (d, v))).collect())
        .unwrap_or_default()
}

// ================================================================ the sample book

/// A made-up book on synthetic prices (no network): what the page shows with `?demo=1`, in the
/// committed screenshot, and in the tests. Seeded, so it is the same every run.
pub fn demo() -> (Book, Mkt) {
    let h = |code: &str, name: &str, ysym: &str, market: &'static str, ccy: &'static str, qty: f64, cost: f64| Holding {
        code: code.into(), name: name.into(), ysym: ysym.into(), market, ccy, qty, cost: Some(cost), broker_px: cost, option: false,
    };
    let holdings = vec![
        h("VTI", "Vanguard Total Market (sample)", "VTI", "US", "USD", 40.0, 240.0),
        h("AAPL", "Apple (sample)", "AAPL", "US", "USD", 25.0, 190.0),
        h("XOM", "Exxon Mobil (sample)", "XOM", "US", "USD", 30.0, 105.0),
        h("TLT", "20y Treasury ETF (sample)", "TLT", "US", "USD", 60.0, 92.0),
        h("BHP", "BHP Group (sample)", "BHP.AX", "ASX", "AUD", 150.0, 41.0),
        h("CBA", "Commonwealth Bank (sample)", "CBA.AX", "ASX", "AUD", 20.0, 120.0),
        h("0700", "Tencent (sample)", "0700.HK", "HK", "HKD", 100.0, 380.0),
    ];
    let groups = [("VTI", "ETF: Large Blend"), ("AAPL", "Technology"), ("XOM", "Energy"), ("TLT", "ETF: Long Government"), ("BHP.AX", "Basic Materials"), ("CBA.AX", "Financial Services"), ("0700.HK", "Communication Services")];
    // (start price, annual drift, vol, loading on a common factor)
    let spec: [(&str, f64, f64, f64, f64); 11] = [
        ("VTI", 260.0, 0.10, 0.17, 0.95),
        ("AAPL", 200.0, 0.15, 0.28, 0.75),
        ("XOM", 110.0, 0.04, 0.25, 0.45),
        ("TLT", 95.0, -0.02, 0.15, -0.25),
        ("BHP.AX", 42.0, 0.05, 0.24, 0.5),
        ("CBA.AX", 125.0, 0.12, 0.19, 0.55),
        ("0700.HK", 400.0, 0.10, 0.33, 0.5),
        (BENCH_US, 560.0, 0.10, 0.16, 1.0),
        (BENCH_AU, 8200.0, 0.06, 0.13, 0.6),
        (FX_USD, 0.66, 0.0, 0.09, 0.3),
        (FX_HKD, 5.15, 0.0, 0.09, 0.3),
    ];
    let mut seed: u64 = 0x5eed_d35c;
    let mut norm = || {
        // Box-Muller on a 64-bit LCG
        let mut u = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        let (a, b) = (u(), u());
        (-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()
    };
    let end = NaiveDate::from_ymd_opt(2026, 11, 5).unwrap();
    let mut days = vec![];
    let mut d = end - chrono::Duration::days(380);
    while d <= end {
        if d.weekday().num_days_from_monday() < 5 {
            days.push(d);
        }
        d += chrono::Duration::days(1);
    }
    let factor: Vec<f64> = days.iter().map(|_| norm()).collect();
    let mut m = Mkt { asof: "sample".into(), rf: 0.04, rf_src: "sample 4.00%".into(), ..Default::default() };
    for (s, p0, mu, vol, beta) in spec {
        let idio = (1.0 - beta * beta).max(0.05).sqrt();
        let mut p = p0;
        let mut v = vec![];
        for (i, d) in days.iter().enumerate() {
            let z = beta * factor[i] + idio * norm();
            p *= (mu / ANN + vol / ANN.sqrt() * z).exp();
            v.push((*d, p));
        }
        let n = v.len();
        m.px.insert(s.to_string(), (v[n - 1].1, v[n - 2].1));
        m.hist.insert(s.to_string(), v);
    }
    m.group = groups.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let book = Book { holdings, cash: vec![("AUD".into(), 3_500.0), ("USD".into(), 1_200.0)], broker_total_aud: None, notes: vec![] };
    (book, m)
}

// ================================================================ the server

struct Cache {
    at: Instant,
    ok: bool,
    v: Value,
}

struct Server {
    rt: tokio::runtime::Runtime,
    y: Yahoo,
    groups: Mutex<HashMap<String, String>>,
    cache: Mutex<Option<Cache>>,
    last_good: Mutex<Option<Value>>,
    demo: bool,
}

impl Server {
    fn portfolio(&self, demo: bool) -> Value {
        if demo || self.demo {
            let (b, m) = self::demo();
            return build(&b, &m, &[], true);
        }
        let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(x) = c.as_ref().filter(|x| x.at.elapsed() < if x.ok { TTL_OK } else { TTL_FAIL }) {
            return x.v.clone();
        }
        let (v, ok) = self.compute();
        *c = Some(Cache { at: Instant::now(), ok, v: v.clone() });
        v
    }

    fn compute(&self) -> (Value, bool) {
        // moomoo unreachable: the last good sync if this server has one, else the config.toml
        // [[portfolio]] list (the same fallback the dashboard uses), labelled as not the account
        let fail = |state: &str, why: String| {
            let last = self.last_good.lock().unwrap().clone();
            let fallback = match &last {
                Some(_) => Value::Null,
                None => {
                    let cfg = crate::live::load_config();
                    let holdings: Vec<Holding> = cfg.portfolio.iter().map(|(t, q, a)| crate::holdings::holding_from_config(t, *q, *a)).collect();
                    let book = Book { holdings, cash: vec![], broker_total_aud: None, notes: vec!["config.toml [[portfolio]], not the moomoo account".into()] };
                    let mkt = self.rt.block_on(fetch(&self.y, &book, &self.groups));
                    build(&book, &mkt, &[], true)
                }
            };
            (json!({ "ok": false, "state": state, "reason": why, "tried": chrono::Local::now().format("%-I:%M:%S%P").to_string(), "last_good": last, "fallback": fallback }), false)
        };
        let addr = match moomoo::configured_addr() {
            None => return fail("off", "moomoo = false in config.toml".into()),
            Some(Err(e)) => return fail("off", e),
            Some(Ok(a)) => a,
        };
        let acc = match moomoo::account(addr) {
            Ok(a) => a,
            Err(Fail::Offline(e)) => return fail("offline", e),
            Err(Fail::Refused(e)) => return fail("refused", e),
        };
        let book = book_from(&acc);
        let mkt = self.rt.block_on(fetch(&self.y, &book, &self.groups));
        let first = build(&book, &mkt, &[], false);
        if let (Some(n), Some(c)) = (first["nav"].as_f64(), first["cash"].as_f64())
            && mkt.px.contains_key(FX_USD)
        {
            record_nav(n, c);
        }
        let mut v = build(&book, &mkt, &real_curve(), false);
        v["synced"] = json!(chrono::Local::now().format("%-I:%M%P").to_string());
        *self.last_good.lock().unwrap() = Some(v.clone());
        (v, true)
    }
}

fn respond(s: &mut TcpStream, code: &str, ctype: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes());
    let _ = s.write_all(body);
}

/// The request line's path, from a request read with a deadline (no body is ever needed).
fn read_path(s: &mut TcpStream) -> Option<String> {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = vec![0u8; 8192];
    let mut n = 0;
    while n < buf.len() {
        let k = s.read(&mut buf[n..]).ok()?;
        if k == 0 {
            break;
        }
        n += k;
        if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    let line = std::str::from_utf8(&buf[..n]).ok()?.lines().next()?.to_string();
    let mut it = line.split_whitespace();
    let (method, path) = (it.next()?, it.next()?);
    (method == "GET" || method == "HEAD").then(|| path.to_string())
}

fn handle(mut s: TcpStream, srv: &Server) {
    let Some(path) = read_path(&mut s) else {
        respond(&mut s, "400 Bad Request", "text/plain", b"bad request");
        return;
    };
    let (route, query) = path.split_once('?').unwrap_or((&path, ""));
    let demo = query.split('&').any(|q| q == "demo=1");
    match route {
        "/" | "/index.html" => respond(&mut s, "200 OK", "text/html; charset=utf-8", PAGE.as_bytes()),
        "/api/portfolio" => {
            let v = srv.portfolio(demo);
            respond(&mut s, "200 OK", "application/json", v.to_string().as_bytes());
        }
        "/healthz" => respond(&mut s, "200 OK", "text/plain", b"ok"),
        _ => respond(&mut s, "404 Not Found", "text/plain", b"not found"),
    }
}

/// `desk-rs serve [--port N] [--demo]`: loopback only.
pub fn main(args: &[String]) -> anyhow::Result<()> {
    let port = args.iter().position(|a| a == "--port").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let demo = args.iter().any(|a| a == "--demo");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let srv = Arc::new(Server { rt, y: Yahoo::new()?, groups: Default::default(), cache: Default::default(), last_good: Default::default(), demo });
    let l = TcpListener::bind(("127.0.0.1", port))?;
    println!("desk finance on http://127.0.0.1:{port}{}", if demo { " (SAMPLE book)" } else { "" });
    for c in l.incoming() {
        let Ok(c) = c else { continue };
        let srv = srv.clone();
        std::thread::spawn(move || handle(c, &srv));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9 * (1.0 + b.abs())
    }

    #[test]
    fn var_and_es_take_the_worst_tail() {
        // 100 returns −0.50 … +0.49: 5% tail = the 5 worst
        let r: Vec<f64> = (0..100).map(|i| (i as f64 - 50.0) / 100.0).collect();
        let (var, es, k) = var_es(&r, 0.95);
        assert_eq!(k, 5);
        assert!(close(var, 0.46), "{var}");
        assert!(close(es, 0.48), "{es}");
    }

    #[test]
    fn drawdown_finds_peak_and_trough() {
        let (d, p, t) = max_drawdown(&[1.0, 1.2, 0.9, 1.1, 0.6, 1.3]);
        assert!(close(d, 0.5));
        assert_eq!((p, t), (1, 4));
    }

    #[test]
    fn risk_shares_sum_to_one_and_cash_has_none() {
        let c = vec![vec![0.04, 0.01, 0.0], vec![0.01, 0.09, 0.0], vec![0.0, 0.0, 0.0]];
        let s = risk_shares(&[0.5, 0.3, 0.2], &c);
        assert!(close(s.iter().sum(), 1.0));
        assert!(close(s[2], 0.0));
        assert!(s[1] > 0.3, "the volatile holding carries more risk than weight: {s:?}");
    }

    #[test]
    fn effective_n_of_equal_weights_is_their_count() {
        assert!(close(effective_n(&[0.25; 4]), 4.0));
        assert!(close(effective_n(&[1.0, 0.0]), 1.0));
    }

    #[test]
    fn align_carries_prices_over_closed_days() {
        let d = |n| NaiveDate::from_ymd_opt(2026, 1, n).unwrap();
        let a = vec![(d(1), 1.0), (d(2), 2.0), (d(3), 3.0)];
        let b = vec![(d(2), 10.0), (d(4), 40.0)];
        let (cal, cols) = align(&[&a, &b], 10);
        assert_eq!(cal, vec![d(2), d(3), d(4)]);
        assert_eq!(cols[0], vec![2.0, 3.0, 3.0]);
        assert_eq!(cols[1], vec![10.0, 10.0, 40.0]);
    }

    #[test]
    fn sample_book_adds_up() {
        let (b, m) = demo();
        let v = build(&b, &m, &[], true);
        let s = &v["stats"];
        assert_eq!(v["sample"], true);
        let nav = v["nav"].as_f64().unwrap();
        let sum: f64 = v["holdings"].as_array().unwrap().iter().map(|h| h["value"].as_f64().unwrap()).sum::<f64>() + v["cash"].as_f64().unwrap();
        assert!((nav - sum).abs() < 1e-4, "{nav} vs {sum}");
        let risk: f64 = v["holdings"].as_array().unwrap().iter().map(|h| h["risk"]["risk"].as_f64().unwrap()).sum();
        assert!((risk - 1.0).abs() < 1e-6, "risk shares sum to {risk}");
        assert_eq!(s["n"], 252);
        // vol = daily sd × √252, and the page's worked line uses exactly these numbers
        assert!((s["vol"].as_f64().unwrap() - s["sd_d"].as_f64().unwrap() * ANN.sqrt()).abs() < 1e-6);
        assert!(s["var95"].as_f64().unwrap() > 0.0 && s["es95"].as_f64().unwrap() >= s["var95"].as_f64().unwrap());
        let beta = s["cov_spy"].as_f64().unwrap() / s["var_spy"].as_f64().unwrap();
        assert!((beta - s["beta_spy"].as_f64().unwrap()).abs() < 1e-6);
        let c = &v["corr"]["m"];
        assert!((c[0][0].as_f64().unwrap() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn server_answers_page_json_and_404_without_opend() {
        // the sample book: no OpenD, no network
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let srv = Arc::new(Server { rt, y: Yahoo::new().unwrap(), groups: Default::default(), cache: Default::default(), last_good: Default::default(), demo: true });
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let srv = srv.clone();
                std::thread::spawn(move || handle(c, &srv));
            }
        });
        let get = |p: &str| {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(format!("GET {p} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        assert!(get("/").contains("<title>"));
        let j = get("/api/portfolio");
        assert!(j.starts_with("HTTP/1.1 200") && j.contains("\"sample\":true"), "{}", &j[..200.min(j.len())]);
        assert!(get("/nope").starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn offline_opend_answers_fast_with_a_reason() {
        // nothing listens on this port: the answer must say offline, quickly
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        drop(l);
        let t = Instant::now();
        match moomoo::account(a) {
            Err(Fail::Offline(_)) => {}
            r => panic!("want offline, got {r:?}"),
        }
        assert!(t.elapsed() < Duration::from_secs(3));
    }
}
