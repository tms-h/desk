//! App state, keys and commands. Rendering lives in ui.rs; network in live.rs (never called here).
use crate::demo;
use crate::model::*;
use crate::ui::Ln;
use chrono::Local;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const FUNCS: &[(&str, &str)] = &[
    ("GP", "price graph; GP NVDA/AMD, GP SPY-IVV, GP 2*XLK-QQQ chart an expression (z vs 1Y)"),
    ("N", "news for the loaded security"),
    ("DES", "description: valuation, margins, balance, peers"),
    ("TOP", "top market news"),
    ("WEI", "world equity indices"),
    ("ECO", "economic calendar"),
    ("ALRT", "alerts: ALRT NVDA > 220, ALRT NVDA/AMD < 0.4, ALRT NVDA IV30 > 45; ALRT lists, ALRT DEL n"),
    ("PORT", "portfolio"),
    ("OMON", "options monitor: chain with IV and greeks"),
    ("SKEW", "IV smile and term structure"),
    ("HIVG", "realised vs implied vol"),
    ("FA", "financial statements"),
    ("EE", "earnings estimates and surprises"),
    ("ANR", "analyst ratings and price targets"),
    ("FWD", "implied forward from put-call parity, carry, parity breaks"),
    ("OVDV", "implied vol surface heatmap: delta or moneyness x expiry, RR and fly"),
    ("CONE", "vol cone: ATM IV per expiry over 2y of realised-vol percentiles"),
    ("OSA", "scenario P&L (spot x vol) and greeks for a typed position"),
    ("PNL", "daily P&L split into delta, gamma, theta, vega; PNL ADD NVDA 20NOV26 215C +2, PNL RM 1, PNL SYNC (moomoo)"),
    ("EM", "earnings implied move vs past reactions; watchlist earnings calendar"),
    ("ETF", "ETF premium/discount to NAV, top-holdings basket check"),
    ("ADR", "ADR vs home listing parity: premium bp, z-score vs history"),
    ("FVD", "index futures fair value, basis, implied financing vs T-bill"),
    ("EQS", "equity screener: S&P 500 + ASX 200, filter and sort"),
    ("MOST", "most active, top gainers and losers"),
    ("GC", "US Treasury curve: today vs 1M vs 1Y ago"),
    ("WIRP", "Fed rate odds from fed funds futures"),
    ("LP", "launchpad: 2-4 views tiled; LP SAVE name, LP name, LP ADD SPY OMON, LP CLOSE"),
    ("ADD", "add the loaded security to the watchlist (saved)"),
    ("RM", "remove the loaded security from the watchlist (saved)"),
    ("HELP", "all keys and commands"),
];
const SEC_FUNCS: &[&str] = &["GP", "N", "DES", "OMON", "SKEW", "HIVG", "FA", "EE", "ANR", "FWD", "OVDV", "CONE", "OSA", "EM"];
/// Bloomberg yellow keys and country codes after a ticker: `NVDA US Equity GP`.
const MARKET_KEYS: &[&str] = &["EQUITY", "INDEX", "CURNCY", "COMDTY", "GOVT", "CORP", "US", "AU", "HK", "JP", "LN"];

