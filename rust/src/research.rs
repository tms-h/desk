//! OMON and SKEW: full-screen options functions on one security. State, keys and the options
//! cache live here; drawing is in ui_opt.rs; chains arrive from live.rs (or demo chains).
use crate::app::{App, Focus};
use crate::live::{OptData, Req};
use crate::options::{self as O, Chain};
use chrono::{DateTime, Datelike, Duration as CDuration, NaiveDate, Timelike, Utc, Weekday};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

const EXP_TTL: Duration = Duration::from_secs(3600);
const CHAIN_TTL: Duration = Duration::from_secs(300);
const TERM_MAX: usize = 14;
const REFRESH: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Func {
    Omon,
    Skew,
    Hivg,
    Des,
    Fa,
    Ee,
    Anr,
    Fwd,
    Ovdv,
    Cone,
    Osa,
    Em,
    Etf,
    Adr,
    Fvd,
    Eqs,
    Most,
    Gc,
    Wirp,
    Pnl,
}
impl Func {
    pub const ALL: [Func; 20] = [
        Func::Omon,
        Func::Skew,
        Func::Hivg,
        Func::Des,
        Func::Fa,
        Func::Ee,
        Func::Anr,
        Func::Fwd,
        Func::Ovdv,
        Func::Cone,
        Func::Osa,
        Func::Em,
        Func::Etf,
        Func::Adr,
        Func::Fvd,
        Func::Eqs,
        Func::Most,
        Func::Gc,
        Func::Wirp,
        Func::Pnl,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Func::Omon => "OMON",
            Func::Skew => "SKEW",
            Func::Hivg => "HIVG",
            Func::Des => "DES",
            Func::Fa => "FA",
            Func::Ee => "EE",
            Func::Anr => "ANR",
            Func::Fwd => "FWD",
            Func::Ovdv => "OVDV",
            Func::Cone => "CONE",
            Func::Osa => "OSA",
            Func::Em => "EM",
            Func::Etf => "ETF",
            Func::Adr => "ADR",
            Func::Fvd => "FVD",
            Func::Eqs => "EQS",
            Func::Most => "MOST",
            Func::Gc => "GC",
            Func::Wirp => "WIRP",
            Func::Pnl => "PNL",
        }
    }
    pub fn parse(s: &str) -> Option<Func> {
        Func::ALL.into_iter().find(|f| f.label() == s)
    }
    pub fn is_options(self) -> bool {
        matches!(self, Func::Omon | Func::Skew | Func::Fwd | Func::Ovdv | Func::Cone | Func::Osa)
    }
    /// Phase 4 relative-value screens (drawn by ui_rv).
    pub fn is_rv(self) -> bool {
        matches!(self, Func::Fwd | Func::Ovdv | Func::Cone | Func::Osa | Func::Em | Func::Etf | Func::Adr | Func::Fvd | Func::Pnl) || self.is_market()
    }
    /// EQS, MOST, GC, WIRP (drawn by ui_mkt): not tied to the loaded security; tab cycles them.
    pub fn is_market(self) -> bool {
        matches!(self, Func::Eqs | Func::Most | Func::Gc | Func::Wirp)
    }
    /// What tab switches to.
    pub fn swap(self) -> Func {
        match self {
            Func::Omon => Func::Skew,
            Func::Skew => Func::Omon,
            Func::Hivg => Func::Skew,
            Func::Des => Func::Fa,
            Func::Fa => Func::Des,
            Func::Ee => Func::Anr,
            Func::Anr => Func::Ee,
            Func::Fwd => Func::Omon,
            Func::Ovdv => Func::Skew,
            Func::Cone => Func::Ovdv,
            Func::Osa => Func::Omon,
            Func::Em => Func::Ee,
            Func::Etf => Func::Etf,
            Func::Adr => Func::Adr,
            Func::Fvd => Func::Fvd,
            Func::Eqs => Func::Most,
            Func::Most => Func::Gc,
            Func::Gc => Func::Wirp,
            Func::Wirp => Func::Eqs,
            Func::Pnl => Func::Pnl,
        }
    }
}

const FUND_TTL: Duration = Duration::from_secs(1800);

pub struct FundSlot {
    pub at: Instant,
    pub blob: Option<crate::fund::Blob>,
    pub err: String,
}

pub struct Slot {
    pub at: Instant,
    pub chain: Option<Chain>,
    pub err: String,
    pub fetched: DateTime<Utc>,
}

/// Options data shared by every OMON/SKEW view, keyed by options symbol.
#[derive(Default)]
pub struct OptStore {
    pub expiries: HashMap<String, (Instant, Option<Vec<NaiveDate>>, String)>,
    pub chains: HashMap<(String, NaiveDate), Slot>,
    inflight: HashSet<(String, Option<NaiveDate>)>,
    /// HIVG/DES/FA/EE/ANR data by fund_key.
    pub fund: HashMap<String, FundSlot>,
    fund_inflight: HashSet<String>,
    /// EM: first expiry after the next earnings print, by options symbol (OVDV marks it ᴱ).
    pub em_post: HashMap<String, NaiveDate>,
    /// A foreign stock's US line with options, by Yahoo symbol (None = it has none); in flight.
    pub proxy: HashMap<String, Option<String>>,
    proxy_inflight: HashSet<String>,
}

impl OptStore {
    /// A research blob is being fetched (or refreshed).
    pub fn busy(&self, key: &str) -> bool {
        self.fund_inflight.contains(key)
    }
}

/// Bid/ask cells that changed on the last refresh: (strike bits, call, bid) -> (when, direction).
pub type Flash = HashMap<(u64, bool, bool), (Instant, i8)>;

