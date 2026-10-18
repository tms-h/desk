//! Pure maths behind the research screens, a port of desk/analytics.py. Checked against the
//! Python golden vectors in ../tests/vectors_{hivg,fa,ee_anr}.json.

pub const TRADING_DAYS: f64 = 252.0;

/// Close-to-close log returns; non-positive prices are skipped.
pub fn log_returns(closes: &[f64]) -> Vec<f64> {
    closes.windows(2).filter(|w| w[0] > 0.0 && w[1] > 0.0).map(|w| (w[1] / w[0]).ln()).collect()
}

/// Annualised close-to-close vol (sample stdev, mean removed).
pub fn realised_vol(returns: &[f64]) -> Option<f64> {
    let n = returns.len();
    if n < 2 {
        return None;
    }
    let m = returns.iter().sum::<f64>() / n as f64;
    let var = returns.iter().map(|r| (r - m) * (r - m)).sum::<f64>() / (n - 1) as f64;
    Some((var * TRADING_DAYS).sqrt())
}

/// RV over the trailing `window` returns, aligned to closes (None until enough history).
pub fn rolling_realised(closes: &[f64], window: usize) -> Vec<Option<f64>> {
    let rets: Vec<f64> = std::iter::once(f64::NAN)
        .chain(closes.windows(2).map(|w| if w[0] > 0.0 && w[1] > 0.0 { (w[1] / w[0]).ln() } else { 0.0 }))
        .collect();
    (0..closes.len())
        .map(|i| {
            if i < window {
                None
            } else {
                let win: Vec<f64> = rets[i + 1 - window..=i].iter().copied().filter(|r| !r.is_nan()).collect();
                realised_vol(&win)
            }
        })
        .collect()
}

/// Share of history at or below value, 0..1.
pub fn percentile_rank(history: &[f64], value: f64) -> Option<f64> {
    if history.is_empty() {
        return None;
    }
    Some(history.iter().filter(|x| **x <= value).count() as f64 / history.len() as f64)
}

/// Fractional change over |old| (a smaller loss reads as growth).
pub fn growth(new: Option<f64>, old: Option<f64>) -> Option<f64> {
    match (new, old) {
        (Some(n), Some(o)) if o != 0.0 => Some((n - o) / o.abs()),
        _ => None,
    }
}

pub fn margin(part: Option<f64>, revenue: Option<f64>) -> Option<f64> {
    match (part, revenue) {
        (Some(p), Some(r)) if r != 0.0 => Some(p / r),
        _ => None,
    }
}

#[allow(dead_code)]
pub fn cagr(first: Option<f64>, last: Option<f64>, years: f64) -> Option<f64> {
    match (first, last) {
        (Some(f), Some(l)) if f > 0.0 && l > 0.0 && years > 0.0 => Some((l / f).powf(1.0 / years) - 1.0),
        _ => None,
    }
}

/// strongBuy, buy, hold, sell, strongSell counts → mean rating on Yahoo's 1..5 scale.
pub fn consensus_score(counts: &[i64; 5]) -> Option<f64> {
    let n: i64 = counts.iter().sum();
    if n == 0 {
        return None;
    }
    Some(counts.iter().enumerate().map(|(i, c)| (i as f64 + 1.0) * *c as f64).sum::<f64>() / n as f64)
}

pub fn consensus_label(score: Option<f64>) -> &'static str {
    let Some(s) = score else { return "–" };
    for (cut, lab) in [(1.5, "STRONG BUY"), (2.5, "BUY"), (3.5, "HOLD"), (4.5, "SELL")] {
        if s < cut {
            return lab;
        }
    }
    "STRONG SELL"
}

pub fn upside(target: Option<f64>, price: Option<f64>) -> Option<f64> {
    match (target, price) {
        (Some(t), Some(p)) if t != 0.0 && p != 0.0 => Some(t / p - 1.0),
        _ => None,
    }
}

pub fn surprise(actual: Option<f64>, estimate: Option<f64>) -> Option<f64> {
    growth(actual, estimate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn load(name: &str) -> Value {
        let p = format!("{}/../tests/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }
    fn eq(a: Option<f64>, b: &Value, what: &str) {
        match (a, b.as_f64()) {
            (None, None) => {}
            (Some(x), Some(y)) => assert!((x - y).abs() <= 1e-12 * 1f64.max(y.abs()), "{what}: {x} vs {y}"),
            _ => panic!("{what}: {a:?} vs {b}"),
        }
    }
    fn fl(v: &Value) -> Vec<f64> {
        v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
    }

    #[test]
    fn hivg_vectors() {
        let v = load("vectors_hivg.json");
        let closes = fl(&v["closes"]);
        let rets = log_returns(&closes);
        for (a, b) in rets.iter().zip(v["log_returns"].as_array().unwrap()) {
            eq(Some(*a), b, "log_returns");
        }
        eq(realised_vol(&rets), &v["realised_vol_all"], "rv all");
        for (w, key) in [(20, "rolling_realised_20"), (60, "rolling_realised_60")] {
            let got = rolling_realised(&closes, w);
            let want = v[key].as_array().unwrap();
            assert_eq!(got.len(), want.len());
            for (a, b) in got.iter().zip(want) {
                eq(*a, b, key);
            }
        }
        for c in v["percentile_rank"].as_array().unwrap() {
            eq(percentile_rank(&fl(&c["history"]), c["value"].as_f64().unwrap()), &c["out"], "pct");
        }
        eq(realised_vol(&[0.01]), &v["edge"]["realised_vol_one"], "rv one");
        assert_eq!(log_returns(&[1.0, 0.0, 2.0, 4.0]), fl(&v["edge"]["log_returns_nonpositive"]));
    }

    #[test]
    fn fa_and_ee_anr_vectors() {
        let v = load("vectors_fa.json");
        for c in v["growth"].as_array().unwrap() {
            eq(growth(c["new"].as_f64(), c["old"].as_f64()), &c["out"], "growth");
        }
        for c in v["margin"].as_array().unwrap() {
            eq(margin(c["part"].as_f64(), c["revenue"].as_f64()), &c["out"], "margin");
        }
        for c in v["cagr"].as_array().unwrap() {
            eq(cagr(c["first"].as_f64(), c["last"].as_f64(), c["years"].as_f64().unwrap()), &c["out"], "cagr");
        }
        let v = load("vectors_ee_anr.json");
        for c in v["consensus"].as_array().unwrap() {
            let k = &c["counts"];
            let counts = ["strongBuy", "buy", "hold", "sell", "strongSell"].map(|n| k[n].as_i64().unwrap());
            let s = consensus_score(&counts);
            eq(s, &c["score"], "score");
            assert_eq!(consensus_label(s), c["label"].as_str().unwrap());
        }
        for c in v["upside"].as_array().unwrap() {
            eq(upside(c["target"].as_f64(), c["price"].as_f64()), &c["out"], "upside");
        }
        for c in v["surprise"].as_array().unwrap() {
            eq(surprise(c["actual"].as_f64(), c["estimate"].as_f64()), &c["out"], "surprise");
        }
    }
}
