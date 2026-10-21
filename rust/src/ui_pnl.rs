//! PNL screen: one stacked bar per session (delta, gamma, theta, vega, residual in fixed colours,
//! gains up from zero and losses down) with a thin net bar beside it, the last column the latest
//! snapshot against live; the selected day's numbers in a card (beside the chart, or below it when
//! the window is narrow): totals with bars, the legs, and the selected leg's moves and greeks, each
//! written so the card's own numbers multiply out to its columns. Maths in pnl.rs.
use crate::app::App;
use crate::mouse::Hit;
use crate::pnl::{self as P, Day, money};
use crate::research::Research;
use crate::theme::{self as T, fg, fg_bg, rgb};
use crate::ui::Ln;
use crate::ui_rv::{clen, rj, st};
use chrono::{TimeZone, Utc};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

/// Segment colours: delta, gamma, theta, vega, residual. Fixed, so a colour always means one greek.
pub const COLS: [Color; 5] = [rgb(0x5fb3f9), rgb(0x4fd1c5), rgb(0xe8c468), rgb(0xc792ea), rgb(0x5a6372)];
pub const NAMES: [&str; 5] = ["Δ delta", "Γ gamma", "Θ theta", "ν vega", "ε resid"];
const SYMS: [&str; 5] = ["Δ", "Γ", "Θ", "ν", "ε"];
const SAMPLE_BG: Color = rgb(0xe8c468);
const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
/// Card width beside the chart; narrower windows put it below.
const SIDE: usize = 70;

pub fn data(app: &App) -> Option<&P::Data> {
    match app.opt.fund.get("PNL").and_then(|s| s.blob.as_ref()) {
        Some(crate::fund::Blob::Pnl(d)) => Some(d),
        _ => None,
    }
}

/// (sessions, legs on the selected day) for key and mouse moves.
pub fn counts(app: &App) -> (usize, usize) {
    let Some(d) = data(app) else { return (0, 0) };
    let days = P::sessions(d);
    let Some(r) = app.research.as_ref() else { return (days.len(), 0) };
    let sel = sel_day(r, days.len());
    (days.len(), days.get(sel).map_or(0, |d| d.legs.len()))
}

pub fn sel_day(r: &Research, n: usize) -> usize {
    r.pnl_day.unwrap_or(usize::MAX).min(n.saturating_sub(1))
}

pub fn move_day(r: &mut Research, n: usize, d: i64) {
    if n == 0 {
        return;
    }
    let i = (sel_day(r, n) as i64 + d).clamp(0, n as i64 - 1) as usize;
    r.pnl_day = if i + 1 == n { None } else { Some(i) };
}

pub fn hints() -> Vec<(&'static str, &'static str)> {
    vec![("←→ h l", "day"), ("↑↓ j k", "leg"), ("a-z", "command"), ("esc", "back")]
}

fn et(ts: f64, fmt: &str) -> String {
    Utc.timestamp_opt(ts as i64, 0).single().map(|t| t.with_timezone(&chrono_tz::America::New_York).format(fmt).to_string()).unwrap_or_default()
}

fn chip(label: &str, value: &str, c: Color) -> Ln {
    Ln::new().s(format!(" {label} "), fg_bg(T::DIM, T::RAISED)).s(format!("{value} "), st(Some(c), Some(T::RAISED), true))
}

pub fn chips(app: &App) -> Vec<Ln> {
    let mut out = vec![];
    let Some(d) = data(app) else { return out };
    if d.sample {
        out.push(Ln::new().s(" SAMPLE ", st(Some(T::BG), Some(SAMPLE_BG), true)));
    }
    let n = if d.sample { P::sample_book().len() } else { app.book.len() };
    out.push(chip("BOOK", &format!("{n} legs"), T::TEXT));
    if let Some(last) = d.rows.iter().map(|r| r.ts).reduce(f64::max) {
        out.push(chip("snap", &et(last, "%-d %b %H:%M ET"), T::MUTED));
    }
    out
}