pub struct Research {
    pub func: Func,
    pub sec: usize,
    /// Options symbol (^GSPC trades options as ^SPX).
    pub symbol: String,
    /// Yahoo symbol for everything else.
    pub ysym: String,
    opt_started: bool,
    /// Scroll offset for the data screens.
    pub top: usize,
    pub fa_stmt: usize,
    pub fa_quarterly: bool,
    pub fa_sel: usize,
    pub expiries: Vec<NaiveDate>,
    pub exp_note: String,
    pub exp_i: usize,
    pub term_picks: Vec<usize>,
    /// Selected strike, kept across refreshes; None = ATM.
    pub cursor_k: Option<f64>,
    pub moneyness: bool,
    pub compare: Option<usize>,
    pub flash: Flash,
    next_refresh: Instant,
    /// FWD strike-table scroll; None = centred on spot (fwd_auto, as last drawn).
    pub fwd_top: Option<usize>,
    pub fwd_auto: std::cell::Cell<usize>,
    /// OMON `?`: the card label whose explanation is open (←→ move it); None = closed.
    pub explain: Option<&'static str>,
    /// OMON card labels as last drawn, in order (for ←→).
    pub card_keys: std::cell::RefCell<Vec<&'static str>>,
    /// OVDV: selected expiry row, delta (true) or moneyness axis.
    pub ovdv_row: usize,
    pub ovdv_delta: bool,
    /// CONE: selected expiry (index into ovdv_picks); None = the one nearest 30 days.
    pub cone_sel: Option<usize>,
    /// PNL: selected day (index into the sessions; None = the latest) and leg (card row).
    pub pnl_day: Option<usize>,
    pub pnl_leg: usize,
    /// OSA: the applied position, the input line, whether it is being edited, horizon index.
    pub osa_text: Option<String>,
    pub osa_input: String,
    pub osa_edit: bool,
    pub osa_h: usize,
    /// EM: cursor in the watchlist earnings calendar.
    pub em_cal: usize,
    /// ETF: the selected fund (Yahoo symbol); the loaded security when it is not an index.
    pub etf_sel: String,
    pub adr_cur: usize,
    pub fvd_cur: usize,
    pub is_index: bool,
    pub eqs: crate::ui_mkt::EqsState,
    pub most: crate::ui_mkt::MostState,
}

pub fn today_et(now: DateTime<Utc>) -> NaiveDate {
    now.with_timezone(&chrono_tz::America::New_York).date_naive()
}

/// Which session's close the quotes are from while the market is shut, e.g. "close Fri 16:00 ET"
/// (the same words as a security's freshness chip).
pub fn last_close(now: DateTime<Utc>) -> String {
    let et = now.with_timezone(&chrono_tz::America::New_York);
    let wk = |d: NaiveDate| !matches!(d.weekday(), Weekday::Sat | Weekday::Sun);
    let mut d = et.date_naive();
    if !(wk(d) && et.hour() >= 16) {
        d -= CDuration::days(1);
        while !wk(d) {
            d -= CDuration::days(1);
        }
    }
    format!("close {} 16:00 ET", d.format("%a"))
}

impl Research {
    /// A fund outside ETF's groups, shown as LOADED (not for indices).
    pub fn etf_extra(&self) -> Vec<String> {
        let sym = self.ysym.to_uppercase();
        if sym.is_empty() || self.is_index || crate::ui_rv::ETF_GROUPS.iter().any(|(_, g)| g.contains(&sym.as_str())) {
            vec![]
        } else {
            vec![sym]
        }
    }
    pub fn etf_all(&self) -> Vec<String> {
        crate::ui_rv::ETF_GROUPS.iter().flat_map(|(_, g)| g.iter().map(|s| s.to_string())).chain(self.etf_extra()).collect()
    }
    pub fn fund_key(&self) -> String {
        if self.func == Func::Etf {
            return format!("ETF:{}", self.etf_all().join(","));
        }
        if matches!(self.func, Func::Eqs | Func::Most) {
            return "UNI".into(); // one universe snapshot behind both
        }
        if self.func == Func::Pnl {
            return "PNL".into(); // the whole book, whatever security is loaded
        }
        if matches!(self.func, Func::Adr | Func::Fvd) || self.func.is_market() {
            return self.func.label().into(); // one board for every security
        }
        let v = if self.func == Func::Fa { if self.fa_quarterly { ":Q" } else { ":A" } } else { "" };
        format!("{}:{}{}", self.func.label(), self.ysym, v)
    }
    /// The loaded blob (if any) and a note ("loading…", "no data", "stale").
    pub fn fund<'a>(&self, store: &'a OptStore) -> (Option<&'a crate::fund::Blob>, String) {
        match store.fund.get(&self.fund_key()) {
            None => (None, "loading…".into()),
            Some(s) => (s.blob.as_ref(), s.err.clone()),
        }
    }
    pub fn chain<'a>(&self, store: &'a OptStore, i: usize) -> (Option<&'a Chain>, String) {
        let Some(d) = self.expiries.get(i) else { return (None, self.exp_note.clone()) };
        match store.chains.get(&(self.symbol.clone(), *d)) {
            None => (None, "loading…".into()),
            Some(s) => (s.chain.as_ref(), s.err.clone()),
        }
    }
    pub fn slot<'a>(&self, store: &'a OptStore, i: usize) -> Option<&'a Slot> {
        store.chains.get(&(self.symbol.clone(), *self.expiries.get(i)?))
    }
    /// [(expiry index, dte, ATM IV)] for the term picks.
    pub fn term(&self, store: &OptStore, now: DateTime<Utc>) -> Vec<(usize, i64, Option<f64>)> {
        let today = today_et(now);
        self.term_picks
            .iter()
            .map(|&i| {
                let d = self.expiries[i];
                let v = self.chain(store, i).0.and_then(O::fit_atm);
                (i, (d - today).num_days(), v)
            })
            .collect()
    }
    /// Yahoo answered: no options for this symbol (the body shows one line instead).
    pub fn dead(&self) -> bool {
        self.func.is_options() && self.expiries.is_empty() && self.exp_note == NO_OPTIONS
    }
    /// Row index of the selected strike (ATM when none is picked).
    pub fn index(&self, ch: &Chain) -> usize {
        if let Some(k) = self.cursor_k
            && let Some(i) = ch.rows.iter().position(|r| r.strike >= k - 1e-9)
        {
            return i;
        }
        O::atm_index(ch)
    }
}

pub const NO_OPTIONS: &str = "no listed options";

/// Screens that are empty without an options chain. HIVG still has realised vol, so it opens.
fn needs_options(f: Func) -> bool {
    f.is_options() || f == Func::Em
}

impl App {
    /// The tradeable US line for a symbol without options: the country fund, the ADR table, or a
    /// searched ADR that has options.
    pub fn opt_proxy(&self, ysym: &str) -> Option<String> {
        crate::resolve::known_proxy(ysym).map(String::from).or_else(|| self.opt.proxy.get(ysym).cloned().flatten())
    }

    /// A dead options screen: its one line, and the command ⏎ runs ("EWJ OMON").
    pub fn dead_line(&self, r: &Research) -> Option<(String, Option<String>)> {
        if !r.dead() {
            return None;
        }
        let go = self.opt_proxy(&r.ysym).map(|p| self.proxy_cmd(&p, r.func));
        Some((crate::resolve::no_options(&self.sec_code(r.sec), go.as_deref()), go))
    }

