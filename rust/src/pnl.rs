//! PNL: daily P&L attribution for the saved book (port of desk/pnl.py, golden-tested against
//! tests/vectors_pnl.json), the book itself (`[[book]]` in config.toml), the daily leg snapshots
//! (table `pnl` in ~/.local/share/desk/iv.sqlite, written by `desk record` after the US close) and
//! the sample book shown while the saved one is empty.
//!
//! Between two snapshots of a leg, with the START snapshot's greeks in position units
//! (qty × mult × per-share greek): delta = Δ·ΔS, gamma = ½·Γ·ΔS², theta = Θ·days, vega = ν·ΔIV
//! (IV points), resid = P&L − their sum. Vanna, volga, charm, rates and bid/ask noise stay in resid:
//! on ordinary days they are a few dollars (vanna was ~1.5% of the P&L on a 1.5% move with IV +2.4),
//! and only on crash days (spot −7%, IV +12) does vanna reach the size of a bar, where the residual
//! already shows it.
use crate::options::{self as O, Chain};
use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc, Weekday};

/// One leg's state at a snapshot: underlying, mark (per share), IV (decimal) and per-share greeks
/// (theta per calendar day, vega per IV point). A share: mark = spot, delta 1, the rest 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Snap {
    pub spot: f64,
    pub mark: f64,
    pub iv: f64,
    pub delta: f64,
    pub gamma: f64,
    pub theta: f64,
    pub vega: f64,
}

/// One leg's P&L split ($), the moves, and the position greeks used.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Attr {
    pub pnl: f64,
    pub delta: f64,
    pub gamma: f64,
    pub theta: f64,
    pub vega: f64,
    pub resid: f64,
    pub ds: f64,
    pub div: f64,
    pub days: f64,
    pub pos_delta: f64,
    pub pos_gamma: f64,
    pub pos_theta: f64,
    pub pos_vega: f64,
}

impl Attr {
    /// delta, gamma, theta, vega, resid: the bar's segments in order.
    pub fn parts(&self) -> [f64; 5] {
        [self.delta, self.gamma, self.theta, self.vega, self.resid]
    }
}

pub fn attribute(s0: &Snap, s1: &Snap, qty: f64, mult: f64, days: f64) -> Attr {
    let m = qty * mult;
    let (pd, pg, pt, pv) = (m * s0.delta, m * s0.gamma, m * s0.theta, m * s0.vega);
    let ds = s1.spot - s0.spot;
    let div = if s0.iv != 0.0 && s1.iv != 0.0 { (s1.iv - s0.iv) * 100.0 } else { 0.0 };
    let pnl = m * (s1.mark - s0.mark);
    let (d, g, t, v) = (pd * ds, 0.5 * pg * ds * ds, pt * days, pv * div);
    Attr { pnl, delta: d, gamma: g, theta: t, vega: v, resid: pnl - (d + g + t + v), ds, div, days, pos_delta: pd, pos_gamma: pg, pos_theta: pt, pos_vega: pv }
}

/// [pnl, delta, gamma, theta, vega, resid] summed over legs.
pub fn total<'a>(parts: impl IntoIterator<Item = &'a Attr>) -> [f64; 6] {
    let mut o = [0.0; 6];
    for a in parts {
        for (i, v) in [a.pnl, a.delta, a.gamma, a.theta, a.vega, a.resid].into_iter().enumerate() {
            o[i] += v;
        }
    }
    o
}

pub fn days_between(ts0: f64, ts1: f64) -> f64 {
    (ts1 - ts0) / 86400.0
}

// ================================================================ the book

/// One saved leg: `NVDA 20NOV26 215C +2` (option) or `NVDA +10` (shares).
#[derive(Clone, Debug, PartialEq)]
pub struct BookLeg {
    pub sym: String,
    /// 'C', 'P' or 'S'.
    pub kind: char,
    pub k: f64,
    pub expiry: Option<NaiveDate>,
    pub qty: f64,
    /// Typed in (PNL ADD) or synced from moomoo (replaced wholesale on every sync).
    pub src: Src,
}

/// Where a leg came from. Synced legs belong to the broker: PNL ADD/RM only change manual ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Src {
    #[default]
    Manual,
    Moomoo,
}

const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

pub fn strike_text(k: f64) -> String {
    if k.fract() == 0.0 { format!("{k:.0}") } else { format!("{k}") }
}

/// "20NOV26".
pub fn expiry_text(d: NaiveDate) -> String {
    format!("{:02}{}{:02}", d.day(), MONTHS[d.month0() as usize], d.year() % 100)
}

impl BookLeg {
    pub fn mult(&self) -> f64 {
        if self.kind == 'S' { 1.0 } else { O_MULT }
    }
    /// The contract without the size: "NVDA 20NOV26 215C", "NVDA". Snapshots are keyed by it.
    pub fn key(&self) -> String {
        match self.expiry {
            Some(d) if self.kind != 'S' => format!("{} {} {}{}", self.sym, expiry_text(d), strike_text(self.k), self.kind),
            _ => self.sym.clone(),
        }
    }
    /// What `PNL ADD` takes back: "NVDA 20NOV26 215C +2".
    pub fn text(&self) -> String {
        format!("{} {}", self.key(), qty_text(self.qty))
    }
}

pub const O_MULT: f64 = 100.0;

pub fn qty_text(q: f64) -> String {
    let body = if q.fract() == 0.0 { format!("{:.0}", q.abs()) } else { format!("{}", q.abs()) };
    format!("{}{body}", if q < 0.0 { "−" } else { "+" })
}