pub fn is_func(t: &str) -> bool {
    FUNCS.iter().any(|(k, _)| *k == t)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Strip,
    Watch,
    WStrip,
    Port,
    News,
    Cmd,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    GP,
    N,
    Port,
}
impl View {
    pub fn label(self) -> &'static str {
        match self {
            View::GP => "GP",
            View::N => "N",
            View::Port => "PORT",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Wide,
    Mid,
    Narrow,
}

/// Size-dependent layout decisions, recomputed from the terminal size.
#[derive(Clone, Debug)]
pub struct Shape {
    pub mode: Mode,
    pub short: bool,
    pub stack: bool,
    pub views: Vec<View>,
}

impl Shape {
    pub fn of(w: u16, h: u16) -> Shape {
        let mode = if w >= 140 { Mode::Wide } else if w >= 100 { Mode::Mid } else { Mode::Narrow };
        let short = h < 32;
        let chrome = 2 + if short { 0 } else { 1 } + if mode == Mode::Narrow { 1 } else { 0 } + if short { 1 } else { 3 } + 2;
        let main_h = h as i32 - chrome;
        let stack = mode != Mode::Wide && main_h >= 40;
        let views = match mode {
            Mode::Wide => vec![],
            Mode::Mid if stack => vec![],
            Mode::Mid => vec![View::GP, View::N],
            Mode::Narrow if stack => vec![View::GP, View::Port],
            Mode::Narrow => vec![View::GP, View::N, View::Port],
        };
        Shape { mode, short, stack, views }
    }
}

pub enum Modal {
    Func { title: String, body: Vec<Ln>, width: u16, scroll: usize },
    Palette(Palette),
}

pub struct Palette {
    pub input: String,
    pub rows: Vec<(String, String, Vec<usize>, Vec<usize>)>,
    pub cursor: usize,
}

pub struct ListState {
    pub cursor: usize,
    pub top: usize,
}
impl ListState {
    pub fn new() -> Self {
        ListState { cursor: 0, top: 0 }
    }
    /// Scroll so the cursor is visible; returns the visible index range.
    pub fn window(&mut self, count: usize, visible: usize) -> std::ops::Range<usize> {
        let visible = visible.max(1);
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + visible {
            self.top = self.cursor + 1 - visible;
        }
        self.top = self.top.min(count.saturating_sub(visible));
        self.top..count.min(self.top + visible)
    }
}

pub struct App {
    pub demo: bool,
    pub all: Vec<Security>,
    pub watch: Vec<usize>,
    pub idx: Vec<usize>,
    pub sel: usize,
    pub tf: Tf,
    pub focus: Focus,
    pub strip_cursor: usize,
    pub wl: ListState,
    pub pl: ListState,
    pub nl: ListState,
    pub news: Vec<NewsItem>,
    pub news_top_mode: bool,
    pub news_empty: String,
    pub top_stories: Vec<NewsItem>,
    pub portfolio: Vec<Position>,
    pub cmd: String,
    pub completions: Vec<(String, String, Vec<usize>)>,
    pub comp_cursor: usize,
    pub view: View,
    pub shape: Shape,
    pub status_msg: Option<(String, Instant)>,
    /// The command ⏎ (or a click on the flash) runs while the flash is up: "EWJ OMON".
    pub status_go: Option<String>,
    /// OMON card label under the mouse (key, its rect last frame): its explanation box is open.
    pub explain_hover: Option<(crate::mouse::Hit, ratatui::layout::Rect)>,
    /// `?` on any screen but the OMON card: the glossary label whose box is open (←→ move it).
    /// ("", _) = the first label on screen, picked when the frame is read.
    pub explain_key: Option<(&'static str, ratatui::layout::Rect)>,
    /// Last pointer cell, and whether the labels under it must be read off the next frame.
    pub pointer: Option<(u16, u16)>,
    pub pointer_dirty: bool,
    pub flash: HashMap<String, (Instant, i8)>,
    pub modal: Option<Modal>,
    pub quit: bool,
    pub rng: demo::Rng,
    pub now: chrono::NaiveDateTime,
    pub chart_note: String,
    pub news_note: String,
    pub watch_note: String,
    pub live: Option<crate::app_live::Live>,
    /// OMON/SKEW full screen, when up.
    pub research: Option<crate::research::Research>,
    pub opt: crate::research::OptStore,
    pub lp: Option<crate::app_lp::Launchpad>,
    /// Demo mode keeps saved layouts in memory (never touches config.toml).
    pub lp_demo_layouts: std::collections::BTreeMap<String, Vec<String>>,
    /// ALRT rules (config.toml), their last values and armed state, IV30 readings.
    pub alerts: Vec<crate::store::Rule>,
    pub alert_val: HashMap<String, Option<f64>>,
    pub armed: HashMap<String, Option<bool>>,
    pub iv30: HashMap<String, (Instant, Option<f64>)>,
    pub iv30_inflight: std::collections::HashSet<String>,
    pub alert_ivh: HashMap<String, Vec<(chrono::NaiveDate, f64)>>,
    pub alrt: Option<crate::alerts::AlrtView>,
    /// ECO: the week's raw ForexFactory items, fetch status ("" fresh, stale, no data, loading) and
    /// the rows built from them (rebuilt every minute so the "now" line moves along).
    pub eco_items: Option<Vec<serde_json::Value>>,
    pub eco_status: String,
    pub eco_rows: Vec<crate::eco::Row>,
    pub eco_next_fetch: Instant,
    pub eco_next_build: Instant,
    /// PNL: the saved book (config.toml [[book]]); demo keeps an empty one (the sample shows).
    pub book: Vec<crate::pnl::BookLeg>,
    /// PNL: the moomoo sync's state (chip, skipped positions).
    pub moomoo: crate::moomoo::State,
    /// Portfolio panel: where the rows came from (chip text, true = the real moomoo account).
    /// None in demo mode and before the first holdings read lands.
    pub port_src: Option<(String, bool)>,
}

impl App {
    pub fn new_demo(w: u16, h: u16) -> App {
        let (secs, idx) = demo::load();
        let n = secs.len();
        let mut all = secs;
        all.extend(idx);
        let (watch, idx) = ((0..n).collect(), (n..all.len()).collect());
        let mut app = App::base(w, h, all, watch, idx, true, demo::portfolio(), demo::top_stories());
        app.load_security(0);
        app.focus_list();
        app
    }

    #[allow(clippy::too_many_arguments)]
    pub fn base(
        w: u16,
        h: u16,
        all: Vec<Security>,
        watch: Vec<usize>,
        idx: Vec<usize>,
        demo: bool,
        portfolio: Vec<Position>,
        top_stories: Vec<NewsItem>,
    ) -> App {
        App {
            demo,
            watch,
            idx,
            all,
            sel: 0,
            tf: Tf::D1,
            focus: Focus::Watch,
            strip_cursor: 0,
            wl: ListState::new(),
            pl: ListState::new(),
            nl: ListState::new(),
            news: vec![],
            news_top_mode: false,
            news_empty: String::new(),
            top_stories,
            portfolio,
            cmd: String::new(),
            completions: vec![],
            comp_cursor: 0,
            view: View::GP,
            shape: Shape::of(w, h),
            status_msg: None,
            status_go: None,
            explain_hover: None,
            explain_key: None,
            pointer: None,
            pointer_dirty: false,
            flash: HashMap::new(),
            modal: None,
            quit: false,
            rng: demo::Rng::new(1),
            now: Local::now().naive_local(),
            chart_note: String::new(),
            news_note: String::new(),
            watch_note: String::new(),
            live: None,
            research: None,
            opt: Default::default(),
            lp: None,
            lp_demo_layouts: Default::default(),
            alerts: crate::store::load_alerts(),
            alert_val: HashMap::new(),
            armed: HashMap::new(),
            iv30: HashMap::new(),
            iv30_inflight: Default::default(),
            alert_ivh: HashMap::new(),
            alrt: None,
            eco_items: None,
            eco_status: if demo { String::new() } else { "loading".into() },
            eco_rows: if demo { crate::eco::demo_rows() } else { vec![] },
            eco_next_fetch: Instant::now(),
            eco_next_build: Instant::now(),
            book: if demo { vec![] } else { crate::pnl::load_book() },
            moomoo: Default::default(),
            port_src: None,
        }
    }

    /// The security a Portfolio row is priced from (by Yahoo symbol first, so BHP.AX never
    /// resolves to a US "BHP").
    pub fn port_sec(&self, i: usize) -> Option<usize> {
        let p = self.portfolio.get(i)?;
        self.find_yahoo(&p.ysym).or_else(|| self.find(&p.ticker))
    }

