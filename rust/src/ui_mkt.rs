//! Market screens (desk/eqs.py, most.py, gc.py, wirp.py): EQS screener, MOST lists, GC Treasury
//! curve, WIRP fed funds odds. Lines of styled spans like ui_rv; data in market.rs.
use crate::app::App;
use crate::fund::Blob;
use crate::market::{self as M, Gc, Row, Uni, Wirp};
use crate::mouse::{Hit, key};
use crate::research::{Func, Research};
use crate::theme::{self as T, fg};
use crate::ui::Ln;
use crate::ui_rv::{center, crop, st};
use chrono::{Datelike, NaiveDate};
use ratatui::style::{Color, Style};
use std::cell::Cell;

// ---------------------------------------------------------------- state

pub const UNIVERSES: [&str; 3] = ["ALL", "US", "ASX"];
const PE_OPTS: [(&str, Option<(f64, f64)>); 5] =
    [("any", None), ("<15", Some((0.0, 15.0))), ("15-25", Some((15.0, 25.0))), ("25-40", Some((25.0, 40.0))), (">40", Some((40.0, 1e9)))];
const CAP_OPTS: [(&str, Option<(f64, f64)>); 5] = [
    ("any", None),
    (">200B", Some((200e9, 1e15))),
    ("50-200B", Some((50e9, 200e9))),
    ("10-50B", Some((10e9, 50e9))),
    ("<10B", Some((0.0, 10e9))),
];
const MOVE_OPTS: [(&str, Option<(f64, f64)>); 5] =
    [("any", None), ("≥+2%", Some((2.0, 1e9))), ("up", Some((0.0, 1e9))), ("down", Some((-1e9, 0.0))), ("≤−2%", Some((-1e9, -2.0)))];
/// Sort key, header, default descending.
const SORTS: [(&str, bool); 6] = [("code", false), ("chg", true), ("cap", true), ("pe", false), ("turnover", true), ("r52", true)];
pub const FILTER_N: [usize; 5] = [3, 12, 5, 5, 5];

pub struct EqsState {
    /// universe, sector, P/E, cap, move option indices
    pub f: [usize; 5],
    pub sort_i: usize,
    pub desc: bool,
    pub cursor: usize,
    pub top: Cell<usize>,
}
impl Default for EqsState {
    fn default() -> Self {
        EqsState { f: [0; 5], sort_i: 2, desc: true, cursor: 0, top: Cell::new(0) }
    }
}
impl EqsState {
    pub fn sort(&mut self, d: i64) {
        self.sort_i = (self.sort_i as i64 + d).rem_euclid(SORTS.len() as i64) as usize;
        self.desc = SORTS[self.sort_i].1;
        self.cursor = 0;
    }
}

#[derive(Default)]
pub struct MostState {
    pub asx: bool,
    pub pane: usize,
    pub cursor: usize,
}

fn sector_opt(i: usize) -> &'static str {
    if i == 0 { "all" } else { M::SECTORS[i - 1].1 }
}

fn key_of(r: &Row, key: &str) -> Option<f64> {
    match key {
        "chg" => Some(r.chg),
        "cap" => r.cap,
        "pe" => r.pe,
        "turnover" => Some(r.turnover),
        "r52" => r.r52,
        _ => None,
    }
}

/// Filtered and sorted EQS rows; a missing sort value always sinks.
pub fn eqs_rows<'a>(rows: &'a [Row], s: &EqsState) -> Vec<&'a Row> {
    let uni = UNIVERSES[s.f[0]];
    let sector = sector_opt(s.f[1]);
    let (pe, cap, mv) = (PE_OPTS[s.f[2]].1, CAP_OPTS[s.f[3]].1, MOVE_OPTS[s.f[4]].1);
    let inr = |v: Option<f64>, b: Option<(f64, f64)>| b.is_none_or(|(lo, hi)| v.is_some_and(|v| lo <= v && v < hi));
    let mut out: Vec<&Row> = rows
        .iter()
        .filter(|r| uni == "ALL" || r.asx == (uni == "ASX"))
        .filter(|r| sector == "all" || r.sector == sector)
        .filter(|r| inr(r.pe, pe) && inr(r.cap, cap))
        .filter(|r| mv.is_none_or(|(lo, hi)| lo <= r.chg && r.chg <= hi && !(lo == 0.0 && r.chg <= 0.0)))
        .collect();
    let (key, desc) = (SORTS[s.sort_i].0, s.desc);
    if key == "code" {
        out.sort_by(|a, b| if desc { b.code.cmp(&a.code) } else { a.code.cmp(&b.code) });
    } else {
        out.sort_by(|a, b| match (key_of(a, key), key_of(b, key)) {
            (Some(x), Some(y)) => if desc { y.total_cmp(&x) } else { x.total_cmp(&y) },
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        });
    }
    out
}

/// MOST's three lists for one market: most active by $ volume, gainers, losers.
pub fn most_lists(rows: &[Row], asx: bool) -> [Vec<&Row>; 3] {
    let mine: Vec<&Row> = rows.iter().filter(|r| r.asx == asx).collect();
    let mut active = mine.clone();
    active.sort_by(|a, b| b.turnover.total_cmp(&a.turnover));
    let mut gain: Vec<&Row> = mine.iter().copied().filter(|r| r.chg > 0.0).collect();
    gain.sort_by(|a, b| b.chg.total_cmp(&a.chg));
    let mut lose: Vec<&Row> = mine.iter().copied().filter(|r| r.chg < 0.0).collect();
    lose.sort_by(|a, b| a.chg.total_cmp(&b.chg));
    [active, gain, lose]
}