/// An expiry token: 20NOV26, 20NOV2026, 2026-11-20, or 20NOV / NOV20 (the next such date from today).
fn parse_expiry(t: &str, today: NaiveDate) -> Option<NaiveDate> {
    if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        return Some(d);
    }
    let (day, mon, year) = {
        fn digits_then(s: &str) -> (&str, &str) {
            let n = s.chars().take_while(|c| c.is_ascii_digit()).count();
            (&s[..n], &s[n..])
        }
        let (d, rest) = digits_then(t);
        if !d.is_empty() && rest.len() >= 3 {
            (d.to_string(), rest[..3].to_string(), rest[3..].to_string())
        } else if t.len() > 3 && t[..3].chars().all(|c| c.is_ascii_alphabetic()) {
            let (d2, y2) = digits_then(&t[3..]);
            (d2.to_string(), t[..3].to_string(), y2.to_string())
        } else {
            return None;
        }
    };
    let m = MONTHS.iter().position(|x| *x == mon)? as u32 + 1;
    let day: u32 = day.parse().ok()?;
    if !year.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match year.len() {
        2 => NaiveDate::from_ymd_opt(2000 + year.parse::<i32>().ok()?, m, day),
        4 => NaiveDate::from_ymd_opt(year.parse().ok()?, m, day),
        0 => (0..3).filter_map(|y| NaiveDate::from_ymd_opt(today.year() + y, m, day)).find(|d| *d >= today),
        _ => None,
    }
}

/// `NVDA 20NOV26 215C +2`, `NVDA +2 215C 20NOV26`, `NVDA 2026-11-20 215P -1`, `NVDA +10` / `NVDA S 10`:
/// the ticker first, then a quantity (contracts or shares, signed for short), a strike with C/P and
/// an expiry in any order (OSA's tokens: 215C, 20NOV, 2026-11-20, S). Err = what is missing.
pub fn parse_leg(text: &str, today: NaiveDate) -> Result<BookLeg, String> {
    let up = text.to_uppercase();
    let toks: Vec<&str> = up.split([' ', ',']).filter(|t| !t.is_empty()).collect();
    let Some(sym) = toks.first() else { return Err("PNL ADD NVDA 20NOV26 215C +2".into()) };
    let (mut qty, mut k, mut kind, mut expiry) = (None::<f64>, None::<f64>, None::<char>, None);
    for t in &toks[1..] {
        let t = t.replace('−', "-");
        let num = t.trim_start_matches(['+', '-']);
        if matches!(t.as_str(), "S" | "STK" | "SH" | "STOCK") {
            kind = Some('S');
        } else if let Some(d) = parse_expiry(&t, today) {
            expiry = Some(d);
        } else if let Some(stem) = t.strip_suffix(['C', 'P']).filter(|s| s.parse::<f64>().is_ok_and(|v| v > 0.0) && !s.starts_with(['+', '-'])) {
            k = stem.parse().ok();
            kind = Some(t.chars().last().unwrap());
        } else if !num.is_empty() && num.parse::<f64>().is_ok() && qty.is_none() {
            qty = t.parse().ok();
        } else {
            return Err(format!("not understood: {t}"));
        }
    }
    let qty = qty.filter(|q| *q != 0.0).ok_or("no quantity: +2 buys, −1 sells")?;
    let sym = sym.to_string();
    match (kind, k, expiry) {
        (Some('S') | None, None, None) => Ok(BookLeg { sym, kind: 'S', k: 0.0, expiry: None, qty, src: Src::Manual }),
        (Some(c @ ('C' | 'P')), Some(k), Some(d)) => Ok(BookLeg { sym, kind: c, k, expiry: Some(d), qty, src: Src::Manual }),
        (Some('C' | 'P'), Some(_), None) => Err("no expiry: e.g. 20NOV26".into()),
        _ => Err("an option needs strike+C/P and expiry: 215C 20NOV26".into()),
    }
}

/// Add a leg; the same contract adds up its quantity (to zero = gone). The message to flash.
pub fn book_add(book: &mut Vec<BookLeg>, leg: BookLeg) -> String {
    let key = leg.key();
    if book.iter().any(|g| g.src == Src::Moomoo && g.key() == key) {
        return format!("PNL: {key} is synced from moomoo; change it there (PNL SYNC to refresh)");
    }
    if let Some(i) = book.iter().position(|g| g.key() == key) {
        book[i].qty += leg.qty;
        if book[i].qty.abs() < 1e-9 {
            book.remove(i);
            return format!("PNL: {key} closed");
        }
        return format!("PNL: {}", book[i].text());
    }
    book.push(leg);
    format!("PNL: added {}", book.last().unwrap().text())
}

/// `PNL RM 2` (the number shown in the card) or `PNL RM NVDA 20NOV26 215C`.
pub fn book_rm(book: &mut Vec<BookLeg>, arg: &str, today: NaiveDate) -> Result<String, String> {
    let i = match arg.trim().parse::<usize>() {
        Ok(n) if (1..=book.len()).contains(&n) => n - 1,
        Ok(_) => return Err(format!("PNL RM 1..{}", book.len())),
        Err(_) => {
            let key = parse_leg(&format!("{arg} +1"), today)?.key();
            book.iter().position(|g| g.key() == key).ok_or(format!("not in the book: {key}"))?
        }
    };
    if book[i].src == Src::Moomoo {
        return Err(format!("{} is synced from moomoo; close it there (PNL SYNC to refresh)", book[i].key()));
    }
    let g = book.remove(i);
    Ok(format!("PNL: removed {}", g.text()))
}

