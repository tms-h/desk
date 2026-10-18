//! Data for the phase 4 screens that is not an options chain (desk/rv/feeds.py and the analysis in
//! desk/rv/em.py). Fetchers run on the data thread and return plain structs; demo data is built here.
use crate::fund::{epoch_day, summary};
use crate::live::{Yahoo, enc};
use crate::options as O;
use crate::rvmath as M;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde_json::Value;

// ---------------------------------------------------------------- EM: earnings implied move

pub const N_PAST: usize = 8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EarnRow {
    pub date: NaiveDate,
    /// Reported after the close (the print's time is 12:00 or later).
    pub amc: bool,
    pub eps_est: Option<f64>,
    pub eps: Option<f64>,
    /// No time on Yahoo's calendar (date from quoteSummary).
    pub guess_time: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Em {
    pub next: Option<EarnRow>,
    /// Newest first: the print and its close-to-close reaction.
    pub past: Vec<(EarnRow, f64)>,
    pub spot: Option<f64>,
    pub post: Option<NaiveDate>,
    pub post_dte: Option<i64>,
    pub k: Option<f64>,
    pub straddle: Option<f64>,
    pub mv: Option<f64>,
    pub iv_post: Option<f64>,
    pub iv_pre: Option<f64>,
    pub ev_move: Option<f64>,
}

/// Rows of finance.yahoo.com/calendar/earnings, newest first: every print, reported or not.
/// "November 17, 2026 at 3 PM EST" -> 17 Nov, after the close.
pub fn parse_earnings_rows(html: &str) -> Vec<EarnRow> {
    fn cell(row: &str, name: &str) -> Option<String> {
        let key = format!("data-testid-cell=\"{name}\"");
        let rest = &row[row.find(&key)?..];
        let start = rest.find('>')? + 1;
        let end = rest.find("</td>")?;
        let mut out = String::new();
        let mut in_tag = false;
        for ch in rest[start..end].chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => out.push(c),
                _ => {}
            }
        }
        Some(out.split_whitespace().collect::<Vec<_>>().join(" "))
    }
    let num = |t: Option<String>| t.and_then(|t| t.replace(',', "").parse::<f64>().ok());
    let mut out: Vec<EarnRow> = vec![];
    for row in html.split("data-testid=\"data-table-v2-row\"").skip(1) {
        let Some(when) = cell(row, "startdatetime") else { continue };
        let (day, time) = when.split_once(" at ").unwrap_or((&when, ""));
        let Ok(date) = NaiveDate::parse_from_str(day, "%B %d, %Y") else { continue };
        let mut it = time.split_whitespace();
        let hour: u32 = it.next().and_then(|h| h.split(':').next()?.parse().ok()).unwrap_or(0);
        let pm = it.next() == Some("PM");
        let h24 = match (hour, pm) {
            (12, false) => 0,
            (12, true) => 12,
            (h, true) => h + 12,
            (h, false) => h,
        };
        out.push(EarnRow { date, amc: h24 >= 12, eps_est: num(cell(row, "epsestimate")), eps: num(cell(row, "epsactual")), guess_time: false });
    }
    out.sort_by(|a, b| b.date.cmp(&a.date));
    out.dedup_by_key(|r| r.date);
    out
}

/// Close-to-close moves around each past print, newest first.
pub fn reactions(rows: &[EarnRow], dates: &[NaiveDate], closes: &[f64], today: NaiveDate) -> Vec<(EarnRow, f64)> {
    let iso: Vec<String> = dates.iter().map(|d| d.to_string()).collect();
    rows.iter()
        .filter(|e| e.date < today && e.eps.is_some())
        .take(N_PAST)
        .filter_map(|e| {
            let (b, a) = M::reaction_window(&iso, &e.date.to_string(), e.amc)?;
            Some((e.clone(), M::reaction(closes[b], closes[a])))
        })
        .collect()
}

/// (strike, call mid, put mid) at the strike nearest spot with both mids.
fn atm_straddle(ch: &O::Chain) -> Option<(f64, f64, f64)> {
    let mut best: Option<(f64, f64, f64, f64)> = None;
    for r in &ch.rows {
        let (Some(c), Some(p)) = (r.call.as_ref().and_then(|l| l.mid()), r.put.as_ref().and_then(|l| l.mid())) else { continue };
        if c == 0.0 || p == 0.0 {
            continue;
        }
        let d = (r.strike - ch.spot).abs();
        if best.is_none_or(|b| d < b.0) {
            best = Some((d, r.strike, c, p));
        }
    }
    best.map(|b| (b.1, b.2, b.3))
}

