//! OMON (chain) and SKEW (smile + term) screens, drawn into the frame buffer.
//! A port of the redesigned desk/research.py views: encode, don't print; exact figures only in
//! the selected strike's card.
use crate::app::{App, Focus};
use crate::chart::{nice_ticks, put};
use crate::options::{self as O, Chain, Leg, Row};
use crate::research::{Func, Research, last_close};
use crate::theme::{self as T, fg, fg_bg, on};
use crate::ui::{self, Ln, draw_ln};
use chrono::Utc;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::collections::HashMap;
use std::time::Instant;

const TICKS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
const GUIDE: Color = Color::Rgb(0x1a, 0x1f, 0x28);
/// bid/ask cell tint at a spread of MAX_SPREAD_VOL vol points
const WIDE: Color = Color::Rgb(0x9a, 0x6a, 0x34);
/// how far the widest spread pulls the cell toward WIDE
const WIDE_MIX: f64 = 0.4;
const HEAT_LO: Color = Color::Rgb(0x12, 0x26, 0x3a);
const HEAT_HI: Color = Color::Rgb(0x3d, 0x24, 0x12);
const COMPARE: Color = Color::Rgb(0x4b, 0x53, 0x63);
const LIQ_MAX: usize = 26;

pub(crate) fn st(f: Option<Color>, b: Option<Color>, bold: bool) -> Style {
    let mut s = Style::new();
    if let Some(c) = f {
        s = s.fg(c);
    }
    if let Some(c) = b {
        s = s.bg(c);
    }
    if bold { s.add_modifier(Modifier::BOLD) } else { s }
}

/// A write head on one row: each `s` call appends at the cursor, clipped at the right edge.
struct Pen<'a> {
    buf: &'a mut Buffer,
    x: u16,
    y: u16,
    end: u16,
}
impl<'a> Pen<'a> {
    fn new(buf: &'a mut Buffer, x: u16, y: u16, w: u16) -> Self {
        Pen { buf, x, y, end: x.saturating_add(w) }
    }
    fn s(&mut self, t: &str, style: Style) {
        if self.x < self.end && !t.is_empty() {
            self.x = put(self.buf, self.x, self.y, t, self.end - self.x, style);
        }
    }
    fn pad(&mut self, n: usize, style: Style) {
        if n > 0 {
            self.s(&" ".repeat(n), style);
        }
    }
}

fn clen(s: &str) -> usize {
    s.chars().count()
}
fn rj(s: &str, w: usize) -> String {
    format!("{s:>w$}")
}
fn lj(s: &str, w: usize) -> String {
    format!("{s:<w$}")
}
/// Python's str.center (odd padding goes left when the width is odd).
fn center(s: &str, w: usize) -> String {
    let n = clen(s);
    if n >= w {
        return s.to_string();
    }
    let marg = w - n;
    let left = marg / 2 + (marg & w & 1);
    format!("{}{}{}", " ".repeat(left), s, " ".repeat(marg - left))
}

pub fn px(v: f64) -> String {
    if v < 1000.0 { format!("{v:.2}") } else { crate::model::num(v, 0, true) }
}
fn px_opt(v: Option<f64>) -> String {
    v.map(px).unwrap_or_else(|| "–".into())
}
pub fn strike(k: f64) -> String {
    if k == k.trunc() {
        format!("{k:.0}")
    } else {
        let s = format!("{k:.2}");
        s.trim_end_matches('0').to_string()
    }
}
fn compact(n: f64) -> String {
    if n >= 1e6 {
        format!("{:.1}M", n / 1e6)
    } else if n >= 1e4 {
        format!("{:.0}k", n / 1e3)
    } else if n >= 1e3 {
        format!("{:.1}k", n / 1e3)
    } else {
        format!("{n:.0}")
    }
}
fn short_date(d: chrono::NaiveDate) -> String {
    d.format("%d %b").to_string().trim_start_matches('0').to_string()
}
fn delta_txt(d: Option<f64>) -> String {
    match d {
        None => String::new(),
        Some(d) if d.abs() >= 0.995 => "1.0".into(),
        Some(d) => format!(".{:02}", (d.abs() * 100.0).round() as i64),
    }
}

// ---------------------------------------------------------------- screen chrome

pub fn draw(buf: &mut Buffer, area: Rect, app: &mut App) -> Rect {
    let r = app.research.as_ref().unwrap();
    let w = area.width;
    let h = area.height;
    draw_head(buf, Rect::new(1, 1, w.saturating_sub(2), 1), app, r);
    let panel_r = Rect::new(1, 2, w.saturating_sub(2), h.saturating_sub(5));
    let focused = app.focus != Focus::Cmd;
    let sub = if app.demo { "SIMULATED" } else { "" };
    let inner = ui::panel(buf, panel_r, &Ln::new(), sub, focused);
    let mut scroll: Option<(usize, Option<usize>)> = None;
    match r.func {
        _ if dead_body(buf, inner, app, r) => {}
        Func::Omon => draw_omon(buf, inner, app, r),
        Func::Skew => draw_skew(buf, inner, app, r),
        f if f.is_rv() => crate::ui_rv::draw(buf, inner, app, r),
        _ => scroll = Some(draw_data(buf, inner, app, r)),
    }
    let cmd = Rect::new(1, h - 3, w.saturating_sub(2), 1);
    draw_cmdline(buf, cmd, app, r);
    ui::draw_hints(buf, Rect::new(1, h - 2, w.saturating_sub(2), 1), app);
    draw_status(buf, Rect::new(1, h - 1, w.saturating_sub(2), 1), app);
    if let (Some((top, sel)), Some(r)) = (scroll, app.research.as_mut()) {
        // keep scroll and cursor within what was drawn, so keys never run off the end
        r.top = top;
        if let Some(s) = sel {
            r.fa_sel = s;
        }
    }
    cmd
}

/// No options on Yahoo: one centred line saying so, with the US proxy that ⏎ or a click opens.
pub(crate) fn dead_body(buf: &mut Buffer, a: Rect, app: &App, r: &Research) -> bool {
    let Some((line, go)) = app.dead_line(r) else { return false };
    let (why, proxy) = match line.split_once(" · ") {
        Some((w, p)) => (w.to_string(), format!(" · {p}")),
        None => (line, String::new()),
    };
    let ln = Ln::new().s(why, fg(T::DIM)).s(proxy, fg(T::ACCENT));
    let w = (ln.width() as u16).min(a.width);
    let (x, y) = (a.x + (a.width - w) / 2, a.y + a.height.saturating_sub(1) / 2);
    draw_ln(buf, x, y, w, &ln);
    if go.is_some() {
        crate::mouse::add(Rect::new(x, y, w, 1), crate::mouse::Hit::Key(crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Enter)));
    }
    true
}

/// HIVG/DES/FA/EE/ANR: lines from ui_fund, scrolled. Returns the clamped (top, cursor row).
pub(crate) fn draw_data(buf: &mut Buffer, a: Rect, app: &App, r: &Research) -> (usize, Option<usize>) {
    let (w, h) = (a.width as usize, a.height as usize);
    if w < 20 || h < 4 {
        return (r.top, None);
    }
    let (lines, focus, sel) = crate::ui_fund::body(app, r, w, h);
    let mut top = r.top;
    if r.func != Func::Hivg {
        if let Some(f) = focus {
            top = top.max((f + 1).saturating_sub(h)).min(f);
        }
        top = top.min(lines.len().saturating_sub(h));
    } else {
        top = 0;
    }
    for (i, ln) in lines.iter().skip(top).take(h).enumerate() {
        draw_ln(buf, a.x, a.y + i as u16, a.width, ln);
    }
    (top, sel)
}

fn chip(label: &str, value: &str, colour: Color) -> Ln {
    Ln::new().s(format!(" {label} "), fg_bg(T::DIM, T::RAISED)).s(format!("{value} "), st(Some(colour), Some(T::RAISED), true))
}

/// The loaded security's freshness chip, on screens about one security (not EQS/ETF/ADR/FVD lists).
pub(crate) fn fresh_chip(app: &App, r: &Research) -> Option<Ln> {
    if r.func.is_market() || matches!(r.func, Func::Etf | Func::Adr | Func::Fvd | Func::Pnl) {
        return None;
    }
    ui::fresh_label(app, r.sec).map(|(t, c)| ui::fresh_chip(&t, c))
}