pub fn load_book() -> Vec<BookLeg> {
    let Ok(text) = std::fs::read_to_string(crate::live::config_path()) else { return vec![] };
    let Ok(t) = text.parse::<toml::Table>() else { return vec![] };
    book_from(&t)
}

fn book_from(t: &toml::Table) -> Vec<BookLeg> {
    let Some(list) = t.get("book").and_then(|b| b.as_array()) else { return vec![] };
    let num = |v: &toml::Value| v.as_float().or(v.as_integer().map(|i| i as f64));
    list.iter()
        .filter_map(|b| {
            let sym = b.get("ticker")?.as_str()?.to_uppercase();
            let qty = num(b.get("qty")?)?;
            let kind = b.get("kind").and_then(|x| x.as_str()).unwrap_or("S").chars().next()?.to_ascii_uppercase();
            let src = if b.get("source").and_then(|x| x.as_str()) == Some("moomoo") { Src::Moomoo } else { Src::Manual };
            if kind == 'S' {
                return Some(BookLeg { sym, kind, k: 0.0, expiry: None, qty, src });
            }
            let expiry = NaiveDate::parse_from_str(b.get("expiry")?.as_str()?, "%Y-%m-%d").ok()?;
            let k = num(b.get("strike")?)?;
            matches!(kind, 'C' | 'P').then_some(BookLeg { sym, kind, k, expiry: Some(expiry), qty, src })
        })
        .collect()
}

pub fn book_text(book: &[BookLeg]) -> String {
    let f = |v: f64| if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v}") };
    book.iter()
        .map(|g| {
            let leg = match g.expiry {
            Some(d) if g.kind != 'S' => format!(
                "[[book]]\nticker = \"{}\"\nkind = \"{}\"\nstrike = {}\nexpiry = \"{}\"\nqty = {}",
                g.sym,
                g.kind,
                f(g.k),
                d.format("%Y-%m-%d"),
                f(g.qty)
            ),
            _ => format!("[[book]]\nticker = \"{}\"\nkind = \"S\"\nqty = {}", g.sym, f(g.qty)),
            };
            if g.src == Src::Moomoo { format!("{leg}\nsource = \"moomoo\"") } else { leg }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn save_book(book: &[BookLeg]) -> std::io::Result<String> {
    crate::store::write_table_pub("book", &book_text(book))
}

// ================================================================ snapshots

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS pnl (
    day     TEXT NOT NULL,      -- US trading date the marks belong to (ET)
    leg     TEXT NOT NULL,      -- contract: 'NVDA 20NOV26 215C' or 'NVDA'
    ts      TEXT NOT NULL,      -- when recorded (UTC ISO)
    qty     REAL NOT NULL,      -- contracts or shares held then
    mult    REAL NOT NULL,      -- 100 per contract, 1 per share
    spot    REAL, mark REAL, iv REAL,
    delta   REAL, gamma REAL, theta REAL, vega REAL,   -- per share; theta per day, vega per IV point
    quoted  INTEGER NOT NULL,   -- 1 = mark from a live bid/ask (a later unquoted run never replaces it)
    PRIMARY KEY (day, leg)
);
";

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub day: NaiveDate,
    pub leg: String,
    /// Unix seconds.
    pub ts: f64,
    pub qty: f64,
    pub mult: f64,
    pub snap: Snap,
}

/// A leg's snapshot from its chain: mark = mid, else the last trade (quoted = false), greeks from
/// Black-Scholes on the leg's own IV (ours from the mid, else Yahoo's). None: strike not listed.
pub fn snap_from_chain(ch: &Chain, k: f64, call: bool) -> Option<(Snap, bool)> {
    let row = ch.rows.iter().find(|r| (r.strike - k).abs() < 1e-6)?;
    let leg = row.leg(call)?;
    let (mark, quoted) = match leg.mid() {
        Some(m) => (m, true),
        None => (leg.last.filter(|v| *v > 0.0)?, false),
    };
    let iv = leg.iv.or(leg.yiv).filter(|v| *v > 0.0 && v.is_finite()).or_else(|| O::implied_vol(call, mark, ch.spot, k, ch.t, ch.r, ch.q))?;
    let g = O::bs_full(call, ch.spot, k, ch.t, ch.r, ch.q, iv).unwrap_or_default();
    Some((Snap { spot: ch.spot, mark, iv, delta: g.delta, gamma: g.gamma, theta: g.theta, vega: g.vega }, quoted))
}

pub fn share_snap(px: f64) -> Snap {
    Snap { spot: px, mark: px, iv: 0.0, delta: 1.0, gamma: 0.0, theta: 0.0, vega: 0.0 }
}

/// Save one leg's snapshot; a quoted one replaces the day's row, an unquoted one only fills a gap.
pub fn write_snap(db: &rusqlite::Connection, day: NaiveDate, g: &BookLeg, ts: DateTime<Utc>, s: &Snap, quoted: bool) -> rusqlite::Result<usize> {
    let verb = if quoted { "INSERT OR REPLACE" } else { "INSERT OR IGNORE" };
    db.execute(
        &format!("{verb} INTO pnl VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)"),
        rusqlite::params![
            day.format("%Y-%m-%d").to_string(),
            g.key(),
            ts.format("%Y-%m-%dT%H:%M:%S").to_string(),
            g.qty,
            g.mult(),
            s.spot,
            s.mark,
            s.iv,
            s.delta,
            s.gamma,
            s.theta,
            s.vega,
            quoted as i64
        ],
    )
}

/// Every saved snapshot of these legs, oldest first.
pub fn load_rows(path: &std::path::Path, keys: &[String]) -> Vec<Row> {
    let Ok(db) = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) else { return vec![] };
    let Ok(mut st) = db.prepare("SELECT day, leg, ts, qty, mult, spot, mark, iv, delta, gamma, theta, vega FROM pnl ORDER BY day, leg") else {
        return vec![];
    };
    let rows = st.query_map([], |r| {
        let day: String = r.get(0)?;
        let ts: String = r.get(2)?;
        let f = |i: usize| r.get::<_, Option<f64>>(i).map(|v| v.unwrap_or(0.0));
        Ok((day, r.get::<_, String>(1)?, ts, f(3)?, f(4)?, Snap { spot: f(5)?, mark: f(6)?, iv: f(7)?, delta: f(8)?, gamma: f(9)?, theta: f(10)?, vega: f(11)? }))
    });
    let Ok(rows) = rows else { return vec![] };
    rows.flatten()
        .filter(|x| keys.contains(&x.1))
        .filter_map(|(day, leg, ts, qty, mult, snap)| {
            let day = NaiveDate::parse_from_str(&day, "%Y-%m-%d").ok()?;
            let ts = chrono::NaiveDateTime::parse_from_str(&ts, "%Y-%m-%dT%H:%M:%S").ok()?.and_utc().timestamp() as f64;
            Some(Row { day, leg, ts, qty, mult, snap })
        })
        .collect()
}