    /// AUD per one unit of `ccy` for the Portfolio panel, from the hidden FX lines (AUDUSD=X is
    /// USD per AUD, as on the finance page); None until the FX line is quoted.
    pub fn port_fx(&self, ccy: &str) -> Option<f64> {
        if ccy == "AUD" {
            return Some(1.0);
        }
        let (_, sym) = crate::app_live::PORT_FX.iter().find(|(c, _)| *c == ccy)?;
        let s = &self.all[self.find_yahoo(sym)?];
        (s.has_quote && s.last > 0.0).then(|| 1.0 / s.last)
    }

    /// The panel's money unit: the one currency every row shares (no conversion), else AUD.
    /// (symbol, units of it per one unit of `ccy`).
    pub fn port_unit(&self) -> (&'static str, Option<String>) {
        let one = self.portfolio.first().map(|p| p.ccy.clone()).filter(|c| self.portfolio.iter().all(|p| &p.ccy == c));
        let sym = match one.as_deref() {
            Some("USD") => "US$",
            Some("HKD") => "HK$",
            _ => "A$",
        };
        (sym, one)
    }

    /// A row's rate into the panel unit (1 when every row shares one currency).
    pub fn port_rate(&self, ccy: &str) -> Option<f64> {
        if self.port_unit().1.is_some() { Some(1.0) } else { self.port_fx(ccy) }
    }

    /// Rows largest first by value in the panel unit (as the finance page orders them); rows
    /// without a price or FX yet go last. The cursor stays on the same holding.
    pub fn sort_portfolio(&mut self) {
        let keep = self.portfolio.get(self.pl.cursor).map(|p| p.ysym.clone());
        let val: Vec<f64> = (0..self.portfolio.len())
            .map(|i| {
                let p = &self.portfolio[i];
                let px = self.port_sec(i).map(|si| &self.all[si]).filter(|s| s.has_quote).map_or(p.avg, |s| s.last);
                self.port_rate(&p.ccy).map_or(f64::NEG_INFINITY, |f| p.qty * px * f)
            })
            .collect();
        let mut idx: Vec<usize> = (0..self.portfolio.len()).collect();
        idx.sort_by(|&a, &b| val[b].total_cmp(&val[a]));
        let old = std::mem::take(&mut self.portfolio);
        self.portfolio = idx.into_iter().map(|i| old[i].clone()).collect();
        if let Some(y) = keep {
            self.pl.cursor = self.portfolio.iter().position(|p| p.ysym == y).unwrap_or(0);
        }
    }

    pub fn sec(&self) -> &Security {
        &self.all[self.sel]
    }

    pub fn find(&self, ticker: &str) -> Option<usize> {
        let t = ticker.to_uppercase();
        self.all
            .iter()
            .position(|s| s.ticker == t)
            .or_else(|| self.all.iter().position(|s| !s.yahoo.is_empty() && s.yahoo.to_uppercase() == t))
    }

    pub fn find_yahoo(&self, sym: &str) -> Option<usize> {
        let t = sym.to_uppercase();
        self.all.iter().position(|s| s.ex.is_none() && s.yahoo.to_uppercase() == t)
    }

    pub fn resize(&mut self, w: u16, h: u16) {
        self.shape = Shape::of(w, h);
        if !self.shape.views.is_empty() && !self.shape.views.contains(&self.view) {
            self.view = View::GP;
        }
        if self.shape.views.is_empty() {
            self.view = View::GP;
        }
        self.fix_focus();
    }

    /// If a layout change hid the focused panel, put focus back on the list.
    fn fix_focus(&mut self) {
        let narrow = self.shape.mode == Mode::Narrow;
        let hidden = match self.focus {
            Focus::Watch => narrow,
            Focus::WStrip => !narrow,
            Focus::Port => narrow && self.view != View::Port,
            Focus::News => !self.news_visible(),
            _ => false,
        };
        if hidden {
            self.focus_list();
        }
    }

    pub fn news_visible(&self) -> bool {
        self.shape.mode == Mode::Wide || self.shape.stack || self.view == View::N
    }

    pub fn flash_msg(&mut self, m: impl Into<String>) {
        self.status_msg = Some((m.into(), Instant::now() + Duration::from_secs(4)));
        self.status_go = None;
    }

    /// A flash that ⏎ acts on: `go` runs while it is up (a little longer, to read and decide).
    pub fn flash_go(&mut self, m: impl Into<String>, go: Option<String>) {
        self.status_msg = Some((m.into(), Instant::now() + Duration::from_secs(if go.is_some() { 8 } else { 4 })));
        self.status_go = go;
    }

    /// What ⏎ runs instead of its usual job: the live flash's command, else a dead options
    /// screen's US proxy.
    fn enter_go(&self) -> Option<String> {
        if let (Some((_, until)), Some(g)) = (&self.status_msg, &self.status_go)
            && Instant::now() < *until
        {
            return Some(g.clone());
        }
        if self.lp.is_some() {
            return None;
        }
        self.research.as_ref().and_then(|r| self.dead_line(r)).and_then(|d| d.1)
    }

    pub fn focus_list(&mut self) {
        self.focus = if self.shape.mode == Mode::Narrow { Focus::WStrip } else { Focus::Watch };
    }

    pub fn load_security(&mut self, i: usize) {
        self.sel = i;
        self.news_top_mode = false;
        if self.demo {
            let ni = self.all[i].ex.as_ref().and_then(|e| e.legs.first()).map_or(i, |l| l.1);
            self.news = demo::news_for(&self.all[ni]);
        }
        self.nl = ListState::new();
        if let Some(p) = self.watch.iter().position(|&w| w == i) {
            self.wl.cursor = p;
        }
        if let Some(p) = self.idx.iter().position(|&w| w == i) {
            self.strip_cursor = p;
        }
        if let Some(p) = (0..self.portfolio.len()).find(|&k| self.port_sec(k) == Some(i)) {
            self.pl.cursor = p;
        }
        if self.live.is_some() {
            self.live_load(i);
        }
    }

    // ---------------------------------------------------------------- ticks

