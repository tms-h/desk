//! Phase 4 screens (FWD, ...): the relative-value lens. Port of desk/rv/*.py drawing, as lists of
//! styled lines (`Ln`) like ui_fund. Maths lives in rvmath.rs.
use crate::app::App;
use crate::options::{self as O, Chain};
use crate::research::{Func, Research, last_close};
use crate::rvmath::{self as M, Parity};
use crate::theme::{self as T, fg};
use crate::ui::{self, Ln, draw_ln};
use chrono::Utc;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

pub const GUIDE: Color = Color::Rgb(0x1a, 0x1f, 0x28);
pub const RICH: Color = T::DOWN;
pub const CHEAP: Color = T::UP;

// ---------------------------------------------------------------- shared helpers (rv/common.py)

pub fn st(f: Option<Color>, b: Option<Color>, bold: bool) -> Style {
    crate::ui_opt::st(f, b, bold)
}

pub fn clen(s: &str) -> usize {
    s.chars().count()
}
pub fn rj(s: &str, w: usize) -> String {
    format!("{s:>w$}")
}
pub fn lj(s: &str, w: usize) -> String {
    format!("{s:<w$}")
}
/// Python's str.center.
pub fn center(s: &str, w: usize) -> String {
    let n = clen(s);
    if n >= w {
        return s.to_string();
    }
    let marg = w - n;
    let left = marg / 2 + (marg & w & 1);
    format!("{}{}{}", " ".repeat(left), s, " ".repeat(marg - left))
}

/// 1,234.56; whole numbers from 10,000.
pub fn px(v: f64) -> String {
    pxd(v, 2)
}
pub fn pxd(v: f64, dp: usize) -> String {
    if v.is_nan() {
        "–".into()
    } else if v.abs() >= 10000.0 {
        crate::model::num(v, 0, true)
    } else {
        crate::model::num(v, dp, true)
    }
}
pub fn px_opt(v: Option<f64>) -> String {
    v.map(px).unwrap_or_else(|| "–".into())
}

/// Signed with `dp` decimals, no sign on zero, true minus.
pub fn signed(v: Option<f64>, dp: usize) -> String {
    let Some(v) = v else { return "–".into() };
    let s = format!("{v:+.dp$}");
    let s = if s[1..].parse::<f64>().is_ok_and(|x| x == 0.0) { format!("{:.dp$}", 0.0) } else { s };
    s.replace('-', "−")
}

pub fn lerp(a: Color, b: Color, x: f64) -> Color {
    T::lerp(a, b, x.clamp(0.0, 1.0))
}

/// Green/red background, stronger with |v|/scale. Positive = green.
pub fn tint(v: f64, scale: f64) -> Option<Color> {
    if v == 0.0 || scale <= 0.0 {
        return None;
    }
    let a = (v.abs() / scale).min(1.0);
    Some(T::lerp(T::PANEL, if v > 0.0 { T::UP_FILL } else { T::DOWN_FILL }, 0.35 + 0.65 * a))
}

/// Cool-to-warm background for v in [lo, hi].
pub fn heat(v: f64, lo: f64, hi: f64) -> Color {
    let x = if hi > lo { (v - lo) / (hi - lo) } else { 0.5 }.clamp(0.0, 1.0);
    const STOPS: [Color; 5] = [
        Color::Rgb(0x10, 0x23, 0x3a),
        Color::Rgb(0x16, 0x3a, 0x4a),
        Color::Rgb(0x3a, 0x3a, 0x1c),
        Color::Rgb(0x5a, 0x3a, 0x14),
        Color::Rgb(0x6e, 0x2a, 0x1a),
    ];
    let i = ((x * 4.0) as usize).min(3);
    T::lerp(STOPS[i], STOPS[i + 1], x * 4.0 - i as f64)
}