/// Write a baseline for legs that have no snapshot at all, so a leg added today has a "today" from
/// the moment it was added (the evening recorder's quoted close then replaces it).
pub fn baseline(path: &std::path::Path, book: &[BookLeg], live: &Live, rows: &[Row]) {
    let missing: Vec<&BookLeg> = book.iter().filter(|g| !rows.iter().any(|r| r.leg == g.key())).collect();
    if missing.is_empty() {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir); // a fresh install: `desk record` hasn't made it yet
    }
    let Ok(db) = rusqlite::Connection::open(path) else { return };
    if db.execute_batch(SCHEMA).is_err() {
        return;
    }
    let day = crate::record::trading_day(Utc::now());
    let ts = Utc.timestamp_opt(live.ts as i64, 0).single().unwrap_or_else(Utc::now);
    for g in missing {
        if let Some((_, Some(s), _)) = live.legs.iter().find(|l| l.0 == g.key()) {
            let _ = write_snap(&db, day, g, ts, s, false);
        }
    }
}

/// Live marks for the book: (leg key, snapshot or None when not quoted/listed, why), at unix ts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub ts: f64,
    pub legs: Vec<(String, Option<Snap>, String)>,
}

/// Live marks for every leg: one chain per (symbol, expiry), one quote call for the shares. Each leg
/// gets (snapshot, quoted) or the reason it has none.
pub async fn marks(y: &crate::live::Yahoo, book: &[BookLeg]) -> Vec<(BookLeg, Result<(Snap, bool), String>)> {
    let mut chains: std::collections::HashMap<(String, NaiveDate), Result<Chain, String>> = Default::default();
    for g in book {
        if let Some(d) = g.expiry.filter(|_| g.kind != 'S')
            && !chains.contains_key(&(g.sym.clone(), d))
        {
            let ch = y.chain(&g.sym, Some(d), None).await.map(|o| o.chain).and_then(|c| if c.expiry == d { Ok(c) } else { Err("expiry not listed".into()) });
            chains.insert((g.sym.clone(), d), ch);
        }
    }
    let shares: Vec<String> = book.iter().filter(|g| g.kind == 'S').map(|g| g.sym.clone()).collect();
    let quotes = if shares.is_empty() { Ok(Default::default()) } else { y.quotes(&shares).await };
    book.iter()
        .map(|g| {
            let r = match g.expiry {
                Some(d) if g.kind != 'S' => match chains.get(&(g.sym.clone(), d)) {
                    Some(Ok(ch)) => snap_from_chain(ch, g.k, g.kind == 'C').ok_or_else(|| "strike not listed".to_string()),
                    Some(Err(e)) => Err(e.clone()),
                    None => Err("no chain".into()),
                },
                _ => match &quotes {
                    Ok(q) => q.get(&g.sym).filter(|q| q.last > 0.0).map(|q| (share_snap(q.last), true)).ok_or_else(|| "no quote".to_string()),
                    Err(e) => Err(e.clone()),
                },
            };
            (g.clone(), r)
        })
        .collect()
}

/// The screen's data for a book given as `BookLeg::text`s joined by "|": saved snapshots plus live
/// marks (and a baseline snapshot for legs that have none yet).
pub async fn fetch(y: &crate::live::Yahoo, spec: &str) -> Data {
    let today = crate::research::today_et(Utc::now());
    let book: Vec<BookLeg> = spec.split('|').filter_map(|t| parse_leg(t, today).ok()).collect();
    let got = marks(y, &book).await;
    let live = Live {
        ts: Utc::now().timestamp() as f64,
        legs: got.iter().map(|(g, r)| (g.key(), r.as_ref().ok().map(|x| x.0), r.as_ref().err().cloned().unwrap_or_default())).collect(),
    };
    let path = crate::record::db_path();
    let keys: Vec<String> = book.iter().map(|g| g.key()).collect();
    let mut rows = load_rows(&path, &keys);
    if book.iter().any(|g| !rows.iter().any(|r| r.leg == g.key())) {
        baseline(&path, &book, &live, &rows);
        rows = load_rows(&path, &keys);
    }
    Data { sample: false, rows, live: Some(live) }
}

/// What the screen draws, built from the saved rows and the live marks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Data {
    pub sample: bool,
    pub rows: Vec<Row>,
    pub live: Option<Live>,
}

