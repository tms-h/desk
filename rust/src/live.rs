//! Live data: Yahoo (quotes, history, info, search, options) through a Chrome-fingerprinted client,
//! RSS news, and the Binance BTC websocket. Everything runs on a background tokio runtime and reports
//! back over the UI channel; the render path never touches the network.
use crate::model::{NewsItem, Tf};
use crate::options::{self, Chain};
use crate::fund;
use crate::research::Func;
use crate::Msg;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{mpsc, Arc, LazyLock};
use std::time::Duration;
use tokio::sync::Mutex;


#[derive(Clone, Debug, Default)]
pub struct Quote {
    pub last: f64,
    pub prev: f64,
    pub volume: f64,
    pub lo52: Option<f64>,
    pub hi52: Option<f64>,
    pub name: String,
    pub exchange: String,
    pub mkt_cap: f64,
    pub pe: f64,
    pub avg_volume: f64,
    pub kind: String,
    pub fresh: Option<crate::model::Fresh>,
}

#[derive(Clone, Debug)]
pub struct Info {
    pub sector: String,
    pub summary: String,
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub symbol: String,
    pub name: String,
    pub exchange: String,
    pub kind: String,
    /// Yahoo's exchange code (KSC, NMS, LUX…): how primary the listing is.
    pub exch: String,
    /// Yahoo's short name when it differs ("SamsungElec"): typed names match either.
    pub alt: String,
}

pub type Series = (Vec<f64>, Vec<f64>, Vec<NaiveDateTime>);

pub enum Req {
    Quotes(Vec<String>),
    History(String, Tf),
    Info(String),
    /// key, yahoo symbol (None = market headlines), display code, name
    News(String, Option<String>, String, String),
    Search(String),
    /// What the trader typed (the key), a symbol to try directly, the text to search, the Yahoo
    /// suffix a Bloomberg exchange code asked for.
    Resolve(String, Option<String>, String, Option<String>),
    /// options symbol, expiry (None = Yahoo's nearest, which also lists the expiries), spot override
    Chain(String, Option<NaiveDate>, Option<f64>),
    /// A foreign stock with no options (Yahoo symbol, company name): find its US line that has them.
    Proxy(String, String),
    /// Several expiries one after another (the term structure), so Yahoo sees one request at a time.
    Term(String, Vec<NaiveDate>, Option<f64>),
    /// Research data: key, function, Yahoo symbol, quarterly (FA)
    Fund(String, Func, String, bool),
    /// ALRT IV30: rule symbol, Yahoo options symbol
    Iv30(String, String),
    /// The ForexFactory week (true = skip the disk cache)
    Eco(bool),
    /// Read the moomoo positions from OpenD (read-only; runs on a blocking thread with timeouts).
    Moomoo(std::net::SocketAddr),
    /// The Portfolio panel's holdings: moomoo first, this config list as the fallback.
    Holdings(Vec<(String, f64, f64)>),
}

/// One options response: every listed expiry plus the chain for the requested one.
pub struct OptData {
    pub expiries: Vec<NaiveDate>,
    pub chain: Chain,
}

pub enum Resp {
    Quotes(Result<HashMap<String, Quote>, String>),
    Sparks(HashMap<String, Vec<f64>>),
    History(String, Tf, Result<Series, String>),
    Info(String, Option<Info>),
    News(String, Result<Vec<NewsItem>, String>),
    Search(String, Option<Vec<Hit>>),
    Resolve(String, Result<(Hit, Option<Quote>), String>),
    Btc(f64, f64),
    BtcDown,
    Chain(String, Option<NaiveDate>, Result<OptData, String>),
    /// A foreign stock's US line with listed options (000660.KS -> SKHY), None when it has none.
    Proxy(String, Option<String>),
    /// May arrive several times per key as parts load (fundamentals first, then chart, peers…).
    Fund(String, Result<fund::Blob, String>),
    Iv30(String, Option<f64>),
    Eco(Option<Vec<Value>>, String),
    Moomoo(Result<crate::moomoo::Synced, crate::moomoo::Fail>),
    Holdings(crate::holdings::Source, Vec<crate::holdings::Holding>),
}

/// Start the data runtime on its own thread. Returns the request sender.
pub fn spawn(ui: mpsc::Sender<Msg>) -> tokio::sync::mpsc::UnboundedSender<Req> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Req>();
    std::thread::Builder::new()
        .name("data".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio");
            rt.block_on(async move {
                let y = match Yahoo::new() {
                    Ok(y) => Arc::new(y),
                    Err(e) => {
                        let _ = ui.send(Msg::Data(Resp::Quotes(Err(format!("http client: {e}")))));
                        return;
                    }
                };
                tokio::spawn(btc_stream(ui.clone()));
                while let Some(req) = rx.recv().await {
                    let (y, ui) = (y.clone(), ui.clone());
                    if let Req::Fund(key, func, sym, q) = req {
                        tokio::spawn(fund_task(y, ui, key, func, sym, q));
                        continue;
                    }
                    if let Req::Quotes(syms) = req {
                        // prices first; the sparklines can follow
                        tokio::spawn(async move {
                            let _ = ui.send(Msg::Data(Resp::Quotes(y.quotes(&syms).await)));
                            let _ = ui.send(Msg::Data(Resp::Sparks(y.sparks(&syms).await)));
                        });
                        continue;
                    }
                    tokio::spawn(async move {
                        for r in handle(&y, req).await {
                            if ui.send(Msg::Data(r)).is_err() {
                                return;
                            }
                        }
                    });
                }
            });
        })
        .expect("data thread");
    tx
}

async fn handle(y: &Yahoo, req: Req) -> Vec<Resp> {
    match req {
        Req::Iv30(key, sym) => vec![Resp::Iv30(key, crate::fund::iv30_now(y, &sym).await)],
        Req::Eco(force) => {
            let (items, status) = crate::eco::fetch(y, force).await;
            vec![Resp::Eco(items, status)]
        }
        Req::Moomoo(addr) => {
            let r = tokio::task::spawn_blocking(move || crate::moomoo::sync(addr)).await;
            vec![Resp::Moomoo(r.unwrap_or_else(|e| Err(crate::moomoo::Fail::Refused(format!("sync crashed: {e}")))))]
        }
        Req::Holdings(cfg) => {
            let fallback = cfg.clone();
            let r = tokio::task::spawn_blocking(move || crate::holdings::load(&cfg)).await;
            let (src, h) = r.unwrap_or_else(|e| crate::holdings::load_from(Some(Err(format!("holdings read crashed: {e}"))), &fallback));
            vec![Resp::Holdings(src, h)]
        }
        Req::Quotes(syms) => {
            let q = y.quotes(&syms).await;
            let mut out = vec![Resp::Quotes(q)];
            out.push(Resp::Sparks(y.sparks(&syms).await));
            out
        }
        Req::History(sym, tf) => {
            let r = y.history(&sym, tf).await;
            vec![Resp::History(sym, tf, r)]
        }
        Req::Info(sym) => {
            let r = y.info(&sym).await.ok();
            vec![Resp::Info(sym, r)]
        }
        Req::News(key, sym, code, name) => {
            let r = fetch_news(&y.http, sym.as_deref(), &code, &name).await;
            vec![Resp::News(key, r)]
        }
        Req::Search(q) => {
            let r = y.search(&q).await.ok();
            vec![Resp::Search(q, r)]
        }
        Req::Resolve(key, cand, query, suffix) => {
            let r = y.resolve(cand.as_deref(), &query, suffix.as_deref()).await;
            vec![Resp::Resolve(key, r)]
        }
        Req::Chain(sym, date, spot) => {
            let r = y.chain_ui(&sym, date, spot).await;
            vec![Resp::Chain(sym, date, r)]
        }
        Req::Fund(..) => vec![],
        Req::Proxy(sym, name) => {
            let p = y.adr(&sym, &name).await;
            vec![Resp::Proxy(sym, p)]
        }
        Req::Term(sym, dates, spot) => {
            let mut out = vec![];
            for d in dates {
                out.push(Resp::Chain(sym.clone(), Some(d), y.chain_ui(&sym, Some(d), spot).await));
            }
            out
        }
    }
}

