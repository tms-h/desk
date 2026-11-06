//! Rendering: every panel draws itself into the frame buffer, sized to its own box.
use crate::app::{App, Focus, Modal, Mode, View, FUNCS};
use crate::chart::{self, put};
use crate::demo;
use crate::model::*;
use crate::mouse::{self, Hit, List};
use crate::theme::{self as T, fg, fg_bg, fgb, mv, mvb, on};
use chrono::{DateTime, Datelike, Duration, Local, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::Frame;
use std::time::Instant;

// ---------------------------------------------------------------- styled line

/// Spans, plus mouse targets on some of them as (first column, width, hit); draw_ln records them.
#[derive(Clone, Default, Debug)]
pub struct Ln(pub Vec<(String, Style)>, pub Vec<(usize, usize, Hit)>);

impl Ln {
    pub fn new() -> Self {
        Ln(vec![], vec![])
    }
    /// The whole line is a mouse target.
    pub fn tag(mut self, h: Hit) -> Self {
        self.1.push((0, usize::MAX, h));
        self
    }
    /// Push a span that is a mouse target.
    pub fn push_hit(&mut self, t: impl Into<String>, st: Style, h: Hit) {
        let t = t.into();
        self.1.push((self.width(), t.chars().count(), h));
        self.0.push((t, st));
    }
    pub fn s(mut self, t: impl Into<String>, st: Style) -> Self {
        self.0.push((t.into(), st));
        self
    }
    pub fn push(&mut self, t: impl Into<String>, st: Style) {
        self.0.push((t.into(), st));
    }
    pub fn width(&self) -> usize {
        self.0.iter().map(|(t, _)| t.chars().count()).sum()
    }
    pub fn append(&mut self, o: Ln) {
        let at = self.width();
        self.1.extend(o.1.into_iter().map(|(x, w, h)| (x + at, w, h)));
        self.0.extend(o.0);
    }
    /// Keep mouse targets inside the first w columns (after a crop).
    pub fn clip_hits(&mut self, w: usize) {
        self.1.retain(|(x, _, _)| *x < w);
        for t in &mut self.1 {
            t.1 = t.1.min(w - t.0);
        }
    }
}

pub fn draw_ln(buf: &mut Buffer, x: u16, y: u16, w: u16, ln: &Ln) -> u16 {
    for &(hx, hw, h) in &ln.1 {
        if (hx as u16) < w {
            mouse::add(Rect::new(x + hx as u16, y, (hw.min((w - hx as u16) as usize)) as u16, 1), h);
        }
    }
    let end = x.saturating_add(w);
    let mut cx = x;
    for (t, st) in &ln.0 {
        if cx >= end {
            break;
        }
        cx = put(buf, cx, y, t, end - cx, *st);
    }
    cx
}

fn wlen(s: &str) -> usize {
    s.chars().count()
}

/// Clear a box to a background colour (resets fg and modifiers left by whatever was under it).
fn fill(buf: &mut Buffer, r: Rect, c: Color) {
    let r = r.intersection(buf.area);
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.reset();
                cell.set_bg(c);
            }
        }
    }
}

/// Shorten to w cells, cutting at a word boundary when one is reasonably close.
pub fn fit(s: &str, w: usize) -> String {
    let n = wlen(s);
    if n <= w {
        return s.to_string();
    }
    if w <= 1 {
        return s.chars().take(w).collect();
    }
    let cut: String = s.chars().take(w - 1).collect();
    let trimmed = cut.trim_end_matches([',', ';', ':', '·', '-']);
    let mut out = cut.clone();
    if let Some(sp) = trimmed.rfind(' ') {
        let spc = trimmed[..sp].chars().count();
        if spc as f64 >= w as f64 * 0.5 {
            out = trimmed[..sp].trim_end_matches([',', ';', ':', '·', '-']).to_string();
        }
    }
    out + "…"
}

fn rjust(s: &str, w: usize) -> String {
    format!("{s:>w$}")
}
fn ljust(s: &str, w: usize) -> String {
    format!("{s:<w$}")
}

pub fn wrap(text: &str, w: usize, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = vec![];
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if wlen(&cur) + wlen(word) + usize::from(!cur.is_empty()) <= w {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
        } else {
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        let mut last = lines.pop().unwrap();
        while wlen(&last) + 2 > w && last.contains(' ') {
            last = last.rsplit_once(' ').unwrap().0.to_string();
        }
        lines.push(last + " …");
    }
    lines
}

// ---------------------------------------------------------------- panels

/// Rounded border on the panel background; title in the top edge, subtitle bottom right.
pub(crate) fn panel(buf: &mut Buffer, r: Rect, title: &Ln, subtitle: &str, focused: bool) -> Rect {
    if r.width < 4 || r.height < 2 {
        return Rect::default();
    }
    fill(buf, r, T::PANEL);
    let bc = if focused { T::accent_border() } else { T::BORDER };
    let st = fg(bc);
    let (x0, x1, y0, y1) = (r.x, r.right() - 1, r.y, r.bottom() - 1);
    for x in x0..=x1 {
        let (t, b) = if x == x0 { ("╭", "╰") } else if x == x1 { ("╮", "╯") } else { ("─", "─") };
        put(buf, x, y0, t, 1, st);
        put(buf, x, y1, b, 1, st);
    }
    for y in y0 + 1..y1 {
        put(buf, x0, y, "│", 1, st);
        put(buf, x1, y, "│", 1, st);
    }
    if !title.0.is_empty() {
        let mut t = Ln::new().s(" ", st);
        t.1 = title.1.iter().map(|&(x, w, h)| (x + 1, w, h)).collect();
        for (s, sty) in &title.0 {
            // plain titles take the panel's title colour; tab titles bring their own
            let sty = if sty.fg.is_none() { fgb(if focused { T::ACCENT } else { T::MUTED }) } else { *sty };
            t.push(s.clone(), sty);
        }
        t.push(" ", st);
        draw_ln(buf, x0 + 2, y0, r.width.saturating_sub(4), &t);
    }
    if !subtitle.is_empty() {
        let s = format!(" {subtitle} ");
        let w = wlen(&s) as u16;
        if w + 4 < r.width {
            put(buf, x1 - 1 - w, y1, &s, w, fg(T::DIM));
        }
    }
    Rect::new(r.x + 2, r.y + 1, r.width.saturating_sub(4), r.height.saturating_sub(2))
}

fn plain_title(s: &str) -> Ln {
    Ln::new().s(s, Style::new())
}

// ---------------------------------------------------------------- layout

pub struct Areas {
    pub strip: Rect,
    pub wstrip: Option<Rect>,
    pub watch: Option<Rect>,
    pub port: Option<Rect>,
    pub eco: Option<Rect>,
    pub chart: Option<Rect>,
    pub stats: Option<Rect>,
    pub news: Option<Rect>,
    pub top: Option<Rect>,
    pub cmd: Rect,
    pub hints: Rect,
    pub status: Rect,
}

fn split_v(r: Rect, top_h: u16) -> (Rect, Rect) {
    let top_h = top_h.min(r.height);
    (Rect::new(r.x, r.y, r.width, top_h), Rect::new(r.x, r.y + top_h, r.width, r.height - top_h))
}
fn split_h(r: Rect, left_w: u16) -> (Rect, Rect) {
    let left_w = left_w.min(r.width);
    (Rect::new(r.x, r.y, left_w, r.height), Rect::new(r.x + left_w, r.y, r.width - left_w, r.height))
}

