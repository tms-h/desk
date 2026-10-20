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
    out.1 = ln.1.clone();
    out.clip_hits(w);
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

/// '' while the US cash market is open (or in demo) or when the head already carries the security's
/// own freshness chip, else which close the quotes are from.
pub fn quotes_tag(app: &App, r: &Research) -> String {
    let now = Utc::now();
    if app.demo || ui::market_status(now).0 || crate::ui_opt::fresh_chip(app, r).is_some() { String::new() } else { last_close(now) }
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
        t.push_hit(center(lab, cell), s, crate::mouse::Hit::Exp(i as i32 - r.exp_i as i32));
    }
    if start + n_fit < labels.len() {
        t.push(" ›", fg(T::DIM));
    }
    t
}

pub fn hints(func: Func) -> Vec<(&'static str, &'static str)> {
    match func {
        Func::Fwd => vec![("[ ]", "expiry"), ("↑↓ j k", "scroll"), ("0", "ATM"), ("tab", "OMON"), ("a-z", "command"), ("esc", "back")],
        Func::Ovdv => vec![("↑↓ j k", "expiry"), ("m", "delta/moneyness"), ("tab", "SKEW"), ("a-z", "command"), ("esc", "back")],
        Func::Osa => vec![("e", "edit position"), ("t", "horizon"), ("⏎", "apply"), ("a-z", "command"), ("esc", "back")],
        Func::Fvd => vec![("↑↓ j k", "contract"), ("a-z", "command"), ("esc", "back")],
        f if f.is_market() => crate::ui_mkt::hints(f),
        Func::Adr => vec![("↑↓ j k", "pair"), ("a-z", "command"), ("esc", "back")],
        Func::Etf => vec![("↑↓ j k", "fund"), ("a-z", "command"), ("esc", "back")],
        Func::Em => vec![("↑↓ j k", "calendar"), ("⏎", "open name"), ("tab", "EE"), ("a-z", "command"), ("esc", "back")],
        _ => vec![],
    }
}

pub fn chips(app: &App, r: &Research) -> Vec<Ln> {
    match r.func {
        Func::Fwd => fwd_chips(app, r),
        Func::Ovdv => ovdv_chips(app, r),
        Func::Osa => osa_chips(app, r),
        Func::Em => em_chips(app, r),
        Func::Etf => etf_chips(app, r),
        Func::Adr => adr_chips(app, r),
        Func::Fvd => fvd_chips(app, r),
        f if f.is_market() => crate::ui_mkt::chips(app, r),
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
        Func::Ovdv => ovdv_body(app, r, w, h),
        Func::Osa => osa_body(app, r, w, h),
        Func::Em => em_body(app, r, w, h),
        Func::Etf => etf_body(app, r, w, h),
        Func::Adr => adr_body(app, r, w, h),
        Func::Fvd => fvd_body(app, r, w, h),
        f if f.is_market() => crate::ui_mkt::body(app, r, w, h),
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
    let tag = quotes_tag(app, r);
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
    if let Some(n) = rows.iter().filter(|x| x.near).min_by(|a, b| (a.k - pr.s).abs().total_cmp(&(b.k - pr.s).abs())) {
        crate::explain::set_worked("F*", || format!("{}\n↳ one strike; F* = the median over near strikes", crate::explain::fwd_line(&crate::ui_opt::strike(n.k), &px(n.cm), &px(n.pm), (pr.r * pr.t).exp(), &px(n.k + (n.cm - n.pm) * (pr.r * pr.t).exp()))));
    }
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
        let mut t = Ln::new().tag(crate::mouse::Hit::Exp(i as i32 - r.exp_i as i32)).s(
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
        let mut t = Ln::new().tag(crate::mouse::Hit::Exp(*i as i32 - r.exp_i as i32)).s(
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

// ---------------------------------------------------------------- OVDV (rv/ovdv.py)

/// Call deltas: 10Δ put side ... ATM ... 10Δ call.
const DELTAS: [f64; 13] = [0.90, 0.85, 0.80, 0.75, 0.70, 0.60, 0.50, 0.40, 0.30, 0.25, 0.20, 0.15, 0.10];
const DELTA_LABELS: [&str; 13] = ["10Δp", "15Δp", "20Δp", "25Δp", "30Δp", "40Δp", "ATM", "40Δc", "30Δc", "25Δc", "20Δc", "15Δc", "10Δc"];

fn money_cols() -> Vec<f64> {
    (-25..=25).step_by(5).map(|x| x as f64 / 100.0).collect()
}

/// Expiries 2 to 400 days out, at most 14.
pub fn ovdv_picks(r: &Research, today: chrono::NaiveDate) -> Vec<usize> {
    (0..r.expiries.len()).filter(|&i| (2..=400).contains(&(r.expiries[i] - today).num_days())).take(14).collect()
}

fn chain_at<'a>(app: &'a App, r: &Research, i: usize) -> Option<&'a Chain> {
    r.chain(&app.opt, i).0
}

fn otm_points(ch: &Chain) -> Vec<(f64, f64)> {
    O::smile_curve(ch).into_iter().map(|(k, v, _)| (k, v)).collect()
}

fn ovdv_chips(app: &App, r: &Research) -> Vec<Ln> {
    let mut items = vec![];
    let sec = &app.all[r.sec];
    if (sec.has_quote || app.demo) && sec.last != 0.0 {
        items.push(chip("SPOT", &px(sec.last), T::TEXT));
    }
    let picks = ovdv_picks(r, app.opt_today());
    let now = Utc::now();
    let term: Vec<(i64, f64)> = picks
        .iter()
        .filter_map(|&i| chain_at(app, r, i))
        .filter_map(|ch| O::atm_iv(ch).filter(|v| *v != 0.0).map(|v| (O::dte(ch.expiry, now), v)))
        .collect();
    if let Some(cm) = (!term.is_empty()).then(|| O::constant_maturity(&term, 30)).flatten().filter(|v| *v != 0.0) {
        items.push(chip("IV30", &format!("{:.1}%", cm * 100.0), T::ACCENT));
    }
    if !picks.is_empty() {
        items.push(chip("loaded", &format!("{}/{}", term.len(), picks.len()), T::MUTED));
    }
    items.push(chip("", if r.ovdv_delta { "Δ axis" } else { "K/S axis" }, T::MUTED));
    let tag = quotes_tag(app, r);
    if !tag.is_empty() {
        items.push(chip("quotes", &tag, T::ACCENT));
    }
    items
}

/// (ATM, RR25 = 25Δ call - 25Δ put, FLY25 = wings average - ATM) from IVs at call deltas .75/.5/.25.
fn ovdv_side(v: &[Option<f64>]) -> (Option<f64>, Option<f64>, Option<f64>) {
    let (p, a, c) = (v[0], v[1], v[2]);
    let rr = match (c, p) {
        (Some(c), Some(p)) => Some(c - p),
        _ => None,
    };
    let fly = match (c, p, a) {
        (Some(c), Some(p), Some(a)) => Some((c + p) / 2.0 - a),
        _ => None,
    };
    (a, rr, fly)
}

fn ovdv_body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    if r.expiries.is_empty() {
        return vec![Ln::new(), dim(&r.exp_note)];
    }
    let today = app.opt_today();
    let lab_w = 13usize;
    let side_w = if w >= 110 { 26 } else { 0 };
    let mut cols: Vec<f64> = if r.ovdv_delta { DELTAS.to_vec() } else { money_cols() };
    if (w as i64 - lab_w as i64 - side_w as i64 - 2) / (cols.len() as i64) < 5 {
        // too narrow for every column (a Launchpad tile): the 10/25 delta wings and ATM, or every 10%
        cols = if r.ovdv_delta { vec![0.90, 0.75, 0.50, 0.25, 0.10] } else { vec![-0.2, -0.1, 0.0, 0.1, 0.2] };
    }
    let labels: Vec<String> = if r.ovdv_delta {
        cols.iter().map(|c| DELTA_LABELS[DELTAS.iter().position(|d| d == c).unwrap()].to_string()).collect()
    } else {
        cols.iter().map(|m| if *m == 0.0 { "ATM".into() } else { format!("{:+.0}%", m * 100.0) }).collect()
    };
    let cw = ((w as i64 - lab_w as i64 - side_w as i64 - 2).div_euclid(cols.len() as i64)).clamp(4, 9) as usize;
    let picks = ovdv_picks(r, today);
    let mut grid: Vec<(usize, Option<Vec<Option<f64>>>, Vec<Option<f64>>)> = vec![];
    for &i in &picks {
        match chain_at(app, r, i) {
            None => grid.push((i, None, vec![])),
            Some(ch) => {
                let pts = otm_points(ch);
                let vals = M::surface_row(&pts, ch.spot, ch.t, ch.r, ch.q, &cols, r.ovdv_delta);
                let side = M::surface_row(&pts, ch.spot, ch.t, ch.r, ch.q, &[0.75, 0.5, 0.25], true);
                grid.push((i, Some(vals), side));
            }
        }
    }
    let allv: Vec<f64> = grid.iter().filter_map(|g| g.1.as_ref()).flatten().flatten().copied().filter(|v| *v != 0.0).collect();
    let (lo, hi) = if allv.is_empty() { (0.2, 0.6) } else { (crate::model::min(&allv), crate::model::max(&allv)) };
    let mut out = vec![Ln::new()];
    let mut hdr = Ln::new().s(" ".repeat(lab_w), Style::new());
    for lab in &labels {
        hdr.push(center(lab, cw), fg(if lab == "ATM" { T::ACCENT } else { T::DIM }));
    }
    if side_w > 0 {
        hdr.push(format!("   {}{}{}", rj("ATM", 6), rj("RR25", 8), rj("FLY25", 8)), fg(T::DIM));
    }
    out.push(hdr);
    let row_h = if cw >= 6 { ((h as i64 - 6).div_euclid(grid.len().max(1) as i64)).clamp(1, 3) as usize } else { 1 };
    let mid = row_h / 2;
    let sel_row = r.ovdv_row.min(grid.len().saturating_sub(1));
    let e_exp = app.opt.em_post.get(&r.ysym).copied();
    for (n, (i, vals, side)) in grid.iter().enumerate() {
        let sel = n == sel_row;
        let d = r.expiries[*i];
        let dte = (d - today).num_days();
        for sub in 0..row_h {
            let mut t = Ln::new().tag(crate::mouse::Hit::Step(n as i32 - sel_row as i32));
            let lab = if sub == mid { format!("{}{}", short_date(d), rj(&format!("{dte}d"), 5)) } else { String::new() };
            t.push(
                format!("{}{}", if sel && sub == mid { "▸" } else { " " }, lj(&lab, lab_w - 2)),
                st(Some(if sel { T::ACCENT } else { T::MUTED }), None, sel),
            );
            t.push(if e_exp == Some(d) && sub == mid { "ᴱ" } else { " " }, fg(T::ACCENT));
            match vals {
                None => t.push(lj(if sub == mid { "loading…" } else { "" }, cw * cols.len()), fg(T::DIM)),
                Some(vals) => {
                    for (c, v) in vals.iter().enumerate() {
                        let Some(v) = v else {
                            t.push(center(if sub == mid { "·" } else { " " }, cw), fg(GUIDE));
                            continue;
                        };
                        let txt = if sub == mid { format!("{:.0}", v * 100.0) } else { String::new() };
                        let atm_col = cols[c] == 0.5 || cols[c] == 0.0;
                        t.push(center(&txt, cw), st(Some(if atm_col { T::ACCENT } else { T::TEXT }), Some(heat(*v, lo, hi)), atm_col || sel));
                    }
                }
            }
            if side_w > 0 && vals.is_some() && sub == mid {
                let (atm, rr, fly) = ovdv_side(side);
                let a = atm.filter(|v| *v != 0.0).map(|v| format!("{:.1}", v * 100.0)).unwrap_or("·".into());
                if let (true, Some(p), Some(c)) = (sel, side[0], side[2]) {
                    // the grid's 25Δ cells and ATM column as shown
                    let (c, p) = (format!("{:.0}", c * 100.0), format!("{:.0}", p * 100.0));
                    let (rs, fs) = (signed(rr.map(|x| x * 100.0), 1), signed(fly.map(|x| x * 100.0), 1));
                    crate::explain::set_worked("RR25", || crate::explain::rr_line(&c, &p, &rs));
                    crate::explain::set_worked("FLY25", || crate::explain::fly_line(&c, &p, &a, &fs));
                }
                t.push(format!("   {}", rj(&a, 6)), fg(if sel { T::ACCENT } else { T::TEXT }));
                let rc = match rr {
                    None => T::TEXT,
                    Some(x) if x < 0.0 => T::PUT,
                    _ => T::CALL,
                };
                t.push(rj(&signed(rr.map(|x| x * 100.0), 1), 8), fg(rc));
                t.push(rj(&signed(fly.map(|x| x * 100.0), 1), 8), fg(T::MUTED));
            }
            out.push(t);
        }
    }
    let mut key = Ln::new().s(" ".repeat(lab_w), Style::new());
    for j in 0..24 {
        key.push(" ", st(None, Some(heat(lo + (hi - lo) * j as f64 / 23.0, lo, hi)), false));
    }
    key.push(format!("  {:.0}% → {:.0}%", lo * 100.0, hi * 100.0), fg(T::DIM));
    out.push(Ln::new());
    out.push(key);
    out
}

// ---------------------------------------------------------------- OSA (rv/osa.py)

const HORIZONS: [&str; 3] = ["now", "+1w", "expiry"];
const VOL_MOVES: [f64; 7] = [-0.10, -0.05, -0.02, 0.0, 0.02, 0.05, 0.10];
const OSA_PLACEHOLDER: &str = "position:  +1 215C 20NOV, -1 230C 20NOV, +100 S   (e to edit, ⏎ apply)";

fn spot_moves() -> Vec<f64> {
    (0..=10).map(|j| (10 - 2 * j) as f64 / 100.0).collect()
}

/// ±1.2k style: whole dollars, k from 10,000, M from a million.
pub fn money(v: f64) -> String {
    let a = v.abs();
    let s = if a >= 1e6 {
        format!("{:.1}M", a / 1e6)
    } else if a >= 1e4 {
        format!("{:.1}k", a / 1e3)
    } else {
        crate::model::num(a, 0, true)
    };
    format!("{}{s}", if v < 0.0 { "−" } else if v > 0.0 { "+" } else { "" })
}

/// Python's f"{v:+,.{dp}f}".
fn signed_commas(v: f64, dp: usize) -> String {
    let s = format!("{v:+.dp$}");
    let (sign, rest) = s.split_at(1);
    let (int, frac) = rest.split_once('.').map(|(a, b)| (a, format!(".{b}"))).unwrap_or((rest, String::new()));
    let n = int.len();
    let mut o = String::from(sign);
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (n - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o + &frac
}

fn osa_default_expiry(r: &Research, today: chrono::NaiveDate) -> Option<usize> {
    if r.expiries.is_empty() {
        return None;
    }
    Some(r.expiries.iter().position(|d| (*d - today).num_days() >= 20).unwrap_or(r.expiries.len() - 1))
}

fn store_chain<'a>(store: &'a crate::research::OptStore, r: &Research, d: chrono::NaiveDate) -> Option<&'a Chain> {
    store.chains.get(&(r.symbol.clone(), d)).and_then(|s| s.chain.as_ref())
}