/// Fetch one research screen's data, sending each part as soon as it lands.
async fn fund_task(y: Arc<Yahoo>, ui: mpsc::Sender<Msg>, key: String, func: Func, sym: String, quarterly: bool) {
    use fund::Blob;
    let send = |r: Result<Blob, String>| {
        let _ = ui.send(Msg::Data(Resp::Fund(key.clone(), r)));
    };
    match func {
        Func::Hivg => {
            let opt = if sym == "^GSPC" { "^SPX".to_string() } else { sym.clone() };
            let daily = match fund::daily(&y, &sym).await {
                Ok(d) => d,
                Err(e) => return send(Err(e)),
            };
            let mut hist = fund::iv_history(&opt);
            if hist.is_empty() {
                hist = fund::iv_history(&sym);
            }
            let mut h = fund::Hivg { daily, iv_hist: hist, iv_now: None, iv_done: false };
            send(Ok(Blob::Hivg(h.clone())));
            h.iv_now = fund::iv30_now(&y, &opt).await;
            h.iv_done = true;
            send(Ok(Blob::Hivg(h)));
        }
        Func::Des => {
            let mut d = match fund::des(&y, &sym).await {
                Ok(d) => d,
                Err(e) => return send(Err(e)),
            };
            send(Ok(Blob::Des(d.clone())));
            d.daily = Some(fund::daily(&y, &sym).await.map(|mut x| {
                let n = x.closes.len().saturating_sub(252);
                x.dates.drain(..n);
                x.closes.drain(..n);
                x
            }).unwrap_or_default());
            send(Ok(Blob::Des(d.clone())));
            let ik = d.text("industryKey").to_string();
            d.peers = Some(fund::peers(&y, &sym, &ik, 4).await);
            send(Ok(Blob::Des(d)));
        }
        Func::Fa => send(fund::fa(&y, &sym, quarterly).await.map(Blob::Fa)),
        Func::Ee => send(fund::ee(&y, &sym).await.map(Blob::Ee)),
        Func::Anr => {
            let mut a = match fund::anr(&y, &sym).await {
                Ok(a) => a,
                Err(e) => return send(Err(e)),
            };
            send(Ok(Blob::Anr(a.clone())));
            a.daily = Some(fund::daily(&y, &sym).await.map(|mut x| {
                let n = x.closes.len().saturating_sub(252);
                x.dates.drain(..n);
                x.closes.drain(..n);
                x
            }).unwrap_or_default());
            send(Ok(Blob::Anr(a)));
        }
        Func::Em => {
            // the watchlist calendar asks for every name at once: a few at a time
            static GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
            let _permit = GATE.acquire().await;
            send(crate::rvdata::em(&y, &sym, None).await.map(Blob::Em));
        }
        Func::Etf if key.starts_with("ETFH:") => send(crate::rvdata::etf_holdings(&y, &sym).await.map(Blob::EtfHold)),
        Func::Etf => {
            let syms: Vec<String> = sym.split(',').map(String::from).collect();
            let snap = crate::rvdata::etf_snapshot(&y, &syms).await;
            send(if snap.is_empty() { Err("no data".into()) } else { Ok(Blob::EtfSnap(snap)) });
        }
        Func::Adr => send(crate::rvdata::adr(&y).await.map(Blob::Adr)),
        Func::Fvd => send(crate::rvdata::fvd(&y).await.map(Blob::Fvd)),
        Func::Gc => crate::market::gc_fetch(&y, &|r| send(r.map(Blob::Gc))).await,
        Func::Wirp => crate::market::wirp_fetch(&y, &|r| send(r.map(Blob::Wirp))).await,
        Func::Eqs | Func::Most => crate::market::uni_fetch(&y, &|r| send(r.map(Blob::Uni))).await,
        Func::Cone => send(fund::daily(&y, &sym).await.map(Blob::Closes)),
        Func::Pnl => send(Ok(Blob::Pnl(crate::pnl::fetch(&y, &sym).await))),
        Func::Omon | Func::Skew | Func::Fwd | Func::Ovdv | Func::Osa => {}
    }
}

// ---------------------------------------------------------------- Yahoo

pub struct Yahoo {
    pub http: wreq::Client,
    crumb: Mutex<Option<String>>,
    rate: Mutex<Option<(std::time::Instant, f64)>>,
    /// 3 years of daily bars per symbol (adjusted and raw closes), fetched once and shared by every
    /// screen that needs daily closes; concurrent askers wait on the one request.
    daily: std::sync::Mutex<HashMap<String, (std::time::Instant, DailyCell)>>,
}

type DailyCell = Arc<tokio::sync::OnceCell<Result<Arc<Value>, String>>>;

/// How long a daily-bar fetch is reused (the research screens' own refresh).
const DAILY_TTL: Duration = Duration::from_secs(1800);

fn f(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}

