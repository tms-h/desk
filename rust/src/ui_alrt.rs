//! ALRT drawing (desk/alerts.py): one row per rule with its live value on a track around the level
//! (the side that fires is shaded), the distance to go, armed / past state and the last time it
//! fired; the selected rule's history sits below with the level drawn across it.
use crate::app::{App, Focus};
use crate::expr as E;
use crate::store::Rule;
use crate::theme::{self as T, fg, fg_bg};
use crate::ui::{self, Ln, draw_ln};
use crate::ui_opt::{self, st};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};

const ZONE_RAIL: Color = T::rgb(0x5a4520);
const CHART_RULE: Color = T::rgb(0x1a1f28);

fn val_fmt(v: Option<f64>, field: &str) -> String {
    match v {
        None => "—".into(),
        Some(v) if field == "IV30" => format!("{:.1}", v * 100.0),
        Some(v) => crate::model::num(v, if v.abs() < 10.0 { 4 } else { 2 }, true),
    }
}

/// ("↑2.7%", colour): how far the value must still move to fire, or "past".
fn away(v: Option<f64>, r: &Rule) -> (String, Color) {
    let Some(v) = v else { return (String::new(), T::DIM) };
    if E::holds(v, &r.a.op, r.a.level) {
        return ("past".into(), T::ACCENT);
    }
    let d = r.a.level - v;
    let arrow = if d > 0.0 { "↑" } else { "↓" };
    if r.a.field == "IV30" {
        return (format!("{arrow}{:.1} vol", d.abs() * 100.0), T::MUTED);
    }
    let base = if v.abs() != 0.0 { v.abs() } else { 1.0 };
    (format!("{arrow}{:.1}%", d.abs() / base * 100.0), T::MUTED)
}

/// A track of level ±10%: the firing side shaded, ┃ the level, ● the value (bright when past).
fn gauge(v: Option<f64>, r: &Rule, width: usize) -> Ln {
    let pos = E::alert_gauge(v, r.a.level, 0.10);
    let mid = width / 2;
    let fire_right = matches!(r.a.op.as_str(), ">" | ">=");
    let dot = pos.map(|p| ((p * (width - 1) as f64).round_ties_even() as usize).min(width - 1));
    let past = v.is_some_and(|v| E::holds(v, &r.a.op, r.a.level));
    let mut t = Ln::new();
    for c in 0..width {
        let zone = if fire_right { c > mid } else { c < mid };
        let bg = zone.then_some(T::ACCENT_BG);
        if Some(c) == dot {
            t.push("●", st(Some(if past { T::ACCENT } else { T::TEXT }), bg, true));
        } else if c == mid {
            t.push("┃", st(Some(T::ACCENT), bg, false));
        } else {
            t.push("─", st(Some(if zone { ZONE_RAIL } else { T::GRID }), bg, false));
        }
    }
    t
}

/// Draws the ALRT screen; returns the command line's rectangle (for completions).
pub fn draw(buf: &mut Buffer, area: Rect, app: &App) -> Rect {
    let (w, h) = (area.width, area.height);
    title(buf, Rect::new(1, 0, w.saturating_sub(2), 1), app);
    let body = Rect::new(1, 2, w.saturating_sub(2), h.saturating_sub(6));
    draw_body(buf, body, app);
    let cmd = Rect::new(1, h - 3, w.saturating_sub(2), 1);
    cmdline(buf, cmd, app);
    ui::draw_hints(buf, Rect::new(1, h - 2, w.saturating_sub(2), 1), app);
    ui_opt::draw_status(buf, Rect::new(1, h - 1, w.saturating_sub(2), 1), app);
    cmd
}

fn title(buf: &mut Buffer, rr: Rect, app: &App) {
    let armed = app.alerts.iter().filter(|r| app.alert_state(r).1 == Some(true)).count();
    let mut t = Ln::new()
        .s(" ALRT ", st(Some(T::BG), Some(T::ACCENT), true))
        .s(format!("  {} rules  ", app.alerts.len()), st(Some(T::ACCENT), None, true))
        .s(format!("{armed} armed"), fg(T::MUTED));
    if app.demo {
        t.push("   SIMULATED", fg(T::DIM));
    }
    draw_ln(buf, rr.x, rr.y, rr.width, &t);
}

fn cmdline(buf: &mut Buffer, rr: Rect, app: &App) {
    let focused = app.focus == Focus::Cmd;
    let mut ln = Ln::new().s(" ALRT ", st(Some(T::BG), Some(T::ACCENT), true)).s(" ❯ ", fg(T::ACCENT));
    if !app.cmd.is_empty() || focused {
        ln.push(app.cmd.clone(), fg(T::TEXT));
    }
    if focused {
        ln.push(" ", fg_bg(T::BG, T::ACCENT));
    }
    if app.cmd.is_empty() {
        ln.push("command:  ALRT NVDA > 220 · ALRT NVDA/AMD < 0.4 · ALRT NVDA IV30 > 45 · ALRT DEL 2", fg(T::DIM));
    }
    crate::mouse::add(rr, crate::mouse::Hit::Pane(crate::mouse::List::Comp));
    draw_ln(buf, rr.x, rr.y, rr.width, &ln);
}