/// Book order: a day's legs sorted as the book lists them (the number `PNL RM n` takes), legs
/// since removed from the book last, unnumbered.
fn ordered(app: &App, d: &P::Data, day: &Day) -> Vec<(Option<usize>, usize)> {
    let book = if d.sample { P::sample_book() } else { app.book.clone() };
    let mut v: Vec<(Option<usize>, usize)> = day.legs.iter().enumerate().map(|(j, l)| (book.iter().position(|g| g.key() == l.0), j)).collect();
    v.sort_by_key(|x| (x.0.is_none(), x.0, x.1));
    v
}

pub fn draw(buf: &mut Buffer, a: Rect, app: &App, r: &Research) {
    let (w, h) = (a.width as usize, a.height as usize);
    let Some(d) = data(app) else {
        crate::ui_rv::draw_lines(buf, a, &[Ln::new(), crate::ui_rv::dim("loading the book…")]);
        return;
    };
    let days = P::sessions(d);
    if days.is_empty() {
        let why = if d.rows.is_empty() { "no snapshots yet: the first is taken now, then daily after the US close" } else { "one snapshot so far: the first day shows after the next" };
        crate::ui_rv::draw_lines(buf, a, &[Ln::new(), crate::ui_rv::dim(why)]);
        return;
    }
    let n = days.len();
    let sel = sel_day(r, n);
    let day = &days[sel];
    let order = ordered(app, d, day);
    let leg_i = order.get(r.pnl_leg.min(order.len().saturating_sub(1))).map(|x| x.1).unwrap_or(0);
    let side = w >= 120 + 20;
    let axis = 7usize;
    let cw = if side { w.saturating_sub(axis + SIDE + 3) } else { w.saturating_sub(axis + 1) };
    let legs_shown = if side { order.len() } else { order.len().min(h.saturating_sub(12).clamp(1, 4)) };
    let card_h = if side { 0 } else { 2 + legs_shown };
    let legend = h >= 20;
    let ch = h.saturating_sub(2 + 1 + legend as usize * 2 + card_h);
    if cw < 12 || ch < 4 {
        crate::ui_rv::draw_lines(buf, a, &[Ln::new(), crate::ui_rv::dim("window too small for PNL")]);
        return;
    }
    // how many sessions fit, at 3..6 cells each; the selected one always in view
    let slot = (cw / n.max(1)).clamp(3, 6);
    let nfit = (cw / slot).min(n);
    let start = n.saturating_sub(nfit).min(sel);
    let vis = &days[start..start + nfit];
    let mut lines = vec![marker_line(axis, slot, sel - start)];
    lines.extend(chart(vis, axis, slot, ch));
    lines.push(labels(vis, axis, slot, sel - start));
    if legend {
        lines.push(Ln::new());
        let mut lg = Ln::new().s(" ".repeat(axis), Style::new());
        for (c, nm) in COLS.iter().zip(NAMES) {
            lg.push("■", fg(*c));
            lg.push(format!(" {nm}   "), fg(T::DIM));
        }
        lg.push("▐", fg(T::UP));
        lg.push(" net", fg(T::DIM));
        lines.push(lg);
    }
    let card = card_lines(app, d, &days, sel, leg_i, &order, if side { SIDE } else { w.saturating_sub(2) }, side, legs_shown);
    let card_top_leg = card.1;
    if side {
        let mut c = card.0.into_iter();
        for ln in lines.iter_mut() {
            let pad = (axis + cw + 3).saturating_sub(ln.width());
            ln.push(" ".repeat(pad), Style::new());
            if let Some(cl) = c.next() {
                ln.append(cl);
            }
        }
    } else {
        lines.extend(card.0);
    }
    crate::ui_rv::draw_lines(buf, a, &lines);
    // mouse: a session's column and label pick that day; a leg row picks that leg
    for i in 0..nfit {
        let x = a.x + (axis + i * slot) as u16;
        crate::mouse::add(Rect::new(x, a.y, slot as u16, (ch + 2).min(h) as u16).intersection(a), Hit::Exp((start + i) as i32 - sel as i32));
    }
    let cur = r.pnl_leg.min(order.len().saturating_sub(1));
    let (row0, first) = card_top_leg;
    let (x0, y0, cwid) = if side { (axis + cw + 3, row0, SIDE) } else { (1, row0 + 1 + ch + 1 + legend as usize * 2, 6 + 18 + 7 * 6) };
    for k in 0..legs_shown.min(order.len().saturating_sub(first)) {
        let rr = Rect::new(a.x + x0 as u16, a.y + (y0 + k) as u16, cwid as u16, 1).intersection(a);
        crate::mouse::add(rr, Hit::Step((first + k) as i32 - cur as i32));
    }
}

