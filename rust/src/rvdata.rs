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

// ---------------------------------------------------------------- sessions (rv/common.py)

/// Exchange sessions by Yahoo suffix: (zone, open, close). Holidays are not modelled.
fn session(symbol: &str) -> (chrono_tz::Tz, (u32, u32), (u32, u32)) {
    use chrono_tz::{America, Asia, Australia, Europe};
    let suf = symbol.rsplit_once('.').map(|(_, s)| s).unwrap_or("");
    match suf {
        "AX" => (Australia::Sydney, (10, 0), (16, 0)),
        "TW" => (Asia::Taipei, (9, 0), (13, 30)),
        "HK" => (Asia::Hong_Kong, (9, 30), (16, 0)),
        "T" => (Asia::Tokyo, (9, 0), (15, 30)),
        "AS" => (Europe::Amsterdam, (9, 0), (17, 30)),
        "DE" => (Europe::Berlin, (9, 0), (17, 30)),
        "CO" => (Europe::Copenhagen, (9, 0), (17, 0)),
        "L" => (Europe::London, (8, 0), (16, 30)),
        "NS" => (Asia::Kolkata, (9, 15), (15, 30)),
        _ => (America::New_York, (9, 30), (16, 0)),
    }
}

pub fn is_open(symbol: &str, now: DateTime<Utc>) -> bool {
    use chrono::Timelike;
    let (tz, o, c) = session(symbol);
    let t = now.with_timezone(&tz);
    let hm = (t.hour(), t.minute());
    t.weekday().num_days_from_monday() < 5 && o <= hm && hm < c
}

/// The most recent session close at or before now (weekends skipped, holidays not).
pub fn last_close(symbol: &str, now: DateTime<Utc>) -> DateTime<Utc> {
    use chrono::TimeZone;
    let (tz, _, c) = session(symbol);
    let t = now.with_timezone(&tz);
    let mut d = t.date_naive();
    let at = |d: NaiveDate| tz.with_ymd_and_hms(d.year(), d.month(), d.day(), c.0, c.1, 0).earliest().map(|x| x.with_timezone(&Utc));
    if at(d).is_none_or(|x| x > now) {
        d -= Duration::days(1);
    }
    while d.weekday().num_days_from_monday() >= 5 {
        d -= Duration::days(1);
    }
    at(d).unwrap_or(now)
}

// ---------------------------------------------------------------- ETF (rv/feeds.py)

