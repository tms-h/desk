//! Market screens' data (desk/gc.py, wirp.py, universe.py): the Treasury curve from FRED, fed funds
//! futures for WIRP, and the S&P 500 + ASX 200 universe for EQS and MOST.
//!
//! The maths is pure and checked against tests/vectors_{gc,wirp}.json. Fetches run on the data
//! thread and share ~/.cache/desk with the Python app (same files, same shapes), so either build
//! starts from the other's last snapshot.
use chrono::{Datelike, Duration as CDuration, NaiveDate};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

// ---------------------------------------------------------------- disk cache (market.py load_json/save_json)

pub(crate) fn cache_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache/desk")
}

/// (age seconds, payload) from ~/.cache/desk/<name>.
pub fn load_json(name: &str) -> Option<(f64, Value)> {
    let p = cache_dir().join(name);
    let age = std::fs::metadata(&p).ok()?.modified().ok()?.elapsed().unwrap_or_default().as_secs_f64();
    Some((age, serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()?))
}

pub fn save_json(name: &str, v: &Value) {
    let d = cache_dir();
    let _ = std::fs::create_dir_all(&d);
    let tmp = d.join(format!("{name}.tmp"));
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, d.join(name));
    }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

// ---------------------------------------------------------------- GC

pub const TENORS: [(&str, &str); 11] = [
    ("1M", "DGS1MO"),
    ("3M", "DGS3MO"),
    ("6M", "DGS6MO"),
    ("1Y", "DGS1"),
    ("2Y", "DGS2"),
    ("3Y", "DGS3"),
    ("5Y", "DGS5"),
    ("7Y", "DGS7"),
    ("10Y", "DGS10"),
    ("20Y", "DGS20"),
    ("30Y", "DGS30"),
];
const GC_URL: &str = "https://fred.stlouisfed.org/graph/fredgraph.csv";
const GC_TTL: f64 = 3600.0;

#[derive(Clone, Debug)]
pub struct Curve {
    pub asof: NaiveDate,
    /// Percent, one per tenor.
    pub y: Vec<Option<f64>>,
}

#[derive(Clone, Debug)]
pub struct Gc {
    pub now: Curve,
    pub m1: Option<Curve>,
    pub y1: Option<Curve>,
    /// Daily 10Y − 2Y in bp, last ~13 months.
    pub s2s10: Vec<(NaiveDate, f64)>,
    /// Fetch status: false while a refresh is still coming.
    pub done: bool,
    pub stale: bool,
}

pub fn gc_parse(text: &str) -> Result<Gc, String> {
    let mut lines = text.lines();
    let head: Vec<&str> = lines.next().ok_or("empty curve")?.split(',').map(str::trim).collect();
    let dcol = head.iter().position(|h| *h == "observation_date" || *h == "DATE").ok_or("no date column")?;
    let cols: Vec<Option<usize>> = TENORS.iter().map(|(_, id)| head.iter().position(|h| h == id)).collect();
    let mut rows: Vec<(NaiveDate, Vec<Option<f64>>)> = vec![];
    for l in lines {
        let f: Vec<&str> = l.split(',').collect();
        let Some(d) = f.get(dcol).and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok()) else { continue };
        let ys: Vec<Option<f64>> =
            cols.iter().map(|c| c.and_then(|c| f.get(c)).and_then(|s| s.trim().parse::<f64>().ok())).collect();
        if ys.iter().filter(|v| v.is_some()).count() >= 6 {
            rows.push((d, ys));
        }
    }
    if rows.is_empty() {
        return Err("empty curve".into());
    }
    rows.sort_by_key(|r| r.0);
    let last = rows.last().unwrap().0;
    rows.retain(|r| r.0 >= last - CDuration::days(400)); // FRED may ignore cosd
    let at_or_before = |day: NaiveDate| rows.iter().rev().find(|r| r.0 <= day).map(|r| Curve { asof: r.0, y: r.1.clone() });
    let now = Curve { asof: last, y: rows.last().unwrap().1.clone() };
    let s2s10 = rows.iter().filter_map(|(d, y)| Some((*d, (y[8]? - y[4]?) * 100.0))).collect();
    Ok(Gc {
        m1: at_or_before(last - CDuration::days(30)),
        y1: at_or_before(last - CDuration::days(365)),
        now,
        s2s10,
        done: true,
        stale: false,
    })
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Per-tenor change from ref to now, in bp.
pub fn deltas(now: &Curve, r: Option<&Curve>) -> Vec<Option<f64>> {
    let Some(r) = r else { return vec![None; now.y.len()] };
    now.y.iter().zip(&r.y).map(|(v, w)| Some(round1((v.as_ref()? - w.as_ref()?) * 100.0))).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub now: f64,
    pub m1: Option<f64>,
    pub y1: Option<f64>,
    pub lo: f64,
    pub hi: f64,
}