pub(crate) fn chips(app: &App, r: &Research, room: usize) -> Ln {
    if r.func.is_rv() || !r.func.is_options() {
        let mut items = if r.func.is_rv() { crate::ui_rv::chips(app, r) } else { crate::ui_fund::chips(app, r) };
        items.extend(fresh_chip(app, r));
        return fill_chips(items, room);
    }
    let (ch, _) = r.chain(&app.opt, r.exp_i);
    let sec = &app.all[r.sec];
    let mut items = vec![];
    let spot = ch.map(|c| c.spot).filter(|s| *s != 0.0).or((sec.has_quote || app.demo).then_some(sec.last).filter(|v| *v != 0.0));
    if let Some(s) = spot {
        let mv = (sec.has_quote || app.demo).then_some(sec.chg_pct);
        let mut val = px(s);
        if let Some(m) = mv {
            val += &format!(" {}{:.1}%", if m >= 0.0 { "▲" } else { "▼" }, m.abs());
        }
        let c = match mv {
            None => T::TEXT,
            Some(m) if m >= 0.0 => T::UP,
            _ => T::DOWN,
        };
        items.push(chip("SPOT", &val, c));
    }
    if let Some(ch) = ch {
        let atm = O::fit_atm(ch).filter(|v| *v != 0.0);
        items.push(chip("ATM IV", &atm.map(|a| format!("{:.0}%", a * 100.0)).unwrap_or("–".into()), T::ACCENT));
        let rr = O::rr25(ch).map(|v| crate::model::sgn(v * 100.0, 1).replace('-', "−")).unwrap_or("–".into());
        if let (Some(c), Some(p)) = (O::iv_at_delta(ch, 0.25, true), O::iv_at_delta(ch, -0.25, false)) {
            crate::explain::set_worked("RR", || crate::explain::rr_line(c * 100.0, p * 100.0, 0, &rr));
        }
        items.push(chip("RR", &rr, T::TEXT));
        items.push(chip("", &format!("{}d", O::dte(ch.expiry, Utc::now())), T::TEXT));
    }
    let now = Utc::now();
    if !app.demo {
        // which prices these are, when Yahoo has zeroed the chain out of hours
        let src = match ch.map(|c| c.quotes) {
            Some(O::Quotes::Saved(at)) => Some(chip("quotes", &et_stamp(at, true), T::ACCENT)),
            Some(O::Quotes::Last(close)) => Some(chip("lasts", &et_stamp(close, false), T::MUTED)),
            // Yahoo's own quotes with the market shut: the ones left from the close
            Some(O::Quotes::Live) if !ui::market_status(now).0 => {
                Some(chip("quotes", &format!("{} close", et_stamp(O::last_session(now).1, false)), T::ACCENT))
            }
            _ => None,
        };
        let has_src = src.is_some();
        if let Some(c) = src {
            items.insert(usize::from(spot.is_some()), c);
        }
        if let Some(c) = fresh_chip(app, r) {
            items.insert(usize::from(spot.is_some()) + usize::from(has_src), c); // right after the spot it dates
        } else if !ui::market_status(now).0 && !has_src {
            items.push(chip("quotes", &last_close(now), T::ACCENT));
        }
        if ui::market_status(now).0
            && !has_src
            && let Some(s) = r.slot(&app.opt, r.exp_i).filter(|s| s.chain.is_some())
        {
            let age = (now - s.fetched).num_seconds().max(0);
            let v = if age < 120 { format!("{age}s ago") } else { format!("{}m ago", age / 60) };
            items.push(chip("updated", &v, T::MUTED));
        }
    }
    if r.func == Func::Skew
        && let Some(c) = r.compare
        && let Some(d) = r.expiries.get(c)
    {
        items.push(chip("vs", &short_date(*d), T::MUTED));
    }
    fill_chips(items, room)
}

/// "Fri 15:59 ET" (with time) or "Fri" for a unix time, in New York; the date instead of the day
/// once it is a week old.
fn et_stamp(t: i64, time: bool) -> String {
    let Some(d) = chrono::DateTime::from_timestamp(t, 0) else { return String::new() };
    let et = d.with_timezone(&chrono_tz::America::New_York);
    let day = if (Utc::now() - d).num_days() >= 6 { short_date(et.date_naive()) } else { et.format("%a").to_string() };
    if time { format!("{day} {} ET", et.format("%H:%M")) } else { day }
}

fn fill_chips(items: Vec<Ln>, room: usize) -> Ln {
    let mut out = Ln::new();
    for c in items {
        if out.width() + c.width() + 1 > room {
            continue; // a narrower chip further on may still fit (ATM IV after a long date)
        }
        if out.width() > 0 {
            out.push(" ", Style::new());
        }
        out.append(c);
    }
    out
}

fn draw_head(buf: &mut Buffer, rr: Rect, app: &App, r: &Research) {
    let sec = &app.all[r.sec];
    let w = rr.width as usize;
    let mut head = Ln::new()
        .s(format!(" {} ", r.func.label()), st(Some(T::BG), Some(T::ACCENT), true))
        .s(format!("  {} ", sec.ticker), st(Some(T::ACCENT), None, true))
        .s(sec.name.clone(), fg(T::MUTED));
    let market = match r.func {
        Func::Etf => "  premium / discount to NAV",
        Func::Adr => "  ADR vs home listing",
        Func::Fvd => "  index futures fair value",
        Func::Pnl => "  book P&L by greek",
        f if f.is_market() => crate::ui_mkt::label(f),
        _ => "",
    };
    if !market.is_empty() {
        // a market screen: what it shows, not the loaded name
        head = Ln::new().s(format!(" {} ", r.func.label()), st(Some(T::BG), Some(T::ACCENT), true)).s(market, fg(T::MUTED));
    }
    let c = chips(app, r, w.saturating_sub(head.width() + 6));
    // rv screens' heads run to the panel edge (desk/rv/common.py paint_chips_only)
    let edge = if r.func.is_rv() { 0 } else { 2 };
    let gap = (w as i64 - edge - head.width() as i64 - c.width() as i64).max(2) as usize;
    head.push(" ".repeat(gap), Style::new());
    head.append(c);
    draw_ln(buf, rr.x, rr.y, rr.width, &head);
}

fn draw_cmdline(buf: &mut Buffer, rr: Rect, app: &App, r: &Research) {
    let sec = &app.all[r.sec];
    let focused = app.focus == Focus::Cmd;
    let mut ln = Ln::new()
        .s(format!(" {} ", sec.ticker), st(Some(T::BG), Some(T::ACCENT), true))
        .s(" ❯ ", fg(T::ACCENT));
    if !app.cmd.is_empty() || focused {
        ln.push(app.cmd.clone(), fg(T::TEXT));
    }
    if focused {
        ln.push(" ", fg_bg(T::BG, T::ACCENT));
    }
    if app.cmd.is_empty() && r.func == Func::Pnl {
        ln.push("command:  PNL ADD NVDA 20NOV26 215C +2  ·  PNL RM 1  ·  esc back", fg(T::DIM));
    } else if app.cmd.is_empty() && r.func.is_market() {
        ln.push(format!("command:  EQS · MOST · GC · WIRP · {} GP · esc back", sec.ticker), fg(T::DIM));
    } else if app.cmd.is_empty() {
        ln.push(format!("command:  {} {}  ·  {}  ·  GP  ·  esc back", sec.ticker, r.func.label(), r.func.swap().label()), fg(T::DIM));
    }
    crate::mouse::add(rr, crate::mouse::Hit::Pane(crate::mouse::List::Comp));
    draw_ln(buf, rr.x, rr.y, rr.width, &ln);
}

pub(crate) fn draw_status(buf: &mut Buffer, rr: Rect, app: &App) {
    let w = rr.width as usize;
    let mut left = Ln::new();
    if let Some((m, until)) = &app.status_msg
        && Instant::now() < *until
    {
        left.push(format!(" {m}"), fg(T::ACCENT));
        ui::flash_hit(rr, 0, &left, app);
    }
    let right = if app.demo {
        Ln::new().s("SIMULATED · 15m delayed ", fg(T::DIM))
    } else {
        ui::app_data_label(app, w)
    };
    let gap = (w as i64 - left.width() as i64 - right.width() as i64).max(1) as usize;
    left.push(" ".repeat(gap), Style::new());
    left.append(right);
    draw_ln(buf, rr.x, rr.y, rr.width, &left);
}

pub fn hints(func: Func) -> Vec<(&'static str, &'static str)> {
    match func {
        Func::Omon => vec![("↑↓ j k", "strike"), ("[ ]", "expiry"), ("0", "ATM"), ("tab", "SKEW"), ("a-z", "command"), ("esc", "back")],
        Func::Skew => vec![("[ ]", "expiry"), ("c", "compare"), ("m", "strike/%"), ("tab", "OMON"), ("a-z", "command"), ("esc", "back")],
        f if f.is_rv() => crate::ui_rv::hints(f),
        _ => crate::ui_fund::hints(func),
    }
}

