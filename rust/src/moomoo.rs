//! moomoo: read-only import of the account's positions into the PNL book, from the local OpenD
//! gateway (moomoo's own program, logged in by the trader; default 127.0.0.1:11111).
//!
//! Read-only by construction: [`Proto`] lists the only five messages this client can build or send
//! (InitConnect, KeepAlive, GetAccList, GetPositionList, GetFunds; all reads). There is no unlock, order, modify or cancel
//! message anywhere in desk, and [`Session::call`] takes a `Proto`, not a number. Passwords never
//! pass through desk: the login is done in OpenD itself.
//!
//! Wire format (openapi.moomoo.com/moomoo-api-doc/en/ftapi/protocol.html): a 44-byte little-endian
//! header ("FT", proto id u32, format u8 = 0 protobuf, version u8 = 0, serial u32, body length u32,
//! SHA1 of the body, 8 reserved bytes) and a proto2 body. Encryption only applies when OpenD has an
//! RSA key configured; desk's OpenD config has none, and the client asks for none.
//!
//! Positions come back as a code ("US.NVDA261120C215000" = NVDA, 2026-11-20, call, strike 215.000),
//! a quantity (contracts for options) and a side. US stocks and options become book legs; anything
//! else (HK, ASX, futures, mini options) is listed as skipped with the reason, never dropped.
use crate::pnl::{BookLeg, Src};
use chrono::NaiveDate;
use sha1::{Digest, Sha1};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

pub const DEFAULT_ADDR: &str = "127.0.0.1:11111";

/// Every message this client can send. Nothing else exists to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Proto {
    InitConnect,
    KeepAlive,
    GetAccList,
    GetPositionList,
    /// Trd_GetFunds: cash and total assets (read-only; used by `desk-rs serve`).
    GetFunds,
}

impl Proto {
    pub const ALL: [Proto; 5] = [Proto::InitConnect, Proto::KeepAlive, Proto::GetAccList, Proto::GetPositionList, Proto::GetFunds];
    pub const fn id(self) -> u32 {
        match self {
            Proto::InitConnect => 1001,
            Proto::KeepAlive => 1004,
            Proto::GetAccList => 2001,
            Proto::GetPositionList => 2102,
            Proto::GetFunds => 2101,
        }
    }
    pub fn from_id(id: u32) -> Option<Proto> {
        Proto::ALL.into_iter().find(|p| p.id() == id)
    }
}

// ================================================================ framing

pub const HEADER_LEN: usize = 44;
/// A position list is a few KB; anything near this is not OpenD talking.
const MAX_BODY: u32 = 16 << 20;

pub fn sha1(body: &[u8]) -> [u8; 20] {
    Sha1::digest(body).into()
}

/// Header + body for one message.
pub fn frame(proto_id: u32, serial: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + body.len());
    out.extend_from_slice(b"FT");
    out.extend_from_slice(&proto_id.to_le_bytes());
    out.push(0); // protobuf
    out.push(0); // header version
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&sha1(body));
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(body);
    out
}

#[derive(Debug, PartialEq)]
pub struct Header {
    pub proto_id: u32,
    pub fmt: u8,
    pub serial: u32,
    pub len: u32,
    pub sha: [u8; 20],
}

pub fn parse_header(h: &[u8; HEADER_LEN]) -> Result<Header, String> {
    if &h[..2] != b"FT" {
        return Err("not an OpenD reply (no FT header)".into());
    }
    let u32_at = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
    let len = u32_at(12);
    if len > MAX_BODY {
        return Err(format!("reply too large ({len} bytes)"));
    }
    Ok(Header { proto_id: u32_at(2), fmt: h[6], serial: u32_at(8), len, sha: h[16..36].try_into().unwrap() })
}

/// Read one whole message (header checked, body SHA1 checked).
pub fn read_frame(r: &mut impl Read) -> std::io::Result<(Header, Vec<u8>)> {
    let bad = |m: String| std::io::Error::new(std::io::ErrorKind::InvalidData, m);
    let mut h = [0u8; HEADER_LEN];
    r.read_exact(&mut h)?;
    let hd = parse_header(&h).map_err(bad)?;
    let mut body = vec![0u8; hd.len as usize];
    r.read_exact(&mut body)?;
    if sha1(&body) != hd.sha {
        return Err(bad("reply body fails its SHA1 (encrypted? desk's OpenD must have no RSA key)".into()));
    }
    Ok((hd, body))
}

// ================================================================ proto2, by hand

/// A protobuf writer: only the wire types these messages use.
#[derive(Default)]
pub struct W(pub Vec<u8>);

impl W {
    fn raw_varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.0.push((v as u8) | 0x80);
            v >>= 7;
        }
        self.0.push(v as u8);
    }
    fn key(&mut self, field: u32, wire: u8) {
        self.raw_varint(((field as u64) << 3) | wire as u64);
    }
    pub fn uint(&mut self, field: u32, v: u64) -> &mut Self {
        self.key(field, 0);
        self.raw_varint(v);
        self
    }
    /// int32/int64: negatives are 10-byte two's complement varints.
    pub fn int(&mut self, field: u32, v: i64) -> &mut Self {
        self.uint(field, v as u64)
    }
    pub fn bool(&mut self, field: u32, v: bool) -> &mut Self {
        self.uint(field, v as u64)
    }
    pub fn double(&mut self, field: u32, v: f64) -> &mut Self {
        self.key(field, 1);
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, field: u32, v: &[u8]) -> &mut Self {
        self.key(field, 2);
        self.raw_varint(v.len() as u64);
        self.0.extend_from_slice(v);
        self
    }
    pub fn str(&mut self, field: u32, v: &str) -> &mut Self {
        self.bytes(field, v.as_bytes())
    }
    pub fn msg(&mut self, field: u32, m: &W) -> &mut Self {
        self.bytes(field, &m.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

impl<'a> Val<'a> {
    fn int(self) -> i64 {
        match self {
            Val::Varint(v) | Val::Fixed64(v) => v as i64,
            Val::Fixed32(v) => v as i32 as i64,
            Val::Bytes(_) => 0,
        }
    }
    fn uint(self) -> u64 {
        self.int() as u64
    }
    fn double(self) -> f64 {
        match self {
            Val::Fixed64(v) => f64::from_bits(v),
            Val::Fixed32(v) => f32::from_bits(v) as f64,
            Val::Varint(v) => v as f64,
            Val::Bytes(_) => 0.0,
        }
    }
    fn bytes(self) -> &'a [u8] {
        if let Val::Bytes(b) = self { b } else { &[] }
    }
    fn str(self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
}

fn read_varint(b: &[u8], i: &mut usize) -> Result<u64, String> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*i).ok_or("truncated varint")?;
        *i += 1;
        v |= ((byte & 0x7f) as u64) << shift;
        if byte < 0x80 {
            return Ok(v);
        }
    }
    Err("varint too long".into())
}

/// Every (field number, value) in a message, in order.
pub fn fields(b: &[u8]) -> Result<Vec<(u32, Val<'_>)>, String> {
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        let key = read_varint(b, &mut i)?;
        let (field, wire) = ((key >> 3) as u32, (key & 7) as u8);
        let take = |i: &mut usize, n: usize| -> Result<&[u8], String> {
            let s = b.get(*i..*i + n).ok_or("truncated field")?;
            *i += n;
            Ok(s)
        };
        let v = match wire {
            0 => Val::Varint(read_varint(b, &mut i)?),
            1 => Val::Fixed64(u64::from_le_bytes(take(&mut i, 8)?.try_into().unwrap())),
            2 => {
                let n = read_varint(b, &mut i)? as usize;
                Val::Bytes(take(&mut i, n)?)
            }
            5 => Val::Fixed32(u32::from_le_bytes(take(&mut i, 4)?.try_into().unwrap())),
            w => return Err(format!("wire type {w} not supported")),
        };
        out.push((field, v));
    }
    Ok(out)
}