    /// What a trader calls a listing: NKY, NVDA, 005930 KS, BHP AU.
    fn sec_code(&self, i: usize) -> String {
        let s = &self.all[i];
        if crate::resolve::foreign(&s.yahoo) { format!("{} {}", s.ticker, s.market_key(false)) } else { s.ticker.clone() }
    }

    /// "EWJ OMON"; "BHP US SKEW" when the bare code is another listing here (BHP = BHP.AX).
    fn proxy_cmd(&self, p: &str, f: Func) -> String {
        let taken = self.all.iter().any(|s| s.ticker == p && !s.yahoo.is_empty() && s.yahoo != p);
        if taken { format!("{p} US {}", f.label()) } else { format!("{p} {}", f.label()) }
    }

    /// Indices (bar SPX/NDX/RUT/VIX), crypto, FX, futures: no options screen opens. Flash why and
    /// the US proxy (⏎ opens it) and return true.
    pub fn options_dead_flash(&mut self, func: Func, i: usize) -> bool {
        let s = &self.all[i];
        let sym = if s.yahoo.is_empty() { s.ticker.clone() } else { s.yahoo.clone() };
        if self.demo || !needs_options(func) || !crate::resolve::no_options_up_front(&sym, s.kind == crate::model::Kind::Index) {
            return false;
        }
        let go = crate::resolve::known_proxy(&sym).map(|p| self.proxy_cmd(p, func));
        let line = crate::resolve::no_options(&self.sec_code(i), go.as_deref());
        self.cmd.clear();
        self.completions.clear();
        self.flash_go(line, go);
        true
    }

    /// A foreign stock came back without options: look for its US line once.
    fn want_proxy(&mut self, ysym: &str, name: &str) {
        use crate::resolve as rs;
        if !rs::foreign(ysym) || rs::known_proxy(ysym).is_some() || self.opt.proxy.contains_key(ysym) {
            return;
        }
        let Some(l) = &self.live else { return };
        if self.opt.proxy_inflight.insert(ysym.to_string()) {
            let _ = l.tx.send(Req::Proxy(ysym.to_string(), name.to_string()));
        }
    }

    pub fn on_proxy(&mut self, sym: String, p: Option<String>) {
        self.opt.proxy_inflight.remove(&sym);
        self.opt.proxy.insert(sym, p);
    }

    fn opt_spot(&self, i: usize) -> Option<f64> {
        let s = &self.all[i];
        (s.has_quote || self.demo).then_some(s.last).filter(|v| *v != 0.0)
    }

    pub fn open_research(&mut self, func: Func, i: usize) {
        if !func.is_market() && self.all[i].kind == crate::model::Kind::Expr {
            let t = self.all[i].ticker.clone();
            self.flash_msg(format!("{} works on one ticker, not {t}", func.label()));
            return;
        }
        if self.options_dead_flash(func, i) {
            return;
        }
        self.cmd.clear();
        self.completions.clear();
        self.focus_list();
        self.research_set(func, i);
        if func == Func::Pnl {
            self.moomoo_want(false);
        }
    }

    /// Point the current research view (self.research, or a Launchpad panel swapped into it) at
    /// security i and function func, keeping its state when the security is the same.
    pub fn research_set(&mut self, func: Func, i: usize) {
        match self.research.as_mut() {
            Some(r) if r.sec == i => r.func = func,
            _ => {
                let s = &self.all[i];
                let sym = if s.yahoo.is_empty() { s.ticker.clone() } else { s.yahoo.clone() };
                let symbol = if sym == "^GSPC" { "^SPX".into() } else { sym.clone() };
                let up = sym.to_uppercase();
                let adr_cur = crate::rvdata::ADR_PAIRS.iter().position(|p| p.0 == up || p.1 == up).unwrap_or(0);
                self.research = Some(Research {
                    func,
                    sec: i,
                    symbol,
                    ysym: sym,
                    opt_started: false,
                    top: 0,
                    fa_stmt: 0,
                    fa_quarterly: false,
                    fa_sel: 0,
                    expiries: vec![],
                    exp_note: "loading expiries…".into(),
                    exp_i: 0,
                    term_picks: vec![],
                    cursor_k: None,
                    moneyness: true,
                    compare: None,
                    flash: HashMap::new(),
                    next_refresh: Instant::now() + REFRESH,
                    fwd_top: None,
                    fwd_auto: std::cell::Cell::new(0),
                    explain: None,
                    card_keys: Default::default(),
                    ovdv_row: 0,
                    ovdv_delta: true,
                    cone_sel: None,
                    pnl_day: None,
                    pnl_leg: 0,
                    osa_text: None,
                    osa_input: String::new(),
                    osa_edit: false,
                    osa_h: 0,
                    em_cal: 0,
                    etf_sel: String::new(),
                    adr_cur,
                    fvd_cur: crate::rvdata::FVD_ROWS.iter().position(|r| [r.0, r.1, r.2].contains(&up.as_str())).unwrap_or(0),
                    is_index: s.kind == crate::model::Kind::Index,
                    eqs: Default::default(),
                    most: Default::default(),
                });
            }
        }
        self.research_activate();
    }

    /// Start whatever the current function needs (options chains or a data blob).
    pub fn research_activate(&mut self) {
        let Some(r) = self.research.as_mut() else { return };
        r.top = 0;
        if !r.func.is_options() {
            self.fund_load();
            return;
        }
        // the next earnings date for the expiry strip's ᴱ: one EM fetch per symbol
        if !self.demo && !r.is_index && matches!(r.func, Func::Omon | Func::Skew | Func::Cone) && !self.opt.em_post.contains_key(&r.ysym) {
            let (key, sym) = (format!("EM:{}", r.ysym), r.ysym.clone());
            if !self.opt.fund.contains_key(&key) {
                self.fund_want(key, Func::Em, sym, false);
            }
        }
        self.cone_load();
        let Some(r) = self.research.as_mut() else { return };
        if r.opt_started {
            self.rv_want();
            return;
        }
        r.opt_started = true;
        let symbol = r.symbol.clone();
        if self.demo {
            self.got_expiries(O::demo_expiries(chrono::Local::now().date_naive()), "");
            return;
        }
        if let Some((at, Some(ex), _)) = self.opt.expiries.get(&symbol)
            && at.elapsed() < EXP_TTL
        {
            let ex = ex.clone();
            self.got_expiries(ex, "");
            return;
        }
        self.send_chain(None);
    }