pub fn layout(app: &App, area: Rect) -> Areas {
    let (w, h) = (area.width, area.height);
    let sh = &app.shape;
    let narrow = sh.mode == Mode::Narrow;
    let inner_w = w.saturating_sub(2);
    let mut y = if sh.short { 0 } else { 1 };
    let strip = Rect::new(1, y, inner_w, 2);
    y += 2;
    let wstrip = narrow.then(|| {
        y += 1;
        Rect::new(1, y - 1, inner_w, 1)
    });
    let cmd_h = if sh.short { 1 } else { 3 };
    let status = Rect::new(1, h.saturating_sub(1), inner_w, 1);
    let hints = Rect::new(1, h.saturating_sub(2), inner_w, 1);
    let cmd = Rect::new(1, h.saturating_sub(2 + cmd_h), inner_w, cmd_h);
    let main = Rect::new(1, y, inner_w, cmd.y.saturating_sub(y));
    let mut a = Areas {
        strip,
        wstrip,
        watch: None,
        port: None,
        eco: None,
        chart: None,
        stats: None,
        news: None,
        top: None,
        cmd,
        hints,
        status,
    };
    let view = if sh.views.is_empty() { None } else { Some(app.view) };
    let (lw, rw) = match sh.mode {
        Mode::Wide if w < 180 => (38, 40),
        Mode::Wide if w < 240 => (50, 56),
        Mode::Wide => (56, 64),
        _ => (38, 0),
    };
    let show_left = !narrow || view == Some(View::Port);
    let (left, work) = if narrow {
        if view == Some(View::Port) { (main, Rect::default()) } else { (Rect::default(), main) }
    } else {
        split_h(main, lw)
    };
    if show_left {
        let lp_h = left.height;
        let watch_need = if narrow { 0 } else { app.watch.len() as u16 + 3 };
        let port_need = app.portfolio.len() as u16 + 5;
        let (wr, rest);
        if lp_h >= watch_need + port_need + if narrow { 6 } else { 10 } {
            (wr, rest) = split_v(left, watch_need);
            let (p, e) = split_v(rest, port_need);
            a.port = Some(p);
            a.eco = Some(e);
        } else if lp_h >= watch_need + port_need {
            (wr, rest) = split_v(left, watch_need);
            a.port = Some(rest);
        } else {
            let ph = port_need.min((lp_h / 2).max(5));
            (wr, rest) = split_v(left, lp_h.saturating_sub(ph));
            a.port = Some(rest);
        }
        if !narrow {
            a.watch = Some(wr);
        }
    }
    if work.width > 0 {
        let (centre, right) = if sh.stack {
            let ch = work.height * 3 / 5;
            let (c, r) = split_v(work, ch);
            (Some(c), Some(r))
        } else if sh.mode == Mode::Wide {
            let (c, r) = split_h(work, work.width.saturating_sub(rw));
            (Some(c), Some(r))
        } else if view == Some(View::N) {
            (None, Some(work))
        } else {
            (Some(work), None)
        };
        if let Some(c) = centre {
            let need = keystats_lines(app.sec(), &app.all, c.width.saturating_sub(4).max(20) as usize).len() as u16 + 2;
            if c.height >= 22 {
                let (ch, st) = split_v(c, c.height - need);
                a.chart = Some(ch);
                a.stats = Some(st);
            } else {
                a.chart = Some(c);
            }
        }
        if let Some(r) = right {
            let top_rows = if r.height >= 50 { 12 } else { 7 };
            if r.height >= 30 {
                let (n, t) = split_v(r, r.height - top_rows - 2);
                a.news = Some(n);
                a.top = Some(t);
            } else {
                a.news = Some(r);
            }
        }
    }
    a
}

// ---------------------------------------------------------------- draw

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let buf = f.buffer_mut();
    mouse::clear();
    crate::explain::begin_frame(app.explain_hover.is_some() || app.explain_key.is_some() || app.pointer_dirty);
    fill(buf, area, T::BG);
    if area.width < 20 || area.height < 8 {
        put(buf, 0, 0, "desk: window too small", area.width, fg(T::DIM));
        return;
    }
    if app.alrt.is_some() || app.lp.is_some() || app.research.is_some() {
        mouse::add(area, Hit::Pane(List::Screen));
        let cmd = if app.alrt.is_some() {
            crate::ui_alrt::draw(buf, area, app)
        } else if app.lp.is_some() { crate::ui_lp::draw(buf, area, app) } else { crate::ui_opt::draw(buf, area, app) };
        crate::ui_opt::explain_pass(buf, area, app);
        if !app.completions.is_empty() && app.focus == Focus::Cmd {
            draw_completions(buf, area, cmd, app);
        }
        if let Some(m) = &mut app.modal {
            draw_modal(buf, area, m);
        }
        return;
    }
    let a = layout(app, area);
    for (r, l) in [(Some(a.strip), List::Strip), (a.wstrip, List::WStrip), (a.watch, List::Watch), (a.port, List::Port), (a.chart, List::Chart), (a.news, List::News), (Some(a.cmd), List::Comp)] {
        if let Some(r) = r {
            mouse::add(r, Hit::Pane(l));
        }
    }
    draw_strip(buf, a.strip, app);
    if let Some(r) = a.wstrip {
        draw_wstrip(buf, r, app);
    }
    if let Some(r) = a.watch {
        let inner = panel(buf, r, &plain_title("WATCHLIST"), &app.watch_note, app.focus == Focus::Watch);
        draw_watchlist(buf, inner, app);
    }
    if let Some(r) = a.port {
        let mut t = tab_title(app, View::Port, "PORTFOLIO");
        if let Some((chip, real)) = &app.port_src {
            // where the rows came from: the real account, or the config sample (and why)
            t.push("  ", fg(T::DIM));
            t.push(chip.as_str(), if *real { fg(T::MUTED) } else { fgb(T::ACCENT) });
        }
        let inner = panel(buf, r, &t, "", app.focus == Focus::Port);
        draw_portfolio(buf, inner, app);
    }
    if let Some(r) = a.eco {
        let t = if app.demo { "ECO · today".to_string() } else { format!("ECO{}", app.eco_label()) };
        let inner = panel(buf, r, &plain_title(&t), "", false);
        draw_eco(buf, inner, &app.eco_rows, 2, &app.eco_status);
    }
    if let Some(r) = a.chart {
        let t = tab_title(app, View::GP, &format!("{} GP", app.sec().ticker));
        let inner = panel(buf, r, &t, &app.chart_note, false);
        draw_chart_panel(buf, inner, app);
    }
    if let Some(r) = a.stats {
        let inner = panel(buf, r, &plain_title("KEY STATS"), "", false);
        for (i, ln) in keystats_lines(app.sec(), &app.all, inner.width as usize).iter().enumerate() {
            if (i as u16) < inner.height {
                draw_ln(buf, inner.x, inner.y + i as u16, inner.width, ln);
            }
        }
    }
    if let Some(r) = a.news {
        let label = if app.news_top_mode { "TOP · market".to_string() } else { format!("NEWS · {}", app.sec().ticker) };
        let t = tab_title(app, View::N, &label);
        let inner = panel(buf, r, &t, &app.news_note, app.focus == Focus::News);
        draw_news(buf, inner, app);
    }
    if let Some(r) = a.top {
        let inner = panel(buf, r, &plain_title("TOP STORIES"), "", false);
        draw_top(buf, inner, app);
    }
    draw_cmdbar(buf, a.cmd, app);
    draw_hints(buf, a.hints, app);
    draw_status(buf, a.status, app);
    crate::ui_opt::explain_pass(buf, area, app);
    if !app.completions.is_empty() && app.focus == Focus::Cmd {
        draw_completions(buf, area, a.cmd, app);
    }
    if let Some(m) = &mut app.modal {
        draw_modal(buf, area, m);
    }
}

fn tab_title(app: &App, active: View, label: &str) -> Ln {
    if !app.shape.views.contains(&active) {
        return plain_title(label);
    }
    let mut t = Ln::new();
    for (i, v) in app.shape.views.iter().enumerate() {
        if i > 0 {
            t.push(" │ ", fg(T::GRID));
        }
        if *v == active {
            t.push_hit(label, fgb(T::ACCENT), Hit::View(*v));
        } else {
            t.push_hit(v.label(), fg(T::DIM), Hit::View(*v));
        }
    }
    t.push("   ", fg(T::DIM));
    t.push_hit("[", fg(T::DIM), mouse::key('['));
    t.push(" ", fg(T::DIM));
    t.push_hit("]", fg(T::DIM), mouse::key(']'));
    t
}

fn chg_style(s: &Security) -> Style {
    if s.has_quote { mv(s.chg_pct) } else { fg(T::DIM) }
}

// ---------------------------------------------------------------- market strip

const SHORT: &[(&str, &str)] = &[("AUDUSD", "AUD")];
fn short_code(t: &str) -> &str {
    SHORT.iter().find(|(a, _)| *a == t).map(|(_, b)| *b).unwrap_or(t)
}