/// ▾ over the selected session.
fn marker_line(axis: usize, slot: usize, i: usize) -> Ln {
    let sw = stack_w(slot);
    Ln::new().s(" ".repeat(axis + i * slot + sw.saturating_sub(1) / 2 + 1), Style::new()).s("▾", fg(T::ACCENT))
}

fn stack_w(slot: usize) -> usize {
    (slot - 2).max(1)
}

/// $ for the y axis: "+$400", "−$1.2k", "0".
fn axis_money(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let s = if v < 0.0 { "−" } else { "+" };
    if v.abs() >= 1000.0 { format!("{s}${:.1}k", v.abs() / 1000.0).replace(".0k", "k") } else { format!("{s}${:.0}", v.abs()) }
}

fn nice_step(span: f64, ticks: f64) -> f64 {
    let raw = (span / ticks).max(1.0);
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * p).find(|s| *s >= raw).unwrap_or(10.0 * p)
}

fn chart(vis: &[Day], axis: usize, slot: usize, ch: usize) -> Vec<Ln> {
    let (mut top, mut bot) = (25.0f64, -25.0f64); // a quiet day stays small on a $25 axis
    for d in vis {
        let p: f64 = d.tot[1..].iter().filter(|v| **v > 0.0).sum();
        let m: f64 = d.tot[1..].iter().filter(|v| **v < 0.0).sum();
        top = top.max(p).max(d.tot[0]);
        bot = bot.min(m).min(d.tot[0]);
    }
    let step = nice_step(top - bot, (ch as f64 / 4.0).clamp(2.0, 6.0));
    top = (top / step).ceil() * step;
    bot = (bot / step).floor() * step;
    let span = top - bot;
    // value at the middle of sub-row s (0 = bottom) of row r
    let val = |r: usize, s: usize| top - (r as f64 + (7.5 - s as f64) / 8.0) / ch as f64 * span;
    let grid_row = |v: f64| ((top - v) / span * ch as f64).floor() as usize;
    let mut grid: Vec<Option<f64>> = vec![None; ch];
    let mut g = bot;
    while g <= top + 1e-9 {
        let r = grid_row(g).min(ch - 1);
        if grid[r].is_none() || g == 0.0 {
            grid[r] = Some(g);
        }
        g += step;
    }
    let zero_row = grid_row(0.0).min(ch - 1);
    let sw = stack_w(slot);
    // segments per visible day: (lo, hi, colour), stacked up from 0 for gains and down for losses
    let segs: Vec<Vec<(f64, f64, Color)>> = vis
        .iter()
        .map(|d| {
            let (mut p, mut m) = (0.0, 0.0);
            (1..6)
                .map(|k| {
                    let v = d.tot[k];
                    if v >= 0.0 {
                        p += v;
                        (p - v, p, COLS[k - 1])
                    } else {
                        m += v;
                        (m, m - v, COLS[k - 1])
                    }
                })
                .collect()
        })
        .collect();
    let mut out = vec![];
    for r in 0..ch {
        let mut ln = Ln::new();
        let lab = grid[r].map(axis_money).unwrap_or_default();
        ln.push(format!("{} ", rj(&lab, axis - 1)), fg(T::DIM));
        let rule = |ln: &mut Ln, n: usize| match grid[r] {
            Some(_) if r == zero_row => ln.push("─".repeat(n), fg(rgb(0x3a4250))),
            Some(_) => ln.push("┈".repeat(n), fg(T::GRID)),
            None => ln.push(" ".repeat(n), Style::new()),
        };
        for (i, d) in vis.iter().enumerate() {
            let at = |v: f64| segs[i].iter().find(|s| s.0 <= v && v < s.1).map(|s| s.2);
            let subs: Vec<Option<Color>> = (0..8).map(|s| at(val(r, s))).collect();
            if subs.iter().all(|c| c.is_none()) {
                rule(&mut ln, sw);
            } else {
                let lo = subs[0];
                let k = subs.iter().take_while(|c| **c == lo).count();
                let (glyph, f, b) = match (lo, subs[7]) {
                    (Some(c), _) if k == 8 => ("█", c, None),
                    (None, Some(hi)) => (EIGHTHS[k], T::PANEL, Some(hi)),
                    (Some(c), hi) => (EIGHTHS[k], c, hi),
                    (None, None) => (" ", T::PANEL, None),
                };
                let s = match b {
                    Some(b) => fg_bg(f, b),
                    None => fg(f),
                };
                ln.push(glyph.repeat(sw), s);
            }
            // net bar: whole cells from zero to the day's P&L
            let net = d.tot[0];
            let (a0, a1) = {
                let (z, t) = ((top / span) * ch as f64, ((top - net) / span) * ch as f64);
                if z <= t { (z, t) } else { (t, z) }
            };
            let lit = net != 0.0 && (r as f64 + 0.5 >= a0.floor() && (r as f64) < a1.max(a0.floor() + 1.0));
            if lit {
                ln.push("▐", fg(if net >= 0.0 { T::UP } else { T::DOWN }));
            } else {
                rule(&mut ln, 1);
            }
            rule(&mut ln, slot - sw - 1);
        }
        out.push(ln);
    }
    out
}

