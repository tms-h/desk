//! `desk-rs record`: save today's implied-vol snapshot for every watchlist ticker (port of desk/record.py).
//!
//! One row per (day, ticker) in ~/.local/share/desk/iv.sqlite: spot, 30-day constant-maturity ATM IV,
//! 25-delta risk reversal on the expiry nearest 30 days, and the ATM term structure (JSON). HIVG reads
//! this history. Same file and schema as the Python recorder, so the history continues either way.
use crate::live::{Yahoo, parse_options};
use crate::options::{self as O, Chain};
use chrono::{DateTime, Datelike, Duration, NaiveDate, Timelike, Utc, Weekday};
use chrono_tz::America::New_York as ET;
use std::time::Instant;

const MAX_DTE: i64 = 400;
const MAX_EXPIRIES: usize = 10;
/// Out of US hours Yahoo zeroes bids, asks and OI (a few stale quotes stay). Such a chain is skipped,
/// never recorded from last trades or the screens' disk snapshots (offhours.rs never runs here).
const ZEROED: &str = "no two-sided quotes (Yahoo zeroes them out of hours): skipped";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS iv (
    day     TEXT NOT NULL,      -- US trading date the quotes belong to (ET)
    ticker  TEXT NOT NULL,      -- Yahoo symbol
    ts      TEXT NOT NULL,      -- when recorded (UTC ISO)
    spot    REAL,
    atm30   REAL,               -- 30-day constant-maturity ATM IV (decimal)
    rr25    REAL,               -- 25-delta call IV minus put IV, expiry nearest 30d
    rr_dte  INTEGER,
    term    TEXT,               -- JSON [[dte, atm_iv], ...]
    PRIMARY KEY (day, ticker)
);
";

pub fn db_path() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share/desk/iv.sqlite")
}

/// The US session whose prices a snapshot taken now holds: today from the 09:30 ET open on a weekday
/// (intraday until the evening run replaces it), else the previous weekday (holidays not handled: a
/// holiday run just repeats the prior close). Before the open the quotes are still the last close.
pub fn trading_day(now: DateTime<Utc>) -> NaiveDate {
    let et = now.with_timezone(&ET);
    let weekday = |d: NaiveDate| !matches!(d.weekday(), Weekday::Sat | Weekday::Sun);
    let mut d = et.date_naive();
    if weekday(d) && (et.hour(), et.minute()) >= (9, 30) {
        return d;
    }
    d -= Duration::days(1);
    while !weekday(d) {
        d -= Duration::days(1);
    }
    d
}

struct Snap {
    spot: f64,
    atm30: Option<f64>,
    rr25: Option<f64>,
    rr_dte: i64,
    term: Vec<(i64, f64)>,
}

/// Expiries within MAX_DTE (by the local date, as Python's date.today()), the nearest MAX_EXPIRIES.
fn pick_expiries(all: &[NaiveDate], today: NaiveDate) -> Vec<NaiveDate> {
    all.iter().copied().filter(|d| (1..=MAX_DTE).contains(&(*d - today).num_days())).take(MAX_EXPIRIES).collect()
}