pub fn uni<'a>(app: &'a App, r: &Research) -> Option<&'a Uni> {
    match r.fund(&app.opt).0 {
        Some(Blob::Uni(u)) => Some(u),
        _ => None,
    }
}

// ---------------------------------------------------------------- drawing helpers (market.py)

fn heat_bg(x: f64, full: f64) -> Color {
    T::lerp(T::BG, if x >= 0.0 { T::UP } else { T::DOWN }, (x.abs() / full).min(1.0) * 0.38)
}

const EIGHTHS: [&str; 9] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉", "█"];

/// Left-anchored bar with 1/8 cell resolution.
fn hbar(frac: f64, width: usize) -> String {
    let units = (frac.clamp(0.0, 1.0) * width as f64 * 8.0).round_ties_even() as usize;
    let (full, part) = (units / 8, units % 8);
    let mut s = "█".repeat(full);
    if part > 0 && full < width {
        s.push_str(EIGHTHS[part]);
    }
    let n = s.chars().count();
    s + &" ".repeat(width.saturating_sub(n))
}

/// Right-anchored bar (grows leftward), whole cells plus a half block.
fn rbar(frac: f64, width: usize) -> String {
    let units = (frac.clamp(0.0, 1.0) * width as f64 * 2.0).round_ties_even() as usize;
    let (full, half) = (units / 2, units % 2);
    let s = format!("{}{}", if half > 0 && full < width { "▐" } else { "" }, "█".repeat(full));
    let n = s.chars().count();
    " ".repeat(width.saturating_sub(n)) + &s
}

pub fn compact(n: f64) -> String {
    let a = n.abs();
    for (div, suf) in [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "k")] {
        if a >= div {
            let v = n / div;
            return if v.abs() < 100.0 { format!("{v:.1}{suf}") } else { format!("{v:.0}{suf}") };
        }
    }
    format!("{n:.0}")
}

fn price(r: &Row, big_whole: bool) -> String {
    let dp = if big_whole && r.px >= 10000.0 { 0 } else { 2 };
    format!("{}{}", if r.asx { "A$" } else { "" }, crate::model::num(r.px, dp, true))
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w { s.chars().take(w).collect() } else { format!("{s}{}", " ".repeat(w - n)) }
}
fn rpad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w { s.to_string() } else { format!("{}{s}", " ".repeat(w - n)) }
}

/// Header chip: plain text on the raised background (market.py paint_head).
fn chip(text: &str, c: Color) -> Ln {
    Ln::new().s(format!(" {text} "), st(Some(c), Some(T::RAISED), false))
}

fn age(sec: f64) -> String {
    if sec < 90.0 {
        format!("{}s", sec as i64)
    } else if sec < 5400.0 {
        format!("{}m", (sec / 60.0) as i64)
    } else if sec < 86400.0 * 2.0 {
        format!("{}h", (sec / 3600.0) as i64)
    } else {
        format!("{}d", (sec / 86400.0) as i64)
    }
}

/// Solid line chart at half-cell vertical resolution (▀ ▄ with fg/bg). x in cells, y in pixels
/// (0 = top, 2h−1 = bottom); a higher prio wins a shared pixel.
struct Lines {
    w: usize,
    h: usize,
    px: Vec<Option<(u8, Color)>>,
    guides: Vec<bool>,
}
impl Lines {
    fn new(w: usize, h: usize) -> Self {
        Lines { w, h, px: vec![None; w * h * 2], guides: vec![false; h] }
    }
    fn set(&mut self, c: i64, p: i64, col: Color, prio: u8) {
        if c >= 0 && (c as usize) < self.w && p >= 0 && (p as usize) < self.h * 2 {
            let i = p as usize * self.w + c as usize;
            if self.px[i].is_none_or(|(q, _)| prio >= q) {
                self.px[i] = Some((prio, col));
            }
        }
    }
    /// Each column spans from the midpoint with its left neighbour to the one with its right, so
    /// steep segments stay joined.
    fn polyline(&mut self, pts: &[(f64, f64)], col: Color, prio: u8) {
        if pts.is_empty() {
            return;
        }
        let y_at = |c: f64| -> f64 {
            if c <= pts[0].0 {
                return pts[0].1;
            }
            for w in pts.windows(2) {
                let ((xa, ya), (xb, yb)) = (w[0], w[1]);
                if xa <= c && c <= xb {
                    return ya + (yb - ya) * if xb > xa { (c - xa) / (xb - xa) } else { 0.0 };
                }
            }
            pts[pts.len() - 1].1
        };
        let (c0, c1) = (pts[0].0.round_ties_even() as i64, pts[pts.len() - 1].0.round_ties_even() as i64);
        for c in c0..=c1 {
            let y = y_at(c as f64);
            let lo = if c > c0 { (y + y_at(c as f64 - 1.0)) / 2.0 } else { y };
            let hi = if c < c1 { (y + y_at(c as f64 + 1.0)) / 2.0 } else { y };
            let (a, b) = (lo.min(hi), lo.max(hi));
            for p in a.min(y).round_ties_even() as i64..=b.max(y).round_ties_even() as i64 {
                self.set(c, p, col, prio);
            }
        }
    }
    fn guide(&mut self, p: i64) {
        if p >= 0 && ((p / 2) as usize) < self.h {
            self.guides[(p / 2) as usize] = true;
        }
    }
    fn rows(&self) -> Vec<Ln> {
        (0..self.h)
            .map(|r| {
                let mut t = Ln::new();
                for c in 0..self.w {
                    let (a, b) = (self.px[2 * r * self.w + c], self.px[(2 * r + 1) * self.w + c]);
                    match (a, b) {
                        (Some(a), Some(b)) if a.1 == b.1 => t.push("█", fg(a.1)),
                        (Some(a), Some(b)) => t.push("▀", st(Some(a.1), Some(b.1), false)),
                        (Some(a), None) => t.push("▀", fg(a.1)),
                        (None, Some(b)) => t.push("▄", fg(b.1)),
                        _ if self.guides[r] && c % 3 == 0 => t.push("·", fg(T::GRID)),
                        _ => t.push(" ", Style::new()),
                    }
                }
                t
            })
            .collect()
    }
}