/// Diverging bar around a centre tick, 2*half+1 cells (thin: a line in whole cells).
pub fn dbar(v: f64, scale: f64, half: usize, pos: Color, neg: Color, thin: bool) -> Ln {
    let col = if v >= 0.0 { pos } else { neg };
    if thin {
        let n = if scale <= 0.0 { 0 } else { ((v.abs() / scale).min(1.0) * half as f64).round_ties_even() as usize };
        let l = if v < 0.0 { " ".repeat(half - n) + &"━".repeat(n) } else { " ".repeat(half) };
        let r = if v >= 0.0 { "━".repeat(n) + &" ".repeat(half - n) } else { " ".repeat(half) };
        return Ln::new().s(l, fg(col)).s("┃", fg(T::GRID)).s(r, fg(col));
    }
    let frac = if scale <= 0.0 { 0.0 } else { (v / scale).clamp(-1.0, 1.0) };
    let cells = frac.abs() * half as f64;
    let (full, part) = (cells as usize, ((cells - cells.trunc()) * 8.0) as usize);
    let mut left = vec![" "; half];
    let mut right = vec![" "; half];
    const EIGHTHS: [&str; 8] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    if v < 0.0 {
        for j in 0..full.min(half) {
            left[half - 1 - j] = "█";
        }
        if part > 0 && full < half {
            left[half - 1 - full] = if part < 3 { "▕" } else if part < 6 { "▐" } else { "█" };
        }
    } else {
        for c in right.iter_mut().take(full.min(half)) {
            *c = "█";
        }
        if part > 0 && full < half {
            right[full] = EIGHTHS[part];
        }
    }
    Ln::new()
        .s(left.concat(), fg(if v < 0.0 { col } else { T::DIM }))
        .s("│", fg(T::GRID))
        .s(right.concat(), fg(if v >= 0.0 { col } else { T::DIM }))
}

const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub fn spark(vals: &[f64], w: usize, colour: Color, lo: Option<f64>, hi: Option<f64>) -> Ln {
    let v: Vec<f64> = vals.iter().copied().filter(|x| !x.is_nan()).collect();
    if v.len() < 2 {
        return Ln::new().s(" ".repeat(w), Style::new());
    }
    let step = v.len().div_ceil(w.max(1)).max(1);
    let pts: Vec<f64> = (0..v.len()).step_by(step).map(|i| v[i.min(v.len() - 1)]).collect();
    let pts = &pts[pts.len().saturating_sub(w)..];
    let lo = lo.unwrap_or_else(|| crate::model::min(pts));
    let hi = hi.unwrap_or_else(|| crate::model::max(pts));
    let mut out = Ln::new();
    for (i, x) in pts.iter().enumerate() {
        let g = if hi > lo { SPARK[(((x - lo) / (hi - lo) * 7.0).round_ties_even() as i64).clamp(0, 7) as usize] } else { SPARK[3] };
        out.push(g.to_string(), fg(if i == pts.len() - 1 { T::ACCENT } else { colour }));
    }
    out.push(" ".repeat(w - pts.len()), Style::new());
    out
}

pub fn dim(msg: &str) -> Ln {
    Ln::new().s(format!("  {msg}"), fg(T::DIM))
}

pub fn chip(label: &str, value: &str, colour: Color) -> Ln {
    let mut t = Ln::new();
    if !label.is_empty() {
        t.push(format!(" {label} "), st(Some(T::DIM), Some(T::RAISED), false));
    }
    t.push(format!("{}{value} ", if label.is_empty() { " " } else { "" }), st(Some(colour), Some(T::RAISED), true));
    t
}

/// Cut a line to w cells.
pub fn crop(ln: &Ln, w: usize) -> Ln {
    let mut out = Ln::new();
    let mut left = w;
    for (t, s) in &ln.0 {
        if left == 0 {
            break;
        }
        let n = clen(t);
        if n <= left {
            out.push(t.clone(), *s);
            left -= n;
        } else {
            out.push(t.chars().take(left).collect::<String>(), *s);
            left = 0;
        }
    }
    out
}

