//! Keys on the market screens (desk/eqs.py, most.py bindings). Tab, esc and typing a command are
//! the research screen's (research_key); this handles the rest.
use crate::app::App;
use crate::research::Func;
use crate::ui_mkt::{self as U, FILTER_N};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    /// Move the EQS / MOST cursor by d rows (a mouse click on a row).
    pub fn mkt_step(&mut self, d: i32) {
        let n = match (self.research.as_ref(), self.research.as_ref().and_then(|r| U::uni(self, r))) {
            (Some(r), Some(u)) if r.func == Func::Eqs => U::eqs_rows(&u.rows, &r.eqs).len(),
            (Some(r), Some(u)) => U::most_lists(&u.rows, r.most.asx)[r.most.pane].len(),
            _ => return,
        };
        let r = self.research.as_mut().unwrap();
        let c = if r.func == Func::Eqs { &mut r.eqs.cursor } else { &mut r.most.cursor };
        *c = (*c as i64 + d as i64).clamp(0, n.saturating_sub(1) as i64) as usize;
    }

    /// True when the key was handled.
    pub fn mkt_key(&mut self, k: KeyEvent) -> bool {
        if k.modifiers.contains(KeyModifiers::CONTROL) {
            return false;
        }
        let Some(r) = self.research.as_ref() else { return false };
        let func = r.func;
        let rows: Vec<String> = match U::uni(self, r) {
            Some(u) if func == Func::Eqs => U::eqs_rows(&u.rows, &r.eqs).iter().map(|x| x.sym.clone()).collect(),
            Some(u) if func == Func::Most => U::most_lists(&u.rows, r.most.asx)[r.most.pane].iter().map(|x| x.sym.clone()).collect(),
            _ => vec![],
        };
        let last = rows.len().saturating_sub(1);
        let r = self.research.as_mut().unwrap();
        let load = |app: &mut App, i: usize| {
            if let Some(sym) = rows.get(i) {
                app.research = None;
                app.focus_list();
                app.run_command(sym, false);
            }
        };
        match func {
            Func::Eqs => {
                let s = &mut r.eqs;
                let mv = |s: &mut U::EqsState, d: i64| s.cursor = (s.cursor as i64 + d).clamp(0, last as i64) as usize;
                match k.code {
                    KeyCode::Up | KeyCode::Char('k') => mv(s, -1),
                    KeyCode::Down | KeyCode::Char('j') => mv(s, 1),
                    KeyCode::PageUp => mv(s, -15),
                    KeyCode::PageDown => mv(s, 15),
                    KeyCode::Home => s.cursor = 0,
                    KeyCode::Left => s.sort(-1),
                    KeyCode::Right => s.sort(1),
                    KeyCode::Char('-') => {
                        s.desc = !s.desc;
                        s.cursor = 0;
                    }
                    KeyCode::Char(c @ '1'..='5') => {
                        let i = c as usize - '1' as usize;
                        s.f[i] = (s.f[i] + 1) % FILTER_N[i];
                        s.cursor = 0;
                    }
                    KeyCode::Char('0') => {
                        s.f = [0; 5];
                        s.cursor = 0;
                    }
                    KeyCode::Enter => {
                        let i = s.cursor.min(last);
                        load(self, i);
                    }
                    _ => return false,
                }
            }
            Func::Most => {
                let s = &mut r.most;
                match k.code {
                    KeyCode::Up | KeyCode::Char('k') => s.cursor = s.cursor.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => s.cursor = (s.cursor + 1).min(last),
                    KeyCode::Left | KeyCode::Char('h') => s.pane = (s.pane + 2) % 3,
                    KeyCode::Right | KeyCode::Char('l') => s.pane = (s.pane + 1) % 3,
                    KeyCode::Char('[') | KeyCode::Char(']') => {
                        s.asx = !s.asx;
                        s.cursor = 0;
                    }
                    KeyCode::Enter => {
                        let i = s.cursor.min(last);
                        load(self, i);
                    }
                    _ => return false,
                }
                if matches!(k.code, KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l'))
                    && let Some(u) = U::uni(self, self.research.as_ref().unwrap())
                {
                    // keep the row inside the newly focused list
                    let r = self.research.as_ref().unwrap();
                    let n = U::most_lists(&u.rows, r.most.asx)[r.most.pane].len();
                    let r = self.research.as_mut().unwrap();
                    r.most.cursor = r.most.cursor.min(n.saturating_sub(1));
                }
            }
            _ => return false,
        }
        true
    }
}
