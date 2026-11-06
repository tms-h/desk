//! Live mode: what to ask the data thread for, and how answers land in the app state.
use crate::app::{App, Modal};
use crate::live::{self, Hit, Req, Resp};
use crate::model::*;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

pub const MARKET: &str = "__market__";

pub struct Live {
    pub tx: tokio::sync::mpsc::UnboundedSender<Req>,
    pub quotes_at: Option<Instant>,
    pub quote_err: String,
    pub btc_live: bool,
    pub hist_at: HashMap<(String, Tf), Instant>,
    pub hist_inflight: HashSet<(String, Tf)>,
    pub hist_note: HashMap<(String, Tf), String>,
    pub news: HashMap<String, (Instant, Vec<NewsItem>)>,
    pub news_inflight: HashSet<String>,
    pub news_err: HashMap<String, String>,
    pub search: HashMap<String, Vec<Hit>>,
    pub search_inflight: HashSet<String>,
    pub search_failed: HashSet<String>,
    pub names: HashMap<String, String>,
    pub search_due: Option<(String, Instant)>,
    /// What a typed name or exchange code resolved to (`SKHYNIX` -> 000660.KS), this session.
    pub resolved: HashMap<String, Hit>,
    /// The command waiting on a lookup: (key, the rest of the command).
    pub pending: Option<(String, String)>,
    pub next_quotes: Instant,
    pub next_market_news: Instant,
    pub quotes_inflight: bool,
    pub cfg_portfolio: Vec<(String, f64, f64)>,
    pub cfg_source: String,
    /// Next Portfolio holdings read (moomoo first, the config list as the fallback).
    pub holdings_next: Instant,
    pub holdings_inflight: bool,
}

/// How often the Portfolio panel re-reads the moomoo account.
pub const HOLDINGS_EVERY: Duration = Duration::from_secs(300);

/// Currency → the Yahoo line quoted as AUD per… inverse (AUDUSD=X = USD per AUD).
pub const PORT_FX: [(&str, &str); 2] = [("USD", "AUDUSD=X"), ("HKD", "AUDHKD=X")];

pub fn display_code(sym: &str) -> String {
    sym.split('.').next().unwrap_or(sym).to_uppercase()
}

fn resolve_key(tok: &str, exch: Option<&str>) -> String {
    match exch {
        Some(e) => format!("{tok} {e}"),
        None => tok.to_string(),
    }
}

/// One Yahoo quote onto a security.
fn apply_quote(s: &mut Security, qt: &live::Quote, btc_live: bool) {
    if !(s.ticker == "BTC" && btc_live) {
        s.last = qt.last;
        s.chg_pct = if qt.prev != 0.0 { (qt.last / qt.prev - 1.0) * 100.0 } else { 0.0 };
    }
    s.volume = qt.volume;
    s.lo52 = qt.lo52;
    s.hi52 = qt.hi52;
    if qt.fresh.is_some() {
        s.fresh = qt.fresh.clone();
    }
    if s.kind == Kind::Equity {
        if !qt.name.is_empty() && (s.name == s.ticker || s.name.is_empty()) {
            s.name = qt.name.clone();
        }
        if !qt.exchange.is_empty() && s.exchange != "ASX" {
            s.exchange = qt.exchange.clone();
        }
        s.mkt_cap = qt.mkt_cap;
        s.pe = qt.pe;
        s.avg_volume = qt.avg_volume;
    }
    s.has_quote = true;
    if let Some(l) = s.series[0].last_mut() {
        *l = s.last;
    }
}

fn equity(sym: &str) -> Security {
    let code = display_code(sym);
    let mut s = Security::new(&code, &code, Kind::Equity);
    s.yahoo = sym.to_uppercase();
    s.has_quote = false;
    if sym.ends_with(".AX") {
        s.exchange = "ASX".into();
    }
    s
}