fn draw_strip(buf: &mut Buffer, r: Rect, app: &App) {
    let foc = app.focus == Focus::Strip;
    if foc {
        fill(buf, r, T::PANEL);
    }
    let w = r.width as usize;
    let n = app.idx.len();
    let tile = |i: usize| -> (Option<Color>, bool) {
        let sel = app.sel == app.idx[i];
        (sel.then_some(T::SELECT_BG), sel)
    };
    if w / n >= 16 {
        let tw = w / n;
        let (mut l1, mut l2) = (Ln::new(), Ln::new());
        for (i, &si) in app.idx.iter().enumerate() {
            let s = &app.all[si];
            let tile_w = if i < n - 1 { tw } else { w - tw * (n - 1) };
            let inner = tile_w.saturating_sub(4);
            let (b, sel) = tile(i);
            mouse::add(Rect::new(r.x + (tw * i) as u16, r.y, tile_w as u16, 2), Hit::Row(List::Strip, i));
            let mark = if sel && foc { "▍" } else { " " };
            let p = s.chg();
            l1.push(mark, on(fg(T::ACCENT), b));
            l1.push(&s.ticker, on(if sel { fgb(T::ACCENT) } else { fg(T::MUTED) }, b));
            l1.push(" ".repeat(inner.saturating_sub(s.ticker.len() + wlen(&p)).max(1)), on(Style::new(), b));
            l1.push(format!("{p} "), on(chg_style(s), b));
            l2.push(mark, on(fg(T::ACCENT), b));
            l2.push(ljust(&s.px(), inner + 1), on(fgb(T::TEXT), b));
            let sep = if i < n - 1 { " │" } else { "  " };
            l1.push(sep, fg(T::BORDER));
            l2.push(sep, fg(T::BORDER));
        }
        draw_ln(buf, r.x, r.y, r.width, &l1);
        draw_ln(buf, r.x, r.y + 1, r.width, &l2);
        return;
    }
    // narrow: a 2-row grid of equal tiles; rotate so the selected one is shown
    let val = |s: &Security| if s.last >= 1000.0 && s.has_quote { num(s.last, 0, true) } else { s.px() };
    let need = app
        .idx
        .iter()
        .map(|&i| {
            let s = &app.all[i];
            short_code(&s.ticker).len() + wlen(&val(s)) + wlen(&pct(s.chg_pct)) + 6
        })
        .max()
        .unwrap_or(20);
    let per_row = (n.div_ceil(2)).min(w / need).max(1);
    let tw = w / per_row;
    let shown = n.min(per_row * 2);
    let cur = app.idx.iter().position(|&i| i == app.sel).unwrap_or(0);
    let start = if cur < shown { 0 } else { cur + 1 - shown };
    let order: Vec<usize> = (0..shown).map(|k| (start + k) % n).collect();
    for ri in 0..2 {
        let row: Vec<usize> = order.iter().skip(ri * per_row).take(per_row).copied().collect();
        let mut line = Ln::new();
        for (k, &i) in row.iter().enumerate() {
            let s = &app.all[app.idx[i]];
            let v = val(s);
            let p = s.chg();
            let (b, sel) = tile(i);
            mouse::add(Rect::new(r.x + line.width() as u16, r.y + ri as u16, tw as u16, 1), Hit::Row(List::Strip, i));
            let cell = tw.saturating_sub(2);
            line.push(if sel && foc { "▍" } else { " " }, on(fg(T::ACCENT), b));
            let code = short_code(&s.ticker);
            line.push(format!("{code} "), on(if sel { fgb(T::ACCENT) } else { fg(T::MUTED) }, b));
            line.push(&v, on(fgb(T::TEXT), b));
            let pad = cell as i64 - 2 - code.len() as i64 - wlen(&v) as i64 - wlen(&p) as i64 - 1;
            line.push(" ".repeat(pad.max(1) as usize), on(Style::new(), b));
            line.push(format!("{p} "), on(chg_style(s), b));
            line.push(if k < row.len() - 1 { "│ " } else { "" }, fg(T::BORDER));
        }
        draw_ln(buf, r.x, r.y + ri as u16, r.width, &line);
    }
}

fn draw_wstrip(buf: &mut Buffer, r: Rect, app: &App) {
    let foc = app.focus == Focus::WStrip;
    if foc {
        fill(buf, r, T::PANEL);
    }
    let w = r.width as usize;
    let cur = app.watch.iter().position(|&i| i == app.sel);
    let items: Vec<Ln> = app
        .watch
        .iter()
        .enumerate()
        .map(|(i, &si)| {
            let s = &app.all[si];
            let sel = Some(i) == cur;
            let b = sel.then_some(T::SELECT_BG);
            Ln::new()
                .tag(Hit::Row(List::WStrip, i))
                .s(format!(" {} ", s.ticker), on(fgb(if sel { T::ACCENT } else { T::TEXT }), b))
                .s(format!("{} ", s.chg()), on(chg_style(s), b))
        })
        .collect();
    let mut start = 0;
    if let Some(c) = cur {
        start = c;
        let mut used = items[c].width();
        while start > 0 && (used + items[start - 1].width() + 1) as f64 <= w as f64 * 0.4 {
            start -= 1;
            used += items[start].width() + 1;
        }
    }
    let mut out = Ln::new().s(if start > 0 { "‹ " } else { "  " }, fg(T::DIM));
    for it in &items[start..] {
        if out.width() + it.width() + 3 > w {
            let pad = w.saturating_sub(out.width() + 1);
            out.push(" ".repeat(pad), Style::new());
            out.push("›", fg(T::DIM));
            break;
        }
        out.append(it.clone());
        out.push(" ", Style::new());
    }
    draw_ln(buf, r.x, r.y, r.width, &out);
}

// ---------------------------------------------------------------- watchlist / portfolio / eco

fn draw_watchlist(buf: &mut Buffer, r: Rect, app: &mut App) {
    let w = r.width as usize;
    let show_vol = w >= 44;
    let (tk_w, last_w, chg_w, vol_w) = (6, 9, 8, if show_vol { 7 } else { 0 });
    let mut sp_w = w.saturating_sub(1 + tk_w + last_w + chg_w + vol_w + 3);
    if sp_w < 4 {
        sp_w = 0;
    }
    let mut hdr = format!(" {}{}{}", ljust("TICKER", tk_w), rjust("LAST", last_w), rjust("CHG", chg_w));
    if show_vol {
        hdr += &rjust("VOL", vol_w);
    }
    if sp_w > 0 {
        hdr += "   1M";
    }
    put(buf, r.x, r.y, &hdr, r.width, fg(T::DIM));
    let now = Instant::now();
    let focused = app.focus == Focus::Watch;
    let n = app.watch.len();
    let rows = app.wl.window(n, r.height.saturating_sub(1) as usize);
    for (k, i) in rows.enumerate() {
        let y = r.y + 1 + k as u16;
        let s = &app.all[app.watch[i]];
        let sel = app.watch[i] == app.sel;
        let b = sel.then_some(T::SELECT_BG);
        mouse::add(Rect::new(r.x, y, r.width, 1), Hit::Row(List::Watch, i));
        if sel {
            fill(buf, Rect::new(r.x, y, r.width, 1), T::SELECT_BG);
        }
        let mut ln = Ln::new()
            .s(if sel && focused { "▍" } else { " " }, fg(T::ACCENT))
            .s(ljust(&s.ticker, tk_w), fgb(if sel { T::ACCENT } else { T::TEXT }));
        let mut last_st = fg(T::TEXT);
        if let Some((t, d)) = app.flash.get(&s.ticker)
            && now.duration_since(*t).as_secs_f64() < 0.7
        {
            last_st = fgb(if *d > 0 { T::UP } else { T::DOWN });
        }
        ln.push(rjust(&s.px(), last_w), last_st);
        ln.push(rjust(&s.chg(), chg_w), chg_style(s));
        if show_vol {
            ln.push(rjust(&if s.has_quote { fmt_big(s.volume) } else { "—".into() }, vol_w), fg(T::MUTED));
        }
        let x = draw_ln(buf, r.x, y, r.width, &ln);
        if sp_w > 0 && s.spark.len() > 1 {
            let trend = s.spark[s.spark.len() - 1] - s.spark[0];
            let col = T::lerp(if trend >= 0.0 { T::UP } else { T::DOWN }, T::PANEL, 0.25);
            chart::spark(buf, x + 3, y, &s.spark, sp_w.min((r.right() - x - 3) as usize), on(fg(col), b));
        }
    }
}

