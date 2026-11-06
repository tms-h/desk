//! One source of holdings for every screen: the moomoo account (through desk's read-only OpenD
//! client) first, the config.toml `[[portfolio]]` list only when moomoo is off, offline or not
//! logged in. The dashboard Portfolio panel, PNL's sync and the finance page all read positions
//! through [`crate::moomoo::account`] and map them with [`holding_from`].
use crate::moomoo::{self, Pos};

#[derive(Clone, Debug, PartialEq)]
pub struct Holding {
    /// Ticker as the page shows it (NVDA, BHP, 0005).
    pub code: String,
    pub name: String,
    /// Yahoo symbol (NVDA, BHP.AX, 0005.HK).
    pub ysym: String,
    pub market: &'static str,
    pub ccy: &'static str,
    pub qty: f64,
    /// Average cost per share in the holding's currency.
    pub cost: Option<f64>,
    /// moomoo's own price (used only when Yahoo has none).
    pub broker_px: f64,
    pub option: bool,
}

/// One OpenD position as a holding. `m` is the market it was listed under; a code prefix ("HK.",
/// "AU.", "US.") or the position's own security market wins over it.
pub fn holding_from(m: i64, p: &Pos) -> Holding {
    let c = p.code.trim().to_uppercase();
    let (pre, body) = match c.split_once('.') {
        Some((a, b)) if matches!(a, "US" | "HK" | "AU" | "SG" | "JP" | "CA") => (Some(a.to_string()), b.to_string()),
        _ => (None, c.clone()),
    };
    // TrdSecMarket: 1 HK, 2 US, 61 AU; TrdMarket: 1 HK, 2 US, 8 AU
    let mkt = match (pre.as_deref(), p.sec_market, p.trd_market.unwrap_or(m)) {
        (Some("US"), _, _) | (None, Some(2), _) => "US",
        (Some("HK"), _, _) | (None, Some(1), _) => "HK",
        (Some("AU"), _, _) | (None, Some(61), _) => "ASX",
        (None, _, 2) => "US",
        (None, _, 1) => "HK",
        (None, _, 8) => "ASX",
        _ => "other",
    };
    let option = mkt == "US" && body.len() > 15 && body.chars().rev().take(6).all(|x| x.is_ascii_digit());
    let (ysym, code, ccy) = match mkt {
        "HK" => {
            let n: u32 = body.trim_start_matches('0').parse().unwrap_or(0);
            (format!("{n:04}.HK"), format!("{n:04}"), "HKD")
        }
        "ASX" => (format!("{body}.AX"), body.clone(), "AUD"),
        "US" => (body.replace('.', "-"), body.clone(), "USD"),
        _ => (body.clone(), body.clone(), p.currency.map_or("?", moomoo::ccy_name)),
    };
    Holding { code, name: p.name.clone(), ysym, market: mkt, ccy, qty: p.signed_qty(), cost: p.cost.filter(|c| *c > 0.0), broker_px: p.price, option }
}

/// Where the holdings on screen came from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The real account, read at this local time ("11:52am").
    Moomoo { at: String },
    /// config.toml `[[portfolio]]`, because moomoo is off, offline or not logged in.
    Config { why: String },
}

impl Source {
    /// The panel chip: "moomoo 11:52am" or "sample: moomoo offline".
    pub fn chip(&self) -> String {
        match self {
            Source::Moomoo { at } => format!("moomoo {at}"),
            Source::Config { why } => format!("sample: {why}"),
        }
    }
    pub fn is_moomoo(&self) -> bool {
        matches!(self, Source::Moomoo { .. })
    }
}

/// A config.toml `[[portfolio]]` entry as a holding: market and currency from the Yahoo suffix.
pub fn holding_from_config(sym: &str, qty: f64, avg: f64) -> Holding {
    let y = sym.trim().to_uppercase();
    let (market, ccy) = if y.ends_with(".AX") {
        ("ASX", "AUD")
    } else if y.ends_with(".HK") {
        ("HK", "HKD")
    } else {
        ("US", "USD")
    };
    let code = y.split('.').next().unwrap_or(&y).to_string();
    Holding { code, name: String::new(), ysym: y, market, ccy, qty, cost: Some(avg).filter(|a| *a > 0.0), broker_px: avg, option: false }
}

fn why(f: &moomoo::Fail) -> String {
    match f {
        moomoo::Fail::Offline(_) => "moomoo offline".into(),
        moomoo::Fail::Refused(m) if m.contains("not logged in") => "moomoo not logged in".into(),
        moomoo::Fail::Refused(m) => format!("moomoo refused ({})", m.chars().take(40).collect::<String>()),
    }
}

