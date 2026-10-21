//! Mouse: a shortcut onto the keyboard grammar, never a second one. Drawing records what sits where
//! (hit rects from the last frame, so any size and any resize just work); a click or wheel looks the
//! point up and does what the matching key does. No on-screen chrome. Kitty: shift+drag selects text.
use crate::app::{App, Focus};
use crate::research::Func;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::cell::RefCell;

/// Panels and lists that a wheel can move.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum List {
    Strip,
    Watch,
    WStrip,
    Port,
    News,
    Comp,
    Palette,
    Modal,
    Chart,
    /// a full-screen view (research, ALRT, an LP tile): wheel = ↑↓ on whatever it shows
    Screen,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    /// a dashboard list row (absolute index): click selects, click on the selected row = ⏎
    Row(List, usize),
    /// a row in a screen's list, relative to its cursor: click moves there, on the cursor (0) = ⏎
    Step(i32),
    /// an expiry date, relative to the selected one
    Exp(i32),
    /// wheel target; a click focuses it
    Pane(List),
    /// a chip or footer hint: click = this key
    Key(KeyEvent),
    View(crate::app::View),
    /// an LP tile: clicks and wheels inside it go to that tile
    Tile(usize),
    /// a label on any screen with a glossary entry: hovering opens its explanation
    Explain(&'static str),
    /// an OMON card label (call and put worked out): hovering opens its explanation
    Card(&'static str),
}

thread_local! {
    static HITS: RefCell<Vec<(Rect, Hit)>> = const { RefCell::new(Vec::new()) };
}

pub fn clear() {
    HITS.with(|h| h.borrow_mut().clear());
}

pub fn add(r: Rect, hit: Hit) {
    if r.width > 0 && r.height > 0 {
        HITS.with(|h| h.borrow_mut().push((r, hit)));
    }
}

pub fn key(c: char) -> Hit {
    Hit::Key(KeyEvent::from(KeyCode::Char(c)))
}

/// Footer hint label -> its key, when it is one press.
pub fn hint_key(k: &str) -> Option<KeyEvent> {
    let code = match k {
        "esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "⏎" => KeyCode::Enter,
        "del" => KeyCode::Delete,
        "F1" => KeyCode::F(1),
        "^P" => return Some(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::CONTROL)),
        _ if k.chars().count() == 1 => KeyCode::Char(k.chars().next()?),
        _ => return None,
    };
    Some(KeyEvent::from(code))
}

/// The topmost hit under (x, y) (drawn last wins), and the LP tile it is in.
pub fn at(x: u16, y: u16) -> (Option<Hit>, Option<usize>) {
    HITS.with(|h| {
        let h = h.borrow();
        let mut under = h.iter().rev().filter(|(r, _)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom());
        // explanation targets are for hovering only: a click goes to what is under them
        let top = under.clone().map(|(_, h)| *h).find(|h| !matches!(h, Hit::Tile(_) | Hit::Explain(_) | Hit::Card(_)));
        let tile = under.find_map(|(_, h)| if let Hit::Tile(k) = h { Some(*k) } else { None });
        (top, tile)
    })
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::from(code)
}

impl App {
    /// True when something changed (redraw).
    pub fn on_mouse(&mut self, m: MouseEvent) -> bool {
        if m.kind == MouseEventKind::Moved {
            return self.hover(m.column, m.row);
        }
        let wheel = match m.kind {
            MouseEventKind::ScrollUp => -1,
            MouseEventKind::ScrollDown => 1,
            MouseEventKind::Down(MouseButton::Left) => 0,
            _ => return false,
        };
        let (Some(hit), tile) = at(m.column, m.row) else { return false };
        if !matches!(hit, Hit::Key(k) if k.code == KeyCode::Enter) && self.status_go.take().is_some() {
            self.status_msg = None; // pointing elsewhere withdraws the flash's offer
        }
        if let (Some(k), Some(lp)) = (tile, self.lp.as_mut()) {
            lp.active = k;
        }
        // pointing anywhere but the command line and its suggestions abandons what was typed
        let cmd_hit = matches!(hit, Hit::Row(List::Comp, _) | Hit::Pane(List::Comp))
            || matches!(hit, Hit::Key(k) if !matches!(k.code, KeyCode::Char(_)));
        if self.focus == Focus::Cmd && self.modal.is_none() && !cmd_hit {
            self.cmd.clear();
            self.completions.clear();
            self.focus_list();
        }
        if wheel != 0 {
            let list = match hit {
                Hit::Pane(l) | Hit::Row(l, _) => l,
                Hit::Step(_) | Hit::Exp(_) => List::Screen,
                _ => return false,
            };
            return self.wheel(list, wheel);
        }
        match hit {
            Hit::Key(k) => self.on_key(k),
            Hit::View(v) => self.set_view(v),
            Hit::Pane(l) => self.focus_pane(l),
            Hit::Row(l, i) => self.click_row(l, i),
            Hit::Step(0) => self.on_key(press(KeyCode::Enter)),
            Hit::Step(d) => match tile {
                Some(k) => {
                    self.with_panel(k, |a| a.step(d));
                }
                None => self.step(d),
            },
            Hit::Exp(d) => match tile {
                Some(k) => {
                    self.with_panel(k, |a| a.set_expiry(d));
                }
                None => self.set_expiry(d),
            },
            Hit::Tile(_) | Hit::Explain(_) | Hit::Card(_) => {}
        }
        true
    }