#[derive(Clone, Debug, Default)]
pub struct EtfRow {
    pub symbol: String,
    pub name: String,
    pub nav: Option<f64>,
    /// Never the previous close: that would fake a premium.
    pub price: Option<f64>,
    pub prev: Option<f64>,
    pub aum: Option<f64>,
    pub ccy: String,
    /// Kept from an earlier fetch that had a NAV.
    pub stale: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Holdings {
    /// (symbol, name, weight) largest first.
    pub holdings: Vec<(String, String, f64)>,
    /// Last daily move per holding and for the fund itself.
    pub moves: std::collections::HashMap<String, f64>,
}

fn rawf(v: &Value) -> Option<f64> {
    let x = if v.is_object() { &v["raw"] } else { v };
    x.as_f64().filter(|f| f.is_finite())
}

pub async fn etf_one(y: &Yahoo, sym: &str) -> Option<EtfRow> {
    let r = summary(y, sym, "price,summaryDetail").await.ok()?;
    let (p, sd) = (&r["price"], &r["summaryDetail"]);
    let name = p["shortName"].as_str().or(p["longName"].as_str()).unwrap_or(sym).to_string();
    Some(EtfRow {
        symbol: sym.to_string(),
        name,
        nav: rawf(&sd["navPrice"]),
        price: rawf(&p["regularMarketPrice"]),
        prev: rawf(&p["regularMarketPreviousClose"]).or(rawf(&sd["previousClose"])),
        aum: rawf(&sd["totalAssets"]),
        ccy: p["currency"].as_str().unwrap_or("").to_string(),
        stale: false,
    })
}

/// NAV and price for every fund, four at a time; funds that came back without a NAV get one retry.
pub async fn etf_snapshot(y: &Yahoo, syms: &[String]) -> std::collections::HashMap<String, EtfRow> {
    use futures_util::StreamExt;
    let mut rows: std::collections::HashMap<String, EtfRow> = futures_util::stream::iter(syms.iter().cloned())
        .map(|s| async move { etf_one(y, &s).await })
        .buffer_unordered(4)
        .filter_map(|r| async move { r })
        .map(|r| (r.symbol.clone(), r))
        .collect()
        .await;
    for s in syms {
        let ok = rows.get(s).is_some_and(|r| r.nav.is_some() && r.price.is_some());
        if !ok {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            if let Some(r) = etf_one(y, s).await
                && ((r.nav.is_some() && r.price.is_some()) || !rows.contains_key(s))
            {
                rows.insert(s.clone(), r);
            }
        }
    }
    rows
}

/// Top holdings and each one's last daily move (and the fund's).
pub async fn etf_holdings(y: &Yahoo, sym: &str) -> Result<Holdings, String> {
    let r = summary(y, sym, "topHoldings").await?;
    let hold: Vec<(String, String, f64)> = r["topHoldings"]["holdings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| {
            let s = h["symbol"].as_str().unwrap_or("").to_string();
            let n = h["holdingName"].as_str().map(String::from).unwrap_or_else(|| s.clone());
            (s, n, rawf(&h["holdingPercent"]).unwrap_or(0.0))
        })
        .collect();
    let mut syms: Vec<String> = hold.iter().map(|h| h.0.clone()).filter(|s| !s.is_empty() && s.to_uppercase() == *s).collect();
    let mut moves = std::collections::HashMap::new();
    if !syms.is_empty() {
        syms.push(sym.to_string());
        for (s, c) in y.sparks(&syms).await {
            if c.len() >= 2 {
                moves.insert(s, c[c.len() - 1] / c[c.len() - 2] - 1.0);
            }
        }
    }
    Ok(Holdings { holdings: hold, moves })
}

fn seed(s: &str) -> u64 {
    s.bytes().fold(0x5eedu64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64))
}

pub fn demo_etf_snapshot(syms: &[String]) -> std::collections::HashMap<String, EtfRow> {
    syms.iter()
        .map(|s| {
            let mut rnd = crate::demo::Rng::new(seed(s));
            let px = 20.0 + rnd.uniform() * 600.0;
            let bond = ["HYG", "JNK", "LQD", "EMB", "BKLN"].contains(&s.as_str());
            let prem = rnd.gauss(0.0, if bond { 35.0 } else { 4.0 }) / 1e4;
            let row = EtfRow {
                symbol: s.clone(),
                name: format!("{s} Demo Fund"),
                nav: Some(px / (1.0 + prem)),
                price: Some(px),
                prev: Some(px * (1.0 + rnd.gauss(0.0, 0.01))),
                aum: Some(rnd.uniform() * 5e11),
                ccy: if s.ends_with(".AX") { "AUD" } else { "USD" }.into(),
                stale: false,
            };
            (s.clone(), row)
        })
        .collect()
}

pub fn demo_holdings(s: &str) -> Holdings {
    let mut rnd = crate::demo::Rng::new(seed(s) ^ 0x401d);
    let hs: Vec<(String, String, f64)> = (0..10).map(|i| (format!("H{i}"), format!("Holding {i}"), 0.08 / (1.0 + i as f64 * 0.4))).collect();
    let mut mv: std::collections::HashMap<String, f64> = hs.iter().map(|h| (h.0.clone(), rnd.gauss(0.0, 0.012))).collect();
    let tw: f64 = hs.iter().map(|h| h.2).sum();
    let f = hs.iter().map(|h| h.2 * mv[&h.0]).sum::<f64>() / tw + rnd.gauss(0.0, 0.0005);
    mv.insert(s.to_string(), f);
    Holdings { holdings: hs, moves: mv }
}