fn draw_portfolio(buf: &mut Buffer, r: Rect, app: &mut App) {
    let w = r.width as usize;
    let mut cols: Vec<(&str, usize, bool)> =
        vec![("TICKER", 6, true), ("CCY", 4, false), ("QTY", 6, false), ("AVG", 9, false), ("LAST", 9, false), ("P&L", 9, false), ("%", 8, false)];
    for drop in ["CCY", "AVG", "QTY", "LAST"] {
        if cols.iter().map(|c| c.1).sum::<usize>() < w {
            break;
        }
        cols.retain(|c| c.0 != drop);
    }
    let spare = w as i64 - 1 - cols.iter().map(|c| c.1 as i64).sum::<i64>();
    if spare > 0 {
        let num_c = cols.len() - 1;
        for (k, c) in cols.iter_mut().skip(1).enumerate() {
            c.1 += spare as usize / num_c + usize::from(k < spare as usize % num_c);
        }
    }
    let just = |s: &str, cw: usize, l: bool| if l { ljust(s, cw) } else { rjust(s, cw) };
    let hdr: String = std::iter::once(" ".to_string()).chain(cols.iter().map(|(n, cw, l)| just(n, *cw, *l))).collect();
    put(buf, r.x, r.y, &hdr, r.width, fg(T::DIM));
    // AUD per unit of a row's currency, from the hidden FX lines (AUDUSD=X is USD per AUD)
    let fx = |ccy: &str| -> Option<f64> {
        if ccy == "AUD" {
            return Some(1.0);
        }
        let (_, sym) = crate::app_live::PORT_FX.iter().find(|(c, _)| *c == ccy)?;
        let s = &app.all[app.find_yahoo(sym)?];
        (s.has_quote && s.last > 0.0).then(|| 1.0 / s.last)
    };
    // TOTAL in AUD (or in the one currency every row shares); None while an FX quote is missing
    let one = app.portfolio.first().map(|p| p.ccy.clone()).filter(|c| app.portfolio.iter().all(|p| &p.ccy == c));
    let tot_sym = match one.as_deref() {
        Some("USD") => "US$",
        Some("HKD") => "HK$",
        _ => "A$",
    };
    let fx = |ccy: &str| if one.is_some() { Some(1.0) } else { fx(ccy) };
    let (mut tot_cost, mut tot_val) = (Some(0.0), Some(0.0));
    let mut rows = vec![];
    for (pi, p) in app.portfolio.iter().enumerate() {
        let Some(si) = app.port_sec(pi) else { continue };
        let s = &app.all[si];
        let cost = p.qty * p.avg;
        let val = p.qty * if s.has_quote { s.last } else { p.avg };
        let f = fx(&p.ccy);
        tot_cost = tot_cost.zip(f).map(|(t, f)| t + cost * f);
        tot_val = tot_val.zip(f).map(|(t, f)| t + val * f);
        rows.push((si, p.qty, p.avg, val - cost, (val / cost - 1.0) * 100.0, pi));
    }
    let visible = r.height.saturating_sub(3) as usize;
    let focused = app.focus == Focus::Port;
    let win = app.pl.window(rows.len(), visible);
    for (k, i) in win.enumerate() {
        let (si, qty, avg, pnl, pp, pi) = rows[i];
        let s = &app.all[si];
        let sel = si == app.sel;
        let y = r.y + 1 + k as u16;
        mouse::add(Rect::new(r.x, y, r.width, 1), Hit::Row(List::Port, pi));
        if sel {
            fill(buf, Rect::new(r.x, y, r.width, 1), T::SELECT_BG);
        }
        let mut ln = Ln::new().s(if sel && focused { "▍" } else { " " }, fg(T::ACCENT));
        for (n, cw, l) in &cols {
            let (v, st) = match *n {
                "TICKER" => (s.ticker.clone(), fgb(if sel { T::ACCENT } else { T::TEXT })),
                "LAST" | "P&L" | "%" if !s.has_quote => ("—".into(), fg(T::DIM)),
                "CCY" => (app.portfolio[pi].ccy.clone(), fg(T::DIM)),
                "QTY" => (num(qty, if qty.fract().abs() > 1e-9 { 2 } else { 0 }, true), fg(T::MUTED)),
                "AVG" => (num(avg, 2, true), fg(T::MUTED)),
                "LAST" => (num(s.last, 2, true), fg(T::TEXT)),
                "P&L" => (signed(pnl, 0), mv(pnl)),
                _ => (pct(pp), mv(pp)),
            };
            ln.push(just(&v, *cw, *l), st);
        }
        draw_ln(buf, r.x, y, r.width, &ln);
    }
    let y = r.y + 1 + visible.min(rows.len()) as u16;
    if y < r.bottom() {
        put(buf, r.x, y, &format!(" {}", "─".repeat(w.saturating_sub(2))), r.width, fg(T::GRID));
    }
    if y + 1 < r.bottom()
        && let (Some(tot_cost), Some(tot_val)) = (tot_cost, tot_val)
        && tot_cost > 0.0
    {
        let (pnl, pp) = (tot_val - tot_cost, (tot_val / tot_cost - 1.0) * 100.0);
        let right = Ln::new()
            .s(format!("{tot_sym}{}  ", fmt_big(tot_val)), fgb(T::TEXT))
            .s(signed(pnl, 0), mvb(pnl))
            .s(rjust(&pct(pp), 8), mvb(pp));
        put(buf, r.x, y + 1, " TOTAL", r.width, fgb(T::MUTED));
        let rw = right.width() as u16;
        if rw + 7 <= r.width {
            draw_ln(buf, r.right() - rw, y + 1, rw, &right);
        }
    }
}

/// Calendar rows (eco::rows): dot colour = impact (hollow = holiday), actual bold when known. The
/// dashboard panel keeps medium and high impact; the ECO modal shows everything.
fn draw_eco(buf: &mut Buffer, r: Rect, rows: &[crate::eco::Row], min_impact: u8, status: &str) {
    let w = r.width as usize;
    let wide = w >= 44;
    let val_w = if wide { 7 } else { 6 };
    let pre = if wide { 14 } else { 9 }; // " 08:30 AU ● " vs " 08:30 ● "
    let ev_w = w.saturating_sub(pre + val_w * 2);
    let hdr = format!(
        " TIME  {}  {}{}{}",
        if wide { "CTY  " } else { "" },
        ljust("EVENT", ev_w),
        rjust("ACT", val_w),
        rjust("FCST", val_w)
    );
    put(buf, r.x, r.y, &hdr, r.width, fg(T::DIM));
    let data = crate::eco::shown(rows, min_impact);
    if !data.iter().any(|e| e.is_event()) {
        if r.height > 1 {
            put(buf, r.x, r.y + 1, if status == "loading" { " loading…" } else { " no data" }, r.width, fg(T::DIM));
        }
        return;
    }
    let mut y = r.y + 1;
    for e in data {
        if y >= r.bottom() {
            break;
        }
        if !e.is_event() {
            let lab = format!(" {} ", e.phase);
            let col = if e.phase == "now" { T::lerp(T::ACCENT, T::PANEL, 0.45) } else { T::DIM };
            let s = format!(" ───{lab}{}", "─".repeat(w.saturating_sub(wlen(&lab) + 5)));
            put(buf, r.x, y, &s, r.width, fg(col));
            y += 1;
            continue;
        }
        let past = e.phase == "past";
        let tc = if past { T::DIM } else { T::MUTED };
        let mut ln = Ln::new().s(format!(" {} ", e.time), fg(tc));
        if wide {
            ln.push(format!(" {} ", e.cty), fg(tc));
        }
        let dot = match e.imp {
            3 => T::ACCENT,
            2 => T::MUTED,
            0 => T::DIM,
            _ => T::GRID,
        };
        let g = if e.imp == 0 { "○" } else { "●" }; // hollow: holiday, markets shut
        ln.push(if wide { format!(" {g} ") } else { format!("{g} ") }, fg(dot));
        ln.push(ljust(&fit(&e.event, ev_w.saturating_sub(1)), ev_w), fg(if past { T::MUTED } else { T::TEXT }));
        let act = if e.act.is_empty() { "—" } else { e.act.as_str() };
        ln.push(rjust(act, val_w), if e.act.is_empty() { fg(T::GRID) } else { fgb(T::TEXT) });
        let fc = if e.fcst.is_empty() { "—" } else { e.fcst.as_str() };
        ln.push(rjust(fc, val_w), fg(if e.fcst.is_empty() { T::GRID } else { T::MUTED }));
        draw_ln(buf, r.x, y, r.width, &ln);
        y += 1;
    }
}

// ---------------------------------------------------------------- chart panel

