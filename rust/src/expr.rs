//! Expressions over tickers (`NVDA/AMD`, `SPY-IVV`, `2*XLK-QQQ`) and alert rules. Pure: no I/O.
//! Port of desk/expr.py, checked against tests/vectors_expr.json and tests/vectors_alrt.json.
//!
//! Grammar (usual precedence, left associative):
//!     expr   := term (('+' | '-') term)*
//!     term   := factor (('*' | '/') factor)*
//!     factor := NUMBER | TICKER | '(' expr ')' | '-' factor
//! A ticker is Yahoo-style: letters, digits, '.', '^', '='; a hyphen followed by exactly one letter stays
//! in the ticker (BRK-B, BF-B), any other hyphen is a minus (SPY-IVV). Spaces force a minus: 'T - V'.
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Num(f64),
    Sym(String),
    Neg(Box<Node>),
    Bin(char, Box<Node>, Box<Node>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(String),
    Sym(String),
    Op(char),
}

pub type ExprError = String;

fn sym_char(c: u8) -> bool {
    c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, b'.' | b'^' | b'=')
}

pub fn tokenize(text: &str) -> Result<Vec<Tok>, ExprError> {
    let s = text.to_uppercase();
    let b = s.trim().as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let digits = |mut j: usize| {
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        j
    };
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let c = b[i];
        let next_digit = i + 1 < b.len() && b[i + 1].is_ascii_digit();
        if c.is_ascii_digit() || (c == b'.' && next_digit) {
            let mut j = if c == b'.' { digits(i + 1) } else { digits(i) };
            if c != b'.' && j + 1 < b.len() && b[j] == b'.' && b[j + 1].is_ascii_digit() {
                j = digits(j + 1);
            }
            out.push(Tok::Num(String::from_utf8_lossy(&b[i..j]).into()));
            i = j;
        } else if c.is_ascii_uppercase() || c == b'^' {
            let mut j = i + 1;
            while j < b.len() && sym_char(b[j]) {
                j += 1;
            }
            // '-X' with a single letter X (not followed by more ticker characters) stays in the ticker
            if j + 1 < b.len() && b[j] == b'-' && b[j + 1].is_ascii_uppercase() && (j + 2 >= b.len() || !sym_char(b[j + 2])) {
                j += 2;
            }
            out.push(Tok::Sym(String::from_utf8_lossy(&b[i..j]).into()));
            i = j;
        } else {
            // one character (whole UTF-8 sequence, for the error message)
            let ch = s.trim()[i..].chars().next().unwrap();
            if !"+-*/()".contains(ch) {
                return Err(format!("unexpected '{ch}'"));
            }
            out.push(Tok::Op(ch));
            i += ch.len_utf8();
        }
    }
    Ok(out)
}