// ---------------------------------------------------------------- ADR (rv/adr.py)

/// (ADR, home listing, home shares per ADR, home currency)
pub const ADR_PAIRS: [(&str, &str, f64, &str); 19] = [
    ("TSM", "2330.TW", 5.0, "TWD"),
    ("BABA", "9988.HK", 8.0, "HKD"),
    ("JD", "9618.HK", 2.0, "HKD"),
    ("HSBC", "0005.HK", 5.0, "HKD"),
    ("SONY", "6758.T", 1.0, "JPY"),
    ("TM", "7203.T", 10.0, "JPY"),
    ("MUFG", "8306.T", 1.0, "JPY"),
    ("INFY", "INFY.NS", 1.0, "INR"),
    ("HDB", "HDFCBANK.NS", 3.0, "INR"),
    ("IBN", "ICICIBANK.NS", 2.0, "INR"),
    ("BHP", "BHP.AX", 2.0, "AUD"),
    ("ASML", "ASML.AS", 1.0, "EUR"),
    ("SAP", "SAP.DE", 1.0, "EUR"),
    ("NVO", "NOVO-B.CO", 1.0, "DKK"),
    ("SHEL", "SHEL.L", 2.0, "GBP"),
    ("BP", "BP.L", 6.0, "GBP"),
    ("RIO", "RIO.L", 1.0, "GBP"),
    ("UL", "ULVR.L", 1.0, "GBP"),
    ("AZN", "AZN.L", 1.0, "GBP"),
];

pub fn fx_symbol(ccy: &str) -> String {
    if M::DIRECT_FX.contains(&ccy) { format!("{ccy}USD=X") } else { format!("{ccy}=X") }
}

#[derive(Clone, Debug, Default)]
pub struct AdrRow {
    pub adr: String,
    pub home: String,
    pub ratio: f64,
    pub ccy: String,
    /// Daily premium (bp): ADR close vs the home close and FX on or before that date.
    pub hist: Vec<f64>,
    pub dates: Vec<NaiveDate>,
    pub adr_px: f64,
    pub adr_date: Option<NaiveDate>,
    pub home_date: Option<NaiveDate>,
    pub parity: f64,
    /// None when a leg has no closes.
    pub prem: Option<f64>,
    pub mean: Option<f64>,
    pub z: Option<f64>,
}

type Closes = std::collections::HashMap<String, Vec<(NaiveDate, f64)>>;

/// Last close on or before d.
fn asof(series: &[(NaiveDate, f64)], d: NaiveDate) -> Option<f64> {
    let i = series.partition_point(|x| x.0 <= d);
    (i > 0).then(|| series[i - 1].1)
}

pub fn adr_build(closes: &Closes) -> Vec<AdrRow> {
    let none = vec![];
    ADR_PAIRS
        .iter()
        .map(|&(adr, home, ratio, ccy)| {
            let a = closes.get(adr).unwrap_or(&none);
            let fx = closes.get(&fx_symbol(ccy)).unwrap_or(&none);
            let mut hm = closes.get(home).unwrap_or(&none).clone();
            if home.ends_with(".L") {
                hm.iter_mut().for_each(|x| x.1 /= 100.0); // LSE quotes in pence
            }
            let mut r = AdrRow { adr: adr.into(), home: home.into(), ratio, ccy: ccy.into(), ..Default::default() };
            for &(d, px) in a {
                if let (Some(h), Some(f)) = (asof(&hm, d), asof(fx, d))
                    && h != 0.0
                    && f != 0.0
                {
                    r.hist.push(M::premium_bp(px, M::adr_parity(h, ratio, M::usd_per_local(ccy, f))));
                    r.dates.push(d);
                }
            }
            if let (Some(al), Some(hl), Some(fl)) = (a.last(), hm.last(), fx.last()) {
                r.adr_px = al.1;
                r.adr_date = Some(al.0);
                r.home_date = Some(hl.0);
                r.parity = M::adr_parity(hl.1, ratio, M::usd_per_local(ccy, fl.1));
                let p = M::premium_bp(al.1, r.parity);
                r.prem = Some(p);
                let n = r.hist.len();
                let base = &r.hist[n.saturating_sub(61)..n.saturating_sub(1)];
                r.mean = (!base.is_empty()).then(|| base.iter().sum::<f64>() / base.len() as f64);
                r.z = M::zscore(base, p);
            }
            r
        })
        .collect()
}