/// Session labels: day of month (the month where it changes), "live" for the live column; the
/// selected one on the accent.
fn labels(vis: &[Day], axis: usize, slot: usize, sel: usize) -> Ln {
    let mut ln = Ln::new().s(" ".repeat(axis), Style::new());
    let mut used = axis;
    let mut prev_month = 0;
    for (i, d) in vis.iter().enumerate() {
        use chrono::Datelike;
        let lab = if d.live {
            "live".to_string()
        } else if d.day.month() != prev_month {
            d.day.format("%-d %b").to_string()
        } else {
            d.day.day().to_string()
        };
        prev_month = d.day.month();
        let centre = axis + i * slot + stack_w(slot) / 2;
        let x = centre.saturating_sub(clen(&lab) / 2).max(used);
        if i != sel && x + clen(&lab) > axis + (i + 1) * slot + 1 && i + 1 < vis.len() {
            continue; // no room: the next label would collide
        }
        ln.push(" ".repeat(x - used), Style::new());
        ln.push(lab.clone(), if i == sel { st(Some(T::BG), Some(T::ACCENT), true) } else { fg(T::DIM) });
        used = x + clen(&lab) + 1;
        ln.push(" ", Style::new());
    }
    ln
}

/// Fixed-width cell, right-aligned.
fn cell(s: &str, w: usize) -> String {
    rj(s, w)
}

fn col_style(v: f64) -> Style {
    if v == 0.0 { fg(T::DIM) } else { fg(T::TEXT) }
}

