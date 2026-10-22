//! Price chart and sparklines, drawn straight into the frame buffer (no per-cell allocation).
use crate::model::{Tf, num};
use crate::theme::{self as T, fg, fg_bg};
use chrono::{Datelike, NaiveDateTime, Timelike};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

pub const EIGHTHS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
/// Capped at ▆ so stacked rows never touch and read as one blob.
const SPARK: [&str; 6] = ["▁", "▂", "▃", "▄", "▅", "▆"];
const FILL_LEVELS: usize = 6;
const LINE_W: i32 = 3; // minimum line thickness, eighths of a cell

pub fn nice_ticks(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    let span = hi - lo;
    if span <= 0.0 {
        return vec![lo];
    }
    let raw = span / n.max(1) as f64;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(raw);
    let mut out = vec![];
    let mut v = (lo / step).ceil() * step;
    while v <= hi + 1e-9 {
        out.push(v);
        v += step;
    }
    out
}

pub fn resample(xs: &[f64], m: usize) -> Vec<f64> {
    let n = xs.len();
    if n == 0 {
        return vec![0.0; m];
    }
    if m <= 1 {
        return vec![xs[n - 1]];
    }
    (0..m)
        .map(|i| {
            let f = i as f64 * (n - 1) as f64 / (m - 1) as f64;
            let j = f as usize;
            let k = (j + 1).min(n - 1);
            xs[j] + (xs[k] - xs[j]) * (f - j as f64)
        })
        .collect()
}

fn bucket(xs: &[f64], m: usize) -> Vec<f64> {
    let n = xs.len();
    (0..m)
        .map(|i| {
            let a = i * n / m;
            let b = ((i + 1) * n / m).max(a + 1).min(n);
            if a >= n { 0.0 } else { xs[a..b].iter().sum() }
        })
        .collect()
}

pub fn price_fmt(v: f64, refv: f64, span: f64) -> String {
    if refv >= 10_000.0 || span >= 50.0 {
        num(v, 0, true)
    } else if span < 0.05 {
        num(v, 4, true)
    } else if span < 1.0 {
        num(v, 3, true)
    } else {
        num(v, 2, true)
    }
}

#[inline]
fn cell(buf: &mut Buffer, x: u16, y: u16, sym: &str, st: Style) {
    if let Some(c) = buf.cell_mut((x, y)) {
        c.set_symbol(sym);
        c.set_style(st);
    }
}

/// Write a string at (x, y), at most `max` cells. Returns the x after it. A cell outside the
/// buffer writes nothing (like `cell_mut`), so a layout that overflows a short window clips
/// instead of panicking.
pub fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, max: u16, st: Style) -> u16 {
    if max == 0 || !buf.area.contains((x, y).into()) {
        return x;
    }
    buf.set_stringn(x, y, s, max as usize, st).0
}