    /// The pointer moved: open or close an explanation box. Redraws only when that changes, or once
    /// to read the labels off the screen when the last read is of an older frame.
    fn hover(&mut self, x: u16, y: u16) -> bool {
        self.pointer = Some((x, y));
        let card = HITS.with(|h| {
            h.borrow()
                .iter()
                .rev()
                .filter(|(r, _)| r.contains((x, y).into()))
                .find(|(_, h)| matches!(h, Hit::Card(_)))
                .map(|(r, h)| (*h, *r))
        });
        let now = match card {
            Some(c) => Some(c),
            None if crate::explain::fresh() => crate::explain::label_at(x, y).map(|(k, r)| (Hit::Explain(k), r)),
            None => {
                self.pointer_dirty = true;
                return true;
            }
        };
        if now == self.explain_hover {
            return false;
        }
        self.explain_hover = now;
        true
    }

    /// After a frame is drawn and scanned: the label under the pointer (a card hover stays as it is).
    pub fn resolve_hover(&mut self) {
        if matches!(self.explain_hover, Some((Hit::Card(_), _))) {
            return;
        }
        self.explain_hover = self.pointer.and_then(|(x, y)| crate::explain::label_at(x, y)).map(|(k, r)| (Hit::Explain(k), r));
    }

    fn focus_pane(&mut self, l: List) {
        match l {
            List::Watch => self.focus = Focus::Watch,
            List::WStrip => self.focus = Focus::WStrip,
            List::Port => self.focus = Focus::Port,
            List::News => self.focus = Focus::News,
            List::Comp => self.focus = Focus::Cmd,
            _ => {}
        }
    }

    fn wheel(&mut self, l: List, d: i32) -> bool {
        let (up, down) = match l {
            List::Strip => (KeyCode::Left, KeyCode::Right),
            List::Chart => {
                // wheel on the chart zooms the range: up = shorter, down = longer
                let i = crate::model::Tf::ALL.iter().position(|t| *t == self.tf).unwrap_or(0) as i32;
                let j = (i + d).clamp(0, crate::model::Tf::ALL.len() as i32 - 1) as usize;
                if j as i32 != i {
                    self.set_tf(crate::model::Tf::ALL[j]);
                }
                return true;
            }
            _ => (KeyCode::Up, KeyCode::Down),
        };
        if l == List::Strip {
            self.focus = Focus::Strip;
        }
        self.focus_pane(l);
        if l == List::Watch && d < 0 && self.wl.cursor == 0 {
            return true; // ↑ at the top would leave for the strip; the wheel stays put
        }
        self.on_key(press(if d < 0 { up } else { down }));
        true
    }

    fn click_row(&mut self, l: List, i: usize) {
        let again = match l {
            List::Watch => self.focus == Focus::Watch && self.wl.cursor == i,
            List::Strip => self.focus == Focus::Strip && self.idx.get(i) == Some(&self.sel),
            List::Port => self.focus == Focus::Port && self.pl.cursor == i,
            List::News => self.focus == Focus::News && self.nl.cursor == i,
            List::Comp => self.comp_cursor == i,
            List::Palette => matches!(&self.modal, Some(crate::app::Modal::Palette(p)) if p.cursor == i),
            _ => false,
        };
        if again {
            return self.on_key(press(KeyCode::Enter));
        }
        match l {
            List::Watch if i < self.watch.len() => {
                self.focus = Focus::Watch;
                self.wl.cursor = i;
                self.load_security(self.watch[i]);
            }
            List::WStrip if i < self.watch.len() => {
                self.focus = Focus::WStrip;
                self.load_security(self.watch[i]);
            }
            List::Strip if i < self.idx.len() => {
                self.focus = Focus::Strip;
                self.strip_cursor = i;
                self.load_security(self.idx[i]);
            }
            List::Port if i < self.portfolio.len() => {
                self.focus = Focus::Port;
                self.pl.cursor = i;
                if let Some(s) = self.find(&self.portfolio[i].ticker.clone()) {
                    self.load_security(s);
                }
            }
            List::News if i < self.news.len() => {
                self.focus = Focus::News;
                self.nl.cursor = i;
            }
            List::Comp => self.comp_cursor = i.min(self.completions.len().saturating_sub(1)),
            List::Palette => {
                if let Some(crate::app::Modal::Palette(p)) = &mut self.modal {
                    p.cursor = i.min(p.rows.len().saturating_sub(1));
                }
            }
            _ => {}
        }
    }

