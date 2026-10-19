//! What a trader types -> one Yahoo listing, and how fresh its quote is. Pure functions: the network
//! side is `Yahoo::resolve` in live.rs, the app side `App::resolve_symbol` in app_live.rs.
//!
//! `005930 KS`, `7203 JT`, `700 HK`, `BHP AU`, `VOD LN` map through Bloomberg exchange codes.
//! A name (`SKHYNIX`, `TOYOTA`) goes through Yahoo search and is taken only on a clean match (the
//! code, or the name's leading words run together), home listing first: TOYOTA is 7203.T, not the ADR.
use crate::live::Hit;
use crate::model::Fresh;
use chrono::{DateTime, Utc};

/// Bloomberg exchange code -> Yahoo suffix ("" = no suffix, US). The first code per suffix is the one
/// shown after a ticker. CH (China) picks .SS or .SZ by the code.
const EXCH: &[(&str, &str)] = &[
    ("US", ""),
    ("UN", ""),
    ("UW", ""),
    ("UQ", ""),
    ("UA", ""),
    ("UP", ""),
    ("KS", ".KS"),
    ("KQ", ".KQ"),
    ("JP", ".T"),
    ("JT", ".T"),
    ("HK", ".HK"),
    ("AU", ".AX"),
    ("LN", ".L"),
    ("GY", ".DE"),
    ("GR", ".DE"),
    ("FP", ".PA"),
    ("NA", ".AS"),
    ("IM", ".MI"),
    ("SM", ".MC"),
    ("SW", ".SW"),
    ("SE", ".SW"),
    ("SS", ".ST"),
    ("DC", ".CO"),
    ("NO", ".OL"),
    ("FH", ".HE"),
    ("BB", ".BR"),
    ("ID", ".IR"),
    ("PL", ".LS"),
    ("CN", ".TO"),
    ("CT", ".TO"),
    ("TT", ".TW"),
    ("CH", ".SS"),
    ("IN", ".NS"),
    ("IS", ".NS"),
    ("IB", ".BO"),
    ("SP", ".SI"),
    ("NZ", ".NZ"),
    ("BZ", ".SA"),
    ("MM", ".MX"),
    ("SJ", ".JO"),
    ("TB", ".BK"),
    ("MK", ".KL"),
    ("IJ", ".JK"),
];

pub fn is_exch(t: &str) -> bool {
    EXCH.iter().any(|(c, _)| *c == t)
}

/// The Yahoo suffix a Bloomberg exchange code asks for ("" for US).
pub fn suffix(exch: &str) -> Option<&'static str> {
    EXCH.iter().find(|(c, _)| *c == exch).map(|(_, s)| *s)
}

/// `005930 KS` -> 005930.KS, `700 HK` -> 0700.HK, `BT/A LN` -> BT-A.L, `600519 CH` -> 600519.SS.
pub fn to_yahoo(code: &str, exch: &str) -> Option<String> {
    let suf = suffix(exch)?;
    let code = code.replace('/', "-");
    Some(match exch {
        "HK" if code.chars().all(|c| c.is_ascii_digit()) => format!("{code:0>4}.HK"),
        "CH" => format!("{code}{}", if code.starts_with(['6', '9']) { ".SS" } else { ".SZ" }),
        _ => format!("{code}{suf}"),
    })
}

/// Bloomberg country/exchange code for a Yahoo symbol: 000660.KS -> KS, 7203.T -> JP, NVDA -> US.
pub fn country(sym: &str) -> &'static str {
    let Some((_, s)) = sym.rsplit_once('.') else { return "US" };
    if s == "SZ" {
        return "CH";
    }
    let dot = format!(".{s}");
    EXCH.iter().find(|(_, x)| *x == dot).map(|(c, _)| *c).unwrap_or("")
}

/// Does a Yahoo symbol sit on the exchange a suffix names?
fn on_exchange(sym: &str, suf: &str) -> bool {
    match suf {
        "" => !sym.contains('.') && !sym.starts_with('^') && !sym.contains('='),
        ".SS" => sym.ends_with(".SS") || sym.ends_with(".SZ"),
        s => sym.ends_with(s),
    }
}