/// The position in force: what was applied, else long the ATM straddle on the first ~month expiry.
pub fn osa_text(store: &crate::research::OptStore, r: &Research, today: chrono::NaiveDate) -> String {
    if let Some(t) = &r.osa_text {
        return t.clone();
    }
    let Some(i) = osa_default_expiry(r, today) else { return String::new() };
    let d = r.expiries[i];
    match store_chain(store, r, d).filter(|c| !c.rows.is_empty()) {
        Some(ch) => {
            let k = ch.rows[O::atm_index(ch)].strike;
            format!("+1 {} STRADDLE {}", crate::expr::fmt_g(k), d.format("%d%b").to_string().to_uppercase())
        }
        None => String::new(),
    }
}

fn osa_parsed(app: &App, r: &Research) -> (Vec<M::PosLeg>, Vec<String>) {
    let today = app.opt_today();
    let Some(di) = osa_default_expiry(r, today) else { return (vec![], vec![]) };
    let iso: Vec<String> = r.expiries.iter().map(|d| d.to_string()).collect();
    M::parse_position(&osa_text(&app.opt, r, today), &iso, &iso[di])
}

/// Expiry indices OSA needs: the default one and every leg's.
pub fn osa_expiries(app: &App, r: &Research) -> Vec<usize> {
    let mut out: Vec<usize> = osa_default_expiry(r, app.opt_today()).into_iter().collect();
    for g in osa_parsed(app, r).0 {
        if let Some(i) = r.expiries.iter().position(|d| d.to_string() == g.expiry)
            && !out.contains(&i)
        {
            out.push(i);
        }
    }
    out
}

fn osa_note(app: &App, r: &Research) -> String {
    if r.expiries.is_empty() {
        return r.exp_note.clone();
    }
    let (legs, bad) = osa_parsed(app, r);
    if !bad.is_empty() {
        return format!("not understood: {}", bad.join(" "));
    }
    if !legs.is_empty() || osa_text(&app.opt, r, app.opt_today()).is_empty() { "loading chains…".into() } else { "type a position (e)".into() }
}

struct Book {
    legs: Vec<M::Leg>,
    s: f64,
    r: f64,
    q: f64,
    rows: Vec<(String, usize, Option<f64>)>,
}

/// Legs priced off their chains, once every chain is in.
fn osa_book(app: &App, r: &Research) -> Option<Book> {
    let (pos, bad) = osa_parsed(app, r);
    if pos.is_empty() || !bad.is_empty() {
        return None;
    }
    let mut b = Book { legs: vec![], s: 0.0, r: 0.0, q: 0.0, rows: vec![] };
    let mut have = false;
    for g in &pos {
        if g.kind == 'S' {
            b.legs.push(M::Leg { qty: g.qty, kind: 'S', k: 0.0, t: 0.0, iv: 0.0, mult: 1.0 });
            b.rows.push(("shares".into(), b.legs.len() - 1, None));
            continue;
        }
        let d = r.expiries.iter().find(|d| d.to_string() == g.expiry)?;
        let ch = store_chain(&app.opt, r, *d)?;
        (b.s, b.r, b.q, have) = (ch.spot, ch.r, ch.q, true);
        let row = ch.rows.iter().find(|x| (x.strike - g.k).abs() < 1e-9);
        let leg = row.and_then(|x| x.leg(g.kind == 'C'));
        let iv = leg.and_then(|l| l.iv).filter(|v| *v != 0.0).or(O::atm_iv(ch).filter(|v| *v != 0.0)).unwrap_or(0.4);
        let mid = leg.and_then(|l| l.mid());
        b.legs.push(M::Leg { qty: g.qty, kind: g.kind, k: g.k, t: ch.t, iv, mult: 100.0 });
        let lab = format!("{}{} {}{}", crate::expr::fmt_g(g.k), g.kind, short_date(*d), if row.is_some() { "" } else { " (no strike)" });
        b.rows.push((lab, b.legs.len() - 1, mid));
    }
    if !have {
        let sec = &app.all[r.sec];
        b.s = if (sec.has_quote || app.demo) && sec.last != 0.0 { sec.last } else { 100.0 };
        (b.r, b.q) = (0.04, 0.0);
    }
    Some(b)
}

fn horizon_years(r: &Research, legs: &[M::Leg]) -> f64 {
    match HORIZONS[r.osa_h] {
        "now" => 0.0,
        "+1w" => 7.0 / 365.0,
        _ => legs.iter().filter(|g| g.kind != 'S').map(|g| g.t).fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.min(t)))).unwrap_or(0.0),
    }
}