pub fn side_by_side(left: Vec<Ln>, right: Vec<Ln>, lw: usize, gap: usize) -> Vec<Ln> {
    let n = left.len().max(right.len());
    let mut out = vec![];
    for i in 0..n {
        let mut row = left.get(i).map(|l| crop(l, lw)).unwrap_or_default();
        let pad = lw.saturating_sub(row.width()) + gap;
        row.push(" ".repeat(pad), Style::new());
        if let Some(r) = right.get(i) {
            row.append(r.clone());
        }
        out.push(row);
    }
    out
}

pub fn draw_lines(buf: &mut Buffer, a: Rect, lines: &[Ln]) {
    for (i, ln) in lines.iter().take(a.height as usize).enumerate() {
        draw_ln(buf, a.x, a.y + i as u16, a.width, ln);
    }
}

/// '' while the US cash market is open (or in demo), else which close the quotes are from.
pub fn quotes_tag(app: &App) -> String {
    let now = Utc::now();
    if app.demo || ui::market_status(now).0 { String::new() } else { last_close(now) }
}

pub fn short_date(d: chrono::NaiveDate) -> String {
    d.format("%d %b").to_string().trim_start_matches('0').to_string()
}

/// One row of expiry dates, the selected one in amber.
pub fn strip(r: &Research, w: usize) -> Ln {
    let mut t = Ln::new();
    if r.expiries.is_empty() {
        return t;
    }
    let labels: Vec<String> = r.expiries.iter().map(|d| short_date(*d)).collect();
    let cell = labels.iter().map(|l| clen(l)).max().unwrap_or(6) + 2;
    let n_fit = (w.saturating_sub(4) / cell).max(1);
    let start = (r.exp_i as i64 - (n_fit / 2) as i64).min(labels.len() as i64 - n_fit as i64).max(0) as usize;
    t.push(if start > 0 { "‹ " } else { "  " }, fg(T::DIM));
    for (i, lab) in labels.iter().enumerate().skip(start).take(n_fit) {
        let s = if i == r.exp_i { st(Some(T::BG), Some(T::ACCENT), true) } else { fg(T::DIM) };
        t.push(center(lab, cell), s);
    }
    if start + n_fit < labels.len() {
        t.push(" ›", fg(T::DIM));
    }
    t
}

pub fn hints(func: Func) -> Vec<(&'static str, &'static str)> {
    match func {
        Func::Fwd => vec![("[ ]", "expiry"), ("↑↓ j k", "scroll"), ("home", "ATM"), ("tab", "OMON"), ("a-z", "command"), ("esc", "back")],
        _ => vec![],
    }
}

pub fn chips(app: &App, r: &Research) -> Vec<Ln> {
    match r.func {
        Func::Fwd => fwd_chips(app, r),
        _ => vec![],
    }
}

/// Draw a phase 4 screen's body.
pub fn draw(buf: &mut Buffer, a: Rect, app: &App, r: &Research) {
    let (w, h) = (a.width as usize, a.height as usize);
    if w < 20 || h < 3 {
        return;
    }
    let lines = match r.func {
        Func::Fwd => fwd_body(app, r, w, h),
        _ => vec![],
    };
    draw_lines(buf, a, &lines);
}

// ---------------------------------------------------------------- FWD (rv/fwd.py)

/// A chain's parity table.
pub fn parity(ch: &Chain) -> Parity {
    let quotes: Vec<[f64; 5]> = ch
        .rows
        .iter()
        .filter_map(|r| {
            let (c, p) = (r.call.as_ref()?, r.put.as_ref()?);
            let z = |x: Option<f64>| x.unwrap_or(0.0);
            Some([r.strike, z(c.bid), z(c.ask), z(p.bid), z(p.ask)])
        })
        .collect();
    M::implied_forward(ch.spot, ch.r, ch.t, ch.q, O::atm_iv(ch), &quotes, O::dte(ch.expiry, Utc::now()))
}

fn fwd_symbol_european(r: &Research) -> bool {
    M::EUROPEAN.contains(&r.symbol.as_str())
}

/// (unexplained breaks, breaks early exercise explains): American puts above spot pull F_k down.
pub fn split_breaks(pr: &Parity, american: bool) -> (Vec<(usize, f64)>, Vec<(usize, f64)>) {
    pr.breaks().into_iter().partition(|(i, e)| !(american && *e > 0.0 && pr.rows[*i].k > pr.s))
}