/// Yahoo exchange code -> the name a trader uses; falls back to Yahoo's full name.
pub fn exch_label(code: &str, full: &str) -> String {
    let l = match code {
        "NMS" | "NGM" | "NCM" | "NAS" => "NASDAQ",
        "NYQ" | "NYS" => "NYSE",
        "ASE" => "NYSE American",
        "PCX" => "NYSE Arca",
        "BTS" => "Cboe BZX",
        "PNK" | "OQB" | "OQX" => "OTC",
        "KSC" => "KRX",
        "KOE" => "KOSDAQ",
        "JPX" => "TSE",
        "OSA" => "OSE",
        "HKG" => "HKEX",
        "ASX" => "ASX",
        "LSE" => "LSE",
        "GER" => "XETRA",
        "FRA" => "Frankfurt",
        "PAR" => "Euronext Paris",
        "AMS" => "Euronext Amsterdam",
        "TOR" => "TSX",
        "TAI" => "TWSE",
        "SHH" => "SSE",
        "SHZ" => "SZSE",
        "NSI" => "NSE",
        "BSE" => "BSE",
        "SNP" => "S&P",
        "DJI" => "Dow Jones",
        "CCC" => "crypto",
        "CXI" => "Cboe",
        _ => "",
    };
    if !l.is_empty() {
        l.into()
    } else if !full.is_empty() {
        full.into()
    } else {
        code.into()
    }
}

const US_PRIMARY: &[&str] = &["NMS", "NGM", "NCM", "NYQ", "ASE", "PCX", "BTS", "NAS", "NYS"];
/// Home exchanges where a foreign company's line is rare (no TSX/NEO CDRs, Xetra, Frankfurt, BDRs).
const HOME: &[&str] = &[
    "KSC", "KOE", "JPX", "HKG", "TAI", "TWO", "SHH", "SHZ", "NSI", "BSE", "ASX", "LSE", "AMS", "PAR", "MIL", "EBS", "STO", "CPH",
    "OSL", "HEL", "MCE", "BRU", "LIS", "ISE", "JNB", "SES", "KLS", "JKT", "NZE",
];

/// 0 = a home exchange abroad, 1 = a US primary exchange (and indices), 2 = secondary (OTC, GDS, Frankfurt…).
pub fn tier(h: &Hit) -> u8 {
    // international segments are not home listings: London's 0xxx order book, Milan's 1xxx global market
    let intl = (h.exch == "LSE" && h.symbol.starts_with('0')) || (h.exch == "MIL" && h.symbol.starts_with(|c: char| c.is_ascii_digit()));
    if HOME.contains(&h.exch.as_str()) && !intl {
        0
    } else if US_PRIMARY.contains(&h.exch.as_str()) || h.symbol.starts_with('^') {
        1
    } else {
        2
    }
}

fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(|w| w.to_uppercase()).collect()
}

const SUFFIXES: &[&str] = &[
    "INC", "CORP", "CORPORATION", "CO", "COMPANY", "LTD", "LIMITED", "PLC", "HOLDINGS", "HOLDING", "GROUP", "SA", "AG", "NV", "SE",
    "THE", "AKTIENGESELLSCHAFT", "GDS", "GDR", "ADR", "ADS", "ORD", "NPV", "R",
];

/// One key per company: SK hynix Inc. == SKhynix GDS == "skhynix".
pub fn company_key(name: &str) -> String {
    words(name).into_iter().filter(|w| !SUFFIXES.contains(&w.as_str())).collect::<String>()
}

/// The code part of a Yahoo symbol: 000660.KS -> 000660, ^N225 -> N225.
fn code(sym: &str) -> &str {
    let s = sym.trim_start_matches('^');
    s.split('.').next().unwrap_or(s)
}

/// 2 = the code or the whole company name, 1 = the name's leading words run together, 0 = no match.
/// NIK is not NIKE: a near miss is a suggestion, never a silent pick.
pub fn name_match(q: &str, h: &Hit) -> u8 {
    let q: String = q.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    if q.is_empty() {
        return 0;
    }
    if code(&h.symbol) == q || company_key(&h.name) == q {
        return 2;
    }
    for name in [&h.name, &h.alt] {
        let mut run = String::new();
        for w in words(name) {
            run.push_str(&w);
            if run == q {
                return 1;
            }
            if run.len() >= q.len() {
                break;
            }
        }
    }
    0
}

fn pickable(h: &Hit) -> bool {
    matches!(h.kind.to_uppercase().as_str(), "EQUITY" | "ETF" | "INDEX")
}