pub fn parse(text: &str) -> Result<Node, ExprError> {
    let toks = tokenize(text)?;
    if toks.is_empty() {
        return Err("empty".into());
    }
    struct P {
        toks: Vec<Tok>,
        i: usize,
    }
    impl P {
        fn peek_op(&self) -> Option<char> {
            match self.toks.get(self.i) {
                Some(Tok::Op(c)) => Some(*c),
                _ => None,
            }
        }
        fn take(&mut self) -> Result<Tok, ExprError> {
            let t = self.toks.get(self.i).cloned().ok_or("unexpected end")?;
            self.i += 1;
            Ok(t)
        }
        fn factor(&mut self) -> Result<Node, ExprError> {
            match self.take()? {
                Tok::Num(v) => Ok(Node::Num(v.parse().map_err(|_| format!("bad number {v}"))?)),
                Tok::Sym(s) => Ok(Node::Sym(s)),
                Tok::Op('(') => {
                    let n = self.expr()?;
                    if self.take()? != Tok::Op(')') {
                        return Err("missing )".into());
                    }
                    Ok(n)
                }
                Tok::Op('-') => Ok(Node::Neg(Box::new(self.factor()?))),
                Tok::Op(c) => Err(format!("unexpected '{c}'")),
            }
        }
        fn term(&mut self) -> Result<Node, ExprError> {
            let mut n = self.factor()?;
            while let Some(op @ ('*' | '/')) = self.peek_op() {
                self.i += 1;
                n = Node::Bin(op, Box::new(n), Box::new(self.factor()?));
            }
            Ok(n)
        }
        fn expr(&mut self) -> Result<Node, ExprError> {
            let mut n = self.term()?;
            while let Some(op @ ('+' | '-')) = self.peek_op() {
                self.i += 1;
                n = Node::Bin(op, Box::new(n), Box::new(self.term()?));
            }
            Ok(n)
        }
    }
    let mut p = P { toks, i: 0 };
    let n = p.expr()?;
    if p.i != p.toks.len() {
        let t = match &p.toks[p.i] {
            Tok::Num(s) | Tok::Sym(s) => s.clone(),
            Tok::Op(c) => c.to_string(),
        };
        return Err(format!("unexpected '{t}'"));
    }
    Ok(n)
}

/// Tickers in first-seen order, without repeats.
pub fn symbols(node: &Node) -> Vec<String> {
    fn walk(n: &Node, out: &mut Vec<String>) {
        match n {
            Node::Sym(s) if !out.contains(s) => out.push(s.clone()),
            Node::Neg(a) => walk(a, out),
            Node::Bin(_, a, b) => {
                walk(a, out);
                walk(b, out);
            }
            _ => {}
        }
    }
    let mut out = vec![];
    walk(node, &mut out);
    out
}

/// True when text is an expression with at least one ticker and one operator (not a lone ticker).
pub fn is_expression(text: &str) -> bool {
    parse(text).is_ok_and(|n| matches!(n, Node::Bin(..) | Node::Neg(_)) && !symbols(&n).is_empty())
}