/// 2s10s now, 1M and 1Y ago (bp), and the 13-month low/high.
pub fn spread_stats(s: &[(NaiveDate, f64)]) -> Option<Spread> {
    let &(last, now) = s.last()?;
    let back = |days: i64| s.iter().rev().find(|(d, _)| *d <= last - CDuration::days(days)).map(|x| round1(x.1));
    let lo = s.iter().map(|x| x.1).fold(f64::INFINITY, f64::min);
    let hi = s.iter().map(|x| x.1).fold(f64::NEG_INFINITY, f64::max);
    Some(Spread { now: round1(now), m1: back(30), y1: back(365), lo: round1(lo), hi: round1(hi) })
}

pub fn demo_gc(today: NaiveDate) -> Gc {
    let c = |d: i64, y: [f64; 11]| Curve { asof: today - CDuration::days(d), y: y.iter().map(|v| Some(*v)).collect() };
    let s = (0..400)
        .map(|i| (today - CDuration::days(400 - i), 8.0 + 40.0 * i as f64 / 400.0 + 6.0 * (((i * 7919) % 13 - 6) as f64) / 6.0))
        .collect();
    Gc {
        now: c(0, [4.05, 3.98, 3.86, 3.70, 3.55, 3.53, 3.62, 3.78, 4.02, 4.52, 4.58]),
        m1: Some(c(30, [4.18, 4.10, 3.97, 3.79, 3.66, 3.62, 3.70, 3.84, 4.08, 4.57, 4.63])),
        y1: Some(c(365, [5.30, 5.12, 4.83, 4.45, 4.02, 3.88, 3.82, 3.92, 4.10, 4.48, 4.40])),
        s2s10: s,
        done: true,
        stale: false,
    }
}

/// Cache first (shown at once), then FRED unless the cache is younger than an hour.
pub async fn gc_fetch(y: &crate::live::Yahoo, send: &impl Fn(Result<Gc, String>)) {
    let mut have = false;
    if let Some((age, Value::String(text))) = load_json("gc.csv.json")
        && let Ok(mut g) = gc_parse(&text)
    {
        have = true;
        g.stale = age > 86400.0 * 2.0;
        g.done = age < GC_TTL;
        send(Ok(g.clone()));
        if g.done {
            return;
        }
    }
    let ids: Vec<&str> = TENORS.iter().map(|t| t.1).collect();
    let start = chrono::Local::now().date_naive() - CDuration::days(400);
    let url = format!("{GC_URL}?id={}&cosd={start}", ids.join(","));
    match y.get_text(&url).await.and_then(|t| gc_parse(&t).map(|g| (t, g))) {
        Ok((text, g)) => {
            save_json("gc.csv.json", &Value::String(text));
            send(Ok(g));
        }
        Err(e) => send(Err(if have { "stale".into() } else { e })),
    }
}

// ---------------------------------------------------------------- WIRP

/// FOMC decision days (second day of each meeting), from the Fed's published 2026 calendar.
pub const FOMC: [(i32, u32, u32); 8] =
    [(2026, 1, 28), (2026, 3, 18), (2026, 4, 29), (2026, 6, 17), (2026, 7, 29), (2026, 9, 16), (2026, 10, 28), (2026, 12, 9)];
const CODES: &[u8] = b"FGHJKMNQUVXZ";
const MONTHS: usize = 14;
const WIRP_TTL: f64 = 900.0;
pub type Ym = (i32, u32);

pub fn fomc() -> Vec<NaiveDate> {
    FOMC.iter().filter_map(|&(y, m, d)| NaiveDate::from_ymd_opt(y, m, d)).collect()
}

pub fn contract(y: i32, m: u32) -> String {
    format!("ZQ{}{:02}.CBT", CODES[m as usize - 1] as char, y.rem_euclid(100))
}