    /// Fake ticks in demo mode: four securities move a little every 2s.
    pub fn demo_tick(&mut self) {
        let pool: Vec<usize> = self.watch.iter().chain(self.idx.iter()).copied().collect();
        let now = Instant::now();
        for _ in 0..4 {
            let i = pool[self.rng.below(pool.len())];
            let dv = self.all[i].daily_vol;
            let g = self.rng.gauss(0.0, dv * 0.03);
            let s = &mut self.all[i];
            let prev = s.prev_close();
            let new = s.last * (1.0 + g);
            let d = if new >= s.last { 1 } else { -1 };
            s.last = if s.kind == Kind::Index { new } else { (new * 100.0).round() / 100.0 };
            s.chg_pct = (s.last / prev - 1.0) * 100.0;
            for ser in s.series.iter_mut() {
                if let Some(l) = ser.last_mut() {
                    *l = s.last;
                }
            }
            self.flash.insert(s.ticker.clone(), (now, d));
        }
        self.expr_demo_tick();
        if !self.alerts.is_empty() {
            self.check_alerts();
        }
    }

    // ---------------------------------------------------------------- keys

    pub fn on_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(k.code, KeyCode::Char('q') | KeyCode::Char('c')) {
            self.quit = true;
            return;
        }
        if self.modal.is_some() {
            self.modal_key(k);
            return;
        }
        if k.code == KeyCode::F(1) {
            return self.help(); // F1 = help on every screen (Chrome, VS Code); `?` explains
        }
        if self.explain_key.is_some() && self.focus != Focus::Cmd {
            let hits = crate::explain::labels();
            let i = hits.iter().position(|h| Some((h.0, h.2)) == self.explain_key);
            match k.code {
                KeyCode::Esc | KeyCode::Char('?') => return self.explain_key = None,
                KeyCode::Left | KeyCode::Right if !hits.is_empty() => {
                    let n = hits.len() as i32;
                    let d = if k.code == KeyCode::Left { -1 } else { 1 };
                    let j = i.map_or(0, |i| (i as i32 + d).rem_euclid(n)) as usize;
                    return self.explain_key = Some((hits[j].0, hits[j].2));
                }
                _ => {}
            }
        }
        if ctrl && k.code == KeyCode::Char('p') {
            self.open_palette();
            return;
        }
        if k.code != KeyCode::Enter && self.status_go.take().is_some() {
            self.status_msg = None; // any other key: the offer is gone
        }
        if k.code == KeyCode::Enter
            && (self.focus != Focus::Cmd || self.cmd.trim().is_empty())
            && let Some(go) = self.enter_go()
        {
            self.status_go = None;
            self.cmd.clear();
            self.completions.clear();
            self.run_command(&go, false);
            if self.focus == Focus::Cmd {
                self.focus_list();
            }
            return;
        }
        if self.focus == Focus::Cmd {
            self.cmd_key(k);
            return;
        }
        if self.alrt.is_some() && self.alrt_key(k) {
            return;
        }
        if self.lp.is_some() && self.lp_key(k) {
            return;
        }
        if self.research.is_some() && self.research_key(k) {
            return;
        }
        match k.code {
            KeyCode::Esc => return self.home(),
            KeyCode::Tab => return self.cycle_focus(1),
            KeyCode::BackTab => return self.cycle_focus(-1),
            KeyCode::Char(c) if !ctrl => {
                if let Some(d) = c.to_digit(10).filter(|d| (1..=5).contains(d)) {
                    return self.set_tf(Tf::ALL[d as usize - 1]);
                }
                match c {
                    '?' => return self.explain_key = Some(("", Default::default())),
                    '/' => {
                        self.focus = Focus::Cmd;
                        return;
                    }
                    '[' => return self.cycle_view(-1),
                    ']' => return self.cycle_view(1),
                    _ => {}
                }
            }
            _ => {}
        }
        // panel keys
        let ch = if let KeyCode::Char(c) = k.code { Some(c) } else { None };
        let dir = match (k.code, ch) {
            (KeyCode::Up, _) | (_, Some('k')) => -1,
            (KeyCode::Down, _) | (_, Some('j')) => 1,
            _ => 0,
        };
        let hor = match (k.code, ch) {
            (KeyCode::Left, _) | (_, Some('h')) => -1,
            (KeyCode::Right, _) | (_, Some('l')) => 1,
            _ => 0,
        };
        match self.focus {
            Focus::Strip => {
                if hor != 0 {
                    self.strip_cursor = (self.strip_cursor as i32 + hor).rem_euclid(self.idx.len() as i32) as usize;
                    self.load_security(self.idx[self.strip_cursor]);
                    return;
                }
                if dir == 1 || k.code == KeyCode::Enter {
                    self.focus_list();
                    return;
                }
            }
            Focus::WStrip => {
                if hor != 0 || dir != 0 {
                    let d = if hor != 0 { hor } else { dir };
                    let cur = self.watch.iter().position(|&w| w == self.sel).unwrap_or(0) as i32;
                    let n = self.watch.len() as i32;
                    self.load_security(self.watch[(cur + d).rem_euclid(n) as usize]);
                    return;
                }
                if k.code == KeyCode::Up {
                    self.enter_strip();
                    return;
                }
            }
            Focus::Watch => {
                if dir == -1 && self.wl.cursor == 0 {
                    self.enter_strip();
                    return;
                }
                if dir != 0 || matches!(k.code, KeyCode::Home | KeyCode::End) {
                    let n = self.watch.len();
                    self.wl.cursor = match k.code {
                        KeyCode::Home => 0,
                        KeyCode::End => n - 1,
                        _ => (self.wl.cursor as i32 + dir).clamp(0, n as i32 - 1) as usize,
                    };
                    self.load_security(self.watch[self.wl.cursor]);
                    return;
                }
                if k.code == KeyCode::Enter {
                    self.run_command("GP", false);
                    return;
                }
            }
            Focus::Port => {
                if dir != 0 {
                    let n = self.portfolio.len();
                    self.pl.cursor = (self.pl.cursor as i32 + dir).clamp(0, n as i32 - 1) as usize;
                    if let Some(i) = self.port_sec(self.pl.cursor) {
                        self.load_security(i);
                    }
                    return;
                }
                if k.code == KeyCode::Enter {
                    self.run_command("GP", false);
                    return;
                }
            }
            Focus::News => {
                if dir != 0 && !self.news.is_empty() {
                    self.nl.cursor = (self.nl.cursor as i32 + dir).clamp(0, self.news.len() as i32 - 1) as usize;
                    return;
                }
                if k.code == KeyCode::Enter {
                    self.open_story();
                    return;
                }
            }
            Focus::Cmd => {}
        }
        if let Some(c) = ch
            && (c.is_ascii_alphabetic() || matches!(c, '0' | '6'..='9'))
            && !ctrl
        {
            self.focus = Focus::Cmd;
            self.cmd.push(c.to_ascii_uppercase());
            self.update_completions();
        }
    }

