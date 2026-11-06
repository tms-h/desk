//! Securities, timeframes, number formatting. No I/O here.
use chrono::NaiveDateTime;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tf {
    D1,
    D5,
    M1,
    M6,
    Y1,
}

impl Tf {
    pub const ALL: [Tf; 5] = [Tf::D1, Tf::D5, Tf::M1, Tf::M6, Tf::Y1];
    pub fn label(self) -> &'static str {
        match self {
            Tf::D1 => "1D",
            Tf::D5 => "5D",
            Tf::M1 => "1M",
            Tf::M6 => "6M",
            Tf::Y1 => "1Y",
        }
    }
    pub fn idx(self) -> usize {
        self as usize
    }
    pub fn parse(s: &str) -> Option<Tf> {
        Tf::ALL.into_iter().find(|t| t.label() == s)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Equity,
    Index,
    /// An expression over tickers (GP NVDA/AMD): quote and history computed from its legs.
    Expr,
}

/// The parts of an expression security: the tree, its legs (symbol, index into App.all), the previous
/// close (kept explicitly: a spread's prev can be negative) and the 1Y z-score (z, mean, sd).
#[derive(Clone, Debug)]
pub struct ExprSec {
    pub node: crate::expr::Node,
    pub legs: Vec<(String, usize)>,
    pub prev: f64,
    pub z: (Option<f64>, Option<f64>, Option<f64>),
}

impl ExprSec {
    /// A spread or sum: a % move means nothing there (it flips sign at zero).
    pub fn is_spread(&self) -> bool {
        matches!(self.node, crate::expr::Node::Bin('+' | '-', ..))
    }
}

/// How a price prints: decimals, with thousands separators.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PxFmt(pub u8);

#[derive(Clone, Debug)]
pub struct Security {
    pub ticker: String,
    pub name: String,
    pub exchange: String,
    pub last: f64,
    pub chg_pct: f64,
    pub volume: f64,
    pub avg_volume: f64,
    pub mkt_cap: f64,
    pub pe: f64,
    pub sector: String,
    pub daily_vol: f64,
    pub series: [Vec<f64>; 5],
    pub volumes: [Vec<f64>; 5],
    pub times: [Vec<NaiveDateTime>; 5],
    pub spark: Vec<f64>,
    pub kind: Kind,
    pub fmt: PxFmt,
    pub yahoo: String,
    pub has_quote: bool,
    pub lo52: Option<f64>,
    pub hi52: Option<f64>,
    pub summary: String,
    pub info_loaded: bool,
    pub ex: Option<Box<ExprSec>>,
    /// How old the quote is, from Yahoo (None in demo and for expressions).
    pub fresh: Option<Fresh>,
}

/// When a quote was struck and what the exchange is doing: Yahoo's regularMarketTime, marketState,
/// exchangeDataDelayedBy and exchange timezone, plus the pre/post-market print when there is one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fresh {
    /// REGULAR, PRE, PREPRE, POST, POSTPOST, CLOSED; "" when unknown (chart fallback).
    pub state: String,
    /// Unix seconds of the regular-session price.
    pub time: i64,
    /// Minutes the exchange feed is delayed by.
    pub delay: i64,
    /// IANA zone, e.g. Asia/Seoul.
    pub tz: String,
    /// Yahoo's short zone name, e.g. KST.
    pub tz_short: String,
    /// Yahoo exchange code, e.g. KSC.
    pub exch: String,
    /// Extended-hours print: ("pre" | "post", price, unix seconds).
    pub ext: Option<(&'static str, f64, i64)>,
}

impl Security {
    pub fn new(ticker: &str, name: &str, kind: Kind) -> Self {
        Security {
            ticker: ticker.into(),
            name: name.into(),
            exchange: String::new(),
            last: 0.0,
            chg_pct: 0.0,
            volume: 0.0,
            avg_volume: 0.0,
            mkt_cap: 0.0,
            pe: 0.0,
            sector: String::new(),
            daily_vol: 0.01,
            series: Default::default(),
            volumes: Default::default(),
            times: Default::default(),
            spark: vec![],
            kind,
            fmt: PxFmt(2),
            yahoo: String::new(),
            has_quote: true,
            lo52: None,
            hi52: None,
            summary: String::new(),
            info_loaded: false,
            ex: None,
            fresh: None,
        }
    }
    pub fn prev_close(&self) -> f64 {
        if let Some(e) = &self.ex {
            return e.prev;
        }
        self.last / (1.0 + self.chg_pct / 100.0)
    }
    pub fn day_open(&self) -> f64 {
        self.series[0].first().copied().unwrap_or_else(|| self.prev_close())
    }
    pub fn day_high(&self) -> f64 {
        let s = &self.series[0];
        if s.is_empty() { self.last.max(self.prev_close()) } else { max(s).max(self.last) }
    }
    pub fn day_low(&self) -> f64 {
        let s = &self.series[0];
        if s.is_empty() { self.last.min(self.prev_close()) } else { min(s).min(self.last) }
    }
    pub fn wk52(&self) -> (f64, f64) {
        if let (Some(lo), Some(hi)) = (self.lo52, self.hi52) {
            return (lo.min(self.last), hi.max(self.last));
        }
        let all: Vec<f64> = self.series.iter().flatten().copied().collect();
        if all.is_empty() { (self.last, self.last) } else { (min(&all), max(&all)) }
    }
    /// Price in this security's format, or an em dash when there is no quote yet.
    pub fn px(&self) -> String {
        if !self.has_quote {
            return "—".into();
        }
        self.px_of(self.last)
    }
    pub fn px_of(&self, v: f64) -> String {
        num(v, self.fmt.0 as usize, true)
    }
    pub fn chg(&self) -> String {
        if self.has_quote { pct(self.chg_pct) } else { "—".into() }
    }
    /// Bloomberg market key shown after the ticker.
    pub fn market_key(&self, long: bool) -> String {
        match self.kind {
            Kind::Index => match self.sector.as_str() {
                s if s.contains("FX") || s.contains("Currency") => "Curncy".into(),
                s if s.contains("Commodity") || s.contains("Crude") || s.contains("Gold") => "Comdty".into(),
                s if s.contains("Crypto") => "Curncy".into(),
                _ => "Index".into(),
            },
            Kind::Expr => if long { "Expression".into() } else { "Expr".into() },
            Kind::Equity => {
                let cc = if self.yahoo.is_empty() { if self.exchange == "ASX" { "AU" } else { "US" } } else { crate::resolve::country(&self.yahoo) };
                if long { format!("{cc} Equity") } else { cc.into() }
            }
        }
    }
}