/// The hit a typed name cleanly matches (exact company or code first), or None.
pub fn seed(q: &str, hits: &[Hit]) -> Option<Hit> {
    let ok: Vec<&Hit> = hits.iter().filter(|h| pickable(h)).collect();
    (1..=2).rev().find_map(|m| ok.iter().find(|h| name_match(q, h) == m)).map(|h| (*h).clone())
}

/// The listing a typed name means, or None: the clean match, then that company's home listing.
pub fn pick(q: &str, hits: &[Hit], suf: Option<&str>) -> Option<Hit> {
    pick_company(&seed(q, hits)?, hits, suf)
}

/// Among `hits`, the same company as `seed`: home exchange abroad, else US primary, else the first.
pub fn pick_company(seed: &Hit, hits: &[Hit], suf: Option<&str>) -> Option<Hit> {
    let key = company_key(&seed.name);
    let group: Vec<&Hit> = hits
        .iter()
        .filter(|h| pickable(h) && (h.symbol == seed.symbol || (!key.is_empty() && company_key(&h.name) == key)))
        .filter(|h| suf.is_none_or(|s| on_exchange(&h.symbol, s)))
        .collect();
    (0..=2).find_map(|t| group.iter().find(|h| tier(h) == t)).map(|h| (*h).clone())
}