    fn fund_load(&mut self) {
        if self.research.as_ref().is_some_and(|r| r.func == Func::Etf) {
            return self.etf_load();
        }
        let Some(r) = self.research.as_ref() else { return };
        let key = r.fund_key();
        let ttl = match r.func {
            Func::Adr => Duration::from_secs(900),
            Func::Fvd => Duration::from_secs(120), // Python re-asks every 2 minutes while open
            Func::Eqs | Func::Most => Duration::from_secs(300),
            Func::Gc => Duration::from_secs(3600),
            Func::Wirp => Duration::from_secs(900),
            Func::Pnl => Duration::from_secs(60),
            _ => FUND_TTL,
        };
        if self.opt.fund.get(&key).is_some_and(|s| s.blob.is_some() && s.at.elapsed() < ttl) {
            return;
        }
        if r.func == Func::Pnl && (self.demo || self.book.is_empty()) {
            // no saved legs: the sample book, labelled SAMPLE (same sessions and attribution as a real one)
            let blob = crate::fund::Blob::Pnl(crate::pnl::sample(Utc::now()));
            self.opt.fund.insert(key, FundSlot { at: Instant::now(), blob: Some(blob), err: String::new() });
            return;
        }
        if r.func == Func::Pnl {
            let spec = self.book.iter().map(|g| g.text()).collect::<Vec<_>>().join("|");
            return self.fund_want(key, Func::Pnl, spec, false);
        }
        if self.demo {
            use crate::fund::{self as F, Blob};
            let today = chrono::Local::now().date_naive();
            let s = &self.all[r.sec];
            let blob = match r.func {
                Func::Hivg => Blob::Hivg(F::demo_hivg(&s.ticker, today)),
                Func::Des => Blob::Des(F::demo_des(s, today)),
                Func::Fa => Blob::Fa(F::demo_fa(&s.ticker, r.fa_quarterly, today)),
                Func::Ee => Blob::Ee(F::demo_ee(&s.ticker, today)),
                Func::Anr => Blob::Anr(F::demo_anr(&s.ticker, s.last, today)),
                Func::Adr => Blob::Adr(crate::rvdata::demo_adr(today)),
                Func::Fvd => Blob::Fvd(crate::rvdata::demo_fvd()),
                Func::Eqs | Func::Most => Blob::Uni(crate::market::demo_uni()),
                Func::Gc => Blob::Gc(crate::market::demo_gc(today)),
                Func::Wirp => Blob::Wirp(crate::market::demo_wirp(today)),
                Func::Em => Blob::Em(crate::rvdata::demo_em(&s.ticker, if s.last != 0.0 { s.last } else { 100.0 }, today)),
                _ => return,
            };
            self.opt.fund.insert(key, FundSlot { at: Instant::now(), blob: Some(blob), err: String::new() });
            self.em_calendar_load();
            return;
        }
        let (func, sym, q) = (r.func, r.ysym.clone(), r.fa_quarterly);
        self.fund_want(key, func, sym, q);
        self.em_calendar_load();
    }

    /// CONE: daily closes for the realised-vol cone (and, in demo, the earnings EM would find).
    fn cone_load(&mut self) {
        let Some(r) = self.research.as_ref().filter(|r| r.func == Func::Cone) else { return };
        let key = r.fund_key();
        let fresh = |k: &str| self.opt.fund.get(k).is_some_and(|s| s.blob.is_some() && s.at.elapsed() < FUND_TTL);
        if fresh(&key) || fresh(&format!("HIVG:{}", r.ysym)) {
            return; // HIVG's blob carries the same closes (ui_rv::cone_daily reads either)
        }
        if !self.demo {
            let sym = r.ysym.clone();
            return self.fund_want(key, Func::Cone, sym, false);
        }
        let today = chrono::Local::now().date_naive();
        let s = &self.all[r.sec];
        let daily = crate::fund::demo_hivg(&s.ticker, today).daily;
        let em = crate::rvdata::demo_em(&s.ticker, if s.last != 0.0 { s.last } else { 100.0 }, today);
        let ysym = r.ysym.clone();
        if let Some(p) = em.post {
            self.opt.em_post.insert(ysym.clone(), p);
        }
        let now = Instant::now();
        self.opt.fund.insert(format!("EM:{ysym}"), FundSlot { at: now, blob: Some(crate::fund::Blob::Em(em)), err: String::new() });
        self.opt.fund.insert(key, FundSlot { at: now, blob: Some(crate::fund::Blob::Closes(daily)), err: String::new() });
    }

    /// ETF: the NAV snapshot (every 10 minutes) and the selected fund's holdings.
    pub fn etf_load(&mut self) {
        let Some(r) = self.research.as_mut() else { return };
        let all = r.etf_all();
        if r.etf_sel.is_empty() {
            let me = r.ysym.to_uppercase();
            r.etf_sel = if all.contains(&me) { me } else { "SPY".into() };
        }
        let key = r.fund_key();
        let fresh = |s: &OptStore, k: &str, ttl: Duration| s.fund.get(k).is_some_and(|x| x.blob.is_some() && x.at.elapsed() < ttl);
        if !fresh(&self.opt, &key, Duration::from_secs(600)) {
            if self.demo {
                let extra = self.research.as_ref().unwrap().etf_extra();
                let syms: Vec<String> = all.iter().filter(|s| !extra.contains(s)).cloned().collect(); // no fake NAV for a loaded stock
                let blob = crate::fund::Blob::EtfSnap(crate::rvdata::demo_etf_snapshot(&syms));
                self.opt.fund.insert(key, FundSlot { at: Instant::now(), blob: Some(blob), err: String::new() });
            } else {
                self.fund_want(key, Func::Etf, all.join(","), false);
            }
        }
        self.etf_want_holdings();
    }

    pub fn etf_want_holdings(&mut self) {
        let Some(r) = self.research.as_ref() else { return };
        let s = crate::ui_rv::etf_selected(self, r);
        if s.is_empty() {
            return;
        }
        let key = format!("ETFH:{s}");
        if self.opt.fund.get(&key).is_some_and(|x| x.blob.is_some() && x.at.elapsed() < FUND_TTL) {
            return;
        }
        if self.demo {
            let blob = crate::fund::Blob::EtfHold(crate::rvdata::demo_holdings(&s));
            self.opt.fund.insert(key, FundSlot { at: Instant::now(), blob: Some(blob), err: String::new() });
        } else {
            self.fund_want(key, Func::Etf, s, false);
        }
    }