pub fn max(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}
pub fn min(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::INFINITY, f64::min)
}

/// `{:,.Nf}` like Python.
pub fn num(v: f64, dec: usize, commas: bool) -> String {
    let s = format!("{:.*}", dec, v.abs());
    let (int, frac) = match s.find('.') {
        Some(i) => (&s[..i], &s[i..]),
        None => (&s[..], ""),
    };
    let mut out = String::with_capacity(s.len() + 4);
    if v < 0.0 && s.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        out.push('-');
    }
    if commas {
        let n = int.len();
        for (i, ch) in int.chars().enumerate() {
            if i > 0 && (n - i) % 3 == 0 {
                out.push(',');
            }
            out.push(ch);
        }
    } else {
        out.push_str(int);
    }
    out.push_str(frac);
    out
}

/// Signed with commas: `{:+,.0f}`, except that a value which rounds to zero has no sign ("0", never
/// "+0" or "-0": a sign claims a direction the shown number doesn't have).
pub fn signed(v: f64, dec: usize) -> String {
    let body = num(v.abs(), dec, true);
    if !body.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        body
    } else if v < 0.0 {
        format!("-{body}")
    } else {
        format!("+{body}")
    }
}

/// `{:+.dp}` (no commas, ASCII minus), except that a value which rounds to zero has no sign: "0.0",
/// never "+0.0" / "-0.0". Every signed number on screen goes through this or [`signed`].
pub fn sgn(v: f64, dp: usize) -> String {
    let s = format!("{:.dp$}", v.abs());
    if !s.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        s
    } else if v < 0.0 {
        format!("-{s}")
    } else {
        format!("+{s}")
    }
}

/// `body` (|v| as shown) with v's sign in front, unless the shown body is all zeros.
pub fn sign_on(v: f64, body: String) -> String {
    if !body.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        body
    } else if v < 0.0 {
        format!("-{body}")
    } else {
        format!("+{body}")
    }
}

pub fn pct(x: f64) -> String {
    format!("{}%", signed(x, 2))
}

pub fn fmt_big(x: f64) -> String {
    for (unit, div) in [("T", 1e12), ("B", 1e9), ("M", 1e6), ("K", 1e3)] {
        if x.abs() >= div {
            let v = x / div;
            return if v < 10.0 {
                format!("{v:.2}{unit}")
            } else if v < 100.0 {
                format!("{v:.1}{unit}")
            } else {
                format!("{v:.0}{unit}")
            };
        }
    }
    format!("{x:.0}")
}

pub fn fmt_age(m: i64) -> String {
    if m < 60 {
        format!("{m}m")
    } else if m < 1440 {
        format!("{}h", m / 60)
    } else {
        format!("{}d", m / 1440)
    }
}

#[derive(Clone, Debug)]
pub struct NewsItem {
    pub src: String,
    pub age_min: i64,
    pub head: String,
    /// -1, 0, 1; None for top stories (no tag).
    pub sent: Option<i8>,
}

#[derive(Clone, Debug)]
pub struct Position {
    pub ticker: String,
    /// The Yahoo symbol the row is priced from (0005.HK), so a display code never picks the wrong line.
    pub ysym: String,
    pub qty: f64,
    /// Average cost per share, in `ccy`.
    pub avg: f64,
    pub ccy: String,
}

impl Position {
    pub fn from_holding(h: &crate::holdings::Holding) -> Position {
        Position { ticker: h.code.clone(), ysym: h.ysym.clone(), qty: h.qty, avg: h.cost.unwrap_or(h.broker_px), ccy: h.ccy.to_string() }
    }
}

#[derive(Clone, Debug)]
pub struct EcoRow {
    pub phase: &'static str,
    pub time: &'static str,
    pub cty: &'static str,
    pub event: &'static str,
    pub act: &'static str,
    pub fcst: &'static str,
    pub imp: u8,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        assert_eq!(num(1234567.891, 2, true), "1,234,567.89");
        assert_eq!(num(-0.004, 2, true), "0.00");
        assert_eq!(num(-12.5, 1, true), "-12.5");
        assert_eq!(signed(8644.0, 0), "+8,644");
        assert_eq!(signed(-3137.2, 0), "-3,137");
        assert_eq!(pct(-1.434), "-1.43%");
        assert_eq!(fmt_big(121e6), "121M");
        assert_eq!(fmt_big(5.17e12), "5.17T");
    }
}