pub fn months_from(d: NaiveDate, n: usize) -> Vec<Ym> {
    let (mut y, mut m) = (d.year(), d.month());
    (0..n)
        .map(|_| {
            let k = (y, m);
            (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            k
        })
        .collect()
}

pub fn meeting_in(y: i32, m: u32, meetings: &[NaiveDate]) -> Option<NaiveDate> {
    meetings.iter().copied().find(|d| d.year() == y && d.month() == m)
}

fn days_in(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - NaiveDate::from_ymd_opt(y, m, 1).unwrap()).num_days() as u32
}

/// Rate implied for after `meet` (percent), and which contract gave it. Prefer the next month's
/// contract when that month has no meeting; otherwise back it out of the meeting month's average.
pub fn post_meeting_rate(meet: NaiveDate, pre: f64, implied: &BTreeMap<Ym, f64>, meetings: &[NaiveDate]) -> Option<(f64, String)> {
    let (y, m) = (meet.year(), meet.month());
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    if let Some(v) = implied.get(&(ny, nm))
        && meeting_in(ny, nm, meetings).is_none()
    {
        return Some((*v, contract(ny, nm)));
    }
    let v = implied.get(&(y, m))?;
    let (n, d) = (days_in(y, m) as f64, meet.day() as f64);
    (n - d >= 1.0).then(|| ((v * n - pre * d) / (n - d), contract(y, m)))
}