/// The card's lines; and where the leg rows start (card row, first leg shown) for the mouse.
#[allow(clippy::too_many_arguments)]
fn card_lines(app: &App, d: &P::Data, days: &[Day], sel: usize, leg_i: usize, order: &[(Option<usize>, usize)], w: usize, side: bool, legs_shown: usize) -> (Vec<Ln>, (usize, usize)) {
    let day = &days[sel];
    let mut out = vec![];
    let from = et(day.from_ts, "%-d %b %H:%M");
    let to = if day.live { format!("live {}", et(day.to_ts, "%H:%M")) } else { et(day.to_ts, "%-d %b %H:%M") };
    let leg = &day.legs[leg_i];
    let (key, qty, s0, s1, at) = (&leg.0, leg.1, leg.2, leg.3, leg.4);
    let mult = if key.contains(' ') { P::O_MULT } else { 1.0 };
    let nums = P::card_nums(&at, qty, mult, s1.mark - s0.mark);
    worked(day, order, &at, &nums, qty, mult, s0, s1);
    let tot = day.tot;
    let qty_s = |q: f64| P::qty_text(q);
    let leg_row = |o: &(Option<usize>, usize), cur: bool, num: bool| -> Ln {
        let l = &day.legs[o.1];
        let a = &l.4;
        let b = if cur { Some(T::SELECT_BG) } else { None };
        let s = |c: Color| st(Some(c), b, false);
        let mut ln = Ln::new();
        if num {
            ln.push(o.0.map(|i| format!("{:>2} ", i + 1)).unwrap_or("   ".into()), s(T::DIM));
        }
        ln.push(format!("{:>4} ", qty_s(l.1)), s(if l.1 > 0.0 { T::UP } else { T::DOWN }));
        ln.push(format!("{:<18}", l.0), s(T::TEXT));
        ln.push(cell(&money(a.pnl), 7), s(if a.pnl.round() == 0.0 { T::DIM } else if a.pnl > 0.0 { T::UP } else { T::DOWN }));
        for v in a.parts() {
            ln.push(cell(&money(v), 7), st(col_style(v).fg, b, false));
        }
        ln
    };
    if side {
        out.push(Ln::new().s(format!("▸{from} → {to}"), fg(T::ACCENT)).s(format!("   {:.2}d", day.legs[leg_i].4.days), fg(T::DIM)));
        out.push(Ln::new());
        out.push(Ln::new().s(format!("{:<10}", "P&L"), fg(T::MUTED)).s(cell(&money(tot[0]), 7), crate::theme::mvb(tot[0])));
        let peak = tot[1..].iter().fold(1.0f64, |m, v| m.max(v.abs()));
        let half = 14.0;
        for k in 0..5 {
            let v = tot[k + 1];
            let mut ln = Ln::new().s(format!("{:<10}", NAMES[k]), fg(T::MUTED)).s(cell(&money(v), 7), col_style(v)).s("  ", Style::new());
            let n = ((v.abs() / peak) * half).round() as usize;
            if v < 0.0 {
                ln.push(" ".repeat(half as usize - n), Style::new());
                ln.push("█".repeat(n), fg(COLS[k]));
                ln.push("│", fg(T::GRID));
            } else {
                ln.push(" ".repeat(half as usize), Style::new());
                ln.push("│", fg(T::GRID));
                ln.push("█".repeat(n), fg(COLS[k]));
            }
            out.push(ln);
        }
        out.push(Ln::new());
        let mut hd = Ln::new().s(format!("{:<3}{:<23}", "", "leg"), fg(T::DIM)).s(cell("P&L", 7), fg(T::DIM));
        for s in SYMS {
            hd.push(cell(s, 7), fg(T::DIM));
        }
        out.push(hd);
        let first_row = out.len();
        let cur = order.iter().position(|o| o.1 == leg_i).unwrap_or(0);
        for o in order {
            out.push(leg_row(o, o.1 == leg_i, true));
        }
        out.push(Ln::new());
        out.push(Ln::new().s(format!("{} {key}", qty_s(qty)), fg(T::ACCENT)));
        let mv = |lab: &str, a: String, b: String, d: String| {
            Ln::new().s(format!("{lab:<6}"), fg(T::MUTED)).s(rj(&format!("{a} → {b}"), 20), fg(T::TEXT)).s(format!("  {d}"), fg(T::TEXT))
        };
        let opt = mult != 1.0;
        out.push(mv("S", format!("{:.2}", s0.spot), format!("{:.2}", s1.spot), nums.ds.clone()));
        if opt {
            out.push(mv("IV", format!("{:.1}", s0.iv * 100.0), format!("{:.1}", s1.iv * 100.0), nums.div.clone()));
            out.push(mv("mark", format!("{:.2}", s0.mark), format!("{:.2}", s1.mark), nums.dmark.clone().unwrap_or_else(|| crate::explain::styled(s1.mark - s0.mark, 2, crate::explain::Style::Signed))));
        }
        let g = |lab: &str, v: Option<String>, alt: f64, dp: usize, unit: &str| {
            Ln::new().s(format!("{lab:<6}"), fg(T::MUTED)).s(rj(&v.unwrap_or_else(|| crate::explain::styled(alt, dp, crate::explain::Style::Plain)), 20), fg(T::TEXT)).s(format!("  {unit}"), fg(T::DIM))
        };
        out.push(g("Δ", nums.delta.clone(), at.pos_delta, 1, "sh"));
        if opt {
            out.push(g("Γ", nums.gamma.clone(), at.pos_gamma, 2, "sh/$"));
            out.push(g("Θ", nums.theta.clone(), at.pos_theta, 1, "$/day"));
            out.push(g("ν", nums.vega.clone(), at.pos_vega, 1, "$/pt"));
            out.push(Ln::new().s(format!("{:<6}", "days"), fg(T::MUTED)).s(rj(&nums.days, 20), fg(T::TEXT)));
        }
        let sum: f64 = days.iter().filter(|x| !x.live).map(|x| x.tot[0]).sum();
        let closed = days.iter().filter(|x| !x.live).count();
        if closed > 0 {
            out.push(Ln::new());
            out.push(Ln::new().s(format!("Σ {closed} days "), fg(T::MUTED)).s(cell(&money(sum), 8), crate::theme::mv(sum)));
        }
        let _ = (app, d, cur, w);
        return (out, (first_row, 0));
    }
    // below the chart: one totals line, then the legs around the selected one
    let mut t = Ln::new().s(format!(" ▸{} → {}  ", et(day.from_ts, "%-d %b"), if day.live { "live".to_string() } else { et(day.to_ts, "%-d %b") }), fg(T::ACCENT));
    t.push("P&L ", fg(T::MUTED));
    t.push(format!("{}  ", money(tot[0])), crate::theme::mvb(tot[0]));
    for k in 0..5 {
        t.push("■", fg(COLS[k]));
        t.push(SYMS[k], fg(T::MUTED));
        t.push(format!("{} ", money(tot[k + 1])), col_style(tot[k + 1]));
    }
    out.push(t);
    let cur = order.iter().position(|o| o.1 == leg_i).unwrap_or(0);
    let first = cur.saturating_sub(legs_shown.saturating_sub(1)).min(order.len().saturating_sub(legs_shown));
    let mut hd = Ln::new().s(format!(" {:<23}", "leg"), fg(T::DIM)).s(cell("P&L", 7), fg(T::DIM));
    for s in SYMS {
        hd.push(cell(s, 7), fg(T::DIM));
    }
    out.push(hd);
    for o in order.iter().skip(first).take(legs_shown) {
        let mut ln = Ln::new().s(" ", Style::new());
        ln.append(leg_row(o, o.1 == leg_i, false));
        out.push(ln);
    }
    (out, (2, first))
}