/// A repeated int32 field, packed or not.
fn ints(fs: &[(u32, Val)], field: u32) -> Vec<i64> {
    let mut out = vec![];
    for (f, v) in fs.iter().filter(|x| x.0 == field) {
        let _ = f;
        match v {
            Val::Bytes(b) => {
                let mut i = 0;
                while i < b.len() {
                    match read_varint(b, &mut i) {
                        Ok(x) => out.push(x as i64),
                        Err(_) => break,
                    }
                }
            }
            v => out.push(v.int()),
        }
    }
    out
}

fn get<'a>(fs: &[(u32, Val<'a>)], field: u32) -> Option<Val<'a>> {
    fs.iter().rev().find(|x| x.0 == field).map(|x| x.1)
}

// ================================================================ messages

/// TrdEnv / TrdMarket / PositionSide values used here (Trd_Common.proto).
pub const ENV_REAL: i64 = 1;
pub const MARKET_US: i64 = 2;
pub const SIDE_SHORT: i64 = 1;
pub const ACC_DISABLED: i64 = 1;

pub fn market_name(m: i64) -> &'static str {
    match m {
        1 => "HK",
        2 => "US",
        3 => "China A",
        4 => "HK A-share connect",
        5 => "futures",
        6 => "Singapore",
        8 => "ASX",
        10..=13 => "simulated futures",
        15 => "Japan",
        111 => "Malaysia",
        112 => "Canada",
        113 | 123..=126 => "funds",
        _ => "unknown market",
    }
}

/// The common reply wrapper: retType 0 = success, else retMsg says why.
pub struct Reply<'a> {
    pub ret: i32,
    pub msg: String,
    pub s2c: &'a [u8],
}

pub fn reply(body: &[u8]) -> Result<Reply<'_>, String> {
    let fs = fields(body)?;
    Ok(Reply {
        ret: get(&fs, 1).map_or(-400, |v| v.int() as i32),
        msg: get(&fs, 2).map(|v| v.str()).unwrap_or_default(),
        s2c: get(&fs, 4).map(|v| v.bytes()).unwrap_or_default(),
    })
}

fn request(c2s: &W) -> Vec<u8> {
    let mut w = W::default();
    w.msg(1, c2s);
    w.0
}

/// InitConnect: clientVer = 10.11 → 1011; no encryption; no push notifications.
pub fn init_connect_req(client_id: &str) -> Vec<u8> {
    let mut c = W::default();
    c.int(1, 1011).str(2, client_id).bool(3, false).int(4, -1).str(6, "Rust");
    request(&c)
}

pub fn keep_alive_req(unix: i64) -> Vec<u8> {
    let mut c = W::default();
    c.int(1, unix);
    request(&c)
}

/// All accounts (securities and futures), including universal (HK/US/SG/AU) ones.
pub fn acc_list_req() -> Vec<u8> {
    let mut c = W::default();
    c.uint(1, 0).bool(3, true);
    request(&c)
}

pub fn position_list_req(acc_id: u64, market: i64) -> Vec<u8> {
    let mut h = W::default();
    h.int(1, ENV_REAL).uint(2, acc_id).int(3, market);
    let mut c = W::default();
    c.msg(1, &h);
    request(&c)
}

/// Trd_GetFunds for one account and market, in `currency` (universal accounts need one).
pub fn funds_req(acc_id: u64, market: i64, currency: i64) -> Vec<u8> {
    let mut h = W::default();
    h.int(1, ENV_REAL).uint(2, acc_id).int(3, market);
    let mut c = W::default();
    c.msg(1, &h).bool(2, true).int(3, currency);
    request(&c)
}

pub const CCY_HKD: i64 = 1;
pub const CCY_USD: i64 = 2;
pub const CCY_AUD: i64 = 6;

pub fn ccy_name(c: i64) -> &'static str {
    match c {
        1 => "HKD",
        2 => "USD",
        3 => "CNH",
        4 => "JPY",
        5 => "SGD",
        6 => "AUD",
        7 => "CAD",
        8 => "MYR",
        _ => "?",
    }
}

/// An account's funds as OpenD reports them, in `currency`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Funds {
    pub total: f64,
    pub cash: f64,
    pub market_val: f64,
    pub currency: i64,
    /// Cash held per currency (cashInfoList), when OpenD gives it.
    pub cash_by_ccy: Vec<(i64, f64)>,
}