fn draw_chart_panel(buf: &mut Buffer, r: Rect, app: &App) {
    if r.height < 3 {
        return;
    }
    let s = app.sec();
    let w = r.width as usize;
    let tf = app.tf;
    // line 1: ticker, market key, name, sector ... range tabs
    let mut tabs = Ln::new();
    for (k, t) in Tf::ALL.into_iter().enumerate() {
        let hit = mouse::key(char::from(b'1' + k as u8));
        if t == tf {
            tabs.push_hit(format!(" {} ", t.label()), fg_bg(T::BG, T::ACCENT).add_modifier(ratatui::style::Modifier::BOLD), hit);
        } else {
            tabs.push_hit(format!(" {} ", t.label()), fg(T::MUTED), hit);
        }
        if w >= 50 {
            tabs.push(" ", Style::new());
        }
    }
    let mut l1 = Ln::new();
    // widest first: key, name, exchange, sector; then drop sector, exchange, the long key, the name
    for variant in 0..5 {
        l1 = Ln::new().s(&s.ticker, fgb(T::ACCENT)).s(format!(" {}   ", s.market_key(variant < 3)), fg(T::DIM));
        if variant < 4 {
            l1.push(&s.name, fg(T::TEXT));
        }
        if variant < 2 && s.kind == Kind::Equity && !s.exchange.is_empty() {
            l1.push(format!("  ·  {}", s.exchange), fg(T::DIM));
        }
        if variant < 1 && !s.sector.is_empty() {
            l1.push(format!("  ·  {}", s.sector), fg(T::DIM));
        }
        if l1.width() + tabs.width() < w {
            break;
        }
    }
    let x = draw_ln(buf, r.x, r.y, r.width, &l1);
    let tw = tabs.width() as u16;
    if r.right() >= tw && r.right() - tw > x {
        draw_ln(buf, r.right() - tw, r.y, tw, &tabs);
    }
    // line 2: last, change over the range, O/H/L
    let fallback = [s.prev_close(), s.last];
    let ser: &[f64] = if s.series[tf.idx()].len() >= 2 { &s.series[tf.idx()] } else { &fallback };
    let refv = if tf == Tf::D1 { s.prev_close() } else { ser[0] };
    let ch = s.last - refv;
    let chp = if refv != 0.0 { ch / refv * 100.0 } else { 0.0 };
    if !s.has_quote {
        put(buf, r.x, r.y + 1, "—", r.width, fgb(T::TEXT));
    }
    // A % move only means something for a ratio or a price; on a spread it flips sign at zero.
    let spread = s.ex.as_ref().is_some_and(|e| e.is_spread());
    let move_txt = if spread { String::new() } else { format!("  {}", pct(chp)) };
    let mut l2 = if !s.has_quote { Ln::new() } else { Ln::new()
        .s(s.px(), fgb(T::TEXT))
        .s(format!("  {}{move_txt}", crate::model::sign_on(ch, s.px_of(ch.abs()))), mvb(ch))
        .s(format!("  {}", tf.label()), fg(T::DIM)) };
    if s.has_quote
        && let Some(e) = &s.ex
        && let (Some(z), Some(mu), Some(sd)) = e.z
    {
        let zc = if z.abs() >= 2.0 { T::ACCENT } else { T::TEXT };
        l2.push("   ", Style::new());
        l2.push(" z ", fg_bg(T::DIM, T::RAISED));
        l2.push(format!("{}σ ", crate::model::sgn(z, 2)), fg_bg(zc, T::RAISED).add_modifier(ratatui::style::Modifier::BOLD));
        l2.push(format!("  1Y μ {}  σ {}", s.px_of(mu), s.px_of(sd)), fg(T::DIM));
    }
    // how old this price is, from the exchange's own clock
    if let Some((t, c)) = fresh_label(app, app.sel) {
        let chip = fresh_chip(&t, c);
        if l2.width() + chip.width() + 3 <= w {
            l2.push("   ", Style::new());
            l2.append(chip);
        }
    }
    let x = if s.has_quote { draw_ln(buf, r.x, r.y + 1, r.width, &l2) } else { r.x + 1 };
    let (hi, lo) = (max(ser), min(ser));
    let stat_opts = if !s.has_quote { vec![] } else { vec![
        format!("O {}   H {}   L {}", s.px_of(ser[0]), s.px_of(hi), s.px_of(lo)),
        format!("H {}  L {}", s.px_of(hi), s.px_of(lo)),
    ] };
    for stats in stat_opts {
        let sw = wlen(&stats) as u16;
        if (x - r.x) as usize + sw as usize + 2 <= w {
            put(buf, r.right() - sw, r.y + 1, &stats, sw, fg(T::MUTED));
            break;
        }
    }
    let gap = if app.shape.short { 0 } else { 1 };
    let cr = Rect::new(r.x, r.y + 2 + gap, r.width, r.height.saturating_sub(2 + gap));
    if cr.height < 4 {
        return;
    }
    let prices = &s.series[tf.idx()];
    if prices.len() < 2 {
        let msg = if app.chart_note.is_empty() { "loading chart…" } else { &app.chart_note };
        let pad = (w.saturating_sub(wlen(msg))) / 2;
        put(buf, cr.x + pad as u16, cr.y + cr.height / 2, msg, cr.width, fg(T::DIM));
        return;
    }
    let synth;
    let times = if s.times[tf.idx()].len() == prices.len() {
        &s.times[tf.idx()]
    } else {
        synth = demo::axis_times(tf, prices.len(), app.now);
        &synth
    };
    let refl = (tf == Tf::D1 && s.has_quote).then(|| s.prev_close());
    chart::render_chart(buf, cr, prices, &s.volumes[tf.idx()], times, tf, refl, "prev");
}

fn range_bar(s: &Security, lo: f64, hi: f64, w: usize) -> Ln {
    let (a, b) = (s.px_of(lo), s.px_of(hi));
    let bar_w = w.saturating_sub(wlen(&a) + wlen(&b) + 2).max(4);
    let span = if hi - lo == 0.0 { 1.0 } else { hi - lo };
    let pos = (((s.last - lo) / span * (bar_w - 1) as f64) as i64).clamp(0, bar_w as i64 - 1) as usize;
    Ln::new()
        .s(format!("{a} "), fg(T::MUTED))
        .s("━".repeat(pos), fg(T::GRID))
        .s("●", fg(T::ACCENT))
        .s("━".repeat(bar_w - pos - 1), fg(T::GRID))
        .s(format!(" {b}"), fg(T::MUTED))
}

pub fn keystats_lines(s: &Security, legs: &[Security], w: usize) -> Vec<Ln> {
    if !s.has_quote {
        return vec![Ln::new().s(" waiting for a quote…", fg(T::DIM))];
    }
    let (lo52, hi52) = s.wk52();
    let mut leg_cells: Vec<(&str, String)> = vec![];
    if let Some(e) = &s.ex {
        for (sym, li) in &e.legs {
            leg_cells.push((sym.as_str(), legs.get(*li).map_or("—".into(), |l| l.px())));
        }
        if let (Some(z), Some(mu), Some(sd)) = e.z {
            leg_cells.extend([("z 1Y", format!("{}σ", crate::model::sgn(z, 2))), ("μ", s.px_of(mu)), ("σ", s.px_of(sd))]);
        }
    }
    let cells: Vec<(&str, String)> = if s.ex.is_some() {
        leg_cells
    } else if s.kind == Kind::Index {
        vec![
            ("Open", s.px_of(s.day_open())),
            ("Prev", s.px_of(s.prev_close())),
            ("High", s.px_of(s.day_high())),
            ("Low", s.px_of(s.day_low())),
            ("Chg", pct(s.chg_pct)),
        ]
    } else {
        vec![
            ("Open", num(s.day_open(), 2, true)),
            ("Prev", num(s.prev_close(), 2, true)),
            ("Vol", fmt_big(s.volume)),
            ("Avg", fmt_big(s.avg_volume)),
            ("Mkt cap", fmt_big(s.mkt_cap)),
            ("P/E", if s.pe > 0.0 { format!("{:.1}", s.pe) } else { "—".into() }),
        ]
    };
    let n = cells.len();
    let mut per = n;
    while per > 1 && cells[..per].iter().map(|(l, v)| l.len() + wlen(v) + 2).sum::<usize>() + 3 * (per - 1) > w {
        per -= 1;
    }
    per = n.div_ceil(n.div_ceil(per)); // balance rows
    let grid: Vec<&[(&str, String)]> = cells.chunks(per).collect();
    let lab_w: Vec<usize> = (0..per).map(|c| grid.iter().filter_map(|r| r.get(c)).map(|x| x.0.len()).max().unwrap_or(0)).collect();
    let val_w: Vec<usize> = (0..per).map(|c| grid.iter().filter_map(|r| r.get(c)).map(|x| wlen(&x.1)).max().unwrap_or(0)).collect();
    let spare = w.saturating_sub(lab_w.iter().sum::<usize>() + val_w.iter().sum::<usize>() + 2 * per);
    let mut lines = vec![];
    for chunk in &grid {
        let mut ln = Ln::new();
        for (k, (label, val)) in chunk.iter().enumerate() {
            let extra = spare / per + usize::from(k < spare % per);
            ln.push(format!(" {} ", ljust(label, lab_w[k])), fg(T::DIM));
            ln.push(format!("{}{}", ljust(val, val_w[k]), " ".repeat(extra)), fg(T::TEXT));
        }
        lines.push(ln);
    }
    let ranges = [("Day", s.day_low(), s.day_high()), ("52w", lo52, hi52)];
    if w >= 80 {
        let half = w / 2;
        let mut ln = Ln::new();
        for (label, lo, hi) in ranges {
            ln.push(format!(" {label} "), fg(T::DIM));
            ln.append(range_bar(s, lo, hi, half.saturating_sub(label.len() + 4)));
            ln.push("   ", Style::new());
        }
        lines.push(ln);
    } else {
        for (label, lo, hi) in ranges {
            let mut ln = Ln::new().s(format!(" {label} "), fg(T::DIM));
            ln.append(range_bar(s, lo, hi, w.saturating_sub(label.len() + 3)));
            lines.push(ln);
        }
    }
    lines
}

// ---------------------------------------------------------------- news

fn sent_tag(s: Option<i8>) -> (&'static str, Color) {
    match s {
        Some(1) => ("▲ POS", T::UP),
        Some(-1) => ("▼ NEG", T::DOWN),
        Some(_) => ("• NEU", T::DIM),
        None => ("", T::DIM),
    }
}

