//! Launchpad (LP) logic: panel specs, tiling, focus moves, LP commands. Pure; port of desk/layout.py,
//! checked against tests/vectors_lp.json. App wiring is in app_lp.rs, drawing in ui_lp.rs.

pub const MAX_PANELS: usize = 4;
/// An options / ETF market maker's screen: chain, smile, ETF premium to NAV, Fed odds.
pub const DEFAULT_LAYOUT: [&str; 4] = ["NVDA OMON", "NVDA SKEW", "SPY ETF", "WIRP"];
/// Functions about the market, not one security (no ticker in the spec).
pub const MARKET_WIDE: [&str; 11] = ["WIRP", "GC", "EQS", "MOST", "WEI", "ECO", "TOP", "ETF", "ADR", "FVD", "PNL"];

pub fn market_wide(f: &str) -> bool {
    MARKET_WIDE.contains(&f)
}

/// 'NVDA OMON' -> (NVDA, OMON); 'WIRP' -> (None, WIRP); 'nvda' -> (NVDA, GP).
pub fn parse_panel(spec: &str, known: &dyn Fn(&str) -> bool) -> (Option<String>, String) {
    let up = spec.to_uppercase();
    let toks: Vec<&str> = up.split_whitespace().collect();
    match toks.as_slice() {
        [] => (None, "GP".into()),
        [t] if known(t) || market_wide(t) => (None, t.to_string()),
        [t] => (Some(t.to_string()), "GP".into()),
        [t, .., f] => (Some(t.to_string()), f.to_string()),
    }
}

pub fn format_panel(ticker: Option<&str>, func: &str) -> String {
    match ticker {
        None => func.to_string(),
        Some(t) => format!("{t} {func}"),
    }
}

pub type R = (i32, i32, i32, i32);