    /// Move the open screen's cursor by d rows in one go (ALRT or the research list under it).
    fn step(&mut self, d: i32) {
        let mv = |v: usize, n: usize| (v as i64 + d as i64).clamp(0, n.saturating_sub(1) as i64) as usize;
        if let Some(v) = self.alrt.as_mut() {
            v.sel = mv(v.sel, self.alerts.len());
            return self.alrt_want();
        }
        let today = self.opt_today();
        let Some(func) = self.research.as_ref().map(|r| r.func) else { return };
        match func {
            Func::Pnl => {
                let n = crate::ui_pnl::counts(self).1;
                let r = self.research.as_mut().unwrap();
                r.pnl_leg = mv(r.pnl_leg, n);
            }
            Func::Omon => self.move_strike(d),
            Func::Eqs | Func::Most => self.mkt_step(d),
            Func::Etf => self.etf_move(d as i64),
            Func::Em => {
                let n = crate::ui_rv::em_calendar(self).len();
                let r = self.research.as_mut().unwrap();
                r.em_cal = mv(r.em_cal, n);
            }
            _ => {
                let r = self.research.as_mut().unwrap();
                match func {
                    Func::Ovdv => r.ovdv_row = mv(r.ovdv_row, crate::ui_rv::ovdv_picks(r, today).len()),
                    Func::Cone => crate::ui_rv::cone_move(r, today, d as i64),
                    Func::Adr => r.adr_cur = mv(r.adr_cur, crate::rvdata::ADR_PAIRS.len()),
                    Func::Fvd => r.fvd_cur = mv(r.fvd_cur, crate::rvdata::FVD_ROWS.len()),
                    Func::Fa => r.fa_sel = (r.fa_sel as i64 + d as i64).max(0) as usize, // clamped when drawn
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::{Terminal, backend::TestBackend};

    fn frame(app: &mut App, w: u16, h: u16) -> Vec<String> {
        app.resize(w, h);
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| crate::ui::draw(f, app)).unwrap();
        let b = t.backend().buffer();
        (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol().to_string()).collect()).collect()
    }
    /// (col, row) of the first cell of `text` on screen, top to bottom.
    fn find(lines: &[String], text: &str) -> (u16, u16) {
        for (y, l) in lines.iter().enumerate() {
            if let Some(i) = l.find(text) {
                return (l[..i].chars().count() as u16, y as u16);
            }
        }
        panic!("{text:?} not on screen:\n{}", lines.join("\n"));
    }
    fn ev(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) {
        app.on_mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE });
    }
    const CLICK: MouseEventKind = MouseEventKind::Down(MouseButton::Left);

    #[test]
    fn watchlist_click_wheel_at_every_size() {
        let mut app = App::new_demo(200, 50);
        for (w, h) in [(200, 50), (120, 35), (200, 50)] {
            let s = frame(&mut app, w, h);
            ev(&mut app, CLICK, find(&s, "META  "));
            assert_eq!(app.sec().ticker, "META", "{w}x{h}");
            assert_eq!(app.focus, Focus::Watch);
            let s = frame(&mut app, w, h);
            ev(&mut app, MouseEventKind::ScrollDown, find(&s, "META  "));
            assert_eq!(app.sec().ticker, "TSLA", "{w}x{h}");
            let s = frame(&mut app, w, h);
            ev(&mut app, CLICK, find(&s, " 6M "));
            assert_eq!(app.tf, crate::model::Tf::ALL[3]);
            ev(&mut app, CLICK, find(&s, " 1D "));
        }
        // narrow: the one-line watch strip
        let s = frame(&mut app, 90, 28);
        ev(&mut app, CLICK, find(&s, " AVGO "));
        assert_eq!(app.sec().ticker, "AVGO");
        assert_eq!(app.focus, Focus::WStrip);
    }