    /// The book changed: drop PNL's data (and forget a fetch of the old book) so it loads anew.
    pub fn pnl_reload(&mut self) {
        self.opt.fund.remove("PNL");
        self.opt.fund_inflight.remove("PNL");
    }

    /// Read the moomoo positions (PNL SYNC = `manual`, else at most once a minute when PNL opens).
    /// Off the key path: the data thread does the TCP work with timeouts; `on_moomoo` merges.
    pub fn moomoo_want(&mut self, manual: bool) {
        use crate::moomoo::{AUTO_EVERY, Fail, configured_addr};
        if self.demo {
            if manual {
                self.flash_msg("PNL SYNC: the demo never reads moomoo");
            }
            return;
        }
        let addr = match configured_addr() {
            None => {
                self.moomoo.off = true;
                if manual {
                    self.flash_msg("moomoo is off (moomoo = false in config.toml)");
                }
                return;
            }
            Some(Err(e)) => {
                self.moomoo.off = false;
                if manual {
                    self.flash_msg(e.clone());
                }
                self.moomoo.last = Some(Err(Fail::Refused(e)));
                return;
            }
            Some(Ok(a)) => a,
        };
        self.moomoo.off = false;
        self.moomoo.manual |= manual;
        if self.moomoo.inflight || (!manual && self.moomoo.asked.is_some_and(|t| t.elapsed() < AUTO_EVERY)) {
            return;
        }
        if let Some(l) = &self.live
            && l.tx.send(Req::Moomoo(addr)).is_ok()
        {
            self.moomoo.inflight = true;
            self.moomoo.asked = Some(Instant::now());
            if manual {
                self.flash_msg("PNL SYNC: reading moomoo positions…");
            }
        }
    }

    /// A sync came back: synced legs replaced wholesale (manual legs untouched), the book saved
    /// when it changed. A failed sync keeps the last synced legs and says why on the chip.
    pub fn on_moomoo(&mut self, r: Result<crate::moomoo::Synced, crate::moomoo::Fail>) {
        self.moomoo.inflight = false;
        let manual = std::mem::take(&mut self.moomoo.manual);
        let mut note = String::new();
        if let Ok(s) = &r {
            let (book, clash) = crate::moomoo::merge(&self.book, &s.legs);
            let mut skipped = s.skipped.clone();
            skipped.extend(clash);
            self.moomoo.skipped = skipped;
            self.moomoo.at = Some(Utc::now().timestamp());
            if book != self.book {
                self.book = book;
                if let Err(e) = crate::pnl::save_book(&self.book) {
                    note = format!("  (not saved: {e})");
                }
                self.pnl_reload();
                if let Some(r) = self.research.as_mut().filter(|r| r.func == Func::Pnl) {
                    r.pnl_day = None;
                }
            }
        }
        let msg = crate::moomoo::summary(&r, self.moomoo.skipped.len()) + &note;
        self.moomoo.last = Some(r);
        if manual || !note.is_empty() {
            self.flash_msg(msg);
        }
    }

    /// Ask the data thread for one research blob unless it is in flight.
    fn fund_want(&mut self, key: String, func: Func, sym: String, q: bool) {
        if let Some(l) = &self.live
            && self.opt.fund_inflight.insert(key.clone())
        {
            let _ = l.tx.send(Req::Fund(key, func, sym, q));
        }
    }

    /// EM's watchlist earnings calendar: the same analysis for every equity on the watchlist.
    fn em_calendar_load(&mut self) {
        if self.research.as_ref().is_none_or(|r| r.func != Func::Em) {
            return;
        }
        let today = chrono::Local::now().date_naive();
        for n in crate::ui_rv::em_names(self) {
            let key = format!("EM:{n}");
            if self.opt.fund.get(&key).is_some_and(|s| s.blob.is_some() && s.at.elapsed() < FUND_TTL) {
                continue;
            }
            if self.demo {
                let Some(i) = self.find(&n) else { continue };
                let s = &self.all[i];
                let blob = crate::fund::Blob::Em(crate::rvdata::demo_em(&s.ticker, if s.last != 0.0 { s.last } else { 100.0 }, today));
                self.opt.fund.insert(key, FundSlot { at: Instant::now(), blob: Some(blob), err: String::new() });
            } else {
                self.fund_want(key, Func::Em, n, false);
            }
        }
    }

    pub fn on_fund(&mut self, key: String, res: Result<crate::fund::Blob, String>) {
        let now = Instant::now();
        match res {
            Ok(b) => {
                // parts keep arriving; the last one ends the request
                let done = match &b {
                    crate::fund::Blob::Hivg(h) => h.iv_done,
                    crate::fund::Blob::Des(d) => d.peers.is_some(),
                    crate::fund::Blob::Anr(a) => a.daily.is_some(),
                    crate::fund::Blob::Gc(g) => g.done,
                    crate::fund::Blob::Wirp(w) => w.done,
                    crate::fund::Blob::Uni(u) => u.finished,
                    _ => true,
                };
                if done {
                    self.opt.fund_inflight.remove(&key);
                }
                if let crate::fund::Blob::Em(e) = &b
                    && let Some(p) = e.post
                {
                    self.opt.em_post.insert(key.trim_start_matches("EM:").to_string(), p);
                }
                let mut b = b;
                if let crate::fund::Blob::EtfSnap(new) = &mut b
                    && let Some(crate::fund::Blob::EtfSnap(old)) = self.opt.fund.get(&key).and_then(|s| s.blob.as_ref())
                {
                    // keep the last good NAV row for funds this fetch came back without one
                    for (s, d) in old {
                        let good = |r: &crate::rvdata::EtfRow| r.nav.is_some() && r.price.is_some();
                        if good(d) && !new.get(s).is_some_and(good) {
                            new.insert(s.clone(), crate::rvdata::EtfRow { stale: true, ..d.clone() });
                        }
                    }
                }
                self.opt.fund.insert(key, FundSlot { at: now, blob: Some(b), err: String::new() });
            }
            Err(e) => {
                self.opt.fund_inflight.remove(&key);
                let slot = match self.opt.fund.remove(&key) {
                    Some(o) if o.blob.is_some() => FundSlot { err: "stale".into(), ..o },
                    _ => FundSlot { at: now, blob: None, err: if e.is_empty() { "no data".into() } else { e } },
                };
                self.opt.fund.insert(key, slot);
            }
        }
    }

