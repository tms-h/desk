//! ALRT: alert rules (desk/app.py alert_* and check_alerts). Rules are saved in config.toml (not in
//! demo); every quote batch, demo tick and IV30 reading re-checks them, and a crossing fires
//! notify-send once (DESK_NOTIFY_LOG writes the notification to a file instead, for tests).
//! The screen itself is drawn by ui_alrt.rs.
use crate::app::{App, Focus};
use crate::expr::{self as E, AlrtCmd};
use crate::live::Req;
use crate::model::*;
use crate::store::Rule;
use chrono::{Local, NaiveDate, NaiveDateTime};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::{Duration, Instant};

/// The ALRT screen, when up (it sits over whatever screen it was opened from).
pub struct AlrtView {
    pub sel: usize,
}

/// Python's f"{v:,.4g}": 4 significant digits, comma groups, exponent outside 1e-4..1e4.
pub fn fmt_g4(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return if v == 0.0 { "0".into() } else { format!("{v}") };
    }
    let e = format!("{v:.3e}");
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let trim = |s: String| if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if !(-4..4).contains(&exp) {
        return format!("{}e{}{:02}", trim(mant.to_string()), if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let s = trim(format!("{:.*}", (3 - exp).max(0) as usize, v));
    let (neg, s) = s.strip_prefix('-').map_or((false, s.as_str()), |r| (true, r));
    let (int, frac) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
    let mut g = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            g.push(',');
        }
        g.push(c);
    }
    format!("{}{g}{}", if neg { "-" } else { "" }, frac.map(|f| format!(".{f}")).unwrap_or_default())
}

impl App {
    /// Run an ALRT command; returns the message to flash.
    pub fn alert_command(&mut self, raw: &str) -> String {
        let msg = match E::parse_alrt_command(raw) {
            AlrtCmd::Error(e) => return e,
            AlrtCmd::List => String::new(),
            AlrtCmd::Add(a) => {
                if a.field == "PX" && self.alert_security(&a.expr).is_none() {
                    return format!("unknown symbol in {}", a.expr);
                }
                if a.field == "IV30" && self.find(&a.expr).is_none() && !self.looks_like_symbol(&a.expr) {
                    return format!("unknown symbol {}", a.expr);
                }
                let text = E::alert_text(&a);
                if self.alerts.iter().any(|r| E::alert_text(&r.a) == text) {
                    format!("already set: {text}")
                } else {
                    self.alerts.push(Rule { a, fired: String::new() });
                    self.save_alerts();
                    self.check_alerts();
                    format!("alert set: {text}  ·  fires once per crossing")
                }
            }
            AlrtCmd::Del(n) => {
                if !(1..=self.alerts.len()).contains(&n) {
                    return format!("no alert {n}  ·  {} set", self.alerts.len());
                }
                let r = self.alerts.remove(n - 1);
                self.armed.remove(&E::alert_text(&r.a));
                self.save_alerts();
                format!("deleted: {}", E::alert_text(&r.a))
            }
            AlrtCmd::Clear => {
                let n = self.alerts.len();
                self.alerts.clear();
                self.armed.clear();
                self.save_alerts();
                format!("deleted {n} alerts")
            }
        };
        self.open_alerts();
        msg
    }

    fn save_alerts(&mut self) {
        if self.demo {
            return; // demo keeps rules in memory, like LP layouts
        }
        if let Err(e) = crate::store::save_alerts(&self.alerts) {
            self.flash_msg(format!("could not save alerts: {e}"));
        }
    }

    pub fn open_alerts(&mut self) {
        if self.alrt.is_none() {
            self.alrt = Some(AlrtView { sel: 0 });
        }
        self.cmd.clear();
        self.completions.clear();
        self.focus_list();
        self.alrt_clamp();
        self.alrt_want();
    }

    fn alrt_clamp(&mut self) {
        let n = self.alerts.len();
        if let Some(v) = self.alrt.as_mut() {
            v.sel = v.sel.min(n.saturating_sub(1));
        }
    }

    /// The selected rule's chart data: ask for the 6M bars, or read the recorded IV30 history.
    pub fn alrt_want(&mut self) {
        let Some(sel) = self.alrt.as_ref().map(|v| v.sel) else { return };
        let Some(r) = self.alerts.get(sel).cloned() else { return };
        if r.a.field == "IV30" {
            if !self.demo && !self.alert_ivh.contains_key(&r.a.expr) {
                let y = self.find(&r.a.expr).map(|i| self.all[i].yahoo.clone()).filter(|y| !y.is_empty()).unwrap_or(r.a.expr.clone());
                let h = crate::fund::iv_history(&y);
                self.alert_ivh.insert(r.a.expr.clone(), h);
            }
            return;
        }
        if !self.demo
            && let Some(i) = self.alert_security(&r.a.expr)
        {
            self.want_history(i, Tf::M6);
        }
    }