/// Probabilities over moves in bp, splitting the implied change between the two nearest multiples
/// of 25bp (FedWatch style). Probabilities sum to 1.
pub fn odds(pre: f64, post: f64) -> Vec<(i64, f64)> {
    let step = 0.25;
    let mv = (post - pre) / step;
    let lo = mv.floor();
    let frac = mv - lo;
    let mut out = vec![(lo as i64 * 25, 1.0 - frac)];
    if frac > 1e-9 {
        out.push(((lo as i64 + 1) * 25, frac));
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct Wirp {
    pub effr: Option<f64>,
    pub effr_day: Option<NaiveDate>,
    pub lo: Option<f64>,
    pub hi: Option<f64>,
    /// (year, month) -> 100 − price.
    pub implied: BTreeMap<Ym, f64>,
    pub settle_day: Option<NaiveDate>,
    pub done: bool,
    pub stale: bool,
}

fn date_opt(v: &Value) -> Option<NaiveDate> {
    v.as_str().and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
}

/// Same JSON as wirp.py _to_json (keys "2027-1", no zero padding).
pub fn wirp_to_json(d: &Wirp) -> Value {
    let imp: serde_json::Map<String, Value> = d.implied.iter().map(|((y, m), v)| (format!("{y}-{m}"), json!(v))).collect();
    let ds = |x: Option<NaiveDate>| x.map(|d| d.to_string());
    json!({"effr": d.effr, "effr_day": ds(d.effr_day), "lo": d.lo, "hi": d.hi, "implied": imp, "settle_day": ds(d.settle_day)})
}

pub fn wirp_from_json(j: &Value) -> Option<Wirp> {
    let implied = j["implied"]
        .as_object()?
        .iter()
        .filter_map(|(k, v)| {
            let (y, m) = k.split_once('-')?;
            Some(((y.parse().ok()?, m.parse().ok()?), num(v)?))
        })
        .collect();
    Some(Wirp {
        effr: num(&j["effr"]),
        effr_day: date_opt(&j["effr_day"]),
        lo: num(&j["lo"]),
        hi: num(&j["hi"]),
        implied,
        settle_day: date_opt(&j["settle_day"]),
        done: true,
        stale: false,
    })
}

pub fn demo_wirp(t: NaiveDate) -> Wirp {
    let path = [3.885, 3.80, 3.72, 3.66, 3.60, 3.55, 3.50, 3.47, 3.45, 3.44, 3.43, 3.43, 3.42, 3.42];
    Wirp {
        effr: Some(3.88),
        effr_day: Some(t - CDuration::days(1)),
        lo: Some(3.75),
        hi: Some(4.00),
        implied: months_from(t, MONTHS).into_iter().zip(path).collect(),
        settle_day: Some(t - CDuration::days(1)),
        done: true,
        stale: false,
    }
}

/// Last (date, value) of a FRED daily series over the past 20 days.
async fn fred_last(y: &crate::live::Yahoo, sid: &str) -> Option<(NaiveDate, f64)> {
    let start = chrono::Local::now().date_naive() - CDuration::days(20);
    let t = y.get_text(&format!("{GC_URL}?id={sid}&cosd={start}")).await.ok()?;
    let lines: Vec<&str> = t.lines().skip(1).collect();
    lines.into_iter().rev().find_map(|l| {
        let (d, v) = l.split_once(',')?;
        Some((NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok()?, v.trim().parse().ok()?))
    })
}

/// Last daily close and its exchange-local date for one contract.
async fn zq_close(y: &crate::live::Yahoo, sym: &str) -> Option<(NaiveDate, f64)> {
    let v = y.chart(sym, "5d", "1d").await.ok()?;
    let off = v["meta"]["gmtoffset"].as_i64().unwrap_or(0);
    let ts = v["timestamp"].as_array()?;
    let cl = v["indicators"]["quote"][0]["close"].as_array()?;
    ts.iter().zip(cl).rev().find_map(|(t, c)| {
        let dt = chrono::DateTime::from_timestamp(t.as_i64()? + off, 0)?.naive_utc();
        // the evening session (from 18:00 ET Sunday) trades for the next day, as yfinance dates it
        let d = dt.date() + CDuration::days(if chrono::Timelike::hour(&dt) >= 17 { 1 } else { 0 });
        Some((d, num(c)?))
    })
}

pub async fn wirp_fetch(y: &crate::live::Yahoo, send: &impl Fn(Result<Wirp, String>)) {
    let mut have = false;
    if let Some((age, j)) = load_json("wirp.json")
        && let Some(mut d) = wirp_from_json(&j)
    {
        have = true;
        d.stale = age > 86400.0 * 3.0;
        d.done = age < WIRP_TTL;
        send(Ok(d.clone()));
        if d.done {
            return;
        }
    }
    let keys = months_from(chrono::Local::now().date_naive(), MONTHS);
    let syms: Vec<String> = keys.iter().map(|&(yy, m)| contract(yy, m)).collect();
    let futs = syms.iter().map(|s| zq_close(y, s));
    let got = futures_util::future::join_all(futs).await;
    let mut d = Wirp { done: true, ..Default::default() };
    for (k, g) in keys.iter().zip(got) {
        if let Some((day, px)) = g {
            d.implied.insert(*k, ((100.0 - px) * 1e4).round() / 1e4);
            d.settle_day = d.settle_day.max(Some(day));
        }
    }
    if d.implied.is_empty() {
        return send(Err(if have { "stale".into() } else { "no ZQ quotes".into() }));
    }
    let (e, lo, hi) = futures_util::join!(fred_last(y, "EFFR"), fred_last(y, "DFEDTARL"), fred_last(y, "DFEDTARU"));
    (d.effr, d.effr_day) = (e.map(|x| x.1), e.map(|x| x.0));
    (d.lo, d.hi) = (lo.map(|x| x.1), hi.map(|x| x.1));
    save_json("wirp.json", &wirp_to_json(&d));
    send(Ok(d));
}

// ---------------------------------------------------------------- universe (EQS, MOST)

const SPX_URL: &str = "https://raw.githubusercontent.com/datasets/s-and-p-500-companies/main/data/constituents.csv";
const ASX_URL: &str = "https://en.wikipedia.org/wiki/S%26P/ASX_200";
const QUOTE_URL: &str = "https://query1.finance.yahoo.com/v7/finance/quote";
const FIELDS: &str = "symbol,shortName,regularMarketPrice,regularMarketChangePercent,regularMarketVolume,\
averageDailyVolume3Month,marketCap,trailingPE,fiftyTwoWeekLow,fiftyTwoWeekHigh,currency,regularMarketTime";
const KEEP: [&str; 11] = [
    "regularMarketPrice",
    "regularMarketChangePercent",
    "regularMarketVolume",
    "averageDailyVolume3Month",
    "marketCap",
    "trailingPE",
    "fiftyTwoWeekLow",
    "fiftyTwoWeekHigh",
    "currency",
    "regularMarketTime",
    "shortName",
];
const LIST_TTL: f64 = 7.0 * 86400.0;
const QUOTE_TTL: f64 = 300.0;
const CHUNK: usize = 100;

pub const SECTORS: [(&str, &str); 11] = [
    ("Information Technology", "Tech"),
    ("Health Care", "Health"),
    ("Financials", "Fin"),
    ("Consumer Discretionary", "Disc"),
    ("Communication Services", "Comm"),
    ("Industrials", "Indu"),
    ("Consumer Staples", "Stapl"),
    ("Energy", "Energy"),
    ("Utilities", "Util"),
    ("Real Estate", "RE"),
    ("Materials", "Mater"),
];

fn short_sector(s: &str) -> String {
    let s = s.trim();
    SECTORS.iter().find(|x| x.0 == s).map(|x| x.1.to_string()).unwrap_or_else(|| {
        let c: String = s.chars().take(6).collect();
        if c.is_empty() { "–".into() } else { c }
    })
}

#[derive(Clone, Debug)]
pub struct Row {
    pub sym: String,
    /// Display code (".AX" dropped).
    pub code: String,
    pub name: String,
    pub sector: String,
    pub asx: bool,
    pub px: f64,
    pub chg: f64,
    /// US$ (ASX converted at AUDUSD).
    pub cap: Option<f64>,
    pub pe: Option<f64>,
    /// Where spot sits in the 52-week range, 0..1.
    pub r52: Option<f64>,
    /// Price × volume in US$.
    pub turnover: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Uni {
    pub rows: Vec<Row>,
    pub members: usize,
    /// Quote chunks done / total while loading.
    pub done: usize,
    pub total: usize,
    pub finished: bool,
    /// Age of the disk snapshot being shown, until a refresh lands.
    pub cached_age: Option<f64>,
    pub fetched: Option<std::time::Instant>,
    pub stale: bool,
    pub err: String,
}

/// Joined member + quote rows (Python universe.rows), members without a price skipped.
pub fn join_rows(members: &serde_json::Map<String, Value>, quotes: &serde_json::Map<String, Value>, audusd: f64) -> Vec<Row> {
    let fx = if audusd > 0.0 { audusd } else { 0.65 };
    let mut out = vec![];
    for (sym, m) in members {
        let Some(q) = quotes.get(sym) else { continue };
        let Some(px) = num(&q["regularMarketPrice"]) else { continue };
        let asx = m["mkt"].as_str() == Some("ASX");
        let cap = num(&q["marketCap"]).filter(|c| *c != 0.0).map(|c| if asx { c * fx } else { c });
        let (lo, hi) = (num(&q["fiftyTwoWeekLow"]), num(&q["fiftyTwoWeekHigh"]));
        let vol = num(&q["regularMarketVolume"]).unwrap_or(0.0);
        out.push(Row {
            sym: sym.clone(),
            code: m["code"].as_str().unwrap_or(sym).trim_end_matches(".AX").to_string(),
            name: m["name"].as_str().unwrap_or("").to_string(),
            sector: m["sector"].as_str().unwrap_or("–").to_string(),
            asx,
            px,
            chg: num(&q["regularMarketChangePercent"]).unwrap_or(0.0),
            cap,
            pe: num(&q["trailingPE"]),
            r52: match (lo, hi) {
                (Some(lo), Some(hi)) if hi > lo && hi != 0.0 => Some((px - lo) / (hi - lo)),
                _ => None,
            },
            turnover: px * vol * if asx { fx } else { 1.0 },
        });
    }
    out
}

fn strip_tags(s: &str) -> String {
    static TAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"<[^>]*>").unwrap());
    TAG.replace_all(s, "")
        .replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&quot;", "\"")
        .replace("&nbsp;", " ")
        .trim()
        .to_string()
}

