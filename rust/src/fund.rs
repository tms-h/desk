//! Fundamentals, estimates, analyst data and daily closes for HIVG, DES, FA, EE and ANR.
//! Yahoo fetchers run on the data thread and return plain structs; demo blobs are built here too.
//! Mirrors desk/fund.py (which goes through yfinance) using the same Yahoo endpoints directly.
use crate::live::{Yahoo, enc};
use crate::options as O;
use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Daily {
    pub dates: Vec<NaiveDate>,
    pub closes: Vec<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Hivg {
    pub daily: Daily,
    /// (day, 30-day ATM IV) from the `desk record` database, oldest first.
    pub iv_hist: Vec<(NaiveDate, f64)>,
    pub iv_now: Option<f64>,
    /// The live IV snapshot has been tried (so "loading" can stop).
    pub iv_done: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Peer {
    pub symbol: String,
    pub n: HashMap<String, f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Des {
    pub n: HashMap<String, f64>,
    pub s: HashMap<String, String>,
    /// None while loading.
    pub daily: Option<Daily>,
    pub peers: Option<Vec<Peer>>,
}

impl Des {
    pub fn get(&self, k: &str) -> Option<f64> {
        self.n.get(k).copied()
    }
    pub fn text(&self, k: &str) -> &str {
        self.s.get(k).map(String::as_str).unwrap_or("")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Stmt {
    pub periods: Vec<NaiveDate>,
    pub rows: Vec<(String, Vec<Option<f64>>)>,
}

#[derive(Clone, Debug, Default)]
pub struct Fa {
    /// Income, balance sheet, cash flow.
    pub st: [Stmt; 3],
}

#[derive(Clone, Debug, Default)]
pub struct Est {
    pub period: String,
    pub avg: Option<f64>,
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub year_ago: Option<f64>,
    pub analysts: Option<f64>,
    pub growth: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Ee {
    pub eps: Vec<Est>,
    pub rev: Vec<Est>,
    /// period -> [90d, 60d, 30d, 7d ago, current]
    pub trend: HashMap<String, [Option<f64>; 5]>,
    /// (date, actual, estimate) oldest first.
    pub reported: Vec<(NaiveDate, f64, Option<f64>)>,
    pub next: Option<NaiveDate>,
}

#[derive(Clone, Debug, Default)]
pub struct Rec {
    pub period: String,
    /// strongBuy, buy, hold, sell, strongSell
    pub counts: [i64; 5],
}

#[derive(Clone, Debug, Default)]
pub struct Action {
    pub date: Option<NaiveDate>,
    pub firm: String,
    pub to: String,
    pub action: String,
    pub pt: Option<f64>,
    pub pt_prev: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Targets {
    pub current: Option<f64>,
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub mean: Option<f64>,
    pub median: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Anr {
    pub recs: Vec<Rec>,
    pub targets: Targets,
    pub actions: Vec<Action>,
    pub daily: Option<Daily>,
}

#[derive(Clone, Debug)]
pub enum Blob {
    Hivg(Hivg),
    Des(Des),
    Fa(Fa),
    Ee(Ee),
    Anr(Anr),
    Em(crate::rvdata::Em),
    EtfSnap(std::collections::HashMap<String, crate::rvdata::EtfRow>),
    EtfHold(crate::rvdata::Holdings),
    Adr(Vec<crate::rvdata::AdrRow>),
    Fvd(Vec<crate::rvdata::FvdRow>),
    Gc(crate::market::Gc),
    Wirp(crate::market::Wirp),
    Uni(crate::market::Uni),
    /// CONE: daily closes (2 years) for the realised-vol cone.
    Closes(Daily),
    /// PNL: the book's saved snapshots and live marks.
    Pnl(crate::pnl::Data),
}

/// (Yahoo timeseries type, label) per statement, as desk/fund.py STATEMENTS.
pub const STATEMENTS: [&[(&str, &str)]; 3] = [
    &[
        ("TotalRevenue", "Revenue"),
        ("CostOfRevenue", "Cost of revenue"),
        ("GrossProfit", "Gross profit"),
        ("ResearchAndDevelopment", "R&D"),
        ("SellingGeneralAndAdministration", "SG&A"),
        ("OperatingIncome", "Operating income"),
        ("EBITDA", "EBITDA"),
        ("NetIncome", "Net income"),
        ("DilutedEPS", "EPS (diluted)"),
    ],
    &[
        ("CashCashEquivalentsAndShortTermInvestments", "Cash & ST inv."),
        ("TotalAssets", "Total assets"),
        ("TotalDebt", "Total debt"),
        ("NetDebt", "Net debt"),
        ("TotalLiabilitiesNetMinorityInterest", "Total liabilities"),
        ("StockholdersEquity", "Equity"),
        ("WorkingCapital", "Working capital"),
        ("OrdinarySharesNumber", "Shares out"),
    ],
    &[
        ("OperatingCashFlow", "Operating CF"),
        ("CapitalExpenditure", "Capex"),
        ("FreeCashFlow", "Free CF"),
        ("RepurchaseOfCapitalStock", "Buybacks"),
        ("CashDividendsPaid", "Dividends"),
        ("StockBasedCompensation", "SBC"),
    ],
];

// ---------------------------------------------------------------- JSON helpers

/// Yahoo numbers come bare or as {raw, fmt}.
fn raw(v: &Value) -> Option<f64> {
    let x = if v.is_object() { &v["raw"] } else { v };
    x.as_f64().filter(|f| f.is_finite())
}
pub(crate) fn epoch_day(v: &Value) -> Option<NaiveDate> {
    let x = if v.is_object() { &v["raw"] } else { v };
    DateTime::from_timestamp(x.as_i64()?, 0).map(|d| d.date_naive())
}
fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

/// Flatten quoteSummary modules into numbers and strings; the first module to have a key wins.
fn flatten(r: &Value, modules: &[&str]) -> (HashMap<String, f64>, HashMap<String, String>) {
    let (mut n, mut s) = (HashMap::new(), HashMap::new());
    for m in modules {
        let Some(obj) = r[*m].as_object() else { continue };
        for (k, v) in obj {
            if let Some(x) = raw(v) {
                n.entry(k.clone()).or_insert(x);
            } else if let Some(t) = v.as_str() {
                s.entry(k.clone()).or_insert_with(|| t.to_string());
            }
        }
    }
    (n, s)
}

pub fn parse_daily(v: &Value) -> Daily {
    let off = v["meta"]["gmtoffset"].as_i64().unwrap_or(0);
    let ts = v["timestamp"].as_array().cloned().unwrap_or_default();
    let adj = &v["indicators"]["adjclose"][0]["adjclose"];
    let close = if adj.is_array() { adj } else { &v["indicators"]["quote"][0]["close"] };
    let mut d = Daily::default();
    for (i, t) in ts.iter().enumerate() {
        let (Some(t), Some(c)) = (t.as_i64(), close[i].as_f64()) else { continue };
        if let Some(day) = DateTime::from_timestamp(t + off, 0) {
            d.dates.push(day.date_naive());
            d.closes.push(c);
        }
    }
    d
}

pub fn parse_fa(v: &Value, quarterly: bool) -> Fa {
    let prefix = if quarterly { "quarterly" } else { "annual" };
    let mut series: HashMap<String, Vec<(NaiveDate, f64)>> = HashMap::new();
    for r in v["timeseries"]["result"].as_array().into_iter().flatten() {
        let Some(t) = r["meta"]["type"][0].as_str() else { continue };
        let Some(key) = t.strip_prefix(prefix) else { continue };
        let pts: Vec<(NaiveDate, f64)> = r[t]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| {
                let d = NaiveDate::parse_from_str(x["asOfDate"].as_str()?, "%Y-%m-%d").ok()?;
                Some((d, raw(&x["reportedValue"])?))
            })
            .collect();
        if !pts.is_empty() {
            series.insert(key.to_string(), pts);
        }
    }
    let mut fa = Fa::default();
    for (si, items) in STATEMENTS.iter().enumerate() {
        let mut periods: Vec<NaiveDate> = items.iter().filter_map(|(k, _)| series.get(*k)).flatten().map(|p| p.0).collect();
        periods.sort();
        periods.dedup();
        let rows: Vec<(String, Vec<Option<f64>>)> = items
            .iter()
            .filter_map(|(k, lab)| {
                let pts = series.get(*k)?;
                Some((lab.to_string(), periods.iter().map(|d| pts.iter().find(|p| p.0 == *d).map(|p| p.1)).collect()))
            })
            .collect();
        let keep: Vec<usize> = (0..periods.len()).filter(|&i| rows.iter().any(|r| r.1[i].is_some())).collect();
        fa.st[si] = Stmt {
            periods: keep.iter().map(|&i| periods[i]).collect(),
            rows: rows.into_iter().map(|(l, v)| (l, keep.iter().map(|&i| v[i]).collect())).collect(),
        };
    }
    fa
}

pub fn parse_ee(r: &Value) -> Ee {
    let mut ee = Ee::default();
    for t in r["earningsTrend"]["trend"].as_array().into_iter().flatten() {
        let p = text(&t["period"]);
        if !matches!(p.as_str(), "0q" | "+1q" | "0y" | "+1y") {
            continue;
        }
        let e = &t["earningsEstimate"];
        ee.eps.push(Est {
            period: p.clone(),
            avg: raw(&e["avg"]),
            low: raw(&e["low"]),
            high: raw(&e["high"]),
            year_ago: raw(&e["yearAgoEps"]),
            analysts: raw(&e["numberOfAnalysts"]),
            growth: raw(&e["growth"]),
        });
        let rv = &t["revenueEstimate"];
        ee.rev.push(Est {
            period: p.clone(),
            avg: raw(&rv["avg"]),
            low: raw(&rv["low"]),
            high: raw(&rv["high"]),
            year_ago: raw(&rv["yearAgoRevenue"]),
            analysts: raw(&rv["numberOfAnalysts"]),
            growth: raw(&rv["growth"]),
        });
        let tr = &t["epsTrend"];
        ee.trend.insert(p, ["90daysAgo", "60daysAgo", "30daysAgo", "7daysAgo", "current"].map(|k| raw(&tr[k])));
    }
    for h in r["earningsHistory"]["history"].as_array().into_iter().flatten() {
        if let (Some(d), Some(a)) = (epoch_day(&h["quarter"]), raw(&h["epsActual"])) {
            ee.reported.push((d, a, raw(&h["epsEstimate"])));
        }
    }
    ee.reported.sort_by_key(|r| r.0);
    ee.next = epoch_day(&r["calendarEvents"]["earnings"]["earningsDate"][0]);
    ee
}

pub fn parse_anr(r: &Value) -> Anr {
    let mut a = Anr::default();
    for t in r["recommendationTrend"]["trend"].as_array().into_iter().flatten() {
        let counts = ["strongBuy", "buy", "hold", "sell", "strongSell"].map(|k| t[k].as_i64().unwrap_or(0));
        a.recs.push(Rec { period: text(&t["period"]), counts });
    }
    let f = &r["financialData"];
    a.targets = Targets {
        current: raw(&f["currentPrice"]),
        low: raw(&f["targetLowPrice"]),
        high: raw(&f["targetHighPrice"]),
        mean: raw(&f["targetMeanPrice"]),
        median: raw(&f["targetMedianPrice"]),
    };
    for h in r["upgradeDowngradeHistory"]["history"].as_array().into_iter().flatten().take(40) {
        a.actions.push(Action {
            date: epoch_day(&h["epochGradeDate"]),
            firm: text(&h["firm"]),
            to: text(&h["toGrade"]),
            action: text(&h["action"]),
            pt: raw(&h["currentPriceTarget"]).filter(|v| *v != 0.0),
            pt_prev: raw(&h["priorPriceTarget"]).filter(|v| *v != 0.0),
        });
    }
    a
}

const DES_MODULES: &[&str] = &["financialData", "defaultKeyStatistics", "summaryDetail", "price", "assetProfile"];

pub fn parse_des(r: &Value) -> Des {
    let (n, s) = flatten(r, DES_MODULES);
    Des { n, s, daily: None, peers: None }
}

// ---------------------------------------------------------------- fetchers (data thread)

pub(crate) async fn summary(y: &Yahoo, sym: &str, modules: &str) -> Result<Value, String> {
    let url = format!("https://query2.finance.yahoo.com/v10/finance/quoteSummary/{}?modules={modules}", enc(sym));
    let v = y.get_crumbed(&url).await?;
    let r = &v["quoteSummary"]["result"][0];
    if r.is_null() { Err("no data".into()) } else { Ok(r.clone()) }
}

/// The last 2 years of adjusted daily closes, cut from the shared 3-year fetch (Yahoo's own "2y").
pub async fn daily(y: &Yahoo, sym: &str) -> Result<Daily, String> {
    let d = last_years(parse_daily(&*y.daily_bars(sym).await?), 2);
    if d.closes.len() < 2 { Err("no data".into()) } else { Ok(d) }
}

/// Keep the closes within `years` of the last one.
pub fn last_years(mut d: Daily, years: i32) -> Daily {
    let Some(&last) = d.dates.last() else { return d };
    let from = last.with_year(last.year() - years).unwrap_or(last - Duration::days(365 * years as i64));
    let n = d.dates.partition_point(|x| *x <= from);
    d.dates.drain(..n);
    d.closes.drain(..n);
    d
}

pub async fn des(y: &Yahoo, sym: &str) -> Result<Des, String> {
    Ok(parse_des(&summary(y, sym, &DES_MODULES.join(",")).await?))
}

/// The largest companies in the same Yahoo industry, excluding `sym`.
pub async fn peers(y: &Yahoo, sym: &str, industry_key: &str, n: usize) -> Vec<Peer> {
    if industry_key.is_empty() {
        return vec![];
    }
    let url = format!("https://query1.finance.yahoo.com/v1/finance/industries/{}", enc(industry_key));
    let Ok(v) = y.get_crumbed(&url).await else { return vec![] };
    let mut out = vec![];
    for c in v["data"]["topCompanies"].as_array().into_iter().flatten() {
        let s = text(&c["symbol"]);
        if s.is_empty() || s == sym || out.len() >= n {
            continue;
        }
        let Ok(r) = summary(y, &s, "price,summaryDetail,financialData,defaultKeyStatistics").await else { continue };
        let (num, _) = flatten(&r, &["price", "summaryDetail", "financialData", "defaultKeyStatistics"]);
        if !num.contains_key("marketCap") {
            continue; // listings Yahoo can't quote
        }
        out.push(Peer { symbol: s, n: num });
    }
    out
}

pub async fn fa(y: &Yahoo, sym: &str, quarterly: bool) -> Result<Fa, String> {
    let prefix = if quarterly { "quarterly" } else { "annual" };
    let types: Vec<String> = STATEMENTS.iter().flat_map(|s| s.iter()).map(|(k, _)| format!("{prefix}{k}")).collect();
    let now = Utc::now().timestamp();
    let url = format!(
        "https://query2.finance.yahoo.com/ws/fundamentals-timeseries/v1/finance/timeseries/{s}?symbol={s}&type={}&period1={}&period2={}",
        types.join(","),
        now - 7 * 365 * 86400,
        now + 86400,
        s = enc(sym)
    );
    let fa = parse_fa(&y.get_json(&url).await?, quarterly);
    if fa.st.iter().all(|s| s.periods.is_empty()) { Err("no data".into()) } else { Ok(fa) }
}

pub async fn ee(y: &Yahoo, sym: &str) -> Result<Ee, String> {
    let mut ee = parse_ee(&summary(y, sym, "earningsTrend,earningsHistory,calendarEvents").await?);
    // The quoteSummary history is the last 4 quarters; the earnings calendar page goes back years (as
    // yfinance's get_earnings_dates). Keep the short history if the page fails or changes shape.
    let url = format!("https://finance.yahoo.com/calendar/earnings?symbol={}&offset=0&size=25", enc(sym));
    if let Ok(html) = y.get_text(&url).await {
        let long = parse_earnings_calendar(&html);
        if !long.is_empty() {
            ee.reported = long;
        }
    }
    Ok(ee)
}

/// Rows of finance.yahoo.com/calendar/earnings: (date, reported EPS, estimate), oldest first, reported only.
pub fn parse_earnings_calendar(html: &str) -> Vec<(NaiveDate, f64, Option<f64>)> {
    fn cell<'a>(row: &'a str, name: &str) -> Option<String> {
        let key = format!("data-testid-cell=\"{name}\"");
        let i = row.find(&key)?;
        let rest = &row[i..];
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
    let mut out = vec![];
    for row in html.split("data-testid=\"data-table-v2-row\"").skip(1) {
        let Some(when) = cell(row, "startdatetime") else { continue };
        let day = when.split(" at ").next().unwrap_or("");
        let Ok(d) = NaiveDate::parse_from_str(day, "%B %d, %Y") else { continue };
        if let Some(a) = num(cell(row, "epsactual")) {
            out.push((d, a, num(cell(row, "epsestimate"))));
        }
    }
    out.sort_by_key(|r| r.0);
    out.dedup_by_key(|r| r.0);
    out
}

pub async fn anr(y: &Yahoo, sym: &str) -> Result<Anr, String> {
    Ok(parse_anr(&summary(y, sym, "recommendationTrend,financialData,upgradeDowngradeHistory").await?))
}

/// 30-day constant-maturity ATM IV now, from up to 10 expiries within 400 days (as `desk record`).
pub async fn iv30_now(y: &Yahoo, sym: &str) -> Option<f64> {
    let first = y.chain(sym, None, None).await.ok()?;
    let today = Utc::now().date_naive();
    let exps: Vec<NaiveDate> =
        first.expiries.iter().copied().filter(|d| (*d - today).num_days() > 0 && (*d - today).num_days() <= 400).take(10).collect();
    let mut term = vec![];
    for d in exps {
        let ch = if d == first.chain.expiry { Some(first.chain.clone()) } else { y.chain(sym, Some(d), None).await.ok().map(|o| o.chain) };
        if let Some(ch) = ch
            && let Some(v) = O::atm_iv(&ch).filter(|v| *v != 0.0)
        {
            term.push((O::dte(ch.expiry, Utc::now()), (v * 1e5).round() / 1e5));
        }
    }
    O::constant_maturity(&term, 30)
}

/// [(day, atm30)] recorded by `desk record` for this Yahoo symbol, oldest first.
pub fn iv_history(sym: &str) -> Vec<(NaiveDate, f64)> {
    let Some(home) = std::env::var_os("HOME") else { return vec![] };
    let path = std::path::Path::new(&home).join(".local/share/desk/iv.sqlite");
    if !path.exists() {
        return vec![];
    }
    let Ok(db) = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return vec![];
    };
    let Ok(mut q) = db.prepare("SELECT day, atm30 FROM iv WHERE ticker = ?1 ORDER BY day") else { return vec![] };
    let rows = q.query_map([sym], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?)));
    rows.map(|it| {
        it.filter_map(|r| r.ok())
            .filter_map(|(d, v)| Some((NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()?, v.filter(|x| *x != 0.0)?)))
            .collect()
    })
    .unwrap_or_default()
}

// ---------------------------------------------------------------- demo blobs

fn seed(s: &str) -> crate::demo::Rng {
    let mut h = 0xcbf29ce484222325u64;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    crate::demo::Rng::new(h)
}

/// A random walk scaled so it ends at `end` (the demo security's last price), so charts agree with the header.
fn demo_walk(r: &mut crate::demo::Rng, n: usize, end: f64, mu: f64, sigma: f64, today: NaiveDate) -> Daily {
    let mut d = Daily::default();
    let mut px = 1.0;
    for i in 0..n {
        px *= r.gauss(mu, sigma).exp();
        d.dates.push(today - Duration::days(((n - 1 - i) as f64 * 1.45) as i64));
        d.closes.push(px);
    }
    let k = end / px;
    d.closes.iter_mut().for_each(|c| *c *= k);
    d
}

pub fn demo_hivg(ticker: &str, today: NaiveDate) -> Hivg {
    let mut r = seed(ticker);
    let n = 500;
    let mut d = Daily::default();
    let (mut px, mut vol) = (100.0, 0.35f64);
    for i in 0..n {
        vol = (vol + r.gauss(0.0, 0.01)).clamp(0.15, 0.9);
        px *= r.gauss(0.0, vol / 252f64.sqrt()).exp();
        d.dates.push(today - Duration::days(((n - 1 - i) as f64 * 1.45) as i64));
        d.closes.push(px);
    }
    let iv_hist = [25usize, 18, 12, 6, 1].iter().map(|k| (d.dates[n - k], 0.42 + r.gauss(0.0, 0.02))).collect();
    Hivg { daily: d, iv_hist, iv_now: Some(0.41), iv_done: true }
}

pub fn demo_des(s: &crate::model::Security, today: NaiveDate) -> Des {
    let mut r = seed(&s.ticker);
    let daily = demo_walk(&mut r, 252, s.last, 0.0012, 0.025, today);
    let peers = ["AVGO", "AMD", "MU", "INTC"]
        .iter()
        .map(|t| {
            let mut n = HashMap::new();
            for (k, lo, hi) in [
                ("marketCap", 1e11, 1.5e12),
                ("trailingPE", 15.0, 80.0),
                ("forwardPE", 12.0, 40.0),
                ("grossMargins", 0.4, 0.75),
                ("operatingMargins", 0.05, 0.45),
                ("revenueGrowth", -0.1, 0.5),
                ("returnOnEquity", 0.05, 0.6),
            ] {
                n.insert(k.to_string(), lo + (hi - lo) * r.uniform());
            }
            Peer { symbol: t.to_string(), n }
        })
        .collect();
    let mc = if s.mkt_cap > 0.0 { s.mkt_cap } else { 1e11 };
    let pe = if s.pe > 0.0 { s.pe } else { 30.0 };
    let nums: Vec<(&str, f64)> = vec![
        ("fullTimeEmployees", 36000.0),
        ("marketCap", mc),
        ("enterpriseValue", mc * 0.98),
        ("trailingPE", pe),
        ("forwardPE", pe * 0.7),
        ("pegRatio", 1.1),
        ("priceToSalesTrailing12Months", 20.0),
        ("priceToBook", 30.0),
        ("enterpriseToEbitda", 35.0),
        ("grossMargins", 0.72),
        ("operatingMargins", 0.55),
        ("profitMargins", 0.5),
        ("returnOnEquity", 0.9),
        ("returnOnAssets", 0.5),
        ("revenueGrowth", 0.6),
        ("earningsGrowth", 0.7),
        ("totalCash", 5e10),
        ("totalDebt", 1e10),
        ("debtToEquity", 15.0),
        ("currentRatio", 4.2),
        ("freeCashflow", 6e10),
        ("trailingEps", 4.1),
        ("forwardEps", 6.0),
        ("trailingAnnualDividendYield", 0.001),
        ("payoutRatio", 0.02),
        ("beta", 1.8),
        ("fiftyTwoWeekLow", daily.closes.iter().copied().fold(f64::MAX, f64::min)),
        ("fiftyTwoWeekHigh", daily.closes.iter().copied().fold(f64::MIN, f64::max)),
        ("averageVolume", if s.avg_volume > 0.0 { s.avg_volume } else { 2e8 }),
        ("sharesOutstanding", 2.4e10),
        ("floatShares", 2.3e10),
        ("shortPercentOfFloat", 0.012 + r.uniform() * 0.02),
        ("shortRatio", 1.2),
        ("heldPercentInsiders", 0.04),
        ("heldPercentInstitutions", 0.68),
        ("currentPrice", s.last),
    ];
    let summary = if s.summary.is_empty() { crate::demo::description(&s.ticker).unwrap_or("").to_string() } else { s.summary.clone() };
    let strs = [
        ("longName", s.name.clone()),
        ("sector", "Technology".to_string()),
        ("industry", if s.sector.is_empty() { "Semiconductors".into() } else { s.sector.clone() }),
        ("country", "United States".into()),
        ("exchange", s.exchange.clone()),
        ("longBusinessSummary", summary),
    ];
    Des {
        n: nums.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        s: strs.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        daily: Some(daily),
        peers: Some(peers),
    }
}

pub fn demo_fa(ticker: &str, quarterly: bool, today: NaiveDate) -> Fa {
    let mut r = seed(&format!("{ticker}{}", if quarterly { ":Q" } else { ":A" }));
    let n = if quarterly { 5 } else { 4 };
    let step = if quarterly { 91 } else { 365 };
    let periods: Vec<NaiveDate> = (0..n).map(|i| today - Duration::days(step * (n - i) as i64)).collect();
    let share = |l: &str| match l {
        "Revenue" => Some(1.0),
        "Cost of revenue" => Some(0.3),
        "Gross profit" => Some(0.7),
        "R&D" => Some(0.12),
        "SG&A" => Some(0.04),
        "Operating income" => Some(0.54),
        "EBITDA" => Some(0.57),
        "Net income" => Some(0.48),
        "EPS (diluted)" => Some(1e-10),
        _ => None,
    };
    let mut fa = Fa::default();
    for (si, items) in STATEMENTS.iter().enumerate() {
        let base = 1e10 * (1.0 + r.uniform());
        let g = 1.0 + 0.1 + 0.4 * r.uniform();
        let rows = items
            .iter()
            .map(|(_, lab)| {
                let b = base * share(lab).unwrap_or_else(|| 0.2 + r.uniform());
                let gi = g * (1.0 + (r.uniform() - 0.5) * 0.1);
                let sign = if matches!(*lab, "Capex" | "Buybacks" | "Dividends") { -1.0 } else { 1.0 };
                (lab.to_string(), (0..n).map(|i| Some(b * gi.powi(i as i32) * sign)).collect())
            })
            .collect();
        fa.st[si] = Stmt { periods: periods.clone(), rows };
    }
    fa
}

pub fn demo_ee(ticker: &str, today: NaiveDate) -> Ee {
    let mut r = seed(ticker);
    let base = 1.5 + r.uniform();
    let mut ee = Ee::default();
    for (p, m) in [("0q", 1.0), ("+1q", 1.1), ("0y", 4.0), ("+1y", 6.0)] {
        let e = Est {
            period: p.into(),
            avg: Some(base * m),
            low: Some(base * m * 0.9),
            high: Some(base * m * 1.12),
            year_ago: Some(base * m * 0.6),
            analysts: Some(40.0),
            growth: Some(0.6),
        };
        let a = base * m;
        ee.trend.insert(p.into(), [Some(a * 0.9), Some(a * 0.93), Some(a * 0.97), Some(a * 0.99), Some(a)]);
        ee.rev.push(Est {
            avg: e.avg.map(|v| v * 4e10),
            low: e.low.map(|v| v * 4e10),
            high: e.high.map(|v| v * 4e10),
            year_ago: e.year_ago.map(|v| v * 4e10),
            ..e.clone()
        });
        ee.eps.push(e);
    }
    let mut e = base * 0.2;
    for i in 0..16 {
        e *= 1.0 + (-0.05 + 0.25 * r.uniform());
        let act = e * (1.0 + (-0.06 + 0.21 * r.uniform()));
        ee.reported.push((today - Duration::days(91 * (16 - i)), act, Some(e)));
    }
    ee.next = Some(today + Duration::days(30));
    ee
}

pub fn demo_anr(ticker: &str, last: f64, today: NaiveDate) -> Anr {
    let mut r = seed(ticker);
    let daily = demo_walk(&mut r, 252, last, 0.001, 0.02, today);
    let recs = (0..4i64)
        .map(|i| Rec { period: if i == 0 { "0m".into() } else { format!("-{i}m") }, counts: [10 + i, 40 - i, 6, 1, 0] })
        .collect();
    let grades = ["Buy", "Overweight", "Neutral"];
    let acts = ["main", "up", "down", "init"];
    let actions = (0..30)
        .map(|i| Action {
            date: Some(today - Duration::days(9 * i)),
            firm: format!("Broker {}", i + 1),
            to: grades[r.below(3)].into(),
            action: acts[r.below(4)].into(),
            pt: Some(last * (1.2 + r.uniform() * 0.4)),
            pt_prev: Some(last * (1.1 + r.uniform() * 0.4)),
        })
        .collect();
    Anr {
        recs,
        targets: Targets {
            current: Some(last),
            low: Some(last * 0.8),
            high: Some(last * 2.0),
            mean: Some(last * 1.4),
            median: Some(last * 1.35),
        },
        actions,
        daily: Some(daily),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_earnings_calendar_like_pandas() {
        let html = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nvda_earnings.html")).unwrap();
        let want: Vec<(String, f64, Option<f64>)> = serde_json::from_str(
            &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nvda_earnings_expected.json")).unwrap(),
        )
        .unwrap();
        let got = parse_earnings_calendar(&html);
        assert_eq!(got.len(), want.len());
        for ((d, a, e), (wd, wa, we)) in got.iter().zip(&want) {
            assert_eq!(d.to_string(), *wd);
            assert!((a - wa).abs() < 1e-12 && e.zip(*we).is_none_or(|(x, y)| (x - y).abs() < 1e-12) && e.is_some() == we.is_some());
        }
    }

    #[test]
    fn last_years_cuts_by_date() {
        let start = NaiveDate::from_ymd_opt(2023, 10, 20).unwrap();
        let mut d = Daily::default();
        for i in 0..1100 {
            d.dates.push(start + Duration::days(i));
            d.closes.push(i as f64);
        }
        let last = *d.dates.last().unwrap();
        let cut = last_years(d.clone(), 2);
        assert_eq!(*cut.dates.last().unwrap(), last);
        assert_eq!(cut.dates[0], last.with_year(last.year() - 2).unwrap() + Duration::days(1));
        assert_eq!(cut.dates.len(), cut.closes.len());
        assert_eq!(last_years(Daily::default(), 2).dates.len(), 0);
    }

    #[test]
    fn parses_timeseries_and_summary() {
        let ts: Value = serde_json::from_str(
            r#"{"timeseries":{"result":[
            {"meta":{"type":["annualTotalRevenue"]},"annualTotalRevenue":[{"asOfDate":"2024-01-31","reportedValue":{"raw":60.0}},{"asOfDate":"2025-01-31","reportedValue":{"raw":130.0}}]},
            {"meta":{"type":["annualNetIncome"]},"annualNetIncome":[null,{"asOfDate":"2025-01-31","reportedValue":{"raw":72.0}}]},
            {"meta":{"type":["annualTotalDebt"]}}]}}"#,
        )
        .unwrap();
        let fa = parse_fa(&ts, false);
        assert_eq!(fa.st[0].periods.len(), 2);
        assert_eq!(fa.st[0].rows[0], ("Revenue".to_string(), vec![Some(60.0), Some(130.0)]));
        assert_eq!(fa.st[0].rows[1], ("Net income".to_string(), vec![None, Some(72.0)]));
        assert!(fa.st[1].periods.is_empty());
        let qs: Value = serde_json::from_str(
            r#"{"financialData":{"grossMargins":{"raw":0.75,"fmt":"75%"},"currentPrice":{"raw":214.1}},
            "summaryDetail":{"grossMargins":{"raw":0.1},"trailingPE":{"raw":27.0}},
            "assetProfile":{"sector":"Technology","industryKey":"semiconductors"}}"#,
        )
        .unwrap();
        let d = parse_des(&qs);
        assert_eq!(d.get("grossMargins"), Some(0.75));
        assert_eq!(d.get("trailingPE"), Some(27.0));
        assert_eq!(d.text("industryKey"), "semiconductors");
    }
}