impl Yahoo {
    pub fn new() -> anyhow::Result<Yahoo> {
        let http = wreq::Client::builder()
            .emulation(wreq_util::Emulation::Chrome147)
            .cookie_store(true)
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Yahoo { http, crumb: Mutex::new(None), rate: Mutex::new(None), daily: Default::default() })
    }

    pub(crate) async fn get_json(&self, url: &str) -> Result<Value, String> {
        let r = self.http.get(url).send().await.map_err(|e| short_err(&e.to_string()))?;
        let st = r.status();
        if !st.is_success() {
            return Err(format!("HTTP {}", st.as_u16()));
        }
        r.json::<Value>().await.map_err(|e| short_err(&e.to_string()))
    }

    /// A page as text (the earnings calendar is only on the HTML site).
    pub(crate) async fn get_text(&self, url: &str) -> Result<String, String> {
        let r = self.http.get(url).send().await.map_err(|e| short_err(&e.to_string()))?;
        let st = r.status();
        if !st.is_success() {
            return Err(format!("HTTP {}", st.as_u16()));
        }
        r.text().await.map_err(|e| short_err(&e.to_string()))
    }

    /// Yahoo's cookie + crumb: a cookie from fc.yahoo.com, then the crumb that goes with it.
    async fn crumb(&self, fresh: bool) -> Result<String, String> {
        let mut g = self.crumb.lock().await;
        if !fresh && let Some(c) = g.as_ref() {
            return Ok(c.clone());
        }
        let _ = self.http.get("https://fc.yahoo.com").send().await;
        let r = self
            .http
            .get("https://query2.finance.yahoo.com/v1/test/getcrumb")
            .send()
            .await
            .map_err(|e| short_err(&e.to_string()))?;
        let t = r.text().await.map_err(|e| short_err(&e.to_string()))?;
        let t = t.trim().to_string();
        if t.is_empty() || t.len() > 40 || t.contains(' ') || t.contains('<') {
            return Err(format!("no crumb ({})", t.chars().take(30).collect::<String>()));
        }
        *g = Some(t.clone());
        Ok(t)
    }

    /// GET a crumbed endpoint; on 401/403 refresh the crumb once.
    pub(crate) async fn get_crumbed(&self, url: &str) -> Result<Value, String> {
        for fresh in [false, true] {
            let c = self.crumb(fresh).await?;
            let sep = if url.contains('?') { '&' } else { '?' };
            match self.get_json(&format!("{url}{sep}crumb={c}")).await {
                Err(e) if !fresh && (e.contains("401") || e.contains("403")) => continue,
                r => return r,
            }
        }
        Err("crumb rejected".into())
    }

    pub async fn quotes(&self, syms: &[String]) -> Result<HashMap<String, Quote>, String> {
        let mut out = HashMap::new();
        let mut err = String::new();
        for chunk in syms.chunks(40) {
            let url = format!("https://query2.finance.yahoo.com/v7/finance/quote?symbols={}", enc(&chunk.join(",")));
            match self.get_crumbed(&url).await {
                Ok(v) => {
                    for q in v["quoteResponse"]["result"].as_array().into_iter().flatten() {
                        let sym = s(&q["symbol"]).to_uppercase();
                        let Some(last) = f(&q["regularMarketPrice"]) else { continue };
                        let prev = f(&q["regularMarketPreviousClose"]).unwrap_or(last);
                        let name = [&q["shortName"], &q["longName"]].iter().map(|v| s(v)).find(|n| !n.is_empty()).unwrap_or_default();
                        out.insert(
                            sym,
                            Quote {
                                last,
                                prev,
                                volume: f(&q["regularMarketVolume"]).unwrap_or(0.0),
                                lo52: f(&q["fiftyTwoWeekLow"]),
                                hi52: f(&q["fiftyTwoWeekHigh"]),
                                name: name.split_whitespace().collect::<Vec<_>>().join(" "),
                                exchange: crate::resolve::exch_label(&s(&q["exchange"]), &s(&q["fullExchangeName"])),
                                mkt_cap: f(&q["marketCap"]).unwrap_or(0.0),
                                pe: f(&q["trailingPE"]).unwrap_or(0.0),
                                avg_volume: f(&q["averageDailyVolume3Month"]).unwrap_or(0.0),
                                kind: s(&q["quoteType"]),
                                fresh: fresh_of(q, last),
                            },
                        );
                    }
                }
                Err(e) => err = e,
            }
        }
        // Fallback for anything the batch missed (or a crumb failure): one daily chart per symbol.
        let missing: Vec<&String> = syms.iter().filter(|s| !out.contains_key(&s.to_uppercase())).collect();
        if !missing.is_empty() {
            let futs = missing.iter().map(|sym| self.quote_from_chart(sym));
            for (sym, q) in missing.iter().zip(futures_util::future::join_all(futs).await) {
                match q {
                    Ok(q) => {
                        out.insert(sym.to_uppercase(), q);
                    }
                    Err(e) => err = e,
                }
            }
        }
        if out.is_empty() { Err(if err.is_empty() { "no data".into() } else { err }) } else { Ok(out) }
    }

    async fn quote_from_chart(&self, sym: &str) -> Result<Quote, String> {
        let v = self.chart(sym, "5d", "1d").await?;
        let m = &v["meta"];
        let closes: Vec<f64> = v["indicators"]["quote"][0]["close"].as_array().into_iter().flatten().filter_map(f).collect();
        let last = f(&m["regularMarketPrice"]).or(closes.last().copied()).ok_or("no price")?;
        let prev = if closes.len() >= 2 { closes[closes.len() - 2] } else { f(&m["chartPreviousClose"]).unwrap_or(last) };
        Ok(Quote {
            last,
            prev,
            volume: f(&m["regularMarketVolume"]).unwrap_or(0.0),
            lo52: f(&m["fiftyTwoWeekLow"]),
            hi52: f(&m["fiftyTwoWeekHigh"]),
            name: [&m["longName"], &m["shortName"]].iter().map(|v| s(v)).find(|n| !n.is_empty()).unwrap_or_default(),
            exchange: crate::resolve::exch_label(&s(&m["exchangeName"]), &s(&m["fullExchangeName"])),
            kind: s(&m["instrumentType"]),
            fresh: m["regularMarketTime"].as_i64().map(|t| crate::model::Fresh {
                state: String::new(),
                time: t,
                delay: 0,
                tz: s(&m["exchangeTimezoneName"]),
                tz_short: s(&m["timezone"]),
                exch: s(&m["exchangeName"]),
                ext: None,
            }),
            ..Default::default()
        })
    }

    /// The shared 3-year daily chart for `sym` (one request per symbol per DAILY_TTL; errors are
    /// not kept, so the next ask retries).
    pub(crate) async fn daily_bars(&self, sym: &str) -> Result<Arc<Value>, String> {
        let cell = {
            let mut m = self.daily.lock().unwrap_or_else(|e| e.into_inner());
            let fresh = m.get(sym).filter(|(at, c)| at.elapsed() < DAILY_TTL && !matches!(c.get(), Some(Err(_))));
            match fresh {
                Some((_, c)) => c.clone(),
                None => {
                    let c: DailyCell = Default::default();
                    m.insert(sym.to_string(), (std::time::Instant::now(), c.clone()));
                    c
                }
            }
        };
        cell.get_or_init(|| async { self.chart(sym, "3y", "1d").await.map(Arc::new) }).await.clone()
    }

    pub(crate) async fn chart(&self, sym: &str, range: &str, interval: &str) -> Result<Value, String> {
        let url = format!("https://query1.finance.yahoo.com/v8/finance/chart/{}?range={range}&interval={interval}", enc(sym));
        let v = self.get_json(&url).await?;
        let r = &v["chart"]["result"][0];
        if r.is_null() {
            let d: String = s(&v["chart"]["error"]["description"]).chars().take(50).collect();
            return Err(if d.is_empty() { "no data".into() } else { d });
        }
        Ok(r.clone())
    }

    /// 1-month daily closes for the watchlist sparklines, 20 symbols per request.
    pub async fn sparks(&self, syms: &[String]) -> HashMap<String, Vec<f64>> {
        let mut out = HashMap::new();
        for chunk in syms.chunks(20) {
            let url = format!(
                "https://query1.finance.yahoo.com/v7/finance/spark?symbols={}&range=1mo&interval=1d",
                enc(&chunk.join(","))
            );
            let Ok(v) = self.get_json(&url).await else { continue };
            // two shapes in the wild: {"spark":{"result":[{symbol, response:[chart]}]}} and {SYM: {close: [...]}}
            if let Some(res) = v["spark"]["result"].as_array() {
                for r in res {
                    let closes: Vec<f64> =
                        r["response"][0]["indicators"]["quote"][0]["close"].as_array().into_iter().flatten().filter_map(f).collect();
                    if closes.len() > 1 {
                        out.insert(s(&r["symbol"]).to_uppercase(), closes);
                    }
                }
            } else if let Some(obj) = v.as_object() {
                for (k, r) in obj {
                    let closes: Vec<f64> = r["close"].as_array().into_iter().flatten().filter_map(f).collect();
                    if closes.len() > 1 {
                        out.insert(k.to_uppercase(), closes);
                    }
                }
            }
        }
        out
    }

    pub async fn history(&self, sym: &str, tf: Tf) -> Result<Series, String> {
        let (range, interval) = match tf {
            Tf::D1 => ("1d", "1m"),
            Tf::D5 => ("5d", "5m"),
            Tf::M1 => ("1mo", "30m"),
            Tf::M6 => ("6mo", "1d"),
            Tf::Y1 => ("1y", "1d"),
        };
        let v = self.chart(sym, range, interval).await?;
        let off = v["meta"]["gmtoffset"].as_i64().unwrap_or(0);
        let ts = v["timestamp"].as_array().cloned().unwrap_or_default();
        let q = &v["indicators"]["quote"][0];
        let (closes, vols) = (q["close"].as_array().cloned().unwrap_or_default(), q["volume"].as_array().cloned().unwrap_or_default());
        let (mut p, mut vo, mut t) = (vec![], vec![], vec![]);
        for (i, tsv) in ts.iter().enumerate() {
            let Some(c) = closes.get(i).and_then(f) else { continue };
            let Some(secs) = tsv.as_i64() else { continue };
            // exchange-local wall time, like the Python version's naive timestamps
            let Some(dt) = DateTime::<Utc>::from_timestamp(secs + off, 0) else { continue };
            p.push(c);
            vo.push(vols.get(i).and_then(f).unwrap_or(0.0));
            t.push(dt.naive_utc());
        }
        if p.len() < 2 {
            return Err("no data".into());
        }
        Ok((p, vo, t))
    }

    pub async fn info(&self, sym: &str) -> Result<Info, String> {
        let url = format!("https://query2.finance.yahoo.com/v10/finance/quoteSummary/{}?modules=assetProfile,quoteType", enc(sym));
        let v = self.get_crumbed(&url).await?;
        let r = &v["quoteSummary"]["result"][0];
        let ap = &r["assetProfile"];
        let mut sector = s(&ap["sector"]);
        if sector.is_empty() {
            sector = title_case(&s(&r["quoteType"]["quoteType"]));
        }
        Ok(Info { sector, summary: s(&ap["longBusinessSummary"]) })
    }

    /// Yahoo symbol search, primary listings (US/ASX equities, ETFs, indices) ranked first.
    pub async fn search(&self, q: &str) -> Result<Vec<Hit>, String> {
        self.search_n(q, 8).await
    }

    pub async fn search_n(&self, q: &str, n: usize) -> Result<Vec<Hit>, String> {
        let url = format!("https://query2.finance.yahoo.com/v1/finance/search?q={}&quotesCount={n}&newsCount=0", enc(q));
        let v = self.get_json(&url).await?;
        const PRIMARY: &[&str] = &["NMS", "NYQ", "NGM", "NCM", "ASE", "PCX", "BTS", "NAS", "NYS", "ASX", "CXI", "SNP", "DJI", "NIM", "CCC"];
        let mut ranked = vec![];
        for (i, x) in v["quotes"].as_array().into_iter().flatten().enumerate() {
            let sym = s(&x["symbol"]).to_uppercase();
            if sym.is_empty() {
                continue;
            }
            let kind = s(&x["quoteType"]).to_uppercase();
            let ex = s(&x["exchange"]);
            let k_rank = match kind.as_str() {
                "EQUITY" | "ETF" | "INDEX" => 0,
                "CRYPTOCURRENCY" | "FUTURE" | "CURRENCY" => 1,
                _ => 2,
            };
            let e_rank = if PRIMARY.contains(&ex.as_str()) { 0 } else if ["PNK", "OQB", "OQX"].contains(&ex.as_str()) { 2 } else { 1 };
            let name = [&x["longname"], &x["shortname"]].iter().map(|v| s(v)).find(|n| !n.is_empty()).unwrap_or(sym.clone());
            let disp = s(&x["exchDisp"]);
            let disp = match disp.as_str() {
                "Australian" => "ASX".to_string(),
                "NYSEArca" => "ARCA".into(),
                "Nasdaq GIDS" => "NASDAQ".into(),
                "" => ex.clone(),
                d => d.to_string(),
            };
            ranked.push((
                k_rank + e_rank,
                i,
                Hit {
                    symbol: sym,
                    name: name.split_whitespace().collect::<Vec<_>>().join(" "),
                    exchange: crate::resolve::exch_label(&ex, &disp),
                    kind: title_case(&kind),
                    exch: ex,
                    alt: s(&x["shortname"]).split_whitespace().collect::<Vec<_>>().join(" "),
                },
            ));
        }
        ranked.sort_by_key(|r| (r.0, r.1));
        Ok(ranked.into_iter().map(|r| r.2).collect())
    }

    /// What a trader typed → one listing. The direct symbol (if any) is quoted while the text is
    /// searched, so a valid ticker costs one quote round trip and a name costs one search; a name that
    /// only matches a secondary listing (a GDS, OTC, Frankfurt) searches once more for the home one.
    pub async fn resolve(&self, cand: Option<&str>, query: &str, suffix: Option<&str>) -> Result<(Hit, Option<Quote>), String> {
        use crate::resolve as rs;
        let direct = async {
            let c = cand?;
            let q = self.quotes(&[c.to_string()]).await.ok()?.remove(&c.to_uppercase())?;
            Some((c.to_uppercase(), q))
        };
        let (direct, hits) = tokio::join!(direct, self.search(query));
        if let Some((sym, mut q)) = direct {
            // the search's long name reads better than the quote's short one (SamsungElec)
            if let Some(h) = hits.as_ref().ok().and_then(|hs| hs.iter().find(|h| h.symbol == sym)) {
                q.name = h.name.clone();
            }
            let exch = q.fresh.as_ref().map(|f| f.exch.clone()).unwrap_or_default();
            let hit = Hit { symbol: sym, name: q.name.clone(), exchange: q.exchange.clone(), kind: title_case(&q.kind), exch, alt: String::new() };
            return Ok((hit, Some(q)));
        }
        let mut pool = hits.map_err(|e| format!("no symbol {query} (search: {})", short_err(&e)))?;
        let shown = if suffix.is_some() { format!("{query} on that exchange") } else { query.to_string() };
        // 1. a clean match: the code, or a name's leading words run together (long or short name)
        let mut seed = rs::seed(query, &pool);
        if seed.is_none() && query.len() >= 5 {
            // glued words Yahoo won't split (TOYOTAMOTOR): its first four letters, more hits, same clean match
            let head: String = query.chars().take(4).collect();
            if let Ok(h) = self.search_n(&head, 20).await {
                pool.extend(h);
                seed = rs::seed(query, &pool);
            }
        }
        let Some(seed) = seed else { return Err(rs::no_symbol(&shown, &pool)) };
        // 2. that company's home listing; when none is in hand (only an ADR, GDS, OTC line), one search by its name
        let mut best = rs::pick_company(&seed, &pool, suffix);
        if best.as_ref().is_none_or(|h| rs::tier(h) != 0) {
            let q2 = rs::search_name(&seed.name);
            if let Ok(h) = self.search(&q2).await {
                pool.extend(h);
                best = rs::pick_company(&seed, &pool, suffix).or(best);
            }
        }
        best.map(|h| (h, None)).ok_or_else(|| rs::no_symbol(&shown, &pool))
    }

    /// A foreign stock's US line that Yahoo lists options for: one search by its name, then the
    /// same company's suffix-less lines (US primary before OTC), the first with expiries.
    pub async fn adr(&self, sym: &str, name: &str) -> Option<String> {
        use crate::resolve as rs;
        let home = Hit { symbol: sym.into(), name: name.into(), exchange: String::new(), kind: "Equity".into(), exch: String::new(), alt: String::new() };
        let hits = self.search(&rs::search_name(name)).await.ok()?;
        for c in rs::us_lines(&home, &hits).into_iter().take(3) {
            if self.options(&c, None).await.is_ok_and(|v| v["expirationDates"].as_array().is_some_and(|a| !a.is_empty())) {
                return Some(c);
            }
        }
        None
    }

    /// v7 options chain (needs the crumb). `date` = expiry as unix seconds, None = nearest.
    /// 13-week T-bill yield (^IRX, in percent) as a decimal; cached for an hour, 4% if unreachable.
    pub(crate) async fn risk_free(&self) -> f64 {
        let mut g = self.rate.lock().await;
        if let Some((at, r)) = *g
            && at.elapsed() < Duration::from_secs(3600)
        {
            return r;
        }
        let got = self.chart("^IRX", "5d", "1d").await.ok().and_then(|v| {
            let closes: Vec<f64> =
                v["indicators"]["quote"][0]["close"].as_array().into_iter().flatten().filter_map(f).collect();
            closes.last().copied().or(f(&v["meta"]["regularMarketPrice"]))
        });
        match got {
            Some(pct) => {
                *g = Some((std::time::Instant::now(), pct / 100.0));
                pct / 100.0
            }
            None => 0.04,
        }
    }

    /// One expiry's chain as Yahoo has it, enriched with our IV and greeks (off the UI thread).
    pub async fn chain(&self, sym: &str, date: Option<NaiveDate>, spot: Option<f64>) -> Result<OptData, String> {
        let v = self.options(sym, date).await?;
        let r = self.risk_free().await;
        parse_options(sym, &v, spot, r, Utc::now()).ok_or_else(|| "no strikes".to_string())
    }

    /// `chain` for the screens: out of hours (bid = ask = 0) the last quotes kept on disk or IVs from
    /// the session's last trades instead (see offhours.rs). The recorder uses the raw `chain`.
    pub async fn chain_ui(&self, sym: &str, date: Option<NaiveDate>, spot: Option<f64>) -> Result<OptData, String> {
        let v = self.options(sym, date).await?;
        let r = self.risk_free().await;
        let now = Utc::now();
        let mut od = parse_options(sym, &v, spot, r, now).ok_or_else(|| "no strikes".to_string())?;
        crate::offhours::settle(&mut od.chain, f(&v["quote"]["regularMarketPrice"]), now);
        Ok(od)
    }

    pub async fn options(&self, sym: &str, date: Option<NaiveDate>) -> Result<Value, String> {
        let mut url = format!("https://query2.finance.yahoo.com/v7/finance/options/{}", enc(sym));
        if let Some(d) = date {
            let ts = d.and_hms_opt(0, 0, 0).map(|t| t.and_utc().timestamp()).unwrap_or(0);
            url += &format!("?date={ts}");
        }
        let v = self.get_crumbed(&url).await?;
        let r = &v["optionChain"]["result"][0];
        if r.is_null() {
            return Err("no options".into());
        }
        Ok(r.clone())
    }
}