/// A name to search again by: "SKhynix    GDS" -> "SK hynix" (case runs split, receipt words dropped).
pub fn search_name(name: &str) -> String {
    let mut out = String::new();
    let cs: Vec<char> = name.chars().collect();
    for (i, &c) in cs.iter().enumerate() {
        // "SKhynix" -> "SK hynix", "SamsungElec" -> "Samsung Elec"
        let after_caps = i >= 2 && c.is_lowercase() && cs[i - 1].is_uppercase() && cs[i - 2].is_uppercase();
        let after_lower = i >= 1 && c.is_uppercase() && cs[i - 1].is_lowercase();
        if after_caps || after_lower {
            out.push(' ');
        }
        out.push(c);
    }
    out.split_whitespace()
        .filter(|w| !["GDS", "GDR", "ADR", "ADS", "ORD", "NPV", "R"].contains(&w.to_uppercase().as_str()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// "no symbol NIK · did you mean NKE NIKE, ^N225 Nikkei 225"
pub fn no_symbol(q: &str, hits: &[Hit]) -> String {
    let mut sug: Vec<&Hit> = vec![];
    for h in hits.iter().filter(|h| pickable(h)) {
        if !sug.iter().any(|x| x.symbol == h.symbol) {
            sug.push(h);
        }
    }
    sug.extend(hits.iter().filter(|h| !pickable(h) && h.kind.to_uppercase() != "OPTION"));
    let s: Vec<String> = sug.iter().take(2).map(|h| format!("{} {}", h.symbol, h.name.chars().take(24).collect::<String>())).collect();
    if s.is_empty() { format!("no symbol {q}") } else { format!("no symbol {q} · did you mean {}", s.join(", ")) }
}

// ---------------------------------------------------------------- no options on Yahoo

/// The only indices Yahoo lists options for (^GSPC trades as ^SPX).
const OPT_INDICES: &[&str] = &["^GSPC", "^SPX", "^NDX", "^RUT", "^VIX", "^XSP", "^OEX"];

/// No options on Yahoo -> the US-listed fund a trader uses instead.
const FUND_PROXY: &[(&str, &str)] = &[
    ("^N225", "EWJ"),
    ("^HSI", "FXI"),
    ("^AXJO", "EWA"),
    ("^KS11", "EWY"),
    ("^FTSE", "EWU"),
    ("^GDAXI", "EWG"),
    ("^FCHI", "EWQ"),
    ("^STOXX50E", "FEZ"),
    ("^TWII", "EWT"),
    ("^NSEI", "INDA"),
    ("^BSESN", "INDA"),
    ("000001.SS", "ASHR"),
    ("^GSPTSE", "EWC"),
    ("^BVSP", "EWZ"),
    ("^MXX", "EWW"),
    ("^STI", "EWS"),
    ("^IBEX", "EWP"),
    ("FTSEMIB.MI", "EWI"),
    ("^AEX", "EWN"),
    ("^SSMI", "EWL"),
    ("^DJI", "DIA"),
    ("^IXIC", "QQQ"),
    ("BTC-USD", "IBIT"),
    ("ETH-USD", "ETHA"),
    ("DX-Y.NYB", "UUP"),
    ("EURUSD=X", "FXE"),
    ("JPY=X", "FXY"),
    ("GBPUSD=X", "FXB"),
    ("AUDUSD=X", "FXA"),
    ("CAD=X", "FXC"),
    ("CHF=X", "FXF"),
    ("CL=F", "USO"),
    ("BZ=F", "BNO"),
    ("NG=F", "UNG"),
    ("GC=F", "GLD"),
    ("SI=F", "SLV"),
    ("ES=F", "SPY"),
    ("NQ=F", "QQQ"),
    ("YM=F", "DIA"),
    ("RTY=F", "IWM"),
    ("ZN=F", "IEF"),
    ("ZB=F", "TLT"),
];

/// An index, crypto, FX or futures line: no options on Yahoo, known before asking.
pub fn no_options_up_front(sym: &str, index: bool) -> bool {
    let s = sym.to_uppercase();
    let shaped = s.starts_with('^') || s.contains('=') || s.ends_with("-USD") || FUND_PROXY.iter().any(|p| p.0 == s);
    (index || shaped) && !OPT_INDICES.contains(&s.as_str())
}

/// A listing outside the US (005930.KS, BHP.AX): Yahoo has no options for it.
pub fn foreign(sym: &str) -> bool {
    sym.contains('.') && !sym.starts_with('^') && country(sym) != "US"
}

/// The tradeable US line known without asking: the country fund, or a foreign stock's ADR.
pub fn known_proxy(sym: &str) -> Option<&'static str> {
    let s = sym.to_uppercase();
    FUND_PROXY.iter().find(|p| p.0 == s).map(|p| p.1).or_else(|| crate::rvdata::ADR_PAIRS.iter().find(|p| p.1 == s).map(|p| p.0))
}

/// A foreign stock's US lines (same company, no suffix), US primary before OTC: 000660.KS -> SKHY.
pub fn us_lines(home: &Hit, hits: &[Hit]) -> Vec<String> {
    let key = company_key(&home.name);
    let mut out: Vec<&Hit> = hits.iter().filter(|h| pickable(h) && !key.is_empty() && company_key(&h.name) == key && on_exchange(&h.symbol, "")).collect();
    out.sort_by_key(|h| tier(h));
    let mut syms: Vec<String> = vec![];
    for h in out {
        if !syms.contains(&h.symbol) {
            syms.push(h.symbol.clone());
        }
    }
    syms
}

/// "no listed options for NKY on Yahoo · EWJ OMON ⏎" (`go` = the command ⏎ runs)
pub fn no_options(code: &str, go: Option<&str>) -> String {
    match go {
        Some(g) => format!("no listed options for {code} on Yahoo · {g} ⏎"),
        None => format!("no listed options for {code} on Yahoo"),
    }
}

// ---------------------------------------------------------------- freshness

fn tz_label(f: &Fresh) -> String {
    match f.tz.as_str() {
        "America/New_York" | "America/Toronto" => "ET".into(),
        "America/Chicago" => "CT".into(),
        _ if f.tz_short.is_empty() => "UTC".into(),
        _ => f.tz_short.clone(),
    }
}

fn is_us(f: &Fresh) -> bool {
    f.tz == "America/New_York" || f.tz == "America/Chicago"
}

/// How old a quote is, in a trader's words: "15m delayed · 10:42 ET", "close Fri 16:00 ET",
/// "pre 08:12 ET 182.40 +0.6%", "KRX 20m delayed · 12:08 KST", "KRX close 15:30 KST".
/// `last` is the regular-session price (for the pre/post move).
pub fn fresh_text(f: &Fresh, last: f64, now: DateTime<Utc>) -> String {
    let tz: chrono_tz::Tz = f.tz.parse().unwrap_or(chrono_tz::UTC);
    let at = |t: i64| {
        let lt = DateTime::<Utc>::from_timestamp(t, 0).unwrap_or(now).with_timezone(&tz);
        let day = if lt.date_naive() != now.with_timezone(&tz).date_naive() { lt.format("%a ").to_string() } else { String::new() };
        format!("{day}{} {}", lt.format("%H:%M"), tz_label(f))
    };
    let ex = if is_us(f) || f.exch == "CCC" || f.exch.is_empty() { String::new() } else { format!("{} ", exch_label(&f.exch, "")) };
    let state = match f.state.as_str() {
        "" if now.timestamp() - f.time < 30 * 60 => "REGULAR",
        "" => "CLOSED",
        s => s,
    };
    match (state, f.ext) {
        ("REGULAR", _) if f.delay > 0 => format!("{ex}{}m delayed · {}", f.delay, at(f.time)),
        ("REGULAR", _) => format!("{ex}{}", at(f.time)),
        (_, Some((k, p, t))) if last != 0.0 => {
            let mv = (p / last - 1.0) * 100.0;
            format!("{k} {} {} {}{:.1}%", at(t), crate::model::num(p, if p < 10.0 { 3 } else { 2 }, true), if mv >= 0.0 { "+" } else { "−" }, mv.abs())
        }
        _ => format!("{ex}close {}", at(f.time)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn hit(sym: &str, name: &str, exch: &str, kind: &str) -> Hit {
        Hit { symbol: sym.into(), name: name.into(), exchange: exch.into(), kind: kind.into(), exch: exch.into(), alt: String::new() }
    }

    #[test]
    fn bloomberg_codes() {
        assert_eq!(to_yahoo("005930", "KS").unwrap(), "005930.KS");
        assert_eq!(to_yahoo("7203", "JT").unwrap(), "7203.T");
        assert_eq!(to_yahoo("7203", "JP").unwrap(), "7203.T");
        assert_eq!(to_yahoo("700", "HK").unwrap(), "0700.HK");
        assert_eq!(to_yahoo("BHP", "AU").unwrap(), "BHP.AX");
        assert_eq!(to_yahoo("VOD", "LN").unwrap(), "VOD.L");
        assert_eq!(to_yahoo("BT/A", "LN").unwrap(), "BT-A.L");
        assert_eq!(to_yahoo("000001", "CH").unwrap(), "000001.SZ");
        assert_eq!(to_yahoo("NVDA", "US").unwrap(), "NVDA");
        assert!(to_yahoo("NVDA", "GP").is_none());
        assert_eq!(country("000660.KS"), "KS");
        assert_eq!(country("7203.T"), "JP");
        assert_eq!(country("0700.HK"), "HK");
        assert_eq!(country("BRK-B"), "US");
        assert_eq!(country("SAP.DE"), "GY");
        // no exchange code collides with a function
        for (c, _) in EXCH {
            assert!(!crate::app::is_func(c), "{c}");
        }
    }

    #[test]
    fn names_resolve_to_home_listings() {
        // Yahoo's answers for SK hynix (search "SK hynix") and TOYOTA, trimmed
        let sk = vec![
            hit("SKHY", "SK hynix Inc.", "NMS", "Equity"),
            hit("000660.KS", "SK hynix Inc.", "KSC", "Equity"),
            hit("SKUU", "GraniteShares 2x Long SK Hynix Daily ETF", "NGM", "Etf"),
            hit("HY9H.F", "SK hynix Inc.", "FRA", "Equity"),
        ];
        let gds = vec![hit("HYNSE-USD.LU", "SKhynix GDS", "LUX", "Equity")];
        let seed = pick("SKHYNIX", &gds, None).unwrap();
        assert_eq!(tier(&seed), 2, "a GDS is not the home listing");
        assert_eq!(search_name(&seed.name), "SK hynix");
        assert_eq!(pick_company(&seed, &sk, None).unwrap().symbol, "000660.KS");
        let toyota = vec![
            hit("TM", "Toyota Motor Corporation", "NYQ", "Equity"),
            hit("7203.T", "Toyota Motor Corporation", "JPX", "Equity"),
            hit("TOYOF", "Toyota Motor Corporation", "PNK", "Equity"),
        ];
        assert_eq!(pick("TOYOTA", &toyota, None).unwrap().symbol, "7203.T");
        assert_eq!(pick("TOYOTA", &toyota, Some("")).unwrap().symbol, "TM");
        // a US company's CDRs and Xetra lines are not home listings
        let msft = vec![
            hit("MSFT", "Microsoft Corporation", "NMS", "Equity"),
            hit("MSFT.TO", "Microsoft Corporation", "TOR", "Equity"),
            hit("MSF.DE", "Microsoft Corporation", "GER", "Equity"),
        ];
        assert_eq!(pick("MICROSOFT", &msft, None).unwrap().symbol, "MSFT");
        let fig = vec![hit("FIG", "Figma, Inc.", "NYQ", "Equity"), hit("1FIG.MI", "Figma, Inc.", "MIL", "Equity")];
        assert_eq!(pick("FIGMA", &fig, None).unwrap().symbol, "FIG");
        let samsung = vec![hit("005930.KS", "Samsung Electronics Co., Ltd.", "KSC", "Equity"), hit("005930-USD", "Samsung", "CCC", "Cryptocurrency")];
        assert_eq!(pick("005930", &samsung, None).unwrap().symbol, "005930.KS");
        // the exact company beats a longer name with the same first word
        let siemens = vec![hit("ENR.DE", "Siemens Energy AG", "GER", "Equity"), hit("SIE.DE", "Siemens Aktiengesellschaft", "GER", "Equity")];
        assert_eq!(pick("SIEMENS", &siemens, None).unwrap().symbol, "SIE.DE");
    }

    #[test]
    fn glued_names_and_typos() {
        // Yahoo's answers, trimmed: search SAMSUNGELEC; search TOYO (TOYOTAMOTOR finds nothing); search NVID (NVIDA finds nothing)
        let mut sam = hit("005930.KS", "Samsung Electronics Co., Ltd.", "KSC", "Equity");
        sam.alt = "SamsungElec".into();
        let mut mech = hit("009150.KS", "Samsung Electro-Mechanics Co., Ltd.", "KSC", "Equity");
        mech.alt = "SamsungElecMech".into();
        assert_eq!(pick("SAMSUNGELEC", &[sam.clone(), mech], None).unwrap().symbol, "005930.KS");
        let toyo = vec![
            hit("TOYO", "TOYO Co., Ltd.", "NCM", "Equity"),
            hit("TM", "Toyota Motor Corporation", "NYQ", "Equity"),
            hit("7203.T", "Toyota Motor Corporation", "JPX", "Equity"),
            hit("6330.T", "Toyo Engineering Corporation", "JPX", "Equity"),
        ];
        assert_eq!(pick("TOYOTAMOTOR", &toyo, None).unwrap().symbol, "7203.T");
        assert_eq!(pick("TENCENTHOLDINGS", &[hit("TCEHY", "Tencent Holdings Limited", "PNK", "Equity"), hit("0700.HK", "Tencent Holdings Limited", "HKG", "Equity")], None).unwrap().symbol, "0700.HK");
        let nvid = vec![hit("NVDA", "NVIDIA Corporation", "NMS", "Equity"), hit("NVD.DE", "NVIDIA Corporation", "GER", "Equity")];
        assert!(pick("NVIDA", &nvid, None).is_none(), "a typo is never a silent pick");
        assert!(pick("SKHYNX", &[hit("SKHY", "SK hynix Inc.", "NMS", "Equity")], None).is_none());
        assert!(pick("TOYOT", &toyo, None).is_none());
        assert_eq!(search_name("SamsungElec"), "Samsung Elec");
    }

    #[test]
    fn near_misses_are_suggestions() {
        let nik = vec![hit("NKE", "NIKE, Inc.", "NYQ", "Equity"), hit("NIY=F", "Nikkei/Yen Futures", "CME", "Future"), hit("^N225", "Nikkei 225", "OSA", "Index")];
        assert!(pick("NIK", &nik, None).is_none());
        assert_eq!(no_symbol("NIK", &nik), "no symbol NIK · did you mean NKE NIKE, Inc., ^N225 Nikkei 225");
        assert_eq!(no_symbol("XQZZY", &[]), "no symbol XQZZY");
        assert_eq!(pick("NIKKEI", &nik, None).unwrap().symbol, "^N225");
    }

    #[test]
    fn options_proxies() {
        assert!(no_options_up_front("^N225", true));
        assert!(no_options_up_front("BTC-USD", true));
        assert!(no_options_up_front("EURUSD=X", false));
        assert!(no_options_up_front("CL=F", false));
        assert!(!no_options_up_front("^GSPC", true));
        assert!(!no_options_up_front("^NDX", true));
        assert!(!no_options_up_front("NVDA", false));
        assert!(!no_options_up_front("005930.KS", false), "a foreign stock is learnt from the fetch");
        assert_eq!(known_proxy("^N225"), Some("EWJ"));
        assert_eq!(known_proxy("2330.TW"), Some("TSM"));
        assert_eq!(known_proxy("BHP.AX"), Some("BHP"));
        assert_eq!(known_proxy("7203.T"), Some("TM"));
        assert_eq!(known_proxy("005930.KS"), None);
        assert!(foreign("005930.KS") && foreign("BHP.AX") && !foreign("BRK-B") && !foreign("^N225") && !foreign("NVDA"));
        let home = hit("000660.KS", "SK hynix Inc.", "KSC", "Equity");
        let sk = vec![
            hit("HY9H.F", "SK hynix Inc.", "FRA", "Equity"),
            hit("SKUU", "GraniteShares 2x Long SK Hynix Daily ETF", "NGM", "Etf"),
            hit("SKHY", "SK hynix Inc.", "NMS", "Equity"),
            hit("000660.KS", "SK hynix Inc.", "KSC", "Equity"),
        ];
        assert_eq!(us_lines(&home, &sk), vec!["SKHY"]);
        assert_eq!(no_options("NKY", Some("EWJ OMON")), "no listed options for NKY on Yahoo · EWJ OMON ⏎");
        assert_eq!(no_options("005930 KS", None), "no listed options for 005930 KS on Yahoo");
    }

    fn fr(state: &str, time: DateTime<Utc>, delay: i64, tz: &str, short: &str, exch: &str) -> Fresh {
        Fresh { state: state.into(), time: time.timestamp(), delay, tz: tz.into(), tz_short: short.into(), exch: exch.into(), ext: None }
    }

    #[test]
    fn freshness_words() {
        let ny = chrono_tz::America::New_York;
        let seoul = chrono_tz::Asia::Seoul;
        let mon = ny.with_ymd_and_hms(2026, 10, 19, 10, 45, 0).unwrap().with_timezone(&Utc);
        let t = ny.with_ymd_and_hms(2026, 10, 19, 10, 42, 0).unwrap().with_timezone(&Utc);
        assert_eq!(fresh_text(&fr("REGULAR", t, 15, "America/New_York", "EDT", "NMS"), 1.0, mon), "15m delayed · 10:42 ET");
        assert_eq!(fresh_text(&fr("REGULAR", t, 0, "America/New_York", "EDT", "NMS"), 1.0, mon), "10:42 ET");
        let fri = ny.with_ymd_and_hms(2026, 10, 16, 16, 0, 0).unwrap().with_timezone(&Utc);
        assert_eq!(fresh_text(&fr("CLOSED", fri, 15, "America/New_York", "EDT", "NMS"), 1.0, mon), "close Fri 16:00 ET");
        let mut pre = fr("PRE", fri, 15, "America/New_York", "EDT", "NMS");
        pre.ext = Some(("pre", 101.0, ny.with_ymd_and_hms(2026, 10, 19, 8, 12, 0).unwrap().timestamp()));
        let mon_pre = ny.with_ymd_and_hms(2026, 10, 19, 8, 15, 0).unwrap().with_timezone(&Utc);
        assert_eq!(fresh_text(&pre, 100.0, mon_pre), "pre 08:12 ET 101.00 +1.0%");
        let krx_close = seoul.with_ymd_and_hms(2026, 10, 19, 15, 30, 0).unwrap().with_timezone(&Utc);
        let later = seoul.with_ymd_and_hms(2026, 10, 19, 18, 0, 0).unwrap().with_timezone(&Utc);
        assert_eq!(fresh_text(&fr("CLOSED", krx_close, 20, "Asia/Seoul", "KST", "KSC"), 1.0, later), "KRX close 15:30 KST");
        let krx_open = seoul.with_ymd_and_hms(2026, 10, 19, 12, 8, 0).unwrap().with_timezone(&Utc);
        assert_eq!(fresh_text(&fr("REGULAR", krx_open, 20, "Asia/Seoul", "KST", "KSC"), 1.0, later), "KRX 20m delayed · 12:08 KST");
        // chart fallback: no state, judged by age
        assert_eq!(fresh_text(&fr("", fri, 0, "America/New_York", "EDT", "NMS"), 1.0, mon), "close Fri 16:00 ET");
    }
}
