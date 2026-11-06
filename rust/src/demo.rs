//! Fake market data, deterministic (seeded) so screenshots are stable. No network.
use crate::model::*;
use chrono::{Datelike, Duration, NaiveDateTime, Timelike, Weekday};

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn gauss(&mut self, mu: f64, sigma: f64) -> f64 {
        let u1 = self.uniform().max(1e-12);
        let u2 = self.uniform();
        mu + sigma * (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

const POINTS: [usize; 5] = [390, 390, 176, 126, 252];
const SPAN_DAYS: [f64; 5] = [1.0, 5.0, 22.0, 126.0, 252.0];

fn bridge(rng: &mut Rng, n: usize, sigma: f64, total: f64) -> Vec<f64> {
    let mut w = vec![0.0];
    for _ in 0..n - 1 {
        let l = *w.last().unwrap();
        w.push(l + rng.gauss(0.0, sigma));
    }
    let end = *w.last().unwrap();
    w.iter()
        .enumerate()
        .map(|(i, x)| {
            let t = i as f64 / (n - 1) as f64;
            x - t * end + t * total
        })
        .collect()
}

fn make_series(rng: &mut Rng, s: &mut Security) {
    for tf in Tf::ALL {
        let (n, days) = (POINTS[tf.idx()], SPAN_DAYS[tf.idx()]);
        let total = if tf == Tf::D1 {
            let gap = rng.gauss(0.0, s.daily_vol * 0.3);
            (s.last / s.prev_close()).ln() - gap
        } else {
            rng.gauss(0.0006 * days, s.daily_vol * days.sqrt() * 0.8)
        };
        let sigma = s.daily_vol * days.sqrt() / (n as f64).sqrt() * 1.15;
        let path = bridge(rng, n, sigma, total);
        let start = s.last / path[n - 1].exp();
        s.series[tf.idx()] = path.iter().map(|p| start * p.exp()).collect();
        let vols = (0..n)
            .map(|i| {
                let shape = match tf {
                    Tf::D1 | Tf::D5 => {
                        let k = if tf == Tf::D5 { (i % 78) as f64 / 77.0 } else { i as f64 / (n - 1) as f64 };
                        1.0 + 2.2 * (k - 0.5).powi(2) * 4.0
                    }
                    _ => 1.0,
                };
                (shape * rng.gauss(0.0, 0.45).exp()).max(0.05)
            })
            .collect();
        s.volumes[tf.idx()] = vols;
    }
    // 6M is the back half of 1Y so the two views agree
    let y = &s.series[Tf::Y1.idx()];
    s.series[Tf::M6.idx()] = y[y.len() - 126..].to_vec();
    let yv = &s.volumes[Tf::Y1.idx()];
    s.volumes[Tf::M6.idx()] = yv[yv.len() - 126..].to_vec();
    let m = &s.series[Tf::M1.idx()];
    let sp: Vec<f64> = m.iter().step_by(8).copied().collect();
    s.spark = sp[sp.len().saturating_sub(22)..].to_vec();
}

#[rustfmt::skip]
const RAW: &[(&str, &str, &str, f64, f64, f64, f64, f64, f64, &str, f64)] = &[
    ("NVDA", "NVIDIA Corp", "NASDAQ", 183.42, 2.31, 212.4, 188.0, 4470.0, 52.1, "Semiconductors", 0.026),
    ("AAPL", "Apple Inc", "NASDAQ", 247.10, -0.44, 48.2, 55.1, 3670.0, 37.4, "Hardware", 0.014),
    ("MSFT", "Microsoft Corp", "NASDAQ", 513.77, 0.62, 19.8, 21.3, 3820.0, 37.9, "Software", 0.013),
    ("AMZN", "Amazon.com Inc", "NASDAQ", 221.35, 1.18, 41.0, 44.7, 2360.0, 33.6, "Internet Retail", 0.018),
    ("GOOGL", "Alphabet Inc A", "NASDAQ", 251.06, -1.07, 33.5, 30.9, 3040.0, 26.8, "Internet", 0.017),
    ("META", "Meta Platforms", "NASDAQ", 712.88, 0.19, 11.2, 12.6, 1790.0, 25.9, "Internet", 0.020),
    ("TSLA", "Tesla Inc", "NASDAQ", 438.69, -3.12, 98.7, 87.2, 1460.0, 241.0, "Autos", 0.035),
    ("AVGO", "Broadcom Inc", "NASDAQ", 349.33, 1.74, 22.6, 19.4, 1650.0, 88.3, "Semiconductors", 0.024),
    ("JPM", "JPMorgan Chase", "NYSE", 302.41, 0.08, 8.9, 9.6, 830.0, 15.2, "Banks", 0.012),
    ("TSM", "Taiwan Semi ADR", "NYSE", 296.15, 2.88, 15.3, 13.1, 1540.0, 31.0, "Semiconductors", 0.022),
    ("BHP", "BHP Group", "ASX", 42.18, -0.71, 7.4, 8.2, 214.0, 12.4, "Materials", 0.015),
    ("CBA", "Commonwealth Bank", "ASX", 171.62, 0.35, 2.1, 2.4, 287.0, 27.7, "Banks", 0.011),
];

/// code, name, last, chg%, decimals, kind label, daily vol, yahoo symbol
#[rustfmt::skip]
pub const INDICES: &[(&str, &str, f64, f64, u8, &str, f64, &str)] = &[
    ("SPX", "S&P 500", 6_412.37, 0.42, 2, "US equity index", 0.009, "^GSPC"),
    ("NDX", "Nasdaq 100", 23_118.90, 0.81, 2, "US equity index", 0.012, "^NDX"),
    ("DJI", "Dow Jones", 45_206.14, -0.12, 2, "US equity index", 0.008, "^DJI"),
    ("NKY", "Nikkei 225", 41_877.25, 1.07, 2, "Japan equity index", 0.013, "^N225"),
    ("HSI", "Hang Seng", 26_340.61, -0.64, 2, "Hong Kong equity index", 0.015, "^HSI"),
    ("AS51", "ASX 200", 8_912.40, 0.23, 2, "Australia equity index", 0.008, "^AXJO"),
    ("DXY", "US Dollar Index", 98.214, -0.18, 3, "Currency index", 0.004, "DX-Y.NYB"),
    ("AUDUSD", "AUD/USD", 0.6587, 0.31, 4, "FX spot", 0.006, "AUDUSD=X"),
    ("WTI", "WTI Crude", 61.84, -1.42, 2, "Commodity future", 0.02, "CL=F"),
    ("XAU", "Gold spot", 3_921.55, 0.57, 2, "Commodity future", 0.01, "GC=F"),
    ("BTC", "Bitcoin", 112_480.0, 2.14, 0, "Crypto spot", 0.03, "BTC-USD"),
];

pub fn load() -> (Vec<Security>, Vec<Security>) {
    let mut rng = Rng::new(7);
    let mut secs = vec![];
    for &(t, name, ex, last, chg, vol, avg, cap, pe, sector, dvol) in RAW {
        let mut s = Security::new(t, name, Kind::Equity);
        s.exchange = ex.into();
        s.last = last;
        s.chg_pct = chg;
        s.volume = vol * 1e6;
        s.avg_volume = avg * 1e6;
        s.mkt_cap = cap * 1e9;
        s.pe = pe;
        s.sector = sector.into();
        s.daily_vol = dvol;
        s.yahoo = if ex == "ASX" { format!("{t}.AX") } else { t.into() };
        make_series(&mut rng, &mut s);
        secs.push(s);
    }
    let mut idx = vec![];
    for &(code, name, last, chg, dec, label, dvol, yahoo) in INDICES {
        let mut s = Security::new(code, name, Kind::Index);
        s.exchange = "INDEX".into();
        s.last = last;
        s.chg_pct = chg;
        s.fmt = PxFmt(dec);
        s.sector = label.into();
        s.daily_vol = dvol;
        s.yahoo = yahoo.into();
        make_series(&mut rng, &mut s);
        idx.push(s);
    }
    (secs, idx)
}

/// Timestamps for each point of a series (US session times, fake).
pub fn axis_times(tf: Tf, n: usize, now: NaiveDateTime) -> Vec<NaiveDateTime> {
    let at = |d: NaiveDateTime, h: u32, m: u32| d.with_hour(h).unwrap().with_minute(m).unwrap().with_second(0).unwrap();
    let weekday = |d: &NaiveDateTime| !matches!(d.weekday(), Weekday::Sat | Weekday::Sun);
    match tf {
        Tf::D1 => {
            let start = at(now, 9, 30);
            (0..n).map(|i| start + Duration::minutes(i as i64)).collect()
        }
        Tf::D5 => {
            let mut days = vec![];
            let mut d = now;
            while days.len() < 5 {
                if weekday(&d) {
                    days.push(d);
                }
                d -= Duration::days(1);
            }
            days.reverse();
            days.iter()
                .flat_map(|d| {
                    let base = at(*d, 9, 30);
                    (0..78).map(move |j| base + Duration::minutes(5 * j))
                })
                .collect()
        }
        _ => {
            let want = if tf == Tf::M1 { n / 8 } else { n };
            let mut out = vec![];
            let mut d = now;
            while out.len() < want {
                if weekday(&d) {
                    out.push(d);
                }
                d -= Duration::days(1);
            }
            out.reverse();
            if tf == Tf::M1 {
                out.iter().flat_map(|d| (0..8).map(move |j| at(*d, 9 + j, 30))).collect()
            } else {
                out
            }
        }
    }
}

// ---------------------------------------------------------------- news

#[rustfmt::skip]
const NEWS: &[(&str, &[(&str, i64, &str, i8)])] = &[
    ("NVDA", &[
        ("BBG", 4, "Nvidia extends rally as hyperscaler capex guides top $400B for 2027", 1),
        ("RTRS", 19, "TSMC says CoWoS capacity for Nvidia Rubin sold out through next year", 1),
        ("DJ", 47, "Nvidia options skew turns call-heavy ahead of GTC DC keynote", 0),
        ("FT", 88, "US weighs tighter export licences on advanced AI chips to Gulf states", -1),
        ("WSJ", 140, "Inside Nvidia's push to sell whole data centres, not just GPUs", 0),
        ("CNBC", 205, "Analyst lifts Nvidia target to $240, citing networking attach rates", 1),
        ("RTRS", 330, "China customs data show sharp drop in H20-class GPU imports", -1),
        ("BBG", 610, "Nvidia's Huang to meet Korean memory makers on HBM4 supply", 0),
    ]),
    ("TSLA", &[
        ("RTRS", 6, "Tesla slides after Q3 deliveries miss as Europe registrations fall 18%", -1),
        ("BBG", 33, "Robotaxi expansion to Phoenix delayed pending state approval", -1),
        ("CNBC", 71, "Musk says Optimus production line to start in Fremont next quarter", 1),
        ("WSJ", 160, "Tesla energy storage deployments hit record 12.4 GWh", 1),
        ("DJ", 300, "Short interest in Tesla climbs to highest since early 2024", 0),
    ]),
    ("BHP", &[
        ("AFR", 12, "BHP flags softer iron ore guidance as China steel output cools", -1),
        ("BBG", 58, "BHP, Lundin close in on Vicuña copper project final investment call", 1),
        ("RTRS", 190, "Iron ore futures dip below $100 on Dalian as port stocks build", -1),
        ("AFR", 420, "BHP chair says no appetite to revisit Anglo American bid", 0),
    ]),
    ("CBA", &[
        ("AFR", 9, "CBA trims fixed home loan rates ahead of expected RBA November cut", 0),
        ("BBG", 64, "CBA valuation stretches to 28x as foreign funds keep buying", -1),
        ("RTRS", 240, "Commonwealth Bank Q1 cash profit seen up 4%, deposit margins steady", 1),
    ]),
];

#[rustfmt::skip]
const GENERIC: &[(&str, &str, i8)] = &[
    ("BBG", "{n} shares move as traders position ahead of earnings next week", 0),
    ("RTRS", "{n} said to explore sale of non-core unit, sources say", 1),
    ("DJ", "{n} added to conviction buy list at major broker", 1),
    ("WSJ", "Regulators open inquiry into {n} pricing practices", -1),
    ("FT", "{n} CFO says spending discipline will continue into 2027", 0),
    ("CNBC", "Unusual options activity spotted in {n} weekly calls", 0),
    ("BBG", "{n} cut to neutral on valuation after 30% run", -1),
    ("RTRS", "{n} board approves $10B buyback extension", 1),
    ("DJ", "{n} insiders sold shares last week, filings show", -1),
    ("FT", "Activist builds small stake in {n}, people familiar say", 0),
    ("WSJ", "{n} wins large multi-year supply contract", 1),
    ("BBG", "{n} implied volatility drops to lowest in three months", 0),
];

#[rustfmt::skip]
pub const TOP_STORIES: &[(&str, i64, &str)] = &[
    ("BBG", 3, "Fed's Waller backs another 25bp cut, says labour market 'clearly cooling'"),
    ("RTRS", 15, "China October exports beat forecasts; yuan firms past 7.05"),
    ("NIKKEI", 22, "BOJ minutes show board split on timing of next hike"),
    ("FT", 41, "Brent heads for weekly loss as OPEC+ signals December output rise"),
    ("AFR", 58, "RBA's Bullock: inflation 'back in band' opens door to easing"),
    ("WSJ", 77, "Treasury refunding to lean on bills, keeping coupon sizes unchanged"),
    ("BBG", 96, "Hong Kong IPO pipeline swells to busiest quarter since 2021"),
    ("RTRS", 118, "ECB's Lagarde says policy 'in a good place' as inflation nears 2%"),
    ("FT", 150, "Private credit funds face first test as default rates tick higher"),
    ("CNBC", 190, "S&P 500 earnings season: 81% of reporters beat estimates so far"),
    ("NIKKEI", 230, "Toyota raises full-year outlook on weaker yen and hybrid demand"),
    ("AFR", 300, "Iron ore slips as China property starts fall for 19th month"),
];

#[rustfmt::skip]
const MACRO: &[(&str, i64, &str, i8)] = &[
    ("BBG", 2, "S&P 500 edges toward record as megacap tech offsets bank weakness", 1),
    ("RTRS", 11, "Treasury 10-year yield falls to 4.02% after soft retail sales print", 1),
    ("WSJ", 26, "Fed funds futures now price 80% chance of December cut", 1),
    ("DJ", 39, "VIX slips below 15 as dealers' gamma turns positive", 0),
    ("FT", 64, "Equity breadth narrows: top 10 stocks now 39% of S&P 500 weight", -1),
    ("CNBC", 82, "Small caps lag again as Russell 2000 falls 0.9%", -1),
    ("BBG", 115, "Buyback blackout window ends for most S&P 500 companies next week", 1),
    ("RTRS", 160, "Strategists lift year-end S&P 500 targets to as high as 7,000", 1),
    ("DJ", 210, "Energy sector drags as crude extends weekly decline", -1),
    ("WSJ", 280, "Corporate bond spreads tighten to tightest since 1998", 0),
    ("FT", 340, "Margin debt hits record, raising froth concerns", -1),
    ("BBG", 400, "Options volume on index products sets another daily record", 0),
];

#[rustfmt::skip]
const ASSET_NEWS: &[(&str, &[(&str, i64, &str, i8)])] = &[
    ("NKY", &[("NIKKEI", 8, "Nikkei 225 closes at record as exporters rally on weak yen", 1),
              ("BBG", 40, "BOJ's Ueda keeps door open to December hike", -1)]),
    ("HSI", &[("BBG", 14, "Hang Seng slides as property developers sink on funding worries", -1),
              ("RTRS", 55, "Southbound flows into Hong Kong stocks hit weekly record", 1)]),
    ("AS51", &[("AFR", 5, "ASX 200 lifts as banks offset miners; CBA hits fresh high", 1),
               ("AFR", 47, "RBA rate-cut bets firm after soft monthly CPI", 1)]),
    ("WTI", &[("RTRS", 7, "Oil heads for weekly loss as OPEC+ readies December supply hike", -1),
              ("BBG", 36, "US crude inventories rise 3.1M barrels, more than expected", -1)]),
    ("XAU", &[("BBG", 9, "Gold climbs as real yields fall and central banks keep buying", 1),
              ("FT", 70, "Gold ETF inflows on track for best quarter since 2020", 1)]),
    ("BTC", &[("BBG", 3, "Bitcoin tops $112,000 as spot ETF inflows resume", 1),
              ("CNBC", 44, "Crypto exchange volumes jump to six-month high", 0)]),
    ("DXY", &[("RTRS", 18, "Dollar softens as traders add to Fed easing bets", -1)]),
    ("AUDUSD", &[("AFR", 21, "Aussie dollar firms on strong China data", 1)]),
];

fn item(src: &str, age: i64, head: &str, sent: i8) -> NewsItem {
    NewsItem { src: src.into(), age_min: age, head: head.into(), sent: Some(sent) }
}

pub fn news_for(s: &Security) -> Vec<NewsItem> {
    if s.kind == Kind::Index {
        let mut v: Vec<NewsItem> = ASSET_NEWS
            .iter()
            .filter(|(c, _)| *c == s.ticker)
            .flat_map(|(_, l)| l.iter())
            .chain(MACRO.iter())
            .map(|&(a, b, c, d)| item(a, b, c, d))
            .collect();
        v.sort_by_key(|n| n.age_min);
        return v;
    }
    let seed = s.ticker.bytes().fold(5381u64, |h, b| h.wrapping_mul(33) ^ b as u64);
    let mut rng = Rng::new(seed);
    let short = s.name.split(' ').next().unwrap_or("").to_string();
    let own: Vec<NewsItem> = NEWS
        .iter()
        .filter(|(c, _)| *c == s.ticker)
        .flat_map(|(_, l)| l.iter())
        .map(|&(a, b, c, d)| item(a, b, c, d))
        .collect();
    let want = 12usize.saturating_sub(own.len()).min(GENERIC.len());
    let mut pool: Vec<usize> = (0..GENERIC.len()).collect();
    let mut picks = vec![];
    for _ in 0..want {
        let i = rng.below(pool.len());
        picks.push(pool.remove(i));
    }
    let start = own.last().map(|n| n.age_min).unwrap_or(3);
    let mut ages: Vec<i64> = (0..want).map(|_| start + 5 + rng.below(896) as i64).collect();
    ages.sort();
    let mut out = own;
    for (k, p) in picks.into_iter().enumerate() {
        let (src, h, sent) = GENERIC[p];
        out.push(item(src, ages[k], &h.replace("{n}", &short), sent));
    }
    out
}

pub fn top_stories() -> Vec<NewsItem> {
    TOP_STORIES
        .iter()
        .map(|&(s, a, h)| NewsItem { src: s.into(), age_min: a, head: h.into(), sent: None })
        .collect()
}

pub fn portfolio() -> Vec<Position> {
    [("NVDA", 120.0, 142.10), ("MSFT", 40.0, 421.55), ("TSLA", 25.0, 480.20), ("AVGO", 60.0, 288.40), ("JPM", 80.0, 251.75)]
        .iter()
        .map(|&(t, q, a)| Position { ticker: t.into(), ysym: t.into(), qty: q, avg: a, ccy: "USD".into() })
        .collect()
}

macro_rules! eco {
    ($($p:literal $t:literal $c:literal $e:literal $a:literal $f:literal $i:literal;)*) => {
        &[$(EcoRow { phase: $p, time: $t, cty: $c, event: $e, act: $a, fcst: $f, imp: $i }),*]
    };
}

pub const ECO: &[EcoRow] = eco! {
    "past" "08:30" "AU" "Westpac Consumer Conf" "92.1" "90.0" 2;
    "past" "11:30" "AU" "RBA Meeting Minutes" "" "" 3;
    "past" "13:00" "CN" "GDP YoY Q3" "4.9%" "4.8%" 3;
    "past" "13:00" "CN" "Industrial Prod YoY" "5.6%" "5.0%" 2;
    "past" "13:00" "CN" "Retail Sales YoY" "2.9%" "3.1%" 2;
    "now" "" "" "" "" "" 0;
    "next" "17:00" "DE" "PPI MoM" "" "-0.1%" 1;
    "next" "19:00" "EZ" "Current Account" "" "€31B" 1;
    "next" "23:30" "US" "Housing Starts" "" "1.31M" 2;
    "next" "23:30" "US" "Building Permits" "" "1.33M" 2;
    "tomorrow" "" "" "" "" "" 0;
    "next" "01:00" "US" "Fed's Waller Speaks" "" "" 2;
    "next" "04:00" "US" "Fed Beige Book" "" "" 3;
    "next" "08:50" "JP" "Trade Balance" "" "-¥210B" 1;
    "next" "10:30" "AU" "Unemployment Rate" "" "4.3%" 3;
    "next" "10:30" "AU" "Employment Change" "" "22.0K" 3;
    "next" "16:00" "GB" "CPI YoY" "" "3.9%" 3;
    "next" "22:30" "US" "Initial Jobless Claims" "" "231K" 2;
    "next" "00:00" "US" "Existing Home Sales" "" "4.02M" 1;
};

pub fn description(ticker: &str) -> Option<&'static str> {
    match ticker {
        "NVDA" => Some("Designs GPUs, networking and full-stack accelerated computing platforms for data centres, gaming and automotive."),
        "TSLA" => Some("Designs and sells electric vehicles, energy storage and solar products; develops autonomy and robotics."),
        _ => None,
    }
}