fn epoch_date(v: &Value) -> Option<NaiveDate> {
    DateTime::from_timestamp(v.as_i64()?, 0).map(|d| d.date_naive())
}

/// Yahoo v7 options JSON to a Chain, the way desk/options.py fetch_chain builds it.
pub fn parse_options(sym: &str, v: &Value, spot: Option<f64>, r: f64, now: DateTime<Utc>) -> Option<OptData> {
    let expiries: Vec<NaiveDate> = v["expirationDates"].as_array().into_iter().flatten().filter_map(epoch_date).collect();
    let und = &v["quote"];
    let o = &v["options"][0];
    let expiry = epoch_date(&o["expirationDate"])?;
    let s = spot.filter(|x| *x != 0.0).or(f(&und["regularMarketPrice"]).filter(|x| *x != 0.0)).unwrap_or(0.0);
    let q = match f(&und["trailingAnnualDividendYield"]) {
        Some(q) => q,
        None => match f(&und["dividendRate"]) {
            Some(rate) if rate != 0.0 && s != 0.0 => rate / s,
            _ => 0.0,
        },
    };
    let mut legs: Vec<(f64, Option<options::Leg>, Option<options::Leg>)> = vec![];
    for (is_call, key) in [(true, "calls"), (false, "puts")] {
        for rec in o[key].as_array().into_iter().flatten() {
            let Some(k) = f(&rec["strike"]) else { continue };
            let leg = options::Leg {
                bid: f(&rec["bid"]),
                ask: f(&rec["ask"]),
                last: f(&rec["lastPrice"]),
                vol: f(&rec["volume"]).unwrap_or(0.0) as i64,
                oi: f(&rec["openInterest"]).unwrap_or(0.0) as i64,
                yiv: f(&rec["impliedVolatility"]),
                last_t: rec["lastTradeDate"].as_i64(),
                ..Default::default()
            };
            let slot = match legs.iter_mut().find(|l| l.0 == k) {
                Some(s) => s,
                None => {
                    legs.push((k, None, None));
                    legs.last_mut().unwrap()
                }
            };
            if is_call { slot.1 = Some(leg) } else { slot.2 = Some(leg) }
        }
    }
    if legs.is_empty() {
        return None;
    }
    legs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let rows = legs.into_iter().map(|(strike, call, put)| options::Row { strike, call, put }).collect();
    let mut chain =
        Chain { symbol: sym.into(), expiry, spot: s, r, q, t: options::year_frac(expiry, now), rows, quotes: options::Quotes::Live };
    options::enrich(&mut chain);
    Some(OptData { expiries, chain })
}