impl App {
    pub fn new_live(w: u16, h: u16, tx: tokio::sync::mpsc::UnboundedSender<Req>) -> App {
        let cfg = live::load_config();
        let mut all: Vec<Security> = cfg.watchlist.iter().map(|s| equity(s)).collect();
        let watch: Vec<usize> = (0..all.len()).collect();
        let n = all.len();
        for &(code, name, _, _, dec, label, _, yahoo) in crate::demo::INDICES {
            let mut s = Security::new(code, name, Kind::Index);
            s.exchange = "INDEX".into();
            s.fmt = PxFmt(dec);
            s.sector = label.into();
            s.yahoo = yahoo.into();
            s.has_quote = false;
            all.push(s);
        }
        let idx: Vec<usize> = (n..all.len()).collect();
        // until the first holdings read lands (moomoo, else this same list), the config list shows
        let portfolio: Vec<Position> = cfg.portfolio.iter().map(|(t, q, a)| Position::from_holding(&crate::holdings::holding_from_config(t, *q, *a))).collect();
        // hidden FX lines: the panel's TOTAL converts USD and HKD rows to AUD
        for y in portfolio.iter().map(|p| p.ysym.clone()).chain(PORT_FX.iter().map(|(_, s)| s.to_string())) {
            if !all.iter().any(|s| s.yahoo.eq_ignore_ascii_case(&y)) {
                all.push(equity(&y));
            }
        }
        let now = Instant::now();
        let live = Live {
            tx,
            quotes_at: None,
            quote_err: String::new(),
            btc_live: false,
            hist_at: HashMap::new(),
            hist_inflight: HashSet::new(),
            hist_note: HashMap::new(),
            news: HashMap::new(),
            news_inflight: HashSet::new(),
            news_err: HashMap::new(),
            search: HashMap::new(),
            search_inflight: HashSet::new(),
            search_failed: HashSet::new(),
            names: HashMap::new(),
            search_due: None,
            resolved: HashMap::new(),
            pending: None,
            next_quotes: now,
            next_market_news: now,
            quotes_inflight: false,
            cfg_portfolio: cfg.portfolio.clone(),
            cfg_source: cfg.source,
            holdings_next: now,
            holdings_inflight: false,
        };
        let mut app = App::base(w, h, all, watch, idx, false, portfolio, vec![]);
        app.live = Some(live);
        app.want_holdings(Instant::now());
        app.refresh_quotes();
        app.want_news(MARKET, false);
        app.load_security(0);
        app.focus_list();
        app
    }

    fn send(&self, r: Req) {
        if let Some(l) = &self.live {
            let _ = l.tx.send(r);
        }
    }

    /// Ask for the Portfolio holdings when due (startup, then every 5 minutes), off the UI thread.
    pub fn want_holdings(&mut self, now: Instant) {
        let Some(l) = self.live.as_mut() else { return };
        if l.holdings_inflight || now < l.holdings_next {
            return;
        }
        l.holdings_inflight = true;
        l.holdings_next = now + HOLDINGS_EVERY;
        let _ = l.tx.send(Req::Holdings(l.cfg_portfolio.clone()));
    }

    /// A holdings read landed: every holding that has a price line (options stay in PNL) replaces
    /// the panel's rows; new Yahoo symbols join `all` and get quoted.
    pub fn on_holdings(&mut self, src: crate::holdings::Source, hs: Vec<crate::holdings::Holding>) {
        if let Some(l) = self.live.as_mut() {
            l.holdings_inflight = false;
        }
        self.port_src = Some((src.chip(), src.is_moomoo()));
        let rows: Vec<Position> = hs.iter().filter(|h| !h.option && h.qty.abs() > 1e-12).map(Position::from_holding).collect();
        let mut added = false;
        for p in &rows {
            if self.find_yahoo(&p.ysym).is_none() {
                self.all.push(equity(&p.ysym));
                added = true;
            }
        }
        let keep = self.portfolio.get(self.pl.cursor).map(|p| p.ysym.clone());
        self.portfolio = rows;
        self.pl.cursor = keep.and_then(|y| self.portfolio.iter().position(|p| p.ysym == y)).unwrap_or(0);
        self.sort_portfolio();
        if added {
            if let Some(l) = self.live.as_mut() {
                l.quotes_inflight = false; // the new lines need quotes now, not in a minute
            }
            self.refresh_quotes();
        }
    }