const SPARK6: [char; 6] = ['▁', '▂', '▃', '▄', '▅', '▆'];

/// Solid block sparkline, lightly smoothed (widgets.spark).
fn spark(values: &[f64], width: usize) -> String {
    if width == 0 || values.is_empty() {
        return String::new();
    }
    let raw = crate::chart::resample(values, width);
    let v: Vec<f64> = (0..raw.len()).map(|i| if i == 0 { raw[0] } else { (raw[i - 1] + raw[i]) / 2.0 }).collect();
    let (lo, hi) = (crate::model::min(&v), crate::model::max(&v));
    let rng = if hi - lo == 0.0 { 1.0 } else { hi - lo };
    v.iter().map(|x| SPARK6[(((x - lo) / rng * (6.0 - 0.001)) as usize).min(5)]).collect()
}

fn dimln(msg: &str) -> Vec<Ln> {
    vec![Ln::new(), Ln::new().s(format!("  {msg}"), fg(T::DIM))]
}

// ---------------------------------------------------------------- dispatch (from ui_rv)

pub fn label(func: Func) -> &'static str {
    match func {
        Func::Eqs => "  S&P 500 + ASX 200",
        Func::Most => "  most active · gainers · losers",
        Func::Gc => "  US Treasury par curve",
        Func::Wirp => "  fed funds futures (ZQ)",
        _ => "",
    }
}

pub fn hints(func: Func) -> Vec<(&'static str, &'static str)> {
    let mut h = match func {
        Func::Eqs => vec![("↑↓ j k", "row"), ("⏎", "load"), ("← →", "sort"), ("-", "flip"), ("1-5", "filters"), ("0", "reset")],
        Func::Most => vec![("← → h l", "list"), ("↑↓ j k", "row"), ("⏎", "load"), ("[ ]", "US / ASX")],
        _ => vec![("a-z", "command")],
    };
    h.extend([("tab", "next screen"), ("esc", "back")]);
    h
}

pub fn chips(app: &App, r: &Research) -> Vec<Ln> {
    let busy = app.opt.busy(&r.fund_key());
    let (blob, note) = r.fund(&app.opt);
    let stale = note == "stale";
    let mut out = vec![];
    if app.demo {
        return vec![chip("SAMPLE", T::DIM)];
    }
    match (r.func, blob) {
        (Func::Gc, Some(Blob::Gc(d))) => {
            out.push(chip(&format!("FRED H.15 daily · {}", d.now.asof.format("%d %b %y")), T::DIM));
            if stale || d.stale {
                out.push(chip("stale", T::ACCENT));
            }
            if busy {
                out.push(chip("refreshing…", T::DIM));
            }
        }
        (Func::Wirp, Some(Blob::Wirp(d))) => {
            if let Some(e) = d.effr {
                let day = d.effr_day.map(|x| x.format("%d %b").to_string()).unwrap_or("?".into());
                out.push(chip(&format!("EFFR {e:.2} ({day})"), T::ACCENT));
            }
            if let Some(s) = d.settle_day {
                out.push(chip(&format!("ZQ close {} · delayed", s.format("%d %b")), T::DIM));
            }
            if let (Some(lo), Some(hi)) = (d.lo, d.hi) {
                out.push(chip(&format!("target {lo:.2}–{hi:.2}"), T::TEXT));
            }
            if stale || d.stale {
                out.push(chip("stale", T::ACCENT));
            }
        }
        (Func::Eqs | Func::Most, Some(Blob::Uni(u))) => {
            if busy && u.total > 0 {
                out.push(chip(&format!("loading {}/{}", u.done, u.total), T::ACCENT));
            } else if r.func == Func::Eqs && u.members > 0 && (u.rows.len() as f64) < u.members as f64 * 0.95 {
                out.push(chip(&format!("{}/{} quoted", u.rows.len(), u.members), T::ACCENT));
            }
            if let Some(a) = u.cached_age {
                out.push(chip(&format!("cached {} ago", age(a)), T::DIM));
            } else if let Some(at) = u.fetched {
                out.push(chip(&format!("Yahoo ~15m delayed · {} ago", age(at.elapsed().as_secs_f64())), T::DIM));
            }
            if stale {
                out.push(chip("stale", T::ACCENT));
            }
            if r.func == Func::Eqs {
                out.push(chip("caps US$", T::DIM));
            }
        }
        _ => out.push(chip(if busy || note == "loading…" { "loading…" } else { "no data" }, T::DIM)),
    }
    out
}

pub fn body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let (blob, note) = r.fund(&app.opt);
    let loading = note == "loading…" || app.opt.busy(&r.fund_key());
    let out = match (r.func, blob) {
        (Func::Gc, Some(Blob::Gc(d))) => gc_body(d, w, h),
        (Func::Wirp, Some(Blob::Wirp(d))) => wirp_body(d, app.opt_today(), w, h),
        (Func::Eqs, Some(Blob::Uni(u))) if !u.rows.is_empty() => eqs_body(&u.rows, &r.eqs, w, h),
        (Func::Most, Some(Blob::Uni(u))) if !u.rows.is_empty() => most_body(&u.rows, &r.most, w, h),
        _ => dimln(match (loading, r.func) {
            (false, _) => "no data",
            (_, Func::Gc) => "loading curve…",
            (_, Func::Wirp) => "loading ZQ futures…",
            (_, Func::Eqs) => "loading constituents…",
            _ => "loading quotes…",
        }),
    };
    out.iter().map(|l| crop(l, w)).collect()
}