/// Two rows: an ATM-IV tick above each expiry (the term structure at a glance), then the dates.
fn expiry_strip(buf: &mut Buffer, x: u16, y: u16, w: u16, app: &App, r: &Research) {
    if r.expiries.is_empty() {
        put(buf, x, y + 1, &format!(" {}", r.exp_note), w, fg(T::DIM));
        return;
    }
    let term: HashMap<usize, Option<f64>> = r.term(&app.opt, Utc::now()).into_iter().map(|(i, _, v)| (i, v)).collect();
    let vals: Vec<f64> = term.values().flatten().copied().filter(|v| *v != 0.0).collect();
    let (lo, hi) = if vals.is_empty() { (0.0, 1.0) } else { (crate::model::min(&vals), crate::model::max(&vals)) };
    let labels: Vec<String> = r.expiries.iter().map(|d| short_date(*d)).collect();
    let cell = labels.iter().map(|l| clen(l)).max().unwrap_or(6) + 2;
    let n_fit = ((w as usize).saturating_sub(4) / cell).max(1);
    let start = (r.exp_i as i64 - n_fit as i64 / 2).min(labels.len() as i64 - n_fit as i64).max(0) as usize;
    let mut ticks = Pen::new(buf, x, y, w);
    ticks.s("  ", Style::new());
    for i in start..labels.len().min(start + n_fit) {
        let sel = i == r.exp_i;
        let g = match term.get(&i).copied().flatten().filter(|v| *v != 0.0) {
            Some(v) if hi > lo => TICKS[1 + ((v - lo) / (hi - lo) * 7.0).round() as usize],
            Some(_) => TICKS[4],
            None => " ",
        };
        ticks.s(&center(g, cell), fg(if sel { T::ACCENT } else { T::DIM }));
    }
    let mut labs = Pen::new(buf, x, y + 1, w);
    labs.s(if start > 0 { "‹ " } else { "  " }, fg(T::DIM));
    // ᴱ: the first expiry after the next earnings print (EM)
    let e_exp = app.opt.em_post.get(&r.ysym).copied();
    for (i, lab) in labels.iter().enumerate().take(start + n_fit).skip(start) {
        let s = if i == r.exp_i { st(Some(T::BG), Some(T::ACCENT), true) } else { fg(T::DIM) };
        crate::mouse::add(Rect::new(labs.x, y, cell as u16, 2), crate::mouse::Hit::Exp(i as i32 - r.exp_i as i32));
        if e_exp == Some(r.expiries[i]) {
            let left = (cell - clen(lab)) / 2;
            labs.s(&" ".repeat(left), Style::new());
            labs.s(lab, s);
            labs.s("ᴱ", fg(T::ACCENT));
            labs.s(&" ".repeat(cell - left - clen(lab) - 1), Style::new());
        } else {
            labs.s(&center(lab, cell), s);
        }
    }
    if start + n_fit < labels.len() {
        labs.s(" ›", fg(T::DIM));
    }
}

// ---------------------------------------------------------------- OMON