    fn send_chain(&mut self, date: Option<NaiveDate>) {
        let Some(r) = &self.research else { return };
        let (sym, spot) = (r.symbol.clone(), self.opt_spot(r.sec));
        let Some(l) = &self.live else { return };
        if self.opt.inflight.insert((sym.clone(), date)) {
            let _ = l.tx.send(Req::Chain(sym, date, spot));
        }
    }

    /// Today for options maths: New York's date live, the local one in demo (demo expiries are local).
    pub fn opt_today(&self) -> NaiveDate {
        if self.demo { chrono::Local::now().date_naive() } else { today_et(Utc::now()) }
    }

    /// Chains a phase 4 screen needs beyond the selected expiry (OVDV's rows, OSA's legs).
    pub fn rv_want(&mut self) {
        let Some(r) = self.research.as_ref() else { return };
        if r.expiries.is_empty() {
            return;
        }
        let want: Vec<usize> = match r.func {
            Func::Ovdv | Func::Cone => crate::ui_rv::ovdv_picks(r, self.opt_today()),
            Func::Osa => crate::ui_rv::osa_expiries(self, r),
            _ => vec![],
        };
        for i in want {
            self.want_chain(i);
        }
    }

    fn got_expiries(&mut self, ex: Vec<NaiveDate>, err: &str) {
        let today = self.opt_today();
        let Some(r) = self.research.as_mut() else { return };
        if ex.is_empty() {
            // Yahoo's empty answer, or any failure for a listing it never has options for
            let none = matches!(err, "" | "no strikes" | "no options") || crate::resolve::foreign(&r.ysym);
            r.exp_note = if none { NO_OPTIONS.into() } else { "no data".into() };
            if none {
                let (sym, name) = (r.ysym.clone(), self.all[r.sec].name.clone());
                self.want_proxy(&sym, &name);
            }
            return;
        }
        r.exp_i = ex.iter().position(|d| (*d - today).num_days() >= 7).unwrap_or(0);
        r.term_picks = (0..ex.len()).filter(|&i| (ex[i] - today).num_days() <= 400).take(TERM_MAX).collect();
        r.expiries = ex;
        r.exp_note.clear();
        let (exp_i, picks) = (r.exp_i, r.term_picks.clone());
        self.want_chain(exp_i);
        if self.demo {
            for i in picks {
                self.want_chain(i);
            }
        } else {
            let r = self.research.as_ref().unwrap();
            let todo: Vec<NaiveDate> = picks
                .iter()
                .map(|&i| r.expiries[i])
                .filter(|d| {
                    let fresh = self.opt.chains.get(&(r.symbol.clone(), *d)).is_some_and(|s| s.chain.is_some() && s.at.elapsed() < CHAIN_TTL);
                    !fresh && *d != r.expiries[exp_i]
                })
                .collect();
            let (sym, spot) = (r.symbol.clone(), self.opt_spot(r.sec));
            if !todo.is_empty()
                && let Some(l) = &self.live
            {
                for d in &todo {
                    self.opt.inflight.insert((sym.clone(), Some(*d)));
                }
                let _ = l.tx.send(Req::Term(sym, todo, spot));
            }
        }
        self.rv_want();
    }

    pub fn want_chain(&mut self, i: usize) {
        let Some(r) = &self.research else { return };
        let Some(&d) = r.expiries.get(i) else { return };
        let key = (r.symbol.clone(), d);
        if self.opt.chains.get(&key).is_some_and(|s| s.chain.is_some() && s.at.elapsed() < CHAIN_TTL) {
            return;
        }
        if self.demo {
            let s = &self.all[r.sec];
            let spot = if s.last != 0.0 { s.last } else { 100.0 };
            let ch = O::demo_chain(&s.ticker, spot, d, Utc::now());
            self.opt.chains.insert(key, Slot { at: Instant::now(), chain: Some(ch), err: String::new(), fetched: Utc::now() });
            return;
        }
        self.send_chain(Some(d));
    }

    /// A chain (and, for the first request, the expiry list) arrived from the data thread.
    pub fn on_chain(&mut self, sym: String, date: Option<NaiveDate>, res: Result<OptData, String>) {
        self.opt.inflight.remove(&(sym.clone(), date));
        let now = Instant::now();
        let (expiries, got) = match res {
            Ok(od) => (Some(od.expiries), Ok(od.chain)),
            Err(e) => (None, Err(e)),
        };
        if date.is_none() {
            let err = got.as_ref().err().cloned().unwrap_or_default();
            self.opt.expiries.insert(sym.clone(), (now, expiries.clone().filter(|e| !e.is_empty()), err.clone()));
            let mut waiting = false;
            self.each_view(|app| waiting |= app.research.as_ref().is_some_and(|r| r.symbol == sym && r.expiries.is_empty()));
            if waiting {
                // store the nearest chain first so got_expiries sees it as fresh
                if let Ok(ch) = &got {
                    self.store_chain(&sym, ch.expiry, Ok(ch.clone()));
                }
                let ex = expiries.unwrap_or_default();
                self.each_view(|app| {
                    if app.research.as_ref().is_some_and(|r| r.symbol == sym && r.expiries.is_empty()) {
                        app.got_expiries(ex.clone(), &err);
                    }
                });
                return;
            }
        }
        let d = match (&got, date) {
            (_, Some(d)) => d,
            (Ok(ch), None) => ch.expiry,
            (Err(_), None) => return,
        };
        self.store_chain(&sym, d, got);
    }

    fn store_chain(&mut self, sym: &str, d: NaiveDate, got: Result<Chain, String>) {
        let key = (sym.to_string(), d);
        let old = self.opt.chains.remove(&key);
        let now = Instant::now();
        let slot = match (got, old) {
            (Ok(ch), old) => {
                if let Some(Some(o)) = old.as_ref().map(|s| s.chain.as_ref()) {
                    self.each_view(|app| {
                        if let Some(r) = app.research.as_mut()
                            && r.symbol == sym
                            && r.expiries.get(r.exp_i) == Some(&d)
                        {
                            diff(&mut r.flash, o, &ch, now);
                        }
                    });
                }
                Slot { at: now, chain: Some(ch), err: String::new(), fetched: Utc::now() }
            }
            (Err(_), Some(o)) if o.chain.is_some() => Slot { err: "stale".into(), ..o },
            (Err(e), _) => Slot { at: now, chain: None, err: if e == "no strikes" { e } else { "no data".into() }, fetched: Utc::now() },
        };
        self.opt.chains.insert(key, slot);
    }