/// One bar: the P&L from the previous snapshot day to this one (or to live), per leg.
#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    /// The session's date (live: today).
    pub day: NaiveDate,
    /// The session the start snapshot is filed under.
    pub from_day: NaiveDate,
    pub live: bool,
    pub from_ts: f64,
    pub to_ts: f64,
    /// (leg key, qty held at the start, start, end, attribution)
    pub legs: Vec<(String, f64, Snap, Snap, Attr)>,
    pub tot: [f64; 6],
}

/// Consecutive snapshot days paired up (legs present in both; size from the start), then the last
/// snapshot day against live. Oldest first.
pub fn sessions(d: &Data) -> Vec<Day> {
    let mut days: Vec<NaiveDate> = d.rows.iter().map(|r| r.day).collect();
    days.dedup();
    let on = |day: NaiveDate| d.rows.iter().filter(move |r| r.day == day);
    let mut out = vec![];
    for w in days.windows(2) {
        let mut legs = vec![];
        let (mut t0, mut t1) = (f64::MAX, f64::MIN);
        for a in on(w[0]) {
            if let Some(b) = on(w[1]).find(|b| b.leg == a.leg) {
                let at = attribute(&a.snap, &b.snap, a.qty, a.mult, days_between(a.ts, b.ts));
                legs.push((a.leg.clone(), a.qty, a.snap, b.snap, at));
                t0 = t0.min(a.ts);
                t1 = t1.max(b.ts);
            }
        }
        if !legs.is_empty() {
            let tot = total(legs.iter().map(|l| &l.4));
            out.push(Day { day: w[1], from_day: w[0], live: false, from_ts: t0, to_ts: t1, legs, tot });
        }
    }
    if let (Some(live), Some(&last)) = (&d.live, days.last()) {
        let mut legs = vec![];
        let mut t0 = f64::MAX;
        for a in on(last) {
            if let Some((_, Some(s), _)) = live.legs.iter().find(|l| l.0 == a.leg) {
                let at = attribute(&a.snap, s, a.qty, a.mult, days_between(a.ts, live.ts).max(0.0));
                legs.push((a.leg.clone(), a.qty, a.snap, *s, at));
                t0 = t0.min(a.ts);
            }
        }
        if !legs.is_empty() {
            let tot = total(legs.iter().map(|l| &l.4));
            let day = Utc.timestamp_opt(live.ts as i64, 0).single().map_or(last, crate::research::today_et);
            out.push(Day { day, from_day: last, live: true, from_ts: t0, to_ts: live.ts, legs, tot });
        }
    }
    out
}

// ================================================================ sample book

pub fn sample_book() -> Vec<BookLeg> {
    let today = chrono::Local::now().date_naive();
    let third_friday = |months: i32| {
        let (y, m) = { let m0 = today.month0() as i32 + months; (today.year() + m0.div_euclid(12), m0.rem_euclid(12) as u32 + 1) };
        let first = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
        let off = (Weekday::Fri.num_days_from_monday() + 7 - first.weekday().num_days_from_monday()) % 7;
        first + Duration::days(off as i64 + 14)
    };
    vec![
        BookLeg { sym: "NVDA".into(), kind: 'C', k: 215.0, expiry: Some(third_friday(1)), qty: 2.0, src: Src::Manual },
        BookLeg { sym: "NVDA".into(), kind: 'P', k: 190.0, expiry: Some(third_friday(1)), qty: -1.0, src: Src::Manual },
        BookLeg { sym: "NVDA".into(), kind: 'S', k: 0.0, expiry: None, qty: -100.0, src: Src::Manual },
        BookLeg { sym: "SPY".into(), kind: 'P', k: 640.0, expiry: Some(third_friday(2)), qty: 1.0, src: Src::Manual },
    ]
}