/// Ok(None) = the symbol has no listed options in range.
async fn snapshot(y: &Yahoo, sym: &str) -> Result<Option<Snap>, String> {
    let first = match y.options(sym, None).await {
        Ok(v) => v,
        Err(e) if e == "no options" => return Ok(None),
        Err(e) => return Err(e),
    };
    let all: Vec<NaiveDate> = first["expirationDates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| DateTime::from_timestamp(v.as_i64()?, 0).map(|d| d.date_naive()))
        .collect();
    let exps = pick_expiries(&all, chrono::Local::now().date_naive());
    if exps.is_empty() {
        return Ok(None);
    }
    let r = y.risk_free().await;
    let (mut term, mut chains): (Vec<(i64, f64)>, Vec<Chain>) = (vec![], vec![]);
    let mut live = false;
    for d in exps {
        let got = match parse_options(sym, &first, None, r, Utc::now()) {
            Some(o) if o.chain.expiry == d => Some(o.chain),
            _ => y.chain(sym, Some(d), None).await.ok().map(|o| o.chain),
        };
        let Some(ch) = got else { continue };
        // zeroed out of hours (a stray stale quote, no OI) is not today's IV
        if !(ch.quoted() && ch.has_oi()) {
            continue;
        }
        live = true;
        if let Some(v) = O::atm_iv(&ch).filter(|v| *v != 0.0 && !v.is_nan()) {
            term.push((O::dte(ch.expiry, Utc::now()), (v * 1e5).round() / 1e5));
            chains.push(ch);
        }
    }
    if chains.is_empty() {
        return if live { Ok(None) } else { Err(ZEROED.into()) };
    }
    let now = Utc::now();
    // min() keeps the first of equal distances, like Python's
    let near = chains.iter().min_by_key(|c| (O::dte(c.expiry, now) - 30).abs()).unwrap();
    Ok(Some(Snap {
        spot: chains[0].spot,
        atm30: O::constant_maturity(&term, 30),
        rr25: O::rr25(near),
        rr_dte: O::dte(near.expiry, now),
        term,
    }))
}

/// Python's json.dumps of [[dte, iv], ...]: ints and shortest-repr floats, ", " separators.
fn term_json(term: &[(i64, f64)]) -> String {
    let parts: Vec<String> = term.iter().map(|(d, v)| format!("[{d}, {}]", py_float(*v))).collect();
    format!("[{}]", parts.join(", "))
}

/// repr(float): Rust's shortest round-trip digits, with ".0" on whole numbers.
fn py_float(v: f64) -> String {
    let s = format!("{v}");
    if s.contains(['.', 'e', 'N', 'i']) { s } else { format!("{s}.0") }
}

/// Python's f"{x:5.1f}" / f"{x:+5.1f}" including nan.
fn pct(x: Option<f64>, signed: bool) -> String {
    match x {
        Some(v) if !v.is_nan() => {
            if signed { format!("{:+5.1}", v * 100.0) } else { format!("{:5.1}", v * 100.0) }
        }
        _ => format!("{:>5}", if signed { "+nan" } else { "nan" }),
    }
}

pub fn main() -> anyhow::Result<i32> {
    let cfg = crate::live::load_config();
    let path = db_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch(SCHEMA)?;
    let day = trading_day(Utc::now()).format("%Y-%m-%d").to_string();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let y = Yahoo::new()?;
    let (mut ok, mut zeroed) = (0, 0);
    for sym in &cfg.watchlist {
        let t0 = Instant::now();
        let snap = match rt.block_on(snapshot(&y, sym)) {
            Err(e) if e == ZEROED => {
                println!("{sym:10} {e}");
                zeroed += 1;
                continue;
            }
            Err(e) => {
                println!("{sym:10} error: {}", e.chars().take(80).collect::<String>());
                continue;
            }
            Ok(None) => {
                println!("{sym:10} no options");
                continue;
            }
            Ok(Some(s)) => s,
        };
        let ts = Utc::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        db.execute(
            "INSERT OR REPLACE INTO iv VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            rusqlite::params![day, sym, ts, snap.spot, snap.atm30, snap.rr25, snap.rr_dte, term_json(&snap.term)],
        )?;
        ok += 1;
        println!(
            "{sym:10} atm30 {}%  rr25 {}  {} expiries  {:.1}s",
            pct(snap.atm30, false),
            pct(snap.rr25, true),
            snap.term.len(),
            t0.elapsed().as_secs_f64()
        );
    }
    println!("recorded {ok}/{} into {}", cfg.watchlist.len(), path.display());
    // PNL: every book leg's mark, spot, IV and greeks for the day (a quoted mark replaces the day's
    // row; a last-trade one only fills a gap, so the off-hours retry never overwrites the close)
    sync_moomoo();
    let book = crate::pnl::load_book();
    if !book.is_empty() {
        db.execute_batch(crate::pnl::SCHEMA)?;
        let now = Utc::now();
        let mut n = 0;
        for (g, r) in rt.block_on(crate::pnl::marks(&y, &book)) {
            match r {
                Ok((s, quoted)) => {
                    crate::pnl::write_snap(&db, trading_day(now), &g, now, &s, quoted)?;
                    n += 1;
                    println!("{:24} mark {:.2}  spot {:.2}  iv {:.1}%{}", g.key(), s.mark, s.spot, s.iv * 100.0, if quoted { "" } else { "  (last trade)" });
                }
                Err(e) => println!("{:24} {e}", g.key()),
            }
        }
        println!("PNL: snapped {n}/{} legs", book.len());
    }
    // a run that only met zeroed (out-of-hours) chains isn't a failure: the other timer slot records
    Ok(if ok > 0 || zeroed > 0 { 0 } else { 1 })
}

/// moomoo: replace the book's synced legs with what OpenD holds now (manual legs untouched). OpenD
/// offline or refusing = the saved book is snapped as it is.
fn sync_moomoo() {
    let addr = match crate::moomoo::configured_addr() {
        None => return,
        Some(Err(e)) => return println!("moomoo: {e}"),
        Some(Ok(a)) => a,
    };
    let r = crate::moomoo::sync(addr);
    let mut n = 0;
    if let Ok(s) = &r {
        let old = crate::pnl::load_book();
        let (book, clash) = crate::moomoo::merge(&old, &s.legs);
        for k in s.skipped.iter().chain(&clash) {
            println!("moomoo skipped {} {} ({})", k.code, crate::pnl::qty_text(k.qty), k.why);
        }
        n = s.skipped.len() + clash.len();
        if book != old
            && let Err(e) = crate::pnl::save_book(&book)
        {
            println!("moomoo: book not saved: {e}");
        }
    }
    println!("{}", crate::moomoo::summary(&r, n));
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn et(y: i32, m: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        ET.with_ymd_and_hms(y, m, d, h, mi, 0).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn trading_day_matches_python() {
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(trading_day(et(2026, 10, 16, 16, 15)), d("2026-10-16")); // Fri after the close
        assert_eq!(trading_day(et(2026, 10, 16, 16, 14)), d("2026-10-16")); // intraday: today's prices
        assert_eq!(trading_day(et(2026, 10, 16, 9, 30)), d("2026-10-16")); // the open
        assert_eq!(trading_day(et(2026, 10, 16, 9, 29)), d("2026-10-15")); // before the open: last close
        assert_eq!(trading_day(et(2026, 10, 18, 23, 0)), d("2026-10-16")); // Sunday
        assert_eq!(trading_day(et(2026, 10, 19, 9, 0)), d("2026-10-16")); // Monday morning
    }

    #[test]
    fn term_json_matches_python_dumps() {
        assert_eq!(term_json(&[(3, 0.29697), (5, 0.3), (8, 1.0)]), "[[3, 0.29697], [5, 0.3], [8, 1.0]]");
        assert_eq!(term_json(&[]), "[]");
    }

    #[test]
    fn print_formats_match_python() {
        assert_eq!(pct(Some(0.39785), false), " 39.8");
        assert_eq!(pct(Some(-0.0534), true), " -5.3");
        assert_eq!(pct(None, false), "  nan");
        assert_eq!(pct(None, true), " +nan");
    }

    #[test]
    fn expiry_window() {
        let t = NaiveDate::from_ymd_opt(2026, 10, 19).unwrap();
        let all: Vec<NaiveDate> = (0..30).map(|i| t + Duration::days(i * 20)).collect();
        let got = pick_expiries(&all, t);
        assert_eq!(got.len(), 10);
        assert_eq!(got[0], t + Duration::days(20)); // today's expiry (0 days) is out
        let far = pick_expiries(&[t + Duration::days(400), t + Duration::days(401)], t);
        assert_eq!(far, vec![t + Duration::days(400)]);
    }
}