    /// Re-fetch the selected expiry every minute while the US market is open; never when shut.
    pub fn research_tick(&mut self, now: Instant) {
        if self.demo {
            return;
        }
        self.each_view(|app| app.research_tick_one(now));
    }

    pub(crate) fn etf_move(&mut self, d: i64) {
        let Some(r) = self.research.as_ref() else { return };
        let syms = crate::ui_rv::etf_symbols(self, r);
        if syms.is_empty() {
            return;
        }
        let cur = crate::ui_rv::etf_selected(self, r);
        let i = syms.iter().position(|s| *s == cur).unwrap_or(0) as i64;
        let j = (i + d).clamp(0, syms.len() as i64 - 1) as usize;
        self.research.as_mut().unwrap().etf_sel = syms[j].clone();
        self.etf_want_holdings();
    }

    fn research_tick_one(&mut self, now: Instant) {
        if self.research.as_ref().is_some_and(|r| matches!(r.func, Func::Etf | Func::Adr | Func::Fvd | Func::Pnl) || r.func.is_market()) {
            return self.fund_load(); // refetches only what is older than its TTL
        }
        let Some(r) = self.research.as_mut() else { return };
        if now < r.next_refresh {
            return;
        }
        r.next_refresh = now + REFRESH;
        if r.expiries.is_empty() || !crate::ui::market_status(Utc::now()).0 {
            return;
        }
        let d = r.expiries[r.exp_i];
        self.send_chain(Some(d));
    }

    pub(crate) fn set_expiry(&mut self, d: i32) {
        if self.research.as_ref().is_some_and(|r| r.func == Func::Pnl) {
            let n = crate::ui_pnl::counts(self).0;
            return crate::ui_pnl::move_day(self.research.as_mut().unwrap(), n, d as i64);
        }
        let Some(r) = self.research.as_mut() else { return };
        if r.expiries.is_empty() {
            return;
        }
        r.exp_i = (r.exp_i as i32 + d).clamp(0, r.expiries.len() as i32 - 1) as usize;
        if r.func == Func::Omon {
            r.cursor_k = None; // new expiry: back to ATM
        }
        r.fwd_top = None;
        let i = r.exp_i;
        self.want_chain(i);
    }

    pub(crate) fn move_strike(&mut self, d: i32) {
        let Some(r) = self.research.as_ref() else { return };
        let Some(ch) = r.chain(&self.opt, r.exp_i).0 else { return };
        if ch.rows.is_empty() {
            return;
        }
        let i = (r.index(ch) as i32 + d).clamp(0, ch.rows.len() as i32 - 1) as usize;
        let k = ch.rows[i].strike;
        self.research.as_mut().unwrap().cursor_k = Some(k);
    }

    fn toggle_compare(&mut self) {
        let Some(r) = self.research.as_mut() else { return };
        if r.compare.is_some() || r.expiries.is_empty() {
            r.compare = None;
            return;
        }
        let cur = r.expiries[r.exp_i];
        r.compare = r
            .expiries
            .iter()
            .position(|d| (*d - cur).num_days() >= 25)
            .or(if r.exp_i > 0 { Some(r.exp_i - 1) } else { None });
        if let Some(c) = r.compare {
            self.want_chain(c);
        }
    }