/// 21 sessions of made-up closes for the sample book, priced with Black-Scholes (marks nudged off
/// the model by a bid/ask-sized amount so the residual is not empty), plus a live mark now. The
/// screen runs them through the same `sessions`/`attribute` as a real book.
pub fn sample(now: DateTime<Utc>) -> Data {
    let book = sample_book();
    let mut rng = crate::demo::Rng::new(20261021);
    let today = crate::research::today_et(now);
    let mut days = vec![];
    let mut d = today - Duration::days(1);
    while days.len() < 21 {
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            days.push(d);
        }
        d -= Duration::days(1);
    }
    days.reverse();
    // underlying paths: NVDA ~2.5%/day, SPY ~1%/day; IV mean-reverting, up when the stock falls
    let (mut nv, mut spy, mut nv_iv, mut spy_iv) = (196.0f64, 662.0f64, 0.40f64, 0.20f64);
    let close_ts = |d: NaiveDate| chrono_tz::America::New_York.from_local_datetime(&d.and_hms_opt(16, 20, 0).unwrap()).single().unwrap().with_timezone(&Utc);
    let snap_for = |g: &BookLeg, s: f64, iv: f64, at: DateTime<Utc>, noise: f64| -> Snap {
        if g.kind == 'S' {
            return share_snap(s);
        }
        let exp = g.expiry.unwrap();
        let t = ((exp.and_hms_opt(20, 0, 0).unwrap().and_utc() - at).num_seconds() as f64 / 86400.0 / 365.0).max(0.0);
        let (call, r, q) = (g.kind == 'C', 0.04, 0.0);
        let gr = O::bs_full(call, s, g.k, t, r, q, iv).unwrap_or_default();
        Snap { spot: s, mark: (O::bs_price(call, s, g.k, t, r, q, iv) + noise).max(0.01), iv, delta: gr.delta, gamma: gr.gamma, theta: gr.theta, vega: gr.vega }
    };
    let mut rows = vec![];
    let step = |rng: &mut crate::demo::Rng, nv: &mut f64, spy: &mut f64, nv_iv: &mut f64, spy_iv: &mut f64, dt: f64| {
        let z = rng.gauss(0.0, 1.0);
        let r1 = 0.024 * z * dt.sqrt();
        *nv *= r1.exp();
        *spy *= (0.4 * r1 + 0.007 * rng.gauss(0.0, 1.0) * dt.sqrt()).exp();
        *nv_iv = (*nv_iv + 0.25 * (0.40 - *nv_iv) * dt.min(1.0) - 0.6 * r1 + 0.014 * rng.gauss(0.0, 1.0)).clamp(0.25, 0.7);
        *spy_iv = (*spy_iv + 0.25 * (0.19 - *spy_iv) * dt.min(1.0) - 0.3 * r1 + 0.007 * rng.gauss(0.0, 1.0)).clamp(0.12, 0.4);
    };
    let mut prev: Option<NaiveDate> = None;
    for &d in &days {
        if let Some(p) = prev {
            let dt = (d - p).num_days() as f64;
            step(&mut rng, &mut nv, &mut spy, &mut nv_iv, &mut spy_iv, dt.min(1.5));
        }
        prev = Some(d);
        let at = close_ts(d);
        for g in &book {
            let (s, iv) = if g.sym == "SPY" { (spy, spy_iv) } else { (nv, nv_iv) };
            let noise = if g.kind == 'S' { 0.0 } else { rng.gauss(0.0, 0.03) };
            rows.push(Row { day: d, leg: g.key(), ts: at.timestamp() as f64, qty: g.qty, mult: g.mult(), snap: snap_for(g, s, iv, at, noise) });
        }
    }
    // live: part of a session after the last close
    let last = close_ts(*days.last().unwrap());
    let live_at = if now > last + Duration::hours(2) { now } else { last + Duration::hours(20) };
    step(&mut rng, &mut nv, &mut spy, &mut nv_iv, &mut spy_iv, 0.7);
    let legs = book
        .iter()
        .map(|g| {
            let (s, iv) = if g.sym == "SPY" { (spy, spy_iv) } else { (nv, nv_iv) };
            let noise = if g.kind == 'S' { 0.0 } else { rng.gauss(0.0, 0.03) };
            (g.key(), Some(snap_for(g, s, iv, live_at, noise)), String::new())
        })
        .collect();
    Data { sample: true, rows, live: Some(Live { ts: live_at.timestamp() as f64, legs }) }
}

// ================================================================ the card's numbers

/// A $ amount rounded to whole dollars: "+322", "−31", "0" (a zero, or a value that rounds to zero; never
/// ±0). "·" is not a number: it marks a part that doesn't apply (a share has no gamma, theta or vega).
pub fn money(v: f64) -> String {
    crate::model::signed(v, 0).replace('-', "−")
}

/// The selected leg's inputs as the card writes them, each with just enough decimals that the
/// card's own numbers multiply out to its columns: Δ × ΔS = delta, ½ × Γ × ΔS² = gamma,
/// Θ × days = theta, ν × ΔIV = vega, and qty × mult × Δmark = P&L. `None` for a term whose inputs
/// can't be written to add up (the card then shows that greek at its usual decimals and the
/// explain box leaves the worked line out).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardNums {
    pub ds: String,
    pub delta: Option<String>,
    pub gamma: Option<String>,
    pub div: String,
    pub vega: Option<String>,
    pub days: String,
    pub theta: Option<String>,
    pub dmark: Option<String>,
}