/// Next print, past reactions and the options' implied move for one symbol (desk/rv/em.py analyse).
pub async fn em(y: &Yahoo, sym: &str, spot: Option<f64>) -> Result<Em, String> {
    let now = Utc::now();
    let today = crate::research::today_et(now);
    let url = format!("https://finance.yahoo.com/calendar/earnings?symbol={}&offset=0&size=25", enc(sym));
    let mut eds: Vec<EarnRow> = match y.get_text(&url).await {
        Ok(html) => parse_earnings_rows(&html).into_iter().take(14).collect(),
        Err(_) => vec![],
    };
    if eds.first().is_none_or(|e| e.eps.is_some()) {
        // no upcoming row: the date from quoteSummary, time unknown
        if let Ok(r) = summary(y, sym, "calendarEvents").await
            && let Some(d) = epoch_day(&r["calendarEvents"]["earnings"]["earningsDate"][0])
            && eds.first().is_none_or(|e| d > e.date)
        {
            let est = r["calendarEvents"]["earnings"]["earningsAverage"]["raw"].as_f64();
            eds.insert(0, EarnRow { date: d, amc: true, eps_est: est, eps: None, guess_time: true });
        }
    }
    let mut out = Em { next: eds.iter().rev().find(|e| e.date >= today && e.eps.is_none()).cloned(), ..Default::default() };
    let (dates, closes) = match y.chart(sym, "3y", "1d").await {
        Ok(v) => unadjusted_closes(&v),
        Err(_) => (vec![], vec![]),
    };
    out.past = reactions(&eds, &dates, &closes, today);
    out.spot = spot.filter(|s| *s != 0.0).or(closes.last().copied());
    let (Some(nxt), Some(spot)) = (out.next.clone(), out.spot) else { return Ok(out) };
    let Ok(first) = y.chain(sym, None, Some(spot)).await else { return Ok(out) };
    let exps = first.expiries;
    let first_ok = if nxt.amc { nxt.date + Duration::days(1) } else { nxt.date };
    let Some(post) = exps.iter().copied().find(|d| *d >= first_ok) else { return Ok(out) };
    let pre = exps.iter().copied().filter(|d| *d < first_ok && (*d - today).num_days() >= 2).max();
    let Ok(od) = y.chain(sym, Some(post), Some(spot)).await else { return Ok(out) };
    let ch = od.chain;
    out.post = Some(post);
    out.post_dte = Some(O::dte(ch.expiry, now));
    out.iv_post = O::atm_iv(&ch);
    if let Some((k, cm, pm)) = atm_straddle(&ch) {
        (out.k, out.straddle, out.mv) = (Some(k), Some(cm + pm), Some(M::straddle_move(cm, pm, ch.spot)));
    }
    if let Some(pre) = pre
        && let Ok(p) = y.chain(sym, Some(pre), Some(spot)).await
    {
        out.iv_pre = O::atm_iv(&p.chain);
    }
    if let Some(iv) = out.iv_post.filter(|v| *v != 0.0) {
        out.ev_move = M::event_move(iv, ch.t, out.iv_pre);
    }
    Ok(out)
}

/// Daily (date, close) with the raw close (as yfinance auto_adjust=False), not the adjusted one.
fn unadjusted_closes(v: &Value) -> (Vec<NaiveDate>, Vec<f64>) {
    let off = v["meta"]["gmtoffset"].as_i64().unwrap_or(0);
    let close = &v["indicators"]["quote"][0]["close"];
    let mut d = (vec![], vec![]);
    for (i, t) in v["timestamp"].as_array().into_iter().flatten().enumerate() {
        let (Some(t), Some(c)) = (t.as_i64(), close[i].as_f64()) else { continue };
        if let Some(day) = DateTime::from_timestamp(t + off, 0) {
            d.0.push(day.date_naive());
            d.1.push(c);
        }
    }
    d
}

pub fn demo_em(symbol: &str, spot: f64, today: NaiveDate) -> Em {
    let seed = symbol.bytes().fold(0xE11u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64));
    let mut rnd = crate::demo::Rng::new(seed);
    let mut nxt = today + Duration::days(3 + rnd.below(38) as i64);
    while nxt.weekday().num_days_from_monday() >= 5 {
        nxt += Duration::days(1); // companies report on weekdays
    }
    let mv = 0.03 + rnd.uniform() * 0.06;
    let mut past = vec![];
    let mut d = nxt;
    for _ in 0..N_PAST {
        d -= Duration::days(91);
        let e = EarnRow { date: d, amc: true, eps_est: Some(1.0), eps: Some(1.0 + rnd.gauss(0.05, 0.05)), guess_time: false };
        past.push((e, rnd.gauss(0.0, mv * 1.1)));
    }
    let wd = nxt.weekday().num_days_from_monday() as i64;
    let ahead = (4 - wd).rem_euclid(7);
    let post = nxt + Duration::days(if ahead == 0 { 7 } else { ahead });
    Em {
        next: Some(EarnRow { date: nxt, amc: true, ..Default::default() }),
        past,
        spot: Some(spot),
        post: Some(post),
        post_dte: Some((post - today).num_days()),
        k: Some(spot.round()),
        straddle: Some(spot * mv),
        mv: Some(mv),
        iv_post: Some(0.45),
        iv_pre: Some(0.38),
        ev_move: Some(mv * 0.7),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earnings_rows_with_times() {
        let html = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nvda_earnings.html")).unwrap();
        let rows = parse_earnings_rows(&html);
        let first = &rows[0];
        assert_eq!(first.date, NaiveDate::from_ymd_opt(2026, 11, 17).unwrap());
        assert!(first.amc && first.eps.is_none() && first.eps_est == Some(2.47));
        let aug = rows.iter().find(|r| r.date == NaiveDate::from_ymd_opt(2026, 8, 26).unwrap()).unwrap();
        assert!(aug.amc && aug.eps == Some(2.22) && aug.eps_est == Some(2.09));
        // the reported subset is what EE already parses
        let reported = rows.iter().filter(|r| r.eps.is_some()).count();
        assert_eq!(reported, crate::fund::parse_earnings_calendar(&html).len());
        // reaction windows: AMC 26 Aug -> close 26 Aug to close 27 Aug
        let dates: Vec<NaiveDate> = (24..=28).map(|d| NaiveDate::from_ymd_opt(2026, 8, d).unwrap()).collect();
        let closes = [100.0, 101.0, 102.0, 110.16, 111.0];
        let r = reactions(&rows, &dates, &closes, NaiveDate::from_ymd_opt(2026, 10, 19).unwrap());
        assert_eq!(r.len(), 1);
        assert!((r[0].1 - 0.08).abs() < 1e-12);
    }
}