    /// The security (or expression) whose last price a PX rule watches.
    pub fn alert_security(&mut self, expr: &str) -> Option<usize> {
        if E::is_expression(expr) {
            return self.ensure_expression(expr).ok();
        }
        self.find(expr).or_else(|| self.looks_like_symbol(expr).then(|| self.ensure_security(expr)))
    }

    fn alert_value(&mut self, i: usize) -> Option<f64> {
        let a = self.alerts[i].a.clone();
        if a.field == "IV30" {
            return self.iv30_value(&a.expr);
        }
        let s = self.alert_security(&a.expr)?;
        let s = &self.all[s];
        (s.has_quote || self.demo).then_some(s.last)
    }

    /// (current value, armed) as of the last check.
    pub fn alert_state(&self, r: &Rule) -> (Option<f64>, Option<bool>) {
        let k = E::alert_text(&r.a);
        (self.alert_val.get(&k).copied().flatten(), self.armed.get(&k).copied().flatten())
    }

    /// What the ALRT screen charts under the selected rule: 6M of the price or expression, or the
    /// recorded IV30 history. Pure (alrt_want asks for the data).
    pub fn alert_history(&self, r: &Rule) -> (Vec<f64>, Vec<NaiveDateTime>, Tf) {
        if r.a.field == "IV30" {
            if self.demo {
                let mut rnd = crate::demo::Rng::new(r.a.expr.bytes().fold(0x1f30u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64)));
                let now = Local::now().naive_local();
                let days = (0..60).map(|i| now - chrono::Duration::days(60 - i)).collect();
                let v = (0..60).map(|i| 0.4 + 0.04 * (i as f64 / 7.0).sin() + rnd.gauss(0.0, 0.005)).collect();
                return (v, days, Tf::M6);
            }
            let rows = self.alert_ivh.get(&r.a.expr).cloned().unwrap_or_default();
            let at = |d: NaiveDate| d.and_hms_opt(0, 0, 0).unwrap();
            return (rows.iter().map(|x| x.1).collect(), rows.iter().map(|x| at(x.0)).collect(), Tf::Y1);
        }
        let i = if E::is_expression(&r.a.expr) {
            self.all.iter().position(|s| s.kind == Kind::Expr && s.ticker == r.a.expr)
        } else {
            self.find(&r.a.expr)
        };
        let Some(i) = i else { return (vec![], vec![], Tf::M6) };
        let s = &self.all[i];
        let p = s.series[Tf::M6.idx()].clone();
        let t = if s.times[Tf::M6.idx()].len() == p.len() {
            s.times[Tf::M6.idx()].clone()
        } else {
            crate::demo::axis_times(Tf::M6, p.len(), self.now)
        };
        (p, t, Tf::M6)
    }

    fn iv30_value(&mut self, sym: &str) -> Option<f64> {
        if self.demo {
            let base = {
                let mut r = crate::demo::Rng::new(sym.bytes().fold(0x1f31u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64)));
                0.40 + (r.uniform() - 0.5) * 0.1
            };
            let v = self.iv30.get(sym).and_then(|x| x.1).unwrap_or(base);
            let v = (v + self.rng.gauss(0.0, 0.002)).max(0.05);
            self.iv30.insert(sym.to_string(), (Instant::now(), Some(v)));
            return Some(v);
        }
        let got = self.iv30.get(sym).copied();
        if got.is_none_or(|g| g.0.elapsed() > Duration::from_secs(300)) && !self.iv30_inflight.contains(sym) {
            let y = self.find(sym).map(|i| self.all[i].yahoo.clone()).filter(|y| !y.is_empty()).unwrap_or(sym.to_string());
            if let Some(l) = &self.live {
                self.iv30_inflight.insert(sym.to_string());
                let _ = l.tx.send(Req::Iv30(sym.to_string(), if y == "^GSPC" { "^SPX".into() } else { y }));
            }
        }
        got.and_then(|g| g.1)
    }

    pub fn on_iv30(&mut self, sym: String, v: Option<f64>) {
        self.iv30_inflight.remove(&sym);
        let old = self.iv30.get(&sym).and_then(|x| x.1);
        self.iv30.insert(sym, (Instant::now(), v.or(old)));
        self.check_alerts();
    }

    /// One check of every rule against the latest values: notify once per crossing.
    pub fn check_alerts(&mut self) {
        for i in 0..self.alerts.len() {
            let a = self.alerts[i].a.clone();
            let k = E::alert_text(&a);
            let v = self.alert_value(i);
            self.alert_val.insert(k.clone(), v);
            let (fire, armed) = E::step(self.armed.get(&k).copied().flatten(), v, &a.op, a.level);
            self.armed.insert(k, armed);
            if fire && let Some(v) = v {
                self.fire_alert(i, v);
            }
        }
    }

    fn fire_alert(&mut self, i: usize, v: f64) {
        let a = self.alerts[i].a.clone();
        let text = E::alert_text(&a);
        let now = if a.field == "IV30" { v * 100.0 } else { v };
        let t = Local::now();
        let body = format!("now {}  ·  {}", fmt_g4(now), t.format("%H:%M"));
        let title = format!("desk · {text}");
        match std::env::var_os("DESK_NOTIFY_LOG") {
            Some(log) => {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
                    let _ = writeln!(f, "{title}\t{body}");
                }
            }
            None => {
                let _ = std::process::Command::new("notify-send")
                    .args(["-a", "desk", "-u", "critical", &title, &body])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
            }
        }
        self.alerts[i].fired = t.format("%Y-%m-%d %H:%M").to_string();
        self.save_alerts();
        self.flash_msg(format!("ALERT {text}  ·  {body}"));
    }

    /// Keys on the ALRT screen; false lets the global handler have it (help, palette).
    pub fn alrt_key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let n = self.alerts.len();
        let Some(v) = self.alrt.as_mut() else { return false };
        match k.code {
            KeyCode::Esc => {
                self.alrt = None;
                self.focus_list();
            }
            KeyCode::Down | KeyCode::Char('j') if !ctrl => {
                v.sel = (v.sel + 1).min(n.saturating_sub(1));
                self.alrt_want();
            }
            KeyCode::Up | KeyCode::Char('k') if !ctrl => {
                v.sel = v.sel.saturating_sub(1);
                self.alrt_want();
            }
            KeyCode::Delete | KeyCode::Backspace if n > 0 => {
                let sel = v.sel;
                let m = self.alert_command(&format!("ALRT DEL {}", sel + 1));
                self.flash_msg(m);
            }
            KeyCode::Char('/') => self.focus = Focus::Cmd,
            KeyCode::Char('?') => return false,
            KeyCode::Char(c) if c.is_alphabetic() && !ctrl => {
                self.focus = Focus::Cmd;
                self.cmd = c.to_uppercase().collect();
                self.update_completions();
            }
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::fmt_g4;

    #[test]
    fn fires_once_per_crossing_and_logs() {
        let log = std::env::temp_dir().join(format!("desk-alrt-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        unsafe { std::env::set_var("DESK_NOTIFY_LOG", &log) };
        let mut app = crate::app::App::new_demo(120, 35);
        app.alerts.clear();
        let i = app.find("NVDA").unwrap();
        app.all[i].last = 100.0;
        assert!(app.alert_command("ALRT NVDA > 110").starts_with("alert set"));
        assert!(app.alrt.is_some());
        assert_eq!(app.alert_state(&app.alerts[0].clone()).1, Some(true)); // below the level: armed
        app.all[i].last = 111.0;
        app.check_alerts();
        app.all[i].last = 112.0;
        app.check_alerts(); // still past: no second notification
        app.all[i].last = 105.0;
        app.check_alerts(); // re-arms
        app.all[i].last = 115.0;
        app.check_alerts();
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(text.starts_with("desk · NVDA > 110\tnow 111  ·  "), "{text}");
        assert!(!app.alerts[0].fired.is_empty());
        assert_eq!(app.alert_command("ALRT NVDA > 110"), "already set: NVDA > 110");
        assert_eq!(app.alert_command("ALRT DEL 3"), "no alert 3  ·  1 set");
        assert_eq!(app.alert_command("ALRT DEL 1"), "deleted: NVDA > 110");
        assert!(app.alert_command("ALRT ZZZZ9 > 1").starts_with("unknown symbol"));
        let _ = std::fs::remove_file(&log);
    }

    #[test]
    fn g4_like_python() {
        for (v, want) in [(183.24, "183.2"), (1234.5, "1,234"), (12345.0, "1.234e+04"), (0.4512, "0.4512"), (45.0, "45"), (-2.5, "-2.5"), (0.00012345, "0.0001234")] {
            assert_eq!(fmt_g4(v), want, "{v}");
        }
    }
}