pub fn card_nums(a: &Attr, qty: f64, mult: f64, dmark: f64) -> CardNums {
    use crate::explain::{Style::*, fit};
    let mut o = CardNums::default();
    // ΔS is shared by the delta and gamma terms: one choice of its decimals must serve both
    let dsr = (money(a.delta), money(a.gamma));
    let both = fit(
        &[(a.ds, 2, Signed, 0), (a.pos_delta, 1, Plain, 1), (a.pos_gamma, 2, Plain, 2)],
        &[(&|x: &[f64]| x[1] * x[0], dsr.0.as_str()), (&|x: &[f64]| 0.5 * x[2] * x[0] * x[0], dsr.1.as_str())],
    );
    match both {
        Some(v) => {
            o.ds = v[0].clone();
            o.delta = Some(v[1].clone());
            o.gamma = Some(v[2].clone());
        }
        None => {
            let d = fit(&[(a.ds, 2, Signed, 0), (a.pos_delta, 1, Plain, 1)], &[(&|x: &[f64]| x[1] * x[0], dsr.0.as_str())]);
            o.ds = d.as_ref().map_or_else(|| crate::explain::styled(a.ds, 2, Signed), |v| v[0].clone());
            o.delta = d.map(|v| v[1].clone());
        }
    }
    let v = fit(&[(a.div, 1, Signed, 0), (a.pos_vega, 1, Plain, 1)], &[(&|x: &[f64]| x[1] * x[0], money(a.vega).as_str())]);
    o.div = v.as_ref().map_or_else(|| crate::explain::styled(a.div, 1, Signed), |v| v[0].clone());
    o.vega = v.map(|v| v[1].clone());
    let t = fit(&[(a.days, 2, Plain, 0), (a.pos_theta, 1, Plain, 1)], &[(&|x: &[f64]| x[1] * x[0], money(a.theta).as_str())]);
    o.days = t.as_ref().map_or_else(|| format!("{:.2}", a.days), |v| v[0].clone());
    o.theta = t.map(|v| v[1].clone());
    let m = qty * mult;
    o.dmark = fit(&[(dmark, 2, Signed, 0)], &[(&|x: &[f64]| m * x[0], money(a.pnl).as_str())]).map(|v| v[0].clone());
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn snap(v: &Value) -> Snap {
        let f = |k: &str| v[k].as_f64().unwrap();
        Snap { spot: f("spot"), mark: f("mark"), iv: f("iv"), delta: f("delta"), gamma: f("gamma"), theta: f("theta"), vega: f("vega") }
    }
    fn out(a: &Attr) -> Value {
        json!({"pnl": a.pnl, "delta": a.delta, "gamma": a.gamma, "theta": a.theta, "vega": a.vega, "resid": a.resid,
               "ds": a.ds, "div": a.div, "days": a.days, "pos_delta": a.pos_delta, "pos_gamma": a.pos_gamma,
               "pos_theta": a.pos_theta, "pos_vega": a.pos_vega})
    }
    fn close(a: &Value, b: &Value, tol: f64) -> bool {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w, tol))),
            _ => {
                let (x, y) = (a.as_f64().unwrap(), b.as_f64().unwrap());
                (x - y).abs() <= tol * x.abs().max(y.abs()) + 1e-12
            }
        }
    }

    #[test]
    fn attribution_matches_python() {
        let p = format!("{}/../tests/vectors_pnl.json", env!("CARGO_MANIFEST_DIR"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let tol = v["rel_tol"].as_f64().unwrap();
        let mut n = 0;
        for c in v["cases"].as_array().unwrap() {
            let a = &c["args"];
            let got = match c["fn"].as_str().unwrap() {
                "attribute" => out(&attribute(&snap(&a["s0"]), &snap(&a["s1"]), a["qty"].as_f64().unwrap(), a["mult"].as_f64().unwrap(), a["days"].as_f64().unwrap())),
                "total" => {
                    let parts: Vec<Attr> = a["parts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|p| {
                            let f = |k: &str| p[k].as_f64().unwrap();
                            Attr { pnl: f("pnl"), delta: f("delta"), gamma: f("gamma"), theta: f("theta"), vega: f("vega"), resid: f("resid"), ..Default::default() }
                        })
                        .collect();
                    let t = total(&parts);
                    json!({"pnl": t[0], "delta": t[1], "gamma": t[2], "theta": t[3], "vega": t[4], "resid": t[5]})
                }
                "days_between" => json!(days_between(a["ts0"].as_f64().unwrap(), a["ts1"].as_f64().unwrap())),
                f => panic!("no runner for {f}"),
            };
            assert!(close(&got, &c["expect"], tol), "{}\n got {got}\nwant {}", c["fn"], c["expect"]);
            n += 1;
        }
        assert!(n >= 10);
    }

    #[test]
    fn parts_add_up_to_the_pnl() {
        let d = sample(Utc::now());
        for day in sessions(&d) {
            for l in &day.legs {
                let a = l.4;
                assert!((a.parts().iter().sum::<f64>() - a.pnl).abs() < 1e-9);
            }
            let t = day.tot;
            assert!((t[1] + t[2] + t[3] + t[4] + t[5] - t[0]).abs() < 1e-6);
        }
    }

    /// Every number the card shows for a leg multiplies out to that leg's columns at the shown
    /// precision: Δ × ΔS, ½ × Γ × ΔS², Θ × days, ν × ΔIV, qty × 100 × Δmark (sample book, every day).
    #[test]
    fn card_greeks_times_moves_are_the_columns() {
        use crate::explain::{adds_up, shown};
        let v = |s: &str| shown(s).unwrap().0;
        let d = sample(Utc::now());
        let (mut n, mut fitted) = (0, 0);
        for day in sessions(&d) {
            for (key, qty, s0, s1, a) in &day.legs {
                let mult = if key.contains(' ') { O_MULT } else { 1.0 };
                let c = card_nums(a, *qty, mult, s1.mark - s0.mark);
                n += 4;
                if let Some(dl) = &c.delta {
                    assert!(adds_up(v(dl) * v(&c.ds), &money(a.delta)), "{key} Δ {dl} × {} ≠ {}", c.ds, money(a.delta));
                    fitted += 1;
                }
                if let Some(g) = &c.gamma {
                    assert!(adds_up(0.5 * v(g) * v(&c.ds).powi(2), &money(a.gamma)) || money(a.gamma) == "·", "{key} Γ {g}");
                    fitted += 1;
                }
                if let Some(t) = &c.theta {
                    assert!(adds_up(v(t) * v(&c.days), &money(a.theta)) || money(a.theta) == "·", "{key} Θ {t}");
                    fitted += 1;
                }
                if let Some(x) = &c.vega {
                    assert!(adds_up(v(x) * v(&c.div), &money(a.vega)) || money(a.vega) == "·", "{key} ν {x}");
                    fitted += 1;
                }
                if let Some(m) = &c.dmark {
                    assert!(adds_up(qty * mult * v(m), &money(a.pnl)) || money(a.pnl) == "·" && v(m) == 0.0, "{key} {qty} × {mult} × {m} ≠ {}", money(a.pnl));
                }
            }
        }
        assert!(fitted * 10 >= n * 9, "only {fitted} of {n} terms could be written to add up");
    }

    #[test]
    fn money_never_shows_signed_zero() {
        assert_eq!(money(0.4), "0");
        assert_eq!(money(-0.4), "0");
        assert_eq!(money(0.0), "0");
        assert_eq!(money(-31.2), "−31");
        assert_eq!(money(1234.6), "+1,235");
    }

    #[test]
    fn parses_legs_in_any_order() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 21).unwrap();
        let nov20 = NaiveDate::from_ymd_opt(2026, 11, 20);
        let want = BookLeg { sym: "NVDA".into(), kind: 'C', k: 215.0, expiry: nov20, qty: 2.0, src: Src::Manual };
        assert_eq!(parse_leg("NVDA 20NOV26 215C +2", today), Ok(want.clone()));
        assert_eq!(parse_leg("nvda +2 215c 20nov", today), Ok(want.clone()));
        assert_eq!(parse_leg("NVDA 2026-11-20 215C 2", today), Ok(want.clone()));
        assert_eq!(want.key(), "NVDA 20NOV26 215C");
        assert_eq!(want.text(), "NVDA 20NOV26 215C +2");
        let p = parse_leg("SPY 18DEC26 640.5P -1", today).unwrap();
        assert_eq!((p.kind, p.k, p.qty, p.key()), ('P', 640.5, -1.0, "SPY 18DEC26 640.5P".to_string()));
        assert_eq!(parse_leg("NVDA +10", today).unwrap().kind, 'S');
        assert_eq!(parse_leg("NVDA S 10", today).unwrap().key(), "NVDA");
        assert!(parse_leg("NVDA 215C +2", today).unwrap_err().contains("expiry"));
        assert!(parse_leg("NVDA 20NOV26 215C", today).unwrap_err().contains("quantity"));
        assert!(parse_leg("NVDA 20NOV26 215X +1", today).is_err());
        // 20OCT has passed: the next one
        assert_eq!(parse_leg("NVDA 20OCT 215C 1", today).unwrap().expiry, NaiveDate::from_ymd_opt(2027, 10, 20));
    }

    #[test]
    fn book_adds_merges_removes_and_round_trips() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 21).unwrap();
        let mut b = vec![];
        book_add(&mut b, parse_leg("NVDA 20NOV26 215C +2", today).unwrap());
        book_add(&mut b, parse_leg("NVDA +10", today).unwrap());
        assert_eq!(book_add(&mut b, parse_leg("NVDA 20NOV26 215C +1", today).unwrap()), "PNL: NVDA 20NOV26 215C +3");
        assert_eq!(book_add(&mut b, parse_leg("NVDA 20NOV26 215C -3", today).unwrap()), "PNL: NVDA 20NOV26 215C closed");
        book_add(&mut b, parse_leg("SPY 18DEC26 640P +1", today).unwrap());
        let t: toml::Table = format!("watchlist = [\"NVDA\"]\n\n{}\n", book_text(&b)).parse().unwrap();
        assert_eq!(book_from(&t), b);
        assert_eq!(book_rm(&mut b, "SPY 18DEC26 640P", today).unwrap(), "PNL: removed SPY 18DEC26 640P +1");
        assert!(book_rm(&mut b, "5", today).is_err());
        assert_eq!(book_rm(&mut b, "1", today).unwrap(), "PNL: removed NVDA +10");
        assert!(b.is_empty());
        // synced legs keep their source through config.toml, and PNL ADD/RM leave them alone
        let mut b = vec![parse_leg("AAPL +5", today).unwrap(), BookLeg { src: Src::Moomoo, ..parse_leg("NVDA 20NOV26 215C +2", today).unwrap() }];
        let t: toml::Table = book_text(&b).parse().unwrap();
        assert_eq!(book_from(&t), b);
        assert!(book_text(&b).contains("source = \"moomoo\""));
        assert!(book_add(&mut b, parse_leg("NVDA 20NOV26 215C +1", today).unwrap()).contains("synced from moomoo"));
        assert!(book_rm(&mut b, "2", today).unwrap_err().contains("synced from moomoo"));
        assert_eq!(b[1].qty, 2.0);
    }

    #[test]
    fn sessions_pair_days_and_weekends_cost_three_days() {
        let d = sample(Utc.with_ymd_and_hms(2026, 10, 21, 17, 30, 0).unwrap());
        let s = sessions(&d);
        assert_eq!(s.len(), 21, "20 closes-to-close + live");
        assert!(s.last().unwrap().live);
        let mon = s.iter().find(|x| x.day.weekday() == Weekday::Mon && !x.live).unwrap();
        assert!((mon.legs[0].4.days - 3.0).abs() < 1e-9);
        assert_eq!(mon.legs.len(), 4);
    }

    #[test]
    fn snapshots_write_and_read_back() {
        let dir = std::env::temp_dir().join(format!("desk-pnl-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("iv.sqlite");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(SCHEMA).unwrap();
        let g = BookLeg { sym: "NVDA".into(), kind: 'C', k: 215.0, expiry: NaiveDate::from_ymd_opt(2026, 11, 20), qty: 2.0, src: Src::Manual };
        let day = NaiveDate::from_ymd_opt(2026, 10, 20).unwrap();
        let s = Snap { spot: 207.1, mark: 9.85, iv: 0.382, delta: 0.52, gamma: 0.0169, theta: -0.174, vega: 0.346 };
        let at = Utc.with_ymd_and_hms(2026, 10, 20, 20, 20, 0).unwrap();
        write_snap(&db, day, &g, at, &s, true).unwrap();
        // a later unquoted run (out of hours) never replaces the quoted close
        write_snap(&db, day, &g, at + Duration::hours(10), &Snap { mark: 1.0, ..s }, false).unwrap();
        drop(db);
        let rows = load_rows(&path, &[g.key()]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].snap, s);
        assert_eq!(rows[0].ts, at.timestamp() as f64);
        assert_eq!(rows[0].mult, 100.0);
        std::fs::remove_dir_all(&dir).ok();
    }
}