fn draw_body(buf: &mut Buffer, a: Rect, app: &App) {
    let (w, h) = (a.width as usize, a.height as usize);
    if app.alerts.is_empty() {
        let mut t = Ln::new().s("  no alerts    ", fg(T::DIM));
        for ex in ["ALRT NVDA > 220", "ALRT NVDA/AMD < 0.4", "ALRT NVDA IV30 > 45"] {
            t.push(ex, fg(T::MUTED));
            t.push("    ", Style::new());
        }
        draw_ln(buf, a.x, a.y + 1, a.width, &t);
        return;
    }
    let sel = app.alrt.as_ref().map_or(0, |v| v.sel).min(app.alerts.len() - 1);
    let rows: Vec<(&Rule, Option<f64>, Option<bool>)> = app.alerts.iter().map(|r| (r, app.alert_state(r).0, app.alert_state(r).1)).collect();
    let rule_w = rows.iter().map(|(r, _, _)| E::alert_text(&r.a).chars().count()).max().unwrap_or(0).max(8) + 2;
    let now_w = rows.iter().map(|(r, v, _)| val_fmt(*v, &r.a.field).chars().count()).max().unwrap_or(0).max(6) + 2;
    let tail_w = 12 + 9 + 14;
    let mut gw = (w as i64 - 5 - rule_w as i64 - now_w as i64 - tail_w - 4).clamp(9, 61) as usize;
    gw -= 1 - gw % 2; // odd: the level sits in the middle
    let mut track: Vec<char> = vec![' '; gw];
    let labels: &[(usize, &str)] = if gw >= 17 { &[(0, "−10%"), (gw / 2 - 2, "level"), (gw - 4, "+10%")] } else { &[(gw / 2 - 2, "level")] };
    for &(pos, lab) in labels {
        for (k, ch) in lab.chars().enumerate() {
            if pos + k < gw {
                track[pos + k] = ch;
            }
        }
    }
    let hdr = Ln::new()
        .s(format!("  {:<3}{:<rule_w$}{:>now_w$}  ", "#", "RULE", "NOW"), fg(T::DIM))
        .s(track.iter().collect::<String>() + "  ", fg(T::DIM))
        .s(format!("{:<10}  {:<9}{:<14}", "TO GO", "STATE", "FIRED"), fg(T::DIM));
    let mut y = a.y;
    draw_ln(buf, a.x, y, a.width, &hdr);
    y += 1;
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    for (i, (r, v, armed)) in rows.iter().enumerate() {
        if (y - a.y) as usize >= h {
            break;
        }
        let selected = i == sel;
        let rule = E::alert_text(&r.a);
        let mut line = Ln::new()
            .s(if selected { "▌ " } else { "  " }, fg(T::ACCENT))
            .s(format!("{:<3}", i + 1), fg(T::DIM))
            .s(format!("{rule:<rule_w$}"), st(Some(if selected { T::ACCENT } else { T::TEXT }), None, true))
            .s(format!("{:>now_w$}  ", val_fmt(*v, &r.a.field)), fg(T::TEXT));
        line.append(gauge(*v, r, gw));
        let (aw, col) = away(*v, r);
        line.push(format!("  {aw:<10}"), st(Some(col), None, aw == "past"));
        let (state, scol) = match (v, armed) {
            (None, _) => ("no data", T::DIM),
            (_, Some(true)) => ("● armed", T::UP),
            _ => ("○ reset", T::MUTED), // past the level: fires again after it crosses back
        };
        line.push(format!("{state:<9}"), fg(scol));
        let f = if r.fired.is_empty() { "—".to_string() } else { r.fired.clone() };
        let shown = if f.starts_with(&today) {
            f.chars().skip(11).collect()
        } else if f.chars().count() > 5 {
            f.chars().skip(5).collect()
        } else {
            f.clone()
        };
        line.push(shown, fg(if r.fired.starts_with(&today) { T::ACCENT } else { T::DIM }));
        if selected {
            for sp in line.0.iter_mut() {
                sp.1 = sp.1.bg(T::SELECT_BG);
            }
        }
        draw_ln(buf, a.x, y, a.width, &line);
        y += 1;
    }
    let used = 1 + rows.len();
    let ch = h as i64 - used as i64 - 2;
    if ch >= 6 {
        let top = a.y + used as u16 + 1;
        chart(buf, Rect::new(a.x, top, a.width, ch as u16), app, rows[sel].0);
    }
}

fn chart(buf: &mut Buffer, r: Rect, app: &App, rule: &Rule) {
    let w = r.width as usize;
    let title = format!(" {}  ·  {}", E::alert_text(&rule.a), if rule.a.field == "IV30" { "IV30 recorded history" } else { "6M" });
    let n = title.chars().count();
    let t = Ln::new().s(title, st(Some(T::MUTED), None, true)).s("─".repeat(w.saturating_sub(n + 2)), fg(CHART_RULE));
    draw_ln(buf, r.x, r.y, r.width, &t);
    let (prices, times, tf) = app.alert_history(rule);
    if prices.len() < 2 {
        draw_ln(buf, r.x, r.y + 2, r.width, &Ln::new().s("  no history yet", fg(T::DIM)));
        return;
    }
    let area = Rect::new(r.x, r.y + 1, r.width, r.height.saturating_sub(1));
    crate::chart::render_chart(buf, area, &prices, &[], &times, tf, Some(rule.a.level), "level");
}
