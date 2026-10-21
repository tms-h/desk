//! Saved Launchpad layouts in ~/.config/desk/config.toml, next to the watchlist (same format as
//! desk/store.py, so the Python and Rust apps share them):
//!
//!     [layouts]
//!     default = ["NVDA OMON", "NVDA SKEW", "SPY ETF", "WIRP"]
use std::collections::BTreeMap;

fn read() -> Option<toml::Value> {
    // a whole document is a Table: toml 1.x parses `Value` as a single value and fails on files
    let t: toml::Table = std::fs::read_to_string(crate::live::config_path()).ok()?.parse().ok()?;
    Some(toml::Value::Table(t))
}

/// Remove every `[header]` / `[[header]]` table (up to the next table header) from TOML text.
pub fn strip_tables(text: &str, header: &str) -> String {
    let (a, b) = (format!("[{header}]"), format!("[[{header}]]"));
    let mut out = String::new();
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        let head = line.trim_end_matches(['\n', '\r']).trim_end_matches([' ', '\t']);
        if head == a || head == b {
            skipping = true;
            continue;
        }
        if skipping && line.starts_with('[') {
            skipping = false;
        }
        if !skipping {
            out.push_str(line);
        }
    }
    out.trim_end().to_string() + "\n"
}

fn write_table(header: &str, block: &str) -> std::io::Result<String> {
    let path = crate::live::config_path();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| "# desk config\n".into());
    let mut text = strip_tables(&text, header);
    if !block.is_empty() {
        text = format!("{}\n\n{}\n", text.trim_end(), block.trim_end());
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path.display().to_string())
}

/// Replace every `[[header]]` table in config.toml with `block` (the PNL book).
pub fn write_table_pub(header: &str, block: &str) -> std::io::Result<String> {
    write_table(header, block)
}

fn q(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn load_layouts() -> BTreeMap<String, Vec<String>> {
    let Some(v) = read() else { return BTreeMap::new() };
    let Some(t) = v.get("layouts").and_then(|l| l.as_table()) else { return BTreeMap::new() };
    t.iter()
        .filter_map(|(k, v)| {
            let specs: Vec<String> = v.as_array()?.iter().map(|p| p.as_str().map(String::from).unwrap_or_else(|| p.to_string())).collect();
            (!specs.is_empty()).then(|| (k.clone(), specs))
        })
        .collect()
}

pub fn layouts_text(layouts: &BTreeMap<String, Vec<String>>) -> String {
    if layouts.is_empty() {
        return String::new();
    }
    let plain = |k: &str| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let mut lines = vec!["[layouts]".to_string()];
    for (k, v) in layouts {
        let name = if plain(k) { k.clone() } else { q(k) };
        lines.push(format!("{name} = [{}]", v.iter().map(|p| q(p)).collect::<Vec<_>>().join(", ")));
    }
    lines.join("\n")
}

pub fn save_layouts(layouts: &BTreeMap<String, Vec<String>>) -> std::io::Result<String> {
    write_table("layouts", &layouts_text(layouts))
}

// ---------------------------------------------------------------- alerts (desk/store.py)

/// One ALRT rule as saved: the parsed alert plus when it last fired ("YYYY-MM-DD HH:MM", or empty).
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub a: crate::expr::Alert,
    pub fired: String,
}

pub fn load_alerts() -> Vec<Rule> {
    let Some(v) = read() else { return vec![] };
    let Some(list) = v.get("alert").and_then(|a| a.as_array()) else { return vec![] };
    list.iter()
        .filter_map(|a| {
            let field = a.get("field").and_then(|x| x.as_str()).unwrap_or("PX").to_uppercase();
            let op = a.get("op")?.as_str()?.to_string();
            if !["PX", "IV30"].contains(&field.as_str()) || ![">", "<", ">=", "<="].contains(&op.as_str()) {
                return None;
            }
            let lv = a.get("level")?;
            let level = lv.as_float().or(lv.as_integer().map(|i| i as f64))?;
            let expr = a.get("expr")?.as_str()?.to_string();
            let fired = a.get("fired").and_then(|x| x.as_str()).unwrap_or("").to_string();
            Some(Rule { a: crate::expr::Alert { expr, field, op, level }, fired })
        })
        .collect()
}

/// Python's repr(float): always a decimal point or an exponent.
fn float_repr(v: f64) -> String {
    let s = format!("{v:?}");
    match s.split_once('e') {
        Some((m, e)) if !e.starts_with('-') => format!("{m}e+{e:0>2}"),
        Some((m, e)) => format!("{m}e-{:0>2}", &e[1..]),
        None => s,
    }
}

pub fn alerts_text(rules: &[Rule]) -> String {
    let blocks: Vec<String> = rules
        .iter()
        .map(|r| {
            let mut b = format!("[[alert]]\nexpr = {}", q(&r.a.expr));
            if r.a.field != "PX" {
                b += &format!("\nfield = {}", q(&r.a.field));
            }
            b += &format!("\nop = {}\nlevel = {}", q(&r.a.op), float_repr(r.a.level));
            if !r.fired.is_empty() {
                b += &format!("\nfired = {}", q(&r.fired));
            }
            b
        })
        .collect();
    blocks.join("\n\n")
}

pub fn save_alerts(rules: &[Rule]) -> std::io::Result<String> {
    write_table("alert", &alerts_text(rules))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_and_writes_tables_like_python() {
        let t = "watchlist = [\"NVDA\"]\n\n[layouts]\nmm = [\"NVDA OMON\"]\n\n[[portfolio]]\nticker = \"NVDA\"\n\n[[alert]]\nexpr = \"X\"\n";
        assert_eq!(strip_tables(t, "layouts"), "watchlist = [\"NVDA\"]\n\n[[portfolio]]\nticker = \"NVDA\"\n\n[[alert]]\nexpr = \"X\"\n");
        assert_eq!(strip_tables(t, "alert"), "watchlist = [\"NVDA\"]\n\n[layouts]\nmm = [\"NVDA OMON\"]\n\n[[portfolio]]\nticker = \"NVDA\"\n");
        let mut l = BTreeMap::new();
        l.insert("mm".to_string(), vec!["NVDA OMON".to_string(), "WIRP".to_string()]);
        l.insert("my desk".to_string(), vec!["SPY ETF".to_string()]);
        assert_eq!(layouts_text(&l), "[layouts]\nmm = [\"NVDA OMON\", \"WIRP\"]\n\"my desk\" = [\"SPY ETF\"]");
        let r = |e: &str, f: &str, op: &str, level: f64, fired: &str| Rule {
            a: crate::expr::Alert { expr: e.into(), field: f.into(), op: op.into(), level },
            fired: fired.into(),
        };
        let rules = vec![r("NVDA", "PX", ">", 150.0, ""), r("NVDA", "IV30", ">", 0.45, "2026-10-19 09:41")];
        assert_eq!(
            alerts_text(&rules),
            "[[alert]]\nexpr = \"NVDA\"\nop = \">\"\nlevel = 150.0\n\n[[alert]]\nexpr = \"NVDA\"\nfield = \"IV30\"\nop = \">\"\nlevel = 0.45\nfired = \"2026-10-19 09:41\""
        );
        let doc: toml::Table = format!("# desk config\nwatchlist = [\"NVDA\"]\n\n{}\n", alerts_text(&rules)).parse().unwrap();
        assert_eq!(doc["alert"].as_array().unwrap().len(), 2);
        assert_eq!(float_repr(1e-5), "1e-05");
        assert_eq!(float_repr(2.5e20), "2.5e+20");
    }
}