/// Code / company / sector rows from Wikipedia's S&P/ASX 200 table.
pub fn parse_asx(html: &str) -> Vec<(String, String, String)> {
    let Some(i) = html.find(">Code</th>") else { return vec![] };
    let end = html[i..].find("</table>").map(|e| i + e).unwrap_or(html.len());
    let td = regex::Regex::new(r"(?s)<td[^>]*>(.*?)</td>").unwrap();
    html[i..end]
        .split("<tr")
        .filter_map(|tr| {
            let c: Vec<String> = td.captures_iter(tr).map(|m| strip_tags(&m[1])).collect();
            (c.len() >= 3 && !c[0].is_empty()).then(|| (c[0].clone(), c[1].clone(), c[2].clone()))
        })
        .collect()
}

async fn fetch_members(y: &crate::live::Yahoo) -> Result<serde_json::Map<String, Value>, String> {
    let mut out = serde_json::Map::new();
    let csv = y.get_text(SPX_URL).await?;
    let mut lines = csv.lines();
    let head: Vec<&str> = lines.next().unwrap_or("").split(',').collect();
    let col = |n: &str| head.iter().position(|h| h.trim() == n);
    let (ci, ni, si) = (col("Symbol").ok_or("no Symbol")?, col("Security").ok_or("no Security")?, col("GICS Sector").ok_or("no sector")?);
    for l in lines {
        let f = split_csv(l);
        let (Some(code), Some(name), Some(sec)) = (f.get(ci), f.get(ni), f.get(si)) else { continue };
        let code = code.trim();
        out.insert(code.replace('.', "-"), json!({"code": code, "name": name, "sector": short_sector(sec), "mkt": "US"}));
    }
    let asx = parse_asx(&y.get_text(ASX_URL).await?);
    if asx.len() < 150 {
        return Err("ASX table not found".into());
    }
    for (code, name, sec) in asx {
        let c = format!("{code}.AX");
        out.insert(c.clone(), json!({"code": c, "name": name, "sector": short_sector(&sec), "mkt": "ASX"}));
    }
    Ok(out)
}