/// Freshness fields of a v7 quote.
fn fresh_of(q: &Value, last: f64) -> Option<crate::model::Fresh> {
    let time = q["regularMarketTime"].as_i64()?;
    let state = s(&q["marketState"]);
    let ext = match state.as_str() {
        "PRE" | "PREPRE" => f(&q["preMarketPrice"]).zip(q["preMarketTime"].as_i64()).map(|(p, t)| ("pre", p, t)),
        "POST" | "POSTPOST" => f(&q["postMarketPrice"]).zip(q["postMarketTime"].as_i64()).map(|(p, t)| ("post", p, t)),
        _ => None,
    }
    .filter(|e| e.1 != 0.0 && e.1 != last && e.2 > time);
    Some(crate::model::Fresh {
        state,
        time,
        delay: q["exchangeDataDelayedBy"].as_i64().unwrap_or(0),
        tz: s(&q["exchangeTimezoneName"]),
        tz_short: s(&q["exchangeTimezoneShortName"]),
        exch: s(&q["exchange"]),
        ext,
    })
}

fn title_case(s: &str) -> String {
    let lower = s.to_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn short_err(e: &str) -> String {
    let e = if e.contains("timed out") || e.contains("timeout") {
        "timeout"
    } else if e.contains("dns") || e.contains("connect") || e.contains("error sending request") {
        "offline"
    } else {
        e
    };
    e.chars().take(50).collect()
}

/// Percent-encode a query component.
pub fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ---------------------------------------------------------------- news

const YAHOO_RSS: &str = "https://feeds.finance.yahoo.com/rss/2.0/headline?s={s}&region=US&lang=en-US";
const GOOGLE_RSS: &str = "https://news.google.com/rss/search?q={q}+when:7d&hl=en-US&gl=US&ceid=US:en";
const MARKET_FEEDS: &[(&str, &str)] = &[
    ("CNBC", "https://search.cnbc.com/rs/search/combinedcms/view.xml?partnerId=wrss01&id=10000664"),
    ("CNBC", "https://search.cnbc.com/rs/search/combinedcms/view.xml?partnerId=wrss01&id=20910258"),
    ("MW", "https://feeds.content.dowjones.io/public/rss/mw_topstories"),
    ("YF", "https://feeds.finance.yahoo.com/rss/2.0/headline?s=%5EGSPC&region=US&lang=en-US"),
];

fn aliases(code: &str) -> &'static [&'static str] {
    match code {
        "NVDA" => &["Nvidia", "Jensen Huang"],
        "AAPL" => &["Apple", "iPhone", "Tim Cook"],
        "MSFT" => &["Microsoft", "Satya Nadella", "Azure"],
        "AMZN" => &["Amazon", "AWS", "Andy Jassy"],
        "GOOGL" => &["Alphabet", "Google", "Sundar Pichai", "YouTube"],
        "GOOG" => &["Alphabet", "Google"],
        "META" => &["Meta Platforms", "Facebook", "Instagram", "Zuckerberg", "WhatsApp"],
        "TSLA" => &["Tesla"],
        "AVGO" => &["Broadcom", "Hock Tan"],
        "JPM" => &["JPMorgan", "JP Morgan", "Jamie Dimon"],
        "TSM" => &["TSMC", "Taiwan Semiconductor"],
        "BHP" => &["BHP"],
        "CBA" => &["Commonwealth Bank", "CommBank"],
        "BTC" => &["Bitcoin", "crypto"],
        "WTI" => &["oil", "crude", "OPEC"],
        "XAU" => &["gold"],
        "AUDUSD" => &["Australian dollar", "Aussie dollar", "AUD", "RBA"],
        "NKY" => &["Nikkei", "Japanese stocks"],
        "HSI" => &["Hang Seng", "Hong Kong stocks"],
        "AS51" => &["ASX", "Australian shares"],
        _ => &[],
    }
}