/// Area chart: a thin, connected eighth-block line over a dim fill that fades by row.
pub fn render_chart(
    buf: &mut Buffer,
    area: Rect,
    prices: &[f64],
    volumes: &[f64],
    times: &[NaiveDateTime],
    tf: Tf,
    ref_line: Option<f64>,
    ref_label: &str,
) {
    let (width, height) = (area.width as i32, area.height as i32);
    if width < 12 || height < 4 || prices.len() < 2 {
        return;
    }
    let axis_w = 10i32;
    // expressions (and anything else without volume): give the volume rows to price
    let vol_rows = if !volumes.iter().any(|v| *v > 0.0) { 0 } else if height >= 16 { 3 } else if height >= 10 { 2 } else { 0 };
    let pw = (width - axis_w).max(10) as usize;
    let ph = (height - vol_rows - if vol_rows > 0 { 2 } else { 1 }).max(3) as usize;

    let up = prices[prices.len() - 1] >= prices[0];
    let line_col = if up { T::UP } else { T::DOWN };
    let fill_top = if up { T::UP_FILL } else { T::DOWN_FILL };
    let fills: Vec<Color> = (0..FILL_LEVELS)
        .map(|k| T::lerp(fill_top, T::PANEL, 0.1 + 0.6 * k as f64 / (FILL_LEVELS - 1) as f64))
        .collect();

    let (mut lo, mut hi) = (crate::model::min(prices), crate::model::max(prices));
    if let Some(r) = ref_line {
        lo = lo.min(r);
        hi = hi.max(r);
    }
    let mut pad = (hi - lo) * 0.08;
    if pad == 0.0 {
        pad = hi.abs() * 0.01;
    }
    if pad == 0.0 {
        pad = 1.0;
    }
    lo -= pad;
    hi += pad;
    let span = hi - lo;
    let sub_h = (ph * 8) as i32;
    let ys = resample(prices, pw);
    let heights: Vec<i32> =
        ys.iter().map(|v| (((v - lo) / span * sub_h as f64).round() as i32).clamp(1, sub_h)).collect();
    let bottoms: Vec<i32> = (0..pw)
        .map(|c| {
            let nb = heights[c.saturating_sub(1)].min(heights[(c + 1).min(pw - 1)]);
            (heights[c] - LINE_W).min(nb).max(0)
        })
        .collect();

    let row_of = |v: f64| ph - 1 - (((v - lo) / span * ph as f64) as usize).min(ph - 1);
    let mut tick_rows: Vec<Option<f64>> = vec![None; ph];
    for t in nice_ticks(lo, hi, (ph / 4).max(2)) {
        tick_rows[row_of(t)] = Some(t);
    }
    let last = prices[prices.len() - 1];
    let last_row = row_of(last);
    let ref_row = ref_line.map(row_of);

    let (x0, y0) = (area.x, area.y);
    let s_line = fg(line_col).bg(T::PANEL);
    let s_full = Style::new().bg(line_col);
    for r in 0..ph {
        let y = y0 + r as u16;
        let cell_bottom = ((ph - 1 - r) * 8) as i32;
        let fill = fills[(r * FILL_LEVELS / ph).min(FILL_LEVELS - 1)];
        let s_fill = Style::new().bg(fill);
        let s_split = fg_bg(fill, line_col);
        let is_tick = tick_rows[r].is_some();
        for c in 0..pw {
            let x = x0 + c as u16;
            let (top, bot) = (heights[c], bottoms[c]);
            let k_top = top - cell_bottom;
            if k_top <= 0 {
                if Some(r) == ref_row {
                    cell(buf, x, y, if c % 2 == 0 { "╌" } else { " " }, fg(T::RULE));
                } else if is_tick && c % 4 == 0 {
                    cell(buf, x, y, "·", fg(T::GRID));
                }
            } else if cell_bottom + 8 <= bot {
                if Some(r) == ref_row && c % 2 == 0 {
                    // the reference stays visible through the fill (an alert's level often sits under it)
                    cell(buf, x, y, "╌", fg_bg(T::lerp(T::RULE, fill, 0.35), fill));
                } else {
                    cell(buf, x, y, " ", s_fill);
                }
            } else if k_top < 8 {
                cell(buf, x, y, EIGHTHS[k_top as usize], s_line);
            } else if bot > cell_bottom {
                cell(buf, x, y, EIGHTHS[(bot - cell_bottom) as usize], s_split);
            } else {
                cell(buf, x, y, " ", s_full);
            }
        }
        let ax = x0 + pw as u16;
        let aw = (width as usize - pw) as u16;
        if r == last_row {
            cell(buf, ax, y, "◀", fg(line_col));
            let lab = format!(" {:>w$}", price_fmt(last, hi, span), w = axis_w as usize - 2);
            let lab: String = lab.chars().take(axis_w as usize - 1).collect();
            put(buf, ax + 1, y, &lab, aw.saturating_sub(1), fg_bg(T::BG, line_col).add_modifier(Modifier::BOLD));
        } else if let Some(t) = tick_rows[r] {
            put(buf, ax, y, "┤ ", aw, fg(T::GRID));
            let lab = format!("{:>w$}", price_fmt(t, hi, span), w = axis_w as usize - 2);
            put(buf, ax + 2, y, &lab, aw.saturating_sub(2), fg(T::MUTED));
        } else if Some(r) == ref_row {
            put(buf, ax, y, "┤ ", aw, fg(T::GRID));
            put(buf, ax + 2, y, &format!("{ref_label:>8}"), aw.saturating_sub(2), fg(T::DIM));
        } else {
            cell(buf, ax, y, "│", fg(T::GRID));
        }
    }

    let mut y = y0 + ph as u16;
    let ax = x0 + pw as u16;
    if vol_rows > 0 {
        cell(buf, ax, y, "│", fg(T::GRID));
        y += 1;
        let vb = bucket(volumes, pw);
        let vmax = vb.iter().copied().fold(0.0, f64::max);
        let vmax = if vmax > 0.0 { vmax } else { 1.0 };
        for vr in 0..vol_rows {
            let level_top = ((vol_rows - vr) * 8) as f64;
            for (c, v) in vb.iter().enumerate() {
                let k = (v / vmax * (vol_rows * 8) as f64 - (level_top - 8.0)).clamp(0.0, 8.0) as usize;
                if k > 0 {
                    cell(buf, x0 + c as u16, y, EIGHTHS[k], fg(T::VOL));
                }
            }
            cell(buf, ax, y, "│", fg(T::GRID));
            if vr == 0 {
                put(buf, ax + 1, y, " vol", 4, fg(T::DIM));
            }
            y += 1;
        }
    }
    // time axis
    let mut axis = vec![b' '; pw];
    for (pos, lab) in time_labels(times, tf, pw) {
        let l = lab.len();
        if pos + l <= pw && axis[pos.saturating_sub(1)..(pos + l + 1).min(pw)].iter().all(|&b| b == b' ') {
            axis[pos..pos + l].copy_from_slice(lab.as_bytes());
            put(buf, x0 + pos as u16, y, &lab, l as u16, fg(T::MUTED));
        }
    }
    put(buf, ax, y, "└─────────", (width as usize - pw) as u16, fg(T::GRID));
}