/// One CSV line with quoted fields ("Apple Inc., Class A").
fn split_csv(l: &str) -> Vec<String> {
    let (mut out, mut cur, mut q) = (vec![], String::new(), false);
    for ch in l.chars() {
        match ch {
            '"' => q = !q,
            ',' if !q => out.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    out
}

async fn fetch_quotes(y: &crate::live::Yahoo, syms: &[String]) -> Result<Vec<Value>, String> {
    let url = format!("{QUOTE_URL}?symbols={}&fields={}", crate::live::enc(&syms.join(",")), crate::live::enc(FIELDS));
    let v = y.get_crumbed(&url).await?;
    Ok(v["quoteResponse"]["result"].as_array().cloned().unwrap_or_default())
}

/// Disk snapshot first, then constituents (weekly) and quotes (5 min), a chunk at a time.
pub async fn uni_fetch(y: &crate::live::Yahoo, send: &impl Fn(Result<Uni, String>)) {
    let mut members = load_json("members.json").and_then(|(age, v)| Some((age, v.as_object()?.clone())));
    let snap = load_json("universe-quotes.json");
    let mut quotes = snap.as_ref().and_then(|s| s.1["rows"].as_object().cloned()).unwrap_or_default();
    let mut audusd = snap.as_ref().and_then(|s| num(&s.1["audusd"])).unwrap_or(0.65);
    let mk = |m: &serde_json::Map<String, Value>, q: &serde_json::Map<String, Value>, fx: f64| Uni {
        rows: join_rows(m, q, fx),
        members: m.len(),
        ..Default::default()
    };
    if let (Some((_, m)), Some((age, _))) = (&members, &snap) {
        let fresh = *age < QUOTE_TTL;
        send(Ok(Uni { cached_age: Some(*age), finished: fresh, ..mk(m, &quotes, audusd) }));
        if fresh {
            return;
        }
    }
    let had = !quotes.is_empty();
    let fail = |e: String| send(Err(if had { "stale".into() } else { e }));
    if members.as_ref().is_none_or(|(age, _)| *age > LIST_TTL) {
        match fetch_members(y).await {
            Ok(m) if m.len() > 400 => {
                save_json("members.json", &Value::Object(m.clone()));
                members = Some((0.0, m));
            }
            Ok(_) | Err(_) if members.is_some() => {}
            Ok(_) => return fail("constituent list too short".into()),
            Err(e) => return fail(e),
        }
    }
    let m = members.map(|x| x.1).unwrap_or_default();
    let syms: Vec<String> = m.keys().cloned().collect();
    if let Ok(fx) = fetch_quotes(y, &["AUDUSD=X".to_string()]).await
        && let Some(p) = fx.first().and_then(|q| num(&q["regularMarketPrice"]))
    {
        audusd = p;
    }
    let mut failed = 0;
    let total = syms.len();
    for (i, part) in syms.chunks(CHUNK).enumerate() {
        match fetch_quotes(y, part).await {
            Ok(rs) => {
                for q in rs {
                    let Some(s) = q["symbol"].as_str() else { continue };
                    if m.contains_key(s) {
                        let row: serde_json::Map<String, Value> = KEEP.iter().map(|k| (k.to_string(), q[*k].clone())).collect();
                        quotes.insert(s.to_string(), Value::Object(row));
                    }
                }
            }
            Err(_) => failed += 1,
        }
        let done = ((i + 1) * CHUNK).min(total);
        if done < total {
            send(Ok(Uni { done, total, cached_age: snap.as_ref().map(|s| s.0), ..mk(&m, &quotes, audusd) }));
        }
    }
    if failed * CHUNK >= total {
        return fail("every quote request failed".into());
    }
    save_json("universe-quotes.json", &json!({"rows": quotes, "audusd": audusd}));
    let err = if failed > 0 { format!("{failed} chunks failed") } else { String::new() };
    send(Ok(Uni { finished: true, fetched: Some(std::time::Instant::now()), err, done: total, total, ..mk(&m, &quotes, audusd) }));
}

/// Fake but plausible universe for --demo.
pub fn demo_uni() -> Uni {
    let mut seed: u64 = 7;
    let mut rnd = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 11) as f64) / ((1u64 << 53) as f64)
    };
    let gauss = |r: &mut dyn FnMut() -> f64| {
        let (u, v) = (r().max(1e-12), r());
        (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
    };
    let us = ["Apex", "Northwind", "Contoso", "Globex", "Initech", "Umbrella", "Hooli", "Vandelay", "Stark", "Wayne", "Tyrell", "Cyberdyne"];
    let au = ["Koala", "Wattle", "Opal", "Banksia", "Dingo", "Pilbara", "Murray", "Uluru", "Barrier", "Kimberley"];
    let mut rows = vec![];
    for (asx, n, names) in [(false, 120, &us[..]), (true, 50, &au[..])] {
        for i in 0..n {
            let base = names[(rnd() * names.len() as f64) as usize % names.len()];
            let mut code: String = base.chars().take(3).collect::<String>().to_uppercase();
            if !asx {
                code.push((b'A' + (i % 26) as u8) as char);
            }
            let px = (if asx { 2.5 } else { 4.0 } + 0.9 * gauss(&mut rnd)).exp();
            let vol = (15.0 + 1.1 * gauss(&mut rnd)).exp();
            let cap = (24.0 + 1.2 * gauss(&mut rnd)).exp();
            let pe = (rnd() > 0.1).then(|| (3.1 + 0.5 * gauss(&mut rnd)).exp());
            rows.push(Row {
                sym: if asx { format!("{code}.AX") } else { code.clone() },
                code,
                name: format!("{base} {}", ["Corp", "Holdings", "Group", "Ltd"][i % 4]),
                sector: SECTORS[(rnd() * 11.0) as usize % 11].1.to_string(),
                asx,
                px,
                chg: 0.2 + 1.8 * gauss(&mut rnd),
                cap: Some(cap),
                pe,
                r52: Some(rnd()),
                turnover: px * vol,
            });
        }
    }
    Uni { members: rows.len(), rows, finished: true, ..Default::default() }
}