/// The holdings every screen shows: the moomoo account at `addr` (None = moomoo turned off), else
/// the config list. Blocking with short timeouts (OpenD connect 1.5 s): call it off the UI thread.
pub fn load_from(addr: Option<Result<std::net::SocketAddr, String>>, cfg_portfolio: &[(String, f64, f64)]) -> (Source, Vec<Holding>) {
    let fallback = |why: String| (Source::Config { why }, cfg_portfolio.iter().map(|(t, q, a)| holding_from_config(t, *q, *a)).collect());
    let addr = match addr {
        None => return fallback("moomoo off".into()),
        Some(Err(e)) => return fallback(e),
        Some(Ok(a)) => a,
    };
    match moomoo::read(addr, false) {
        Ok(acc) => {
            let at = chrono::Local::now().format("%-I:%M%P").to_string();
            (Source::Moomoo { at }, acc.positions.iter().map(|(m, p)| holding_from(*m, p)).collect())
        }
        Err(f) => fallback(why(&f)),
    }
}

/// [`load_from`] at the configured OpenD address.
pub fn load(cfg_portfolio: &[(String, f64, f64)]) -> (Source, Vec<Holding>) {
    load_from(moomoo::configured_addr(), cfg_portfolio)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn cfg() -> Vec<(String, f64, f64)> {
        vec![("NVDA".into(), 10.0, 150.0), ("BHP.AX".into(), 5.0, 40.0), ("0700.HK".into(), 100.0, 300.0)]
    }

    #[test]
    fn moomoo_account_wins_over_the_config_list() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        std::thread::spawn(move || moomoo::fake::serve(l, moomoo::fake::demo(), Arc::new(Mutex::new(vec![]))));
        let (src, h) = load_from(Some(Ok(a)), &cfg());
        assert!(src.is_moomoo() && src.chip().starts_with("moomoo "), "{src:?}");
        let ys: Vec<&str> = h.iter().map(|x| x.ysym.as_str()).collect();
        // the demo account: US options + stock, an ASX and an HK holding; simulated accounts never read
        assert!(ys.contains(&"NVDA") && ys.contains(&"BHP.AX") && ys.contains(&"0700.HK"), "{ys:?}");
        assert!(!ys.contains(&"TSLA"), "simulated account read: {ys:?}");
        let tencent = h.iter().find(|x| x.ysym == "0700.HK").unwrap();
        assert_eq!((tencent.code.as_str(), tencent.ccy, tencent.market), ("0700", "HKD", "HK"));
    }

    #[test]
    fn unreachable_opend_falls_back_to_the_config_list_fast() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        drop(l);
        let t = std::time::Instant::now();
        let (src, h) = load_from(Some(Ok(a)), &cfg());
        assert_eq!(src, Source::Config { why: "moomoo offline".into() });
        assert_eq!(src.chip(), "sample: moomoo offline");
        assert!(t.elapsed() < std::time::Duration::from_secs(3));
        assert_eq!(h.len(), 3);
        assert_eq!((h[1].code.as_str(), h[1].ccy, h[1].market, h[1].cost), ("BHP", "AUD", "ASX", Some(40.0)));
        assert_eq!((h[2].code.as_str(), h[2].ccy), ("0700", "HKD"));
        let (off, _) = load_from(None, &cfg());
        assert_eq!(off.chip(), "sample: moomoo off");
    }

    #[test]
    fn hk_asx_and_us_codes_map_to_yahoo() {
        let p = |code: &str, sec: Option<i64>, trd: Option<i64>| Pos { code: code.into(), qty: 1.0, sec_market: sec, trd_market: trd, ..Default::default() };
        let h = holding_from(1, &p("00005", None, None));
        assert_eq!((h.ysym.as_str(), h.code.as_str(), h.market, h.ccy), ("0005.HK", "0005", "HK", "HKD"));
        assert_eq!(holding_from(8, &p("VAS", None, None)).ysym, "VAS.AX");
        assert_eq!(holding_from(2, &p("AU.BHP", None, None)).ysym, "BHP.AX");
        assert_eq!(holding_from(2, &p("US.BRK.B", None, None)).ysym, "BRK-B");
        assert_eq!(holding_from(1, &p("IOZ", Some(61), None)).market, "ASX");
        assert!(holding_from(2, &p("US.NVDA261120C215000", None, None)).option);
        assert!(!holding_from(2, &p("US.NVDA", None, None)).option);
    }

}
