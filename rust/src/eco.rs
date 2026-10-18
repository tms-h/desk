//! ECO: the economic calendar from ForexFactory's free weekly JSON (desk/eco.py).
//!
//!     https://nfs.faireconomy.media/ff_calendar_thisweek.json
//!     [{"title": "CPI y/y", "country": "GBP", "date": "2026-10-21T02:00:00-04:00", "impact": "High",
//!       "forecast": "3.9%", "previous": "3.8%"}, ...]          ("actual" appears only sometimes)
//!
//! `rows` is pure and checked against tests/vectors_eco.json; `fetch` caches the raw week on disk so a
//! restart or a failed request still has something to show.
use chrono::{DateTime, Duration, TimeZone};
use serde_json::Value;
use std::path::PathBuf;

pub const URL: &str = "https://nfs.faireconomy.media/ff_calendar_thisweek.json";
/// The feed asks for gentle polling; it only changes when forecasts move.
pub const FRESH: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// One calendar line. Event rows have phase "past" or "next"; marker rows ("now", "tomorrow",
/// "Wed 21") carry only the phase.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub phase: String,
    pub time: String,
    pub cty: String,
    pub event: String,
    pub act: String,
    pub fcst: String,
    pub prev: String,
    pub imp: u8,
}

impl Row {
    pub fn is_event(&self) -> bool {
        self.phase == "past" || self.phase == "next"
    }
    fn marker(phase: &str) -> Row {
        Row { phase: phase.into(), time: String::new(), cty: String::new(), event: String::new(), act: String::new(), fcst: String::new(), prev: String::new(), imp: 0 }
    }
}

fn cty(c: &str) -> String {
    match c {
        "USD" => "US",
        "EUR" => "EZ",
        "GBP" => "GB",
        "JPY" => "JP",
        "AUD" => "AU",
        "NZD" => "NZ",
        "CAD" => "CA",
        "CHF" => "CH",
        "CNY" => "CN",
        "ALL" => "··",
        _ => return c.chars().take(2).collect(),
    }
    .into()
}

