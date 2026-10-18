//! LP, the Launchpad: up to four research views tiled on one screen, each for any ticker. ctrl+arrows
//! move between them, typing retargets the focused one, layouts save by name into config.toml.
//!
//! Each tile holds an ordinary research view (the same `Research` the full-screen OMON/SKEW/HIVG/...
//! use). To run a view's code, the tile's view is swapped into `App.research` for the call
//! (`with_panel`, `each_view`), so keys, loading and refreshes are the full-screen code paths.
use crate::app::{App, FUNCS, Focus};
use crate::lp::{self as LY, Dir, LpCmd};
use crate::research::{Func, Research};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::BTreeMap;

pub struct Panel {
    pub spec: String,
    pub func: String,
    pub sec: Option<usize>,
    pub view: Option<Research>,
    /// Shown instead of a view: unknown symbol, function not in this build.
    pub msg: String,
}

pub struct Launchpad {
    pub name: String,
    pub panels: Vec<Panel>,
    pub active: usize,
    /// Tile rectangles as last drawn (for ctrl+arrow moves).
    pub rects: Vec<LY::R>,
}

pub fn known_func(t: &str) -> bool {
    FUNCS.iter().any(|(k, _)| *k == t) || Func::parse(t).is_some() || LY::market_wide(t) || t == "LP"
}

impl App {
    /// Run f on every research view: the full-screen one and each Launchpad tile's (swapped in).
    pub fn each_view(&mut self, mut f: impl FnMut(&mut App)) {
        if self.research.is_some() {
            f(self);
        }
        let n = self.lp.as_ref().map_or(0, |l| l.panels.len());
        for k in 0..n {
            self.with_panel(k, &mut f);
        }
    }

    /// Run f with tile k's view swapped into self.research. None when the tile has no view.
    pub fn with_panel<T>(&mut self, k: usize, f: impl FnOnce(&mut App) -> T) -> Option<T> {
        let view = self.lp.as_mut()?.panels.get_mut(k)?.view.take()?;
        let saved = std::mem::replace(&mut self.research, Some(view));
        let out = f(self);
        let view = std::mem::replace(&mut self.research, saved);
        if let Some(p) = self.lp.as_mut().and_then(|l| l.panels.get_mut(k)) {
            p.view = view;
        }
        Some(out)
    }

    fn lp_security(&mut self, ticker: &str) -> Option<usize> {
        match self.find(ticker) {
            Some(i) if self.all[i].kind != crate::model::Kind::Expr => Some(i),
            _ if self.looks_like_symbol(ticker) => Some(self.ensure_security(ticker)),
            _ => None,
        }
    }

    /// A tile for a spec like "NVDA OMON", "WIRP" or "SPY ETF".
    fn lp_panel(&mut self, spec: &str) -> Panel {
        let (ticker, func) = LY::parse_panel(spec, &known_func);
        let mut p = Panel { spec: spec.to_uppercase(), func: func.clone(), sec: Some(self.sel), view: None, msg: String::new() };
        if let Some(t) = ticker {
            match self.lp_security(&t) {
                Some(i) => p.sec = Some(i),
                None if LY::market_wide(&func) => {}
                None => {
                    p.sec = None;
                    p.msg = format!("{t} · {}", if self.demo { "demo: no data" } else { "unknown symbol" });
                    return p;
                }
            }
        }
        let sec = p.sec.unwrap_or(self.sel);
        self.lp_fill(&mut p, sec, &func);
        p
    }

    /// Point a tile at (security, function): a research view when this build has one.
    fn lp_fill(&mut self, p: &mut Panel, sec: usize, func: &str) {
        p.func = func.to_string();
        p.sec = Some(sec);
        match Func::parse(func) {
            Some(f) if self.all[sec].kind != crate::model::Kind::Expr => {
                let saved = std::mem::replace(&mut self.research, p.view.take());
                self.research_set(f, sec);
                p.view = std::mem::replace(&mut self.research, saved);
                p.msg.clear();
                p.spec = LY::format_panel(Some(&self.all[sec].ticker), func);
            }
            _ => {
                p.view = None;
                p.msg = format!("{func} · not in this build yet");
            }
        }
    }