static NAME_JUNK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[,.]|\b(Inc|Corp|Corporation|Company|Co|Holdings?|Ltd|Limited|Group|plc|PLC|Platforms|Class [A-C]|N\.?V|S\.?A|AG|SE)\b").unwrap()
});
static ADVICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(I|I[’']m|I[’']ve|I[’']d|my|we[’']re|Should I|retire(e|ment|d)?|Social Security|401\(k\)|IRA|inheritance|mortgage|Medicare|financial (adviser|advisor|planner)|Gen Z|renters?|Moneyist|ethical|my (wife|husband|son|daughter|kids))\b").unwrap()
});
static FIRST_PERSON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|\s)(I|I[’']m|I[’']ve|my|My)\b").unwrap());
static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(put|call) \(|Stock Price, News, Quote|Stock forecasts?\b|interactive stock chart|Shares? of .{0,80}\b(Acquired|Sold|Purchased|Bought) by|\b(Stake|Position|Holdings?) in .{0,60}\b(Raised|Lowered|Trimmed|Boosted|Increased|Decreased|Cut)\b|\$[A-Z]{1,5} (Acquired|Sold)|\$[A-Z]{1,5} (Stock|Shares|Holdings)\b|\b(Shares|Stake|Position|Holdings)( Newly)? (Purchased|Sold|Acquired|Bought|Trimmed|Increased|Decreased|Raised|Lowered|Boosted|Cut) by\b|\bAcquires [\d,]+ Shares\b|\b(Buys|Sells) [\d,]+ Shares of\b").unwrap()
});
static POS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(beat|beats|surge|surges|soar|soars|jump|jumps|rall(y|ies)|record|upgrade[sd]?|gain[s]?|rise[s]?|climb[s]?|tops|strong|boost[s]?|raise[sd]?|wins?|bullish|outperform)\b").unwrap()
});
static NEG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(miss(es)?|plunge[s]?|slump[s]?|drop[s]?|fall[s]?|fell|sink[s]?|tumble[s]?|cut[s]?|downgrade[sd]?|loss(es)?|weak|warn[s]?|lawsuit|probe|recall|bearish|slide[s]?|crash)\b").unwrap()
});
static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());

pub fn sentiment(title: &str) -> i8 {
    let (p, n) = (POS.find_iter(title).count(), NEG.find_iter(title).count());
    if p > n { 1 } else if n > p { -1 } else { 0 }
}

fn is_advice(t: &str) -> bool {
    FIRST_PERSON.is_match(t) || ADVICE.is_match(t) && t.contains('?')
}

pub fn match_terms(code: &str, name: &str) -> Vec<String> {
    let mut terms = vec![code.to_string()];
    terms.extend(aliases(code).iter().map(|s| s.to_string()));
    let core = NAME_JUNK.replace_all(name, " ").split_whitespace().collect::<Vec<_>>().join(" ");
    if !core.is_empty() && core.to_uppercase() != code && core.len() > 2 {
        terms.push(core);
    }
    terms
}

/// Whole-word match: tickers case-sensitively (META != "meta"), names case-insensitively.
fn mentions(text: &str, terms: &[String]) -> bool {
    let lower = text.to_lowercase();
    terms.iter().filter(|t| !t.is_empty()).any(|t| {
        let upper = t.chars().all(|c| !c.is_lowercase());
        let (hay, needle) = if upper { (text.to_string(), t.clone()) } else { (lower.clone(), t.to_lowercase()) };
        let mut start = 0;
        while let Some(i) = hay[start..].find(&needle) {
            let a = start + i;
            let b = a + needle.len();
            let before = hay[..a].chars().next_back();
            let after = hay[b..].chars().next();
            let ok_b = before.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
            let ok_a = after.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            if ok_b && ok_a {
                return true;
            }
            start = a + needle.len().max(1);
        }
        false
    })
}

fn short_src(name: &str) -> String {
    let known: &[(&str, &str)] = &[
        ("Reuters", "RTRS"), ("Bloomberg", "BBG"), ("Bloomberg.com", "BBG"), ("CNBC", "CNBC"),
        ("The Wall Street Journal", "WSJ"), ("WSJ", "WSJ"), ("Financial Times", "FT"), ("MarketWatch", "MW"),
        ("Yahoo Finance", "YF"), ("Barron's", "BARR"), ("The Motley Fool", "FOOL"), ("Investopedia", "INVP"),
        ("Associated Press", "AP"), ("AP News", "AP"), ("Business Insider", "BI"), ("Forbes", "FRBS"),
        ("Seeking Alpha", "SA"), ("Benzinga", "BZ"), ("The Verge", "VERG"), ("TechCrunch", "TC"),
        ("The Australian Financial Review", "AFR"), ("AFR", "AFR"), ("ABC News", "ABC"), ("Nasdaq", "NDAQ"),
    ];
    if let Some((_, k)) = known.iter().find(|(n, _)| *n == name) {
        return k.to_string();
    }
    let n = name.trim_start_matches("The ").trim_start_matches("www.");
    let n = if n.contains(' ') { n.to_string() } else { n.split('.').next().unwrap_or(n).to_string() };
    let words: Vec<&str> = n.split_whitespace().filter(|w| w.chars().next().is_some_and(|c| c.is_alphanumeric())).collect();
    if words.len() >= 2 {
        return words.iter().take(4).filter_map(|w| w.chars().next()).collect::<String>().to_uppercase();
    }
    words.first().map(|w| w.chars().take(4).collect::<String>().to_uppercase()).unwrap_or("WEB".into())
}