    pub fn refresh_quotes(&mut self) {
        let syms: Vec<String> = self.all.iter().filter(|s| !s.yahoo.is_empty()).map(|s| s.yahoo.clone()).collect();
        let Some(l) = self.live.as_mut() else { return };
        if l.quotes_inflight {
            return;
        }
        l.quotes_inflight = true;
        l.next_quotes = Instant::now() + Duration::from_secs(60);
        let _ = l.tx.send(Req::Quotes(syms));
    }

    pub fn want_history(&mut self, i: usize, tf: Tf) {
        if self.all[i].ex.is_some() {
            return self.expr_want_history(i, tf);
        }
        let sym = self.all[i].yahoo.clone();
        let Some(l) = self.live.as_mut() else { return };
        let key = (sym.clone(), tf);
        let fresh = if matches!(tf, Tf::D1 | Tf::D5) { 120 } else { 1800 };
        if l.hist_inflight.contains(&key) || l.hist_at.get(&key).is_some_and(|t| t.elapsed().as_secs() < fresh) {
            return;
        }
        l.hist_inflight.insert(key);
        let _ = l.tx.send(Req::History(sym, tf));
    }

    pub fn want_info(&mut self, i: usize) {
        if self.live.is_none() || self.all[i].kind != Kind::Equity || self.all[i].info_loaded {
            return;
        }
        self.all[i].info_loaded = true;
        self.send(Req::Info(self.all[i].yahoo.clone()));
    }

    pub fn news_key(&self, i: usize) -> String {
        if let Some(e) = &self.all[i].ex {
            return e.legs.first().map(|(_, li)| self.news_key(*li)).unwrap_or_else(|| MARKET.into());
        }
        let s = &self.all[i];
        if s.kind == Kind::Equity || ["BTC", "WTI", "XAU", "AUDUSD", "NKY", "HSI", "AS51"].contains(&s.ticker.as_str()) {
            s.yahoo.clone()
        } else {
            MARKET.into()
        }
    }

    pub fn want_news(&mut self, key: &str, force: bool) {
        let sec = self.all.iter().find(|s| s.yahoo == key).map(|s| (s.ticker.clone(), s.name.clone()));
        let Some(l) = self.live.as_mut() else { return };
        let stale = l.news.get(key).is_none_or(|(t, _)| t.elapsed().as_secs() >= 300);
        if l.news_inflight.contains(key) || !(stale || force) {
            return;
        }
        l.news_inflight.insert(key.to_string());
        let req = if key == MARKET {
            l.next_market_news = Instant::now() + Duration::from_secs(300);
            Req::News(key.into(), None, String::new(), String::new())
        } else {
            let (code, name) = sec.unwrap_or_default();
            Req::News(key.into(), Some(key.into()), code, name)
        };
        let _ = l.tx.send(req);
    }

    /// Called from load_security in live mode.
    pub fn live_load(&mut self, i: usize) {
        self.want_history(i, self.tf);
        self.want_info(i);
        let key = self.news_key(i);
        self.news = self.live.as_ref().and_then(|l| l.news.get(&key)).map(|(_, v)| v.clone()).unwrap_or_default();
        self.want_news(&key, false);
        self.notes();
    }

    pub fn show_top_news(&mut self) {
        self.news = self.live.as_ref().and_then(|l| l.news.get(MARKET)).map(|(_, v)| v.clone()).unwrap_or_default();
        self.want_news(MARKET, false);
        self.notes();
    }

