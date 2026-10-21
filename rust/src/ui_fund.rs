//! HIVG, DES, FA, EE and ANR bodies: a port of desk/research_fund.py. Each screen builds styled
//! lines (bars, ranges, arrows, half-block charts); ui_opt.rs blits them with scrolling.
use crate::analytics as A;
use crate::app::App;
use crate::chart::nice_ticks;
use crate::fund::{Anr, Blob, Daily, Des, Ee, Est, Fa, Hivg};
use crate::model::{fmt_big, num};
use crate::research::{Func, Research};
use crate::theme::{self as T, fg, fg_bg};
use crate::ui::{Ln, wrap};
use chrono::{Datelike, NaiveDate};
use ratatui::style::{Color, Modifier, Style};
use std::collections::{BTreeMap, HashMap};

const GOOD: Color = T::UP;
const BAD: Color = T::DOWN;
const GUIDE: Color = Color::Rgb(0x1a, 0x1f, 0x28);

fn st(f: Option<Color>, b: Option<Color>, bold: bool) -> Style {
    let mut s = Style::new();
    if let Some(c) = f {
        s = s.fg(c);
    }
    if let Some(c) = b {
        s = s.bg(c);
    }
    if bold { s.add_modifier(Modifier::BOLD) } else { s }
}
fn clen(s: &str) -> usize {
    s.chars().count()
}
fn take(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
fn center(s: &str, w: usize) -> String {
    let n = clen(s);
    if n >= w {
        return s.to_string();
    }
    let marg = w - n;
    let left = marg / 2 + (marg & w & 1);
    format!("{}{}{}", " ".repeat(left), s, " ".repeat(marg - left))
}
fn blank() -> Ln {
    Ln::new()
}

/// Crop a line to w cells and pad it out to exactly w.
pub fn fit_ln(ln: &Ln, w: usize) -> Ln {
    let mut out = Ln::new();
    let mut used = 0;
    for (t, s) in &ln.0 {
        if used >= w {
            break;
        }
        let n = clen(t);
        if used + n <= w {
            out.push(t.clone(), *s);
            used += n;
        } else {
            out.push(take(t, w - used), *s);
            used = w;
        }
    }
    if used < w {
        out.push(" ".repeat(w - used), Style::new());
    }
    out.1 = ln.1.clone();
    out.clip_hits(w);
    out
}

pub fn big(x: Option<f64>, money: bool) -> String {
    match x {
        None => "–".into(),
        Some(v) => format!("{}{}{}", if v < 0.0 { "-" } else { "" }, if money { "$" } else { "" }, fmt_big(v.abs())),
    }
}
pub fn pctf(x: Option<f64>, digits: usize, sign: bool) -> String {
    match x {
        None => "–".into(),
        Some(v) if sign => format!("{}%", crate::model::sgn(v * 100.0, digits)),
        Some(v) => format!("{:.*}%", digits, v * 100.0),
    }
}
fn arrow(x: Option<f64>) -> (&'static str, Color) {
    match x {
        None => (" ", T::DIM),
        Some(v) if v > 0.0 => ("▲", GOOD),
        Some(v) if v < 0.0 => ("▼", BAD),
        _ => ("▸", T::MUTED),
    }
}

/// Left-anchored thin bar (3/4-height cells, so bars on adjacent rows stay apart) on a track.
fn hbar(frac: f64, width: usize, colour: Color, track: Option<Color>) -> Ln {
    let frac = frac.clamp(0.0, 1.0);
    let mut n = (frac * width as f64).round() as usize;
    if frac > 0.0 && n == 0 {
        n = 1;
    }
    let n = n.min(width);
    Ln::new().s("▆".repeat(n), st(Some(colour), track, false)).s(" ".repeat(width - n), st(None, track, false))
}

/// A track from lo to hi with glyph markers (value, glyph, colour); later marks win.
fn range_bar(lo: f64, hi: f64, marks: &[(Option<f64>, &str, Color)], width: usize, track: Option<Color>) -> Ln {
    let mut cells: Vec<(String, Option<Color>)> = vec![(" ".into(), None); width];
    for (v, g, col) in marks {
        let Some(v) = v else { continue };
        if hi <= lo || width == 0 {
            continue;
        }
        let i = ((v - lo) / (hi - lo) * (width - 1) as f64).round().clamp(0.0, (width - 1) as f64) as usize;
        cells[i] = (g.to_string(), Some(*col));
    }
    let mut ln = Ln::new();
    for (g, c) in cells {
        ln.push(g, st(c, track, false));
    }
    ln
}

/// One block per value, scaled within the row; negatives in red.
fn spark_bars(vals: &[Option<f64>], colour: Color) -> Ln {
    const B: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let mx = vals.iter().flatten().map(|v| v.abs()).fold(0.0, f64::max);
    let mut ln = Ln::new();
    for v in vals {
        match v {
            Some(v) if mx > 0.0 => {
                let k = ((v.abs() / mx * 8.0).round() as usize).clamp(1, 8);
                ln.push(B[k], fg(if *v >= 0.0 { colour } else { BAD }));
            }
            _ => ln.push(" ", Style::new()),
        }
    }
    ln
}

fn section(title: &str, w: usize, right: &str) -> Ln {
    let rule = (w as i64 - clen(title) as i64 - 3 - clen(right) as i64 - i64::from(!right.is_empty())).max(0) as usize;
    let mut ln = Ln::new().s(format!(" {title} "), st(Some(T::MUTED), None, true)).s("─".repeat(rule), fg(GUIDE));
    if !right.is_empty() {
        ln.push(format!(" {right}"), fg(T::DIM));
    }
    ln
}

/// Columns of lines side by side, each cropped/padded to its width.
fn hjoin(blocks: &[Vec<Ln>], widths: &[usize], gap: usize) -> Vec<Ln> {
    let n = blocks.iter().map(|b| b.len()).max().unwrap_or(0);
    (0..n)
        .map(|i| {
            let mut ln = Ln::new();
            for (j, (b, cw)) in blocks.iter().zip(widths).enumerate() {
                let cell = b.get(i).cloned().unwrap_or_default();
                ln.append(fit_ln(&cell, *cw));
                if j < blocks.len() - 1 {
                    ln.push(" ".repeat(gap), Style::new());
                }
            }
            ln
        })
        .collect()
}

fn month_labels(dates: &[NaiveDate]) -> Vec<(usize, String)> {
    let mut out = vec![];
    let mut last = None;
    for (i, d) in dates.iter().enumerate() {
        if Some(d.month()) != last && d.day() <= 7 {
            out.push((i, d.format("%b").to_string()));
            last = Some(d.month());
        }
    }
    out
}

/// Several lines on one chart at half-cell vertical resolution. Markers draw ● at each point
/// instead of a line (sparse data such as a few recorded days).
pub fn line_chart(
    width: usize,
    height: usize,
    series: &[(&[Option<f64>], Color, bool)],
    y_fmt: &dyn Fn(f64) -> String,
    x_labels: &[(usize, String)],
    n_points: usize,
) -> Vec<Ln> {
    let axis_w = 9;
    let pw = width.saturating_sub(axis_w).max(10);
    let ph = height.saturating_sub(1).max(3);
    let n = if n_points > 0 { n_points } else { series.iter().map(|s| s.0.len()).max().unwrap_or(0) };
    let vals: Vec<f64> = series.iter().flat_map(|s| s.0.iter().flatten().copied()).collect();
    if n < 1 || vals.is_empty() {
        return vec![Ln::new().s("  no data", fg(T::DIM))];
    }
    let (mut lo, mut hi) = (crate::model::min(&vals), crate::model::max(&vals));
    let mut pad = (hi - lo) * 0.08;
    if pad == 0.0 {
        pad = hi.abs() * 0.05;
    }
    if pad == 0.0 {
        pad = 1.0;
    }
    lo -= pad;
    hi += pad;
    let py = ph * 2;
    let col_of = |i: usize| if n <= 1 { 0 } else { ((i * (pw - 1)) as f64 / (n - 1) as f64).round() as usize };
    let pix = |v: f64| (py as i64 - 1 - ((v - lo) / (hi - lo) * (py - 1) as f64).round() as i64).clamp(0, py as i64 - 1) as usize;
    let mut buf: HashMap<(usize, usize), Color> = HashMap::new();
    let mut marks: HashMap<(usize, usize), Color> = HashMap::new();
    for (values, colour, markers) in series {
        let mut prev: Option<(usize, usize)> = None;
        let mut cols: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, v) in values.iter().enumerate() {
            let Some(v) = v else {
                prev = None;
                continue;
            };
            let (c, p) = (col_of(i), pix(*v));
            if *markers {
                marks.insert((c, p / 2), *colour);
                continue;
            }
            cols.entry(c).or_default().push(p);
            if let Some((pc, pp)) = prev {
                for cc in pc + 1..c {
                    let t = (cc - pc) as f64 / (c - pc) as f64;
                    cols.entry(cc).or_default().push((pp as f64 + (p as f64 - pp as f64) * t).round() as usize);
                }
            }
            prev = Some((c, p));
        }
        for (c, ps) in &cols {
            let (mut lo_p, mut hi_p) = (*ps.iter().min().unwrap(), *ps.iter().max().unwrap());
            if let Some(nx) = cols.get(&(c + 1)) {
                lo_p = lo_p.min(*nx.iter().max().unwrap());
                hi_p = hi_p.max(*nx.iter().min().unwrap());
            }
            for p in lo_p..=hi_p {
                buf.insert((*c, p), *colour);
            }
        }
    }
    let mut tick_rows: HashMap<usize, f64> = HashMap::new();
    for t in nice_ticks(lo, hi, (ph / 3).max(2)) {
        tick_rows.insert(pix(t) / 2, t);
    }
    let mut out = vec![];
    for r in 0..ph {
        let mut ln = Ln::new();
        for c in 0..pw {
            if let Some(col) = marks.get(&(c, r)) {
                ln.push("●", fg(*col));
                continue;
            }
            let (a, b) = (buf.get(&(c, 2 * r)), buf.get(&(c, 2 * r + 1)));
            match (a, b) {
                (Some(a), Some(b)) if a == b => ln.push(" ", Style::new().bg(*a)),
                (Some(a), Some(b)) => ln.push("▀", fg_bg(*a, *b)),
                (Some(a), None) => ln.push("▀", fg(*a)),
                (None, Some(b)) => ln.push("▄", fg(*b)),
                (None, None) if tick_rows.contains_key(&r) && c % 4 == 0 => ln.push("·", fg(T::GRID)),
                _ => ln.push(" ", Style::new()),
            }
        }
        if let Some(t) = tick_rows.get(&r) {
            ln.push("┤ ", fg(T::GRID));
            ln.push(format!("{:>w$}", y_fmt(*t), w = axis_w - 2), fg(T::MUTED));
        } else {
            ln.push("│", fg(T::GRID));
        }
        out.push(ln);
    }
    let mut axis = vec![' '; pw];
    for (i, lab) in x_labels {
        let l = clen(lab);
        if l > pw {
            continue;
        }
        let pos = (col_of(*i) as i64 - l as i64 / 2).max(0).min((pw - l) as i64) as usize;
        let (a, b) = (pos.saturating_sub(1), (pos + l + 1).min(pw));
        if axis[a..b].iter().all(|c| *c == ' ') {
            for (j, ch) in lab.chars().enumerate() {
                axis[pos + j] = ch;
            }
        }
    }
    out.push(Ln::new().s(axis.iter().collect::<String>(), fg(T::MUTED)).s(format!("└{}", "─".repeat(axis_w - 1)), fg(T::GRID)));
    out
}