fn osa_chips(app: &App, r: &Research) -> Vec<Ln> {
    let mut items = vec![];
    if let Some(b) = osa_book(app, r) {
        let g = M::net_greeks(&b.legs, b.s, b.r, b.q);
        let cost: f64 = b.legs.iter().map(|x| M::leg_value(x, b.s, b.r, b.q, 0.0, 0.0)).sum();
        let (ds, dd) = (signed_commas(g.delta, 0), money(g.dollar_delta));
        crate::explain::set_worked("$Δ", || crate::explain::dollar_delta_line(&ds, &px(b.s), &dd));
        items.push(chip("Δ", &format!("{ds} sh"), T::TEXT));
        items.push(chip("$Δ", &dd, T::TEXT));
        items.push(chip("Γ", &signed_commas(g.gamma, 1), T::TEXT));
        items.push(chip("vega", &format!("{}/pt", money(g.vega)), T::ACCENT));
        items.push(chip("θ", &format!("{}/d", money(g.theta)), if g.theta < 0.0 { RICH } else { CHEAP }));
        items.push(chip("cost", &money(cost), T::MUTED));
    }
    let tag = quotes_tag(app, r);
    if !tag.is_empty() {
        items.push(chip("quotes", &tag, T::ACCENT));
    }
    items
}

fn osa_input_line(app: &App, r: &Research, w: usize) -> Ln {
    let bg = if r.osa_edit { T::SELECT_BG } else { T::RAISED };
    let shown = if r.osa_edit || !r.osa_input.is_empty() { r.osa_input.clone() } else { osa_text(&app.opt, r, app.opt_today()) };
    let mut t = Ln::new().s(" ", st(None, Some(bg), false));
    if shown.is_empty() && !r.osa_edit {
        t.push(OSA_PLACEHOLDER, st(Some(T::DIM), Some(bg), false));
    } else {
        t.push(shown, st(Some(T::TEXT), Some(bg), false));
    }
    if r.osa_edit {
        t.push(" ", st(Some(T::BG), Some(T::ACCENT), false));
    }
    let pad = w.saturating_sub(t.width());
    t.push(" ".repeat(pad), st(None, Some(bg), false));
    t
}

fn osa_body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let mut out = vec![osa_input_line(app, r, w), Ln::new()];
    let gh = h.saturating_sub(2);
    let Some(b) = osa_book(app, r) else {
        out.push(dim(&osa_note(app, r)));
        return out;
    };
    let dt = horizon_years(r, &b.legs);
    let moves = spot_moves();
    // narrow (a Launchpad tile): five vol columns instead of seven
    let vols: Vec<f64> = if (w as i64 - 11) / 8 < 8 { vec![-0.10, -0.05, 0.0, 0.05, 0.10] } else { VOL_MOVES.to_vec() };
    let grid = M::scenario_grid(&b.legs, b.s, b.r, b.q, &moves, &vols, dt);
    let start = out.len();
    for (lab, li, mid) in &b.rows {
        let g = &b.legs[*li];
        let mut t = Ln::new().s(
            rj(&format!("  {}{} ", if g.qty >= 0.0 { "+" } else { "" }, crate::expr::fmt_g(g.qty)), 8),
            st(Some(if g.qty > 0.0 { CHEAP } else { RICH }), None, true),
        );
        t.push(lj(lab, 22), fg(T::TEXT));
        if g.kind != 'S' {
            t.push(rj(&format!("IV {:.1}  ", g.iv * 100.0), 10), fg(T::MUTED));
            t.push(format!("mid {}", px_opt(*mid)), fg(T::DIM));
        }
        out.push(t);
    }
    out.push(Ln::new());
    let lab_w = 9usize;
    let cw = ((w as i64 - 11).div_euclid(vols.len() as i64 + 1)).clamp(8, 12) as usize;
    let mx = grid.iter().flatten().map(|v| v.abs()).fold(1.0, f64::max);
    let mut hdr = Ln::new().s(" ".repeat(lab_w), Style::new());
    for &dv in &vols {
        let lab = if dv != 0.0 { format!("{:+.0} vol", dv * 100.0) } else { "vol =".into() };
        hdr.push(rj(&lab, cw), fg(if dv == 0.0 { T::ACCENT } else { T::DIM }));
    }
    hdr.push(format!("   at {}", HORIZONS[r.osa_h]), fg(T::ACCENT));
    out.push(hdr);
    for (i, m) in moves.iter().enumerate() {
        let lab = if *m != 0.0 { format!("{:+.0}%", m * 100.0) } else { "spot".into() };
        let mut t = Ln::new().s(rj(&lab, lab_w - 1) + " ", fg(if *m == 0.0 { T::ACCENT } else { T::DIM }));
        for (j, v) in grid[i].iter().enumerate() {
            let centre = *m == 0.0 && vols[j] == 0.0;
            t.push(rj(&money(*v), cw), st(Some(if v.abs() > mx * 0.05 { T::TEXT } else { T::MUTED }), tint(*v, mx), centre));
        }
        t.push(format!("  {}", px(b.s * (1.0 + m))), fg(T::DIM));
        out.push(t);
    }
    out.push(Ln::new());
    let room = gh as i64 - (out.len() - start) as i64 - 1;
    if room >= 5 {
        out.extend(osa_curve(r, &b, dt, w, room as usize));
    }
    out
}

/// P&L across spot -15%..+15%: now (muted) and at the horizon (amber), zero line dashed.
fn osa_curve(r: &Research, b: &Book, dt: f64, w: usize, h: usize) -> Vec<Ln> {
    let lab_w = 9usize;
    let pw = w.saturating_sub(lab_w + 2).max(2);
    let xs: Vec<f64> = (0..pw).map(|c| -0.15 + 0.30 * c as f64 / (pw - 1) as f64).collect();
    let val = |x: f64, dt: f64| b.legs.iter().map(|g| M::leg_value(g, b.s * (1.0 + x), b.r, b.q, 0.0, dt)).sum::<f64>();
    let now = val(0.0, 0.0);
    let cur: Vec<f64> = xs.iter().map(|x| val(*x, 0.0) - now).collect();
    let hor: Vec<f64> = xs.iter().map(|x| val(*x, dt) - now).collect();
    let all = cur.iter().chain(&hor).copied().chain([0.0]);
    let (mut lo, mut hi) = all.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    let pad = if hi - lo != 0.0 { (hi - lo) * 0.08 } else { 1.0 };
    (lo, hi) = (lo - pad, hi + pad);
    let ph = h - 1;
    let py = (2 * ph) as i64;
    let pix = |v: f64| -> i64 { (py - 1 - ((v - lo) / (hi - lo) * (py - 1) as f64).round_ties_even() as i64).clamp(0, py - 1) };
    let mut cells: std::collections::HashMap<(usize, i64), Color> = std::collections::HashMap::new();
    for (series, colour) in [(&cur, T::MUTED), (&hor, T::ACCENT)] {
        let mut prev: Option<i64> = None;
        for (c, v) in series.iter().enumerate() {
            let p = pix(*v);
            let (a, bb) = match prev {
                None => (p, p),
                Some(q) => (p.min(q), p.max(q)),
            };
            for y in a..=bb {
                cells.insert((c, y), colour);
            }
            prev = Some(p);
        }
    }
    let zr = pix(0.0) / 2;
    let sc = (0.15 / 0.30 * (pw - 1) as f64).round_ties_even() as usize;
    let mut out = vec![
        Ln::new().s(" ".repeat(lab_w), Style::new()).s("━ now  ", fg(T::MUTED)).s(format!("━ at {}", HORIZONS[r.osa_h]), fg(T::ACCENT)),
    ];
    for row in 0..ph {
        let lab = if row == 0 {
            money(hi)
        } else if row == ph - 1 {
            money(lo)
        } else if row as i64 == zr {
            "0".into()
        } else {
            String::new()
        };
        let mut t = Ln::new().s(rj(&lab, lab_w - 1) + " ", fg(T::DIM));
        for c in 0..pw {
            let (a, bb) = (cells.get(&(c, 2 * row as i64)).copied(), cells.get(&(c, 2 * row as i64 + 1)).copied());
            match (a, bb) {
                (Some(a), Some(b2)) if a == b2 => t.push("█", fg(a)),
                (Some(a), Some(b2)) => t.push("▀", st(Some(a), Some(b2), false)),
                (Some(a), None) => t.push("▀", fg(a)),
                (None, Some(b2)) => t.push("▄", fg(b2)),
                _ if c == sc => t.push("│", fg(GUIDE)),
                _ if row as i64 == zr => t.push("╌", fg(GUIDE)),
                _ => t.push(" ", Style::new()),
            }
        }
        out.push(t);
    }
    let half = pw / 2;
    out.push(
        Ln::new()
            .s(" ".repeat(lab_w), Style::new())
            .s(format!("{}spot{}   ", lj("−15%", half.saturating_sub(2)), rj("+15%", (pw - half).saturating_sub(2))), fg(T::DIM)),
    );
    out
}

// ---------------------------------------------------------------- EM (rv/em.py)

use crate::rvdata::Em;

/// Yahoo symbols of the equities on the watchlist (EM's earnings calendar).
pub fn em_names(app: &App) -> Vec<String> {
    app.watch
        .iter()
        .map(|&i| &app.all[i])
        .filter(|s| s.kind == crate::model::Kind::Equity)
        .map(|s| if s.yahoo.is_empty() { s.ticker.clone() } else { s.yahoo.clone() })
        .collect()
}

fn em_blob<'a>(app: &'a App, key: &str) -> Option<&'a Em> {
    match app.opt.fund.get(key)?.blob.as_ref()? {
        crate::fund::Blob::Em(e) => Some(e),
        _ => None,
    }
}

pub struct CalRow {
    pub sym: String,
    pub date: chrono::NaiveDate,
    pub days: i64,
    pub amc: bool,
    pub mv: Option<f64>,
    pub avg: Option<f64>,
}

/// Upcoming prints across the watchlist, soonest first.
/// Days count from the local date ("in 2d" is how far away it is here), as the Python app.
pub fn em_calendar(app: &App) -> Vec<CalRow> {
    let today = chrono::Local::now().date_naive();
    let mut out: Vec<CalRow> = em_names(app)
        .iter()
        .filter_map(|n| {
            let a = em_blob(app, &format!("EM:{n}"))?;
            let nx = a.next.as_ref()?;
            let avg = (!a.past.is_empty()).then(|| a.past.iter().map(|p| p.1.abs()).sum::<f64>() / a.past.len() as f64);
            Some(CalRow { sym: n.replace(".AX", ""), date: nx.date, days: (nx.date - today).num_days(), amc: nx.amc, mv: a.ev_move.or(a.mv), avg })
        })
        .collect();
    out.sort_by_key(|r| r.date);
    out
}