    fn lp_build(&mut self, specs: &[String]) {
        let specs: Vec<String> = if specs.is_empty() { vec!["NVDA OMON".into()] } else { specs.iter().take(LY::MAX_PANELS).cloned().collect() };
        let mut panels = vec![];
        for s in &specs {
            let p = self.lp_panel(s);
            panels.push(p);
        }
        let lp = self.lp.get_or_insert_with(|| Launchpad { name: "default".into(), panels: vec![], active: 0, rects: vec![] });
        lp.panels = panels;
        lp.active = 0;
    }

    fn lp_layouts(&self) -> BTreeMap<String, Vec<String>> {
        if self.demo { self.lp_demo_layouts.clone() } else { crate::store::load_layouts() }
    }

    fn lp_store(&mut self, layouts: BTreeMap<String, Vec<String>>) -> String {
        if self.demo {
            self.lp_demo_layouts = layouts;
            return " · demo, not saved".into();
        }
        match crate::store::save_layouts(&layouts) {
            Ok(_) => String::new(),
            Err(e) => format!(" · not saved: {}", e.to_string().chars().take(40).collect::<String>()),
        }
    }

    /// LP / LP <name> from anywhere: open the Launchpad with that layout.
    pub fn lp_open(&mut self, raw: &str) {
        self.research = None;
        self.cmd.clear();
        self.completions.clear();
        let cmd = LY::parse_lp_command(raw, &known_func);
        if self.lp.is_none() {
            let name = match &cmd {
                LpCmd::Load(Some(n)) => n.clone(),
                _ => "default".into(),
            };
            let layouts = self.lp_layouts();
            let specs = match layouts.get(&name) {
                Some(s) => s.clone(),
                None => {
                    if name != "default" {
                        self.flash_msg(format!("no layout {name}  ·  saved: {}", names(&layouts)));
                    }
                    layouts.get("default").cloned().unwrap_or_else(|| LY::DEFAULT_LAYOUT.iter().map(|s| s.to_string()).collect())
                }
            };
            self.lp_build(&specs);
            if let Some(lp) = self.lp.as_mut() {
                lp.name = if layouts.contains_key(&name) { name } else { "default".into() };
            }
            if matches!(cmd, LpCmd::Load(_)) {
                return;
            }
        }
        self.lp_command(raw);
    }

    /// A command typed while the Launchpad is up. False when it isn't one (the Launchpad closes and
    /// the dashboard runs it).
    pub fn lp_command(&mut self, raw: &str) -> bool {
        let cmd = LY::parse_lp_command(raw, &known_func);
        let Some(active) = self.lp.as_ref().map(|l| l.active) else { return false };
        let mut layouts = self.lp_layouts();
        match cmd {
            LpCmd::None => {}
            LpCmd::Load(name) => {
                let name = name.unwrap_or_else(|| "default".into());
                let specs = layouts
                    .get(&name)
                    .cloned()
                    .or_else(|| (name == "default").then(|| LY::DEFAULT_LAYOUT.iter().map(|s| s.to_string()).collect()));
                let Some(specs) = specs else {
                    self.flash_msg(format!("no layout {name}  ·  saved: {}", names(&layouts)));
                    return true;
                };
                self.lp_build(&specs);
                self.lp.as_mut().unwrap().name = name.clone();
                self.flash_msg(format!("layout {name}"));
            }
            LpCmd::Save(name) => {
                let specs = self.lp.as_ref().unwrap().panels.iter().map(|p| p.spec.clone()).collect();
                layouts.insert(name.clone(), specs);
                let note = self.lp_store(layouts);
                self.lp.as_mut().unwrap().name = name.clone();
                self.flash_msg(format!("saved layout {name}{note}"));
            }
            LpCmd::Del(name) => {
                if layouts.remove(&name).is_none() {
                    self.flash_msg(format!("no layout {name}"));
                    return true;
                }
                let note = self.lp_store(layouts);
                self.flash_msg(format!("deleted layout {name}{note}"));
            }
            LpCmd::List => self.flash_msg(format!("layouts: {}  ·  LP <name> loads", if layouts.is_empty() { "none saved".into() } else { names(&layouts) })),
            LpCmd::Add(spec) => {
                let lp = self.lp.as_ref().unwrap();
                if lp.panels.len() >= LY::MAX_PANELS {
                    self.flash_msg(format!("at most {} panels  ·  LP CLOSE one first", LY::MAX_PANELS));
                    return true;
                }
                let p = self.lp_panel(&spec);
                let lp = self.lp.as_mut().unwrap();
                lp.panels.push(p);
                lp.active = lp.panels.len() - 1;
            }
            LpCmd::Close => {
                let lp = self.lp.as_mut().unwrap();
                if lp.panels.len() > 1 {
                    lp.panels.remove(active);
                    lp.active = active.min(lp.panels.len() - 1);
                }
            }
            LpCmd::Set(ticker, func) => {
                let p = &self.lp.as_ref().unwrap().panels[active];
                let mut sec = p.sec.unwrap_or(self.sel);
                if let Some(t) = &ticker {
                    match self.lp_security(t) {
                        Some(i) => sec = i,
                        None => {
                            self.flash_msg(if self.demo { format!("demo: no data for {t}") } else { format!("unknown symbol {t}") });
                            return true;
                        }
                    }
                }
                let p = &self.lp.as_ref().unwrap().panels[active];
                let func = func.unwrap_or_else(|| if LY::market_wide(&p.func) || p.view.is_none() { "GP".into() } else { p.func.clone() });
                if Func::parse(&func).is_none() {
                    // not a tile function (GP, N, TOP...): leave the Launchpad and run it
                    self.lp = None;
                    return false;
                }
                let mut p = std::mem::replace(&mut self.lp.as_mut().unwrap().panels[active], Panel { spec: String::new(), func: String::new(), sec: None, view: None, msg: String::new() });
                self.lp_fill(&mut p, sec, &func);
                self.lp.as_mut().unwrap().panels[active] = p;
            }
            LpCmd::Other(_) => {
                self.lp = None;
                return false;
            }
        }
        true
    }