    fn enter_strip(&mut self) {
        if let Some(p) = self.idx.iter().position(|&i| i == self.sel) {
            self.strip_cursor = p;
        } else {
            self.load_security(self.idx[self.strip_cursor]);
        }
        self.focus = Focus::Strip;
    }

    fn cycle_focus(&mut self, d: i32) {
        let narrow = self.shape.mode == Mode::Narrow;
        let mut order = vec![];
        order.push(if narrow { Focus::WStrip } else { Focus::Watch });
        if !narrow || self.view == View::Port {
            order.push(Focus::Port);
        }
        if self.news_visible() {
            order.push(Focus::News);
        }
        let cur = order.iter().position(|f| *f == self.focus).unwrap_or(0) as i32;
        self.focus = order[(cur + d).rem_euclid(order.len() as i32) as usize];
    }

    fn cycle_view(&mut self, d: i32) {
        let views = &self.shape.views;
        if views.is_empty() {
            return;
        }
        let i = views.iter().position(|v| *v == self.view).unwrap_or(0) as i32;
        let v = views[(i + d).rem_euclid(views.len() as i32) as usize];
        self.set_view(v);
    }

    pub fn set_view(&mut self, v: View) {
        if self.shape.views.contains(&v) {
            self.view = v;
        }
        match v {
            View::N => self.focus = Focus::News,
            View::Port => self.focus = Focus::Port,
            View::GP => self.focus_list(),
        }
        self.fix_focus();
    }

    fn home(&mut self) {
        self.cmd.clear();
        self.completions.clear();
        if !self.shape.views.is_empty() {
            self.view = View::GP;
        }
        self.focus_list();
    }