fn em_pending(app: &App) -> usize {
    em_names(app).iter().filter(|n| !app.opt.fund.contains_key(&format!("EM:{n}"))).count()
}

fn pct1(v: Option<f64>) -> String {
    v.map(|v| format!("{:+.1}%", v * 100.0).replace('-', "−")).unwrap_or("–".into())
}

fn em_chips(app: &App, r: &Research) -> Vec<Ln> {
    let mut items = vec![];
    let a = match r.fund(&app.opt).0 {
        Some(crate::fund::Blob::Em(e)) => Some(e),
        _ => None,
    };
    if let Some(nx) = a.and_then(|a| a.next.as_ref()) {
        let when = if nx.guess_time { "time tbc" } else if nx.amc { "after close" } else { "before open" };
        items.push(chip("EARNINGS", &format!("{} {when}", nx.date.format("%a %d %b")), T::ACCENT));
        items.push(chip("in", &format!("{}d", (nx.date - chrono::Local::now().date_naive()).num_days()), T::TEXT));
    }
    if let Some(m) = a.and_then(|a| a.mv).filter(|m| *m != 0.0) {
        items.push(chip("IMPLIED", &format!("±{:.1}%", m * 100.0), T::ACCENT));
    }
    let tag = quotes_tag(app, r);
    if !tag.is_empty() {
        items.push(chip("quotes", &tag, T::ACCENT));
    }
    items
}

fn em_body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let (blob, note) = r.fund(&app.opt);
    let a = match blob {
        Some(crate::fund::Blob::Em(e)) => Some(e),
        _ => None,
    };
    let err = a.is_none() && !note.is_empty() && note != "loading…";
    let right_w = if w >= 150 { 50 } else { 0 };
    let lw = w - right_w - if right_w > 0 { 3 } else { 0 };
    let cal_h = if right_w > 0 { 0 } else { (h as i64 - 20).clamp(0, 12) as usize };
    let left = em_main(a, err, lw, h - if cal_h > 0 { cal_h + 1 } else { 0 });
    if right_w > 0 {
        return side_by_side(left, em_cal_lines(app, r, right_w, h), lw, 3);
    }
    if cal_h >= 4 {
        let mut l: Vec<Ln> = left.into_iter().take(h - cal_h - 1).collect();
        l.push(Ln::new().s("─".repeat(w), fg(GUIDE)));
        l.extend(em_cal_lines(app, r, w, cal_h));
        return l;
    }
    left
}

fn em_main(a: Option<&Em>, err: bool, w: usize, h: usize) -> Vec<Ln> {
    let Some(a) = a else {
        return vec![Ln::new(), dim(if err { "no data" } else { "loading earnings, closes and chains…" })];
    };
    let mut out = vec![Ln::new()];
    if a.next.is_none() {
        out.push(dim("no upcoming earnings date on Yahoo"));
    }
    match (a.mv.filter(|m| *m != 0.0), a.spot.filter(|s| *s != 0.0)) {
        (Some(mv), Some(spot)) => {
            if let Some(st) = a.straddle {
                crate::explain::set_worked("IMPLIED", || crate::explain::straddle_line(&px(st), &px(spot), &format!("±{:.1}%", mv * 100.0)));
            }
            let post = a.post.map(|d| d.format("%m-%d").to_string()).unwrap_or_default();
            let dte = a.post_dte.map(|d| d.to_string()).unwrap_or_default();
            out.push(
                Ln::new()
                    .s("  ±", fg(T::ACCENT))
                    .s(format!("{:.1}%", mv * 100.0), st(Some(T::ACCENT), None, true))
                    .s("  implied by the ", fg(T::DIM))
                    .s(format!("{} straddle {}", px_opt(a.k), px_opt(a.straddle)), fg(T::TEXT))
                    .s(format!("  ·  {post} expiry {dte}d"), fg(T::MUTED)),
            );
            let mut t = Ln::new()
                .s("  range ", fg(T::DIM))
                .s(px(spot * (1.0 - mv)), fg(CHEAP))
                .s(" ─── ", fg(T::DIM))
                .s(px(spot), st(Some(T::TEXT), None, true))
                .s(" ─── ", fg(T::DIM))
                .s(px(spot * (1.0 + mv)), fg(RICH));
            if let Some(ev) = a.ev_move.filter(|e| *e != 0.0) {
                t.push("     event-only ", fg(T::DIM));
                t.push(format!("±{:.1}%", ev * 100.0), st(Some(T::TEXT), None, true));
                let ivs = |v: Option<f64>| v.map(|v| format!("{:.0}", v * 100.0)).unwrap_or("–".into());
                t.push(format!("  (IV {} vs {} pre)", ivs(a.iv_post), ivs(a.iv_pre)), fg(T::DIM));
            }
            out.push(t);
        }
        _ if a.next.is_some() => out.push(dim("no options straddle for the post-earnings expiry")),
        _ => {}
    }
    let past: Vec<&(crate::rvdata::EarnRow, f64)> = a.past.iter().rev().collect();
    out.push(Ln::new());
    if past.is_empty() {
        out.push(dim("no past reactions"));
        return out;
    }
    let basis = a.ev_move.filter(|e| *e != 0.0).or(a.mv.filter(|m| *m != 0.0));
    let moves: Vec<f64> = past.iter().map(|p| p.1).collect();
    let stats = M::move_stats(&moves, basis);
    let mean = stats.mean_abs.unwrap_or(0.0);
    let mut t = Ln::new()
        .s(format!("  LAST {} PRINTS", past.len()), st(Some(T::MUTED), None, true))
        .s("   avg |move| ", fg(T::DIM))
        .s(format!("{:.1}%", mean * 100.0), st(Some(T::TEXT), None, true));
    if let Some(b) = basis {
        t.push(format!("   beat {} ", if a.ev_move.is_some_and(|e| e != 0.0) { "event-only" } else { "implied" }), fg(T::DIM));
        t.push(format!("{}/{}", stats.beat, stats.n), st(Some(T::ACCENT), None, true));
        let ratio = mean / b;
        t.push("   realised/implied ", fg(T::DIM));
        let c = if ratio > 1.05 { CHEAP } else if ratio < 0.85 { RICH } else { T::TEXT };
        t.push(format!("{ratio:.2}×"), st(Some(c), None, true));
    }
    out.push(t);
    out.push(Ln::new());
    let room = (h as i64 - out.len() as i64 - 3).max(6) as usize;
    out.extend(em_bars(&past, basis, w, room));
    out
}

/// One column per print: up green, down red, amber guides at ± the implied move.
fn em_bars(past: &[&(crate::rvdata::EarnRow, f64)], mv: Option<f64>, w: usize, h: usize) -> Vec<Ln> {
    let n = past.len();
    let lab_w = 7usize;
    let col_w = ((w as i64 - lab_w as i64 - 2).div_euclid(n as i64)).clamp(3, 16) as usize;
    let bar_w = (col_w as i64 - 2).clamp(1, 6) as usize;
    let scale = past.iter().map(|p| p.1.abs()).chain([mv.unwrap_or(0.0), 0.01]).fold(f64::MIN, f64::max) * 1.05;
    let mut ph = h as i64 - 2;
    ph -= 1 - ph.rem_euclid(2); // odd: the zero line in the middle
    let ph = ph.max(1);
    let half = ph / 2;
    let guide = mv.filter(|m| *m != 0.0).map(|m| (m / scale * half as f64).round_ties_even() as i64).filter(|g| *g != 0);
    let mut rows = vec![];
    for r in 0..ph {
        let level = half - r;
        let lab = match (guide, mv) {
            (Some(g), Some(m)) if level == g => format!("+{:.1}", m * 100.0),
            (Some(g), Some(m)) if level == -g => format!("−{:.1}", m * 100.0),
            _ if level == 0 => "0".into(),
            _ => String::new(),
        };
        let mut t = Ln::new().s(rj(&lab, lab_w - 1) + " ", fg(if !lab.is_empty() && lab != "0" { T::ACCENT } else { T::DIM }));
        let edge = if level == 0 { "─" } else { " " };
        for p in past {
            let v = p.1 / scale * half as f64;
            let up = v >= 0.0;
            let lv = level as f64;
            let filled = if up { 0.0 < lv && lv <= v + 0.5 } else { v - 0.5 <= lv && lv < 0.0 };
            let gl = guide.is_some_and(|g| level.abs() == g) && !filled;
            let mut cell = if filled { "█".repeat(bar_w) } else { edge.repeat(bar_w) };
            let colr = if filled {
                if up { T::UP } else { T::DOWN }
            } else if gl {
                lerp(T::ACCENT, T::PANEL, 0.4)
            } else {
                GUIDE
            };
            if gl {
                cell = "╌".repeat(bar_w);
            }
            let lpad = (col_w - bar_w) / 2;
            t.push(edge.repeat(lpad), fg(GUIDE));
            t.push(cell, fg(colr));
            t.push(edge.repeat(col_w - bar_w - lpad), fg(GUIDE));
        }
        rows.push(t);
    }
    let mut vals = Ln::new().s(" ".repeat(lab_w), Style::new());
    let mut dates = Ln::new().s(" ".repeat(lab_w), Style::new());
    for p in past {
        let beat = mv.is_some_and(|m| p.1.abs() > m);
        let v: String = center(&pct1(Some(p.1)), col_w).chars().take(col_w).collect();
        vals.push(v, st(Some(if beat { T::TEXT } else { T::MUTED }), None, beat));
        let d: String = center(&p.0.date.format("%b%y").to_string(), col_w).chars().take(col_w).collect();
        dates.push(d, fg(T::DIM));
    }
    rows.push(vals);
    rows.push(dates);
    rows
}