fn parity_for(app: &App, r: &Research, i: usize) -> (Option<Parity>, String) {
    if r.expiries.is_empty() {
        return (None, r.exp_note.clone());
    }
    match r.chain(&app.opt, i) {
        (Some(ch), _) => (Some(parity(ch)), String::new()),
        (None, note) => (None, if note.is_empty() || note == "loading…" { "loading…".into() } else { "no data".into() }),
    }
}

/// FWD keeps the first 12 term expiries.
fn fwd_picks(r: &Research) -> &[usize] {
    &r.term_picks[..r.term_picks.len().min(12)]
}

fn fwd_chips(app: &App, r: &Research) -> Vec<Ln> {
    let mut items = vec![];
    let pr = parity_for(app, r, r.exp_i).0;
    let sec = &app.all[r.sec];
    let spot = pr.as_ref().map(|p| p.s).filter(|s| *s != 0.0).or((sec.has_quote || app.demo).then_some(sec.last).filter(|v| *v != 0.0));
    let tag = quotes_tag(app);
    if let Some(s) = spot {
        items.push(chip("SPOT", &format!("{}{}", px(s), if tag.is_empty() { String::new() } else { format!(" {tag}") }), T::TEXT));
    }
    if let Some(pr) = pr.as_ref()
        && let Some(f) = pr.f.filter(|f| *f != 0.0)
    {
        items.push(chip("FWD", &px(f), T::ACCENT));
        if let Some(si) = pr.implied_spot().filter(|v| *v != 0.0) {
            let gap = (si / pr.s - 1.0) * 1e4;
            items.push(chip("S impl", &format!("{} {}bp", px(si), signed(Some(gap), 0)), if gap.abs() < 10.0 { T::TEXT } else { T::ACCENT }));
        }
        items.push(chip("vs carry", &format!("{}bp", signed(pr.carry_bp(), 1)), T::TEXT));
        if let Some(q) = pr.q_impl()
            && pr.t >= 30.0 / 365.0
        {
            items.push(chip("q impl", &format!("{:.2}%", q * 100.0).replace('-', "−"), T::ACCENT));
        }
        let (real, am) = split_breaks(pr, !fwd_symbol_european(r));
        let v = format!("{}{}", real.len(), if am.is_empty() { String::new() } else { format!(" +{} Am", am.len()) });
        items.push(chip("breaks", &v, if real.is_empty() { T::MUTED } else { T::DOWN }));
        items.push(chip("", &format!("{}d", pr.dte), T::TEXT));
    }
    items.push(chip("", if fwd_symbol_european(r) { "European" } else { "American" }, T::MUTED));
    items
}

fn fwd_body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let mut out = vec![strip(r, w), Ln::new()];
    let (pr, note) = parity_for(app, r, r.exp_i);
    let Some(pr) = pr else {
        out.push(dim(&note));
        return out;
    };
    let right_w = if w >= 150 { 40 } else { 0 };
    let lw = w - right_w - if right_w > 0 { 3 } else { 0 };
    let body_h = h as i64 - 2;
    // under 5 rows the carry table would be its headers only: give them to the strikes
    let bottom_h = if right_w > 0 { 0 } else { 9.min((body_h - 12).max(0)) };
    let bottom_h = if bottom_h < 5 { 0 } else { bottom_h };
    let sep = i64::from(bottom_h > 0);
    let mut table = fwd_table(r, &pr, lw, body_h - bottom_h - sep);
    let left_room = body_h - bottom_h - sep - table.len() as i64;
    if left_room >= 5 {
        table.push(Ln::new());
        table.extend(resid_map(app, r, lw, (left_room - 1) as usize));
    }
    if right_w > 0 {
        out.extend(side_by_side(table, carry(app, r, right_w, body_h.max(0) as usize), lw, 3));
    } else {
        out.extend(table);
        if bottom_h > 0 {
            out.push(Ln::new().s("─".repeat(w), fg(GUIDE)));
            out.extend(carry(app, r, w, bottom_h as usize).into_iter().take(bottom_h as usize));
        }
    }
    out
}