    fn cmd_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Esc if self.research.is_some() || self.lp.is_some() || self.alrt.is_some() => {
                self.cmd.clear();
                self.completions.clear();
                self.focus_list();
            }
            KeyCode::Esc => self.home(),
            KeyCode::Enter => self.submit(),
            KeyCode::Tab => {
                if let Some((c, _, _)) = self.completions.get(self.comp_cursor) {
                    self.cmd = format!("{c} ");
                    self.update_completions();
                }
            }
            KeyCode::Up | KeyCode::Down if !self.completions.is_empty() => {
                let n = self.completions.len() as i32;
                let d = if k.code == KeyCode::Up { -1 } else { 1 };
                self.comp_cursor = (self.comp_cursor as i32 + d).rem_euclid(n) as usize;
            }
            KeyCode::Backspace => {
                self.cmd.pop();
                self.update_completions();
            }
            KeyCode::Char('u') if ctrl => {
                self.cmd.clear();
                self.update_completions();
            }
            KeyCode::Char('w') if ctrl => {
                let t = self.cmd.trim_end().to_string();
                self.cmd = match t.rfind(' ') {
                    Some(i) => t[..=i].to_string(),
                    None => String::new(),
                };
                self.update_completions();
            }
            KeyCode::Char(c) if !ctrl => {
                self.cmd.extend(c.to_uppercase());
                self.update_completions();
            }
            _ => {}
        }
    }

    fn submit(&mut self) {
        let raw = std::mem::take(&mut self.cmd);
        let alt = self.completions.get(self.comp_cursor).map(|c| c.0.clone());
        self.completions.clear();
        if self.comp_cursor > 0
            && let Some(a) = &alt
        {
            // arrowed onto a completion: that is the command
            self.run_command(&a.clone(), false);
            if self.focus == Focus::Cmd {
                self.focus_list();
            }
            return;
        }
        if !self.run_command(&raw, alt.is_some())
            && let Some(a) = alt
        {
            self.run_command(&a, false);
        }
        if self.focus == Focus::Cmd {
            self.focus_list();
        }
    }

    pub fn set_tf(&mut self, tf: Tf) {
        self.tf = tf;
        if self.live.is_some() {
            self.want_history(self.sel, tf);
            self.notes();
        }
    }

    pub fn update_completions(&mut self) {
        let toks: Vec<String> = self.cmd.split_whitespace().map(String::from).collect();
        if toks.len() == 1 && !self.cmd.ends_with(' ') && toks[0].len() >= 2 {
            self.want_search(&toks[0]);
        }
        self.completions = self.completions_for(&self.cmd);
        self.comp_cursor = 0;
    }

    fn completions_for(&self, raw: &str) -> Vec<(String, String, Vec<usize>)> {
        let up = raw.to_uppercase();
        let toks: Vec<&str> = up.split_whitespace().collect();
        if toks.is_empty() {
            return vec![];
        }
        let new_tok = up.ends_with(' ');
        let mut out: Vec<(f64, String, String, Vec<usize>)> = vec![];
        let prefix = |full: &str, typed: &str, off: usize| -> Option<Vec<usize>> {
            full.starts_with(typed).then(|| (off..off + typed.chars().count()).collect())
        };
        if toks.len() == 1 && !new_tok {
            let q = toks[0];
            for (k, v) in FUNCS {
                if let Some(h) = prefix(k, q, 0) {
                    out.push((3.0, k.to_string(), v.to_string(), h));
                }
            }
            for &i in self.watch.iter().chain(self.idx.iter()) {
                let s = &self.all[i];
                if let Some(h) = prefix(&s.ticker, q, 0) {
                    out.push((2.0, s.ticker.clone(), format!("{} · load it", s.name), h));
                } else if q.len() >= 2 && s.name.to_uppercase().starts_with(q) {
                    out.push((1.0, s.ticker.clone(), format!("{} · load it", s.name), vec![]));
                }
            }
            for tf in Tf::ALL {
                if let Some(h) = prefix(tf.label(), q, 0) {
                    out.push((1.0, tf.label().into(), format!("chart range {}", tf.label()), h));
                }
            }
            if q.len() >= 2
                && let Some(hits) = self.search_cache(q)
            {
                let have: Vec<String> = out.iter().map(|o| o.1.clone()).collect();
                for (n, hit) in hits.iter().enumerate() {
                    let code = self.code_for(&hit.symbol);
                    if have.contains(&code) || have.contains(&hit.symbol) {
                        continue;
                    }
                    let h = prefix(&hit.symbol, q, 0).unwrap_or_default();
                    out.push((0.5 - n as f64 * 0.01, hit.symbol.clone(), format!("{} · {}", hit.name, hit.exchange), h));
                }
            }
        } else {
            let head = toks[0];
            let typed = if new_tok { "" } else { toks[toks.len() - 1] };
            let done: Vec<&str> = if new_tok { toks.clone() } else { toks[..toks.len() - 1].to_vec() };
            if let Some(i) = self.find(head).filter(|_| done.len() == 1) {
                let s = &self.all[i];
                for (n, k) in SEC_FUNCS.iter().enumerate() {
                    if s.kind == Kind::Index && *k == "DES" {
                        continue;
                    }
                    if let Some(h) = prefix(k, typed, head.len() + 1) {
                        let desc = FUNCS.iter().find(|f| f.0 == *k).unwrap().1;
                        out.push((3.0 - n as f64 * 0.1, format!("{head} {k}"), format!("{desc} · {}", s.name), h));
                    }
                }
            } else if done.last() == Some(&"GP") {
                let base = done.join(" ");
                for tf in Tf::ALL {
                    if let Some(h) = prefix(tf.label(), typed, base.len() + 1) {
                        out.push((3.0, format!("{base} {}", tf.label()), format!("chart range {}", tf.label()), h));
                    }
                }
            }
        }
        out.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap().then(a.1.cmp(&b.1)));
        out.truncate(12);
        out.into_iter().map(|(_, c, d, h)| (c, d, h)).collect()
    }

    /// `[TICKER [MarketKey…]] FUNC [args]`. Returns false for an unknown command.
    pub fn run_command(&mut self, raw: &str, quiet_fail: bool) -> bool {
        if self.status_go.take().is_some() {
            self.status_msg = None; // a new command withdraws the last offer
        }
        let up = raw.to_uppercase();
        let mut toks: Vec<&str> = up.split_whitespace().collect();
        if toks.is_empty() {
            self.focus_list();
            return true;
        }
        if toks[0] == "ALRT" {
            // the alert list opens over whatever screen is up
            let m = self.alert_command(raw);
            if !m.is_empty() {
                self.flash_msg(m);
            }
            self.cmd.clear();
            self.completions.clear();
            self.focus_list();
            return true;
        }
        self.alrt = None; // any other command leaves the alert list
        if toks[0] == "PNL" && toks.get(1) == Some(&"SYNC") {
            self.open_research(crate::research::Func::Pnl, self.sel);
            self.moomoo_want(true);
            return true;
        }
        if toks[0] == "PNL" && matches!(toks.get(1), Some(&"ADD") | Some(&"RM") | Some(&"DEL")) {
            let m = self.pnl_command(raw);
            self.open_research(crate::research::Func::Pnl, self.sel);
            self.flash_msg(m);
            return true;
        }
        if self.lp.is_some() && self.lp_command(raw) {
            self.cmd.clear();
            self.completions.clear();
            self.focus_list();
            return true;
        }
        if toks[0] == "LP" {
            self.lp_open(raw);
            self.cmd.clear();
            self.completions.clear();
            self.focus_list();
            return true;
        }
        if toks[0] == "WATCH" && matches!(toks.get(1), Some(&"ADD") | Some(&"RM")) {
            toks.remove(0);
        }
        // GP NVDA/AMD, SPY-IVV, 2*XLK-QQQ [range]: an expression over tickers, charted like a security
        if toks[0] == "GP" || !is_func(toks[0]) {
            let legs: Vec<&str> = toks.iter().copied().filter(|t| *t != "GP" && Tf::parse(t).is_none()).collect();
            let text = legs.join(" ");
            if !legs.is_empty() && crate::expr::is_expression(&text) {
                match self.ensure_expression(&text) {
                    Ok(i) => {
                        if let Some(tf) = toks.iter().find_map(|t| Tf::parse(t)) {
                            self.tf = tf;
                        }
                        self.research = None;
                        self.load_security(i);
                        self.set_view(View::GP);
                        let s = self.sec();
                        self.flash_msg(format!("{}  {}", s.ticker, s.name));
                    }
                    Err(e) => self.flash_msg(if e.starts_with("demo:") { e } else { format!("expression: {e}") }),
                }
                return true;
            }
            if !legs.is_empty() && text.contains(['/', '*', '+', '(', ')']) {
                self.flash_msg(match crate::expr::parse(&text) {
                    Ok(_) => "expression needs a ticker and an operator: GP NVDA/AMD".to_string(),
                    Err(e) => format!("expression: {e}  ·  e.g. GP NVDA/AMD  GP SPY-IVV  GP 2*XLK-QQQ"),
                });
                return true;
            }
        }
        // `005930 KS`, `BHP AU`, `7203 JT`: a Bloomberg exchange code picks the listing
        let exch = toks.get(1).copied().filter(|t| crate::resolve::is_exch(t) && !is_func(toks[0]));
        let mut found = match exch {
            Some(e) => crate::resolve::to_yahoo(toks[0], e).and_then(|y| self.find_yahoo(&y)),
            None => self.find(toks[0]).filter(|_| !is_func(toks[0]) || toks.len() > 1 && !is_func(toks[1])),
        };
        if found.is_none() && (self.looks_like_symbol(toks[0]) || exch.is_some() && self.live.is_some()) {
            found = self.resolve_symbol(toks[0], exch);
            if found.is_none() {
                // not a symbol we know: look it up off the UI thread, finish the command when it lands
                let rest: Vec<&str> = toks[1..].iter().copied().skip_while(|t| MARKET_KEYS.contains(t) || crate::resolve::is_exch(t)).collect();
                self.resolve_later(toks[0], exch, rest.join(" "));
                return true;
            }
        }
        if found.is_none() && self.live.is_none() && !is_func(toks[0]) && Tf::parse(toks[0]).is_none()
            && toks[0].chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '^')
            && toks[0].chars().all(|c| c.is_ascii_alphanumeric() || ".-=^".contains(c))
            && toks.get(1).is_none_or(|t| is_func(t) || MARKET_KEYS.contains(t))
        {
            self.flash_msg(format!("demo: no data for {}", toks[0]));
            return false;
        }
        if let Some(i) = found {
            // NKY OMON: no options on Yahoo, so stay put and flash the US proxy
            let f = toks[1..].iter().find(|t| !MARKET_KEYS.contains(t) && !crate::resolve::is_exch(t)).and_then(|t| crate::research::Func::parse(t));
            if f.is_some_and(|f| self.options_dead_flash(f, i)) {
                return true;
            }
            self.load_security(i);
            toks.remove(0);
            while toks.first().is_some_and(|t| MARKET_KEYS.contains(t) || crate::resolve::is_exch(t)) {
                toks.remove(0);
            }
            if toks.is_empty() {
                toks.push("GP");
            }
        }
        let (mut func, mut args) = (toks[0].to_string(), toks[1..].iter().map(|s| s.to_string()).collect::<Vec<_>>());
        if Tf::parse(&func).is_some() {
            args = vec![func.clone()];
            func = "GP".into();
        }
        if matches!(func.as_str(), "GP" | "N" | "TOP" | "PORT") {
            self.research = None; // back to the dashboard
        }
        match func.as_str() {
            "GP" => {
                if let Some(tf) = args.first().and_then(|a| Tf::parse(a)) {
                    self.tf = tf;
                }
                self.set_view(View::GP);
                if self.idx.contains(&self.sel) {
                    self.enter_strip();
                }
            }
            "N" => {
                self.load_security(self.sel);
                let v = if self.shape.views.contains(&View::N) { View::N } else { View::GP };
                self.set_view(v);
                self.focus = Focus::News;
                self.fix_focus();
            }
            "TOP" => {
                self.news_top_mode = true;
                self.nl = ListState::new();
                if self.live.is_some() {
                    self.show_top_news();
                } else {
                    self.news = self.top_stories.clone();
                }
                let v = if self.shape.views.contains(&View::N) { View::N } else { View::GP };
                self.set_view(v);
                self.focus = Focus::News;
                self.fix_focus();
            }
            "PORT" => {
                self.set_view(View::Port);
                self.focus = Focus::Port;
                self.fix_focus();
            }
            "WEI" => self.modal_func("WEI · world equity indices", crate::ui::wei_body(self), 66),
            "ECO" => {
                let title = format!("ECO · economic calendar{}", self.eco_label());
                self.modal_func(&title, crate::ui::eco_body(self, 78), 78)
            }
            "HELP" => self.help(),
            "OMON" | "SKEW" | "HIVG" | "DES" | "FA" | "EE" | "ANR" | "FWD" | "OVDV" | "CONE" | "OSA" | "EM" | "ETF" | "ADR" | "FVD" | "EQS" | "MOST" | "GC"
            | "WIRP" | "PNL" => {
                if let Some(f) = crate::research::Func::parse(&func) {
                    self.open_research(f, self.sel);
                }
                return true;
            }
            "ADD" => {
                self.watch_add(self.sel);
                return true;
            }
            "RM" => {
                self.watch_rm(self.sel);
                return true;
            }
            _ => {
                if !quiet_fail {
                    self.flash_msg(format!("unknown command: {}  (? for help)", raw.trim()));
                }
                return false;
            }
        }
        let msg = format!("{} {} {}", self.sec().ticker, func, args.join(" "));
        self.flash_msg(msg.trim().to_string());
        true
    }

    /// `PNL ADD NVDA 20NOV26 215C +2`, `PNL RM 2` / `PNL RM NVDA 20NOV26 215C`: change the saved book.
    pub fn pnl_command(&mut self, raw: &str) -> String {
        let up = raw.trim().to_uppercase();
        let rest = up.strip_prefix("PNL").unwrap_or(&up).trim_start();
        let (verb, arg) = rest.split_once(' ').unwrap_or((rest, ""));
        let today = self.opt_today();
        let mut msg = match verb {
            "ADD" => match crate::pnl::parse_leg(arg, today) {
                Ok(g) => crate::pnl::book_add(&mut self.book, g),
                Err(e) => return format!("PNL ADD: {e}"),
            },
            _ => match crate::pnl::book_rm(&mut self.book, arg, today) {
                Ok(m) => m,
                Err(e) => return format!("PNL RM: {e}"),
            },
        };
        if self.demo {
            msg += "  (demo: not saved, sample shown)";
        } else if let Err(e) = crate::pnl::save_book(&self.book) {
            msg += &format!("  (not saved: {e})");
        }
        self.pnl_reload();
        if let Some(r) = self.research.as_mut().filter(|r| r.func == crate::research::Func::Pnl) {
            r.pnl_day = None;
        }
        msg
    }

    // ---------------------------------------------------------------- modals

    fn modal_func(&mut self, title: &str, body: Vec<Ln>, width: u16) {
        self.modal = Some(Modal::Func { title: title.into(), body, width, scroll: 0 });
    }

    fn help(&mut self) {
        self.modal_func("HELP · keys and commands", crate::ui::help_body(), 78);
    }

    fn open_story(&mut self) {
        let Some(it) = self.news.get(self.nl.cursor).cloned() else { return };
        let body = crate::ui::story_body(&it, &self.sec().ticker, self.demo);
        self.modal_func(&format!("{} · story", it.src), body, 66);
    }

    fn modal_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match self.modal.as_mut().unwrap() {
            Modal::Func { scroll, body, .. } => match k.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::F(1) => self.modal = None,
                KeyCode::Down | KeyCode::Char('j') => *scroll = (*scroll + 1).min(body.len().saturating_sub(1)),
                KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                _ => {}
            },
            Modal::Palette(p) => match k.code {
                KeyCode::Esc => self.modal = None,
                KeyCode::Up => p.cursor = p.cursor.saturating_sub(1),
                KeyCode::Char('k') if ctrl => p.cursor = p.cursor.saturating_sub(1),
                KeyCode::Down => p.cursor = (p.cursor + 1).min(p.rows.len().saturating_sub(1)),
                KeyCode::Char('j') if ctrl => p.cursor = (p.cursor + 1).min(p.rows.len().saturating_sub(1)),
                KeyCode::Enter => {
                    let cmd = p.rows.get(p.cursor).map(|r| r.0.clone()).filter(|c| !c.is_empty());
                    self.modal = None;
                    if let Some(c) = cmd {
                        self.run_command(&c, false);
                    }
                }
                KeyCode::Backspace => {
                    p.input.pop();
                    self.palette_search();
                }
                KeyCode::Char(c) if !ctrl => {
                    p.input.push(c);
                    self.palette_search();
                }
                _ => {}
            },
        }
    }

    fn palette_entries(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        for &i in self.watch.iter().chain(self.idx.iter()) {
            let s = &self.all[i];
            out.push((format!("{} GP", s.ticker), format!("{} · price graph", s.name)));
            out.push((format!("{} N", s.ticker), format!("{} · news", s.name)));
            if s.kind == Kind::Equity {
                out.push((format!("{} DES", s.ticker), format!("{} · description", s.name)));
            }
        }
        for (k, v) in FUNCS {
            out.push((k.to_string(), v.to_string()));
        }
        for tf in Tf::ALL {
            out.push((format!("GP {}", tf.label()), format!("chart range {}", tf.label())));
        }
        out
    }

    fn open_palette(&mut self) {
        self.modal = Some(Modal::Palette(Palette { input: String::new(), rows: vec![], cursor: 0 }));
        self.palette_search();
    }

    pub fn palette_search(&mut self) {
        let entries = self.palette_entries();
        let q = match &self.modal {
            Some(Modal::Palette(p)) => p.input.trim().to_string(),
            _ => return,
        };
        let mut remote: Vec<(String, String)> = vec![];
        let mut searching = false;
        if !q.is_empty() && self.live.is_some() {
            match self.search_cache(&q) {
                Some(hits) => {
                    for h in hits {
                        let kind = if h.kind == "Equity" || h.kind.is_empty() { String::new() } else { format!(" · {}", h.kind) };
                        remote.push((format!("{} GP", h.symbol), format!("{} · {}{kind}", h.name, h.exchange)));
                    }
                }
                None => {
                    searching = self.search_pending(&q);
                    self.want_search(&q);
                }
            }
        }
        let codes: Vec<String> = remote.iter().map(|(c, _)| self.code_for(c.trim_end_matches(" GP"))).collect();
        let Some(Modal::Palette(p)) = self.modal.as_mut() else { return };
        p.rows = if q.is_empty() {
            entries.into_iter().take(40).map(|(c, d)| (c, d, vec![], vec![])).collect()
        } else {
            let mut scored = vec![];
            for (c, d) in entries {
                if let Some((s, h)) = fuzzy(&q, &c) {
                    scored.push((s + 5.0, c, d, h, vec![]));
                } else if let Some((s, h)) = fuzzy(&q, &d) {
                    scored.push((s, c, d, vec![], h));
                }
            }
            scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
            let mut rows: Vec<(String, String, Vec<usize>, Vec<usize>)> =
                scored.into_iter().take(60).map(|(_, c, d, ch, dh)| (c, d, ch, dh)).collect();
            let have: Vec<String> = rows.iter().map(|r| r.0.split(' ').next().unwrap_or("").to_string()).collect();
            for ((c, d), code) in remote.into_iter().zip(codes) {
                let sym = c.trim_end_matches(" GP").to_string();
                if !have.contains(&code) && !have.contains(&sym) {
                    rows.push((c, d, vec![], vec![]));
                }
            }
            if searching {
                rows.push((String::new(), "searching all symbols…".into(), vec![], vec![]));
            }
            rows
        };
        p.cursor = 0;
    }
}

/// Subsequence match; rewards word starts and runs. Returns (score, matched char positions).
pub fn fuzzy(query: &str, text: &str) -> Option<(f64, Vec<usize>)> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| *c != ' ').collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    if q.is_empty() {
        return Some((0.0, vec![]));
    }
    let (mut pos, mut score, mut prev, mut j) = (vec![], 0.0, -2i64, 0);
    for (i, &ch) in t.iter().enumerate() {
        if j < q.len() && ch == q[j] {
            let mut bonus = 1.0;
            if i == 0 || " ·/&".contains(t[i - 1]) {
                bonus += 4.0;
            }
            if i as i64 == prev + 1 {
                bonus += 3.0;
            }
            score += bonus;
            pos.push(i);
            prev = i as i64;
            j += 1;
        }
    }
    if j < q.len() {
        return None;
    }
    Some((score - pos[0] as f64 * 0.1, pos))
}