fn draw_news(buf: &mut Buffer, r: Rect, app: &mut App) {
    let (w, h) = (r.width as usize, r.height as usize);
    let focused = app.focus == Focus::News;
    let compact = h < 12 || w < 34;
    if app.news.is_empty() {
        let msg = if app.news_empty.is_empty() { "no headlines" } else { &app.news_empty };
        put(buf, r.x, r.y, &format!("  {msg}"), r.width, fg(T::DIM));
        return;
    }
    let wrapped: Vec<Vec<String>> =
        app.news.iter().map(|it| wrap(&it.head, w.saturating_sub(3), if compact { 1 } else { 2 })).collect();
    let heights: Vec<usize> = wrapped.iter().map(|l| 1 + l.len() + usize::from(!compact)).collect();
    let nl = &mut app.nl;
    nl.top = nl.top.min(nl.cursor);
    while nl.top < nl.cursor && heights[nl.top..=nl.cursor].iter().sum::<usize>() > h + usize::from(!compact) {
        nl.top += 1;
    }
    let mut y = r.y;
    let mut used = 0;
    for i in nl.top..app.news.len() {
        if used + heights[i] - usize::from(!compact) > h {
            break;
        }
        used += heights[i];
        let it = &app.news[i];
        let sel = focused && i == nl.cursor;
        let b = sel.then_some(T::SELECT_BG);
        let rows = 1 + wrapped[i].len() as u16;
        mouse::add(Rect::new(r.x, y, r.width, rows), Hit::Row(List::News, i));
        if sel {
            fill(buf, Rect::new(r.x, y, r.width, rows), T::SELECT_BG);
        }
        let bar = if sel { "▍" } else { " " };
        let (tag, col) = sent_tag(it.sent);
        let meta = Ln::new()
            .s(bar, fg(T::ACCENT))
            .s(format!("{:>3}  ", fmt_age(it.age_min)), fg(T::MUTED))
            .s(&it.src, fgb(if sel { T::ACCENT } else { T::MUTED }));
        draw_ln(buf, r.x, y, r.width, &meta);
        if !tag.is_empty() {
            let tw = wlen(tag) as u16 + 1;
            put(buf, r.right().saturating_sub(tw), y, tag, tw, on(fg(col), b));
        }
        y += 1;
        for ln in &wrapped[i] {
            let row = Ln::new().s(bar, fg(T::ACCENT)).s(format!("  {ln}"), fg(T::TEXT));
            draw_ln(buf, r.x, y, r.width, &row);
            y += 1;
        }
        if !compact {
            y += 1;
        }
    }
}

fn draw_top(buf: &mut Buffer, r: Rect, app: &App) {
    let w = r.width as usize;
    if app.top_stories.is_empty() {
        let failed = app.live.as_ref().is_some_and(|l| l.news_err.contains_key(crate::app_live::MARKET));
        let msg = if failed { " no market headlines (feeds unreachable)" } else { " loading market headlines…" };
        put(buf, r.x, r.y, msg, r.width, fg(T::DIM));
    }
    let many = app.top_stories.len() > 9;
    for (i, it) in app.top_stories.iter().take(r.height as usize).enumerate() {
        let meta = format!("{} {}", it.src, fmt_age(it.age_min));
        let num_s = if many { format!(" {:>2} ", i + 1) } else { format!(" {} ", i + 1) };
        let hw = w.saturating_sub(num_s.len() + meta.len() + 2);
        let ln = Ln::new()
            .s(&num_s, fgb(T::ACCENT))
            .s(ljust(&fit(&it.head, hw), hw + 1), fg(T::TEXT))
            .s(format!("{meta} "), fg(T::DIM));
        draw_ln(buf, r.x, r.y + i as u16, r.width, &ln);
    }
}

// ---------------------------------------------------------------- command bar, hints, status

fn draw_cmdbar(buf: &mut Buffer, r: Rect, app: &App) {
    let focused = app.focus == Focus::Cmd;
    let inner = if r.height >= 3 {
        let p = panel(buf, r, &Ln::new(), "", focused);
        Rect::new(p.x - 1, p.y, p.width + 2, 1)
    } else {
        fill(buf, r, T::PANEL);
        r
    };
    let mut ln = Ln::new()
        .s(" ", Style::new())
        .s(format!(" {} ", app.sec().ticker), fg_bg(T::BG, T::ACCENT).add_modifier(ratatui::style::Modifier::BOLD))
        .s(" ❯ ", fg(T::ACCENT));
    if app.cmd.is_empty() && !focused {
        ln.push("type a command:  NVDA GP 6M  ·  SPX N  ·  TOP  ·  F1 help", fg(T::DIM));
    } else {
        ln.push(&app.cmd, fg(T::TEXT));
        if focused {
            ln.push(" ", fg_bg(T::BG, T::ACCENT));
        }
        if app.cmd.is_empty() {
            ln.push(" type a command:  NVDA GP 6M  ·  SPX N  ·  TOP  ·  F1 help", fg(T::DIM));
        }
    }
    draw_ln(buf, inner.x, inner.y, inner.width, &ln);
}

fn hints_for(app: &App) -> (&'static str, Vec<(&'static str, &'static str)>) {
    if app.explain_key.is_some() && app.focus != Focus::Cmd {
        return ("EXPLAIN", vec![("←→", "label"), ("? esc", "close"), ("F1", "help")]);
    }
    let tail = [("?", "explain"), ("F1", "help"), ("^P", "search")];
    let view: Vec<(&str, &str)> = if app.shape.views.is_empty() { vec![] } else { vec![("[ ]", "view")] };
    let mut h: Vec<(&str, &str)>;
    if app.alrt.is_some() && app.focus != Focus::Cmd {
        let mut h = vec![("↑↓ j k", "select"), ("del", "delete"), ("ALRT …", "add"), ("a-z", "command"), ("esc", "back")];
        h.extend(tail);
        return ("ALRT", h);
    }
    if app.lp.is_some() && app.focus != Focus::Cmd {
        let mut h = crate::ui_lp::hints(app);
        h.extend(tail);
        return ("LP", h);
    }
    if let Some(r) = &app.research
        && app.focus != Focus::Cmd
    {
        if r.func == crate::research::Func::Osa && r.osa_edit {
            return ("EDIT", vec![("⏎", "apply"), ("esc", "stop editing"), ("^U", "clear")]);
        }
        let mut h = crate::ui_opt::hints(r.func);
        if r.func == crate::research::Func::Omon {
            // `?` explains the card here; the other hints still say what they do
            if r.explain.is_some() {
                h = vec![("←→", "field"), ("↑↓ j k", "strike"), ("? esc", "close")];
            } else {
                h.push(("?", "explain"));
            }
            h.push(("F1", "help"));
            h.push(("^P", "search"));
        } else {
            h.extend(tail);
        }
        return (r.func.label(), h);
    }
    let mode = match app.focus {
        Focus::Cmd => {
            h = vec![("⏎", "run"), ("tab", "complete"), ("↑↓", "pick"), ("esc", "cancel"), ("GP N DES TOP WEI", "functions")];
            return ("CMD", h);
        }
        Focus::Strip => {
            h = vec![("←→ h l", "index"), ("↓ ⏎", "watchlist"), ("1-5", "range"), ("N⏎", "its news"), ("TOP⏎", "top news")];
            h.extend(view);
            "MARKETS"
        }
        Focus::WStrip => {
            h = vec![("←→ j k", "ticker"), ("↑", "indices"), ("1-5", "range")];
            h.extend(view);
            h.push(("/", "command"));
            "WATCH"
        }
        Focus::News => {
            h = vec![("↑↓ j k", "story"), ("⏎", "read"), ("esc", "back")];
            h.extend(view);
            h.push(("tab", "panel"));
            "NEWS"
        }
        Focus::Port => {
            h = vec![("↑↓ j k", "position"), ("⏎", "chart")];
            h.extend(view);
            h.push(("tab", "panel"));
            "PORT"
        }
        Focus::Watch => {
            h = vec![("↑↓ j k", "ticker"), ("↑ at top", "indices"), ("1-5", "range")];
            h.extend(view);
            h.extend([("tab", "panel"), ("a-z", "command"), ("/", "cmd w/ j k")]);
            "WATCH"
        }
    };
    h.extend(tail);
    (mode, h)
}

pub(crate) fn draw_hints(buf: &mut Buffer, r: Rect, app: &App) {
    let (mode, hints) = if app.modal.is_some() {
        ("VIEW", vec![("esc", "close"), ("↑↓", "scroll")])
    } else {
        hints_for(app)
    };
    let mut ln = Ln::new().s(format!(" {mode} "), fg_bg(T::BG, T::ACCENT).add_modifier(ratatui::style::Modifier::BOLD)).s(" ", Style::new());
    for (k, v) in hints {
        let mut piece = Ln::new().s(format!(" {k}"), fgb(T::TEXT)).s(format!(" {v} "), fg(T::DIM));
        if k == "[ ]" {
            piece.1 = vec![(1, 1, mouse::key('[')), (3, 1, mouse::key(']'))];
        } else if let Some(key) = mouse::hint_key(k) {
            piece = piece.tag(Hit::Key(key));
        }
        if ln.width() + piece.width() > r.width as usize {
            break;
        }
        ln.append(piece);
    }
    draw_ln(buf, r.x, r.y, r.width, &ln);
}