/// Strike table with each strike's bid/ask forward band plotted around F*.
fn fwd_table(r: &Research, pr: &Parity, w: usize, h: i64) -> Vec<Ln> {
    let rows = &pr.rows;
    let Some(f) = pr.f.filter(|_| !rows.is_empty()) else { return vec![dim("no two-sided call/put pairs")] };
    let (kw, mw, ew) = (8usize, 8usize, 8usize);
    let plot_w = (w as i64 - kw as i64 - 2 * mw as i64 - ew as i64 - 9 - 6).max(12) as usize;
    let mut widths: Vec<f64> = rows.iter().filter(|r| r.near).map(|r| r.hi - r.lo).collect();
    widths.sort_by(f64::total_cmp);
    if widths.is_empty() {
        widths.push(f * 0.002);
    }
    let span = (widths[widths.len() / 2] * 2.5).max(f * 0.0008);
    let breaks: std::collections::HashMap<usize, f64> = pr.breaks().into_iter().collect();
    let mut hdr = Ln::new()
        .s(rj("STRIKE", kw) + " ", fg(T::DIM))
        .s(format!("{} {}  ", rj("C mid", mw), rj("P mid", mw)), fg(T::DIM));
    let lab = format!("F*  {}", px(f));
    let lpad = (plot_w as i64 - clen(&lab) as i64).div_euclid(2);
    hdr.push(lj(&format!("−{}", px(span)), lpad.max(0) as usize), fg(T::DIM));
    hdr.push(lab.clone(), st(Some(T::ACCENT), None, true));
    hdr.push(rj(&format!("+{}", px(span)), (plot_w as i64 - lpad - clen(&lab) as i64).max(0) as usize), fg(T::DIM));
    hdr.push(format!(" {}{}", rj("F−F* bp", 9), rj("edge", ew)), fg(T::DIM));
    let mut out = vec![hdr];
    let body_h = (h - 1).max(1) as usize;
    let atm = (0..rows.len()).min_by(|&a, &b| (rows[a].k - pr.s).abs().total_cmp(&(rows[b].k - pr.s).abs())).unwrap_or(0);
    let auto = (atm as i64 - (body_h / 2) as i64).min(rows.len() as i64 - body_h as i64).max(0) as usize;
    r.fwd_auto.set(auto);
    let top = match r.fwd_top {
        None => auto,
        Some(t) => (t as i64).min(rows.len() as i64 - body_h as i64).max(0) as usize,
    };
    let mid_c = plot_w / 2;
    let half = (plot_w / 2) as f64;
    let col = |x: f64| -> i64 { (mid_c as f64 + (x - f) / span * half).round_ties_even() as i64 };
    let min_gap = rows.iter().map(|x| (x.k - pr.s).abs()).fold(f64::INFINITY, f64::min);
    let mut spot_drawn = false;
    for i in top..rows.len().min(top + body_h) {
        let row = &rows[i];
        if !spot_drawn && row.k > pr.s && (i == 0 || rows[i - 1].k <= pr.s) {
            spot_drawn = true;
            if i > top && out.len() < body_h {
                out.push(
                    Ln::new()
                        .s(rj(&format!(" {} ", px(pr.s)), kw + 1), fg(T::ACCENT))
                        .s("╌".repeat(w.saturating_sub(kw + 1)), fg(GUIDE)),
                );
            }
        }
        let edge = breaks.get(&i).copied();
        let hue = edge.map(|e| if e > 0.0 { CHEAP } else { RICH });
        let bg = (!row.near).then_some(T::ITM_BG);
        let mut t = Ln::new();
        let kcol = if (row.k - pr.s).abs() == min_gap { T::ACCENT } else { T::TEXT };
        t.push(rj(&crate::ui_opt::strike(row.k), kw - 1) + "  ", st(Some(kcol), Some(T::RAISED), true));
        t.push(rj(&px(row.cm), mw) + " ", fg(if row.near { T::CALL } else { lerp(T::CALL, T::PANEL, 0.5) }));
        t.push(rj(&px(row.pm), mw) + "  ", fg(if row.near { T::PUT } else { lerp(T::PUT, T::PANEL, 0.5) }));
        let mut cells = vec![" "; plot_w];
        let mut styles = vec![st(None, bg, false); plot_w];
        let (a, b, m) = (col(row.lo), col(row.hi), col(row.mid));
        let bar = hue.unwrap_or(if row.near { T::MUTED } else { T::DIM });
        for c in a.max(0)..b.saturating_add(1).min(plot_w as i64) {
            cells[c as usize] = "━";
            styles[c as usize] = st(Some(bar), bg, false);
        }
        if a < 0 {
            cells[0] = "‹";
            styles[0] = st(Some(bar), bg, false);
        }
        if b >= plot_w as i64 {
            cells[plot_w - 1] = "›";
            styles[plot_w - 1] = st(Some(bar), bg, false);
        }
        if mid_c < plot_w && cells[mid_c] == " " {
            cells[mid_c] = "│";
            styles[mid_c] = st(Some(lerp(T::ACCENT, T::PANEL, 0.55)), bg, false);
        } else if mid_c < plot_w {
            styles[mid_c] = st(Some(hue.unwrap_or(T::ACCENT)), bg, false);
        }
        if (0..plot_w as i64).contains(&m) {
            cells[m as usize] = "●";
            styles[m as usize] = st(Some(hue.unwrap_or(if row.near { T::TEXT } else { T::MUTED })), bg, true);
        }
        for (g, s) in cells.iter().zip(&styles) {
            t.push(*g, *s);
        }
        let dev = (row.mid / f - 1.0) * 1e4;
        t.push(format!(" {}", rj(&signed(Some(dev), 1), 9)), fg(if dev.abs() < 5.0 { T::MUTED } else { T::TEXT }));
        match edge {
            Some(e) => t.push(rj(&format!("{:+.0}¢", e * 100.0).replace('-', "−"), ew), st(hue, None, true)),
            None => t.push(" ".repeat(ew), Style::new()),
        }
        out.push(t);
    }
    out
}