fn impact(s: &str) -> u8 {
    match s.to_uppercase().as_str() {
        "HIGH" => 3,
        "MEDIUM" => 2,
        "HOLIDAY" => 0,
        _ => 1,
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(false) => String::new(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        o => o.to_string(),
    }
}

/// Calendar rows, times in tz: the last max_past events of today before now, a "now" marker, then
/// everything after with a marker at each new day. Drops events below min_impact (holidays, impact
/// 0, stay only when min_impact is 0).
pub fn rows<Tz: TimeZone>(items: &[Value], now: DateTime<Tz>, tz: &Tz, min_impact: u8, max_past: usize) -> Vec<Row>
where
    Tz::Offset: std::fmt::Display,
{
    let mut evs: Vec<(DateTime<Tz>, Row)> = vec![];
    for it in items {
        let Some(t) = it.get("date").and_then(|d| d.as_str()).and_then(|d| DateTime::parse_from_rfc3339(d).ok()) else { continue };
        let t = t.with_timezone(tz);
        let imp = impact(it.get("impact").and_then(|x| x.as_str()).unwrap_or(""));
        if imp < min_impact {
            continue;
        }
        let c = it.get("country").map(text).unwrap_or_default().to_uppercase();
        let row = Row {
            phase: String::new(),
            time: t.format("%H:%M").to_string(),
            cty: cty(&c),
            event: it.get("title").map(text).unwrap_or_default().trim().to_string(),
            act: it.get("actual").map(text).unwrap_or_default(),
            fcst: it.get("forecast").map(text).unwrap_or_default(),
            prev: it.get("previous").map(text).unwrap_or_default(),
            imp,
        };
        evs.push((t, row));
    }
    evs.sort_by(|a, b| a.0.cmp(&b.0)); // stable, like Python's sort
    let now = now.with_timezone(tz);
    let today = now.date_naive();
    let past: Vec<&(DateTime<Tz>, Row)> = evs.iter().filter(|e| e.0 <= now && e.0.date_naive() == today).collect();
    let past = if max_past > 0 { &past[past.len().saturating_sub(max_past)..] } else { &past[..0] };
    let mut out: Vec<Row> = past.iter().map(|e| Row { phase: "past".into(), ..e.1.clone() }).collect();
    out.push(Row::marker("now"));
    let mut day = today;
    for e in evs.iter().filter(|e| e.0 > now) {
        let d = e.0.date_naive();
        if d != day {
            let label = if d == today + Duration::days(1) { "tomorrow".to_string() } else { e.0.format("%a %d").to_string() };
            out.push(Row::marker(&label));
            day = d;
        }
        out.push(Row { phase: "next".into(), ..e.1.clone() });
    }
    out
}

/// What a calendar widget shows: events at or above min_impact, a day marker only when something
/// sits under it.
pub fn shown(rows: &[Row], min_impact: u8) -> Vec<&Row> {
    let mut out: Vec<&Row> = vec![];
    for r in rows.iter().filter(|r| !r.is_event() || r.imp >= min_impact) {
        let marker = !r.is_event();
        if marker && out.last().is_some_and(|l| !l.is_event() && l.phase != "now") {
            *out.last_mut().unwrap() = r;
        } else {
            out.push(r);
        }
    }
    while out.last().is_some_and(|l| !l.is_event() && l.phase != "now") {
        out.pop();
    }
    out
}

fn cache_path() -> PathBuf {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache"));
    base.join("desk").join("ff_calendar_thisweek.json")
}

/// (items, age) from the disk cache (shared with the Python app).
fn load_cached() -> Option<(Vec<Value>, std::time::Duration)> {
    let p = cache_path();
    let items: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
    let age = std::fs::metadata(&p).ok()?.modified().ok()?.elapsed().unwrap_or_default();
    Some((items, age))
}

/// The week's items and a status: "" fresh, "stale" (old cache after a failed request), "no data".
pub async fn fetch(y: &crate::live::Yahoo, force: bool) -> (Option<Vec<Value>>, String) {
    let cached = load_cached();
    if let Some((items, age)) = &cached
        && *age < FRESH
        && !force
    {
        return (Some(items.clone()), String::new());
    }
    let got = y.get_text(URL).await.ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_array().cloned());
    match got {
        Some(items) => {
            let p = cache_path();
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, serde_json::to_string(&items).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
            (Some(items), String::new())
        }
        None => match cached {
            Some((items, _)) => (Some(items), "stale".into()),
            None => (None, "no data".into()),
        },
    }
}

/// The demo calendar in row form.
pub fn demo_rows() -> Vec<Row> {
    crate::demo::ECO
        .iter()
        .map(|e| Row {
            phase: e.phase.into(),
            time: e.time.into(),
            cty: e.cty.into(),
            event: e.event.into(),
            act: e.act.into(),
            fcst: e.fcst.into(),
            prev: String::new(),
            imp: e.imp,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_match_python() {
        let p = format!("{}/../tests/vectors_eco.json", env!("CARGO_MANIFEST_DIR"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let tz: chrono_tz::Tz = v["tz"].as_str().unwrap().parse().unwrap();
        let items = v["items"].as_array().unwrap();
        let cases = v["rows"].as_array().unwrap();
        assert!(!cases.is_empty());
        for c in cases {
            let now = DateTime::parse_from_rfc3339(c["now"].as_str().unwrap()).unwrap().with_timezone(&tz);
            let got = rows(items, now, &tz, c["min_impact"].as_u64().unwrap() as u8, c["max_past"].as_u64().unwrap() as usize);
            let got: Vec<Value> = got
                .iter()
                .map(|r| serde_json::json!([r.phase, r.time, r.cty, r.event, r.act, r.fcst, r.prev, r.imp]))
                .collect();
            assert_eq!(Value::Array(got), c["out"], "{}", c["now"]);
        }
    }
}
