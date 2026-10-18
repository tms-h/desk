//! Saved Launchpad layouts in ~/.config/desk/config.toml, next to the watchlist (same format as
//! desk/store.py, so the Python and Rust apps share them):
//!
//!     [layouts]
//!     default = ["NVDA OMON", "NVDA SKEW", "SPY ETF", "WIRP"]
use std::collections::BTreeMap;

fn read() -> Option<toml::Value> {
    std::fs::read_to_string(crate::live::config_path()).ok()?.parse().ok()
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
    }
}