struct Raw {
    src: String,
    age: i64,
    title: String,
    sent: i8,
    summary: String,
}

async fn parse_feed(http: &wreq::Client, label: &str, url: &str) -> Result<Vec<Raw>, String> {
    let r = http.get(url).send().await.map_err(|e| short_err(&e.to_string()))?;
    if !r.status().is_success() {
        return Err(format!("HTTP {}", r.status().as_u16()));
    }
    let body = r.bytes().await.map_err(|e| short_err(&e.to_string()))?;
    let feed = feed_rs::parser::parse(&body[..]).map_err(|e| short_err(&e.to_string()))?;
    let now = Utc::now();
    let mut out = vec![];
    for e in feed.entries {
        let mut title = e.title.map(|t| t.content).unwrap_or_default().trim().to_string();
        if title.is_empty() {
            continue;
        }
        let mut src = label.to_string();
        if label == "GN" {
            // Google News: "Headline - Publisher"
            match title.rsplit_once(" - ") {
                Some((h, publisher)) => {
                    src = short_src(publisher.trim());
                    title = h.trim().to_string();
                }
                None => src = "WEB".into(),
            }
        }
        let ts = e.published.or(e.updated);
        let age = ts.map(|t| (now - t).num_minutes().max(0)).unwrap_or(0);
        let summary = if label == "GN" { String::new() } else { TAGS.replace_all(&e.summary.map(|s| s.content).unwrap_or_default(), " ").to_string() };
        let sent = sentiment(&title);
        out.push(Raw { src, age, title, sent, summary });
    }
    Ok(out)
}

/// Company news (Yahoo + Google News, kept only if it names the company) or market headlines.
pub async fn fetch_news(http: &wreq::Client, symbol: Option<&str>, code: &str, name: &str) -> Result<Vec<NewsItem>, String> {
    let (feeds, terms): (Vec<(String, String)>, Option<Vec<String>>) = match symbol {
        Some(sym) => {
            let code = if code.is_empty() { sym.split('.').next().unwrap_or(sym) } else { code };
            let terms = match_terms(code, name);
            let words: Vec<&String> = terms[1..].iter().filter(|t| *t != "crypto").take(3).collect();
            let words: Vec<&String> = if words.is_empty() { terms.iter().take(1).collect() } else { words };
            let mut q = format!("({})", words.iter().map(|t| format!("\"{t}\"")).collect::<Vec<_>>().join(" OR "));
            if !sym.contains(['^', '=', '-']) {
                q += " (shares OR stock OR earnings OR analyst)";
            }
            let mut gn = GOOGLE_RSS.replace("{q}", &enc(&q));
            if sym.ends_with(".AX") {
                gn = gn.replace("hl=en-US&gl=US&ceid=US:en", "hl=en-AU&gl=AU&ceid=AU:en");
            }
            let yf = YAHOO_RSS.replace("{s}", &sym.replace('^', "%5E"));
            (vec![("YF".into(), yf), ("GN".into(), gn)], Some(terms))
        }
        None => (MARKET_FEEDS.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), None),
    };
    let results = futures_util::future::join_all(feeds.iter().map(|(l, u)| parse_feed(http, l, u))).await;
    let mut items = vec![];
    let mut err = String::new();
    for r in results {
        match r {
            Ok(v) => items.extend(v),
            Err(e) => err = e,
        }
    }
    if items.is_empty() && !err.is_empty() {
        return Err(err);
    }
    items.sort_by_key(|i| i.age);
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for it in items {
        if it.age > 7 * 24 * 60 || is_advice(&it.title) || JUNK.is_match(&it.title) {
            continue;
        }
        if let Some(t) = &terms
            && !(mentions(&it.title, t) || mentions(&it.summary, t))
        {
            continue;
        }
        let key: String = it.title.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '_').take(50).collect();
        if seen.insert(key) {
            out.push(NewsItem { src: it.src, age_min: it.age, head: it.title, sent: Some(it.sent) });
        }
        if out.len() >= 30 {
            break;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- BTC websocket

const BINANCE_WS: &[&str] = &["wss://stream.binance.com:9443/ws/btcusdt@miniTicker", "wss://data-stream.binance.vision/ws/btcusdt@miniTicker"];

/// Live BTC from Binance's public websocket; reconnects forever.
async fn btc_stream(ui: mpsc::Sender<Msg>) {
    use futures_util::StreamExt;
    loop {
        for url in BINANCE_WS {
            let conn = tokio::time::timeout(Duration::from_secs(8), tokio_tungstenite::connect_async(*url)).await;
            if let Ok(Ok((mut ws, _))) = conn {
                loop {
                    let msg = tokio::time::timeout(Duration::from_secs(30), ws.next()).await;
                    let Ok(Some(Ok(m))) = msg else { break };
                    if let Ok(t) = m.to_text()
                        && let Ok(v) = serde_json::from_str::<Value>(t)
                    {
                        let px = |k: &str| v[k].as_str().and_then(|x| x.parse::<f64>().ok());
                        if let (Some(c), Some(o)) = (px("c"), px("o"))
                            && ui.send(Msg::Data(Resp::Btc(c, o))).is_err()
                        {
                            return;
                        }
                    }
                }
            }
            if ui.send(Msg::Data(Resp::BtcDown)).is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }
}

// ---------------------------------------------------------------- config

pub struct Config {
    pub watchlist: Vec<String>,
    pub portfolio: Vec<(String, f64, f64)>,
    pub source: String,
}

pub fn config_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::PathBuf::from(home).join(".config/desk/config.toml")
}

const DEFAULT_WATCH: &[&str] = &["NVDA", "AAPL", "MSFT", "AMZN", "GOOGL", "META", "TSLA", "AVGO", "JPM", "TSM", "BHP.AX", "CBA.AX"];
const DEFAULT_PORT: &[(&str, f64, f64)] = &[("NVDA", 120.0, 142.10), ("MSFT", 40.0, 421.55), ("TSLA", 25.0, 480.20), ("AVGO", 60.0, 288.40), ("JPM", 80.0, 251.75)];

pub fn load_config() -> Config {
    let defaults = |src: String| Config {
        watchlist: DEFAULT_WATCH.iter().map(|s| s.to_string()).collect(),
        portfolio: DEFAULT_PORT.iter().map(|(t, q, a)| (t.to_string(), *q, *a)).collect(),
        source: src,
    };
    let path = config_path();
    let Ok(text) = std::fs::read_to_string(&path) else { return defaults("defaults".into()) };
    // a whole document parses as a Table (toml 1.x reads `Value` as one value and fails on files)
    let v: toml::Value = match text.parse::<toml::Table>() {
        Ok(t) => toml::Value::Table(t),
        Err(e) => return defaults(format!("defaults (config error: {})", e.to_string().lines().next().unwrap_or(""))),
    };
    let mut watch: Vec<String> =
        v.get("watchlist").and_then(|w| w.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.to_uppercase()).collect()).unwrap_or_default();
    if watch.is_empty() {
        watch = DEFAULT_WATCH.iter().map(|s| s.to_string()).collect();
    }
    let num = |x: Option<&toml::Value>| x.and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)));
    let port = v
        .get("portfolio")
        .and_then(|p| p.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| Some((p.get("ticker")?.as_str()?.to_uppercase(), num(p.get("qty"))?, num(p.get("avg"))?)))
                .collect()
        })
        .unwrap_or_default();
    Config { watchlist: watch, portfolio: port, source: path.display().to_string() }
}