// ---------------------------------------------------------------- GC

fn bp(x: Option<f64>) -> String {
    x.map(|v| crate::model::sgn(v, 0)).unwrap_or("–".into())
}

fn gc_body(d: &Gc, w: usize, h: usize) -> Vec<Ln> {
    let curves: [(Option<&M::Curve>, Color, u8, &str); 3] =
        [(d.y1.as_ref(), T::DIM, 1, "1Y ago"), (d.m1.as_ref(), T::MUTED, 2, "1M ago"), (Some(&d.now), T::ACCENT, 3, "today")];
    let strip_h = if h >= 22 { 3 } else { 0 };
    let (left, right, table_h) = (6usize, 9usize, 4usize);
    let ph = (h as i64 - table_h as i64 - strip_h as i64 - 1).max(4) as usize;
    let pw = (w as i64 - (left + right) as i64).max(20) as usize;
    let vals: Vec<f64> = curves.iter().filter_map(|c| c.0).flat_map(|c| c.y.iter().flatten().copied()).collect();
    if vals.is_empty() {
        return dimln("no data");
    }
    let (mut y0, mut y1) = (crate::model::min(&vals), crate::model::max(&vals));
    let pad_ = if y1 > y0 { (y1 - y0) * 0.12 } else { 0.1 };
    (y0, y1) = (y0 - pad_, y1 + pad_);
    let n = M::TENORS.len();
    let xs: Vec<f64> = (0..n).map(|i| 1.0 + i as f64 * (pw as f64 - 3.0) / (n as f64 - 1.0)).collect();
    let yp = |v: f64| (y1 - v) / (y1 - y0) * (ph as f64 * 2.0 - 1.0);
    let mut cv = Lines::new(pw, ph);
    let ticks = crate::chart::nice_ticks(y0, y1, 3);
    for t in &ticks {
        cv.guide(yp(*t).round_ties_even() as i64);
    }
    let mut ends: Vec<(usize, &str, Color)> = vec![];
    for (c, col, prio, lab) in curves {
        let Some(c) = c else { continue };
        let pts: Vec<(f64, f64)> = c.y.iter().enumerate().filter_map(|(i, v)| Some((xs[i], yp((*v)?)))).collect();
        if pts.is_empty() {
            continue;
        }
        cv.polyline(&pts, col, prio);
        let mut r = (pts[pts.len() - 1].1 as i64 / 2).max(0) as usize;
        while ends.iter().any(|e| e.0 == r) && r + 1 < ph {
            if prio < 3 { r += 1 } else { r = r.saturating_sub(1) }
        }
        ends.push((r, lab, col));
    }
    let tick_rows: Vec<(usize, f64)> = ticks.iter().map(|t| ((yp(*t).round_ties_even() as i64 / 2).max(0) as usize, *t)).collect();
    let mut out = vec![];
    for (r, row) in cv.rows().into_iter().enumerate() {
        let mut line = Ln::new();
        match tick_rows.iter().rev().find(|x| x.0 == r) {
            Some((_, t)) => line.push(format!("{t:>5.2} "), fg(T::DIM)),
            None => line.push(" ".repeat(left), Style::new()),
        }
        line.append(row);
        if let Some((_, lab, col)) = ends.iter().rev().find(|e| e.0 == r) {
            line.push(format!(" {lab}"), st(Some(*col), None, *col == T::ACCENT));
        }
        out.push(line);
    }
    // strings centred under each tenor's x
    let at_x = |cells: Vec<(String, Style)>| -> Ln {
        let mut line: Vec<(char, Style)> = vec![(' ', Style::new()); pw];
        for (i, (s, style)) in cells.iter().enumerate() {
            let len = s.chars().count();
            let cx = xs[i].round_ties_even() as i64;
            let pos = (cx - (len / 2) as i64).min(pw as i64 - len as i64).max(0) as usize;
            for (j, ch) in s.chars().enumerate() {
                if pos + j < pw {
                    line[pos + j] = (ch, *style);
                }
            }
        }
        let mut t = Ln::new().s(" ".repeat(left), Style::new());
        for (ch, style) in line {
            t.push(ch.to_string(), style);
        }
        t
    };
    out.push(Ln::new());
    out.push(at_x(M::TENORS.iter().map(|(l, _)| (l.to_string(), st(Some(T::TEXT), None, true))).collect()));
    let mut yl = at_x(d.now.y.iter().map(|v| (v.map(|v| format!("{v:.2}")).unwrap_or("–".into()), fg(T::ACCENT))).collect());
    yl.push(" yield", fg(T::DIM));
    out.push(yl);
    for (rf, lab) in [(d.m1.as_ref(), "Δ1M bp"), (d.y1.as_ref(), "Δ1Y bp")] {
        let cells = M::deltas(&d.now, rf)
            .into_iter()
            .map(|x| {
                let c = match x {
                    Some(v) if v.abs() >= 0.5 => if v > 0.0 { T::UP } else { T::DOWN },
                    _ => T::DIM,
                };
                (bp(x), fg(c))
            })
            .collect();
        let mut l = at_x(cells);
        l.push(format!(" {lab}"), fg(T::DIM));
        out.push(l);
    }
    if strip_h > 0
        && let Some(ss) = M::spread_stats(&d.s2s10)
    {
        out.push(Ln::new());
        let mut t = Ln::new()
            .s(" 2s10s ", st(Some(T::BG), Some(T::ACCENT), true))
            .s(format!(" {}bp ", crate::model::sgn(ss.now, 0)), st(Some(T::ACCENT), None, true));
        if ss.now < 0.0 {
            t.push("inverted ", fg(T::DOWN));
        }
        for (v, lab) in [(ss.m1, "1M"), (ss.y1, "1Y")] {
            if let Some(v) = v {
                t.push(format!("  {lab} "), fg(T::DIM));
                t.push(crate::model::sgn(v, 0), fg(T::MUTED));
            }
        }
        let sw = (w as i64 - t.width() as i64 - 12).max(10) as usize;
        let vals: Vec<f64> = d.s2s10.iter().map(|x| x.1).collect();
        t.push("   ", Style::new());
        t.push(spark(&vals, sw), fg(T::ACCENT));
        t.push(format!(" {}…{}", crate::model::sgn(ss.lo, 0), crate::model::sgn(ss.hi, 0)), fg(T::DIM));
        out.push(t);
    }
    out
}