fn em_cal_lines(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let mut out = vec![Ln::new().s(" WATCHLIST EARNINGS", st(Some(T::MUTED), None, true))];
    let rows = em_calendar(app);
    let pending = em_pending(app);
    if rows.is_empty() {
        out.push(dim(if pending > 0 { "loading…" } else { "no upcoming dates" }));
        return out;
    }
    let bar_w = (w as i64 - 30).clamp(6, 40) as usize;
    out.push(
        Ln::new()
            .s(format!("  {}{}{}  ", lj("", 6), lj("date", 8), rj("in", 4)), fg(T::DIM))
            .s("━ event move", fg(T::ACCENT))
            .s(format!("{}{}", lj("  ┃ avg past", bar_w.saturating_sub(12)), rj("%", 6)), fg(T::DIM)),
    );
    let mx = rows.iter().flat_map(|r| [r.mv.unwrap_or(0.0), r.avg.unwrap_or(0.0)]).fold(0.02, f64::max);
    let sel_i = r.em_cal.min(rows.len() - 1);
    for (i, row) in rows.iter().take((h as i64 - 3).max(1) as usize).enumerate() {
        let sel = i == sel_i;
        let bg = sel.then_some(T::SELECT_BG);
        let mut t = Ln::new()
            .tag(crate::mouse::Hit::Step(i as i32 - sel_i as i32))
            .s(if sel { "▸ " } else { "  " }, st(Some(T::ACCENT), bg, false))
            .s(lj(&row.sym.chars().take(6).collect::<String>(), 6), st(Some(if sel { T::ACCENT } else { T::TEXT }), bg, true))
            .s(lj(&row.date.format("%a %d").to_string(), 8), st(Some(T::MUTED), bg, false))
            .s(format!("{}{} ", rj(&format!("{}d", row.days), 4), if row.amc { "ᴬ" } else { "ᴮ" }), st(Some(T::DIM), bg, false));
        let mut cells = vec![" "; bar_w];
        let mut sty = vec![st(None, bg, false); bar_w];
        if let Some(mv) = row.mv.filter(|m| *m != 0.0) {
            let n = ((mv / mx * (bar_w - 1) as f64).round_ties_even() as usize).max(1);
            for j in 0..n.min(bar_w) {
                cells[j] = "━";
                sty[j] = st(Some(T::ACCENT), bg, false);
            }
        }
        if let Some(avg) = row.avg.filter(|a| *a != 0.0) {
            let j = ((avg / mx * (bar_w - 1) as f64).round_ties_even() as usize).min(bar_w - 1);
            cells[j] = "┃";
            sty[j] = st(Some(T::TEXT), bg, true);
        }
        for (g, s2) in cells.iter().zip(&sty) {
            t.push(*g, *s2);
        }
        let mv = row.mv.filter(|m| *m != 0.0);
        t.push(rj(&mv.map(|m| format!("{:.1}", m * 100.0)).unwrap_or("·".into()), 6), st(Some(if mv.is_some() { T::ACCENT } else { T::DIM }), bg, mv.is_some()));
        out.push(t);
    }
    if pending > 0 {
        out.push(Ln::new().s(format!("  +{pending} loading"), fg(T::DIM)));
    }
    out
}

// ---------------------------------------------------------------- ETF (rv/etf.py)

use crate::rvdata::{EtfRow, Holdings};
use std::collections::HashMap;

pub const ETF_GROUPS: [(&str, &[&str]); 5] = [
    ("US EQUITY", &["SPY", "QQQ", "IWM", "DIA"]),
    ("SECTOR", &["XLF", "XLK", "XLE", "SMH", "XLU"]),
    ("CREDIT & RATES", &["HYG", "JNK", "LQD", "TLT", "EMB", "BKLN"]),
    ("INTL & COMMOD", &["EEM", "EWJ", "FXI", "GLD"]),
    ("ASX", &["STW.AX", "IOZ.AX", "VAS.AX", "VGS.AX"]),
];

/// Funds whose NAV is struck away from the US close: the "premium" is mostly the move since the strike.
fn etf_async(s: &str) -> Option<&'static str> {
    match s {
        "EWJ" => Some("Tokyo close"),
        "FXI" => Some("HK close"),
        "EEM" => Some("Asia/EM closes"),
        "GLD" => Some("London fix"),
        "VGS.AX" => Some("overseas closes"),
        _ => None,
    }
}

fn short_name(name: &str) -> &str {
    for pre in ["State Street SPDR ", "State Street ", "SPDR ", "iShares ", "Invesco ", "VanEck ", "Vanguard "] {
        if let Some(rest) = name.strip_prefix(pre) {
            return rest;
        }
    }
    name
}

fn etf_snap<'a>(app: &'a App, r: &Research) -> (Option<&'a HashMap<String, EtfRow>>, String) {
    match r.fund(&app.opt) {
        (Some(crate::fund::Blob::EtfSnap(m)), n) => (Some(m), n),
        (_, n) => (None, n),
    }
}

fn etf_hold<'a>(app: &'a App, s: &str) -> (Option<&'a Holdings>, bool) {
    match app.opt.fund.get(&format!("ETFH:{s}")) {
        Some(slot) => match &slot.blob {
            Some(crate::fund::Blob::EtfHold(h)) => (Some(h), false),
            _ => (None, !slot.err.is_empty()),
        },
        None => (None, false),
    }
}

fn etf_groups(app: &App, r: &Research) -> Vec<(String, Vec<String>)> {
    let snap = etf_snap(app, r).0;
    let mut g: Vec<(String, Vec<String>)> = ETF_GROUPS.iter().map(|(t, l)| (t.to_string(), l.iter().map(|s| s.to_string()).collect())).collect();
    let extra: Vec<String> = r.etf_extra().into_iter().filter(|s| snap.is_none_or(|m| m.get(s).is_some_and(|d| d.nav.is_some()))).collect();
    if !extra.is_empty() {
        g.push(("LOADED".into(), extra));
    }
    g
}

pub fn etf_symbols(app: &App, r: &Research) -> Vec<String> {
    etf_groups(app, r).into_iter().flat_map(|(_, g)| g).collect()
}

pub fn etf_selected(app: &App, r: &Research) -> String {
    let syms = etf_symbols(app, r);
    if syms.contains(&r.etf_sel) { r.etf_sel.clone() } else { syms.first().cloned().unwrap_or_default() }
}

fn etf_trading(app: &App, s: &str) -> bool {
    !app.demo && crate::rvdata::is_open(s, Utc::now())
}

/// (bp, rolled-by-basket). While the fund trades, the published NAV is a day old: roll it with the
/// basket when the holdings are in, otherwise no premium.
fn etf_premium(app: &App, d: Option<&EtfRow>) -> (Option<f64>, bool) {
    let Some(d) = d else { return (None, false) };
    let (Some(nav), Some(price)) = (d.nav.filter(|v| *v != 0.0), d.price.filter(|v| *v != 0.0)) else { return (None, false) };
    if etf_trading(app, &d.symbol) {
        if let (Some(h), _) = etf_hold(app, &d.symbol) {
            let pr: Vec<(f64, f64)> = h.holdings.iter().filter_map(|(s, _, w)| h.moves.get(s).map(|m| (*w, *m))).collect();
            if !pr.is_empty() {
                let ws: Vec<f64> = pr.iter().map(|p| p.0).collect();
                let rs: Vec<f64> = pr.iter().map(|p| p.1).collect();
                return (Some(M::premium_bp(price, M::inav_proxy(nav, &ws, &rs))), true);
            }
        }
        return (None, false);
    }
    (Some(M::premium_bp(price, nav)), false)
}

fn etf_chips(app: &App, r: &Research) -> Vec<Ln> {
    let mut items = vec![];
    if let (Some(snap), _) = etf_snap(app, r) {
        let prems: Vec<(f64, String)> =
            etf_symbols(app, r).into_iter().filter(|s| etf_async(s).is_none()).filter_map(|s| etf_premium(app, snap.get(&s)).0.map(|p| (p, s))).collect();
        let lo = prems.iter().min_by(|a, b| a.partial_cmp(b).unwrap());
        let hi = prems.iter().max_by(|a, b| a.partial_cmp(b).unwrap());
        if let (Some(lo), Some(hi)) = (lo, hi) {
            items.push(chip("widest disc", &format!("{} {}bp", lo.1.replace(".AX", ""), signed(Some(lo.0), 0)), CHEAP));
            items.push(chip("prem", &format!("{} {}bp", hi.1.replace(".AX", ""), signed(Some(hi.0), 0)), RICH));
        }
    }
    let us_open = !app.demo && crate::rvdata::is_open("SPY", Utc::now());
    items.push(chip("NAV", if us_open { "rolled by basket ~" } else { "last published" }, T::MUTED));
    let tag = quotes_tag(app, r);
    if !tag.is_empty() {
        items.push(chip("quotes", &tag, T::ACCENT));
    }
    items.push(chip("", "no NAV history", T::DIM));
    items
}

fn etf_body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let (snap, note) = etf_snap(app, r);
    let Some(snap) = snap else {
        return vec![Ln::new(), dim(if !note.is_empty() && note != "loading…" { "no data" } else { "loading NAVs…" })];
    };
    let right_w = if w >= 150 { 46 } else { 0 };
    let lw = w - right_w - if right_w > 0 { 3 } else { 0 };
    let (mut rows, sel_line) = etf_table(app, r, snap, lw);
    let room_t = if right_w > 0 { h } else { (h as i64 - 9).max(10) as usize };
    if rows.len() > room_t {
        // keep the selected fund in view, header pinned
        let top = (sel_line as i64 - (room_t / 2) as i64).min(rows.len() as i64 - room_t as i64 + 1).max(1) as usize;
        let mut v = vec![rows[0].clone()];
        v.extend(rows.into_iter().skip(top).take(room_t - 1));
        rows = v;
    }
    if right_w > 0 {
        return side_by_side(rows, etf_detail(app, r, snap, right_w, h), lw, 3);
    }
    let room = h as i64 - rows.len() as i64 - 1;
    if room >= 6 {
        rows.push(Ln::new().s("─".repeat(w), fg(GUIDE)));
        rows.extend(etf_detail(app, r, snap, w, room as usize).into_iter().take(room as usize));
    }
    rows
}

fn aum_txt(a: Option<f64>) -> String {
    match a.filter(|v| *v != 0.0) {
        Some(a) if a >= 1e9 => format!("{}B", crate::model::num(a / 1e9, 0, true)),
        Some(a) => format!("{}M", crate::model::num(a / 1e6, 0, true)),
        None => "–".into(),
    }
}