fn time_labels(times: &[NaiveDateTime], tf: Tf, pw: usize) -> Vec<(usize, String)> {
    let n = times.len();
    let mut out = vec![];
    let mut prev: Option<i64> = None;
    for (i, t) in times.iter().enumerate() {
        let (key, lab) = match tf {
            Tf::D1 => (if t.minute() == 0 || i == 0 { Some(t.hour() as i64) } else { None }, t.format("%H:%M").to_string()),
            Tf::D5 => (Some(t.date().num_days_from_ce() as i64), t.format("%a %d").to_string()),
            Tf::M1 => (Some(t.iso_week().week() as i64), t.format("%d %b").to_string()),
            _ => (
                Some(t.year() as i64 * 12 + t.month() as i64),
                if t.month() != 1 { t.format("%b").to_string() } else { t.format("%Y").to_string() },
            ),
        };
        if key.is_some() && key != prev {
            out.push((i * (pw - 1) / (n - 1).max(1), lab));
            prev = key;
        }
    }
    out
}

/// Solid block sparkline, lightly smoothed, written at (x, y).
pub fn spark(buf: &mut Buffer, x: u16, y: u16, values: &[f64], width: usize, st: Style) {
    if width == 0 || values.len() < 2 {
        return;
    }
    let raw = resample(values, width);
    let v: Vec<f64> = (0..raw.len())
        .map(|i| if i == 0 { raw[0] } else { (raw[i - 1] + raw[i]) / 2.0 })
        .collect();
    let (lo, hi) = (crate::model::min(&v), crate::model::max(&v));
    let rng = if hi - lo == 0.0 { 1.0 } else { hi - lo };
    for (i, x_) in v.iter().enumerate() {
        let k = (((x_ - lo) / rng * (SPARK.len() as f64 - 0.001)) as usize).min(SPARK.len() - 1);
        cell(buf, x + i as u16, y, SPARK[k], st);
    }
}