const CLOCKS: [(&str, Tz); 5] = [
    ("NY", chrono_tz::America::New_York),
    ("LDN", chrono_tz::Europe::London),
    ("HK", chrono_tz::Asia::Hong_Kong),
    ("PER", chrono_tz::Australia::Perth),
    ("SYD", chrono_tz::Australia::Sydney),
];

/// The user's own zone (for "AWST" rather than "+08:00").
pub fn local_tz() -> Option<Tz> {
    static TZ: std::sync::OnceLock<Option<Tz>> = std::sync::OnceLock::new();
    *TZ.get_or_init(|| iana_time_zone::get_timezone().ok().and_then(|n| n.parse().ok()))
}

/// (open?, detail): "closes in 2h 05m" or "opens Mon 21:30 AWST" in the user's own clock.
pub fn market_status(now: DateTime<Utc>) -> (bool, String) {
    let et = now.with_timezone(&chrono_tz::America::New_York);
    let at = |d: chrono::NaiveDate, h: u32, m: u32| {
        chrono_tz::America::New_York.from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap()).earliest().unwrap()
    };
    let weekday = |d: chrono::NaiveDate| !matches!(d.weekday(), Weekday::Sat | Weekday::Sun);
    let (open_t, close_t) = (at(et.date_naive(), 9, 30), at(et.date_naive(), 16, 0));
    if weekday(et.date_naive()) && open_t <= et && et < close_t {
        let left = (close_t - et).num_minutes();
        return (true, format!("closes in {}h {:02}m", left / 60, left % 60));
    }
    let mut d = et.date_naive();
    if !(et < open_t && weekday(d)) {
        d += Duration::days(1);
    }
    while !weekday(d) {
        d += Duration::days(1);
    }
    let open = at(d, 9, 30);
    let label = match local_tz() {
        Some(tz) => open.with_timezone(&tz).format("%a %H:%M %Z").to_string(),
        None => open.with_timezone(&Local).format("%a %H:%M").to_string(),
    };
    (false, format!("opens {label}"))
}

/// A flash ⏎ acts on ("… · EWJ OMON ⏎"): a click on it is ⏎. `at` = where it starts in `left`.
pub(crate) fn flash_hit(r: Rect, at: usize, left: &Ln, app: &App) {
    if app.status_go.is_some() {
        let w = (left.width().saturating_sub(at) as u16).min(r.width.saturating_sub(at as u16));
        crate::mouse::add(Rect::new(r.x + at as u16, r.y, w, 1), crate::mouse::Hit::Key(crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Enter)));
    }
}

fn draw_status(buf: &mut Buffer, r: Rect, app: &App) {
    let w = r.width as usize;
    let now = Utc::now();
    let (is_open, detail) = market_status(now);
    let mut left = Ln::new()
        .s(" ● ", fg(if is_open { T::UP } else { T::DIM }))
        .s(if is_open { "NYSE OPEN" } else { "NYSE CLOSED" }, fgb(T::TEXT));
    if w >= 70 {
        left.push(format!("  {detail}"), fg(T::MUTED));
    }
    if let Some((m, until)) = &app.status_msg
        && Instant::now() < *until
    {
        left.push("   ", Style::new());
        let at = left.width();
        left.push(m, fg(T::ACCENT));
        flash_hit(r, at, &left, app);
    }
    let right = if app.demo {
        Ln::new().s(if w >= 90 { "SIMULATED · 15m delayed " } else { "SIM " }, fg(T::DIM))
    } else {
        app_data_label(app, w)
    };
    let mut clocks = Ln::new();
    let mut free = 0i64;
    for n in [5, 3, 1, 0] {
        clocks = Ln::new();
        let pick: Vec<&(&str, Tz)> = if n == 3 { vec![&CLOCKS[0], &CLOCKS[2], &CLOCKS[3]] } else { CLOCKS.iter().take(n).collect() };
        for (i, (lab, tz)) in pick.iter().enumerate() {
            if i > 0 {
                clocks.push("   ", Style::new());
            }
            clocks.push(format!("{lab} "), fg(T::DIM));
            let t = now.with_timezone(tz);
            clocks.push(if *lab == "NY" { t.format("%H:%M:%S").to_string() } else { t.format("%H:%M").to_string() }, fg(T::TEXT));
        }
        free = w as i64 - left.width() as i64 - clocks.width() as i64 - right.width() as i64;
        if free >= 4 {
            break;
        }
    }
    let mut out = left;
    out.push(" ".repeat((free / 2).max(1) as usize), Style::new());
    out.append(clocks);
    out.push(" ".repeat((free - free / 2).max(1) as usize), Style::new());
    out.append(right);
    draw_ln(buf, r.x, r.y, r.width, &out);
}

/// The feed's health, not any one price (each chart says its own age): when quotes last arrived.
pub(crate) fn app_data_label(app: &App, w: usize) -> Ln {
    let mut t = Ln::new();
    let Some(l) = &app.live else { return t };
    match l.quotes_at {
        None => t.push(if l.quote_err.is_empty() { "loading quotes… " } else { "quotes: no data " }, fg(T::DIM)),
        Some(at) => {
            let age = at.elapsed().as_secs() / 60;
            // narrow: only when the feed has stalled
            if w >= 90 || age > 5 {
                t.push(format!("quotes {age}m ago "), fg(if age > 5 { T::ACCENT } else { T::DIM }));
            }
        }
    }
    t
}

/// How old security i's price is: "15m delayed · 10:42 ET", "close Fri 16:00 ET", "live" (Binance BTC).
pub(crate) fn fresh_label(app: &App, i: usize) -> Option<(String, Color)> {
    if app.demo {
        return None;
    }
    let s = &app.all[i];
    if s.ticker == "BTC" && app.live.as_ref().is_some_and(|l| l.btc_live) {
        return Some(("live".into(), T::UP));
    }
    let f = s.fresh.as_ref()?;
    Some((crate::resolve::fresh_text(f, s.last, Utc::now()), T::DIM))
}

pub(crate) fn fresh_chip(text: &str, c: Color) -> Ln {
    Ln::new().s(format!(" {text} "), fg_bg(c, T::RAISED))
}

pub(crate) fn draw_completions(buf: &mut Buffer, area: Rect, cmd: Rect, app: &App) {
    let n = app.completions.len().min(8);
    let w = 70.min(area.width.saturating_sub(4));
    let h = n as u16 + 2;
    let bottom = if cmd.height >= 3 { cmd.y + 1 } else { cmd.y };
    let r = Rect::new(2, bottom.saturating_sub(h), w, h);
    mouse::add(r, Hit::Pane(List::Comp));
    let inner = panel(buf, r, &Ln::new(), "", true);
    let start = if app.comp_cursor >= n { (app.comp_cursor + 1 - n).min(app.completions.len() - n) } else { 0 };
    let cmd_w = app.completions.iter().map(|c| wlen(&c.0)).max().unwrap_or(4) + 3;
    for (k, i) in (start..start + n).enumerate() {
        let (c, d, hits) = &app.completions[i];
        let sel = i == app.comp_cursor;
        let y = inner.y + k as u16;
        mouse::add(Rect::new(inner.x, y, inner.width, 1), Hit::Row(List::Comp, i));
        if sel {
            fill(buf, Rect::new(inner.x, y, inner.width, 1), T::SELECT_BG);
        }
        let mut ln = Ln::new().s(if sel { "❯ " } else { "  " }, fg(T::ACCENT));
        for (j, ch) in c.chars().enumerate() {
            let hit = hits.contains(&j);
            let st = if hit || sel { fgb(if hit { T::ACCENT } else { T::TEXT }) } else { fg(T::TEXT) };
            ln.push(ch.to_string(), st);
        }
        ln.push(" ".repeat(cmd_w - wlen(c)), Style::new());
        let room = (inner.width as usize).saturating_sub(ln.width() + 1);
        ln.push(fit(d, room), fg(T::MUTED));
        draw_ln(buf, inner.x, y, inner.width, &ln);
    }
}

// ---------------------------------------------------------------- modals