fn num_text(v: f64) -> String {
    if v == v.trunc() && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

/// Canonical text: NVDA/AMD, 2*XLK-QQQ, (A+B)/2.
pub fn to_text(node: &Node) -> String {
    fn prec(op: char) -> u8 {
        if matches!(op, '+' | '-') { 1 } else { 2 }
    }
    fn one_letter(b: &str) -> bool {
        let by = b.as_bytes();
        !by.is_empty() && by[0].is_ascii_uppercase() && (by.len() == 1 || !sym_char(by[1]))
    }
    fn go(n: &Node, parent: u8, right: bool) -> String {
        match n {
            Node::Num(v) => num_text(*v),
            Node::Sym(s) => s.clone(),
            Node::Neg(a) => format!("-{}", go(a, 3, false)),
            Node::Bin(op, a, b) => {
                let p = prec(*op);
                let (a, b) = (go(a, p, false), go(b, p, true));
                // 'T - V' needs spaces, or it reads back as the ticker T-V (like BRK-B).
                let spaced = *op == '-' && a.chars().last().is_some_and(|c| c.is_alphabetic()) && one_letter(&b);
                let s = if spaced { format!("{a} - {b}") } else { format!("{a}{op}{b}") };
                if p < parent || (right && p == parent) { format!("({s})") } else { s }
            }
        }
    }
    go(node, 0, false)
}

/// Value of the expression; None when a ticker is missing (or NaN) or a division by zero happens.
pub fn evaluate(node: &Node, values: &dyn Fn(&str) -> Option<f64>) -> Option<f64> {
    match node {
        Node::Num(v) => Some(*v),
        Node::Sym(s) => values(s).filter(|v| !v.is_nan()),
        Node::Neg(a) => evaluate(a, values).map(|v| -v),
        Node::Bin(op, a, b) => {
            let (a, b) = (evaluate(a, values)?, evaluate(b, values)?);
            match op {
                '+' => Some(a + b),
                '-' => Some(a - b),
                '*' => Some(a * b),
                _ => (b != 0.0).then(|| a / b),
            }
        }
    }
}

pub fn evaluate_map(node: &Node, values: &HashMap<String, Option<f64>>) -> Option<f64> {
    evaluate(node, &|s| values.get(s).copied().flatten())
}

/// Keep only the keys (dates or timestamps) every series has, in order. Output in input order.
pub fn align<K: Ord + Clone>(series: &[(String, Vec<(K, Option<f64>)>)]) -> (Vec<K>, Vec<(String, Vec<f64>)>) {
    if series.is_empty() {
        return (vec![], vec![]);
    }
    let maps: Vec<std::collections::BTreeMap<K, f64>> =
        series.iter().map(|(_, pts)| pts.iter().filter_map(|(k, v)| v.map(|v| (k.clone(), v))).collect()).collect();
    let mut common: BTreeSet<K> = maps[0].keys().cloned().collect();
    for m in &maps[1..] {
        common.retain(|k| m.contains_key(k));
    }
    let keys: Vec<K> = common.into_iter().collect();
    let out = series.iter().zip(&maps).map(|((s, _), m)| (s.clone(), keys.iter().map(|k| m[k]).collect())).collect();
    (keys, out)
}

pub fn evaluate_series(node: &Node, aligned: &[(String, Vec<f64>)], n: usize) -> Vec<Option<f64>> {
    (0..n)
        .map(|i| evaluate(node, &|s| aligned.iter().find(|(k, _)| k == s).and_then(|(_, v)| v.get(i).copied())))
        .collect()
}

/// (z of the last value, mean, sample sd) over the trailing window (last value included).
pub fn zscore(values: &[Option<f64>], window: usize) -> (Option<f64>, Option<f64>, Option<f64>) {
    let xs: Vec<f64> = values[values.len().saturating_sub(window)..].iter().flatten().copied().collect();
    if xs.len() < 3 {
        return (None, None, None);
    }
    let n = xs.len() as f64;
    let m = xs.iter().sum::<f64>() / n;
    let sd = (xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    let z = (sd > 0.0).then(|| (xs[xs.len() - 1] - m) / sd);
    (z, Some(m), Some(sd))
}

// ---------------------------------------------------------------- alerts

pub const ALERT_FIELDS: [&str; 2] = ["PX", "IV30"];

#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub expr: String,
    pub field: String,
    pub op: String,
    pub level: f64,
}

/// 'NVDA > 220' -> expr NVDA, field PX; 'NVDA IV30 > 45' -> field IV30, level 0.45 (vol points);
/// 'NVDA/AMD < 0.4' -> expr 'NVDA/AMD'.
pub fn parse_alert(text: &str) -> Result<Alert, ExprError> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^\s*(.+?)\s*(>=|<=|>|<)\s*(-?\d+(?:\.\d+)?)\s*(%?)\s*$").unwrap());
    let up = text.to_uppercase();
    let m = re.captures(&up).ok_or("use: ALRT NVDA > 220  ·  ALRT NVDA/AMD < 0.4  ·  ALRT NVDA IV30 > 45")?;
    let (mut lhs, op) = (m[1].to_string(), m[2].to_string());
    let mut level: f64 = m[3].parse().map_err(|_| "bad level")?;
    let mut field = "PX".to_string();
    let parts: Vec<&str> = lhs.split_whitespace().collect();
    if parts.len() >= 2 && ALERT_FIELDS.contains(parts.last().unwrap()) {
        field = parts.last().unwrap().to_string();
        lhs = parts[..parts.len() - 1].join(" ");
    }
    let node = parse(&lhs)?;
    if field == "IV30" {
        if !matches!(node, Node::Sym(_)) {
            return Err("IV30 alerts take one ticker".into());
        }
        level /= 100.0;
    }
    Ok(Alert { expr: to_text(&node), field, op, level })
}