/// F_k - F* (bp) by moneyness for every term expiry.
fn resid_map(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let mut out = vec![Ln::new().s(" F−F* BY STRIKE, EVERY EXPIRY", st(Some(T::MUTED), None, true))];
    let (lab_w, cw) = (9usize, 4usize);
    let rng = 0.15;
    let n_max = (w.saturating_sub(lab_w) / cw).max(5) as f64;
    let step = [0.01, 0.02, 0.025, 0.05].into_iter().find(|x| 2.0 * rng / x + 1.0 <= n_max).unwrap_or(0.05);
    let n = (2.0 * rng / step).round_ties_even() as usize + 1;
    let mut hdr = Ln::new().s(" ".repeat(lab_w), Style::new());
    for j in 0..n {
        let m = -rng + j as f64 * step;
        let r5 = (m * 100.0).rem_euclid(5.0);
        let lab = if m.abs() < 1e-9 {
            "ATM".to_string()
        } else if r5.abs() < 1e-6 || (r5 - 5.0).abs() < 1e-6 {
            format!("{:+.0}%", m * 100.0)
        } else {
            String::new()
        };
        hdr.push(center(&lab, cw), fg(if m.abs() < 1e-9 { T::ACCENT } else { T::DIM }));
    }
    out.push(hdr);
    for &i in fwd_picks(r).iter().take(h.saturating_sub(2).max(1)) {
        let pr = parity_for(app, r, i).0;
        let sel = i == r.exp_i;
        let mut t = Ln::new().s(
            format!("{}{}", if sel { "▸" } else { " " }, lj(&short_date(r.expiries[i]), lab_w - 1)),
            st(Some(if sel { T::ACCENT } else { T::MUTED }), None, sel),
        );
        let Some(pr) = pr.filter(|p| p.f.is_some_and(|f| f != 0.0)) else {
            t.push(center("·", cw).repeat(n), fg(T::DIM));
            out.push(t);
            continue;
        };
        let f = pr.f.unwrap();
        let brk: Vec<f64> = pr.breaks().iter().map(|(i, _)| pr.rows[*i].k).collect();
        for j in 0..n {
            let m = -rng + j as f64 * step;
            let gap = |k: f64| (k / pr.s - 1.0 - m).abs();
            let best = pr.rows.iter().reduce(|a, b| if gap(b.k) < gap(a.k) { b } else { a });
            let Some(best) = best.filter(|b| gap(b.k) <= step / 2.0) else {
                t.push(lj("  ·", cw), fg(GUIDE));
                continue;
            };
            let dev = (best.mid / f - 1.0) * 1e4;
            let bg = tint(-dev, 25.0);
            let txt = if dev.abs() >= 0.5 { format!("{dev:+.0}").replace('-', "−") } else { "0".into() };
            if brk.contains(&best.k) {
                t.push(rj(&format!("◆{txt}"), cw - 1) + " ", st(Some(T::TEXT), bg, true));
            } else {
                t.push(rj(&txt, cw - 1) + " ", st(Some(if dev.abs() >= 10.0 { T::TEXT } else { T::MUTED }), bg, false));
            }
        }
        out.push(t);
    }
    out
}