/// The fund table; also the line index of the selected fund.
fn etf_table(app: &App, r: &Research, snap: &HashMap<String, EtfRow>, w: usize) -> (Vec<Ln>, usize) {
    let name_w = if w >= 130 { 24 } else if w >= 100 { 14 } else { 0 };
    let num = 9usize;
    let bar_half = ((w as i64 - 8 - name_w as i64 - 3 * num as i64 - 8 - 8 - 6).div_euclid(2)).max(4) as usize;
    let mut out = vec![
        Ln::new()
            .s(format!("  {}{}{}{}  ", lj("ETF", 8), lj("", name_w), rj("PRICE", num), rj("NAV", num)), fg(T::DIM))
            .s(format!("{} {}", rj("DISC", bar_half), lj("PREM", bar_half)), fg(T::DIM))
            .s(format!("{}{}{}", rj("bp", 8), rj("1D", 8), rj("AUM", num)), fg(T::DIM)),
    ];
    let sel = etf_selected(app, r);
    let all = etf_symbols(app, r);
    let sel_i = all.iter().position(|s| *s == sel).unwrap_or(0) as i32;
    let mut sel_line = 0;
    for (title, syms) in etf_groups(app, r) {
        let prems: Vec<f64> = syms.iter().filter_map(|s| etf_premium(app, snap.get(s)).0).collect();
        let scale = prems.iter().map(|p| p.abs()).fold(5.0, f64::max);
        out.push(Ln::new());
        out.push(Ln::new().s(format!(" {title}"), st(Some(T::MUTED), None, true)).s(format!("  ±{scale:.0}bp"), fg(T::DIM)));
        for s in &syms {
            let d = snap.get(s);
            let is_sel = *s == sel;
            if is_sel {
                sel_line = out.len();
                if let (Some(d), true) = (d, crate::explain::active()) {
                    match (etf_premium(app, Some(d)), d.price, d.nav) {
                        ((Some(_), false), Some(p), Some(n)) => {
                            let bp = signed(etf_premium(app, Some(d)).0, 1);
                            crate::explain::set_worked("bp", || crate::explain::prem_line(&s.replace(".AX", ""), &px(p), "NAV", &px(n), &bp))
                        }
                        ((Some(_), true), ..) => crate::explain::set_worked("bp", || "↳ NAV rolled forward by the basket's move today".into()),
                        _ => {}
                    }
                }
            }
            let bg = is_sel.then_some(T::SELECT_BG);
            let step = all.iter().position(|x| x == s).map_or(0, |k| k as i32 - sel_i);
            let mut t = Ln::new()
                .tag(crate::mouse::Hit::Step(step))
                .s(if is_sel { "▸ " } else { "  " }, st(Some(T::ACCENT), bg, false))
                .s(lj(&s.replace(".AX", ""), 8), st(Some(if is_sel { T::ACCENT } else { T::TEXT }), bg, true));
            if name_w > 0 {
                let n: String = short_name(d.map_or("", |d| d.name.as_str())).chars().take(name_w - 1).collect();
                t.push(lj(&n, name_w), st(Some(T::MUTED), bg, false));
            }
            let Some((d, price)) = d.and_then(|d| d.price.filter(|p| *p != 0.0).map(|p| (d, p))) else {
                t.push(rj("no data", num), st(Some(T::DIM), bg, false));
                out.push(t);
                continue;
            };
            let (prem, proxy) = etf_premium(app, Some(d));
            t.push(rj(&px(price), num), st(Some(T::TEXT), bg, false));
            t.push(rj(&px_opt(d.nav), num) + "  ", st(Some(T::MUTED), bg, false));
            match prem {
                None => {
                    t.push(" ".repeat(2 * bar_half + 1), st(None, bg, false));
                    t.push(rj("no NAV", 8), st(Some(T::DIM), bg, false));
                }
                Some(p) => {
                    t.append(dbar(p, scale, bar_half, RICH, CHEAP, true));
                    let col = if p > 0.5 { RICH } else if p < -0.5 { CHEAP } else { T::MUTED };
                    t.push(rj(&format!("{}{}", signed(Some(p), 1), if proxy { "~" } else { "" }), 7), st(Some(col), bg, true));
                    t.push(if etf_async(s).is_some() { "⧗" } else { " " }, st(Some(T::DIM), bg, false));
                }
            }
            let chg = d.prev.filter(|v| *v != 0.0).map(|p| price / p - 1.0);
            let c = match chg {
                None => T::MUTED,
                Some(x) if x >= 0.0 => T::UP,
                _ => T::DOWN,
            };
            t.push(rj(&chg.map(|x| format!("{:+.2}%", x * 100.0).replace('-', "−")).unwrap_or("–".into()), 8), st(Some(c), bg, false));
            t.push(rj(&aum_txt(d.aum), num), st(Some(T::DIM), bg, false));
            out.push(t);
        }
    }
    (out, sel_line)
}

fn etf_detail(app: &App, r: &Research, snap: &HashMap<String, EtfRow>, w: usize, h: usize) -> Vec<Ln> {
    let s = etf_selected(app, r);
    let d = snap.get(&s);
    let mut out = vec![Ln::new().s(format!(" {s} "), st(Some(T::BG), Some(T::ACCENT), true)).s("  top holdings vs the fund", fg(T::MUTED))];
    if let Some(a) = etf_async(&s) {
        out.push(Ln::new().s(format!(" ⧗ NAV struck at {a}: premium is mostly timing"), fg(T::DIM)));
    }
    let (hold, err) = etf_hold(app, &s);
    let Some(hold) = hold else {
        out.push(dim(if err { "no holdings data" } else { "loading holdings…" }));
        return out;
    };
    let (hs, mv) = (&hold.holdings, &hold.moves);
    if hs.is_empty() {
        out.push(dim("no holdings on Yahoo"));
        return out;
    }
    let wmax = hs.iter().map(|h| h.2).fold(0.0, f64::max);
    let wmax = if wmax == 0.0 { 1.0 } else { wmax };
    let bar_w = (w as i64 - 26).max(4) as usize;
    let span = (bar_w as f64 * 0.6) as usize;
    out.push(Ln::new());
    for (sym, _, wt) in hs.iter().take((h as i64 - 8).max(1) as usize) {
        let n = ((wt / wmax * bar_w as f64 * 0.6).round_ties_even() as usize).max(1);
        let m = mv.get(sym);
        out.push(
            Ln::new()
                .s(format!(" {:<8}", sym.chars().take(8).collect::<String>()), fg(T::TEXT))
                .s(format!("{:5.1}% ", wt * 100.0), fg(T::MUTED))
                .s("━".repeat(n) + &" ".repeat((span + 1).saturating_sub(n)), fg(lerp(T::ACCENT, T::PANEL, 0.4)))
                .s(rj(&m.map(|m| format!("{:+.1}%", m * 100.0).replace('-', "−")).unwrap_or("·".into()), 7), fg(match m {
                    None => T::DIM,
                    Some(x) if *x >= 0.0 => T::UP,
                    _ => T::DOWN,
                })),
        );
    }
    let priced: Vec<(f64, f64)> = hs.iter().filter_map(|(sym, _, wt)| mv.get(sym).map(|m| (*wt, *m))).collect();
    let ccy = d.map_or("", |d| d.ccy.as_str());
    if !(ccy == "USD" || ccy.is_empty()) || s.ends_with(".AX") || etf_async(&s).is_some() {
        out.push(Ln::new());
        out.push(dim("basket trades in another session/currency"));
        return out;
    }
    let cover: f64 = priced.iter().map(|p| p.0).sum();
    out.push(Ln::new());
    if priced.is_empty() {
        out.push(dim("holdings not priced (bonds/other venues)"));
        return out;
    }
    let bret = priced.iter().map(|(w, r)| w * r).sum::<f64>() / cover;
    let pct2 = |v: f64| format!("{:+.2}%", v * 100.0).replace('-', "−");
    let mut t = Ln::new().s(" basket 1D ", fg(T::DIM)).s(pct2(bret), st(Some(T::TEXT), None, true));
    if let Some(fret) = mv.get(&s) {
        t.push("  fund ", fg(T::DIM));
        t.push(pct2(*fret), st(Some(T::TEXT), None, true));
        t.push("  gap ", fg(T::DIM));
        t.push(format!("{:+.0}bp", (fret - bret) * 1e4).replace('-', "−"), fg(T::ACCENT));
    }
    out.push(t);
    out.push(Ln::new().s(format!(" covers {:.0}% of the fund", cover * 100.0), fg(T::DIM)));
    if let Some(nav) = d.and_then(|d| d.nav).filter(|v| *v != 0.0)
        && etf_trading(app, &s)
    {
        let ws: Vec<f64> = priced.iter().map(|p| p.0).collect();
        let rs: Vec<f64> = priced.iter().map(|p| p.1).collect();
        out.push(Ln::new().s(" iNAV~ ", fg(T::DIM)).s(px(M::inav_proxy(nav, &ws, &rs)), st(Some(T::ACCENT), None, true)));
    }
    out
}

// ---------------------------------------------------------------- ADR (rv/adr.py)

use crate::rvdata::AdrRow;

fn adr_rows<'a>(app: &'a App, r: &Research) -> (Option<&'a Vec<AdrRow>>, String) {
    match r.fund(&app.opt) {
        (Some(crate::fund::Blob::Adr(v)), n) => (Some(v), n),
        (_, n) => (None, n),
    }
}

fn sigma(z: f64) -> String {
    format!("{z:+.1}σ").replace('-', "−")
}

fn adr_chips(app: &App, r: &Research) -> Vec<Ln> {
    let mut items = vec![];
    if let (Some(rows), _) = adr_rows(app, r) {
        let zs: Vec<(f64, &str)> = rows.iter().filter_map(|x| x.z.map(|z| (z, x.adr.as_str()))).collect();
        let hi = zs.iter().max_by(|a, b| a.partial_cmp(b).unwrap());
        let lo = zs.iter().min_by(|a, b| a.partial_cmp(b).unwrap());
        if let (Some(hi), Some(lo)) = (hi, lo) {
            items.push(chip("richest", &format!("{} {}", hi.1, sigma(hi.0)), RICH));
            items.push(chip("cheapest", &format!("{} {}", lo.1, sigma(lo.0)), CHEAP));
        }
    }
    let tag = quotes_tag(app, r);
    if !tag.is_empty() {
        items.push(chip("ADR", &tag, T::ACCENT));
    }
    items.push(chip("", "daily closes, async", T::DIM));
    items
}