pub async fn adr(y: &Yahoo) -> Result<Vec<AdrRow>, String> {
    use futures_util::StreamExt;
    let mut syms: Vec<String> = ADR_PAIRS.iter().flat_map(|p| [p.0.to_string(), p.1.to_string(), fx_symbol(p.3)]).collect();
    syms.sort();
    syms.dedup();
    let closes: Closes = futures_util::stream::iter(syms)
        .map(|s| async move {
            let v = match y.chart(&s, "1y", "1d").await {
                Ok(v) => v,
                Err(_) => y.chart(&s, "1y", "1d").await.unwrap_or_default(), // one retry
            };
            let (d, c) = unadjusted_closes(&v);
            (s, d.into_iter().zip(c).collect::<Vec<_>>())
        })
        .buffer_unordered(6)
        .collect()
        .await;
    if closes.values().all(|v| v.is_empty()) {
        return Err("no data".into());
    }
    Ok(adr_build(&closes))
}

pub fn demo_adr(today: NaiveDate) -> Vec<AdrRow> {
    let start = today - Duration::days(260);
    let days: Vec<NaiveDate> = (0..260).map(|i| start + Duration::days(i)).filter(|d| d.weekday().num_days_from_monday() < 5).collect();
    let mut closes = Closes::new();
    for &(adr, home, ratio, ccy) in &ADR_PAIRS {
        let mut rnd = crate::demo::Rng::new(seed(adr));
        let fxq = match ccy {
            "TWD" => 32.4,
            "HKD" => 7.85,
            "JPY" => 158.0,
            "INR" => 84.0,
            "AUD" => 0.69,
            "EUR" => 1.12,
            "DKK" => 6.6,
            _ => 1.33,
        };
        let lvl = match adr {
            "TSM" => 900.0,
            "HDB" => 400.0,
            "IBN" => 200.0,
            "INFY" => 100.0,
            _ => 0.0,
        };
        let (mut h, mut prem) = (100.0f64, lvl);
        let (mut hs, mut ad, mut fx) = (vec![], vec![], vec![]);
        for &d in &days {
            h *= rnd.gauss(0.0, 0.015).exp();
            prem = 0.95 * prem + 0.05 * lvl + rnd.gauss(0.0, 25.0);
            hs.push((d, h * if home.ends_with(".L") { 100.0 } else { 1.0 }));
            ad.push((d, h * ratio * M::usd_per_local(ccy, fxq) * (1.0 + prem / 1e4)));
            fx.push((d, fxq));
        }
        closes.insert(adr.into(), ad);
        closes.insert(home.into(), hs);
        closes.insert(fx_symbol(ccy), fx);
    }
    adr_build(&closes)
}

// ---------------------------------------------------------------- FVD (rv/fvd.py)

/// (continuous future, cash index, ETF whose trailing yield stands in for q, name)
pub const FVD_ROWS: [(&str, &str, &str, &str); 4] =
    [("ES=F", "^GSPC", "SPY", "S&P 500"), ("NQ=F", "^NDX", "QQQ", "Nasdaq 100"), ("RTY=F", "^RUT", "IWM", "Russell 2000"), ("YM=F", "^DJI", "DIA", "Dow")];

type EtTime = DateTime<chrono_tz::Tz>;

#[derive(Clone, Debug, Default)]
pub struct FvdRow {
    pub fut: String,
    pub idx: String,
    pub contract: String,
    pub expiry: Option<NaiveDate>,
    /// Bill as a continuous rate, and as quoted (discount basis).
    pub r: f64,
    pub bill: f64,
    pub q: Option<f64>,
    /// Implied financing on every 15th synchronous minute.
    pub series: Vec<(EtTime, f64)>,
    /// None when there is no data; else (at, future, cash).
    pub at: Option<(EtTime, f64, f64)>,
    pub dte: i64,
    pub fair: f64,
    pub basis: f64,
    pub fair_basis: f64,
    pub mis: f64,
    pub mis_bp: f64,
    pub r_impl: Option<f64>,
}