/// Per expiry: F* - S, F* vs the textbook carry forward, and the implied yield once t is long enough.
fn carry(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let mut out = vec![Ln::new().s(" CARRY BY EXPIRY", st(Some(T::MUTED), None, true))];
    out.push(Ln::new().s(format!("{}{}{}{}", lj("  exp", 10), rj("F−S", 6), rj("vs carry", 10), rj("q impl", 8)), fg(T::DIM)));
    let pts: Vec<(usize, Parity)> =
        fwd_picks(r).iter().filter_map(|&i| parity_for(app, r, i).0.filter(|p| p.carry_bp().is_some()).map(|p| (i, p))).collect();
    if pts.is_empty() {
        out.push(dim(if fwd_picks(r).is_empty() { "no data" } else { "loading…" }));
        return out;
    }
    let bar_w = (w as i64 - 36).max(4) as usize;
    let scale = pts.iter().map(|(_, p)| p.carry_bp().unwrap().abs()).fold(5.0, f64::max);
    let room = (h as i64 - 5).max(1) as usize;
    let at = pts.iter().position(|(i, _)| *i == r.exp_i).unwrap_or(0);
    let start = (at as i64 - (room / 2) as i64).min(pts.len() as i64 - room as i64).max(0) as usize;
    for (i, pr) in pts.iter().skip(start).take(room) {
        let sel = *i == r.exp_i;
        let mut t = Ln::new().s(
            format!("{}{}", if sel { "▸ " } else { "  " }, lj(&short_date(r.expiries[*i]), 8)),
            st(Some(if sel { T::ACCENT } else { T::MUTED }), None, sel),
        );
        t.push(rj(&signed(pr.basis_bp(), 0), 6), fg(T::MUTED));
        t.push(rj(&signed(pr.carry_bp(), 1), 10) + " ", fg(if sel { T::ACCENT } else { T::TEXT }));
        let long_enough = pr.t >= 30.0 / 365.0;
        let q = match pr.q_impl() {
            Some(q) if long_enough => format!("{:.2}%", q * 100.0).replace('-', "−"),
            _ => "·".into(),
        };
        t.push(rj(&q, 7) + " ", fg(if long_enough { T::TEXT } else { T::DIM }));
        let c = if sel { T::ACCENT } else { T::MUTED };
        t.append(dbar(pr.carry_bp().unwrap(), scale, 12.min(bar_w / 2), c, c, true));
        out.push(t);
    }
    out.push(Ln::new());
    let p0 = &pts[0].1;
    out.push(
        Ln::new()
            .s("  div ", fg(T::DIM))
            .s(format!("{:.2}%", p0.q_div * 100.0), fg(T::MUTED))
            .s("  r ", fg(T::DIM))
            .s(format!("{:.2}%", p0.r * 100.0), fg(T::MUTED)),
    );
    out
}
