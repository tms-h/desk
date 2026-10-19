//! Options out of US hours. Yahoo then zeroes every bid, ask and open interest; only last price, last
//! trade time and volume survive. So whenever a chain arrives with real two-sided quotes we keep its
//! bids, asks and OI on disk (~/.cache/desk/chains/SYM_EXPIRY.json, latest only), and when a zeroed
//! chain arrives we show, in order: that snapshot if it is from the latest session; else IVs from last
//! trades made in the latest session, solved against that session's close; else an older snapshot.
//! The chain's `src` says which, and OMON/SKEW label it. The recorder never comes through here.
use crate::options::{self as O, Chain, Quotes};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::America::New_York as ET;
use serde_json::{Value, json};
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache/desk/chains")
}

fn file(dir: &std::path::Path, sym: &str, expiry: NaiveDate) -> PathBuf {
    let safe: String = sym.chars().map(|c| if c.is_ascii_alphanumeric() || "^.-=".contains(c) { c } else { '_' }).collect();
    dir.join(format!("{safe}_{expiry}.json"))
}

/// One leg on disk: [bid, ask, oi].
type Kept = Option<[f64; 3]>;

/// Bids, asks and OI as kept on disk.
#[derive(Debug, PartialEq)]
pub struct Snap {
    /// When the quotes were fetched (unix seconds).
    pub at: i64,
    pub spot: f64,
    /// (strike, call [bid, ask, oi], put [bid, ask, oi])
    pub rows: Vec<(f64, Kept, Kept)>,
}

impl Snap {
    pub fn of(ch: &Chain, at: i64) -> Snap {
        let leg = |l: &Option<O::Leg>| l.as_ref().map(|l| [l.bid.unwrap_or(0.0), l.ask.unwrap_or(0.0), l.oi as f64]);
        Snap { at, spot: ch.spot, rows: ch.rows.iter().map(|r| (r.strike, leg(&r.call), leg(&r.put))).collect() }
    }
    pub fn to_json(&self) -> Value {
        json!({"at": self.at, "spot": self.spot, "rows": self.rows.iter().map(|(k, c, p)| json!([k, c, p])).collect::<Vec<_>>()})
    }
    pub fn from_json(v: &Value) -> Option<Snap> {
        let leg = |v: &Value| -> Option<[f64; 3]> {
            let a = v.as_array()?;
            Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
        };
        let rows = v["rows"].as_array()?.iter().filter_map(|r| Some((r[0].as_f64()?, leg(&r[1]), leg(&r[2])))).collect();
        Some(Snap { at: v["at"].as_i64()?, spot: v["spot"].as_f64()?, rows })
    }
    fn has_oi(&self) -> bool {
        self.rows.iter().any(|(_, c, p)| c.is_some_and(|l| l[2] > 0.0) || p.is_some_and(|l| l[2] > 0.0))
    }
}