pub fn parse_funds(s2c: &[u8]) -> Result<Funds, String> {
    let fs = fields(s2c)?;
    let f = fields(get(&fs, 2).ok_or("no funds in reply")?.bytes())?;
    let d = |n: u32| get(&f, n).map_or(0.0, |v| v.double());
    let mut cash_by_ccy = vec![];
    for (_, v) in f.iter().filter(|x| x.0 == 15) {
        let c = fields(v.bytes())?;
        if let (Some(ccy), Some(cash)) = (get(&c, 1).map(|v| v.int()), get(&c, 2).map(|v| v.double())) {
            cash_by_ccy.push((ccy, cash));
        }
    }
    Ok(Funds { total: d(2), cash: d(3), market_val: d(4), currency: get(&f, 8).map_or(0, |v| v.int()), cash_by_ccy })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InitInfo {
    pub server_ver: i64,
    pub user_id: u64,
    pub keep_alive: u64,
}

pub fn parse_init(s2c: &[u8]) -> Result<InitInfo, String> {
    let fs = fields(s2c)?;
    Ok(InitInfo {
        server_ver: get(&fs, 1).map_or(0, |v| v.int()),
        user_id: get(&fs, 2).map_or(0, |v| v.uint()),
        keep_alive: get(&fs, 5).map_or(10, |v| v.uint()).max(1),
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Acc {
    pub env: i64,
    pub id: u64,
    pub markets: Vec<i64>,
    pub status: i64,
}

pub fn parse_accs(s2c: &[u8]) -> Result<Vec<Acc>, String> {
    let fs = fields(s2c)?;
    fs.iter()
        .filter(|x| x.0 == 1)
        .map(|(_, v)| {
            let a = fields(v.bytes())?;
            Ok(Acc {
                env: get(&a, 1).map_or(-1, |v| v.int()),
                id: get(&a, 2).map_or(0, |v| v.uint()),
                markets: ints(&a, 3),
                status: get(&a, 9).map_or(0, |v| v.int()),
            })
        })
        .collect()
}

/// One position as OpenD reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pos {
    pub id: u64,
    pub side: i64,
    pub code: String,
    pub name: String,
    pub qty: f64,
    pub price: f64,
    pub cost: Option<f64>,
    pub val: f64,
    pub sec_market: Option<i64>,
    pub trd_market: Option<i64>,
    /// Today's P&L on this position (td_plVal), in the position's currency.
    pub td_pl: Option<f64>,
    /// Currency (Trd_Common.Currency: 1 HKD, 2 USD, 6 AUD…).
    pub currency: Option<i64>,
}

impl Pos {
    /// Size from |qty|, direction from the side (OpenD's sign convention for shorts is not relied on).
    pub fn signed_qty(&self) -> f64 {
        match self.side {
            SIDE_SHORT => -self.qty.abs(),
            0 => self.qty.abs(),
            _ => self.qty,
        }
    }
}

pub fn parse_positions(s2c: &[u8]) -> Result<Vec<Pos>, String> {
    let fs = fields(s2c)?;
    fs.iter()
        .filter(|x| x.0 == 2)
        .map(|(_, v)| {
            let p = fields(v.bytes())?;
            let d = |f: u32| get(&p, f).map(|v| v.double());
            Ok(Pos {
                id: get(&p, 1).map_or(0, |v| v.uint()),
                side: get(&p, 2).map_or(0, |v| v.int()),
                code: get(&p, 3).map(|v| v.str()).unwrap_or_default(),
                name: get(&p, 4).map(|v| v.str()).unwrap_or_default(),
                qty: d(5).unwrap_or(0.0),
                price: d(7).unwrap_or(0.0),
                cost: d(33).or(d(32)).or(d(8)),
                val: d(9).unwrap_or(0.0),
                sec_market: get(&p, 12).map(|v| v.int()),
                trd_market: get(&p, 31).map(|v| v.int()),
                td_pl: d(21),
                currency: get(&p, 30).map(|v| v.int()),
            })
        })
        .collect()
}

// ================================================================ codes → book legs

/// A moomoo US code as a book leg: "US.NVDA261120C215000" (root, YYMMDD, C/P, strike × 1000) or a
/// stock "US.NVDA" / "US.BRK.B". Err = why it can't be priced from Yahoo's chains.
pub fn leg_from_code(code: &str, qty: f64) -> Result<BookLeg, String> {
    let c = code.trim().to_uppercase();
    let body = match c.split_once('.') {
        Some(("US", rest)) => rest.to_string(),
        Some((mkt, _)) if mkt.len() == 2 && mkt.chars().all(|x| x.is_ascii_alphabetic()) => return Err(format!("{mkt} market")),
        _ => c.clone(),
    };
    if let Some(opt) = parse_option(&body) {
        let (root, expiry, kind, k) = opt?;
        if root.ends_with(|x: char| x.is_ascii_digit()) {
            return Err("not 100 shares (mini or adjusted)".into());
        }
        return Ok(BookLeg { sym: underlying(&root), kind, k, expiry: Some(expiry), qty, src: Src::Moomoo });
    }
    let stock = !body.is_empty() && body.starts_with(|x: char| x.is_ascii_alphabetic()) && body.chars().all(|x| x.is_ascii_alphanumeric() || x == '.') && body.len() <= 8;
    if stock {
        return Ok(BookLeg { sym: body.replace('.', "-"), kind: 'S', k: 0.0, expiry: None, qty, src: Src::Moomoo });
    }
    Err("code not understood".into())
}

/// Some(Ok((root, expiry, 'C'|'P', strike))) for an option code, Some(Err) for one with a bad date,
/// None for anything that isn't option-shaped. Read from the right: digits = strike × 1000, then
/// C/P, then six date digits, the rest the root.
fn parse_option(s: &str) -> Option<Result<(String, NaiveDate, char, f64), String>> {
    let b = s.as_bytes();
    let mut i = b.len();
    while i > 0 && b[i - 1].is_ascii_digit() {
        i -= 1;
    }
    let strike_digits = &s[i..];
    if strike_digits.is_empty() || i < 8 {
        return None;
    }
    let kind = b[i - 1] as char;
    if kind != 'C' && kind != 'P' {
        return None;
    }
    let date = &s[i - 7..i - 1];
    if !date.bytes().all(|x| x.is_ascii_digit()) {
        return None;
    }
    let root = &s[..i - 7];
    if root.is_empty() || !root.starts_with(|x: char| x.is_ascii_alphabetic()) {
        return None;
    }
    let n = |r: std::ops::Range<usize>| date[r].parse::<u32>().unwrap_or(0);
    let Some(expiry) = NaiveDate::from_ymd_opt(2000 + n(0..2) as i32, n(2..4), n(4..6)) else {
        return Some(Err(format!("bad expiry {date}")));
    };
    let k = strike_digits.parse::<u64>().ok()? as f64 / 1000.0;
    if k <= 0.0 {
        return Some(Err("strike 0".into()));
    }
    Some(Ok((root.to_string(), expiry, kind, k)))
}

/// An option root's Yahoo underlying: index roots (weekly and PM-settled ones too) to the index.
fn underlying(root: &str) -> String {
    match root {
        "SPX" | "SPXW" => "^SPX".into(),
        "NDX" | "NDXP" => "^NDX".into(),
        "RUT" | "RUTW" => "^RUT".into(),
        "VIX" | "VIXW" => "^VIX".into(),
        "XSP" => "^XSP".into(),
        "BRKB" => "BRK-B".into(),
        r => r.into(),
    }
}

// ================================================================ the sync

/// A position that isn't in the book, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Skip {
    pub code: String,
    pub name: String,
    pub qty: f64,
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Synced {
    /// Real, active accounts read.
    pub accounts: usize,
    /// US stock and option legs, one per contract (summed over accounts).
    pub legs: Vec<BookLeg>,
    pub skipped: Vec<Skip>,
    /// Accounts or markets OpenD refused (the rest still synced).
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// Nothing is listening: OpenD isn't running.
    Offline(String),
    /// OpenD answered but refused (not logged in, questionnaire not done…), or spoke nonsense.
    Refused(String),
}

impl Fail {
    pub fn text(&self) -> &str {
        match self {
            Fail::Offline(s) | Fail::Refused(s) => s,
        }
    }
}

/// The OpenD address: loopback only (the protocol is plain protobuf; positions never cross a
/// network). `moomoo = "127.0.0.1:11111"` in config.toml, or DESK_MOOMOO_ADDR (tests).
pub fn addr_from(text: &str) -> Result<SocketAddr, String> {
    let a: SocketAddr = text.trim().parse().map_err(|_| format!("moomoo address {text:?}: want 127.0.0.1:PORT"))?;
    if !a.ip().is_loopback() {
        return Err(format!("moomoo address {a}: OpenD must be on this machine (127.0.0.1)"));
    }
    Ok(a)
}

/// None = moomoo turned off (`moomoo = false`).
pub fn configured_addr() -> Option<Result<SocketAddr, String>> {
    if let Ok(a) = std::env::var("DESK_MOOMOO_ADDR") {
        return Some(addr_from(&a));
    }
    let text = std::fs::read_to_string(crate::live::config_path()).unwrap_or_default();
    let t: toml::Table = text.parse().unwrap_or_default();
    match t.get("moomoo") {
        Some(toml::Value::Boolean(false)) => None,
        Some(toml::Value::String(s)) => Some(addr_from(s)),
        _ => Some(addr_from(DEFAULT_ADDR)),
    }
}

/// One connection to OpenD. Every call has a deadline; nothing here can block the screen (it runs
/// on the data thread, and `desk record` is not interactive).
pub struct Session {
    s: TcpStream,
    serial: u32,
    pub info: InitInfo,
    last_sent: Instant,
}

const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
const IO_TIMEOUT: Duration = Duration::from_secs(5);

impl Session {
    pub fn connect(addr: SocketAddr) -> Result<Session, Fail> {
        let s = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| Fail::Offline(format!("OpenD not running on {addr} ({})", e.kind())))?;
        let _ = s.set_read_timeout(Some(IO_TIMEOUT));
        let _ = s.set_write_timeout(Some(IO_TIMEOUT));
        let _ = s.set_nodelay(true);
        let mut me = Session { s, serial: 0, info: InitInfo::default(), last_sent: Instant::now() };
        // OpenD holds InitConnect unanswered until someone has logged it in (seen with 10.11.7108)
        let body = me.call(Proto::InitConnect, &init_connect_req(&format!("desk-{}", std::process::id()))).map_err(|e| match e {
            Fail::Refused(m) if m.contains("timed out") || m.contains("temporarily unavailable") => Fail::Refused("OpenD is running but not logged in".into()),
            e => e,
        })?;
        me.info = parse_init(&body).map_err(Fail::Refused)?;
        Ok(me)
    }

    /// Send one request and wait for its reply (same proto and serial; anything else is skipped).
    /// Ok = the reply's s2c bytes.
    pub fn call(&mut self, p: Proto, body: &[u8]) -> Result<Vec<u8>, Fail> {
        let io = |e: std::io::Error| Fail::Refused(format!("OpenD connection: {e}"));
        self.serial = self.serial.wrapping_add(1);
        let serial = self.serial;
        self.s.write_all(&frame(p.id(), serial, body)).map_err(io)?;
        self.last_sent = Instant::now();
        for _ in 0..64 {
            let (h, b) = read_frame(&mut self.s).map_err(io)?;
            if h.proto_id != p.id() || h.serial != serial {
                continue; // a push or a stale reply
            }
            if h.fmt != 0 {
                return Err(Fail::Refused(format!("OpenD replied in format {} (want protobuf)", h.fmt)));
            }
            let r = reply(&b).map_err(Fail::Refused)?;
            if r.ret != 0 {
                let msg = if r.msg.is_empty() { format!("error {}", r.ret) } else { r.msg };
                return Err(Fail::Refused(msg));
            }
            return Ok(r.s2c.to_vec());
        }
        Err(Fail::Refused("no reply from OpenD".into()))
    }

    pub fn keep_alive(&mut self) -> Result<(), Fail> {
        let now = chrono::Utc::now().timestamp();
        self.call(Proto::KeepAlive, &keep_alive_req(now)).map(|_| ())
    }

    /// A KeepAlive when the connection has been quiet for half OpenD's interval.
    fn keep_alive_if_due(&mut self) -> Result<(), Fail> {
        if self.last_sent.elapsed() >= Duration::from_secs(self.info.keep_alive) / 2 {
            self.keep_alive()?;
        }
        Ok(())
    }
}

/// Every real, active account's positions (with the market each was listed under), and, when
/// `funds` is set, each account's funds. Simulated accounts are never read.
struct Raw {
    accounts: usize,
    positions: Vec<(i64, Pos)>,
    funds: Vec<Funds>,
    notes: Vec<String>,
}

fn read_accounts(addr: SocketAddr, want_funds: bool) -> Result<Raw, Fail> {
    let t0 = Instant::now();
    let mut s = Session::connect(addr)?;
    let accs = parse_accs(&s.call(Proto::GetAccList, &acc_list_req())?).map_err(Fail::Refused)?;
    let mut out = Raw { accounts: 0, positions: vec![], funds: vec![], notes: vec![] };
    let mut seen = std::collections::HashSet::new();
    for a in accs.iter().filter(|a| a.env == ENV_REAL && a.status != ACC_DISABLED) {
        out.accounts += 1;
        for &m in &a.markets {
            if t0.elapsed() > Duration::from_secs(20) {
                out.notes.push("stopped early: OpenD too slow".into());
                break;
            }
            s.keep_alive_if_due()?;
            match s.call(Proto::GetPositionList, &position_list_req(a.id, m)) {
                Ok(b) => {
                    for p in parse_positions(&b).map_err(Fail::Refused)? {
                        // a universal account can list one position under two views: count it once
                        if p.id != 0 && !seen.insert(p.id) {
                            continue;
                        }
                        out.positions.push((m, p));
                    }
                }
                Err(Fail::Refused(e)) => out.notes.push(format!("account …{} {}: {e}", a.id % 10000, market_name(m))),
                Err(e) => return Err(e),
            }
        }
        if want_funds && let Some(&m) = a.markets.first() {
            // one funds read per account (a universal account's funds cover all its markets), in AUD
            // when OpenD allows it, else in USD
            let mut got = None;
            for ccy in [CCY_AUD, CCY_USD] {
                match s.call(Proto::GetFunds, &funds_req(a.id, m, ccy)) {
                    Ok(b) => {
                        let mut f = parse_funds(&b).map_err(Fail::Refused)?;
                        if f.currency == 0 {
                            f.currency = ccy;
                        }
                        got = Some(f);
                        break;
                    }
                    Err(Fail::Refused(e)) => out.notes.push(format!("account …{} funds in {}: {e}", a.id % 10000, ccy_name(ccy))),
                    Err(e) => return Err(e),
                }
            }
            out.funds.extend(got);
        }
    }
    if out.accounts == 0 {
        return Err(Fail::Refused("no real accounts (only simulated ones)".into()));
    }
    Ok(out)
}

/// Read every real account's positions and turn them into book legs and skips. Same position read
/// as the dashboard and the finance page ([`read`]); only the mapping differs.
pub fn sync(addr: SocketAddr) -> Result<Synced, Fail> {
    let acc = read(addr, false)?;
    let (legs, skipped) = map_positions(&acc.positions);
    Ok(Synced { accounts: acc.accounts, legs, skipped, notes: acc.notes })
}

/// Every position in every market (not only US) of every real account, and, with funds, each
/// account's funds. The one position read behind PNL's sync, the dashboard Portfolio panel
/// ([`crate::holdings::load`]) and `desk-rs serve`.
#[derive(Clone, Debug, Default)]
pub struct Account {
    pub accounts: usize,
    /// (market it was listed under, position); zero-quantity rows (closed today) dropped.
    pub positions: Vec<(i64, Pos)>,
    pub funds: Vec<Funds>,
    pub notes: Vec<String>,
}

pub fn read(addr: SocketAddr, funds: bool) -> Result<Account, Fail> {
    let mut raw = read_accounts(addr, funds)?;
    raw.positions.retain(|(_, p)| p.qty.abs() > 1e-12);
    Ok(Account { accounts: raw.accounts, positions: raw.positions, funds: raw.funds, notes: raw.notes })
}

/// Positions and funds (`desk-rs serve`).
pub fn account(addr: SocketAddr) -> Result<Account, Fail> {
    read(addr, true)
}

/// US stocks and options → legs (same contract summed); the rest → skips with the reason. A zero
/// quantity is a position closed today and is neither.
pub fn map_positions(positions: &[(i64, Pos)]) -> (Vec<BookLeg>, Vec<Skip>) {
    let mut legs: Vec<BookLeg> = vec![];
    let mut skipped = vec![];
    for (m, p) in positions {
        let qty = p.signed_qty();
        if qty == 0.0 {
            continue;
        }
        let market = p.trd_market.unwrap_or(*m);
        let skip = |why: String| Skip { code: p.code.clone(), name: p.name.clone(), qty, why };
        if market != MARKET_US {
            skipped.push(skip(format!("{} market", market_name(market))));
            continue;
        }
        match leg_from_code(&p.code, qty) {
            Ok(g) => match legs.iter_mut().find(|x| x.key() == g.key()) {
                Some(x) => x.qty += g.qty,
                None => legs.push(g),
            },
            Err(why) => skipped.push(skip(why)),
        }
    }
    legs.retain(|g| g.qty.abs() > 1e-9);
    (legs, skipped)
}

/// The book after a sync: manual legs untouched and first, then the synced legs (replacing every
/// earlier synced leg). A synced contract that is already a manual leg stays manual and is listed
/// as skipped, so nothing is counted twice.
pub fn merge(book: &[BookLeg], synced: &[BookLeg]) -> (Vec<BookLeg>, Vec<Skip>) {
    let mut out: Vec<BookLeg> = book.iter().filter(|g| g.src == Src::Manual).cloned().collect();
    let mut skipped = vec![];
    for g in synced {
        if out.iter().any(|m| m.src == Src::Manual && m.key() == g.key()) {
            skipped.push(Skip { code: g.key(), name: String::new(), qty: g.qty, why: "held as a manual leg (PNL RM it)".into() });
            continue;
        }
        out.push(BookLeg { src: Src::Moomoo, ..g.clone() });
    }
    (out, skipped)
}

// ================================================================ app state

/// What the PNL screen knows about the last sync.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub inflight: bool,
    /// When the last sync was asked for (auto-sync waits a minute between tries).
    pub asked: Option<Instant>,
    pub last: Option<Result<Synced, Fail>>,
    /// Unix seconds of the last good sync.
    pub at: Option<i64>,
    /// Shown in the card: positions not in the book (unmappable, or clashing with a manual leg).
    pub skipped: Vec<Skip>,
    /// Off in config.toml (`moomoo = false`): no chip, no tries.
    pub off: bool,
    /// The trader typed PNL SYNC: flash the outcome.
    pub manual: bool,
}

pub const AUTO_EVERY: Duration = Duration::from_secs(60);

/// The chip: ("moomoo", text, ok?) — None when moomoo is off or never tried.
pub fn chip(st: &State, legs: usize) -> Option<(String, bool)> {
    if st.off {
        return None;
    }
    match &st.last {
        _ if st.inflight && st.last.is_none() => Some(("syncing…".into(), true)),
        None => None,
        Some(Ok(_)) => {
            let when = st.at.and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|t| t.with_timezone(&chrono::Local).format(" %H:%M").to_string()).unwrap_or_default();
            Some((format!("{legs} legs{when}"), true))
        }
        Some(Err(Fail::Offline(_))) => Some(("offline".into(), false)),
        Some(Err(Fail::Refused(e))) if e.contains("not logged in") => Some(("not logged in".into(), false)),
        Some(Err(Fail::Refused(e))) => Some((short(e, 28), false)),
    }
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

/// The flash after PNL SYNC (or the `desk-rs moomoo` line).
pub fn summary(r: &Result<Synced, Fail>, skipped: usize) -> String {
    match r {
        Ok(s) => {
            let mut m = format!("moomoo: {} legs from {} account{}", s.legs.len(), s.accounts, if s.accounts == 1 { "" } else { "s" });
            if skipped > 0 {
                m += &format!(", {skipped} skipped (listed in the card)");
            }
            if !s.notes.is_empty() {
                m += &format!("; {}", s.notes.join("; "));
            }
            m
        }
        Err(Fail::Offline(e)) => format!("moomoo offline: {e}"),
        Err(Fail::Refused(e)) => format!("moomoo: {e}"),
    }
}

// ================================================================ a fake OpenD (tests, tmux check)

pub mod fake {
    //! A stand-in OpenD that answers the five read-only messages from the documented fields, and
    //! records every proto id it is sent (so a test can prove nothing else ever is).
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Debug, Default)]
    pub struct Scenario {
        /// (trdEnv, accID, markets, accStatus)
        pub accounts: Vec<(i64, u64, Vec<i64>, i64)>,
        /// (accID, market) → positions
        pub positions: Vec<((u64, i64), Vec<Pos>)>,
        /// Answer GetAccList with this failure (e.g. not logged in).
        pub acc_list_error: Option<String>,
        /// Push an unrelated message before every reply (the client must skip it).
        pub noise: bool,
    }

    pub fn pos(id: u64, code: &str, name: &str, qty: f64, short: bool, market: i64) -> Pos {
        Pos { id, side: short as i64, code: code.into(), name: name.into(), qty, price: 1.0, cost: Some(1.0), val: qty, sec_market: None, trd_market: Some(market), td_pl: None, currency: None }
    }

    /// The demo account: two real accounts (US options + stock, ASX and HK holdings), a simulated
    /// one and a futures one.
    pub fn demo() -> Scenario {
        let exp = |months: i32| {
            use chrono::Datelike;
            let t = chrono::Local::now().date_naive();
            let m0 = t.month0() as i32 + months;
            let (y, m) = (t.year() + m0.div_euclid(12), m0.rem_euclid(12) as u32 + 1);
            let first = NaiveDate::from_ymd_opt(y, m, 1).unwrap();
            let off = (4 + 7 - first.weekday().num_days_from_monday()) % 7;
            (first + chrono::Duration::days(off as i64 + 14)).format("%y%m%d").to_string()
        };
        let (e1, e2) = (exp(1), exp(2));
        Scenario {
            accounts: vec![(1, 281_756_400_001, vec![2, 8], 0), (1, 281_756_400_002, vec![1], 0), (0, 9_000_001, vec![2], 0), (1, 281_756_400_003, vec![5], 0)],
            positions: vec![
                (
                    (281_756_400_001, 2),
                    vec![
                        pos(11, &format!("US.NVDA{e1}C215000"), "NVDA call", 2.0, false, 2),
                        pos(12, &format!("US.NVDA{e1}P190000"), "NVDA put", 1.0, true, 2),
                        pos(13, "US.NVDA", "NVIDIA", 100.0, true, 2),
                        pos(14, &format!("US.SPY{e2}P640000"), "SPY put", 1.0, false, 2),
                        pos(15, &format!("US.AAPL7{e1}C250000"), "AAPL mini call", 3.0, false, 2),
                    ],
                ),
                ((281_756_400_001, 8), vec![pos(21, "AU.BHP", "BHP Group", 50.0, false, 8)]),
                ((281_756_400_002, 1), vec![pos(31, "HK.00700", "Tencent", 100.0, false, 1)]),
                ((9_000_001, 2), vec![pos(41, "US.TSLA", "simulated Tesla", 10.0, false, 2)]),
                ((281_756_400_003, 5), vec![pos(51, "US.ESmain", "E-mini S&P", 1.0, false, 5)]),
            ],
            acc_list_error: None,
            noise: false,
        }
    }

    fn resp(ret: i64, msg: &str, s2c: Option<&W>) -> Vec<u8> {
        let mut w = W::default();
        w.int(1, ret);
        if !msg.is_empty() {
            w.str(2, msg);
        }
        if let Some(s) = s2c {
            w.msg(4, s);
        }
        w.0
    }

    fn pos_msg(p: &Pos) -> W {
        let mut w = W::default();
        w.uint(1, p.id).int(2, p.side).str(3, &p.code).str(4, &p.name).double(5, p.qty).double(6, p.qty).double(7, p.price);
        w.double(9, p.val).double(10, 0.0);
        if let Some(m) = p.sec_market {
            w.int(12, m);
        }
        if let Some(m) = p.trd_market {
            w.int(31, m);
        }
        if let Some(c) = p.cost {
            w.double(33, c);
        }
        w
    }

    /// The reply body for one request (None = no such message in the read-only set: refuse).
    pub fn answer(sc: &Scenario, proto_id: u32, body: &[u8]) -> Vec<u8> {
        let c2s = fields(body).ok().and_then(|f| get(&f, 1).map(|v| v.bytes().to_vec())).unwrap_or_default();
        match Proto::from_id(proto_id) {
            Some(Proto::InitConnect) => {
                let mut s = W::default();
                s.int(1, 1011).uint(2, 12_345_678).uint(3, 1).str(4, "0123456789abcdef").int(5, 10);
                resp(0, "", Some(&s))
            }
            Some(Proto::KeepAlive) => {
                let mut s = W::default();
                s.int(1, chrono::Utc::now().timestamp());
                resp(0, "", Some(&s))
            }
            Some(Proto::GetAccList) => {
                if let Some(e) = &sc.acc_list_error {
                    return resp(-1, e, None);
                }
                let mut s = W::default();
                for (env, id, markets, status) in &sc.accounts {
                    let mut a = W::default();
                    a.int(1, *env).uint(2, *id);
                    for m in markets {
                        a.int(3, *m);
                    }
                    a.int(4, 2).str(5, "1001").int(6, 4).int(9, *status);
                    s.msg(1, &a);
                }
                resp(0, "", Some(&s))
            }
            Some(Proto::GetPositionList) => {
                let f = fields(&c2s).unwrap_or_default();
                let h = get(&f, 1).map(|v| fields(v.bytes()).unwrap_or_default()).unwrap_or_default();
                let (env, acc, mkt) = (get(&h, 1).map_or(-1, |v| v.int()), get(&h, 2).map_or(0, |v| v.uint()), get(&h, 3).map_or(0, |v| v.int()));
                if !sc.accounts.iter().any(|a| a.0 == env && a.1 == acc && a.2.contains(&mkt)) {
                    return resp(-1, "account and market do not match", None);
                }
                let mut s = W::default();
                s.msg(1, W::default().int(1, env).uint(2, acc).int(3, mkt));
                for p in sc.positions.iter().filter(|x| x.0 == (acc, mkt)).flat_map(|x| &x.1) {
                    s.msg(2, &pos_msg(p));
                }
                resp(0, "", Some(&s))
            }
            Some(Proto::GetFunds) => {
                let f = fields(&c2s).unwrap_or_default();
                let h = get(&f, 1).map(|v| fields(v.bytes()).unwrap_or_default()).unwrap_or_default();
                let (env, acc) = (get(&h, 1).map_or(-1, |v| v.int()), get(&h, 2).map_or(0, |v| v.uint()));
                let ccy = get(&f, 3).map_or(0, |v| v.int());
                if !sc.accounts.iter().any(|a| a.0 == env && a.1 == acc) {
                    return resp(-1, "account does not match", None);
                }
                if ccy != CCY_AUD {
                    return resp(-1, "demo funds are in AUD", None);
                }
                let mut fu = W::default();
                fu.double(1, 0.0).double(2, 25_000.0).double(3, 4_000.0).double(4, 21_000.0).double(5, 0.0).double(6, 0.0).double(7, 4_000.0).int(8, CCY_AUD);
                fu.msg(15, W::default().int(1, CCY_AUD).double(2, 2_500.0));
                fu.msg(15, W::default().int(1, CCY_USD).double(2, 1_000.0));
                let mut s = W::default();
                s.msg(1, W::default().int(1, env).uint(2, acc).int(3, 2));
                s.msg(2, &fu);
                resp(0, "", Some(&s))
            }
            None => resp(-1, "unsupported", None),
        }
    }

    /// Serve on `listener` until the process ends; every proto id received goes into `log`.
    pub fn serve(listener: TcpListener, sc: Scenario, log: Arc<Mutex<Vec<u32>>>) {
        for conn in listener.incoming() {
            let Ok(mut s) = conn else { continue };
            let (sc, log) = (sc.clone(), log.clone());
            std::thread::spawn(move || {
                while let Ok((h, body)) = read_frame(&mut s) {
                    log.lock().unwrap().push(h.proto_id);
                    if sc.noise {
                        let _ = s.write_all(&frame(1003, 0, &resp(0, "", None))); // a Notify push
                    }
                    let out = answer(&sc, h.proto_id, &body);
                    if s.write_all(&frame(h.proto_id, h.serial, &out)).is_err() {
                        return;
                    }
                }
            });
        }
    }

    /// `desk-rs fake-opend [PORT]`: the demo account on 127.0.0.1:PORT (default 11111), for trying
    /// PNL without a moomoo login. Prints each proto id it is sent.
    pub fn main(port: u16) -> anyhow::Result<()> {
        let l = TcpListener::bind(("127.0.0.1", port))?;
        println!("fake OpenD on 127.0.0.1:{port} (demo account; ctrl-c to stop)");
        let log = Arc::new(Mutex::new(vec![]));
        let lg = log.clone();
        std::thread::spawn(move || {
            let mut n = 0;
            loop {
                std::thread::sleep(Duration::from_millis(200));
                let l = lg.lock().unwrap();
                for id in &l[n..] {
                    println!("got proto {id}");
                }
                n = l.len();
            }
        });
        serve(l, demo(), log);
        Ok(())
    }
}

