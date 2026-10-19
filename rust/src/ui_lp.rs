//! LP drawing: a title line, up to four tiles (head + the view's body), the command line, hints and
//! status. Tile bodies are the full-screen views' own drawing code, given a smaller rectangle.
use crate::app::{App, Focus};
use crate::lp as LY;
use crate::research::Func;
use crate::theme::{self as T, fg, fg_bg};
use crate::ui::{self, Ln, draw_ln};
use crate::ui_opt::{self, st};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Draws the Launchpad; returns the command line's rectangle (for completions).
pub fn draw(buf: &mut Buffer, area: Rect, app: &mut App) -> Rect {
    let (w, h) = (area.width, area.height);
    title(buf, Rect::new(1, 1, w.saturating_sub(2), 1), app);
    let grid = Rect::new(1, 2, w.saturating_sub(2), h.saturating_sub(5));
    let n = app.lp.as_ref().map_or(0, |l| l.panels.len());
    let rects = LY::grid_rects(n, grid.width as i32, grid.height as i32);
    let mut clamps = vec![];
    {
        let lp = app.lp.as_ref().unwrap();
        for (k, (p, &(x, y, rw, rh))) in lp.panels.iter().zip(&rects).enumerate() {
            let r = Rect::new(grid.x + x as u16, grid.y + y as u16, rw as u16, rh as u16);
            crate::mouse::add(r, crate::mouse::Hit::Tile(k));
            let active = k == lp.active && app.focus != Focus::Cmd;
            let inner = ui::panel(buf, r, &Ln::new(), "", active || (k == lp.active));
            if inner.height < 2 || inner.width < 10 {
                continue;
            }
            head(buf, Rect::new(inner.x, inner.y, inner.width, 1), app, p, k == lp.active);
            let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
            match &p.view {
                None => {
                    draw_ln(buf, body.x, body.y, body.width, &Ln::new().s(format!("  {}", p.msg), fg(T::DIM)));
                }
                Some(v) => match v.func {
                    _ if ui_opt::dead_body(buf, body, app, v) => {}
                    Func::Omon => ui_opt::draw_omon(buf, body, app, v),
                    Func::Skew => ui_opt::draw_skew(buf, body, app, v),
                    f if f.is_rv() => crate::ui_rv::draw(buf, body, app, v),
                    _ => clamps.push((k, ui_opt::draw_data(buf, body, app, v))),
                },
            }
        }
    }
    if let Some(lp) = app.lp.as_mut() {
        lp.rects = rects;
        for (k, (top, sel)) in clamps {
            if let Some(v) = lp.panels.get_mut(k).and_then(|p| p.view.as_mut()) {
                v.top = top;
                if let Some(s) = sel {
                    v.fa_sel = s;
                }
            }
        }
    }
    let cmd = Rect::new(1, h - 3, w.saturating_sub(2), 1);
    cmdline(buf, cmd, app);
    ui::draw_hints(buf, Rect::new(1, h - 2, w.saturating_sub(2), 1), app);
    ui_opt::draw_status(buf, Rect::new(1, h - 1, w.saturating_sub(2), 1), app);
    cmd
}

fn title(buf: &mut Buffer, rr: Rect, app: &App) {
    let lp = app.lp.as_ref().unwrap();
    let mut t = Ln::new()
        .s(" LP ", st(Some(T::BG), Some(T::ACCENT), true))
        .s(format!("  {}  ", lp.name), st(Some(T::ACCENT), None, true))
        .s(lp.panels.iter().map(|p| p.spec.as_str()).collect::<Vec<_>>().join(" · "), fg(T::MUTED));
    if app.demo {
        t.push("   SIMULATED", fg(T::DIM));
    }
    draw_ln(buf, rr.x, rr.y, rr.width, &t);
}

fn head(buf: &mut Buffer, rr: Rect, app: &App, p: &crate::app_lp::Panel, active: bool) {
    let w = rr.width as usize;
    let mut ln = Ln::new().s(
        format!(" {} ", p.func),
        if active { st(Some(T::BG), Some(T::ACCENT), true) } else { st(Some(T::TEXT), Some(T::RAISED), true) },
    );
    if !LY::market_wide(&p.func)
        && let Some(i) = p.sec
    {
        ln.push(format!(" {} ", app.all[i].ticker), st(Some(if active { T::ACCENT } else { T::TEXT }), None, true));
    }
    if let Some(v) = &p.view {
        let c = ui_opt::chips(app, v, w.saturating_sub(ln.width() + 2));
        let gap = w.saturating_sub(ln.width() + c.width()).max(1);
        ln.push(" ".repeat(gap), Style::new());
        ln.append(c);
    }
    draw_ln(buf, rr.x, rr.y, rr.width, &ln);
}

fn cmdline(buf: &mut Buffer, rr: Rect, app: &App) {
    let focused = app.focus == Focus::Cmd;
    let mut ln = Ln::new().s(" LP ", st(Some(T::BG), Some(T::ACCENT), true)).s(" ❯ ", fg(T::ACCENT));
    if !app.cmd.is_empty() || focused {
        ln.push(app.cmd.clone(), fg(T::TEXT));
    }
    if focused {
        ln.push(" ", fg_bg(T::BG, T::ACCENT));
    }
    if app.cmd.is_empty() {
        ln.push("command:  AMD · SKEW · NVDA HIVG · LP SAVE name · LP ADD SPY OMON · LP CLOSE", fg(T::DIM));
    }
    crate::mouse::add(rr, crate::mouse::Hit::Pane(crate::mouse::List::Comp));
    draw_ln(buf, rr.x, rr.y, rr.width, &ln);
}

/// Footer hints: panel moves, the focused view's own keys, then retarget/save/back.
pub fn hints(app: &App) -> Vec<(&'static str, &'static str)> {
    let mut h = vec![("ctrl+←→↑↓", "panel")];
    if let Some(lp) = &app.lp
        && let Some(v) = lp.panels.get(lp.active).and_then(|p| p.view.as_ref())
    {
        h.extend(ui_opt::hints(v.func).into_iter().filter(|x| x.1 != "command" && x.1 != "back"));
    }
    h.extend([("a-z", "retarget"), ("LP SAVE", "name"), ("esc", "back")]);
    h
}