/// Python's `f"{v:g}"`: 6 significant digits, trailing zeros dropped, exponent outside 1e-4..1e6.
pub fn fmt_g(v: f64) -> String {
    if v == 0.0 {
        return "0".into();
    }
    if !v.is_finite() {
        return if v.is_nan() { "nan".into() } else if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let e = format!("{v:.5e}");
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if !(-4..6).contains(&exp) {
        format!("{}e{}{:02}", trim(mant.to_string()), if exp < 0 { '-' } else { '+' }, exp.abs())
    } else {
        trim(format!("{:.*}", (5 - exp) as usize, v))
    }
}

pub fn alert_text(a: &Alert) -> String {
    let iv = a.field == "IV30";
    let lvl = if iv { a.level * 100.0 } else { a.level };
    format!("{}{} {} {}", a.expr, if iv { " IV30" } else { "" }, a.op, fmt_g(lvl))
}

#[derive(Clone, Debug, PartialEq)]
pub enum AlrtCmd {
    List,
    Del(usize),
    Clear,
    Add(Alert),
    Error(String),
}

/// ALRT -> List, ALRT DEL n / RM n (1-based, as listed) -> Del, ALRT CLEAR -> Clear, ALRT NVDA > 220 -> Add.
pub fn parse_alrt_command(raw: &str) -> AlrtCmd {
    let up = raw.to_uppercase();
    let mut toks: Vec<&str> = up.split_whitespace().collect();
    if toks.first() == Some(&"ALRT") {
        toks.remove(0);
    }
    match toks.as_slice() {
        [] => AlrtCmd::List,
        ["DEL" | "RM", rest @ ..] => match rest {
            [n] if n.chars().all(|c| c.is_ascii_digit()) && n.parse::<usize>().is_ok_and(|n| n >= 1) => AlrtCmd::Del(n.parse().unwrap()),
            _ => AlrtCmd::Error("use: ALRT DEL <number from the list>".into()),
        },
        ["CLEAR"] => AlrtCmd::Clear,
        _ => match parse_alert(&toks.join(" ")) {
            Ok(a) => AlrtCmd::Add(a),
            Err(e) => AlrtCmd::Error(e),
        },
    }
}

/// Where value sits against the level on a track of level ± span (fraction of |level|): 0 left end,
/// 0.5 the level, 1 right end; None when unknown.
pub fn alert_gauge(value: Option<f64>, level: f64, span: f64) -> Option<f64> {
    let v = value?;
    let width = if level.abs() * span != 0.0 { level.abs() * span } else { span };
    Some((0.5 + (v - level) / (2.0 * width)).clamp(0.0, 1.0))
}

pub fn holds(value: f64, op: &str, level: f64) -> bool {
    match op {
        ">" => value > level,
        "<" => value < level,
        ">=" => value >= level,
        _ => value <= level,
    }
}

/// One check of an alert: (fire, armed). Fires once when the condition becomes true from false; re-arms
/// only after it is false again. armed=None is a new alert: the first value only sets the state (already
/// past the level is not a crossing). A missing value changes nothing.
pub fn step(armed: Option<bool>, value: Option<f64>, op: &str, level: f64) -> (bool, Option<bool>) {
    let Some(v) = value else { return (false, armed) };
    let now = holds(v, op, level);
    match armed {
        None => (false, Some(!now)),
        Some(true) if now => (true, Some(false)),
        Some(a) => (false, Some(if now { a } else { true })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn vectors(name: &str) -> Value {
        let p = format!("{}/../tests/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn node_json(n: &Node) -> Value {
        match n {
            Node::Num(v) => serde_json::json!(["num", v]),
            Node::Sym(s) => serde_json::json!(["sym", s]),
            Node::Neg(a) => serde_json::json!(["neg", node_json(a)]),
            Node::Bin(op, a, b) => serde_json::json!(["bin", op.to_string(), node_json(a), node_json(b)]),
        }
    }

    fn opt(v: &Value) -> Option<f64> {
        v.as_f64()
    }

    fn close(a: Option<f64>, b: Option<f64>) -> bool {
        match (a, b) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-12 * (1.0 + y.abs()),
            (None, None) => true,
            _ => false,
        }
    }

    #[test]
    fn expressions_match_python() {
        let v = vectors("vectors_expr.json");
        for c in v["tokenize"].as_array().unwrap() {
            let got = tokenize(c["text"].as_str().unwrap());
            match &c["out"] {
                Value::Object(e) => assert_eq!(got.unwrap_err(), e["error"].as_str().unwrap(), "{c}"),
                want => {
                    let got: Vec<Value> = got
                        .unwrap()
                        .iter()
                        .map(|t| match t {
                            Tok::Num(s) => serde_json::json!(["num", s]),
                            Tok::Sym(s) => serde_json::json!(["sym", s]),
                            Tok::Op(c) => serde_json::json!(["op", c.to_string()]),
                        })
                        .collect();
                    assert_eq!(&Value::Array(got), want, "{c}");
                }
            }
        }
        for c in v["parse"].as_array().unwrap() {
            let got = parse(c["text"].as_str().unwrap());
            match &c["out"] {
                Value::Object(e) => assert_eq!(got.unwrap_err(), e["error"].as_str().unwrap(), "{c}"),
                want => {
                    let n = got.unwrap();
                    assert_eq!(&node_json(&n), want, "{c}");
                    assert_eq!(to_text(&n), c["to_text"].as_str().unwrap(), "{c}");
                    let syms: Vec<Value> = symbols(&n).into_iter().map(Value::from).collect();
                    assert_eq!(Value::Array(syms), c["symbols"], "{c}");
                    // the canonical text reads back to the same tree
                    assert_eq!(parse(&to_text(&n)).unwrap(), n, "{c}");
                }
            }
        }
        for c in v["is_expression"].as_array().unwrap() {
            assert_eq!(is_expression(c["text"].as_str().unwrap()), c["out"].as_bool().unwrap(), "{c}");
        }
        for c in v["evaluate"].as_array().unwrap() {
            let vals: HashMap<String, Option<f64>> =
                c["values"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), opt(v))).collect();
            let n = parse(c["text"].as_str().unwrap()).unwrap();
            assert!(close(evaluate_map(&n, &vals), opt(&c["out"])), "{c}");
        }
        for c in v["align"].as_array().unwrap() {
            let series: Vec<(String, Vec<(i64, Option<f64>)>)> = c["series"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, pts)| (k.clone(), pts.as_array().unwrap().iter().map(|p| (p[0].as_i64().unwrap(), opt(&p[1]))).collect()))
                .collect();
            let (keys, out) = align(&series);
            assert_eq!(keys, c["keys"].as_array().unwrap().iter().map(|k| k.as_i64().unwrap()).collect::<Vec<_>>(), "{c}");
            for (s, vals) in out {
                let want: Vec<f64> = c["out"][&s].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
                assert_eq!(vals, want, "{c}");
            }
        }
        for c in v["evaluate_series"].as_array().unwrap() {
            let aligned: Vec<(String, Vec<f64>)> = c["aligned"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()))
                .collect();
            let n = parse(c["text"].as_str().unwrap()).unwrap();
            let got = evaluate_series(&n, &aligned, c["n"].as_u64().unwrap() as usize);
            let want: Vec<Option<f64>> = c["out"].as_array().unwrap().iter().map(opt).collect();
            assert!(got.iter().zip(&want).all(|(a, b)| close(*a, *b)) && got.len() == want.len(), "{c}");
        }
        for c in v["zscore"].as_array().unwrap() {
            let vals: Vec<Option<f64>> = c["values"].as_array().unwrap().iter().map(opt).collect();
            let (z, m, sd) = zscore(&vals, c["window"].as_u64().unwrap() as usize);
            let o = c["out"].as_array().unwrap();
            assert!(close(z, opt(&o[0])) && close(m, opt(&o[1])) && close(sd, opt(&o[2])), "{c}");
        }
    }

    #[test]
    fn alerts_match_python() {
        let v = vectors("vectors_alrt.json");
        for c in v["parse_alert"].as_array().unwrap() {
            let got = parse_alert(c["text"].as_str().unwrap());
            let o = &c["out"];
            if let Some(e) = o.get("error") {
                assert_eq!(got.unwrap_err(), e.as_str().unwrap(), "{c}");
            } else {
                let a = got.unwrap();
                assert_eq!(a.expr, o["expr"].as_str().unwrap(), "{c}");
                assert_eq!(a.field, o["field"].as_str().unwrap(), "{c}");
                assert_eq!(a.op, o["op"].as_str().unwrap(), "{c}");
                assert!(close(Some(a.level), opt(&o["level"])), "{c}");
            }
        }
        for c in v["alert_text"].as_array().unwrap() {
            let a = &c["alert"];
            let al = Alert {
                expr: a["expr"].as_str().unwrap().into(),
                field: a["field"].as_str().unwrap_or("PX").into(),
                op: a["op"].as_str().unwrap().into(),
                level: a["level"].as_f64().unwrap(),
            };
            assert_eq!(alert_text(&al), c["out"].as_str().unwrap(), "{c}");
        }
        for c in v["holds"].as_array().unwrap() {
            let got = holds(c["value"].as_f64().unwrap(), c["op"].as_str().unwrap(), c["level"].as_f64().unwrap());
            assert_eq!(got, c["out"].as_bool().unwrap(), "{c}");
        }
        for c in v["parse_alrt_command"].as_array().unwrap() {
            let got = parse_alrt_command(c["raw"].as_str().unwrap());
            let o = &c["out"];
            let ok = match (&got, o[0].as_str().unwrap()) {
                (AlrtCmd::List, "list") | (AlrtCmd::Clear, "clear") => true,
                (AlrtCmd::Del(n), "del") => *n as u64 == o[1].as_u64().unwrap(),
                (AlrtCmd::Error(e), "error") => e == o[1].as_str().unwrap(),
                (AlrtCmd::Add(a), "add") => {
                    a.expr == o[1]["expr"].as_str().unwrap()
                        && a.field == o[1]["field"].as_str().unwrap()
                        && a.op == o[1]["op"].as_str().unwrap()
                        && close(Some(a.level), opt(&o[1]["level"]))
                }
                _ => false,
            };
            assert!(ok, "{c} got {got:?}");
        }
        for c in v["alert_gauge"].as_array().unwrap() {
            let got = alert_gauge(opt(&c["value"]), c["level"].as_f64().unwrap(), 0.10);
            assert!(close(got, opt(&c["out"])), "{c} got {got:?}");
        }
        for c in v["step"].as_array().unwrap() {
            let (op, level) = (c["op"].as_str().unwrap(), c["level"].as_f64().unwrap());
            let mut armed = c["start"].as_bool();
            for s in c["steps"].as_array().unwrap() {
                let (fire, a) = step(armed, opt(&s["value"]), op, level);
                assert_eq!(fire, s["fire"].as_bool().unwrap(), "{c}");
                assert_eq!(a, s["armed"].as_bool(), "{c}");
                armed = a;
            }
        }
    }

    #[test]
    fn g_format_like_python() {
        for (v, s) in [(45.00000000000001, "45"), (0.4, "0.4"), (220.0, "220"), (1234567.0, "1.23457e+06"), (0.00001, "1e-05"), (-2.5, "-2.5"), (0.0001, "0.0001")] {
            assert_eq!(fmt_g(v), s);
        }
    }
}