pub fn save(dir: &std::path::Path, sym: &str, expiry: NaiveDate, s: &Snap) {
    let _ = std::fs::create_dir_all(dir);
    let p = file(dir, sym, expiry);
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, s.to_json().to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

pub fn load(dir: &std::path::Path, sym: &str, expiry: NaiveDate) -> Option<Snap> {
    Snap::from_json(&serde_json::from_str(&std::fs::read_to_string(file(dir, sym, expiry)).ok()?).ok()?)
}

/// Drop snapshots of expiries already past (cheap: one directory listing per save).
fn prune(dir: &std::path::Path, today: NaiveDate) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let date = name.strip_suffix(".json").and_then(|n| n.rsplit('_').next()).and_then(|d| d.parse::<NaiveDate>().ok());
        if date.is_some_and(|d| d < today) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// OI from a snapshot onto a chain that has none.
fn borrow_oi(ch: &mut Chain, s: &Snap) {
    for row in ch.rows.iter_mut() {
        let Some((_, c, p)) = s.rows.iter().find(|r| r.0 == row.strike) else { continue };
        for (leg, got) in [(&mut row.call, c), (&mut row.put, p)] {
            if let (Some(l), Some(g)) = (leg.as_mut(), got) {
                l.oi = g[2] as i64;
            }
        }
    }
}

/// The snapshot's bids, asks and OI on today's strikes (today's last and volume stay), priced as of
/// the snapshot: its spot, its time to expiry.
fn apply(ch: &mut Chain, s: &Snap) {
    for row in ch.rows.iter_mut() {
        let got = s.rows.iter().find(|r| r.0 == row.strike);
        for (i, leg) in [&mut row.call, &mut row.put].into_iter().enumerate() {
            let Some(l) = leg.as_mut() else { continue };
            let g = got.and_then(|r| if i == 0 { r.1 } else { r.2 });
            (l.bid, l.ask, l.oi) = match g {
                Some(g) => (Some(g[0]), Some(g[1]), g[2] as i64),
                None => (None, None, 0),
            };
        }
    }
    ch.spot = s.spot;
    ch.t = O::year_frac(ch.expiry, DateTime::from_timestamp(s.at, 0).unwrap_or_default());
    ch.quotes = Quotes::Saved(s.at);
    O::enrich(ch);
}

/// A freshly fetched, enriched chain: keep it if quoted, else replace its prices as described at the
/// top. `close` = the underlying's regular-session price from the same response.
pub fn settle_in(dir: &std::path::Path, ch: &mut Chain, close: Option<f64>, now: DateTime<Utc>) {
    if ch.quoted() {
        let old = (!ch.has_oi()).then(|| load(dir, &ch.symbol, ch.expiry)).flatten().filter(|s| s.has_oi());
        if let Some(s) = &old {
            // quoted but OI zeroed (SPX overnight): the session's OI, re-enriched so MIN_OI applies
            borrow_oi(ch, s);
            O::enrich(ch);
        }
        if ch.legs().filter(|l| l.mid().is_some()).count() >= 2 {
            // stamped no later than the latest close: with the market shut these are the close's quotes
            save(dir, &ch.symbol, ch.expiry, &Snap::of(ch, now.timestamp().min(O::last_session(now).1)));
            prune(dir, now.with_timezone(&ET).date_naive());
        }
        return;
    }
    let (session, close_t) = O::last_session(now);
    let snap = load(dir, &ch.symbol, ch.expiry);
    let of_session = |s: &Snap| DateTime::from_timestamp(s.at, 0).is_some_and(|d| d.with_timezone(&ET).date_naive() >= session);
    if let Some(s) = snap.as_ref().filter(|s| of_session(s)) {
        return apply(ch, s);
    }
    let mut last = ch.clone();
    if let Some(c) = close.filter(|c| *c > 0.0) {
        last.spot = c;
    }
    last.t = O::year_frac(ch.expiry, DateTime::from_timestamp(close_t.min(now.timestamp()), 0).unwrap_or(now));
    O::enrich_last(&mut last, session);
    last.quotes = Quotes::Last(close_t);
    let any = last.legs().any(|l| l.from_last);
    match snap {
        Some(s) if !any => apply(ch, &s),
        s => {
            if let Some(s) = s {
                borrow_oi(&mut last, &s);
            }
            *ch = last;
        }
    }
}

pub fn settle(ch: &mut Chain, close: Option<f64>, now: DateTime<Utc>) {
    settle_in(&dir(), ch, close, now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::{Leg, Row};
    use chrono::TimeZone;

    fn et(y: i32, m: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
        ET.with_ymd_and_hms(y, m, d, h, mi, 0).unwrap().with_timezone(&Utc)
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("desk-offhours-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A 20-strike chain around 100, priced at 30 vol at `now`; `zero` = Yahoo's out-of-hours shape.
    fn chain(now: DateTime<Utc>, zero: bool, last_t: i64) -> Chain {
        let expiry = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        let t = O::year_frac(expiry, now);
        let rows = (0..20)
            .map(|i| {
                let k = 80.0 + 2.0 * i as f64;
                let leg = |call: bool| {
                    let p = O::bs_price(call, 100.0, k, t, 0.04, 0.0, 0.30);
                    let (b, a, oi) = if zero { (0.0, 0.0, 0) } else { ((p - 0.02).max(0.01), p.max(0.01) + 0.02, 400) };
                    Some(Leg { bid: Some(b), ask: Some(a), last: Some(p), last_t: Some(last_t), vol: 50, oi, ..Default::default() })
                };
                Row { strike: k, call: leg(true), put: leg(false) }
            })
            .collect();
        let mut ch = Chain { symbol: "X".into(), expiry, spot: 100.0, r: 0.04, q: 0.0, t, rows, quotes: Quotes::Live };
        O::enrich(&mut ch);
        ch
    }

    #[test]
    fn last_session_is_the_latest_open_weekday() {
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        assert_eq!(O::last_session(et(2026, 10, 18, 21, 0)).0, d(10, 16)); // Sunday night: Friday
        assert_eq!(O::last_session(et(2026, 10, 19, 9, 29)).0, d(10, 16)); // Monday pre-open: Friday
        assert_eq!(O::last_session(et(2026, 10, 19, 9, 30)).0, d(10, 19)); // Monday open: Monday
        assert_eq!(O::last_session(et(2026, 10, 16, 20, 0)).0, d(10, 16)); // Friday evening
        assert_eq!(O::last_session(et(2026, 10, 18, 21, 0)).1, et(2026, 10, 16, 16, 0).timestamp());
    }

    #[test]
    fn session_last_rule() {
        let sun = et(2026, 10, 18, 21, 0);
        let fri = et(2026, 10, 16, 15, 59).timestamp();
        let sep = et(2026, 9, 21, 11, 0).timestamp();
        assert!(O::traded_in(Some(fri), NaiveDate::from_ymd_opt(2026, 10, 16).unwrap()));
        assert!(!O::traded_in(Some(sep), NaiveDate::from_ymd_opt(2026, 10, 16).unwrap()));
        assert!(!O::traded_in(None, NaiveDate::from_ymd_opt(2026, 10, 16).unwrap()));

        // Friday lasts: IVs come back at about the vol they were priced at, flagged, never mids
        let d = tmp("last");
        let mut ch = chain(et(2026, 10, 16, 16, 0), true, fri);
        settle_in(&d, &mut ch, Some(100.0), sun);
        assert_eq!(ch.quotes, Quotes::Last(et(2026, 10, 16, 16, 0).timestamp()));
        let otm: Vec<&Leg> = ch.rows.iter().filter_map(|r| r.leg(r.strike >= 100.0)).collect();
        assert!(otm.iter().all(|l| l.from_last && l.mid().is_none()));
        for l in &otm {
            assert!((l.iv.unwrap() - 0.30).abs() < 0.01, "{:?}", l.iv);
        }
        assert!(ch.rows.iter().flat_map(|r| [&r.call, &r.put]).flatten().all(|l| l.delta.is_some()));
        assert!(O::fit_atm(&ch).is_some_and(|v| (v - 0.30).abs() < 0.01));
        assert!(!ch.has_oi());

        // September lasts: blank, and no junk delta
        let mut old = chain(et(2026, 10, 16, 16, 0), true, sep);
        settle_in(&d, &mut old, Some(100.0), sun);
        assert!(old.legs().all(|l| l.iv.is_none() && l.delta.is_none() && !l.from_last));
        assert!(O::fit_atm(&old).is_none());
    }

    #[test]
    fn snapshot_round_trip() {
        let d = tmp("snap");
        let fri = et(2026, 10, 16, 15, 59);
        let live = chain(fri, false, fri.timestamp());
        let s = Snap::of(&live, fri.timestamp());
        assert_eq!(Snap::from_json(&s.to_json()), Some(s));

        // a quoted chain is kept; the zeroed one on Sunday gets Friday's quotes, OI and IVs back
        let mut l2 = live.clone();
        settle_in(&d, &mut l2, Some(100.0), fri);
        assert_eq!(l2, live);
        let mut sun = chain(fri, true, fri.timestamp());
        settle_in(&d, &mut sun, Some(101.0), et(2026, 10, 18, 21, 0));
        assert_eq!(sun.quotes, Quotes::Saved(fri.timestamp()));
        assert_eq!(sun.spot, 100.0);
        for (a, b) in sun.legs().zip(live.legs()) {
            let near = |x: Option<f64>, y: Option<f64>| (x.unwrap() - y.unwrap()).abs() < 1e-9;
            assert!(near(a.bid, b.bid) && near(a.ask, b.ask) && a.oi == b.oi);
            assert_eq!(a.iv.is_some(), b.iv.is_some());
            assert!((a.iv.unwrap_or(0.0) - b.iv.unwrap_or(0.0)).abs() < 1e-3);
        }

        // quoted but OI zeroed (SPX overnight): OI borrowed, the snapshot keeps it
        let mut spx = chain(fri, false, fri.timestamp());
        for row in spx.rows.iter_mut() {
            for l in [&mut row.call, &mut row.put].into_iter().flatten() {
                l.oi = 0;
            }
        }
        O::enrich(&mut spx);
        settle_in(&d, &mut spx, Some(100.0), et(2026, 10, 18, 21, 0));
        assert!(spx.legs().all(|l| l.oi == 400) && spx.quotes == Quotes::Live);
        assert!(load(&d, "X", live.expiry).unwrap().has_oi());
        let _ = std::fs::remove_dir_all(&d);
    }
}