/// Write the watchlist into config.toml, keeping everything else in the file.
pub fn save_watchlist(symbols: &[String], portfolio: &[(String, f64, f64)]) -> std::io::Result<String> {
    let path = config_path();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let line = format!("watchlist = [{}]", symbols.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", "));
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => {
            let re = Regex::new(r"(?ms)^watchlist\s*=\s*\[.*?\]").unwrap();
            if re.is_match(&t) { re.replace(&t, regex::NoExpand(&line)).to_string() } else { format!("{line}\n{t}") }
        }
        Err(_) => {
            let mut t = format!("# desk config. Tickers are Yahoo Finance symbols (ASX: .AX, HK: .HK, ...).\n{line}\n");
            for (tk, q, a) in portfolio {
                t += &format!("\n[[portfolio]]\nticker = \"{tk}\"\nqty = {q}\navg = {a}\n");
            }
            t
        }
    };
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching() {
        let t = match_terms("META", "Meta Platforms, Inc.");
        assert!(mentions("META shares jump", &t));
        assert!(mentions("Why Meta Platforms is up", &t));
        assert!(!mentions("the metaverse is dead", &t));
        assert!(!mentions("$METAX fund", &["META".to_string()]));
        assert_eq!(sentiment("Nvidia shares surge to record"), 1);
        assert_eq!(sentiment("Tesla slides after deliveries miss"), -1);
        assert!(is_advice("I'm 62 and want to retire. Should I sell?"));
        for junk in [
            "Advanced Micro Devices, Inc. $AMD Stock Purchased by Snider Financial Group",
            "Advanced Micro Devices, Inc. $AMD Shares Sold by Wealth Intelligence LLC",
            "New England Research & Management Inc. Acquires 3,783 Shares of Advanced Micro Devices, Inc. $AMD",
            "Nvidia Stock Position Increased by TD Waterhouse Canada Inc.",
        ] {
            assert!(JUNK.is_match(junk), "{junk}");
        }
        assert!(!JUNK.is_match("AMD shares jump after OpenAI deal"));
        assert_eq!(short_src("The Wall Street Journal"), "WSJ");
        assert_eq!(short_src("Investor's Business Daily"), "IBD");
    }
}

/// `desk-rs --probe SYM`: hit every endpoint once and print what came back.
pub fn get_print(url: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let y = Yahoo::new()?;
        match y.get_crumbed(url).await {
            Ok(v) => println!("{v}"),
            Err(e) => eprintln!("ERR {e}"),
        }
        Ok(())
    })
}

pub fn resolve_print(text: &str) -> anyhow::Result<()> {
    let up = text.to_uppercase();
    let toks: Vec<&str> = up.split_whitespace().collect();
    let tok = toks.first().copied().unwrap_or("");
    let exch = toks.get(1).copied().filter(|t| crate::resolve::is_exch(t));
    let cand = match exch {
        Some(e) => crate::resolve::to_yahoo(tok, e),
        None => Some(tok.to_string()),
    };
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let y = Yahoo::new()?;
        let t = std::time::Instant::now();
        match y.resolve(cand.as_deref(), tok, exch.and_then(crate::resolve::suffix)).await {
            Ok((h, q)) => println!(
                "{up:<14} -> {:<12} {} · {} · {}{}  ({} ms)",
                h.symbol,
                h.name,
                h.exchange,
                h.kind,
                if q.is_some() { " · direct" } else { " · searched" },
                t.elapsed().as_millis()
            ),
            Err(e) => println!("{up:<14} -> {e}  ({} ms)", t.elapsed().as_millis()),
        }
        anyhow::Ok(())
    })
}

pub fn probe(sym: &str) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let y = Yahoo::new()?;
        let t = std::time::Instant::now();
        match y.quotes(&[sym.to_string(), "^GSPC".into()]).await {
            Ok(q) => println!("quotes   {:?}", q.get(&sym.to_uppercase()).map(|q| (q.last, q.prev, q.name.clone()))),
            Err(e) => println!("quotes   ERR {e}"),
        }
        match y.history(sym, Tf::D1).await {
            Ok((p, _, t)) => println!("history  1D {} points, {:?} .. {:?}", p.len(), t.first(), t.last()),
            Err(e) => println!("history  ERR {e}"),
        }
        match y.search(sym).await {
            Ok(h) => println!("search   {:?}", h.iter().take(3).map(|h| &h.symbol).collect::<Vec<_>>()),
            Err(e) => println!("search   ERR {e}"),
        }
        match y.info(sym).await {
            Ok(i) => println!("info     sector={} summary={} chars", i.sector, i.summary.len()),
            Err(e) => println!("info     ERR {e}"),
        }
        match y.options(sym, None).await {
            Ok(v) => {
                if let Ok(p) = std::env::var("DESK_PROBE_DUMP") {
                    let _ = std::fs::write(&p, v.to_string());
                }
                let exp = v["expirationDates"].as_array().map(|a| a.len()).unwrap_or(0);
                let calls = v["options"][0]["calls"].as_array().map(|a| a.len()).unwrap_or(0);
                let puts = v["options"][0]["puts"].as_array().map(|a| a.len()).unwrap_or(0);
                println!("options  {exp} expiries; nearest has {calls} calls, {puts} puts");
                let r = y.risk_free().await;
                if let Some(od) = parse_options(sym, &v, None, r, Utc::now()) {
                    let ch = &od.chain;
                    println!(
                        "chain    {} spot {:.2} r {:.4} q {:.4} t {:.4}  ATM IV {:?}  RR25 {:?}",
                        ch.expiry, ch.spot, ch.r, ch.q, ch.t, options::atm_iv(ch), options::rr25(ch)
                    );
                }
            }
            Err(e) => println!("options  ERR {e}"),
        }
        match crate::fund::des(&y, sym).await {
            Ok(d) => {
                let ik = d.text("industryKey").to_string();
                let p = crate::fund::peers(&y, sym, &ik, 4).await;
                println!("des      pe {:?} peers {:?}", d.n.get("trailingPE"), p.iter().map(|p| &p.symbol).collect::<Vec<_>>());
            }
            Err(e) => println!("des      ERR {e}"),
        }
        match fetch_news(&y.http, Some(sym), "", "").await {
            Ok(n) => println!("news     {} items, first: {:?}", n.len(), n.first().map(|n| &n.head)),
            Err(e) => println!("news     ERR {e}"),
        }
        println!("took {:?}", t.elapsed());
        anyhow::Ok(())
    })
}