/// `desk-rs moomoo`: sync once and print what the book would get (no file is changed).
pub fn cli() -> anyhow::Result<i32> {
    let Some(addr) = configured_addr() else {
        println!("moomoo is off (moomoo = false in config.toml)");
        return Ok(0);
    };
    let addr = addr.map_err(anyhow::Error::msg)?;
    let r = sync(addr);
    if let Ok(s) = &r {
        for g in &s.legs {
            println!("leg     {}", g.text());
        }
        for k in &s.skipped {
            println!("skipped {} {} ({})", k.code, crate::pnl::qty_text(k.qty), k.why);
        }
    }
    let n = r.as_ref().map_or(0, |s| s.skipped.len());
    println!("{}", summary(&r, n));
    Ok(if r.is_ok() { 0 } else { 1 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn d(y: i32, m: u32, dd: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, dd).unwrap()
    }

    fn fake(sc: fake::Scenario) -> (SocketAddr, Arc<Mutex<Vec<u32>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let log = Arc::new(Mutex::new(vec![]));
        let lg = log.clone();
        std::thread::spawn(move || fake::serve(l, sc, lg));
        (a, log)
    }

    // ---------------------------------------------------------------- read-only

    #[test]
    fn only_the_five_read_only_protos_exist() {
        let ids: Vec<u32> = Proto::ALL.iter().map(|p| p.id()).collect();
        // 2101 = Trd_GetFunds (read-only: cash and total assets, for `desk-rs serve`)
        assert_eq!(ids, vec![1001, 1004, 2001, 2102, 2101]);
        // 1111 unlock, 2005 unlock trade, 2202 place order, 2205 modify/cancel, 2237 cancel all…
        for id in [1111, 2005, 2202, 2205, 2237, 2008, 2111, 2201, 2211, 2221, 2222, 2223, 2225, 2226] {
            assert_eq!(Proto::from_id(id), None, "{id} must not be sendable");
        }
    }

    #[test]
    fn a_full_sync_sends_only_read_only_proto_ids() {
        let (a, log) = fake(fake::demo());
        let r = sync(a).unwrap();
        let acc = account(a).unwrap();
        let mut s = Session::connect(a).unwrap();
        s.keep_alive().unwrap();
        let sent = log.lock().unwrap().clone();
        assert!(sent.contains(&1001) && sent.contains(&1004) && sent.contains(&2001) && sent.contains(&2102) && sent.contains(&2101), "{sent:?}");
        assert_eq!(acc.funds.len(), 3, "one funds read per real account");
        assert_eq!(acc.funds[0].currency, CCY_AUD);
        assert_eq!(acc.funds[0].cash_by_ccy, vec![(CCY_AUD, 2_500.0), (CCY_USD, 1_000.0)]);
        let allowed = [1001u32, 1004, 2001, 2102, 2101];
        let other: Vec<u32> = sent.iter().copied().filter(|id| !allowed.contains(id)).collect();
        assert!(other.is_empty(), "sent proto ids outside the read-only set: {other:?}");
        assert_eq!(r.accounts, 3);
    }

    #[test]
    fn no_source_file_names_a_trade_write_message() {
        // belt and braces: no source file names a trade-write message (built from parts so this
        // test doesn't match itself)
        let bad: Vec<String> = [("Place", "Order"), ("Modify", "Order"), ("Unlock", "Trade"), ("Cancel", "AllOrder"), ("Reconfirm", "Order")].iter().map(|(a, b)| format!("{a}{b}")).collect();
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let src = std::fs::read_to_string(&p).unwrap();
            for b in &bad {
                assert!(!src.contains(b.as_str()), "{} mentions {b}", p.display());
            }
        }
    }

    // ---------------------------------------------------------------- wire

    #[test]
    fn frame_layout_matches_the_spec() {
        let f = frame(1001, 7, b"abc");
        assert_eq!(f.len(), 44 + 3);
        assert_eq!(&f[0..2], b"FT");
        assert_eq!(&f[2..6], &1001u32.to_le_bytes());
        assert_eq!(f[6], 0);
        assert_eq!(f[7], 0);
        assert_eq!(&f[8..12], &7u32.to_le_bytes());
        assert_eq!(&f[12..16], &3u32.to_le_bytes());
        // SHA1("abc") = a9993e36...
        assert_eq!(&f[16..20], &[0xa9, 0x99, 0x3e, 0x36]);
        assert_eq!(&f[36..44], &[0; 8]);
        let (h, b) = read_frame(&mut &f[..]).unwrap();
        assert_eq!((h.proto_id, h.serial, b.as_slice()), (1001, 7, &b"abc"[..]));
        let mut bad = f.clone();
        bad[44] ^= 1;
        assert!(read_frame(&mut &bad[..]).is_err(), "a body that fails its SHA1 is refused");
    }

    fn hex(v: &[u8]) -> String {
        v.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// Golden bytes from `protoc --encode` on the official .proto files (MoomooOpen/py-moomoo-api).
    #[test]
    fn requests_match_protoc() {
        // InitConnect.Request { c2s { clientVer: 1011 clientID: "desk-1" recvNotify: false packetEncAlgo: -1 programmingLanguage: "Rust" } }
        assert_eq!(hex(&init_connect_req("desk-1")), "0a1e08f30712066465736b2d31180020ffffffffffffffffff01320452757374");
        // Trd_GetPositionList.Request { c2s { header { trdEnv: 1 accID: 281756400001 trdMarket: 2 } } }
        assert_eq!(hex(&position_list_req(281_756_400_001, 2)), "0a0d0a0b08011081f3f5cf99081802");
        // Trd_GetAccList.Request { c2s { userID: 0 needGeneralSecAccount: true } }
        assert_eq!(hex(&acc_list_req()), "0a0408001801");
        // KeepAlive.Request { c2s { time: 1792581035 } }
        assert_eq!(hex(&keep_alive_req(1_792_581_035)), "0a0608abbbe2d606");
    }

    /// Replies encoded by `protoc --encode` from the documented fields decode to what they say.
    #[test]
    fn replies_from_protoc_decode() {
        // Trd_GetPositionList.Response: a short NVDA put (side 1, qty 1) and 100 NVDA shares
        let b = unhex("080022be010a0b08011081f3f5cf99081802126b084d10011a1455532e4e5644413236313132305031393030303022134e56444120323631313230203139302e30305029000000000000f03f310000000000000000390000000000001140490000000000907ac0510000000000003e406002f80102890233333333333312401242084e10001a0755532e4e56444122064e564944494129000000000000594031000000000000594039000000000090684049000000008030d340510000000000000000");
        let r = reply(&b).unwrap();
        assert_eq!(r.ret, 0);
        let p = parse_positions(r.s2c).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].id, p[0].side, p[0].code.as_str(), p[0].qty, p[0].price, p[0].val), (77, 1, "US.NVDA261120P190000", 1.0, 4.25, -425.0));
        assert_eq!((p[0].cost, p[0].sec_market, p[0].trd_market), (Some(4.55), Some(2), Some(2)));
        assert_eq!(p[0].signed_qty(), -1.0);
        assert_eq!((p[1].code.as_str(), p[1].name.as_str(), p[1].signed_qty(), p[1].val), ("US.NVDA", "NVIDIA", 100.0, 19650.0));
        let (legs, skipped) = map_positions(&p.into_iter().map(|x| (MARKET_US, x)).collect::<Vec<_>>());
        assert_eq!(legs.iter().map(|g| g.text()).collect::<Vec<_>>(), vec!["NVDA 20NOV26 190P −1", "NVDA +100"]);
        assert!(skipped.is_empty());
        // Trd_GetAccList.Response: one real universal account (US + ASX), one simulated
        let b = unhex("080022200a1308011081f3f5cf9908180218082002300448000a09080010c1a8a5041802");
        let accs = parse_accs(reply(&b).unwrap().s2c).unwrap();
        assert_eq!(accs, vec![Acc { env: 1, id: 281_756_400_001, markets: vec![2, 8], status: 0 }, Acc { env: 0, id: 9_000_001, markets: vec![2], status: 0 }]);
        // a refusal: retType -1 with its message
        let b = unhex("08ffffffffffffffffff01120d4e6f74206c6f6767656420696e");
        let r = reply(&b).unwrap();
        assert_eq!((r.ret, r.msg.as_str()), (-1, "Not logged in"));
    }

    #[test]
    fn negative_ints_and_doubles_round_trip() {
        let mut w = W::default();
        w.int(1, -1).double(5, 182.5).str(3, "US.NVDA").int(2, -400);
        let f = fields(&w.0).unwrap();
        assert_eq!(get(&f, 1).unwrap().int() as i32, -1);
        assert_eq!(get(&f, 2).unwrap().int() as i32, -400);
        assert_eq!(get(&f, 5).unwrap().double(), 182.5);
        assert_eq!(get(&f, 3).unwrap().str(), "US.NVDA");
        assert!(fields(&[0x08]).is_err(), "truncated varint");
        assert!(fields(&[0x0a, 0x05, 1]).is_err(), "truncated bytes");
    }

    #[test]
    fn packed_and_unpacked_market_lists_both_read() {
        let mut a = W::default();
        a.int(1, 1).uint(2, 9).int(3, 2).int(3, 8);
        let mut s = W::default();
        s.msg(1, &a);
        let mut b = W::default();
        b.int(1, 1).uint(2, 10).bytes(3, &[2, 8]);
        s.msg(1, &b);
        let accs = parse_accs(&s.0).unwrap();
        assert_eq!(accs[0].markets, vec![2, 8]);
        assert_eq!(accs[1].markets, vec![2, 8]);
    }

    // ---------------------------------------------------------------- codes

    #[test]
    fn option_codes_parse() {
        let opt = |c: &str| leg_from_code(c, 1.0).map(|g| (g.sym, g.kind, g.k, g.expiry.unwrap()));
        let ok = |s: &str, kind: char, k: f64, e: NaiveDate| Ok((s.to_string(), kind, k, e));
        assert_eq!(opt("US.NVDA261120C215000"), ok("NVDA", 'C', 215.0, d(2026, 11, 20)));
        assert_eq!(opt("US.NVDA261120P190000"), ok("NVDA", 'P', 190.0, d(2026, 11, 20)));
        // weekly expiries are just other dates
        assert_eq!(opt("US.SPY261023P580000"), ok("SPY", 'P', 580.0, d(2026, 10, 23)));
        assert_eq!(opt("US.QQQ261028C500000"), ok("QQQ", 'C', 500.0, d(2026, 10, 28)));
        // fractional and tiny strikes
        assert_eq!(opt("US.AAPL261120C182500"), ok("AAPL", 'C', 182.5, d(2026, 11, 20)));
        assert_eq!(opt("US.F261120C12500"), ok("F", 'C', 12.5, d(2026, 11, 20)));
        assert_eq!(opt("US.SNDL261120C500"), ok("SNDL", 'C', 0.5, d(2026, 11, 20)));
        assert_eq!(opt("US.TSLA270115P1000000"), ok("TSLA", 'P', 1000.0, d(2027, 1, 15)));
        // index roots, weekly and PM-settled, go to the index
        assert_eq!(opt("US.SPXW261120P5800000"), ok("^SPX", 'P', 5800.0, d(2026, 11, 20)));
        assert_eq!(opt("US.SPX261120C6000000"), ok("^SPX", 'C', 6000.0, d(2026, 11, 20)));
        assert_eq!(opt("US.NDXP261031C21000000"), ok("^NDX", 'C', 21000.0, d(2026, 10, 31)));
        assert_eq!(opt("US.VIX261118C20000"), ok("^VIX", 'C', 20.0, d(2026, 11, 18)));
        assert_eq!(opt("US.BRKB261120C500000"), ok("BRK-B", 'C', 500.0, d(2026, 11, 20)));
        // a ticker ending in C/P is still read from the right
        assert_eq!(opt("US.CP261120C80000"), ok("CP", 'C', 80.0, d(2026, 11, 20)));
        assert_eq!(opt("US.UP261120P5000"), ok("UP", 'P', 5.0, d(2026, 11, 20)));
        // lower case and no prefix
        assert_eq!(opt("us.nvda261120c215000"), ok("NVDA", 'C', 215.0, d(2026, 11, 20)));
        assert_eq!(opt("NVDA261120C215000"), ok("NVDA", 'C', 215.0, d(2026, 11, 20)));
    }

    #[test]
    fn nonstandard_and_foreign_codes_are_skipped_with_a_reason() {
        let why = |c: &str| leg_from_code(c, 1.0).unwrap_err();
        // mini (10-share) and adjusted contracts: root ends in a digit
        assert!(why("US.AAPL7261120C250000").contains("mini"));
        assert!(why("US.NVDA1261120C215000").contains("adjusted"));
        assert!(why("US.NVDA261131C215000").contains("bad expiry"));
        assert_eq!(why("HK.00700"), "HK market");
        assert_eq!(why("HK.TCH261127C400000"), "HK market");
        assert_eq!(why("AU.BHP"), "AU market");
        assert_eq!(why("US.ESmain_lower_case_futures?"), "code not understood");
    }

    #[test]
    fn stock_codes_parse() {
        let st = |c: &str| leg_from_code(c, -100.0).map(|g| (g.sym, g.kind, g.qty));
        assert_eq!(st("US.NVDA"), Ok(("NVDA".into(), 'S', -100.0)));
        assert_eq!(st("US.BRK.B"), Ok(("BRK-B".into(), 'S', -100.0)));
        assert_eq!(st("US.F"), Ok(("F".into(), 'S', -100.0)));
    }

    // ---------------------------------------------------------------- sync and merge

    #[test]
    fn demo_sync_maps_us_legs_and_lists_the_rest() {
        let (a, _) = fake(fake::Scenario { noise: true, ..fake::demo() });
        let r = sync(a).unwrap();
        let texts: Vec<String> = r.legs.iter().map(|g| format!("{} {}", g.key(), crate::pnl::qty_text(g.qty))).collect();
        assert_eq!(texts.len(), 4, "{texts:?}");
        assert!(texts[0].starts_with("NVDA ") && texts[0].ends_with("215C +2"), "{texts:?}");
        assert!(texts[1].ends_with("190P −1"), "short put from the side: {texts:?}");
        assert_eq!(texts[2], "NVDA −100");
        assert!(texts[3].starts_with("SPY ") && texts[3].ends_with("640P +1"));
        assert!(r.legs.iter().all(|g| g.src == Src::Moomoo));
        let skipped: Vec<(&str, &str)> = r.skipped.iter().map(|s| (s.code.as_str(), s.why.as_str())).collect();
        assert_eq!(skipped.len(), 4, "{skipped:?}");
        assert!(skipped.iter().any(|s| s.0.starts_with("US.AAPL7") && s.1.contains("mini")));
        assert!(skipped.contains(&("AU.BHP", "ASX market")));
        assert!(skipped.contains(&("HK.00700", "HK market")));
        assert!(skipped.contains(&("US.ESmain", "futures market")));
        assert!(!r.legs.iter().any(|g| g.sym == "TSLA"), "the simulated account is never read");
    }

    #[test]
    fn same_contract_in_two_accounts_sums_and_a_repeated_position_counts_once() {
        let mut sc = fake::Scenario { accounts: vec![(1, 1, vec![2], 0), (1, 2, vec![2], 0), (1, 3, vec![2], 1)], ..Default::default() };
        sc.positions = vec![
            ((1, 2), vec![fake::pos(1, "US.NVDA", "", 10.0, false, 2), fake::pos(9, "US.AMD", "", 5.0, false, 2)]),
            ((2, 2), vec![fake::pos(2, "US.NVDA", "", 15.0, false, 2), fake::pos(9, "US.AMD", "", 5.0, false, 2), fake::pos(3, "US.MSFT", "", 0.0, false, 2)]),
            ((3, 2), vec![fake::pos(4, "US.INTC", "", 7.0, false, 2)]),
        ];
        let (a, _) = fake(sc);
        let r = sync(a).unwrap();
        let t: Vec<String> = r.legs.iter().map(|g| g.text()).collect();
        assert_eq!(t, vec!["NVDA +25", "AMD +5"], "summed, deduped by position id, zero qty and the disabled account left out");
        assert_eq!(r.accounts, 2);
    }

    #[test]
    fn offline_and_refused_are_told_apart_quickly() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        drop(l);
        let t = Instant::now();
        assert!(matches!(sync(a), Err(Fail::Offline(_))));
        assert!(t.elapsed() < Duration::from_secs(2));
        let (b, _) = fake(fake::Scenario { acc_list_error: Some("Not logged in".into()), ..fake::demo() });
        assert_eq!(sync(b), Err(Fail::Refused("Not logged in".into())));
        let (c, _) = fake(fake::Scenario { accounts: vec![(0, 5, vec![2], 0)], ..Default::default() });
        assert!(matches!(sync(c), Err(Fail::Refused(e)) if e.contains("simulated")));
    }

    #[test]
    fn a_silent_server_times_out_instead_of_hanging() {
        // accepts, never answers: connect's read times out (IO_TIMEOUT), it does not hang
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let _keep: Vec<_> = l.incoming().take(1).collect();
            std::thread::sleep(Duration::from_secs(30));
        });
        let t = Instant::now();
        // what a real OpenD that nobody has logged in does: it reads InitConnect and never answers
        assert_eq!(sync(a), Err(Fail::Refused("OpenD is running but not logged in".into())));
        assert!(t.elapsed() < IO_TIMEOUT + Duration::from_secs(2));
    }

    #[test]
    fn only_loopback_addresses() {
        assert!(addr_from("127.0.0.1:11111").is_ok());
        assert!(addr_from("[::1]:11111").is_ok());
        assert!(addr_from("192.168.1.5:11111").is_err());
        assert!(addr_from("0.0.0.0:11111").is_err());
        assert!(addr_from("localhost").is_err());
    }

    fn leg(t: &str, src: Src) -> BookLeg {
        BookLeg { src, ..crate::pnl::parse_leg(t, d(2026, 10, 21)).unwrap() }
    }

    #[test]
    fn merge_replaces_synced_legs_wholesale_and_leaves_manual_ones() {
        let book = vec![
            leg("AAPL 20NOV26 250C +1", Src::Manual),
            leg("NVDA 20NOV26 215C +2", Src::Moomoo),
            leg("TSLA +10", Src::Manual),
            leg("AMD +50", Src::Moomoo),
        ];
        let synced = vec![leg("NVDA 20NOV26 215C +3", Src::Moomoo), leg("SPY 18DEC26 640P +1", Src::Moomoo)];
        let (out, skipped) = merge(&book, &synced);
        let t: Vec<(String, Src)> = out.iter().map(|g| (g.text(), g.src)).collect();
        assert_eq!(
            t,
            vec![
                ("AAPL 20NOV26 250C +1".into(), Src::Manual),
                ("TSLA +10".into(), Src::Manual),
                ("NVDA 20NOV26 215C +3".into(), Src::Moomoo),
                ("SPY 18DEC26 640P +1".into(), Src::Moomoo),
            ],
            "AMD closed in moomoo is gone; NVDA resized; manual legs untouched and in order"
        );
        assert!(skipped.is_empty());
        // an empty sync clears every synced leg and nothing else
        let (out, _) = merge(&book, &[]);
        assert_eq!(out.iter().map(|g| g.text()).collect::<Vec<_>>(), vec!["AAPL 20NOV26 250C +1", "TSLA +10"]);
        // syncing the same thing again changes nothing
        let (again, _) = merge(&merge(&book, &synced).0, &synced);
        assert_eq!(again, merge(&book, &synced).0);
    }

    #[test]
    fn a_synced_contract_already_held_manually_is_not_counted_twice() {
        let book = vec![leg("NVDA 20NOV26 215C +2", Src::Manual)];
        let (out, skipped) = merge(&book, &[leg("NVDA 20NOV26 215C +2", Src::Moomoo), leg("NVDA +100", Src::Moomoo)]);
        assert_eq!(out.iter().map(|g| (g.text(), g.src)).collect::<Vec<_>>(), vec![("NVDA 20NOV26 215C +2".into(), Src::Manual), ("NVDA +100".into(), Src::Moomoo)]);
        assert_eq!(skipped.len(), 1);
        assert!(skipped[0].why.contains("manual"));
    }

    #[test]
    fn chip_states() {
        let mut st = State::default();
        assert_eq!(chip(&st, 0), None);
        st.inflight = true;
        assert_eq!(chip(&st, 0).unwrap().0, "syncing…");
        st.last = Some(Err(Fail::Offline("x".into())));
        assert_eq!(chip(&st, 0), Some(("offline".into(), false)));
        st.last = Some(Ok(Synced::default()));
        assert!(chip(&st, 4).unwrap().0.starts_with("4 legs"));
        st.off = true;
        assert_eq!(chip(&st, 4), None);
    }
}