    /// Keys while a research screen is up and the command line is not focused. True when handled.
    pub fn research_key(&mut self, k: KeyEvent) -> bool {
        let today = self.opt_today();
        let pnl_n = if self.research.as_ref().is_some_and(|r| r.func == Func::Pnl) { crate::ui_pnl::counts(self) } else { (0, 0) };
        let Some(r) = self.research.as_mut() else { return false };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let func = r.func;
        if func == Func::Osa && r.osa_edit {
            match k.code {
                KeyCode::Esc => r.osa_edit = false,
                KeyCode::Enter => {
                    r.osa_text = Some(r.osa_input.trim().to_uppercase());
                    r.osa_edit = false;
                    self.rv_want();
                }
                KeyCode::Backspace => {
                    r.osa_input.pop();
                }
                KeyCode::Char('u') if ctrl => r.osa_input.clear(),
                KeyCode::Char(c) if !ctrl => r.osa_input.push(c),
                _ => {}
            }
            return true;
        }
        if func.is_market() && self.mkt_key(k) {
            return true;
        }
        let Some(r) = self.research.as_mut() else { return true };
        let omon = func == Func::Omon;
        let skew = func == Func::Skew;
        let data = !func.is_options();
        let fwd = func == Func::Fwd;
        let fwd_move = |r: &mut Research, d: i64| r.fwd_top = Some((r.fwd_top.unwrap_or(r.fwd_auto.get()) as i64 + d).max(0) as usize);
        match k.code {
            KeyCode::Esc if omon && r.explain.is_some() => r.explain = None,
            KeyCode::Esc => {
                self.research = None;
                self.focus_list();
            }
            KeyCode::Tab | KeyCode::BackTab => {
                r.func = func.swap();
                self.research_activate();
            }
            KeyCode::Char('[') if func.is_options() => self.set_expiry(-1),
            KeyCode::Char(']') if func.is_options() => self.set_expiry(1),
            KeyCode::Char('[') if func == Func::Fa => r.fa_stmt = (r.fa_stmt + 2) % 3,
            KeyCode::Char(']') if func == Func::Fa => r.fa_stmt = (r.fa_stmt + 1) % 3,
            KeyCode::Char('p') if func == Func::Fa && !ctrl => {
                r.fa_quarterly = !r.fa_quarterly;
                self.fund_load();
            }
            KeyCode::Char('?') if omon => {
                r.explain = if r.explain.is_some() { None } else { r.card_keys.borrow().first().copied().or(Some("delta")) };
            }
            KeyCode::Left | KeyCode::Right if omon && !ctrl && r.explain.is_some() => {
                let keys = r.card_keys.borrow();
                let i = keys.iter().position(|k| Some(*k) == r.explain).unwrap_or(0) as i32;
                let d = if k.code == KeyCode::Left { -1 } else { 1 };
                let n = keys.len().max(1) as i32;
                let next = keys.get(((i + d).rem_euclid(n)) as usize).copied();
                drop(keys);
                r.explain = next.or(r.explain);
            }
            KeyCode::Up | KeyCode::Char('k') if omon && !ctrl => self.move_strike(-1),
            KeyCode::Down | KeyCode::Char('j') if omon && !ctrl => self.move_strike(1),
            KeyCode::PageUp if omon => self.move_strike(-10),
            KeyCode::PageDown if omon => self.move_strike(10),
            KeyCode::Home | KeyCode::Char('0') if omon => r.cursor_k = None,
            KeyCode::Up | KeyCode::Char('k') if fwd && !ctrl => fwd_move(r, -1),
            KeyCode::Down | KeyCode::Char('j') if fwd && !ctrl => fwd_move(r, 1),
            KeyCode::PageUp if fwd => fwd_move(r, -10),
            KeyCode::PageDown if fwd => fwd_move(r, 10),
            KeyCode::Home | KeyCode::Char('0') if fwd => r.fwd_top = None,
            KeyCode::Up | KeyCode::Char('k') if func == Func::Ovdv && !ctrl => r.ovdv_row = r.ovdv_row.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if func == Func::Ovdv && !ctrl => {
                let n = crate::ui_rv::ovdv_picks(r, today).len();
                r.ovdv_row = (r.ovdv_row + 1).min(n.saturating_sub(1));
            }
            KeyCode::Char('m') if func == Func::Ovdv && !ctrl => r.ovdv_delta = !r.ovdv_delta,
            KeyCode::Left | KeyCode::Up | KeyCode::Char('h') | KeyCode::Char('k') if func == Func::Cone && !ctrl => crate::ui_rv::cone_move(r, today, -1),
            KeyCode::Right | KeyCode::Down | KeyCode::Char('l') | KeyCode::Char('j') if func == Func::Cone && !ctrl => crate::ui_rv::cone_move(r, today, 1),
            KeyCode::Char('t') if func == Func::Osa && !ctrl => r.osa_h = (r.osa_h + 1) % 3,
            KeyCode::Left | KeyCode::Char('h') if func == Func::Pnl && !ctrl => crate::ui_pnl::move_day(r, pnl_n.0, -1),
            KeyCode::Right | KeyCode::Char('l') if func == Func::Pnl && !ctrl => crate::ui_pnl::move_day(r, pnl_n.0, 1),
            KeyCode::Up | KeyCode::Char('k') if func == Func::Pnl && !ctrl => r.pnl_leg = r.pnl_leg.min(pnl_n.1.saturating_sub(1)).saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if func == Func::Pnl && !ctrl => r.pnl_leg = (r.pnl_leg + 1).min(pnl_n.1.saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') if func == Func::Adr && !ctrl => {
                let r = self.research.as_mut().unwrap();
                r.adr_cur = r.adr_cur.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') if func == Func::Adr && !ctrl => {
                let r = self.research.as_mut().unwrap();
                r.adr_cur = (r.adr_cur + 1).min(crate::rvdata::ADR_PAIRS.len() - 1);
            }
            KeyCode::Up | KeyCode::Char('k') if func == Func::Fvd && !ctrl => {
                let r = self.research.as_mut().unwrap();
                r.fvd_cur = r.fvd_cur.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') if func == Func::Fvd && !ctrl => {
                let r = self.research.as_mut().unwrap();
                r.fvd_cur = (r.fvd_cur + 1).min(crate::rvdata::FVD_ROWS.len() - 1);
            }
            KeyCode::Up | KeyCode::Char('k') if func == Func::Etf && !ctrl => self.etf_move(-1),
            KeyCode::Down | KeyCode::Char('j') if func == Func::Etf && !ctrl => self.etf_move(1),
            KeyCode::Up | KeyCode::Char('k') if func == Func::Em && !ctrl => r.em_cal = r.em_cal.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if func == Func::Em && !ctrl => {
                let n = crate::ui_rv::em_calendar(self).len();
                let r = self.research.as_mut().unwrap();
                r.em_cal = (r.em_cal + 1).min(n.saturating_sub(1));
            }
            KeyCode::Enter if func == Func::Em => {
                let rows = crate::ui_rv::em_calendar(self);
                if let Some(row) = rows.get(self.research.as_ref().unwrap().em_cal) {
                    let cmd = format!("{} EM", row.sym);
                    self.run_command(&cmd, false);
                }
            }
            KeyCode::Char('e') if func == Func::Osa && !ctrl => {
                if r.osa_input.is_empty() {
                    let today = self.opt_today();
                    let t = crate::ui_rv::osa_text(&self.opt, self.research.as_ref().unwrap(), today);
                    self.research.as_mut().unwrap().osa_input = t;
                }
                self.research.as_mut().unwrap().osa_edit = true;
            }
            KeyCode::Char('m') if skew && !ctrl => r.moneyness = !r.moneyness,
            KeyCode::Char('c') if skew && !ctrl => self.toggle_compare(),
            KeyCode::Up | KeyCode::Char('k') if func == Func::Fa && !ctrl => r.fa_sel = r.fa_sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if func == Func::Fa && !ctrl => r.fa_sel += 1, // clamped when drawn
            KeyCode::Up | KeyCode::Char('k') if data && !ctrl => r.top = r.top.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if data && !ctrl => r.top += 1,
            KeyCode::PageUp if data => r.top = r.top.saturating_sub(10),
            KeyCode::PageDown if data => r.top += 10,
            KeyCode::Home | KeyCode::Char('0') if data => r.top = 0,
            KeyCode::Char('/') => self.focus = Focus::Cmd,
            KeyCode::Char('?') => return false,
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

/// Mark bid/ask cells that moved between two snapshots of the same expiry.
fn diff(flash: &mut Flash, old: &Chain, new: &Chain, now: Instant) {
    let prev: HashMap<u64, &O::Row> = old.rows.iter().map(|r| (r.strike.to_bits(), r)).collect();
    for r in &new.rows {
        let Some(o) = prev.get(&r.strike.to_bits()) else { continue };
        for call in [true, false] {
            let (Some(a), Some(b)) = (o.leg(call), r.leg(call)) else { continue };
            for (bid, va, vb) in [(true, a.bid, b.bid), (false, a.ask, b.ask)] {
                if let (Some(va), Some(vb)) = (va.filter(|v| *v != 0.0), vb.filter(|v| *v != 0.0))
                    && va != vb
                {
                    flash.insert((r.strike.to_bits(), call, bid), (now, if vb > va { 1 } else { -1 }));
                }
            }
        }
    }
}