// ---------------------------------------------------------------- WIRP

fn wirp_body(d: &Wirp, today: NaiveDate, w: usize, h: usize) -> Vec<Ln> {
    let meetings = M::fomc();
    let nxt = meetings.iter().copied().find(|m| *m >= today);
    let mut out = wirp_next(d, nxt, today, w, &meetings);
    out.push(Ln::new());
    out.extend(wirp_path(d, w, (h as i64 - 7).max(3) as usize, &meetings));
    out
}

fn wirp_next(d: &Wirp, meet: Option<NaiveDate>, today: NaiveDate, w: usize, meetings: &[NaiveDate]) -> Vec<Ln> {
    let Some(meet) = meet else { return vec![Ln::new().s(" next FOMC date not in calendar", fg(T::DIM))] };
    let mut out = vec![
        Ln::new()
            .s(" NEXT FOMC ", st(Some(T::BG), Some(T::ACCENT), true))
            .s(format!(" {} ", meet.format("%a %d %b")), st(Some(T::ACCENT), None, true))
            .s(format!(" {}d", (meet - today).num_days()), fg(T::DIM)),
        Ln::new(),
    ];
    let Some(effr) = d.effr else {
        out.push(Ln::new().s("  no EFFR · odds not computed", fg(T::DIM)));
        return out;
    };
    let Some((post, src)) = M::post_meeting_rate(meet, effr, &d.implied, meetings) else {
        out.push(Ln::new().s("  contract for that month missing · odds not computed", fg(T::DIM)));
        return out;
    };
    let mut probs = M::odds(effr, post);
    probs.sort_by_key(|x| x.0);
    let bw = (w as i64 - 30).max(20) as usize;
    let mut bar = Ln::new().s(" ", Style::new());
    let mut used = 0usize;
    for (i, (bpv, p)) in probs.iter().enumerate() {
        let cells = if i == probs.len() - 1 { bw.saturating_sub(used) } else { (p * bw as f64).round_ties_even() as usize };
        used += cells;
        let lab = if *bpv == 0 { "hold".to_string() } else { format!("{} {}", if *bpv < 0 { "cut" } else { "hike" }, bpv.abs()) };
        let text = format!(" {lab} {:.0}% ", p * 100.0);
        let (col, fill) = match bpv.signum() {
            0 => (T::MUTED, T::RAISED),
            -1 => (T::DOWN, T::DOWN_FILL),
            _ => (T::UP, T::UP_FILL),
        };
        let seg = if cells >= text.chars().count() { center(&text, cells) } else { " ".repeat(cells) };
        bar.push(seg, st(Some(col), Some(fill), true));
    }
    out.push(bar);
    out.push(Ln::new());
    let mv = (post - effr) * 100.0;
    out.push(
        Ln::new()
            .s(" implied after ", fg(T::DIM))
            .s(format!("{post:.3}%"), st(Some(T::ACCENT), None, true))
            .s(format!("  {}bp", crate::model::sgn(mv, 1)), fg(if post > effr { T::UP } else if post < effr { T::DOWN } else { T::MUTED }))
            .s(format!(" vs EFFR {effr:.2}"), fg(T::DIM))
            .s(format!("   from {src}"), fg(T::DIM)),
    );
    out
}

/// Implied monthly average rate per contract month, as bp from today's EFFR.
fn wirp_path(d: &Wirp, w: usize, rows: usize, meetings: &[NaiveDate]) -> Vec<Ln> {
    let mut out = vec![Ln::new().s(" IMPLIED PATH ", st(Some(T::TEXT), Some(T::RAISED), true)).s("  bp vs EFFR", fg(T::DIM))];
    let Some(effr) = d.effr else {
        out.push(Ln::new().s("  no EFFR", fg(T::DIM)));
        return out;
    };
    let keys: Vec<M::Ym> = d.implied.keys().copied().take(rows).collect();
    let moves: Vec<f64> = keys.iter().map(|k| (d.implied[k] - effr) * 100.0).collect();
    let span = moves.iter().map(|x| x.abs()).fold(25.0, f64::max);
    let lab_w: usize = 18;
    let total = (w as i64 - lab_w as i64 - 22).clamp(12, 80) as usize;
    let (neg, pos) = (moves.iter().any(|x| *x < -0.5), moves.iter().any(|x| *x > 0.5));
    // one-sided when every month moves the same way; centred only when the path crosses EFFR
    let left = if neg && pos { total / 2 } else if neg { total } else { 0 };
    let right = total - left;
    let (down, up) = (T::lerp(T::DOWN, T::BG, 0.4), T::lerp(T::UP, T::BG, 0.4));
    for (k, x) in keys.iter().zip(&moves) {
        let mon = NaiveDate::from_ymd_opt(k.0, k.1, 1).unwrap().format("%b").to_string();
        let mut line = Ln::new().s(format!(" {mon} {:02}", k.0.rem_euclid(100)), st(Some(T::TEXT), None, true));
        match M::meeting_in(k.0, k.1, meetings) {
            Some(m) => line.push(format!(" ◆ FOMC {:>2}", m.day()), fg(T::ACCENT)),
            None => line.push(" ".repeat(11), Style::new()),
        }
        line.push(" ".repeat(lab_w.saturating_sub(line.width())), Style::new());
        if left > 0 {
            line.push(if *x < 0.0 { rbar(-x / span, left) } else { " ".repeat(left) }, fg(down));
        }
        line.push("│", fg(T::GRID));
        if right > 0 {
            line.push(if *x > 0.0 { hbar(x / span, right) } else { " ".repeat(right) }, fg(up));
        }
        let c = if *x < -0.5 { T::DOWN } else if *x > 0.5 { T::UP } else { T::MUTED };
        line.push(format!(" {:>5}", crate::model::sgn(*x, 1)), st(Some(c), None, true));
        line.push(format!("  {:.3}%", d.implied[k]), fg(T::MUTED));
        out.push(line);
    }
    out
}