fn adr_body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let (rows, note) = adr_rows(app, r);
    let Some(rows) = rows else {
        return vec![Ln::new(), dim(if !note.is_empty() && note != "loading…" { "no data" } else { "loading ADRs and home listings…" })];
    };
    let chart_h = (h as i64 - rows.len() as i64 - 2).max(0) as usize;
    let cur = r.adr_cur.min(rows.len().saturating_sub(1));
    let mut out = adr_table(app, rows, cur, w, h - if chart_h >= 6 { chart_h + 1 } else { 0 });
    if chart_h >= 6 && !rows.is_empty() {
        out.push(Ln::new().s("─".repeat(w), fg(GUIDE)));
        out.extend(adr_chart(&rows[cur], w, chart_h));
    }
    out
}

/// Where today's premium sits in its 1y range: a dim rail, the 60d average tick, today as a dot.
fn range_bar(hist: &[f64], mean: Option<f64>, w: usize) -> Ln {
    if hist.len() < 10 || w == 0 {
        return Ln::new().s(" ".repeat(w), Style::new());
    }
    let lo = hist.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = hist.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let pos = |v: f64| if hi > lo { (((v - lo) / (hi - lo) * (w - 1) as f64).round_ties_even() as i64).clamp(0, w as i64 - 1) as usize } else { w / 2 };
    let mut cells: Vec<(&str, Style)> = vec![("─", fg(T::GRID)); w];
    if let Some(m) = mean {
        cells[pos(m)] = ("┼", fg(T::MUTED));
    }
    let p = pos(*hist.last().unwrap());
    let x = if w > 1 { p as f64 / (w - 1) as f64 } else { 0.5 };
    cells[p] = ("●", st(Some(if x > 0.8 { RICH } else if x < 0.2 { CHEAP } else { T::ACCENT }), None, true));
    let mut t = Ln::new();
    for (g, s) in cells {
        t.push(g, s);
    }
    t
}

fn ratio_txt(r: f64) -> String {
    if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r}") }
}

fn adr_table(app: &App, rows: &[AdrRow], cur: usize, w: usize, h: usize) -> Vec<Ln> {
    let (wide, narrow) = (w >= 150, w < 110);
    let num = 9;
    let home_w = if narrow { 0 } else { 13 };
    let avg_w = if narrow { 0 } else { 8 };
    let spark_w = if wide { 26 } else { 0 };
    let fixed = 2 + 6 + home_w + 4 + 2 * num + 9 + avg_w + 6 + spark_w + 12;
    let z_half = ((w as i64 - fixed as i64).div_euclid(2)).clamp(4, 12) as usize;
    let mut hdr = Ln::new()
        .s(format!("  {}{}{} ", lj("ADR", 6), lj(if home_w > 0 { "HOME" } else { "" }, home_w), rj("×", 3)), fg(T::DIM))
        .s(rj("ADR $", num) + &rj("PARITY $", num), fg(T::DIM))
        .s(rj("PREM bp", 9) + &rj(if avg_w > 0 { "60d avg" } else { "" }, avg_w) + "  ", fg(T::DIM))
        .s(lj("CHEAP", z_half) + " " + &rj("RICH", z_half) + "      ", fg(T::DIM));
    if spark_w > 0 {
        hdr.push(format!("  {}", center("1y low · avg · high", spark_w)), fg(T::DIM));
    }
    hdr.push("  home", fg(T::DIM));
    let mut out = vec![hdr];
    let now = Utc::now();
    let us_t = if crate::rvdata::is_open("SPY", now) { now } else { crate::rvdata::last_close("SPY", now) };
    for (i, r) in rows.iter().enumerate() {
        let sel = i == cur;
        let bg = sel.then_some(T::SELECT_BG);
        let mut t = Ln::new()
            .tag(crate::mouse::Hit::Step(i as i32 - cur as i32))
            .s(if sel { "▸ " } else { "  " }, st(Some(T::ACCENT), bg, false))
            .s(lj(&r.adr, 6), st(Some(if sel { T::ACCENT } else { T::TEXT }), bg, true));
        if home_w > 0 {
            t.push(lj(&r.home, home_w), st(Some(T::MUTED), bg, false));
        }
        t.push(rj(&ratio_txt(r.ratio), 3) + " ", st(Some(T::DIM), bg, false));
        let Some(prem) = r.prem else {
            t.push(rj("no data", num), st(Some(T::DIM), bg, false));
            out.push(t);
            continue;
        };
        if sel {
            crate::explain::set_worked("PREM bp", || crate::explain::prem_line(&r.adr, &px(r.adr_px), "parity", &px(r.parity), &signed(Some(prem), 0)));
        }
        t.push(rj(&px(r.adr_px), num), st(Some(T::TEXT), bg, false));
        t.push(rj(&px(r.parity), num), st(Some(T::MUTED), bg, false));
        let col = match r.z {
            Some(z) if z.abs() >= 1.0 => if z > 0.0 { RICH } else { CHEAP },
            _ => T::TEXT,
        };
        t.push(rj(&signed(Some(prem), 0), 9), st(Some(col), bg, true));
        let m: String = rj(&signed(r.mean, 0), avg_w).chars().take(avg_w).collect();
        t.push(m + "  ", st(Some(T::DIM), bg, false));
        match r.z {
            None => t.push(" ".repeat(2 * z_half + 1), st(None, bg, false)),
            Some(z) => {
                t.append(dbar(z, 3.0, z_half, RICH, CHEAP, true));
                t.push(rj(&sigma(z), 6), st(Some(col), bg, false));
            }
        }
        if spark_w > 0 {
            t.push("  ", Style::new());
            t.append(range_bar(&r.hist, r.mean, spark_w));
        }
        t.push("  ", Style::new());
        if app.demo {
            t.push("demo", fg(T::DIM));
        } else if crate::rvdata::is_open(&r.home, now) {
            t.push("open", fg(T::ACCENT));
        } else {
            let gap = (us_t - crate::rvdata::last_close(&r.home, now)).num_seconds() as f64 / 3600.0;
            let stale = matches!((r.home_date, r.adr_date), (Some(h), Some(a)) if h < a);
            let lab = if gap < 1.0 { "closed".to_string() } else if narrow { format!("{gap:.0}h old") } else { format!("closed {gap:.0}h") };
            t.push(lab, fg(if stale { T::ACCENT } else { T::DIM }));
        }
        out.push(t);
    }
    let h = h.max(1);
    if out.len() > h && h > 1 {
        // keep the cursor in view, header pinned (Python only cuts the bottom off)
        let top = (cur as i64 + 1 - (h as i64 - 1) / 2).clamp(1, (out.len() - h + 1) as i64) as usize;
        let hdr = out[0].clone();
        out = std::iter::once(hdr).chain(out.into_iter().skip(top).take(h - 1)).collect();
    }
    out.truncate(h);
    out
}

/// Premium history (bp) as columns around its mean: above = ADR richer than usual.
fn adr_chart(r: &AdrRow, w: usize, h: usize) -> Vec<Ln> {
    let title = Ln::new()
        .s(format!(" {} ", r.adr), st(Some(T::BG), Some(T::ACCENT), true))
        .s(format!("  vs {} ×{} in {} · premium bp around its average", r.home, ratio_txt(r.ratio), r.ccy), fg(T::MUTED));
    if r.hist.len() < 10 {
        return vec![title, dim("not enough history")];
    }
    let lab_w = 7;
    let pw = w.saturating_sub(lab_w + 1);
    let vals = &r.hist[r.hist.len().saturating_sub(pw)..];
    let mean = vals.iter().sum::<f64>() / vals.len() as f64;
    let lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = (hi - mean).max(mean - lo).max(1.0);
    let ph = h - 2;
    let mid = ph / 2;
    let mut out = vec![title];
    let rich = lerp(RICH, T::PANEL, 0.35);
    let cheap = lerp(CHEAP, T::PANEL, 0.35);
    for row in 0..ph {
        let lab = if row == 0 {
            format!("{:+.0}", mean + span)
        } else if row == mid {
            format!("{mean:+.0}")
        } else if row == ph - 1 {
            format!("{:+.0}", mean - span)
        } else {
            String::new()
        };
        let mut t = Ln::new().s(rj(&lab.replace('-', "−"), lab_w - 1) + " ", fg(if row == mid { T::ACCENT } else { T::DIM }));
        for (c, v) in vals.iter().enumerate() {
            let dv = (v - mean) / span * (ph as f64 / 2.0);
            let last = c == vals.len() - 1;
            let fill = if dv >= 0.0 {
                if row <= mid { dv - (mid - row) as f64 + 0.5 } else { 0.0 }
            } else if row >= mid {
                -dv - (row - mid) as f64 + 0.5
            } else {
                0.0
            };
            let col = if last { T::ACCENT } else if dv >= 0.0 { rich } else { cheap };
            if fill >= 1.0 {
                t.push("█", fg(col));
            } else if fill > 0.0 {
                t.push(if dv >= 0.0 { "▄" } else { "▀" }, fg(col));
            } else if row == mid {
                t.push("─", fg(GUIDE));
            } else {
                t.push(" ", Style::new());
            }
        }
        out.push(t);
    }
    let mut foot = Ln::new().s(" ".repeat(lab_w), Style::new());
    if !r.dates.is_empty() {
        let first = r.dates[r.dates.len() - vals.len()];
        foot.push(lj(&first.to_string(), pw.saturating_sub(10)) + &r.dates[r.dates.len() - 1].to_string(), fg(T::DIM));
    }
    out.push(foot);
    out
}

// ---------------------------------------------------------------- FVD (rv/fvd.py)

use crate::rvdata::FvdRow;

fn fvd_rows<'a>(app: &'a App, r: &Research) -> (Option<&'a Vec<FvdRow>>, String) {
    match r.fund(&app.opt) {
        (Some(crate::fund::Blob::Fvd(v)), n) => (Some(v), n),
        (_, n) => (None, n),
    }
}