pub(crate) fn draw_omon(buf: &mut Buffer, a: Rect, app: &App, r: &Research) {
    if a.width < 20 || a.height < 6 {
        return;
    }
    let (w, h) = (a.width as usize, a.height as usize);
    expiry_strip(buf, a.x, a.y, a.width, app, r);
    let (ch, note) = r.chain(&app.opt, r.exp_i);
    let y0 = a.y + 3;
    let Some(ch) = ch.filter(|c| !c.rows.is_empty()) else {
        let n = if note.is_empty() { "loading…".to_string() } else { note };
        put(buf, a.x, y0, &format!("  {n}"), a.width, fg(T::DIM));
        return;
    };
    // the side card needs its full height (3 header rows + CARD_ROWS); a short wide window gets the bottom card
    let card_right = w >= 150 && h >= 6 + CARD_ROWS.len();
    let card_w = if card_right { 34 } else { 0 };
    // a short view (a Launchpad tile) gives its rows to strikes: the card would leave one row of chain
    let card_h = if card_right || h < 16 { 0 } else { 4 };
    let tw = w - card_w - if card_right { 2 } else { 0 };
    let th = h.saturating_sub(3 + card_h + usize::from(card_h > 0));
    let cur = r.index(ch);
    table(buf, a.x, y0, tw, th, ch, cur, &r.flash);
    let row = &ch.rows[cur];
    let labels = if card_right {
        card_v(buf, a.x + tw as u16 + 2, y0, card_w, ch, row)
    } else if card_h > 0 {
        card_h_draw(buf, a.x, y0 + th as u16 + 1, w, ch, row)
    } else {
        vec![]
    };
    for (key, rect) in &labels {
        crate::mouse::add(*rect, crate::mouse::Hit::Card(key));
    }
    // hover wins; else `?` mode shows the chosen label (the first one if it is not on screen)
    let hovered = match app.explain_hover {
        Some((crate::mouse::Hit::Card(k), rect)) => labels.iter().find(|l| **l == (k, rect)).copied(),
        _ => None,
    };
    *r.card_keys.borrow_mut() = labels.iter().map(|l| l.0).collect();
    let pick = hovered.or_else(|| {
        let k = r.explain?;
        labels.iter().find(|l| l.0 == k).or(labels.first()).copied()
    });
    if let Some((key, at)) = pick {
        let lab = if card_right { CARD_ROWS.iter().find(|k| k.0 == key).map(|k| k.1) } else { CARD_H.iter().find(|k| k.0 == key).map(|k| k.1) };
        let lab = if key == "mid" && matches!(ch.quotes, O::Quotes::Last(_)) { "last" } else { lab.unwrap_or(key) };
        explain_box(buf, a, at, card_right, key, lab, ch, row);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ColK {
    Liq,
    D,
    Iv,
    Bid,
    Ask,
}

/// Columns for one side, outermost first: liquidity bars, delta bar, IV, bid, ask.
fn specs(side: usize) -> Vec<(ColK, usize)> {
    let (num_w, iv_w, d_w) = (7, 4, 9);
    let fixed = 2 * num_w + iv_w + d_w + 4;
    let mut s = vec![(ColK::D, d_w), (ColK::Iv, iv_w), (ColK::Bid, num_w), (ColK::Ask, num_w)];
    let mut room = side as i64 - fixed as i64;
    if room < 6 {
        s = vec![(ColK::Iv, iv_w), (ColK::Bid, num_w), (ColK::Ask, num_w)];
        room = side as i64 - (2 * num_w + iv_w + 3) as i64;
    }
    if room >= 4 {
        s.insert(0, (ColK::Liq, LIQ_MAX.min(room as usize)));
    }
    s
}

/// Put side order: bid, ask, IV, then the rest outward.
fn put_order(s: &[(ColK, usize)]) -> Vec<(ColK, usize)> {
    let n = s.len();
    let mut o = vec![s[n - 2], s[n - 1], s[n - 3]];
    o.extend(s[..n - 3].iter().rev());
    o
}

struct Ctx<'a> {
    ch: &'a Chain,
    specs: Vec<(ColK, usize)>,
    side: usize,
    iv_lo: f64,
    iv_hi: f64,
    liq_max: f64,
    flash: &'a crate::research::Flash,
    /// Out of hours with no quotes: the session whose last trades are shown in place of bid/ask.
    session: Option<chrono::NaiveDate>,
}

fn last_session_of(ch: &Chain) -> Option<chrono::NaiveDate> {
    let O::Quotes::Last(close) = ch.quotes else { return None };
    chrono::DateTime::from_timestamp(close, 0).map(|d| d.with_timezone(&chrono_tz::America::New_York).date_naive())
}

const STRIKE_W: usize = 8;

#[allow(clippy::too_many_arguments)]
fn table(buf: &mut Buffer, x: u16, y: u16, w: usize, h: usize, ch: &Chain, cur: usize, flash: &crate::research::Flash) {
    let side = (w - STRIKE_W) / 2;
    let sp = specs(side);
    let legs: Vec<&Leg> = ch.rows.iter().flat_map(|r| [r.call.as_ref(), r.put.as_ref()]).flatten().collect();
    let mut ivs: Vec<f64> = legs.iter().filter(|l| l.usable() && !l.parity).filter_map(|l| l.iv).collect();
    ivs.sort_by(f64::total_cmp);
    let iv_lo = if ivs.is_empty() { 0.2 } else { ivs[ivs.len() / 10] };
    let iv_hi = if ivs.is_empty() { 0.6 } else { ivs[(ivs.len() - 1).min(ivs.len() * 9 / 10)] };
    let liq_max = legs.iter().map(|l| l.oi.max(l.vol)).max().unwrap_or(1).max(1) as f64;
    let ctx = Ctx { ch, specs: sp.clone(), side, iv_lo, iv_hi, liq_max, flash, session: last_session_of(ch) };

    // header
    let mut p = Pen::new(buf, x, y, w as u16);
    for call in [true, false] {
        let order = if call { sp.clone() } else { put_order(&sp) };
        let mut hdr = Ln::new();
        for (k, (name, wd)) in order.iter().enumerate() {
            let mut lab = match name {
                ColK::Liq if !ch.has_oi() => "━VOL",
                ColK::Liq => "OI ━VOL",
                ColK::D => "Δ",
                ColK::Iv => "IV",
                ColK::Bid if ctx.session.is_some() => "",
                ColK::Ask if ctx.session.is_some() => "LAST",
                ColK::Bid => "BID",
                ColK::Ask => "ASK",
            };
            if *name == ColK::Liq && *wd < clen(lab) {
                lab = "OI";
            }
            let right = call || matches!(name, ColK::Bid | ColK::Ask | ColK::Iv);
            let txt = if right { rj(lab, *wd) } else { lj(lab, *wd) };
            let col = if *name == ColK::Liq { if call { T::CALL } else { T::PUT } } else { T::DIM };
            hdr.push(txt, fg(col));
            if k < order.len() - 1 {
                hdr.push(" ", Style::new());
            }
        }
        if call {
            p.pad(side.saturating_sub(hdr.width()), Style::new());
            for (t, s) in &hdr.0 {
                p.s(t, *s);
            }
            p.pad(STRIKE_W, Style::new());
        } else {
            for (t, s) in &hdr.0 {
                p.s(t, *s);
            }
        }
    }

    let rows = &ch.rows;
    let body_h = h.saturating_sub(2).max(1);
    let top = (cur as i64 - body_h as i64 / 2).min(rows.len() as i64 - body_h as i64).max(0) as usize;
    let atm = O::atm_index(ch);
    let mut spot_drawn = false;
    let mut lines = 0;
    let mut yy = y + 1;
    let now = Instant::now();
    for i in top..rows.len() {
        if lines >= body_h {
            break;
        }
        let r = &rows[i];
        if !spot_drawn && r.strike > ch.spot && (i == 0 || rows[i - 1].strike <= ch.spot) {
            spot_drawn = true;
            if i > top {
                let lab = format!(" {} ", px(ch.spot));
                let pad = (w - clen(&lab)) / 2;
                let mut p = Pen::new(buf, x, yy, w as u16);
                p.s(&"╌".repeat(pad), fg(GUIDE));
                p.s(&lab, fg(T::ACCENT));
                p.s(&"╌".repeat(w - pad - clen(&lab)), fg(GUIDE));
                yy += 1;
                lines += 1;
                if lines >= body_h {
                    break;
                }
            }
        }
        crate::mouse::add(Rect::new(x, yy, w as u16, 1), crate::mouse::Hit::Step(i as i32 - cur as i32));
        row_draw(buf, x, yy, w, r, &ctx, i == atm, i == cur, now);
        yy += 1;
        lines += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn row_draw(buf: &mut Buffer, x: u16, y: u16, w: usize, r: &Row, c: &Ctx, is_atm: bool, sel: bool, now: Instant) {
    let mut p = Pen::new(buf, x, y, w as u16);
    for call in [true, false] {
        let leg = r.leg(call);
        let itm = if call { r.strike < c.ch.spot } else { r.strike > c.ch.spot };
        let bg = if sel { Some(T::SELECT_BG) } else if itm { Some(T::ITM_BG) } else { None };
        let col = if call { T::CALL } else { T::PUT };
        let ok = leg.is_some_and(|l| l.usable());
        let order = if call { c.specs.clone() } else { put_order(&c.specs) };
        // build the side's cells first so the call side can be right-aligned
        let mut seg: Vec<(String, Style)> = vec![];
        for (k, (name, wd)) in order.iter().enumerate() {
            let wd = *wd;
            match name {
                ColK::Liq => match leg.filter(|l| l.oi != 0 || l.vol != 0) {
                    Some(l) => {
                        // OI as a dim solid bar, VOL as a thin bright line inside it; both grow outward
                        let oi_c = (l.oi as f64 / c.liq_max * wd as f64).round() as usize;
                        let vol_c = (l.vol as f64 / c.liq_max * wd as f64).round() as usize;
                        let oi_bg = T::lerp(col, T::PANEL, if ok { 0.78 } else { 0.9 });
                        let vol_fg = T::lerp(col, T::PANEL, if ok { 0.1 } else { 0.6 });
                        let mut cells: Vec<(String, Style)> = (0..wd)
                            .map(|j| {
                                let cbg = if j < oi_c || (j == 0 && l.oi != 0) { Some(oi_bg) } else { bg };
                                ((if j < vol_c { "━" } else { " " }).to_string(), on(fg(vol_fg), cbg))
                            })
                            .collect();
                        if call {
                            cells.reverse();
                        }
                        seg.extend(cells);
                    }
                    None => seg.push((" ".repeat(wd), on(Style::new(), bg))),
                },
                ColK::D => {
                    let d = leg.and_then(|l| l.delta);
                    let num = rj(&delta_txt(d), 3);
                    let bar_w = wd - 4;
                    let filled = d.map(|d| d.abs() * bar_w as f64).unwrap_or(0.0);
                    let (full, half) = (filled as usize, filled - filled.trunc() >= 0.5);
                    let barc = T::lerp(col, T::PANEL, if ok { 0.25 } else { 0.7 });
                    let mut bar: Vec<&str> = vec!["━"; full.min(bar_w)];
                    if half && bar.len() < bar_w {
                        bar.push(if call { "╺" } else { "╸" });
                    }
                    while bar.len() < bar_w {
                        bar.push(" ");
                    }
                    if call {
                        bar.reverse();
                        seg.push((num, on(fg(T::DIM), bg)));
                        seg.push((format!(" {}", bar.concat()), on(fg(barc), bg)));
                    } else {
                        seg.push((format!("{} ", bar.concat()), on(fg(barc), bg)));
                        seg.push((num, on(fg(T::DIM), bg)));
                    }
                }
                ColK::Iv => match leg.filter(|l| l.iv.is_some_and(|v| v != 0.0) && (ok || l.parity)) {
                    Some(l) => {
                        let v = l.iv.unwrap();
                        let t = rj(&format!("{:.0}", v * 100.0), wd);
                        if l.parity {
                            // ITM leg: the OTM leg's IV, shown dim and untinted
                            seg.push((t, on(fg(T::DIM), bg)));
                        } else {
                            let xx = if c.iv_hi > c.iv_lo { ((v - c.iv_lo) / (c.iv_hi - c.iv_lo)).clamp(0.0, 1.0) } else { 0.5 };
                            let heat = T::lerp(HEAT_LO, HEAT_HI, xx);
                            if l.from_last {
                                // from a last trade, not a mid: the same heat, faded
                                seg.push((t, fg_bg(T::MUTED, T::lerp(heat, T::PANEL, 0.55))));
                            } else {
                                seg.push((t, fg_bg(T::TEXT, heat)));
                            }
                        }
                    }
                    None => seg.push((rj("·", wd), on(fg(T::DIM), bg))),
                },
                ColK::Bid | ColK::Ask if c.session.is_some() => {
                    // no quotes: the last trade under LAST, brighter when it is from the latest session
                    let txt = match leg.and_then(|l| l.last.filter(|v| *v != 0.0).map(|v| (v, l.last_t))) {
                        Some((v, t)) if *name == ColK::Ask => {
                            let cur = c.session.is_some_and(|s| O::traded_in(t, s));
                            (rj(&px(v), wd), on(fg(if cur { T::MUTED } else { T::DIM }), bg))
                        }
                        _ => (" ".repeat(wd), on(Style::new(), bg)),
                    };
                    seg.push(txt);
                }
                ColK::Bid | ColK::Ask => {
                    // tinted warm by the spread in vol points
                    let is_bid = *name == ColK::Bid;
                    let v = leg.and_then(|l| if is_bid { l.bid } else { l.ask }).filter(|v| *v != 0.0);
                    let heat = O::spread_heat(leg.and_then(|l| l.spread_vol));
                    let f = if ok { T::TEXT } else { T::DIM };
                    let mut fbg = if heat > 0.0 { Some(T::lerp(bg.unwrap_or(T::PANEL), WIDE, WIDE_MIX * heat)) } else { bg };
                    if let Some((at, dir)) = c.flash.get(&(r.strike.to_bits(), call, is_bid))
                        && now.duration_since(*at).as_secs_f64() < 0.8
                    {
                        fbg = Some(T::lerp(if *dir > 0 { T::UP } else { T::DOWN }, T::PANEL, 0.55));
                    }
                    seg.push((rj(&v.map(px).unwrap_or("–".into()), wd), on(fg(f), fbg)));
                }
            }
            if k < order.len() - 1 {
                seg.push((" ".into(), on(Style::new(), bg)));
            }
        }
        let seg_w: usize = seg.iter().map(|(t, _)| clen(t)).sum();
        let pad = c.side.saturating_sub(seg_w);
        if call {
            p.pad(pad, on(Style::new(), bg));
            for (t, s) in &seg {
                p.s(t, *s);
            }
            let k = center(&strike(r.strike), STRIKE_W);
            if is_atm {
                p.s(&k, st(Some(T::BG), Some(T::ACCENT), true));
            } else {
                let s = st(Some(if sel { T::ACCENT } else { T::TEXT }), Some(if sel { T::SELECT_BG } else { T::RAISED }), true);
                p.s(&k, s);
            }
        } else {
            for (t, s) in &seg {
                p.s(t, *s);
            }
            p.pad(pad, on(Style::new(), bg));
        }
    }
}

// -------- detail card for the selected strike

#[derive(Clone, Default)]
pub(crate) struct Card {
    pub(crate) mid: Option<f64>,
    pub(crate) spread: Option<f64>,
    pub(crate) spread_pct: Option<f64>,
    pub(crate) spread_vol: Option<f64>,
    pub(crate) iv: Option<f64>,
    /// bid IV, ask IV
    pub(crate) iv_ba: (Option<f64>, Option<f64>),
    pub(crate) g: Option<O::Greeks>,
    pub(crate) oi: Option<f64>,
    pub(crate) vol: Option<f64>,
    pub(crate) be: Option<f64>,
    pub(crate) be_pct: Option<f64>,
    pub(crate) lot: Option<f64>,
    /// IV borrowed from the other leg at this strike (put-call parity).
    pub(crate) parity: bool,
    /// a contract is listed at this strike on this side
    pub(crate) listed: bool,
    pub(crate) bid: Option<f64>,
    pub(crate) ask: Option<f64>,
    /// `mid` is the last trade: there is no two-sided quote
    pub(crate) mid_last: bool,
    /// `iv` was solved from the last trade (markets shut)
    pub(crate) from_last: bool,
    /// Yahoo's IV, which the greeks fall back on when `iv` is None
    pub(crate) yahoo_iv: Option<f64>,
}

fn card_of(ch: &Chain, r: &Row, call: bool) -> Card {
    let Some(leg) = r.leg(call) else { return Card::default() };
    let vol = leg.iv.filter(|v| *v != 0.0).or(leg.yahoo_iv()).filter(|v| *v != 0.0);
    let g = vol.and_then(|v| O::bs_full(call, ch.spot, r.strike, ch.t, ch.r, ch.q, v));
    let quoted_mid = leg.mid().filter(|v| *v != 0.0);
    let mid = quoted_mid.or(leg.last).filter(|v| *v != 0.0);
    let be = mid.map(|m| if call { r.strike + m } else { r.strike - m }).filter(|v| *v != 0.0);
    Card {
        mid,
        spread: leg.spread(),
        spread_pct: leg.spread_pct().map(|v| v * 100.0),
        spread_vol: leg.spread_vol,
        iv: leg.iv,
        iv_ba: O::quote_ivs(ch, r, call),
        g,
        oi: ch.has_oi().then_some(leg.oi as f64),
        vol: Some(leg.vol as f64),
        be,
        be_pct: be.map(|b| (b / ch.spot - 1.0) * 100.0),
        lot: mid.map(|m| m * 100.0),
        parity: leg.parity,
        listed: true,
        bid: leg.bid.filter(|v| *v > 0.0),
        ask: leg.ask.filter(|v| *v > 0.0),
        mid_last: quoted_mid.is_none() && mid.is_some(),
        from_last: leg.from_last,
        yahoo_iv: leg.yahoo_iv().filter(|v| *v != 0.0),
    }
}

fn card_fmt(key: &str, c: &Card) -> String {
    let dash = || "–".to_string();
    let g = c.g;
    match key {
        "mid" => px_opt(c.mid),
        "spread" => px_opt(c.spread),
        "spread_pct" => c.spread_pct.map(|v| format!("{v:.1}%")).unwrap_or_else(dash),
        "spread_vol" => c.spread_vol.map(|v| format!("{v:.1}")).unwrap_or_else(dash),
        "iv_ba" => match c.iv_ba {
            (None, None) => dash(),
            (b, a) => {
                let p = |x: Option<f64>| x.map(|v| format!("{:.1}", v * 100.0)).unwrap_or_else(dash);
                format!("{}/{}", p(b), p(a))
            }
        },
        "iv" => c.iv.map(|v| format!("{:.1}%", v * 100.0)).unwrap_or_else(dash),
        "delta" => g.map(|g| crate::model::sgn(g.delta, 2)).unwrap_or_else(dash),
        "gamma" => g.map(|g| format!("{:.4}", g.gamma)).unwrap_or_else(dash),
        "theta" => g.map(|g| crate::model::sgn(g.theta, 2)).unwrap_or_else(dash),
        "vega" => g.map(|g| format!("{:.2}", g.vega)).unwrap_or_else(dash),
        "rho" => g.map(|g| crate::model::sgn(g.rho, 2)).unwrap_or_else(dash),
        "oi" => c.oi.map(compact).unwrap_or_else(dash),
        "vol" => c.vol.map(compact).unwrap_or_else(dash),
        "be" => px_opt(c.be),
        "be_pct" => c.be_pct.map(|v| format!("{}%", crate::model::sgn(v, 1))).unwrap_or_else(dash),
        "lot" => c.lot.map(|v| format!("${}", crate::model::num(v, 0, true))).unwrap_or_else(dash),
        _ => dash(),
    }
}

const CARD_ROWS: [(&str, &str); 16] = [
    ("mid", "mid"),
    ("spread", "spread"),
    ("spread_pct", ""),
    ("spread_vol", "spread σ"),
    ("iv", "IV"),
    ("iv_ba", "IV b/a"),
    ("delta", "Δ"),
    ("gamma", "Γ"),
    ("theta", "Θ /day"),
    ("vega", "vega"),
    ("rho", "ρ"),
    ("oi", "OI"),
    ("vol", "VOL"),
    ("be", "breakeven"),
    ("be_pct", ""),
    ("lot", "1 contract"),
];

fn card_v(buf: &mut Buffer, x: u16, y: u16, w: usize, ch: &Chain, r: &Row) -> Vec<(&'static str, Rect)> {
    let mut labels = vec![];
    let (gc, gp) = (card_of(ch, r, true), card_of(ch, r, false));
    let mut p = Pen::new(buf, x, y, w as u16);
    p.s(&format!(" {} ", strike(r.strike)), st(Some(T::BG), Some(T::ACCENT), true));
    p.s(&format!("  {} · {}d", short_date(ch.expiry), O::dte(ch.expiry, Utc::now())), fg(T::MUTED));
    let (lab_w, col_w) = (w - 22, 11);
    let mut p = Pen::new(buf, x, y + 2, w as u16);
    p.s(&format!("{}{}", " ".repeat(lab_w), rj("CALL", col_w)), st(Some(T::CALL), None, true));
    p.s(&rj("PUT", col_w), st(Some(T::PUT), None, true));
    let last = matches!(ch.quotes, O::Quotes::Last(_));
    for (i, (key, lab)) in CARD_ROWS.iter().enumerate() {
        let mut p = Pen::new(buf, x, y + 3 + i as u16, w as u16);
        let lab = if last && *key == "mid" { "last" } else { lab };
        if !lab.is_empty() {
            labels.push((*key, Rect::new(x, y + 3 + i as u16, clen(lab) as u16, 1)));
        }
        p.s(&lj(lab, lab_w), fg(T::DIM));
        let c = if matches!(*key, "be_pct" | "spread_pct") { T::MUTED } else { T::TEXT };
        for g in [&gc, &gp] {
            p.s(&rj(&card_fmt(key, g), col_w), fg(c));
        }
    }
    labels
}

/// (key, label, width, keep): a narrow card drops the lowest `keep` first.
pub(crate) const CARD_H: [(&str, &str, usize, u8); 15] = [
    ("mid", "mid", 8, 14),
    ("spread", "sprd", 7, 13),
    ("spread_vol", "σ sprd", 7, 10),
    ("iv", "IV", 7, 12),
    ("iv_ba", "IV b/a", 11, 0),
    ("delta", "Δ", 7, 11),
    ("gamma", "Γ", 8, 9),
    ("theta", "Θ/d", 7, 2),
    ("vega", "vega", 6, 3),
    ("rho", "ρ", 7, 4),
    ("oi", "OI", 7, 5),
    ("vol", "VOL", 7, 6),
    ("be", "b/e", 8, 7),
    ("be_pct", "", 7, 1),
    ("lot", "1 lot", 9, 8),
];

fn card_h_draw(buf: &mut Buffer, x: u16, y: u16, w: usize, ch: &Chain, r: &Row) -> Vec<(&'static str, Rect)> {
    let mut labels = vec![];
    let (gc, gp) = (card_of(ch, r, true), card_of(ch, r, false));
    let mut keys = CARD_H.to_vec();
    let lead = 12;
    while keys.iter().map(|k| k.2).sum::<usize>() + lead > w && keys.len() > 4 {
        let i = (0..keys.len()).min_by_key(|&i| keys[i].3).unwrap();
        keys.remove(i);
    }
    put(buf, x, y, &"─".repeat(w), w as u16, fg(GUIDE));
    let mut p = Pen::new(buf, x, y + 1, w as u16);
    p.s(&lj(&format!(" {} ", strike(r.strike)), lead), st(Some(T::ACCENT), None, true));
    let last = matches!(ch.quotes, O::Quotes::Last(_));
    let mut lx = x + lead as u16;
    for (key, lab, kw, _) in &keys {
        let lab = if last && *key == "mid" { "last" } else { lab };
        if !lab.is_empty() {
            let n = clen(lab) as u16;
            labels.push((*key, Rect::new(lx + *kw as u16 - n, y + 1, n, 1)));
        }
        lx += *kw as u16;
        p.s(&rj(lab, *kw), fg(T::DIM));
    }
    for (row, (name, g, col)) in [("CALL", &gc, T::CALL), ("PUT", &gp, T::PUT)].into_iter().enumerate() {
        let mut p = Pen::new(buf, x, y + 2 + row as u16, w as u16);
        p.s(&lj(&format!(" {name}"), lead), st(Some(col), None, true));
        for (key, _, kw, _) in &keys {
            p.s(&rj(&card_fmt(key, g), *kw), fg(if *key == "be_pct" { T::MUTED } else { T::TEXT }));
        }
    }
    labels
}

/// The explanation box for card `key`, next to its label `at`, clipped to `area`: above a bottom-card
/// label, left of a side-card label.
fn explain_box(buf: &mut Buffer, area: Rect, at: Rect, side: bool, key: &str, lab: &str, ch: &Chain, r: &Row) {
    let Some(meaning) = crate::explain::meaning(key) else { return };
    let exp = short_date(ch.expiry);
    let cards = [(true, card_of(ch, r, true)), (false, card_of(ch, r, false))];
    let sym = ch.symbol.trim_start_matches('^');
    let worked: Vec<(bool, String)> = cards
        .iter()
        .filter_map(|(call, c)| {
            let e = crate::explain::Ex { sym, strike: r.strike, spot: ch.spot, t: ch.t, expiry: &exp, call: *call, c };
            crate::explain::worked(key, &e).map(|s| (*call, s))
        })
        .collect();
    let lead = crate::explain::LEAD;
    // inner width: the longest line, capped by the area (border + one space each side)
    let cap = (area.width as usize).saturating_sub(4).max(8);
    let longest = worked
        .iter()
        .flat_map(|(_, s)| s.split('\n').map(|l| clen(l) + lead))
        .chain([clen(meaning)])
        .max()
        .unwrap_or(0);
    let iw = longest.min(cap);
    let mut lines: Vec<Vec<(String, Style)>> = vec![];
    for l in crate::explain::wrap(meaning, iw) {
        lines.push(vec![(l, fg(T::MUTED))]);
    }
    for (call, s) in &worked {
        let (name, col) = if *call { ("CALL", T::CALL) } else { ("PUT", T::PUT) };
        for (i, l) in crate::explain::wrap(s, iw.saturating_sub(lead)).into_iter().enumerate() {
            let head = if i == 0 { lj(name, lead) } else { " ".repeat(lead) };
            let c = if l.starts_with('—') || l.starts_with('↳') { T::MUTED } else { T::TEXT };
            lines.push(vec![(head, st(Some(col), None, true)), (l, fg(c))]);
        }
    }
    let (bw, bh) = ((iw + 4) as u16, (lines.len() + 2) as u16);
    let (bw, bh) = (bw.min(area.width), bh.min(area.height));
    // never over the selected strike, the label, or (bottom card) the call and put values under it
    let mut keep = crate::explain::selected_in(buf, area);
    if !side {
        keep.extend(at.y..area.bottom()); // a side box sits left of its label, clear of it already
    }
    let prefer = if side { crate::explain::Side::Left } else { crate::explain::Side::Above };
    let b = crate::explain::place(area, at, bw, bh, &keep, prefer);
    let inner = ui::panel(buf, b, &Ln::new().s(lab, fg(T::ACCENT)), "", true);
    for (i, l) in lines.iter().enumerate().take(inner.height as usize) {
        let mut p = Pen::new(buf, inner.x, inner.y + i as u16, inner.width);
        for (t, s) in l {
            p.s(t, *s);
        }
    }
}

/// The explanation pass, last in every frame. Only when a box is open or the pointer needs its
/// label: read the labels and selected rows off the drawn frame, settle the hovered or `?` label,
/// draw its box. Otherwise nothing, so a keypress costs what it did before explanations.
pub(crate) fn explain_pass(buf: &mut Buffer, area: Rect, app: &mut App) {
    if !(app.pointer_dirty || app.explain_hover.is_some() || app.explain_key.is_some()) {
        return;
    }
    let scope = app.research.as_ref().filter(|_| app.lp.is_none()).map_or("", |r| r.func.label());
    crate::explain::scan(buf, area, scope);
    app.pointer_dirty = false;
    app.resolve_hover();
    let labels = crate::explain::labels();
    if let Some((k, r)) = app.explain_key {
        let now = labels.iter().find(|l| (l.0, l.2) == (k, r)).or(labels.iter().find(|l| l.0 == k)).or(labels.first());
        app.explain_key = now.map(|l| (l.0, l.2)).or(app.explain_key);
    }
    let pick = match app.explain_hover {
        Some((crate::mouse::Hit::Explain(k), r)) => Some((k, r)),
        _ => app.explain_key,
    };
    let Some((key, at)) = pick else { return };
    let Some(def) = labels.iter().find(|l| (l.0, l.2) == (key, at)).map(|l| l.1) else { return };
    let cap = (area.width as usize).saturating_sub(4).clamp(8, crate::explain::MAX_LINE);
    let mut lines: Vec<(String, Style)> = crate::explain::wrap(def, cap).into_iter().map(|l| (l, fg(T::MUTED))).collect();
    if let Some(w) = crate::explain::worked_for(key) {
        for l in crate::explain::wrap(&w, cap) {
            lines.push((l, fg(T::TEXT)));
        }
    }
    let iw = lines.iter().map(|l| clen(&l.0)).max().unwrap_or(0).max(clen(key) + 4);
    let mut keep = crate::explain::selected_rows();
    keep.push(at.y);
    let b = crate::explain::place(area, at, (iw + 4) as u16, (lines.len() + 2) as u16, &keep, crate::explain::Side::Below);
    let inner = ui::panel(buf, b, &Ln::new().s(key, fg(T::ACCENT)), "", true);
    for (i, (t, s)) in lines.iter().enumerate().take(inner.height as usize) {
        put(buf, inner.x, inner.y + i as u16, t, inner.width, *s);
    }
}

// ---------------------------------------------------------------- SKEW

fn interp(xs: &[f64], ys: &[f64], x: f64) -> Option<f64> {
    if xs.is_empty() || x < xs[0] || x > xs[xs.len() - 1] {
        return None;
    }
    for i in 1..xs.len() {
        if x <= xs[i] {
            let (x0, x1) = (xs[i - 1], xs[i]);
            let f = if x1 > x0 { (x - x0) / (x1 - x0) } else { 0.0 };
            return Some(ys[i - 1] + (ys[i] - ys[i - 1]) * f);
        }
    }
    Some(ys[ys.len() - 1])
}

/// Half-block pixel canvas: two pixels per cell vertically, a shaded area under one curve, and
/// per-cell glyph overlays.
struct Canvas {
    w: usize,
    h: usize,
    px: HashMap<(usize, usize), Color>,
    /// column -> (first shaded pixel row, tint): everything from there down is under the curve
    shade: HashMap<usize, (usize, Color)>,
    glyph: HashMap<(usize, usize), (char, Color)>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Canvas { w, h, px: HashMap::new(), shade: HashMap::new(), glyph: HashMap::new() }
    }
    /// pts: (col, pixel row from top, colour), one per column; joins neighbouring columns vertically.
    fn line(&mut self, pts: &[(usize, usize, Color)]) {
        let mut prev: Option<(usize, usize)> = None;
        for &(c, p, col) in pts {
            if let Some((pc, pp)) = prev
                && pc + 1 == c
            {
                let (a, b) = (pp.min(p), pp.max(p));
                let mid = (a + b) / 2;
                for q in a..=b {
                    let cc = if p < pp { if q >= mid { c } else { c - 1 } } else if q <= mid { c } else { c - 1 };
                    self.px.insert((cc, q), col);
                }
            }
            self.px.insert((c, p), col);
            prev = Some((c, p));
        }
    }
    fn tint(&self, c: usize, pixel: usize) -> Option<Color> {
        self.shade.get(&c).filter(|(from, _)| pixel >= *from).map(|s| s.1)
    }
    fn render(&self, buf: &mut Buffer, x: u16, y: u16, guides: &[usize]) {
        for r in 0..self.h {
            for c in 0..self.w {
                let (top, bot) = (2 * r, 2 * r + 1);
                let (st_top, st_bot) = (self.tint(c, top), self.tint(c, bot));
                let (sym, s): (String, Style) = if let Some((g, col)) = self.glyph.get(&(c, r)) {
                    (g.to_string(), on(fg(*col), st_bot))
                } else {
                    let a = self.px.get(&(c, top)).copied().or(st_top.map(|_| Color::Reset));
                    let b = self.px.get(&(c, bot)).copied().or(st_bot.map(|_| Color::Reset));
                    // Reset marks "shaded, no line": paint it in the tint
                    let a = a.map(|v| if v == Color::Reset { st_top.unwrap() } else { v });
                    let b = b.map(|v| if v == Color::Reset { st_bot.unwrap() } else { v });
                    match (a, b) {
                        (Some(a), Some(b)) if a == b => (" ".into(), Style::new().bg(a)),
                        (Some(a), Some(b)) => ("▀".into(), fg_bg(a, b)),
                        (Some(a), None) => ("▀".into(), fg(a)),
                        (None, Some(b)) => ("▄".into(), fg(b)),
                        (None, None) if guides.contains(&r) => ("─".into(), fg(GUIDE)),
                        (None, None) => continue,
                    }
                };
                put(buf, x + c as u16, y + r as u16, &sym, 1, s);
            }
        }
    }
}

pub(crate) fn draw_skew(buf: &mut Buffer, a: Rect, app: &App, r: &Research) {
    if a.width < 20 || a.height < 8 {
        return;
    }
    let (w, h) = (a.width as usize, a.height as usize);
    expiry_strip(buf, a.x, a.y, a.width, app, r);
    let term_h = if h >= 24 { 7 } else { 0 };
    let plot_h = h.saturating_sub(3 + term_h + 1).max(4);
    let (ch, note) = r.chain(&app.opt, r.exp_i);
    let y0 = a.y + 3;
    let now = Utc::now();
    let term_pts = r.term(&app.opt, now).iter().filter(|t| t.1 > 0 && t.2.is_some_and(|v| v != 0.0)).count();
    match ch {
        None => {
            let n = if note.is_empty() { "loading…".to_string() } else { note };
            put(buf, a.x, y0, &format!("  {n}"), a.width, fg(T::DIM));
        }
        Some(ch) if O::smile_fit(ch).is_none() => {
            // one centred line: why, and when it fixes itself; across the whole body if no term either
            let ln = Ln::new().s(no_smile(ch, now), fg(T::DIM));
            let lw = (ln.width() as u16).min(a.width);
            let body_h = if term_h > 0 && term_pts >= 2 { plot_h as u16 } else { a.height.saturating_sub(3) };
            draw_ln(buf, a.x + (a.width - lw) / 2, y0 + body_h.saturating_sub(1) / 2, lw, &ln);
            if term_pts < 2 {
                return;
            }
        }
        Some(ch) => smile_plot(buf, a.x, y0, w, plot_h, app, r, ch),
    }
    if term_h > 0 {
        term_plot(buf, a.x, y0 + plot_h as u16 + 1, w, term_h, app, r);
    }
}

/// Why an expiry has no smile, and when live quotes return: "no Fri trades near the money · live
/// quotes Mon 21:30 AWST".
fn no_smile(ch: &Chain, now: chrono::DateTime<Utc>) -> String {
    let why = match ch.quotes {
        O::Quotes::Last(close) => format!("no {} trades near the money", et_stamp(close, false)),
        O::Quotes::Saved(at) => format!("too few clean strikes in the {} quotes", et_stamp(at, true)),
        O::Quotes::Live => "too few clean strikes".to_string(),
    };
    match ui::market_status(now) {
        (false, next) => format!("{why} · live quotes {}", next.trim_start_matches("opens ")),
        _ => why,
    }
}

#[allow(clippy::too_many_arguments)]
fn smile_plot(buf: &mut Buffer, x: u16, y: u16, w: usize, ph: usize, app: &App, r: &Research, ch: &Chain) {
    let Some(fit) = O::smile_fit(ch) else { return };
    let spot = ch.spot;
    let money = r.moneyness;
    let xv = |k: f64, s: f64| if money { (k / s - 1.0) * 100.0 } else { k };
    let kx = |xx: f64, s: f64| if money { s * (1.0 + xx / 100.0) } else { xx };
    let (k0, k1) = fit.range();
    let (x0, x1) = (xv(k0, spot), xv(k1, spot));
    let axis_w = 7;
    let pw = w.saturating_sub(axis_w).max(10);
    let col_x = |c: usize| x0 + (x1 - x0) * c as f64 / (pw - 1) as f64;
    // the fitted curve sampled once per column: xs (axis units), ks (strike), ys (IV)
    let xs: Vec<f64> = (0..pw).map(col_x).collect();
    let ks: Vec<f64> = xs.iter().map(|xx| kx(*xx, spot)).collect();
    let ys: Vec<f64> = ks.iter().map(|k| fit.iv(*k)).collect();
    let mut allv = ys.clone();
    // raw quotes widen the scale only when near the curve; far outliers stay off-plot
    allv.extend(fit.pts.iter().filter(|p| (p.iv - fit.iv(p.strike)).abs() < 0.03).map(|p| p.iv));
    let mut cmp_xy: Option<(Vec<f64>, Vec<f64>)> = None;
    if let Some(ci) = r.compare
        && let (Some(cc), _) = r.chain(&app.opt, ci)
        && let Some(cf) = O::smile_fit(cc)
    {
        let (c0, c1) = cf.range();
        let (lo, hi) = (xv(c0, cc.spot).max(x0), xv(c1, cc.spot).min(x1));
        let cx_: Vec<f64> = xs.iter().copied().filter(|xx| lo <= *xx && *xx <= hi).collect();
        let cy: Vec<f64> = cx_.iter().map(|xx| cf.iv(kx(*xx, cc.spot))).collect();
        allv.extend(&cy);
        cmp_xy = Some((cx_, cy));
    }
    let (mut y0, mut y1) = (crate::model::min(&allv), crate::model::max(&allv));
    let pad = if y1 - y0 > 0.0 { (y1 - y0) * 0.12 } else { 0.02 };
    y0 = (y0 - pad).max(0.0);
    y1 += pad;
    let mut cv = Canvas::new(pw, ph);
    let py = ph * 2;
    let cx = |xx: f64| (((xx - x0) / (x1 - x0) * (pw - 1) as f64).round() as i64).clamp(0, pw as i64 - 1) as usize;
    let pix = |v: f64| (py as i64 - 1 - ((v - y0) / (y1 - y0) * (py - 1) as f64).round() as i64).clamp(0, py as i64 - 1) as usize;
    let sx = xv(spot, spot);
    if let Some((cxs, cys)) = &cmp_xy {
        let pts: Vec<_> = (0..pw).filter_map(|c| interp(cxs, cys, col_x(c)).map(|v| (c, pix(v), COMPARE))).collect();
        cv.line(&pts);
    }
    // every quoted IV as one faint pixel behind the line: the data and its noise
    for p in &fit.pts {
        if y0 <= p.iv && p.iv <= y1 {
            let colour = if p.call { T::CALL } else { T::PUT };
            cv.px.insert((cx(xv(p.strike, spot)), pix(p.iv)), T::lerp(colour, T::PANEL, 0.55));
        }
    }
    let mut pts = vec![];
    for c in 0..pw {
        let (xx, v) = (xs[c], ys[c]);
        let colour = if xx < sx { T::PUT } else { T::CALL };
        let p = pix(v);
        pts.push((c, p, colour));
        cv.shade.insert(c, (p, T::lerp(colour, T::PANEL, 0.9)));
    }
    cv.line(&pts);
    // shade from the highest line pixel in each column, so vertical joins have no gap under them
    let main: HashMap<usize, Color> = pts.iter().map(|p| (p.0, p.2)).collect();
    for (&(c, q), col) in &cv.px {
        if main.get(&c) == Some(col)
            && let Some(sh) = cv.shade.get_mut(&c)
        {
            sh.0 = sh.0.min(q);
        }
    }

    let label = |cv: &mut Canvas, k: f64, v: f64, text: &str, colour: Color, marker: char| {
        let (c, row) = (cx(xv(k, spot)), pix(v) / 2);
        cv.glyph.insert((c, row), (marker, colour));
        let lr = if row >= 1 { row - 1 } else { row + 1 };
        let n = clen(text);
        let start = (c as i64 - n as i64 / 2).min(pw as i64 - n as i64).max(0) as usize;
        if (start..start + n).all(|cc| !cv.glyph.contains_key(&(cc, lr))) {
            for (j, chr) in text.chars().enumerate() {
                cv.glyph.insert((start + j, lr), (chr, colour));
            }
        }
    };
    let atm = Some(fit.atm()).filter(|v| *v > 0.0);
    let imin = (0..ys.len()).fold(0, |b, i| if ys[i] < ys[b] { i } else { b });
    if 0 < imin && imin + 1 < ys.len() && (xs[imin] - sx).abs() > (x1 - x0) * 0.06 {
        label(&mut cv, ks[imin], ys[imin], &format!("min {:.0}%", ys[imin] * 100.0), T::MUTED, '•');
    }
    for (target, is_call, name) in [(-0.25, false, "25Δp"), (0.25, true, "25Δc")] {
        if let Some((k, iv, _)) = O::nearest_delta(ch, target, is_call).filter(|b| b.2 < 0.12)
            && x0 <= xv(k, spot)
            && xv(k, spot) <= x1
        {
            let v = interp(&xs, &ys, xv(k, spot)).filter(|v| *v != 0.0).unwrap_or(iv);
            label(&mut cv, k, v, &format!("{name} {:.0}%", v * 100.0), if is_call { T::CALL } else { T::PUT }, '◆');
        }
    }
    if let Some(a) = atm
        && x0 <= sx
        && sx <= x1
    {
        let v = interp(&xs, &ys, sx).filter(|v| *v != 0.0).unwrap_or(a);
        label(&mut cv, spot, v, &format!("ATM {:.0}%", a * 100.0), T::ACCENT, '●');
    }
    let mut guides: Vec<(usize, String)> = vec![];
    for t in nice_ticks(y0, y1, 5).into_iter().take(4) {
        guides.push((pix(t) / 2, format!("{:.0}%", t * 100.0)));
    }
    let gl: Vec<usize> = guides.iter().map(|g| g.0).collect();
    cv.render(buf, x, y, &gl);
    for (row, lab) in &guides {
        put(buf, x + pw as u16, y + *row as u16, &format!(" {:>w$}", lab, w = axis_w - 1), axis_w as u16, fg(T::DIM));
    }
    // x axis
    let mut axis = vec![' '; pw];
    for t in nice_ticks(x0, x1, (pw / 24).max(2)) {
        let lab = if money {
            if t.abs() < 1e-9 {
                "0%".into()
            } else if (t - t.round()).abs() > 1e-6 {
                format!("{}%", crate::model::sgn(t, 1))
            } else {
                format!("{}%", crate::model::sgn(t, 0))
            }
        } else {
            strike((t * 100.0).round() / 100.0)
        };
        let n = clen(&lab);
        if n > pw {
            continue;
        }
        let pos = (cx(t) as i64 - n as i64 / 2).max(0).min(pw as i64 - n as i64) as usize;
        let (lo, hi) = (pos.saturating_sub(2), (pos + n + 2).min(pw));
        if axis[lo..hi].iter().all(|c| *c == ' ') {
            for (j, chr) in lab.chars().enumerate() {
                axis[pos + j] = chr;
            }
        }
    }
    put(buf, x, y + ph as u16, &axis.iter().collect::<String>(), pw as u16, fg(T::DIM));
}

fn term_plot(buf: &mut Buffer, x: u16, y: u16, w: usize, th: usize, app: &App, r: &Research) {
    let all = r.term(&app.opt, Utc::now());
    let term: Vec<(usize, i64, f64)> =
        all.iter().filter_map(|&(i, d, v)| v.filter(|v| *v != 0.0 && d > 0).map(|v| (i, d, v))).collect();
    let mut p = Pen::new(buf, x, y, w as u16);
    p.s(" TERM", st(Some(T::MUTED), None, true));
    // fetched (even if it has no usable IV, e.g. expiring today) counts as loaded
    let loaded = r.term_picks.iter().filter(|&&i| r.slot(&app.opt, i).is_some()).count();
    if !r.term_picks.is_empty() && loaded < r.term_picks.len() {
        p.s(&format!("  {loaded}/{}", r.term_picks.len()), fg(T::DIM));
    }
    let ph = th - 2;
    if term.len() < 2 {
        return;
    }
    let lab_w = 7;
    let pw = w.saturating_sub(2 * lab_w).max(10);
    let xs: Vec<f64> = term.iter().map(|t| (t.1 as f64).sqrt()).collect();
    let vs: Vec<f64> = term.iter().map(|t| t.2).collect();
    let (x0, x1) = (xs[0], xs[xs.len() - 1]);
    let (mut lo, mut hi) = (crate::model::min(&vs), crate::model::max(&vs));
    let pad = if hi - lo > 0.0 { (hi - lo) * 0.15 } else { 0.01 };
    lo -= pad;
    hi += pad;
    let py = ph * 2;
    let mut cv = Canvas::new(pw, ph);
    let cx = |xx: f64| {
        if x1 > x0 { (((xx - x0) / (x1 - x0) * (pw - 1) as f64).round() as i64).clamp(0, pw as i64 - 1) as usize } else { 0 }
    };
    let pix = |v: f64| (py as i64 - 1 - ((v - lo) / (hi - lo) * (py - 1) as f64).round() as i64).clamp(0, py as i64 - 1) as usize;
    let pts: Vec<_> = (0..pw)
        .filter_map(|c| interp(&xs, &vs, x0 + (x1 - x0) * c as f64 / (pw - 1) as f64).map(|v| (c, pix(v), T::MUTED)))
        .collect();
    cv.line(&pts);
    let sel = term.iter().zip(&xs).find(|(t, _)| t.0 == r.exp_i).map(|(t, xx)| (*xx, t.1, t.2));
    for (xx, v) in [(xs[0], vs[0]), (xs[xs.len() - 1], vs[vs.len() - 1])] {
        cv.glyph.insert((cx(xx), pix(v) / 2), ('•', T::MUTED));
    }
    if let Some((xx, _, v)) = sel {
        cv.glyph.insert((cx(xx), pix(v) / 2), ('●', T::ACCENT));
    }
    let y1 = y + 1;
    cv.render(buf, x + lab_w as u16, y1, &[]);
    let (first_r, last_r) = (pix(vs[0]) / 2, pix(vs[vs.len() - 1]) / 2);
    put(buf, x, y1 + first_r as u16, &rj(&format!("{:.0}% ", vs[0] * 100.0), lab_w), lab_w as u16, fg(T::MUTED));
    put(buf, x + (lab_w + pw) as u16, y1 + last_r as u16, &lj(&format!(" {:.0}%", vs[vs.len() - 1] * 100.0), lab_w), lab_w as u16, fg(T::MUTED));
    let mut axis = vec![' '; pw];
    for (xx, lab) in [(xs[0], format!("{}d", term[0].1)), (xs[xs.len() - 1], format!("{}d", term[term.len() - 1].1))] {
        let n = clen(&lab);
        let pos = (cx(xx) as i64 - n as i64 / 2).max(0).min(pw as i64 - n as i64).max(0) as usize;
        for (j, chr) in lab.chars().enumerate() {
            if pos + j < pw {
                axis[pos + j] = chr;
            }
        }
    }
    let ay = y1 + ph as u16;
    let ax: String = axis.iter().collect();
    match sel {
        Some((xx, d, v)) => {
            let lab = format!("{:.0}% · {d}d", v * 100.0);
            let n = clen(&lab);
            let pos = (cx(xx) as i64 - n as i64 / 2).max(0).min(pw as i64 - n as i64).max(0) as usize;
            let mut p = Pen::new(buf, x + lab_w as u16, ay, pw as u16);
            p.s(&ax.chars().take(pos).collect::<String>(), fg(T::DIM));
            p.s(&lab, st(Some(T::ACCENT), None, true));
            p.s(&ax.chars().skip(pos + n).collect::<String>(), fg(T::DIM));
        }
        None => {
            put(buf, x + lab_w as u16, ay, &ax, pw as u16, fg(T::DIM));
        }
    }
}