// ---------------------------------------------------------------- EQS

fn eqs_body(all: &[Row], s: &EqsState, w: usize, h: usize) -> Vec<Ln> {
    let mut out = vec![eqs_tiles(all, s, w)];
    let rows = eqs_rows(all, s);
    let cursor = s.cursor.min(rows.len().saturating_sub(1));
    out.push(eqs_filters(s, rows.len(), w));
    let cols = eqs_layout(w);
    out.push(eqs_header(&cols, s));
    let body_h = (h as i64 - 3).max(1) as usize;
    let mut top = s.top.get();
    if cursor < top {
        top = cursor;
    } else if cursor >= top + body_h {
        top = cursor + 1 - body_h;
    }
    top = top.min(rows.len().saturating_sub(body_h));
    s.top.set(top);
    let cap_hi = rows.iter().filter_map(|r| r.cap).fold(0.0, f64::max);
    let cap_hi = if cap_hi > 0.0 { cap_hi } else { 1.0 };
    let tmax = rows.iter().map(|r| r.turnover).fold(0.0, f64::max);
    let tmax = if tmax > 0.0 { tmax } else { 1.0 };
    for (i, r) in rows.iter().enumerate().skip(top).take(body_h) {
        out.push(eqs_row(r, &cols, i == cursor, cap_hi, tmax).tag(Hit::Step(i as i32 - cursor as i32)));
    }
    if rows.is_empty() {
        out.push(Ln::new().s("  nothing matches · 0 resets filters", fg(T::DIM)));
    }
    out
}

/// Sector heat tiles: average move per sector; the sector filter is the amber tile.
fn eqs_tiles(all: &[Row], s: &EqsState, w: usize) -> Ln {
    let uni = UNIVERSES[s.f[0]];
    let mut by: Vec<(String, f64, usize)> = vec![];
    for r in all.iter().filter(|r| uni == "ALL" || r.asx == (uni == "ASX")) {
        match by.iter_mut().find(|x| x.0 == r.sector) {
            Some(x) => {
                x.1 += r.chg;
                x.2 += 1;
            }
            None => by.push((r.sector.clone(), r.chg, 1)),
        }
    }
    let mut avg: Vec<(f64, String)> = by.into_iter().map(|(s, t, n)| (t / n as f64, s)).collect();
    avg.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    let sel = sector_opt(s.f[1]);
    let mut t = Ln::new();
    for (a, sec) in avg {
        let label = format!(" {sec} {} ", crate::model::sgn(a, 1));
        if t.width() + label.chars().count() + 1 > w {
            break;
        }
        if sec == sel {
            t.push(label, st(Some(T::BG), Some(T::ACCENT), true));
        } else {
            let bg = heat_bg(a, 2.0);
            t.push(format!(" {sec} "), st(Some(T::TEXT), Some(bg), false));
            t.push(format!("{} ", crate::model::sgn(a, 1)), st(Some(if a >= 0.0 { T::UP } else { T::DOWN }), Some(bg), true));
        }
        t.push(" ", Style::new());
    }
    t
}

fn eqs_filters(s: &EqsState, n: usize, w: usize) -> Ln {
    let vals = [
        UNIVERSES[s.f[0]].to_string(),
        sector_opt(s.f[1]).to_string(),
        format!("P/E {}", PE_OPTS[s.f[2]].0),
        format!("cap {}", CAP_OPTS[s.f[3]].0),
        format!("move {}", MOVE_OPTS[s.f[4]].0),
    ];
    let mut t = Ln::new();
    for (i, v) in vals.iter().enumerate() {
        let on = s.f[i] != 0;
        let k = key(char::from(b'1' + i as u8));
        t.push_hit(format!(" {}", i + 1), fg(T::DIM), k);
        t.push_hit(format!(" {v} "), st(Some(if on { T::ACCENT } else { T::MUTED }), on.then_some(T::RAISED), on), k);
    }
    let right = format!("{n} match ");
    t.push(" ".repeat((w as i64 - t.width() as i64 - right.chars().count() as i64).max(1) as usize), Style::new());
    t.push(right, st(Some(T::TEXT), None, true));
    t
}