/// Years to the 09:30 ET special opening quotation on the expiry date.
fn fvd_t(expiry: NaiveDate, at: EtTime) -> f64 {
    use chrono::TimeZone;
    let exp = chrono_tz::America::New_York.from_local_datetime(&expiry.and_hms_opt(9, 30, 0).unwrap()).earliest().unwrap();
    ((exp - at).num_milliseconds() as f64 / 1000.0 / (365.0 * 86400.0)).max(0.0)
}

pub struct FvdMeta {
    pub expiry: Option<NaiveDate>,
    pub contract: String,
}

pub fn fvd_compute(
    pairs: &std::collections::HashMap<String, Vec<(EtTime, f64, f64)>>,
    meta: &std::collections::HashMap<String, FvdMeta>,
    ylds: &std::collections::HashMap<String, f64>,
    bill: f64,
) -> Vec<FvdRow> {
    let r = M::bill_to_cont(bill, 91);
    FVD_ROWS
        .iter()
        .map(|&(fut, idx, etf, _)| {
            let m = meta.get(fut);
            let mut row = FvdRow {
                fut: fut.into(),
                idx: idx.into(),
                r,
                bill,
                q: ylds.get(etf).copied(),
                contract: m.map(|m| m.contract.as_str()).filter(|c| !c.is_empty()).unwrap_or(fut).split('.').next().unwrap_or(fut).into(),
                expiry: m.and_then(|m| m.expiry),
                ..Default::default()
            };
            let pts = pairs.get(fut).map(|v| v.as_slice()).unwrap_or(&[]);
            let (Some(exp), Some(q), Some(&last)) = (row.expiry, row.q, pts.last()) else { return row };
            for &(ts, f, s) in pts.iter().step_by(15).chain(std::iter::once(&last)) {
                if let Some(ri) = M::implied_financing(f, s, q, fvd_t(exp, ts)) {
                    row.series.push((ts, ri));
                }
            }
            let (at, f, s) = last;
            let t = fvd_t(exp, at);
            let fair = M::fair_future(s, r, q, t);
            row.at = Some(last);
            row.dte = (exp - at.date_naive()).num_days();
            row.fair = fair;
            row.basis = f - s;
            row.fair_basis = fair - s;
            row.mis = f - fair;
            row.mis_bp = M::premium_bp(f, fair);
            row.r_impl = M::implied_financing(f, s, q, t);
            row
        })
        .collect()
}

fn minute_closes(v: &Value) -> Vec<(i64, f64)> {
    let close = &v["indicators"]["quote"][0]["close"];
    v["timestamp"].as_array().into_iter().flatten().enumerate().filter_map(|(i, t)| Some((t.as_i64()?, close[i].as_f64()?))).collect()
}