    /// Keys while the Launchpad is up and the command line is not focused. True when handled.
    pub fn lp_key(&mut self, k: KeyEvent) -> bool {
        let Some(lp) = self.lp.as_mut() else { return false };
        let active = lp.active;
        if lp.panels.get(active).and_then(|p| p.view.as_ref()).is_some_and(|v| v.osa_edit) {
            // typing a position in an OSA tile: every key goes to it (esc ends the edit, not LP)
            self.with_panel(active, |app| app.research_key(k));
            return true;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let dir = match k.code {
            KeyCode::Left if ctrl => Some(Dir::Left),
            KeyCode::Right if ctrl => Some(Dir::Right),
            KeyCode::Up if ctrl => Some(Dir::Up),
            KeyCode::Down if ctrl => Some(Dir::Down),
            _ => None,
        };
        if let Some(d) = dir {
            let rects = if lp.rects.len() == lp.panels.len() { lp.rects.clone() } else { LY::grid_rects(lp.panels.len(), 200, 44) };
            if rects.len() > 1 {
                lp.active = LY::neighbour(&rects, lp.active.min(rects.len() - 1), d);
            }
            return true;
        }
        match k.code {
            KeyCode::Esc => {
                self.lp = None;
                self.focus_list();
                return true;
            }
            KeyCode::Char('?') => return false,
            _ => {}
        }
        if lp.panels[active].view.is_some() {
            self.with_panel(active, |app| app.research_key(k));
            // tab may have swapped the function: keep the spec in step
            if let Some(lp) = self.lp.as_mut()
                && let Some(p) = lp.panels.get_mut(active)
                && let Some(r) = &p.view
            {
                p.func = r.func.label().into();
                p.spec = LY::format_panel(Some(&self.all[r.sec].ticker), &p.func);
            }
            return true;
        }
        match k.code {
            KeyCode::Char('/') => self.focus = Focus::Cmd,
            KeyCode::Char(c) if c.is_alphabetic() && !ctrl => {
                self.focus = Focus::Cmd;
                self.cmd = c.to_uppercase().collect();
                self.update_completions();
            }
            _ => {}
        }
        true
    }
}

fn names(l: &BTreeMap<String, Vec<String>>) -> String {
    if l.is_empty() { "none".into() } else { l.keys().cloned().collect::<Vec<_>>().join(", ") }
}