/// (column, width); name absorbs the slack, optional columns drop when narrow.
fn eqs_layout(w: usize) -> Vec<(&'static str, usize)> {
    let mut cols = vec![
        ("code", 8),
        ("name", 0),
        ("sector", 7),
        ("px", 11),
        ("chg", 7),
        ("chgbar", 11),
        ("cap", 15),
        ("pe", 6),
        ("turnover", 14),
        ("r52", 12),
    ];
    for drop in ["turnover", "sector", "r52", "chgbar"] {
        if cols.iter().map(|c| c.1).sum::<usize>() + 12 <= w {
            break;
        }
        cols.retain(|c| c.0 != drop);
    }
    let mut spare = w as i64 - 1 - cols.iter().map(|c| c.1 as i64).sum::<i64>();
    let name_w = spare.clamp(6, 30);
    spare -= name_w;
    for c in cols.iter_mut() {
        if c.0 == "name" {
            c.1 = name_w as usize;
        }
    }
    // wide screens: longer bars, not empty space
    for _ in 0..12 {
        for name in ["chgbar", "cap", "r52", "turnover"] {
            if spare >= 2
                && let Some(c) = cols.iter_mut().find(|c| c.0 == name)
            {
                c.1 += 2;
                spare -= 2;
            }
        }
    }
    cols
}

fn eqs_header(cols: &[(&str, usize)], s: &EqsState) -> Ln {
    let key = SORTS[s.sort_i].0;
    let mut t = Ln::new();
    for &(c, wd) in cols {
        let name = match c {
            "code" => "TICKER",
            "sector" => "SECTOR",
            "px" => "PRICE",
            "chg" => "CHG",
            "cap" => "MKT CAP",
            "pe" => "P/E",
            "turnover" => "$VOL",
            "r52" => "52W RANGE",
            _ => "",
        };
        let lab = format!("{name}{}", if c == key { if s.desc { " ▼" } else { " ▲" } } else { "" });
        let cell = if matches!(c, "px" | "chg" | "pe") { rpad(&lab, wd - 1) + " " } else { format!(" {}", pad(&lab, wd - 1)) };
        if c == key {
            t.push_hit(pad(&cell, wd), st(Some(T::ACCENT), None, true), crate::mouse::key('-'));
        } else {
            t.push(pad(&cell, wd), st(Some(T::DIM), None, false));
        }
    }
    t
}

fn eqs_row(r: &Row, cols: &[(&str, usize)], sel: bool, cap_hi: f64, tmax: f64) -> Ln {
    let bg = sel.then_some(T::SELECT_BG);
    let mut t = Ln::new();
    for &(c, wd) in cols {
        match c {
            "code" => t.push(pad(&format!(" {}", r.code), wd), st(Some(if sel { T::ACCENT } else { T::TEXT }), bg, true)),
            "name" => t.push(pad(&format!(" {}", crate::ui::fit(&r.name, wd.saturating_sub(2))), wd), st(Some(T::MUTED), bg, false)),
            "sector" => t.push(pad(&format!(" {}", r.sector), wd), st(Some(T::DIM), bg, false)),
            "px" => t.push(rpad(&price(r, true), wd - 1) + " ", st(Some(T::TEXT), bg, false)),
            "chg" => {
                let x = r.chg;
                let b = if sel { bg } else { Some(heat_bg(x, 4.0)) };
                t.push(rpad(&format!("{}%", crate::model::sgn(x, 2)), wd - 1) + " ", st(Some(if x >= 0.0 { T::UP } else { T::DOWN }), b, true));
            }
            "chgbar" => {
                // diverging bar, ±5% full scale
                let half = (wd - 1) / 2;
                let x = r.chg;
                t.push(if x < 0.0 { rbar(-x / 5.0, half) } else { " ".repeat(half) }, st(Some(T::DOWN), bg, false));
                t.push("│", st(Some(T::GRID), bg, false));
                t.push(if x > 0.0 { hbar(x / 5.0, half) } else { " ".repeat(half) }, st(Some(T::UP), bg, false));
                t.push(" ".repeat(wd - 2 * half - 1), st(None, bg, false));
            }
            "cap" => {
                // sqrt-scaled bar so megacaps don't flatten everything else
                let bw = wd - 8;
                match r.cap {
                    Some(v) => {
                        t.push(format!(" {}", hbar((v / cap_hi).sqrt(), bw - 1)), st(Some(if sel { T::MUTED } else { T::VOL }), bg, false));
                        t.push(format!("{:>6}  ", compact(v)), st(Some(T::TEXT), bg, false));
                    }
                    None => {
                        t.push(" ".repeat(bw), st(None, bg, false));
                        t.push("     –  ", st(Some(T::DIM), bg, false));
                    }
                }
            }
            "pe" => {
                let s = match r.pe {
                    Some(pe) if pe != 0.0 && pe < 1000.0 => format!("{pe:.1}"),
                    _ => "–".into(),
                };
                let c = if r.pe.is_some_and(|p| p != 0.0) { T::TEXT } else { T::DIM };
                t.push(rpad(&s, wd - 1) + " ", st(Some(c), bg, false));
            }
            "turnover" => {
                let bw = wd - 7;
                t.push(format!(" {}", hbar((r.turnover / tmax).sqrt(), bw - 1)), st(Some(if sel { T::MUTED } else { T::VOL }), bg, false));
                t.push(format!("{:>6} ", compact(r.turnover)), st(Some(T::MUTED), bg, false));
            }
            "r52" => {
                // 52-week range with today's spot as a dot
                let bw = wd - 2;
                match r.r52 {
                    None => t.push(format!(" {} ", "·".repeat(bw)), st(Some(T::DIM), bg, false)),
                    Some(f) => {
                        let p = ((f * (bw as f64 - 1.0)).round_ties_even() as i64).clamp(0, bw as i64 - 1) as usize;
                        t.push(format!(" {}", "─".repeat(p)), st(Some(T::GRID), bg, false));
                        t.push("●", st(Some(T::ACCENT), bg, false));
                        t.push(format!("{} ", "─".repeat(bw - 1 - p)), st(Some(T::GRID), bg, false));
                    }
                }
            }
            _ => {}
        }
    }
    t
}