/// Panel rectangles (x, y, w, h) tiling a w x h area: 1 full, 2 side by side, 3 = one big on the left
/// and two stacked on the right, 4 = 2 x 2.
pub fn grid_rects(n: usize, w: i32, h: i32) -> Vec<R> {
    let n = n.clamp(1, MAX_PANELS);
    let (lw, th) = (w / 2, h / 2);
    match n {
        1 => vec![(0, 0, w, h)],
        2 => vec![(0, 0, lw, h), (lw, 0, w - lw, h)],
        3 => vec![(0, 0, lw, h), (lw, 0, w - lw, th), (lw, th, w - lw, h - th)],
        _ => vec![(0, 0, lw, th), (lw, 0, w - lw, th), (0, th, lw, h - th), (lw, th, w - lw, h - th)],
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Index of the panel next to rects[i] in that direction (i itself if none). Prefers panels that
/// overlap on the other axis, then the nearest.
pub fn neighbour(rects: &[R], i: usize, dir: Dir) -> usize {
    let (x, y, w, h) = rects[i];
    let (cx, cy) = (x as f64 + w as f64 / 2.0, y as f64 + h as f64 / 2.0);
    let mut best = (i, None::<(u8, i32, f64)>);
    for (j, &(x2, y2, w2, h2)) in rects.iter().enumerate() {
        if j == i {
            continue;
        }
        let (gap, overlap) = match dir {
            Dir::Right if x2 >= x + w => (x2 - (x + w), (y + h).min(y2 + h2) - y.max(y2)),
            Dir::Left if x2 + w2 <= x => (x - (x2 + w2), (y + h).min(y2 + h2) - y.max(y2)),
            Dir::Down if y2 >= y + h => (y2 - (y + h), (x + w).min(x2 + w2) - x.max(x2)),
            Dir::Up if y2 + h2 <= y => (y - (y2 + h2), (x + w).min(x2 + w2) - x.max(x2)),
            _ => continue,
        };
        let (cx2, cy2) = (x2 as f64 + w2 as f64 / 2.0, y2 as f64 + h2 as f64 / 2.0);
        let off = if matches!(dir, Dir::Left | Dir::Right) { (cy2 - cy).abs() } else { (cx2 - cx).abs() };
        let score = (if overlap > 0 { 0 } else { 1 }, gap, off);
        if best.1.is_none_or(|b| score.partial_cmp(&b) == Some(std::cmp::Ordering::Less)) {
            best = (j, Some(score));
        }
    }
    best.0
}

#[derive(Clone, Debug, PartialEq)]
pub enum LpCmd {
    None,
    Load(Option<String>),
    Save(String),
    Del(String),
    Add(String),
    Close,
    List,
    /// Retarget the focused panel: ticker and/or function (None keeps it).
    Set(Option<String>, Option<String>),
    Other(String),
}

/// A command typed while the Launchpad is open.
pub fn parse_lp_command(raw: &str, known: &dyn Fn(&str) -> bool) -> LpCmd {
    let up = raw.to_uppercase();
    let toks: Vec<&str> = up.split_whitespace().collect();
    if toks.is_empty() {
        return LpCmd::None;
    }
    if toks[0] == "LP" {
        let rest = &toks[1..];
        return match rest {
            [] => LpCmd::Load(None),
            ["SAVE", n, ..] => LpCmd::Save(n.to_lowercase()),
            ["DEL" | "RM", n, ..] => LpCmd::Del(n.to_lowercase()),
            ["ADD", spec @ ..] if !spec.is_empty() => LpCmd::Add(spec.join(" ")),
            ["CLOSE", ..] => LpCmd::Close,
            ["LIST", ..] => LpCmd::List,
            [n, ..] => LpCmd::Load(Some(n.to_lowercase())),
        };
    }
    match toks.as_slice() {
        [t] if known(t) || market_wide(t) => LpCmd::Set(None, Some(t.to_string())),
        [t] => LpCmd::Set(Some(t.to_string()), None),
        [t, f] => LpCmd::Set(Some(t.to_string()), Some(f.to_string())),
        _ => LpCmd::Other(raw.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn layout_matches_python() {
        let p = format!("{}/../tests/vectors_lp.json", env!("CARGO_MANIFEST_DIR"));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let known_list: Vec<String> = v["known_funcs"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
        let known = |t: &str| known_list.iter().any(|k| k == t);
        for c in v["parse_panel"].as_array().unwrap() {
            let (t, f) = parse_panel(c["spec"].as_str().unwrap(), &known);
            assert_eq!(json!([t, f]), c["out"], "{c}");
        }
        for c in v["parse_lp_command"].as_array().unwrap() {
            let got = match parse_lp_command(c["raw"].as_str().unwrap(), &known) {
                LpCmd::None => json!(["none"]),
                LpCmd::Load(n) => json!(["load", n]),
                LpCmd::Save(n) => json!(["save", n]),
                LpCmd::Del(n) => json!(["del", n]),
                LpCmd::Add(s) => json!(["add", s]),
                LpCmd::Close => json!(["close"]),
                LpCmd::List => json!(["list"]),
                LpCmd::Set(t, f) => json!(["set", t, f]),
                LpCmd::Other(r) => json!(["other", r]),
            };
            assert_eq!(got, c["out"], "{c}");
        }
        for c in v["grid_rects"].as_array().unwrap() {
            let got = grid_rects(c["n"].as_u64().unwrap() as usize, c["w"].as_i64().unwrap() as i32, c["h"].as_i64().unwrap() as i32);
            let got: Vec<Value> = got.iter().map(|r| json!([r.0, r.1, r.2, r.3])).collect();
            assert_eq!(Value::Array(got), c["out"], "{c}");
        }
        for c in v["neighbour"].as_array().unwrap() {
            let rects: Vec<R> = c["rects"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    let a: Vec<i32> = r.as_array().unwrap().iter().map(|x| x.as_i64().unwrap() as i32).collect();
                    (a[0], a[1], a[2], a[3])
                })
                .collect();
            let dir = match c["dir"].as_str().unwrap() {
                "left" => Dir::Left,
                "right" => Dir::Right,
                "up" => Dir::Up,
                _ => Dir::Down,
            };
            assert_eq!(neighbour(&rects, c["i"].as_u64().unwrap() as usize, dir) as u64, c["out"].as_u64().unwrap(), "{c}");
        }
    }
}