pub async fn fvd(y: &Yahoo) -> Result<Vec<FvdRow>, String> {
    use futures_util::StreamExt;
    use std::collections::HashMap;
    let et = chrono_tz::America::New_York;
    let syms: Vec<String> = FVD_ROWS.iter().flat_map(|r| [r.0.to_string(), r.1.to_string()]).collect();
    let mins: HashMap<String, Vec<(i64, f64)>> = futures_util::stream::iter(syms)
        .map(|s| async move {
            let v = y.chart(&s, "5d", "1m").await.map(|v| minute_closes(&v)).unwrap_or_default();
            (s, v)
        })
        .buffer_unordered(8)
        .collect()
        .await;
    // the same minute on both legs, so the 16:00-17:00 futures session never leaks into the basis
    let mut pairs = HashMap::new();
    for (fut, idx, _, _) in FVD_ROWS {
        let cash: HashMap<i64, f64> = mins.get(idx).into_iter().flatten().copied().collect();
        let v: Vec<(EtTime, f64, f64)> = mins
            .get(fut)
            .into_iter()
            .flatten()
            .filter_map(|&(t, f)| Some((DateTime::from_timestamp(t, 0)?.with_timezone(&et), f, *cash.get(&t)?)))
            // the index's 16:00:00 point is its closing print, but the futures 16:00 bar runs into
            // the after-hours session (yfinance drops that index stub too)
            .filter(|(at, _, _)| at.time() < chrono::NaiveTime::from_hms_opt(16, 0, 0).unwrap())
            .collect();
        pairs.insert(fut.to_string(), v);
    }
    let futs: Vec<&str> = FVD_ROWS.iter().map(|r| r.0).collect();
    let url = format!("https://query1.finance.yahoo.com/v7/finance/quote?symbols={}", enc(&futs.join(",")));
    let mut meta = HashMap::new();
    if let Ok(v) = y.get_crumbed(&url).await {
        for q in v["quoteResponse"]["result"].as_array().into_iter().flatten() {
            let exp = q["expireIsoDate"].as_str().and_then(|s| NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok());
            let sym = q["symbol"].as_str().unwrap_or("").to_string();
            meta.insert(sym, FvdMeta { expiry: exp, contract: q["underlyingSymbol"].as_str().unwrap_or("").into() });
        }
    }
    let etfs: Vec<String> = FVD_ROWS.iter().map(|r| r.2.to_string()).collect();
    let got: Vec<(String, Option<f64>)> = futures_util::stream::iter(etfs)
        .map(|e| async move {
            let q = summary(y, &e, "summaryDetail").await.ok().and_then(|d| {
                let sd = &d["summaryDetail"];
                sd["yield"]["raw"].as_f64().or(sd["trailingAnnualDividendYield"]["raw"].as_f64())
            });
            (e, q)
        })
        .buffer_unordered(4)
        .collect()
        .await;
    let ylds: HashMap<String, f64> = got.into_iter().filter_map(|(e, q)| Some((e, q?))).collect();
    let irx = y.chart("^IRX", "5d", "1d").await?;
    let bill = minute_closes(&irx).last().map(|x| x.1 / 100.0).ok_or("no bill rate")?;
    if pairs.values().all(|v| v.is_empty()) {
        return Err("no data".into());
    }
    Ok(fvd_compute(&pairs, &meta, &ylds, bill))
}

pub fn demo_fvd() -> Vec<FvdRow> {
    use chrono::{Local, Timelike};
    use std::collections::HashMap;
    let et = chrono_tz::America::New_York;
    let now = Utc::now().with_timezone(&et).with_second(0).unwrap().with_nanosecond(0).unwrap();
    let exp = Local::now().date_naive() + Duration::days(60);
    let (mut pairs, mut meta, mut ylds) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (fut, _, etf, _) in FVD_ROWS {
        let mut rnd = crate::demo::Rng::new(seed(fut));
        let mut s: f64 = match fut {
            "ES=F" => 7600.0,
            "NQ=F" => 29000.0,
            "RTY=F" => 2700.0,
            _ => 52000.0,
        };
        let q = 0.005 + rnd.uniform() * 0.01;
        let mut pts = vec![];
        for k in (1..=600).rev() {
            let ts = now - Duration::minutes(k);
            s *= rnd.gauss(0.0, 0.0004).exp();
            let t = (exp - ts.date_naive()).num_days() as f64 / 365.0;
            let prem = 0.0003 + rnd.gauss(0.0, 0.0002);
            pts.push((ts, s * ((0.0415 - q) * t).exp() * (1.0 + prem), s));
        }
        pairs.insert(fut.to_string(), pts);
        meta.insert(fut.to_string(), FvdMeta { expiry: Some(exp), contract: format!("{}Z6", &fut[..fut.len() - 2]) });
        ylds.insert(etf.to_string(), q);
    }
    fvd_compute(&pairs, &meta, &ylds, 0.0407)
}