/// The explain boxes' worked lines for this day and leg, only while a box is open.
#[allow(clippy::too_many_arguments)]
fn worked(day: &Day, order: &[(Option<usize>, usize)], at: &P::Attr, nums: &P::CardNums, qty: f64, mult: f64, s0: P::Snap, s1: P::Snap) {
    use crate::explain::{Style as S, fit, set_worked, styled};
    if !crate::explain::active() {
        return;
    }
    let tot = day.tot;
    // a total = the legs' column values added up (each written finely enough to add up)
    let legs_sum = |k: usize, result: String| -> Option<String> {
        let vals: Vec<f64> = order.iter().map(|o| { let a = &day.legs[o.1].4; [a.pnl, a.delta, a.gamma, a.theta, a.vega, a.resid][k] }).collect();
        if vals.len() < 2 {
            return None;
        }
        let inputs: Vec<(f64, usize, S, usize)> = vals.iter().enumerate().map(|(i, v)| (*v, 0, S::Signed, i)).collect();
        let calc = |x: &[f64]| x.iter().sum::<f64>();
        let w = fit(&inputs, &[(&calc, result.as_str())])?;
        Some(format!("{} = {result}", w.join(" ")))
    };
    set_worked("P&L", || legs_sum(0, money(tot[0])));
    for k in 0..5 {
        set_worked(NAMES[k], || legs_sum(k + 1, money(tot[k + 1])));
    }
    set_worked("net", || {
        let inputs: Vec<(f64, usize, S, usize)> = (1..6).map(|k| (tot[k], 0, S::Signed, k)).collect();
        let w = fit(&inputs, &[(&|x: &[f64]| x.iter().sum::<f64>(), money(tot[0]).as_str())])?;
        Some(format!("{} = {}", w.join(" "), money(tot[0])))
    });
    set_worked("Δ", || nums.delta.as_ref().map(|dl| format!("{dl} × ΔS {} = {}", nums.ds, money(at.delta))));
    set_worked("Γ", || nums.gamma.as_ref().map(|g| format!("½ × {g} × ({})² = {}", nums.ds, money(at.gamma))));
    set_worked("Θ", || nums.theta.as_ref().map(|t| format!("{t} × {} days = {}", nums.days, money(at.theta))));
    set_worked("ν", || nums.vega.as_ref().map(|v| format!("{v} × ΔIV {} = {}", nums.div, money(at.vega))));
    set_worked("ε", || {
        let r = money(at.resid);
        let inputs = [(at.pnl, 0, S::Signed, 0), (at.delta, 0, S::Signed, 1), (at.gamma, 0, S::Signed, 2), (at.theta, 0, S::Signed, 3), (at.vega, 0, S::Signed, 4)];
        let w = fit(&inputs, &[(&|x: &[f64]| x[0] - x[1] - x[2] - x[3] - x[4], r.as_str())])?;
        Some(format!("{} − ({} {} {} {}) = {r}", w[0], w[1], w[2], w[3], w[4]))
    });
    set_worked("mark", || nums.dmark.as_ref().map(|m| format!("{} × {} × {m} = {}", P::qty_text(qty), mult, money(at.pnl))));
    set_worked("S", || {
        let w = fit(&[(s1.spot, 2, S::Plain, 0), (s0.spot, 2, S::Plain, 0)], &[(&|x: &[f64]| x[0] - x[1], nums.ds.as_str())])?;
        Some(format!("{} − {} = {}", w[0], w[1], nums.ds))
    });
    set_worked("IV", || {
        let w = fit(&[(s1.iv * 100.0, 1, S::Plain, 0), (s0.iv * 100.0, 1, S::Plain, 0)], &[(&|x: &[f64]| x[0] - x[1], nums.div.as_str())])?;
        Some(format!("{} − {} = {}", w[0], w[1], nums.div))
    });
    set_worked("days", || {
        let hours = at.days * 24.0;
        let w = fit(&[(hours, 1, S::Plain, 0)], &[(&|x: &[f64]| x[0] / 24.0, nums.days.as_str())])?;
        Some(format!("{} hours ÷ 24 = {}", w[0], nums.days))
    });
    let _ = styled;
}