// ---------------------------------------------------------------- MOST

const PANES: [&str; 3] = ["ACTIVE", "GAINERS", "LOSERS"];

fn most_body(all: &[Row], s: &MostState, w: usize, h: usize) -> Vec<Ln> {
    let lists = most_lists(all, s.asx);
    let mut tabs = Ln::new();
    for (i, lab) in ["S&P 500", "ASX 200"].iter().enumerate() {
        let on = (i == 1) == s.asx;
        if on {
            tabs.push(format!(" {lab} "), st(Some(T::BG), Some(T::ACCENT), true));
        } else {
            tabs.push_hit(format!(" {lab} "), fg(T::MUTED), key('['));
        }
        tabs.push(" ", Style::new());
    }
    let mut out = vec![tabs, Ln::new()];
    let gap = 2;
    let pw = w.saturating_sub(2 * gap) / 3;
    let n = (h as i64 - 4).max(1) as usize;
    let panes: Vec<Vec<Ln>> = (0..3).map(|i| most_pane(i, &lists[i], s, pw, n)).collect();
    for r in 0..=n {
        let mut line = Ln::new();
        for (i, p) in panes.iter().enumerate() {
            match p.get(r) {
                Some(l) => {
                    let wl = l.width();
                    line.append(l.clone());
                    line.push(" ".repeat(pw.saturating_sub(wl)), Style::new());
                }
                None => line.push(" ".repeat(pw), Style::new()),
            }
            if i < 2 {
                line.push(" ".repeat(gap), Style::new());
            }
        }
        out.push(line);
    }
    out
}

fn most_pane(i: usize, rows: &[&Row], s: &MostState, pw: usize, n: usize) -> Vec<Ln> {
    let focused = i == s.pane;
    let mut head = Ln::new().s(
        format!(" {} ", PANES[i]),
        if focused { st(Some(T::BG), Some(T::ACCENT), true) } else { st(Some(T::TEXT), Some(T::RAISED), true) },
    );
    head.push(format!(" {}", rows.len()), fg(T::DIM));
    let mut out = vec![head];
    let (code_w, px_w, chg_w) = (7usize, 10usize, 8usize);
    let val_w = if i == 0 { 7 } else { 0 };
    let name_w = if pw >= 52 { (pw as i64 - (code_w + px_w + chg_w + val_w) as i64 - 12).clamp(0, 22) as usize } else { 0 };
    let bar_w = (pw as i64 - (code_w + name_w + px_w + chg_w + val_w) as i64 - 1).max(4) as usize;
    let scale = rows.first().map(|t| if i == 0 { t.turnover } else { t.chg.abs() }).unwrap_or(1.0);
    for (k, r) in rows.iter().take(n).enumerate() {
        let sel = focused && k == s.cursor;
        let bg = sel.then_some(T::SELECT_BG);
        // the focused list: click = move there (again = load); a neighbour list: click = h / l
        let hit = if focused {
            Hit::Step(k as i32 - s.cursor as i32)
        } else {
            key(if i == (s.pane + 1) % 3 { 'l' } else { 'h' })
        };
        let mut t = Ln::new().tag(hit).s(pad(&format!(" {}", r.code), code_w), st(Some(if sel { T::ACCENT } else { T::TEXT }), bg, true));
        if name_w > 0 {
            t.push(pad(&crate::ui::fit(&r.name, name_w - 1), name_w), st(Some(T::MUTED), bg, false));
        }
        t.push(rpad(&price(r, false), px_w - 1) + " ", st(Some(T::TEXT), bg, false));
        let x = r.chg;
        t.push(rpad(&format!("{}%", crate::model::sgn(x, 2)), chg_w - 1) + " ", st(Some(if x >= 0.0 { T::UP } else { T::DOWN }), bg.or(Some(heat_bg(x, 5.0))), true));
        if i == 0 {
            // sqrt: the leader doesn't flatten the rest
            let frac = if scale > 0.0 { (r.turnover / scale).sqrt() } else { 0.0 };
            t.push(format!(" {}", hbar(frac, bar_w - 1)), st(Some(if sel { T::MUTED } else { T::VOL }), bg, false));
            t.push(rpad(&compact(r.turnover), val_w - 1) + " ", st(Some(T::MUTED), bg, false));
        } else {
            let frac = if scale > 0.0 { x.abs() / scale } else { 0.0 };
            t.push(format!(" {}", hbar(frac, bar_w - 1)), st(Some(if x >= 0.0 { T::UP } else { T::DOWN }), bg, false));
        }
        out.push(crop(&t, pw));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_match_python() {
        // market.py hbar/rbar
        assert_eq!(hbar(0.5, 4), "██  ");
        assert_eq!(hbar(0.3, 4), "█▎  ");
        assert_eq!(hbar(0.37, 5), "█▉   ");
        assert_eq!(rbar(0.25, 4), "   █");
        assert_eq!(rbar(0.3, 4), "   █");
        assert_eq!(compact(1.234e12), "1.2T");
        assert_eq!(compact(345e9), "345B");
        assert_eq!(compact(999.0), "999");
    }

    #[test]
    fn eqs_layout_fits_every_width() {
        for w in [70, 86, 116, 196] {
            let cols = eqs_layout(w);
            assert!(cols.iter().map(|c| c.1).sum::<usize>() <= w, "{w}");
        }
    }
}