fn draw_modal(buf: &mut Buffer, area: Rect, m: &mut Modal) {
    // dim what's underneath (Textual's 60% background overlay)
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(c) = buf.cell_mut((x, y)) {
                if let Color::Rgb(..) = c.fg {
                    c.fg = T::lerp(c.fg, T::BG, 0.6);
                }
                if let Color::Rgb(..) = c.bg {
                    c.bg = T::lerp(c.bg, T::BG, 0.6);
                }
            }
        }
    }
    mouse::add(area, Hit::Key(crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Esc)));
    match m {
        Modal::Func { title, body, width, scroll } => {
            let w = (*width).min(area.width.saturating_sub(4));
            let max_h = area.height.saturating_sub(4);
            let h = (body.len() as u16 + 2).min(max_h);
            let r = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
            mouse::add(r, Hit::Pane(List::Modal));
            let inner = panel(buf, r, &Ln::new().s(title.clone(), fgb(T::ACCENT)), "esc close", true);
            let visible = inner.height as usize;
            *scroll = (*scroll).min(body.len().saturating_sub(visible));
            for (k, ln) in body.iter().skip(*scroll).take(visible).enumerate() {
                draw_ln(buf, inner.x, inner.y + k as u16, inner.width, ln);
            }
        }
        Modal::Palette(p) => {
            let w = 84.min(area.width.saturating_sub(4));
            let max_rows = (area.height as usize).saturating_sub(10).clamp(3, 12);
            let n = p.rows.len().clamp(1, max_rows);
            let h = n as u16 + 5;
            let r = Rect::new((area.width - w) / 2, 3.min(area.height.saturating_sub(h)), w, h);
            mouse::add(r, Hit::Pane(List::Palette));
            let inner = panel(buf, r, &Ln::new(), "", true);
            let mut ln = Ln::new().s("❯ ", fgb(T::ACCENT));
            if p.input.is_empty() {
                ln.push(" ", fg_bg(T::BG, T::ACCENT));
                ln.push("ticker, function or name…", fg(T::DIM));
            } else {
                ln.push(&p.input, fg(T::TEXT));
                ln.push(" ", fg_bg(T::BG, T::ACCENT));
            }
            draw_ln(buf, inner.x, inner.y, inner.width, &ln);
            put(buf, inner.x, inner.y + 1, &"─".repeat(inner.width as usize), inner.width, fg(T::BORDER));
            if p.rows.is_empty() {
                put(buf, inner.x, inner.y + 2, "  no matches", inner.width, fg(T::DIM));
            }
            let start = (p.cursor + 1).saturating_sub(n);
            for (k, i) in (start..p.rows.len().min(start + n)).enumerate() {
                let (c, d, ch, dh) = &p.rows[i];
                let sel = i == p.cursor;
                let y = inner.y + 2 + k as u16;
                mouse::add(Rect::new(inner.x, y, inner.width, 1), Hit::Row(List::Palette, i));
                if sel {
                    fill(buf, Rect::new(inner.x, y, inner.width, 1), T::SELECT_BG);
                }
                let mut ln = Ln::new().s(if sel { " ▍" } else { "  " }, fg(T::ACCENT));
                for (j, x) in c.chars().enumerate() {
                    ln.push(x.to_string(), fgb(if ch.contains(&j) { T::ACCENT } else { T::TEXT }));
                }
                let dd = fit(d, (inner.width as usize).saturating_sub(ln.width() + 4));
                ln.push(" ".repeat((inner.width as usize).saturating_sub(ln.width() + wlen(&dd) + 1).max(2)), Style::new());
                for (j, x) in dd.chars().enumerate() {
                    ln.push(x.to_string(), fg(if dh.contains(&j) { T::ACCENT } else { T::DIM }));
                }
                draw_ln(buf, inner.x, y, inner.width, &ln);
            }
            let mut foot = Ln::new();
            for (k, v) in [("↑↓", "choose"), ("⏎", "run"), ("esc", "close")] {
                foot.push(format!(" {k}"), fgb(T::TEXT));
                foot.push(format!(" {v}  "), fg(T::DIM));
            }
            draw_ln(buf, inner.x, inner.bottom() - 1, inner.width, &foot);
        }
    }
}

pub fn help_body() -> Vec<Ln> {
    let mut t = vec![Ln::new().s(" Every panel follows one loaded security, shown left of the command bar.", fg(T::DIM))];
    let head = |t: &mut Vec<Ln>, s: &str| {
        t.push(Ln::new());
        t.push(Ln::new().s(format!(" {s}"), fgb(T::ACCENT)));
    };
    let row = |t: &mut Vec<Ln>, k: &str, v: &str| t.push(Ln::new().s(format!("   {k:<14}"), fgb(T::TEXT)).s(v, fg(T::MUTED)));
    head(&mut t, "Anywhere");
    row(&mut t, "a–z", "start typing a command (j/k move instead when on a list)");
    row(&mut t, "/", "focus the command bar, even for J… or K… tickers");
    row(&mut t, "1 2 3 4 5", "chart range 1D 5D 1M 6M 1Y");
    row(&mut t, "tab ⇧tab", "next / previous panel");
    row(&mut t, "[  ]", "previous / next view (narrow layouts)");
    row(&mut t, "ctrl+p", "fuzzy search every ticker and function");
    row(&mut t, "F1", "this help");
    row(&mut t, "?", "explain the labels on screen: ← → next, esc closes");
    row(&mut t, "hover label", "the same with the mouse");
    row(&mut t, "esc", "clear command, back to the watchlist");
    row(&mut t, "ctrl+q", "quit");
    row(&mut t, "mouse", "click picks, again ⏎ · wheel scrolls · shift+drag selects");
    head(&mut t, "Lists (watchlist, portfolio, news)");
    row(&mut t, "↑ ↓  j k", "move; the selection loads everywhere");
    row(&mut t, "↑ at top", "jump up to the market indices strip");
    row(&mut t, "⏎", "chart it (news: read the story)");
    head(&mut t, "Market strip");
    row(&mut t, "← →  h l", "select an index, FX, commodity or crypto");
    row(&mut t, "↓  ⏎", "back down to the watchlist");
    head(&mut t, "OMON card");
    row(&mut t, "? or hover", "each field worked out for the selected strike's call and put");
    head(&mut t, "PNL");
    row(&mut t, "← →  h l", "day (click a bar or date)");
    row(&mut t, "↑ ↓  j k", "leg in the card (click a row)");
    row(&mut t, "PNL ADD …", "NVDA 20NOV26 215C +2 · NVDA +100 (shares) · same leg adds up");
    row(&mut t, "PNL RM n", "remove leg n (the number in the card), or PNL RM NVDA 20NOV26 215C");
    head(&mut t, "Command bar");
    row(&mut t, "⏎", "run;  tab completes;  ↑ ↓ pick a suggestion");
    head(&mut t, "Commands  [TICKER [Market key]] FUNC [RANGE]");
    for (k, v) in FUNCS {
        row(&mut t, k, v);
    }
    t.push(Ln::new());
    t.push(Ln::new().s("   e.g.  ", fg(T::DIM)).s("NVDA US Equity GP 6M    SPX Index N    TOP    WEI", fg(T::TEXT)));
    t
}

pub fn wei_body(app: &App) -> Vec<Ln> {
    let mut t = vec![Ln::new().s(format!(" {:<8}{:<18}{:>12}{:>9}", "CODE", "NAME", "LAST", "CHG"), fg(T::DIM))];
    for &i in &app.idx {
        let s = &app.all[i];
        t.push(
            Ln::new()
                .s(format!(" {:<8}", s.ticker), fgb(T::ACCENT))
                .s(format!("{:<18}", fit(&s.name, 17)), fg(T::TEXT))
                .s(format!("{:>12}", s.px()), fg(T::TEXT))
                .s(format!("{:>9}", s.chg()), mv(s.chg_pct)),
        );
    }
    t.push(Ln::new());
    t.push(Ln::new().s(" type the code (e.g. SPX) to chart it", fg(T::DIM)));
    t
}

pub fn story_body(it: &NewsItem, ticker: &str, demo_mode: bool) -> Vec<Ln> {
    let mut t = vec![];
    for l in wrap(&it.head, 60, 4) {
        t.push(Ln::new().s(format!(" {l}"), fgb(T::TEXT)));
    }
    t.push(Ln::new());
    t.push(Ln::new().s(format!(" {} · {} ago · {}", it.src, fmt_age(it.age_min), ticker), fg(T::DIM)));
    t.push(Ln::new());
    t.push(Ln::new().s(
        if demo_mode {
            " (Story text would load here. This is a look-and-feel mock with no data feed.)"
        } else {
            " (Full story text isn't fetched: headlines only.)"
        },
        fg(T::MUTED),
    ));
    t
}

/// The ECO calendar as modal lines (rendered once into a scratch buffer).
/// The ECO modal: every event of the week from now (and today's last few), as static lines.
pub fn eco_body(app: &App, w: u16) -> Vec<Ln> {
    let n = crate::eco::shown(&app.eco_rows, 0).len().max(1);
    let h = n as u16 + 1;
    let r = Rect::new(0, 0, w.saturating_sub(4), h);
    let mut b = Buffer::empty(r);
    draw_eco(&mut b, r, &app.eco_rows, 0, &app.eco_status);
    (0..h)
        .map(|y| {
            let mut ln = Ln::new();
            for x in 0..r.width {
                let c = &b[(x, y)];
                ln.push(c.symbol().to_string(), Style::new().fg(c.fg).add_modifier(c.modifier));
            }
            ln
        })
        .collect()
}