    #[test]
    fn cone_keys_clicks_and_every_size() {
        let mut app = App::new_demo(200, 50);
        app.run_command("NVDA CONE", false);
        let today = app.opt_today();
        let sel = |app: &App| crate::ui_rv::cone_sel(app.research.as_ref().unwrap(), today);
        let s = frame(&mut app, 200, 50);
        for lab in ["RV med", "IV pct", "min–max", "window"] {
            find(&s, lab);
        }
        let n = crate::ui_rv::cone_rows(&app, app.research.as_ref().unwrap()).len();
        assert!(n >= 5, "{n} expiries");
        let a = sel(&app);
        app.on_key(KeyEvent::from(KeyCode::Right));
        assert_eq!(sel(&app), (a + 1).min(n - 1));
        app.on_key(KeyEvent::from(KeyCode::Char('h')));
        assert_eq!(sel(&app), a);
        for _ in 0..30 {
            app.on_key(KeyEvent::from(KeyCode::Char('l')));
        }
        assert_eq!(sel(&app), n - 1, "clamped at the last expiry");
        // click the first expiry's date label, then wheel forward one
        let s = frame(&mut app, 200, 50);
        let first = crate::ui_rv::short_date(crate::ui_rv::cone_rows(&app, app.research.as_ref().unwrap())[0].d);
        let (x, y) = find(&s[s.len() - 12..], &first);
        ev(&mut app, CLICK, (x, y + s.len() as u16 - 12));
        assert_eq!(sel(&app), 0);
        let s = frame(&mut app, 200, 50);
        ev(&mut app, MouseEventKind::ScrollDown, find(&s, "RV med"));
        assert_eq!(sel(&app), 1);
        for (w, h) in [(120, 35), (80, 24), (60, 18), (40, 12), (24, 8)] {
            let s = frame(&mut app, w, h);
            if (w, h) == (80, 24) {
                find(&s, "IV pct"); // the narrow card keeps the ranked numbers
            }
        }
        // the legend lists only marks on screen: demo has no clipped marker, so no "clipped"
        let s = frame(&mut app, 200, 50);
        let legend = s.iter().find(|l| l.contains("min–max")).expect("legend");
        let chart = s.iter().filter(|l| !l.contains("min–max")).cloned().collect::<Vec<_>>().join("\n");
        for (glyphs, word) in [(&["▲", "▼"][..], "clipped"), (&["◆"], "IVᴱ"), (&["●"], "IV "), (&["×"], "RV now")] {
            let drawn = glyphs.iter().any(|g| chart.contains(g));
            assert_eq!(drawn, legend.contains(word), "{glyphs:?} drawn vs legend '{word}':\n{legend}");
        }
        app.run_command("LP ADD NVDA CONE", false);
        frame(&mut app, 160, 45);
        frame(&mut app, 80, 24);
    }

    #[test]
    fn screen_rows_tiles_and_typing() {
        let mut app = App::new_demo(160, 45);
        app.run_command("ADR", false);
        let s = frame(&mut app, 160, 45);
        ev(&mut app, CLICK, find(&s, "  JD "));
        assert_eq!(app.research.as_ref().unwrap().adr_cur, 2);
        let s = frame(&mut app, 160, 45);
        ev(&mut app, CLICK, find(&s, "  TSM "));
        assert_eq!(app.research.as_ref().unwrap().adr_cur, 0);
        // typing, then a click elsewhere drops the half-typed command
        app.on_key(KeyEvent::from(KeyCode::Char('x')));
        assert_eq!(app.focus, Focus::Cmd);
        let s = frame(&mut app, 160, 45);
        ev(&mut app, CLICK, find(&s, "  BABA "));
        assert!(app.cmd.is_empty() && app.focus != Focus::Cmd);
        assert_eq!(app.research.as_ref().unwrap().adr_cur, 1);
        // LP: a click inside a tile focuses that tile
        app.run_command("LP", false);
        let n = app.lp.as_ref().unwrap().panels.len();
        assert!(n >= 2, "default layout has tiles");
        frame(&mut app, 160, 45);
        let r = app.lp.as_ref().unwrap().rects[n - 1];
        ev(&mut app, CLICK, (2 + r.0 as u16 + 3, 2 + r.1 as u16 + 3));
        assert_eq!(app.lp.as_ref().unwrap().active, n - 1);
    }
}