#[allow(dead_code)]
pub fn by_sym(rows: &[Row]) -> HashMap<&str, &Row> {
    rows.iter().map(|r| (r.sym.as_str(), r)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors(name: &str) -> Value {
        let p = format!("{}/../tests/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }
    fn ym(k: &str) -> Ym {
        let (y, m) = k.split_once('-').unwrap();
        (y.parse().unwrap(), m.parse().unwrap())
    }

    #[test]
    fn gc_matches_python() {
        let v = vectors("vectors_gc.json");
        let g = gc_parse(v["csv"].as_str().unwrap()).unwrap();
        let e = &v["expect"];
        assert_eq!(g.now.asof.to_string(), e["asof"].as_str().unwrap());
        assert_eq!(g.m1.as_ref().unwrap().asof.to_string(), e["m1_asof"].as_str().unwrap());
        assert_eq!(g.y1.as_ref().unwrap().asof.to_string(), e["y1_asof"].as_str().unwrap());
        for (key, r) in [("d1m_bp", g.m1.as_ref()), ("d1y_bp", g.y1.as_ref())] {
            let got = deltas(&g.now, r);
            let want = e[key].as_array().unwrap();
            assert_eq!(got.len(), want.len());
            for (a, b) in got.iter().zip(want) {
                assert!(close(a.unwrap(), b.as_f64().unwrap()), "{key}: {a:?} vs {b}");
            }
        }
        let s = spread_stats(&g.s2s10).unwrap();
        let w = &e["spread"];
        assert!(close(s.now, w["now"].as_f64().unwrap()));
        assert!(close(s.m1.unwrap(), w["m1"].as_f64().unwrap()));
        assert!(close(s.y1.unwrap(), w["y1"].as_f64().unwrap()));
        assert!(close(s.lo, w["lo"].as_f64().unwrap()));
        assert!(close(s.hi, w["hi"].as_f64().unwrap()));
    }

    #[test]
    fn wirp_matches_python() {
        let v = vectors("vectors_wirp.json");
        let meetings: Vec<NaiveDate> = v["fomc"].as_array().unwrap().iter().map(|d| date_opt(d).unwrap()).collect();
        assert_eq!(meetings, fomc());
        let base: BTreeMap<Ym, f64> = v["implied"].as_object().unwrap().iter().map(|(k, x)| (ym(k), x.as_f64().unwrap())).collect();
        for (k, s) in v["contracts"].as_object().unwrap() {
            let (y, m) = ym(k);
            assert_eq!(contract(y, m), s.as_str().unwrap());
        }
        let check = |got: Vec<(i64, f64)>, want: &Value| {
            let want = want.as_array().unwrap();
            assert_eq!(got.len(), want.len());
            for ((bp, p), w) in got.iter().zip(want) {
                assert_eq!(*bp, w[0].as_i64().unwrap());
                assert!(close(*p, w[1].as_f64().unwrap()), "{p} vs {}", w[1]);
            }
        };
        for c in v["odds_only"].as_array().unwrap() {
            check(odds(c["pre"].as_f64().unwrap(), c["post"].as_f64().unwrap()), &c["odds"]);
        }
        for c in v["cases"].as_array().unwrap() {
            // a case's own "implied" replaces the base map (as tests/test_vectors.py does)
            let imp: BTreeMap<Ym, f64> = match c["implied"].as_object() {
                Some(o) => o.iter().map(|(k, x)| (ym(k), x.as_f64().unwrap())).collect(),
                None => base.clone(),
            };
            let pre = c["pre"].as_f64().unwrap();
            let (post, src) = post_meeting_rate(date_opt(&c["meeting"]).unwrap(), pre, &imp, &meetings).unwrap();
            assert!(close(post, c["post"].as_f64().unwrap()), "{post} vs {}", c["post"]);
            assert_eq!(src, c["source"].as_str().unwrap());
            check(odds(pre, post), &c["odds"]);
        }
    }

    #[test]
    fn wirp_json_round_trips_python_shape() {
        let j = json!({"effr": 3.88, "effr_day": "2026-10-15", "lo": 3.75, "hi": 4.0,
            "implied": {"2026-10": 3.885, "2027-1": 4.135}, "settle_day": "2026-10-19"});
        let d = wirp_from_json(&j).unwrap();
        assert_eq!(d.implied[&(2027, 1)], 4.135);
        assert_eq!(wirp_to_json(&d), j);
    }

    #[test]
    fn asx_table_parses() {
        let html = r#"<table><tr><th>Code</th><th>Company</th><th>Sector</th></tr>
<tr><td id="a">360</td><td><a href="x">Life360</a></td><td>Information Technology</td><td>1</td></tr>
<tr><td>A2M</td><td><a>a2 Milk &amp; Co</a></td><td>Consumer Staples</td></tr></table>"#;
        let got = parse_asx(html);
        assert_eq!(got.len(), 2);
        assert_eq!(got[1], ("A2M".into(), "a2 Milk & Co".into(), "Consumer Staples".into()));
        assert_eq!(short_sector("Healthcare"), "Health");
        assert_eq!(split_csv(r#"BRK.B,"Berkshire, Inc",Financials"#), vec!["BRK.B", "Berkshire, Inc", "Financials"]);
    }
}