fn fvd_chips(app: &App, r: &Research) -> Vec<Ln> {
    let mut items = vec![];
    if let (Some(rows), _) = fvd_rows(app, r)
        && let Some(x) = rows.iter().find(|x| x.at.is_some())
    {
        let at = x.at.unwrap().0;
        items.push(chip("synced at", &at.format("%a %H:%M ET").to_string(), T::ACCENT));
        items.push(chip("bill", &format!("{:.2}%", x.r * 100.0), T::TEXT));
        if let Some(e) = x.expiry {
            items.push(chip("expiry", &format!("{} · {}d", e.format("%m-%d"), x.dte), T::TEXT));
        }
    }
    items.push(chip("", "q = ETF trailing yield", T::DIM));
    items
}

fn fvd_body(app: &App, r: &Research, w: usize, h: usize) -> Vec<Ln> {
    let (rows, note) = fvd_rows(app, r);
    let Some(rows) = rows else {
        return vec![Ln::new(), dim(if !note.is_empty() && note != "loading…" { "no data" } else { "loading futures, index minutes, yields…" })];
    };
    let cur = r.fvd_cur.min(rows.len().saturating_sub(1));
    let mut out = vec![Ln::new()];
    out.extend(fvd_table(rows, cur, w));
    let room = h as i64 - out.len() as i64 - 2;
    if room >= 6 && !rows.is_empty() {
        out.push(Ln::new());
        out.push(Ln::new().s("─".repeat(w), fg(GUIDE)));
        out.extend(fvd_chart(&rows[cur], w, room as usize - 1));
    }
    out
}

fn fvd_table(rows: &[FvdRow], cur: usize, w: usize) -> Vec<Ln> {
    // narrower panels shed the levels first and keep rich/cheap, implied financing and DTE
    // (Python only drops INDEX and cuts the rest off the right)
    let narrow = w < 120;
    let slim = w < 100;
    let tiny = w < 70;
    let cols: [(&str, usize); 12] = [
        ("", 2),
        ("FUT", 7),
        ("INDEX", if narrow { 0 } else { 8 }),
        ("FUTURE", if tiny { 0 } else { 11 }),
        ("CASH", if slim { 0 } else { 11 }),
        ("BASIS", if slim { 0 } else { 8 }),
        ("FAIR", if slim { 0 } else { 8 }),
        ("RICH/CHEAP pt", 14),
        ("bp", 7),
        ("IMPL r", 8),
        ("vs bill", 9),
        ("DTE", 5),
    ];
    let mut hdr = Ln::new();
    for (lab, wd) in cols {
        if wd > 0 {
            hdr.push(if lab == "FUT" || lab == "INDEX" { lj(lab, wd) } else { rj(lab, wd) }, fg(T::DIM));
        }
    }
    let bar_half = ((w as i64 - hdr.width() as i64 - 4).div_euclid(2)).clamp(3, 12) as usize;
    hdr.push(format!("   {} {}", lj("cheap", bar_half), rj("rich", bar_half)), fg(T::DIM));
    let mut out = vec![hdr];
    let scale = rows.iter().map(|r| if r.at.is_some() { r.mis_bp.abs() } else { 0.0 }).fold(3.0, f64::max);
    for (i, r) in rows.iter().enumerate() {
        let sel = i == cur;
        let bg = sel.then_some(T::SELECT_BG);
        let mut t = Ln::new()
            .tag(crate::mouse::Hit::Step(i as i32 - cur as i32))
            .s(if sel { "▸ " } else { "  " }, st(Some(T::ACCENT), bg, false))
            .s(lj(&r.contract.chars().take(7).collect::<String>(), 7), st(Some(if sel { T::ACCENT } else { T::TEXT }), bg, true));
        if !narrow {
            t.push(lj(&r.idx, 8), st(Some(T::MUTED), bg, false));
        }
        if sel && r.at.is_some() {
            crate::explain::set_worked("RICH/CHEAP pt", || crate::explain::rich_line(&signed(Some(r.basis), 2), &signed(Some(r.fair_basis), 2), &signed(Some(r.mis), 2)));
        }
        let Some((_, f, s)) = r.at else {
            t.push(rj("no data", 11), st(Some(T::DIM), bg, false));
            out.push(t);
            continue;
        };
        let mbp = r.mis_bp;
        let col = if mbp > 1.0 { RICH } else if mbp < -1.0 { CHEAP } else { T::TEXT };
        if !tiny {
            t.push(rj(&px(f), 11), st(Some(T::TEXT), bg, false));
        }
        if !slim {
            t.push(rj(&px(s), 11), st(Some(T::TEXT), bg, false));
            t.push(rj(&signed(Some(r.basis), 2), 8), st(Some(T::TEXT), bg, false));
            t.push(rj(&signed(Some(r.fair_basis), 2), 8), st(Some(T::MUTED), bg, false));
        }
        t.push(rj(&signed(Some(r.mis), 2), 14), st(Some(col), bg, true));
        t.push(rj(&signed(Some(mbp), 1), 7), st(Some(col), bg, false));
        t.push(rj(&r.r_impl.map(|x| format!("{:.2}%", x * 100.0)).unwrap_or("–".into()), 8), st(Some(if sel { T::ACCENT } else { T::TEXT }), bg, false));
        t.push(rj(&signed(r.r_impl.map(|x| (x - r.r) * 1e4), 0), 7) + "bp", st(Some(col), bg, false));
        t.push(rj(&r.dte.to_string(), 5), st(Some(T::DIM), bg, false));
        t.push("   ", Style::new());
        t.append(dbar(mbp, scale, bar_half, RICH, CHEAP, true));
        out.push(t);
    }
    if let Some(r0) = rows.iter().find(|r| r.at.is_some()) {
        let qs: Vec<String> = crate::rvdata::FVD_ROWS.iter().zip(rows).filter_map(|(row, rr)| rr.q.map(|q| format!("{} {:.2}%", row.2, q * 100.0))).collect();
        out.push(Ln::new());
        out.push(
            Ln::new()
                .s("  bill ", fg(T::DIM))
                .s(format!("{:.2}% disc → {:.2}% cont", r0.bill * 100.0, r0.r * 100.0), fg(T::MUTED))
                .s("   q ", fg(T::DIM))
                .s(qs.join("  "), fg(T::MUTED)),
        );
    }
    out
}

/// Implied financing rate over the last sessions (synchronous minutes), bill rate dashed.
fn fvd_chart(r: &FvdRow, w: usize, h: usize) -> Vec<Ln> {
    let title = Ln::new()
        .s(format!(" {} ", r.contract), st(Some(T::BG), Some(T::ACCENT), true))
        .s("  implied financing, last 5 sessions, vs the bill", fg(T::MUTED));
    let ser: Vec<f64> = r.series.iter().map(|x| x.1).collect();
    if ser.len() < 5 {
        return vec![title, dim("not enough synchronous minutes")];
    }
    let lab_w = 8;
    let pw = w.saturating_sub(lab_w + 1).max(1);
    let n = ser.len();
    // stretch (or average) the series onto exactly pw columns
    let vals: Vec<f64> = (0..pw)
        .map(|c| {
            if n < pw {
                ser[(n - 1).min(c * n / pw)]
            } else {
                let (a, b) = (c * n / pw, (c + 1) * n / pw);
                ser[a..b.max(a + 1)].iter().sum::<f64>() / (b - a).max(1) as f64
            }
        })
        .collect();
    let bill = r.r;
    let lo0 = vals.iter().copied().fold(bill, f64::min);
    let hi0 = vals.iter().copied().fold(bill, f64::max);
    let pad = if hi0 - lo0 != 0.0 { (hi0 - lo0) * 0.1 } else { 0.001 };
    let (lo, hi) = (lo0 - pad, hi0 + pad);
    let ph = h.saturating_sub(2).max(1);
    let py = ph * 2;
    let pix = |v: f64| (py as i64 - 1 - ((v - lo) / (hi - lo) * (py - 1) as f64).round_ties_even() as i64).clamp(0, py as i64 - 1) as usize;
    let bill_r = pix(bill) / 2;
    let mut grid: Vec<Vec<(&str, Option<Color>)>> = vec![vec![(" ", None); pw]; ph];
    let dash = lerp(T::ACCENT, T::PANEL, 0.4);
    for c in 0..pw {
        grid[bill_r][c] = ("╌", Some(dash));
    }
    let mut on: HashMap<(usize, usize), Color> = HashMap::new();
    let mut prev: Option<usize> = None;
    for (c, &v) in vals.iter().enumerate() {
        let p = pix(v);
        let colr = lerp(if v > bill { RICH } else { CHEAP }, T::PANEL, 0.1);
        let (a, b) = prev.map_or((p, p), |q| (p.min(q), p.max(q)));
        for q in a..=b {
            on.insert((c, q), colr); // join to the previous column so the line never breaks
        }
        prev = Some(p);
    }
    for (&(c, q), &colr) in &on {
        let top = q % 2 == 0;
        let other = if top { Some(q + 1) } else { q.checked_sub(1) };
        let both = other.is_some_and(|o| on.contains_key(&(c, o)));
        grid[q / 2][c] = (if both { "█" } else if top { "▀" } else { "▄" }, Some(colr));
    }
    let mut out = vec![title];
    for (i, row) in grid.into_iter().enumerate() {
        let lab = if i == 0 {
            format!("{:.2}%", hi * 100.0)
        } else if i == ph - 1 {
            format!("{:.2}%", lo * 100.0)
        } else if i == bill_r {
            format!("{:.2}%", bill * 100.0)
        } else {
            String::new()
        };
        let mut t = Ln::new().s(rj(&lab, lab_w - 1) + " ", fg(if i == bill_r { T::ACCENT } else { T::DIM }));
        for (g, colr) in row {
            t.push(g, colr.map_or(Style::new(), fg));
        }
        out.push(t);
    }
    let (a, b) = (r.series[0].0.format("%m-%d %H:%M").to_string(), r.series[r.series.len() - 1].0.format("%m-%d %H:%M").to_string());
    out.push(Ln::new().s(" ".repeat(lab_w), Style::new()).s(lj(&a, pw.saturating_sub(b.len())) + &b, fg(T::DIM)));
    out
}