/// Vertical bars: (label, value, marker, colour). Bars grow from zero with eighth-block tops; the
/// marker (e.g. the estimate) is a bright tick. Two rows below: value, label.
fn vbars(groups: &[(String, Option<f64>, Option<f64>, Color)], width: usize, height: usize, f: &dyn Fn(f64) -> String) -> Vec<Ln> {
    const P: [&str; 8] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇"];
    let n = groups.len();
    let ph = height.saturating_sub(2).max(2);
    if n == 0 {
        return vec![Ln::new().s("  no data", fg(T::DIM))];
    }
    let vals: Vec<f64> = groups.iter().flat_map(|g| [g.1, g.2]).flatten().collect();
    let lo = vals.iter().copied().fold(0.0, f64::min);
    let mut hi = vals.iter().copied().fold(0.0, f64::max);
    if hi == lo {
        hi = lo + 1.0;
    }
    let slot = (width / n).max(2);
    let bw = if slot > 4 { (slot - 2).min((slot / 2).max(10)).max(1) } else { (slot - 1).max(1) };
    let total = (ph * 8) as f64;
    let y = |v: f64| (v - lo) / (hi - lo) * total;
    let base = (y(0.0) / 8.0).round() * 8.0;
    let shift = base - y(0.0);
    type Cell = (&'static str, Option<Color>, Option<Color>);
    let mut grid: Vec<Vec<Cell>> = vec![vec![(" ", None, None); slot * n]; ph];
    for (gi, (_, v, m, col)) in groups.iter().enumerate() {
        let x0 = gi * slot + (slot - bw) / 2;
        if let Some(v) = v {
            let yv = y(*v) + shift;
            for (r, row) in grid.iter_mut().enumerate() {
                let cb = ((ph - 1 - r) * 8) as f64;
                let cell: Option<Cell> = if *v >= 0.0 && cb >= base {
                    let mut fill = (yv - cb).round().clamp(0.0, 8.0) as usize;
                    if *v > 0.0 && cb == base {
                        fill = fill.max(1);
                    }
                    if fill == 8 {
                        Some((" ", None, Some(*col)))
                    } else if fill > 0 {
                        Some((P[fill], Some(*col), None))
                    } else {
                        None
                    }
                } else if *v < 0.0 && cb < base && cb + 8.0 > ((yv / 8.0).round() * 8.0).min(base - 8.0) {
                    Some((" ", None, Some(*col)))
                } else {
                    None
                };
                if let Some(c) = cell {
                    for x in x0..x0 + bw {
                        row[x] = c;
                    }
                }
            }
        }
        if let Some(m) = m {
            let r = (ph as i64 - 1 - ((total - 1.0).min(y(*m) + shift) / 8.0).floor() as i64).clamp(0, ph as i64 - 1) as usize;
            for x in x0..x0 + bw {
                let (ch, _, bgc) = grid[r][x];
                if ch != " " && ch != "━" {
                    // partial bar top: keep it visible, marker just above
                    if r > 0 {
                        grid[r - 1][x] = ("━", Some(T::TEXT), None);
                    } else {
                        grid[r][x] = ("━", Some(T::TEXT), None);
                    }
                } else {
                    grid[r][x] = ("━", Some(T::TEXT), bgc);
                }
            }
        }
    }
    let mut out: Vec<Ln> = grid
        .into_iter()
        .map(|row| {
            let mut ln = Ln::new();
            for (ch, f_, b) in row {
                ln.push(ch, st(f_, b, false));
            }
            ln
        })
        .collect();
    let (mut vrow, mut lrow) = (Ln::new(), Ln::new());
    for (lab, v, _, _) in groups {
        let vs = v.map(f).unwrap_or_default();
        vrow.push(center(&take(&vs, slot - 1), slot), fg(T::TEXT));
        lrow.push(center(&take(lab, slot - 1), slot), fg(T::DIM));
    }
    out.push(vrow);
    out.push(lrow);
    out
}

fn chip(label: &str, value: &str, colour: Color) -> Ln {
    Ln::new().s(format!(" {label} "), fg_bg(T::DIM, T::RAISED)).s(format!("{value} "), st(Some(colour), Some(T::RAISED), true))
}

// ---------------------------------------------------------------- chips and hints

pub fn chips(app: &App, r: &Research) -> Vec<Ln> {
    let (blob, _) = r.fund(&app.opt);
    let sec = &app.all[r.sec];
    let mut items = vec![];
    if r.func == Func::Fa {
        for (i, name) in ["INCOME", "BALANCE SHEET", "CASH FLOW"].iter().enumerate() {
            let s = if i == r.fa_stmt { st(Some(T::BG), Some(T::ACCENT), true) } else { fg_bg(T::DIM, T::RAISED) };
            items.push(Ln::new().s(format!(" {name} "), s));
        }
        items.push(chip("", if r.fa_quarterly { "QUARTERLY" } else { "ANNUAL" }, T::MUTED));
        return items;
    }
    match blob {
        Some(Blob::Hivg(h)) => {
            let c = calc(h);
            let rv20 = c.rv20.last().copied().flatten();
            let rv60 = c.rv60.last().copied().flatten();
            items.push(chip("RV20", &pctf(rv20, 0, false), T::TEXT));
            items.push(chip("RV60", &pctf(rv60, 0, false), T::TEXT));
            if let Some(iv) = c.iv {
                items.push(chip("IV30", &pctf(Some(iv), 0, false), T::ACCENT));
                if let Some(rv) = rv20 {
                    let sp = iv - rv;
                    crate::explain::set_worked("IV−RV", || crate::explain::iv_rv_line(iv * 100.0, rv * 100.0, &crate::model::sgn(sp * 100.0, 0)));
                    items.push(chip("IV−RV", &crate::model::sgn(sp * 100.0, 0), if sp > 0.0 { GOOD } else { BAD }));
                }
            }
            if let Some(p) = c.rv_pct {
                items.push(chip("RV20 pctl 1y", &format!("{:.0}", p * 100.0), T::TEXT));
            }
            items.push(chip("IV hist", &format!("{}d", h.iv_hist.len()), T::MUTED));
        }
        Some(Blob::Des(d)) => {
            let sector = if d.text("sector").is_empty() { "–" } else { d.text("sector") };
            let ind = if d.text("industry").is_empty() { "–" } else { d.text("industry") };
            items.push(chip("", sector, T::TEXT));
            items.push(chip("", ind, T::MUTED));
            if let Some(m) = d.get("marketCap") {
                items.push(chip("MKT CAP", &big(Some(m), true), T::ACCENT));
            }
            if let Some(e) = d.get("fullTimeEmployees") {
                items.push(chip("STAFF", &big(Some(e), false), T::TEXT));
            }
        }
        Some(Blob::Ee(e)) => {
            let today = chrono::Local::now().date_naive();
            if let Some(n) = e.next {
                let lab = n.format("%d %b").to_string().trim_start_matches('0').to_string();
                items.push(chip("EARNINGS", &format!("{lab} · {}d", (n - today).num_days()), T::ACCENT));
            }
            if let Some(e0) = e.eps.iter().find(|x| x.period == "0q")
                && let Some(a) = e0.avg
            {
                items.push(chip("EPS est", &format!("{a:.2}"), T::TEXT));
                if let Some(g) = e0.growth {
                    items.push(chip("y/y", &pctf(Some(g), 0, true), if g > 0.0 { GOOD } else { BAD }));
                }
            }
            let n = e.reported.len();
            let beats: Vec<f64> =
                e.reported[n.saturating_sub(4)..].iter().filter_map(|(_, a, est)| A::surprise(Some(*a), *est)).collect();
            if !beats.is_empty() {
                let b = beats.iter().filter(|x| **x > 0.0).count();
                let col = if beats.iter().all(|x| *x > 0.0) { GOOD } else { T::TEXT };
                items.push(chip("beats", &format!("{b}/{}", beats.len()), col));
            }
        }
        Some(Blob::Anr(a)) => {
            let (counts, score) = anr_summary(a);
            let col = match score {
                Some(s) if s < 2.5 => GOOD,
                Some(s) if s > 3.5 => BAD,
                _ => T::TEXT,
            };
            items.push(chip("", A::consensus_label(score), col));
            items.push(chip("score", &score.map(|s| format!("{s:.2}")).unwrap_or("–".into()), T::TEXT));
            items.push(chip("analysts", &counts.iter().sum::<i64>().to_string(), T::TEXT));
            let price = a.targets.current.or(Some(sec.last));
            if let Some(up) = A::upside(a.targets.mean, price) {
                let m = a.targets.mean.unwrap_or(0.0);
                items.push(chip("PT mean", &format!("{} {}", num(m, 0, true), pctf(Some(up), 0, true)), if up > 0.0 { GOOD } else { BAD }));
            }
        }
        _ => {}
    }
    items
}

pub fn hints(func: Func) -> Vec<(&'static str, &'static str)> {
    let mut h = match func {
        Func::Fa => vec![("↑↓ j k", "row"), ("[ ]", "statement"), ("p", "annual/quarterly")],
        Func::Hivg => vec![],
        _ => vec![("↑↓ j k", "scroll")],
    };
    h.push(("tab", func.swap().label()));
    h.extend([("a-z", "command"), ("esc", "back")]);
    h
}

/// Lines for the body, and the line that must stay visible (FA's cursor row).
pub fn body(app: &App, r: &Research, w: usize, h: usize) -> (Vec<Ln>, Option<usize>, Option<usize>) {
    let (blob, note) = r.fund(&app.opt);
    let Some(b) = blob else {
        let n = if note.is_empty() { "loading…".to_string() } else { note };
        return (vec![Ln::new().s(format!("  {n}"), fg(T::DIM))], None, None);
    };
    let sec = &app.all[r.sec];
    match b {
        Blob::Hivg(x) => (hivg(x, w, h, app.demo), None, None),
        Blob::Des(d) => (des(d, &sec.ticker, sec.last, w, h), None, None),
        Blob::Fa(f) => {
            let (lines, sel) = fa(f, r, w, h);
            (lines, Some(sel + 1), Some(sel))
        }
        Blob::Ee(e) => (ee(e, w, h), None, None),
        Blob::Anr(a) => (anr(a, sec.last, w, h), None, None),
        Blob::Em(_) | Blob::EtfSnap(_) | Blob::EtfHold(_) | Blob::Adr(_) | Blob::Fvd(_) | Blob::Gc(_) | Blob::Wirp(_) | Blob::Uni(_) | Blob::Closes(_) | Blob::Pnl(_) => (vec![], None, None), // ui_rv / ui_mkt / ui_pnl
    }
}

// ---------------------------------------------------------------- HIVG

struct HivgCalc {
    rv20: Vec<Option<f64>>,
    rv60: Vec<Option<f64>>,
    windows: Vec<(usize, Option<f64>)>,
    iv: Option<f64>,
    rv_pct: Option<f64>,
}

fn calc(h: &Hivg) -> HivgCalc {
    let c = &h.daily.closes;
    let rv20 = A::rolling_realised(c, 20);
    let rv60 = A::rolling_realised(c, 60);
    let windows = [10usize, 20, 60, 120, 252]
        .iter()
        .map(|&n| (n, A::realised_vol(&A::log_returns(&c[c.len().saturating_sub(n + 1)..]))))
        .collect();
    let iv = h.iv_now.or(h.iv_hist.last().map(|x| x.1));
    let last = rv20.last().copied().flatten();
    let hist: Vec<f64> = rv20[rv20.len().saturating_sub(252)..].iter().flatten().copied().collect();
    let rv_pct = last.and_then(|v| A::percentile_rank(&hist, v));
    HivgCalc { rv20, rv60, windows, iv, rv_pct }
}

fn hivg(h: &Hivg, w: usize, ht: usize, demo: bool) -> Vec<Ln> {
    let c = calc(h);
    let dates = &h.daily.dates;
    let n = dates.len().min(252);
    let dts = &dates[dates.len() - n..];
    let mut iv_pts: Vec<Option<f64>> = vec![None; n];
    for (d, v) in &h.iv_hist {
        // recorded on a non-trading day: nearest earlier session
        if let Some(j) = dts.iter().rposition(|x| x <= d) {
            iv_pts[j] = Some(*v);
        }
    }
    if let Some(v) = h.iv_now
        && n > 0
    {
        iv_pts[n - 1] = Some(v);
    }
    let mut legend = Ln::new().s(" ━ RV20", fg(T::CALL)).s("   ━ RV60", fg(T::MUTED)).s("   ● IV30 ATM", fg(T::ACCENT));
    if h.iv_hist.is_empty() && h.iv_now.is_none() && !demo {
        legend.push(if h.iv_done { "   implied: none recorded" } else { "   implied: loading…" }, fg(T::DIM));
    }
    let mut out = vec![legend];
    let bars_h = if ht >= 26 { 7 } else { 0 };
    let ch_h = ht.saturating_sub(2 + bars_h).max(5);
    let k = c.rv20.len() - n;
    let chart = line_chart(
        w,
        ch_h,
        &[(&c.rv60[k..], T::MUTED, false), (&c.rv20[k..], T::CALL, false), (&iv_pts, T::ACCENT, true)],
        &|v| format!("{:.0}%", v * 100.0),
        &month_labels(dts),
        n,
    );
    out.extend(chart);
    if bars_h > 0 {
        out.push(blank());
        out.push(section("REALISED BY WINDOW", w, "vs IV30 ┃"));
        let iv = c.iv;
        let vals: Vec<f64> = c.windows.iter().filter_map(|x| x.1).chain(iv).collect();
        let mx = if vals.is_empty() { 1.0 } else { crate::model::max(&vals) * 1.1 };
        let bw = w.saturating_sub(22).max(10);
        for (n_, v) in &c.windows {
            let mut row = Ln::new().s(format!(" {n_:>4}d "), fg(T::DIM));
            let bar = hbar(v.unwrap_or(0.0) / mx, bw, T::lerp(T::CALL, T::PANEL, 0.35), Some(T::RAISED));
            let mut cells: Vec<(String, Style)> = vec![];
            for (t, s) in bar.0 {
                for ch in t.chars() {
                    cells.push((ch.to_string(), s));
                }
            }
            if let Some(iv) = iv {
                let pos = ((iv / mx * bw as f64).round() as usize).min(bw - 1);
                cells[pos] = ("┃".into(), fg_bg(T::ACCENT, T::RAISED));
            }
            for (t, s) in cells {
                row.push(t, s);
            }
            row.push(format!(" {:>5}", pctf(*v, 0, false)), fg(T::TEXT));
            if let (Some(iv), Some(v)) = (iv, v) {
                row.push(format!(" {:>4}", crate::model::sgn((iv - v) * 100.0, 0)), fg(if iv > *v { GOOD } else { BAD }));
            }
            out.push(row);
        }
    }
    out
}

// ---------------------------------------------------------------- DES

fn kv(label: &str, value: &str, extra: Option<Ln>, col: Color) -> Ln {
    let mut ln = Ln::new().s(format!(" {label:<14}"), fg(T::DIM)).s(format!("{value:>9}"), fg(col));
    if let Some(e) = extra {
        ln.push(" ", Style::new());
        ln.append(e);
    }
    ln
}

fn f1(v: Option<f64>) -> String {
    v.map(|x| format!("{x:.1}")).unwrap_or("–".into())
}

fn price_block(daily: Option<&Daily>, loading: bool, w: usize, h: usize) -> Vec<Ln> {
    let Some(d) = daily.filter(|d| d.closes.len() >= 2) else {
        return vec![section("PRICE 1Y", w, ""), Ln::new().s(if loading { "  loading…" } else { "  no data" }, fg(T::DIM))];
    };
    let (closes, dates) = (&d.closes, &d.dates);
    let chg = closes[closes.len() - 1] / closes[0] - 1.0;
    let col = if chg >= 0.0 { GOOD } else { BAD };
    let hi_i = (0..closes.len()).fold(0, |b, i| if closes[i] > closes[b] { i } else { b });
    let lo_i = (0..closes.len()).fold(0, |b, i| if closes[i] < closes[b] { i } else { b });
    let right = format!(
        "{} · high {} {} · low {} {}",
        pctf(Some(chg), 1, true),
        num(closes[hi_i], 2, true),
        dates[hi_i].format("%d %b"),
        num(closes[lo_i], 2, true),
        dates[lo_i].format("%d %b")
    );
    let series: Vec<Option<f64>> = closes.iter().map(|c| Some(*c)).collect();
    let mut out = vec![section("PRICE 1Y", w, &right)];
    out.extend(line_chart(w, h.saturating_sub(1), &[(&series, col, false)], &|v| num(v, 0, true), &month_labels(dates), closes.len()));
    out
}

fn des(d: &Des, ticker: &str, last: f64, w: usize, h: usize) -> Vec<Ln> {
    let price = d.get("currentPrice").or(d.get("regularMarketPrice")).unwrap_or(last);
    let ncol = if w >= 160 { 4 } else if w >= 90 { 2 } else { 1 };
    let gap = 3;
    let cw = (w - gap * (ncol - 1)) / ncol;
    let bw = cw.saturating_sub(27).max(4);
    let pbar = |x: Option<f64>, colour: Color, scale: f64| hbar((x.unwrap_or(0.0) / scale).max(0.0), bw, T::lerp(colour, T::PANEL, 0.3), Some(T::RAISED));
    let g = |k: &str| d.get(k);
    let up_arrow = |x: Option<f64>| {
        let (a, c) = arrow(x);
        Ln::new().s(a, fg(c))
    };
    let (lo52, hi52) = (g("fiftyTwoWeekLow"), g("fiftyTwoWeekHigh"));
    let fwd_better = matches!((g("forwardPE"), g("trailingPE")), (Some(f), Some(t)) if f < t);
    let cash = g("totalCash").unwrap_or(0.0);
    let debt = g("totalDebt").unwrap_or(0.0);
    let split = {
        let mut ln = Ln::new();
        if cash + debt > 0.0 {
            let c = ((cash / (cash + debt)) * bw as f64).round() as usize;
            ln.push(" ".repeat(c), Style::new().bg(T::lerp(GOOD, T::PANEL, 0.3)));
            ln.push(" ".repeat(bw - c.min(bw)), Style::new().bg(T::lerp(BAD, T::PANEL, 0.3)));
        }
        ln
    };
    let peg = g("trailingPegRatio").or(g("pegRatio"));
    let cards: Vec<(&str, Vec<Ln>)> = vec![
        (
            "VALUATION",
            vec![
                kv("P/E ttm", &f1(g("trailingPE")), None, T::TEXT),
                kv("P/E fwd", &f1(g("forwardPE")), fwd_better.then(|| Ln::new().s("▼", fg(GOOD))), T::TEXT),
                kv("PEG", &peg.map(|v| format!("{v:.2}")).unwrap_or("–".into()), None, T::TEXT),
                kv("EV/EBITDA", &f1(g("enterpriseToEbitda")), None, T::TEXT),
                kv("P/S", &f1(g("priceToSalesTrailing12Months")), None, T::TEXT),
                kv("P/B", &f1(g("priceToBook")), None, T::TEXT),
                kv("EV", &big(g("enterpriseValue"), true), None, T::TEXT),
            ],
        ),
        (
            "PROFITABILITY",
            vec![
                kv("Gross margin", &pctf(g("grossMargins"), 0, false), Some(pbar(g("grossMargins"), T::CALL, 1.0)), T::TEXT),
                kv("Op margin", &pctf(g("operatingMargins"), 0, false), Some(pbar(g("operatingMargins"), T::CALL, 1.0)), T::TEXT),
                kv("Net margin", &pctf(g("profitMargins"), 0, false), Some(pbar(g("profitMargins"), T::CALL, 1.0)), T::TEXT),
                kv("ROE", &pctf(g("returnOnEquity"), 0, false), Some(pbar(g("returnOnEquity"), GOOD, 1.0)), T::TEXT),
                kv("Rev growth", &pctf(g("revenueGrowth"), 0, true), Some(up_arrow(g("revenueGrowth"))), T::TEXT),
                kv("EPS growth", &pctf(g("earningsGrowth"), 0, true), Some(up_arrow(g("earningsGrowth"))), T::TEXT),
                kv("FCF", &big(g("freeCashflow"), true), None, T::TEXT),
            ],
        ),
        (
            "BALANCE & PAYOUT",
            vec![
                kv("Cash", &big(g("totalCash"), true), None, GOOD),
                kv("Debt", &big(g("totalDebt"), true), None, BAD),
                kv("Net cash", &big(Some(cash - debt), true), Some(split), T::TEXT),
                kv("Debt/Equity", &g("debtToEquity").map(|v| format!("{:.2}", v / 100.0)).unwrap_or("–".into()), None, T::TEXT),
                kv("Current ratio", &f1(g("currentRatio")), None, T::TEXT),
                kv(
                    "EPS ttm / fwd",
                    &format!("{:.2}/{:.2}", g("trailingEps").unwrap_or(0.0), g("forwardEps").unwrap_or(0.0)),
                    None,
                    T::TEXT,
                ),
                kv("Div yield", &pctf(g("trailingAnnualDividendYield"), 2, false), None, T::TEXT),
                kv("Beta", &g("beta").map(|v| format!("{v:.2}")).unwrap_or("–".into()), None, T::TEXT),
            ],
        ),
        (
            "TRADING",
            vec![
                kv(
                    "52w range",
                    &num(price, 2, true),
                    match (lo52, hi52) {
                        (Some(l), Some(h_)) => Some(range_bar(l, h_, &[(Some(price), "┃", T::ACCENT)], bw, Some(T::RAISED))),
                        _ => None,
                    },
                    T::TEXT,
                ),
                kv("", &format!("{}–{}", num(lo52.unwrap_or(0.0), 0, true), num(hi52.unwrap_or(0.0), 0, true)), None, T::DIM),
                kv("Avg volume", &big(g("averageVolume"), false), None, T::TEXT),
                kv("Shares out", &big(g("sharesOutstanding"), false), None, T::TEXT),
                kv("Float", &big(g("floatShares"), false), None, T::TEXT),
                kv("Short % float", &pctf(g("shortPercentOfFloat"), 1, false), Some(pbar(g("shortPercentOfFloat"), BAD, 0.2)), T::TEXT),
                kv("Institutions", &pctf(g("heldPercentInstitutions"), 0, false), Some(pbar(g("heldPercentInstitutions"), T::MUTED, 1.0)), T::TEXT),
            ],
        ),
    ];
    let mut lines: Vec<Ln> = vec![];
    for chunk in cards.chunks(ncol) {
        let blocks: Vec<Vec<Ln>> = chunk
            .iter()
            .map(|(t, rows)| {
                let mut b = vec![section(t, cw, "")];
                b.extend(rows.iter().cloned());
                b
            })
            .collect();
        lines.extend(hjoin(&blocks, &vec![cw; blocks.len()], gap));
        lines.push(blank());
    }
    let summary = d.text("longBusinessSummary");
    let mut biz = vec![];
    if !summary.is_empty() {
        biz.push(section("BUSINESS", w, ""));
        for l in wrap(summary, w.saturating_sub(2).max(20), 1000) {
            biz.push(Ln::new().s(format!(" {l}"), fg(T::MUTED)));
        }
    }
    let peers = des_peers(d, ticker, w, h);
    // A long business summary must not squash the chart: size the chart as if the summary were at most
    // 3 lines; the rest runs below the fold (j/k scrolls to it).
    let biz_room = biz.len().min(4) as i64;
    let chart_h = (h as i64 - lines.len() as i64 - peers.len() as i64 - biz_room - 2).max(8) as usize;
    lines.extend(price_block(d.daily.as_ref(), d.daily.is_none(), w, chart_h));
    lines.push(blank());
    lines.extend(peers);
    lines.push(blank());
    lines.extend(biz);
    lines
}

const PEER_METRICS: [(&str, &str, bool); 5] = [
    ("P/E fwd", "forwardPE", false),
    ("Gross margin", "grossMargins", true),
    ("Op margin", "operatingMargins", true),
    ("Rev growth", "revenueGrowth", true),
    ("ROE", "returnOnEquity", true),
];

fn des_peers(d: &Des, ticker: &str, w: usize, h: usize) -> Vec<Ln> {
    let Some(peers) = &d.peers else {
        return vec![section("PEERS", w, ""), Ln::new().s("  loading…", fg(T::DIM))];
    };
    if peers.is_empty() {
        return vec![];
    }
    let mut rows: Vec<(String, &HashMap<String, f64>, bool)> = vec![(ticker.to_string(), &d.n, true)];
    rows.extend(peers.iter().map(|p| (p.symbol.clone(), &p.n, false)));
    let metrics = if w >= 110 { &PEER_METRICS[..] } else { &PEER_METRICS[..3] };
    let mw = (w.saturating_sub(20)) / metrics.len();
    let bw = mw.saturating_sub(9).max(3);
    let mut hdr = Ln::new().s(" ".repeat(20), Style::new());
    for (name, _, _) in metrics {
        hdr.push(format!("{:<mw$}", take(name, mw.saturating_sub(1))), fg(T::DIM));
    }
    let mut out = vec![section("PEERS", w, d.text("industry")), hdr];
    let scale: HashMap<&str, f64> = metrics
        .iter()
        .map(|(_, k, _)| {
            let m = rows.iter().map(|r| r.1.get(*k).copied().unwrap_or(0.0).abs()).fold(0.0, f64::max);
            (*k, if m > 0.0 { m } else { 1.0 })
        })
        .collect();
    // the screen is about h + 7 rows tall; space the rows when it has room
    let spaced = rows.len() * 2 + 2 <= (h + 7).saturating_sub(34);
    for (sym, n, mine) in &rows {
        if spaced && !mine {
            out.push(blank());
        }
        let mut t = Ln::new()
            .s(format!(" {:<9}", take(sym, 8)), st(Some(if *mine { T::ACCENT } else { T::TEXT }), None, *mine))
            .s(format!("{:>9}  ", big(n.get("marketCap").copied(), true)), fg(T::MUTED));
        for (_, k, pct) in metrics {
            let v = n.get(*k).copied();
            let txt = match v {
                None => "–".to_string(),
                Some(x) if *pct => pctf(Some(x), 0, false),
                Some(x) => format!("{x:.1}"),
            };
            let mut col = if *mine { T::ACCENT } else { T::CALL };
            if v.is_some_and(|x| x < 0.0) {
                col = BAD;
            }
            t.push(format!("{txt:>6} "), fg(if *mine { T::TEXT } else { T::MUTED }));
            t.append(hbar(v.unwrap_or(0.0).abs() / scale[k], bw, T::lerp(col, T::PANEL, 0.35), None));
            t.push(" ".repeat(mw.saturating_sub(7 + bw)), Style::new());
        }
        out.push(t);
    }
    out
}

// ---------------------------------------------------------------- FA

const UP_IS_BAD: [&str; 6] = ["Cost of revenue", "Total debt", "Net debt", "Total liabilities", "Shares out", "SBC"];

fn fa(f: &Fa, r: &Research, w: usize, h: usize) -> (Vec<Ln>, usize) {
    let s = &f.st[r.fa_stmt];
    let mut periods = s.periods.clone();
    let mut rows: Vec<(String, Vec<Option<f64>>)> = s.rows.clone();
    // Yahoo pads the oldest period with a few stray fields: drop leading periods under half filled
    while periods.len() > 2 && rows.iter().filter(|r| r.1[0].is_some()).count() * 2 < rows.len() {
        periods.remove(0);
        for r in rows.iter_mut() {
            r.1.remove(0);
        }
    }
    if periods.is_empty() || rows.is_empty() {
        return (vec![Ln::new().s("  no data", fg(T::DIM))], 0);
    }
    let q = r.fa_quarterly;
    let back = if q && periods.len() >= 5 { 4 } else { 1 };
    if r.fa_stmt == 0
        && let Some(rev) = rows.iter().find(|x| x.0 == "Revenue").map(|x| x.1.clone())
    {
        for (src, lab) in [("Gross profit", "Gross margin"), ("Operating income", "Op margin"), ("Net income", "Net margin")] {
            if let Some(part) = rows.iter().find(|x| x.0 == src).map(|x| x.1.clone()) {
                rows.push((lab.into(), part.iter().zip(&rev).map(|(p, rv)| A::margin(*p, *rv)).collect()));
            }
        }
    }
    let np = periods.len();
    let (lab_w, trend_w, yoy_w) = (18usize, np + 2, 9usize);
    let col_w = ((w as i64 - lab_w as i64 - trend_w as i64 - yoy_w as i64 - 2) / np as i64).clamp(9, 14) as usize;
    let table_w = lab_w + col_w * np + 2 + trend_w + yoy_w;
    let side_w = w as i64 - table_w as i64 - 4;
    let sel = r.fa_sel.min(rows.len() - 1);
    let money: Vec<f64> = rows
        .iter()
        .filter(|(l, _)| !l.ends_with("margin") && !l.starts_with("EPS"))
        .filter_map(|(_, v)| v.last().copied().flatten())
        .map(f64::abs)
        .collect();
    let side_max = money.iter().copied().fold(0.0, f64::max);
    let side_max = if side_max > 0.0 { side_max } else { 1.0 };
    let pfmt = |d: &NaiveDate| if q { d.format("%b %y").to_string() } else { d.format("FY%y").to_string() };
    let mut hdr = Ln::new().s(" ".repeat(lab_w), Style::new());
    for p in &periods {
        hdr.push(format!("{:>col_w$}", pfmt(p)), fg(T::DIM));
    }
    hdr.push(format!("  {:<trend_w$}", "trend"), fg(T::DIM));
    hdr.push(format!("{:>yoy_w$}", if back == 1 && q { "QoQ" } else { "YoY" }), fg(T::DIM));
    if side_w >= 12 {
        hdr.push(format!("    latest {}", pfmt(&periods[np - 1])), fg(T::DIM));
    }
    let mut out = vec![hdr];
    for (ri, (label, vals)) in rows.iter().enumerate() {
        let is_pct = label.ends_with("margin");
        let is_eps = label.starts_with("EPS");
        let selr = ri == sel;
        let mut row = Ln::new().tag(crate::mouse::Hit::Step(ri as i32 - sel as i32));
        let mut lab = label.clone();
        if selr {
            row.push("▌", fg(T::ACCENT));
            lab = take(&lab, lab_w - 2);
        }
        let key = matches!(label.as_str(), "Revenue" | "Net income" | "Free CF" | "Total assets");
        row.push(
            format!("{}{:<w$}", if selr { "" } else { " " }, lab, w = lab_w - 1),
            st(Some(if is_pct { T::MUTED } else { T::TEXT }), None, key),
        );
        for v in vals {
            if is_pct {
                let tint = v.filter(|x| *x > 0.0).map(|x| T::lerp(GOOD, T::PANEL, 1.0 - 0.3 * x.min(1.0)));
                row.push(format!("{:>col_w$}", pctf(*v, 1, false)), st(Some(T::MUTED), tint, false));
            } else {
                let s = match v {
                    None => "–".to_string(),
                    Some(x) if is_eps => format!("{x:.2}"),
                    Some(x) => big(Some(*x), false),
                };
                row.push(format!("{s:>col_w$}"), fg(if v.is_some_and(|x| x < 0.0) { BAD } else { T::TEXT }));
            }
        }
        row.push("  ", Style::new());
        row.append(spark_bars(vals, if is_pct { T::MUTED } else { T::CALL }));
        row.push(" ".repeat(trend_w.saturating_sub(vals.len())), Style::new());
        let n = vals.len();
        if is_pct && n > back && vals[n - 1].is_some() && vals[n - 1 - back].is_some() {
            let diff = vals[n - 1].unwrap() - vals[n - 1 - back].unwrap();
            let (a, col) = arrow(Some(diff));
            row.push(format!("{:>w$}", format!("{}pt", crate::model::sgn(diff * 100.0, 1)), w = yoy_w - 2), fg(col));
            row.push(format!(" {a}"), fg(col));
        } else {
            let g = if n > back && !is_pct { A::growth(vals[n - 1], vals[n - 1 - back]) } else { None };
            let (a, mut col) = arrow(g);
            if UP_IS_BAD.contains(&label.as_str())
                && let Some(gv) = g.filter(|x| *x != 0.0)
            {
                col = if gv > 0.0 { BAD } else { GOOD };
            }
            row.push(format!("{:>w$}", pctf(g, 0, true), w = yoy_w - 2), fg(if g.is_some() { col } else { T::DIM }));
            row.push(format!(" {a}"), fg(col));
        }
        if selr {
            for span in row.0.iter_mut().skip(1) {
                span.1 = span.1.bg(T::RAISED);
            }
        }
        if side_w >= 12
            && let Some(v) = vals.last().copied().flatten()
        {
            let frac = if is_pct { v.abs().min(1.0) } else if is_eps { 1.0 } else { v.abs() / side_max };
            let mut col = if is_pct || is_eps { T::MUTED } else if v < 0.0 { BAD } else { T::CALL };
            if selr {
                col = T::ACCENT;
            }
            row.push("    ", Style::new());
            row.append(hbar(frac, side_w as usize, T::lerp(col, T::PANEL, 0.35), None));
        }
        out.push(row);
    }
    // the selected row, large
    let (label, vals) = &rows[sel];
    let is_pct = label.ends_with("margin");
    let is_eps = label.starts_with("EPS");
    let ch_h = (h as i64 - rows.len() as i64 - 3).max(8) as usize;
    out.push(blank());
    out.push(section(&label.to_uppercase(), w, "j k: row"));
    let groups: Vec<(String, Option<f64>, Option<f64>, Color)> = periods
        .iter()
        .zip(vals)
        .enumerate()
        .map(|(i, (p, v))| {
            let base = if v.is_some_and(|x| x < 0.0) { BAD } else if is_pct { T::MUTED } else { T::CALL };
            let g = if is_pct || i < back { None } else { A::growth(*v, vals[i - back]) };
            let lab = match g {
                Some(_) => format!("{} {}", pfmt(p), pctf(g, 0, true)),
                None => pfmt(p),
            };
            (lab, *v, None, T::lerp(base, T::PANEL, 0.3))
        })
        .collect();
    let fmt_v = move |v: f64| if is_pct { pctf(Some(v), 1, false) } else if is_eps { format!("{v:.2}") } else { big(Some(v), false) };
    out.extend(vbars(&groups, w, ch_h.saturating_sub(1), &fmt_v));
    (out, sel)
}

// ---------------------------------------------------------------- EE

fn period_name(p: &str) -> &str {
    match p {
        "0q" => "this quarter",
        "+1q" => "next quarter",
        "0y" => "this year",
        "+1y" => "next year",
        _ => p,
    }
}

fn est_block(title: &str, rows: &[Est], trend: Option<&HashMap<String, [Option<f64>; 5]>>, money: bool, w: usize) -> Vec<Ln> {
    let right = format!("low ━●━ high · │ year ago{}", if trend.is_some() { " · 90d revision" } else { "" });
    let mut out = vec![section(title, w, &right)];
    let bw = (w as i64 - 62).clamp(10, 60) as usize;
    let any = rows.iter().any(|r| r.low.is_some() || r.high.is_some() || r.year_ago.is_some());
    if !any {
        out.push(Ln::new().s("  –", fg(T::DIM)));
        return out;
    }
    for r in rows {
        let (lo, hi, avg, ago) = (r.low, r.high, r.avg, r.year_ago);
        let mut line = Ln::new().s(format!(" {:<14}", period_name(&r.period)), fg(T::MUTED));
        let v = if money { big(avg, true) } else { avg.map(|a| format!("{a:.2}")).unwrap_or("–".into()) };
        line.push(format!("{v:>9}"), st(Some(T::TEXT), None, true));
        let (a, col) = arrow(r.growth);
        line.push(format!(" {a}{:>6}", pctf(r.growth, 0, true)), fg(col));
        line.push("   ", Style::new());
        let pts: Vec<f64> = [lo, ago, avg].iter().flatten().copied().filter(|x| *x != 0.0).collect();
        let pts_hi: Vec<f64> = [hi, ago, avg].iter().flatten().copied().filter(|x| *x != 0.0).collect();
        if !pts.is_empty() && !pts_hi.is_empty() {
            let lo_r = crate::model::min(&pts);
            let hi_r = crate::model::max(&pts_hi);
            let mut pad = (hi_r - lo_r) * 0.08;
            if pad == 0.0 {
                pad = hi_r.abs() * 0.02;
            }
            let span = hi_r - lo_r + 2.0 * pad;
            let mut marks: Vec<(Option<f64>, &str, Color)> = vec![];
            if let (Some(l), Some(h_)) = (lo, hi)
                && span > 0.0
            {
                let i0 = ((l - lo_r + pad) / span * (bw - 1) as f64).round() as i64;
                let i1 = ((h_ - lo_r + pad) / span * (bw - 1) as f64).round() as i64;
                for i in i0..=i1 {
                    marks.push((Some(lo_r - pad + span * i as f64 / (bw - 1) as f64), "━", T::CALL));
                }
            }
            if ago.is_some() {
                marks.push((ago, "│", T::DIM));
            }
            if avg.is_some() {
                marks.push((avg, "●", T::ACCENT));
            }
            line.append(range_bar(lo_r - pad, hi_r + pad, &marks, bw, None));
        } else {
            line.push(" ".repeat(bw), Style::new());
        }
        line.push(format!(" {:>3}", r.analysts.unwrap_or(0.0) as i64), fg(T::DIM));
        if let Some(tr) = trend
            && let Some(seq) = tr.get(&r.period)
        {
            let rev = A::growth(seq[4], seq[0]);
            let (a, col) = arrow(rev);
            let mn = seq.iter().flatten().copied().filter(|x| *x != 0.0).fold(f64::INFINITY, f64::min);
            let adj: Vec<Option<f64>> = seq.iter().map(|s| s.filter(|x| *x != 0.0).map(|x| x - mn * 0.98)).collect();
            line.push("  ", Style::new());
            line.append(spark_bars(&adj, col));
            line.push(format!(" {a}{}", pctf(rev, 1, true)), fg(col));
        }
        out.push(line);
    }
    out
}

fn surprises(rows: &[(NaiveDate, f64, Option<f64>)], w: usize, limit: usize) -> Vec<Ln> {
    let rows: Vec<_> = rows.iter().rev().take(limit.max(1)).collect();
    let mut out = vec![section("EPS SURPRISES", w, "miss ◀ ▶ beat")];
    let sur: Vec<Option<f64>> = rows.iter().map(|(_, a, e)| A::surprise(Some(*a), *e)).collect();
    let mx = sur.iter().flatten().map(|x| x.abs()).fold(0.0, f64::max);
    let mx = if mx > 0.0 { mx } else { 0.01 };
    let half = ((w as i64 - 32) / 2).clamp(4, 40) as usize;
    for ((q, act, est), sv) in rows.iter().zip(&sur) {
        let col = match sv {
            Some(s) if *s > 0.0 => GOOD,
            Some(s) if *s < 0.0 => BAD,
            _ => T::MUTED,
        };
        let mut line = Ln::new()
            .s(format!(" {:<7}", q.format("%b %y")), fg(T::MUTED))
            .s(format!("{act:>6.2}"), st(Some(T::TEXT), None, true))
            .s(est.map(|e| format!("{e:>6.2}")).unwrap_or(" ".repeat(6)), fg(T::DIM))
            .s(format!(" {:>6} ", pctf(*sv, 1, true)), fg(col));
        let n = ((sv.unwrap_or(0.0).abs() / mx) * half as f64).round() as usize;
        let n = n.min(half);
        let fill = T::lerp(col, T::PANEL, 0.25);
        let left = if sv.is_some_and(|s| s < 0.0) { n } else { 0 };
        let right = if left > 0 { 0 } else { n };
        line.push(" ".repeat(half - left), Style::new());
        line.push("▆".repeat(left), fg(fill));
        line.push("│", fg(T::MUTED));
        line.push("▆".repeat(right), fg(fill));
        out.push(line);
    }
    out
}

fn eps_history(rows: &[(NaiveDate, f64, Option<f64>)], w: usize, h: usize) -> Vec<Ln> {
    let k = rows.len().min(w / 6).max(4);
    let rows = &rows[rows.len().saturating_sub(k)..];
    let groups: Vec<(String, Option<f64>, Option<f64>, Color)> = rows
        .iter()
        .map(|(q, a, e)| {
            let sv = A::surprise(Some(*a), *e);
            let base = match sv {
                Some(s) if s > 0.0 => GOOD,
                Some(s) if s < 0.0 => BAD,
                _ => T::MUTED,
            };
            (q.format("%b%y").to_string(), Some(*a), *e, T::lerp(base, T::PANEL, 0.3))
        })
        .collect();
    let mut out = vec![section("EPS HISTORY", w, "━ estimate")];
    out.extend(vbars(&groups, w, h.saturating_sub(1), &|v| format!("{v:.2}")));
    out
}

fn ee(e: &Ee, w: usize, h: usize) -> Vec<Ln> {
    let rows = &e.reported;
    if w >= 150 {
        let lw = (w as f64 * 0.6) as usize;
        let rw = w - lw - 3;
        let mut left = est_block("EPS ESTIMATES", &e.eps, Some(&e.trend), false, lw);
        left.push(blank());
        left.extend(est_block("REVENUE ESTIMATES", &e.rev, None, true, lw));
        let right = surprises(rows, rw, left.len() - 1);
        let mut top = hjoin(&[left, right], &[lw, rw], 3);
        top.push(blank());
        let hh = (h as i64 - top.len() as i64).max(8) as usize;
        top.extend(eps_history(rows, w, hh));
        return top;
    }
    let mut out = est_block("EPS ESTIMATES", &e.eps, Some(&e.trend), false, w);
    out.push(blank());
    out.extend(est_block("REVENUE ESTIMATES", &e.rev, None, true, w));
    out.push(blank());
    out.extend(surprises(rows, w, 8));
    out.push(blank());
    let hh = (h as i64 - out.len() as i64).max(8) as usize;
    out.extend(eps_history(rows, w, hh));
    out
}

// ---------------------------------------------------------------- ANR

const RATING_COLS: [Color; 5] = [
    Color::Rgb(0x2f, 0xa8, 0x74),
    Color::Rgb(0x5f, 0xcf, 0x9a),
    Color::Rgb(0x6b, 0x73, 0x83),
    Color::Rgb(0xe0, 0x70, 0x7a),
    Color::Rgb(0xb0, 0x43, 0x4e),
];

fn anr_summary(a: &Anr) -> ([i64; 5], Option<f64>) {
    let now = a.recs.iter().find(|r| r.period == "0m").or(a.recs.first());
    let counts = now.map(|r| r.counts).unwrap_or([0; 5]);
    (counts, A::consensus_score(&counts))
}

fn pt_chart(a: &Anr, w: usize, h: usize) -> Vec<Ln> {
    let Some(d) = a.daily.as_ref().filter(|d| d.closes.len() >= 2) else {
        let msg = if a.daily.is_none() { "  loading…" } else { "  no data" };
        return vec![section("TARGETS VS PRICE 1Y", w, ""), Ln::new().s(msg, fg(T::DIM))];
    };
    let n = d.dates.len();
    let (mut ups, mut downs, mut other) = (vec![None; n], vec![None; n], vec![None; n]);
    for act in &a.actions {
        let (Some(dt), Some(pt)) = (act.date, act.pt) else { continue };
        if dt < d.dates[0] {
            continue;
        }
        let i = d.dates.iter().rposition(|x| *x <= dt).unwrap_or(n - 1);
        match act.pt_prev {
            Some(pp) if pt > pp => ups[i] = Some(pt),
            Some(pp) if pt < pp => downs[i] = Some(pt),
            _ => other[i] = Some(pt),
        }
    }
    let closes: Vec<Option<f64>> = d.closes.iter().map(|c| Some(*c)).collect();
    let mut head = section("TARGETS VS PRICE 1Y", w.saturating_sub(33), "");
    head.push(" ━ price", fg(T::MUTED));
    head.push("  ● raised", fg(GOOD));
    head.push("  ● cut", fg(BAD));
    head.push("  ● held", fg(T::ACCENT));
    let mut out = vec![head];
    out.extend(line_chart(
        w,
        h.saturating_sub(1),
        &[(&closes, T::MUTED, false), (&other, T::ACCENT, true), (&downs, BAD, true), (&ups, GOOD, true)],
        &|v| num(v, 0, true),
        &month_labels(&d.dates),
        n,
    ));
    out
}

fn anr(a: &Anr, last: f64, w: usize, h: usize) -> Vec<Ln> {
    let mut top = vec![section("RATINGS", w, "strong buy · buy · hold · sell · strong sell")];
    let bw = w.saturating_sub(16).max(10);
    let mx = a.recs.iter().map(|r| r.counts.iter().sum::<i64>()).max().unwrap_or(1).max(1);
    for r in a.recs.iter().take(4) {
        let lab = if r.period == "0m" { "now".to_string() } else { format!("{} ago", r.period.trim_start_matches('-')) };
        let mut line = Ln::new().s(format!(" {lab:<8}"), fg(T::MUTED));
        let (mut used, mut cum) = (0usize, 0i64);
        for (n, col) in r.counts.iter().zip(RATING_COLS) {
            // round the running total, not each segment, so the row never overruns bw by a rounding cell
            cum += n;
            let cells = ((cum as f64 / mx as f64) * bw as f64).round() as usize - used;
            if cells > 0 {
                let s = n.to_string();
                let txt = if cells > clen(&s) { center(&s, cells) } else { " ".repeat(cells) };
                line.push(txt, st(Some(T::BG), Some(col), true));
                used += cells;
            }
        }
        line.push(" ".repeat(bw.saturating_sub(used)), Style::new());
        if let Some(s) = A::consensus_score(&r.counts) {
            line.push(format!(" {s:.2}"), fg(T::DIM));
        }
        top.push(line);
    }
    top.push(blank());
    let tg = &a.targets;
    let price = tg.current.unwrap_or(last);
    if let (Some(lo), Some(hi)) = (tg.low, tg.high)
        && price != 0.0
    {
        top.push(section("PRICE TARGETS", w, "┃ price   ● mean   ◆ median"));
        let (lo_r, hi_r) = (lo.min(price), hi.max(price));
        let pad = (hi_r - lo_r) * 0.04;
        let rbw = w.saturating_sub(4).max(10);
        let span = hi_r - lo_r + 2.0 * pad;
        let mut marks: Vec<(Option<f64>, &str, Color)> = vec![];
        for i in 0..rbw {
            let v = lo_r - pad + span * i as f64 / (rbw - 1) as f64;
            if lo <= v && v <= hi {
                marks.push((Some(v), "━", T::lerp(T::CALL, T::PANEL, 0.4)));
            }
        }
        marks.extend([(tg.median, "◆", T::TEXT), (tg.mean, "●", T::ACCENT), (Some(price), "┃", T::TEXT)]);
        let mut line = Ln::new().s("  ", Style::new());
        line.append(range_bar(lo_r - pad, hi_r + pad, &marks, rbw, None));
        top.push(line);
        let mut labels = vec![' '; rbw];
        let mut put = |v: Option<f64>, s: String| {
            let Some(v) = v else { return };
            let l = clen(&s);
            if span <= 0.0 || l > rbw {
                return;
            }
            let i = ((v - lo_r + pad) / span * (rbw - 1) as f64).round() as i64;
            let i = (i - l as i64 / 2).max(0).min((rbw - l) as i64) as usize;
            let (a_, b_) = (i.saturating_sub(1), (i + l + 1).min(rbw));
            if labels[a_..b_].iter().all(|c| *c == ' ') {
                for (j, ch) in s.chars().enumerate() {
                    labels[i + j] = ch;
                }
            }
        };
        put(Some(price), num(price, 0, true));
        if let Some(m) = tg.mean {
            put(Some(m), format!("{} {}", num(m, 0, true), pctf(A::upside(Some(m), Some(price)), 0, true)));
        }
        put(Some(lo), num(lo, 0, true));
        put(Some(hi), num(hi, 0, true));
        top.push(Ln::new().s(format!("  {}", labels.iter().collect::<String>()), fg(T::MUTED)));
    }
    while top.last().is_some_and(|l| l.0.iter().all(|(t, _)| t.trim().is_empty())) {
        top.pop();
    }
    let aw = 78;
    let side = w >= aw + 50;
    let mut acts = vec![section("RECENT ACTIONS", if side { aw } else { w }, "")];
    for act in &a.actions {
        let kind = act.action.to_lowercase();
        let (g, col) = match kind.as_str() {
            "up" => ("▲", GOOD),
            "down" => ("▼", BAD),
            "init" => ("●", T::ACCENT),
            _ => ("·", T::DIM),
        };
        let d = act.date.map(|d| d.format("%d %b").to_string()).unwrap_or_default();
        let mut line = Ln::new()
            .s(format!(" {d:<8}"), fg(T::DIM))
            .s(format!("{g} "), fg(col))
            .s(format!("{:<23}", take(&act.firm, 22)), fg(T::TEXT))
            .s(format!("{:<15}", take(&act.to, 14)), fg(if matches!(kind.as_str(), "up" | "down" | "init") { col } else { T::MUTED }));
        if let Some(pt) = act.pt {
            let (pa, pcol) = arrow(act.pt_prev.and_then(|pp| A::growth(Some(pt), Some(pp))));
            line.push(act.pt_prev.map(|pp| format!("{:>7} → ", num(pp, 0, true))).unwrap_or(" ".repeat(10)), fg(T::DIM));
            line.push(format!("{:>7}", num(pt, 0, true)), fg(T::TEXT));
            line.push(format!(" {pa}"), fg(pcol));
            if let Some(up) = A::upside(Some(pt), Some(price)) {
                line.push(format!(" {:>6}", pctf(Some(up), 0, true)), fg(if up > 0.0 { GOOD } else { BAD }));
            }
        }
        acts.push(line);
    }
    let body = if side {
        let rest = (h as i64 - top.len() as i64 - 1).max(10) as usize;
        let cw = w - aw - 3;
        let left: Vec<Ln> = acts.into_iter().take(rest).collect();
        hjoin(&[left, pt_chart(a, cw, rest)], &[aw, cw], 3)
    } else {
        let mut b = pt_chart(a, w, 14);
        b.push(blank());
        b.extend(acts);
        b
    };
    top.push(blank());
    top.extend(body);
    top
}