    /// Dim status notes in panel borders: loading / no data / stale.
    pub fn notes(&mut self) {
        let Some(l) = self.live.as_ref() else { return };
        let s = &self.all[self.sel];
        let key = (if s.ex.is_some() { s.ticker.clone() } else { s.yahoo.clone() }, self.tf);
        let mut note = l.hist_note.get(&key).cloned().unwrap_or_default();
        let inflight = match &s.ex {
            Some(e) => e.legs.iter().any(|(_, li)| l.hist_inflight.contains(&(self.all[*li].yahoo.clone(), self.tf))),
            None => l.hist_inflight.contains(&key),
        };
        if note.is_empty() && inflight && s.series[self.tf.idx()].len() < 2 {
            note = "loading…".into();
        }
        if l.quotes_at.is_some_and(|t| t.elapsed().as_secs() > 300) {
            note = if note.is_empty() { "stale".into() } else { format!("{note} · stale") };
        }
        let nkey = if self.news_top_mode { MARKET.to_string() } else { self.news_key(self.sel) };
        let mut nnote = String::new();
        if !l.news.contains_key(&nkey) {
            if l.news_inflight.contains(&nkey) {
                nnote = "loading…".into();
            } else if let Some(e) = l.news_err.get(&nkey)
                && e != "no headlines"
            {
                nnote = "no feed".into();
            }
        }
        self.news_empty = if nnote == "loading…" {
            "loading headlines…".into()
        } else if nkey == MARKET {
            "no recent market news".into()
        } else {
            "no recent company news".into()
        };
        self.watch_note = if l.quotes_at.is_some() {
            String::new()
        } else if !l.quote_err.is_empty() {
            "no data".into()
        } else {
            "loading…".into()
        };
        self.chart_note = note;
        self.news_note = nnote;
    }

    /// Timers: periodic quotes and market news, debounced search. Returns true when something changed.
    pub fn live_tick(&mut self, now: Instant) -> bool {
        let Some(l) = self.live.as_ref() else { return false };
        let (q, n) = (now >= l.next_quotes, now >= l.next_market_news);
        let due = l.search_due.as_ref().filter(|(_, t)| now >= *t).map(|(q, _)| q.clone());
        if q {
            self.refresh_quotes();
        }
        if n {
            self.want_news(MARKET, true);
        }
        if now >= self.eco_next_fetch {
            self.eco_next_fetch = now + crate::eco::FRESH;
            self.send(Req::Eco(false));
        }
        if now >= self.eco_next_build {
            self.eco_next_build = now + std::time::Duration::from_secs(60); // move the "now" line along
            self.eco_rebuild();
        }
        self.want_holdings(now);
        if let Some(qs) = due {
            let l = self.live.as_mut().unwrap();
            l.search_due = None;
            if !l.search.contains_key(&qs) && !l.search_inflight.contains(&qs) {
                l.search_inflight.insert(qs.clone());
                let _ = l.tx.send(Req::Search(qs));
            }
        }
        self.notes();
        true
    }

    pub fn eco_rebuild(&mut self) {
        if self.demo {
            return;
        }
        let now = chrono::Local::now();
        self.eco_rows = self.eco_items.as_ref().map(|it| crate::eco::rows(it, now, &chrono::Local, 0, 3)).unwrap_or_default();
        if self.eco_items.is_none() && self.eco_status != "loading" {
            self.eco_status = "no data".into();
        }
    }

    /// " · this week" and friends, for the ECO panel and modal titles.
    pub fn eco_label(&self) -> &'static str {
        if self.demo {
            return " · sample data";
        }
        match self.eco_status.as_str() {
            "" => " · this week",
            "stale" => " · stale",
            "no data" => " · no data",
            "loading" => " · loading",
            _ => "",
        }
    }

    pub fn search_cache(&self, q: &str) -> Option<&Vec<Hit>> {
        self.live.as_ref()?.search.get(&q.trim().to_uppercase())
    }

    pub fn search_pending(&self, q: &str) -> bool {
        let k = q.trim().to_uppercase();
        self.live.as_ref().is_some_and(|l| !l.search.contains_key(&k) && !l.search_failed.contains(&k))
    }

    /// Ask for a Yahoo search 250ms after the last keystroke.
    pub fn want_search(&mut self, q: &str) {
        let k = q.trim().to_uppercase();
        let Some(l) = self.live.as_mut() else { return };
        if k.is_empty() || l.search.contains_key(&k) || l.search_inflight.contains(&k) {
            return;
        }
        l.search_failed.remove(&k);
        l.search_due = Some((k, Instant::now() + Duration::from_millis(250)));
    }

    pub fn code_for(&self, symbol: &str) -> String {
        let sym = symbol.to_uppercase();
        if let Some(s) = self.all.iter().find(|s| s.yahoo.to_uppercase() == sym) {
            return s.ticker.clone();
        }
        let code = display_code(&sym);
        match self.all.iter().find(|s| s.ticker == code) {
            Some(t) if t.yahoo.to_uppercase() != sym => sym,
            _ => code,
        }
    }

    pub fn looks_like_symbol(&self, tok: &str) -> bool {
        if self.live.is_none() || crate::app::is_func(tok) || Tf::parse(tok).is_some() {
            return false;
        }
        let mut c = tok.chars();
        let Some(first) = c.next() else { return false };
        (first.is_ascii_uppercase() || first.is_ascii_digit() || first == '^')
            && tok.len() <= 15
            && c.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ".-=^".contains(ch))
    }

    /// A typed token (and Bloomberg exchange code) that needs no network: a symbol a search already
    /// returned, an earlier resolution, or a clean name match in the cached search.
    pub fn resolve_symbol(&mut self, tok: &str, exch: Option<&str>) -> Option<usize> {
        use crate::resolve as rs;
        let cand = match exch {
            Some(e) => rs::to_yahoo(tok, e)?,
            None => tok.to_string(),
        };
        let key = resolve_key(tok, exch);
        let l = self.live.as_ref()?;
        if l.names.contains_key(&cand) {
            return Some(self.ensure_security(&cand));
        }
        if let Some(h) = l.resolved.get(&key).cloned() {
            return Some(self.ensure_hit(&h, None));
        }
        // only a home listing is final from the cache; anything else asks for the home search
        let hit = self.search_cache(tok).and_then(|hits| rs::pick(tok, hits, exch.and_then(rs::suffix))).filter(|h| rs::tier(h) == 0)?;
        Some(self.ensure_hit(&hit, None))
    }

    /// Ask the data thread: the direct quote and a search race, and the direct symbol's chart is
    /// fetched meanwhile, so a valid ticker loads no slower than before. `rest` runs once it lands.
    pub fn resolve_later(&mut self, tok: &str, exch: Option<&str>, rest: String) {
        use crate::resolve as rs;
        let cand = match exch {
            Some(e) => rs::to_yahoo(tok, e),
            None => Some(tok.to_string()),
        };
        let key = resolve_key(tok, exch);
        if let Some(c) = &cand {
            let tf = self.tf;
            let l = self.live.as_mut().unwrap();
            if l.hist_inflight.insert((c.clone(), tf)) {
                let _ = l.tx.send(Req::History(c.clone(), tf));
            }
        }
        let l = self.live.as_mut().unwrap();
        l.pending = Some((key.clone(), rest));
        let _ = l.tx.send(Req::Resolve(key.clone(), cand, tok.to_string(), exch.and_then(rs::suffix).map(String::from)));
        self.flash_msg(format!("{key} …"));
    }

    /// A resolved listing as a loadable security: name, exchange, kind, and the quote when it came along.
    pub fn ensure_hit(&mut self, h: &Hit, q: Option<&live::Quote>) -> usize {
        let i = self.ensure_security(&h.symbol);
        let s = &mut self.all[i];
        if (s.name == s.ticker || s.name.is_empty()) && !h.name.is_empty() {
            s.name = h.name.clone();
        }
        if s.exchange.is_empty() {
            s.exchange = h.exchange.clone();
        }
        if s.kind == Kind::Equity && !self.watch.contains(&i) {
            let sector = match h.kind.to_uppercase().as_str() {
                "INDEX" => "Index",
                "CRYPTOCURRENCY" => "Crypto",
                "FUTURE" => "Commodity",
                "CURRENCY" => "FX",
                _ => "",
            };
            if !sector.is_empty() {
                s.kind = Kind::Index;
                s.sector = sector.into();
            }
        }
        if let Some(q) = q {
            apply_quote(s, q, false);
        }
        i
    }

    /// Any Yahoo symbol becomes a loadable security (chart, news, DES), on or off the watchlist.
    pub fn ensure_security(&mut self, symbol: &str) -> usize {
        let sym = symbol.to_uppercase();
        // a ticker match only counts when it is that listing: BHP (NYSE) is not BHP.AX
        let same = |s: &crate::model::Security| s.yahoo.is_empty() || s.yahoo.to_uppercase() == sym;
        if let Some(i) = self.find_yahoo(&sym).or_else(|| self.find(&sym).filter(|&i| same(&self.all[i]))) {
            return i;
        }
        let code = self.code_for(&sym);
        let mut s = equity(&sym);
        s.ticker = code.clone();
        s.name = self.live.as_ref().and_then(|l| l.names.get(&sym).cloned()).unwrap_or(code);
        self.all.push(s);
        if let Some(l) = self.live.as_mut() {
            l.quotes_inflight = false;
        }
        self.refresh_quotes();
        self.all.len() - 1
    }

    pub fn watch_add(&mut self, i: usize) {
        let s = &self.all[i];
        if self.watch.contains(&i) {
            return self.flash_msg(format!("{} is already on the watchlist", s.ticker));
        }
        if s.kind != Kind::Equity || s.yahoo.is_empty() {
            return self.flash_msg(format!("only stocks and ETFs go on the watchlist ({} is in the market strip)", s.ticker));
        }
        let msg = format!("added {} to the watchlist", s.ticker);
        self.watch.push(i);
        self.save_watch(msg);
    }

    pub fn watch_rm(&mut self, i: usize) {
        let Some(p) = self.watch.iter().position(|&w| w == i) else {
            return self.flash_msg(format!("{} isn't on the watchlist", self.all[i].ticker));
        };
        self.watch.remove(p);
        let msg = format!("removed {} from the watchlist", self.all[i].ticker);
        self.save_watch(msg);
    }

    fn save_watch(&mut self, mut msg: String) {
        if let Some(l) = &self.live {
            let syms: Vec<String> = self.watch.iter().map(|&i| self.all[i].yahoo.clone()).collect();
            match live::save_watchlist(&syms, &l.cfg_portfolio) {
                Ok(p) => msg += &format!(" · saved to {}", p.replace(&std::env::var("HOME").unwrap_or_default(), "~")),
                Err(e) => msg += &format!(" · not saved: {}", e.to_string().chars().take(40).collect::<String>()),
            }
        } else {
            msg += " · demo, not saved";
        }
        self.wl.cursor = self.watch.iter().position(|&w| w == self.sel).unwrap_or(0);
        self.flash_msg(msg);
    }

    // ---------------------------------------------------------------- answers from the data thread

    pub fn on_data(&mut self, r: Resp) {
        match r {
            Resp::Quotes(res) => {
                let btc_live = self.live.as_ref().is_some_and(|l| l.btc_live);
                let l = self.live.as_mut().unwrap();
                l.quotes_inflight = false;
                match res {
                    Ok(q) => {
                        l.quotes_at = Some(Instant::now());
                        l.quote_err.clear();
                        for s in self.all.iter_mut() {
                            if let Some(qt) = q.get(&s.yahoo.to_uppercase()) {
                                apply_quote(s, qt, btc_live);
                            }
                        }
                    }
                    Err(e) => l.quote_err = e,
                }
                self.expr_quotes();
                self.sort_portfolio();
                if !self.alerts.is_empty() {
                    self.check_alerts();
                }
            }
            Resp::Sparks(sp) => {
                for s in self.all.iter_mut() {
                    if let Some(c) = sp.get(&s.yahoo.to_uppercase()) {
                        s.spark = c[c.len().saturating_sub(22)..].to_vec();
                    }
                }
            }
            Resp::History(sym, tf, res) => {
                let l = self.live.as_mut().unwrap();
                let key = (sym.clone(), tf);
                l.hist_inflight.remove(&key);
                l.hist_at.insert(key.clone(), Instant::now());
                match res {
                    Ok((mut p, v, t)) => {
                        l.hist_note.remove(&key);
                        if !self.all.iter().any(|s| s.yahoo == sym) {
                            l.hist_at.remove(&key); // a prefetch that beat its lookup: fetch again once it exists
                        }
                        if let Some(s) = self.all.iter_mut().find(|s| s.yahoo == sym) {
                            if s.has_quote && (tf == Tf::D1 || s.ticker == "BTC") {
                                *p.last_mut().unwrap() = s.last;
                            }
                            s.series[tf.idx()] = p;
                            s.volumes[tf.idx()] = v;
                            s.times[tf.idx()] = t;
                        }
                    }
                    Err(e) => {
                        l.hist_note.insert(key, format!("no data ({e})"));
                    }
                }
                self.expr_on_history(&sym, tf);
            }
            Resp::Info(sym, info) => {
                if let Some(s) = self.all.iter_mut().find(|s| s.yahoo == sym) {
                    match info {
                        Some(inf) => {
                            if !inf.sector.is_empty() {
                                s.sector = inf.sector;
                            }
                            s.summary = inf.summary;
                        }
                        None => s.info_loaded = false, // retry next time it is selected
                    }
                }
            }
            Resp::News(key, res) => {
                let l = self.live.as_mut().unwrap();
                l.news_inflight.remove(&key);
                let items = match res {
                    Ok(v) if !v.is_empty() => {
                        l.news.insert(key.clone(), (Instant::now(), v.clone()));
                        l.news_err.remove(&key);
                        v
                    }
                    Ok(_) => {
                        l.news_err.insert(key.clone(), "no headlines".into());
                        vec![]
                    }
                    Err(e) => {
                        l.news_err.insert(key.clone(), e);
                        vec![]
                    }
                };
                if key == MARKET && !items.is_empty() {
                    self.top_stories = items.iter().take(12).map(|n| NewsItem { sent: None, ..n.clone() }).collect();
                }
                let showing = if self.news_top_mode { MARKET.to_string() } else { self.news_key(self.sel) };
                if key == showing && !items.is_empty() {
                    self.news = items;
                    self.nl = crate::app::ListState::new();
                }
            }
            Resp::Search(q, hits) => {
                let l = self.live.as_mut().unwrap();
                l.search_inflight.remove(&q);
                match hits {
                    Some(h) => {
                        for x in &h {
                            l.names.entry(x.symbol.clone()).or_insert(x.name.clone());
                        }
                        l.search.insert(q.clone(), h);
                    }
                    None => {
                        l.search_failed.insert(q.clone());
                    }
                }
                if self.cmd.trim().to_uppercase() == q {
                    self.update_completions();
                }
                if let Some(Modal::Palette(p)) = &self.modal
                    && p.input.trim().to_uppercase() == q
                {
                    self.palette_search();
                }
            }
            Resp::Resolve(key, res) => {
                let l = self.live.as_mut().unwrap();
                let pending = l.pending.take_if(|p| p.0 == key);
                match res {
                    Ok((h, q)) => {
                        l.names.entry(h.symbol.clone()).or_insert(h.name.clone());
                        l.resolved.insert(key.clone(), h.clone());
                        let searched = q.is_none();
                        let i = self.ensure_hit(&h, q.as_ref());
                        if let Some((_, rest)) = pending {
                            self.load_security(i);
                            self.run_command(if rest.is_empty() { "GP" } else { &rest }, false);
                            if searched {
                                let s = &self.all[i];
                                self.flash_msg(format!("{key} → {} {} · {}", s.ticker, s.market_key(false), s.name));
                            }
                        }
                    }
                    Err(m) => {
                        if pending.is_some() {
                            self.flash_msg(m);
                        }
                    }
                }
            }
            Resp::Btc(c, o) => {
                if let Some(l) = self.live.as_mut() {
                    l.btc_live = true;
                }
                if let Some(s) = self.all.iter_mut().find(|s| s.ticker == "BTC") {
                    s.last = c;
                    s.chg_pct = (c / o - 1.0) * 100.0;
                    s.has_quote = true;
                    if let Some(l) = s.series[0].last_mut() {
                        *l = c;
                    }
                }
            }
            Resp::BtcDown => {
                if let Some(l) = self.live.as_mut() {
                    l.btc_live = false;
                }
            }
            Resp::Chain(sym, date, res) => self.on_chain(sym, date, res),
            Resp::Proxy(sym, p) => self.on_proxy(sym, p),
            Resp::Fund(key, res) => self.on_fund(key, res),
            Resp::Iv30(sym, v) => self.on_iv30(sym, v),
            Resp::Eco(items, status) => {
                self.eco_items = items;
                self.eco_status = status;
                self.eco_rebuild();
            }
            Resp::Moomoo(r) => self.on_moomoo(r),
            Resp::Holdings(src, h) => self.on_holdings(src, h),
        }
        self.notes();
    }
}
