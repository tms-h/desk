//! Expression securities (GP NVDA/AMD, GP SPY-IVV, GP 2*XLK-QQQ): built from their legs, which quote
//! and chart like any symbol. Quote and history are recomputed whenever a leg's data lands.
use crate::app::App;
use crate::expr::{self, Node};
use crate::model::*;
use chrono::NaiveDateTime;

const NO_COMMON: &str = "no common bars (legs trade at different times)";

impl App {
    /// The index of the expression's security, creating it (and any unknown legs, live) on first use.
    pub fn ensure_expression(&mut self, text: &str) -> Result<usize, String> {
        let node = expr::parse(text)?;
        let canon = expr::to_text(&node);
        if let Some(i) = self.all.iter().position(|s| s.kind == Kind::Expr && s.ticker == canon) {
            return Ok(i);
        }
        let mut legs = vec![];
        for sym in expr::symbols(&node) {
            let i = match self.find(&sym) {
                Some(i) if self.all[i].kind != Kind::Expr => i,
                _ if self.looks_like_symbol(&sym) => self.ensure_security(&sym),
                _ if self.demo => return Err(format!("demo: no data for {sym}")),
                _ => return Err(format!("unknown symbol {sym}")),
            };
            legs.push((sym, i));
        }
        let kind = match &node {
            Node::Bin('/', ..) => "ratio",
            Node::Bin('-', ..) => "spread",
            Node::Bin('+', ..) => "sum",
            Node::Bin('*', ..) => "product",
            _ => "expression",
        };
        let mut s = Security::new(&canon, kind, Kind::Expr);
        s.sector = format!("legs {}", legs.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>().join(" "));
        s.has_quote = false;
        s.ex = Some(Box::new(ExprSec { node, legs, prev: 0.0, z: (None, None, None) }));
        self.all.push(s);
        let i = self.all.len() - 1;
        self.expr_quote(i);
        if self.demo {
            self.expr_demo_series(i);
        }
        Ok(i)
    }

    fn exprs(&self) -> Vec<usize> {
        (0..self.all.len()).filter(|&i| self.all[i].ex.is_some()).collect()
    }

    /// Last, previous close and change from the legs' quotes.
    pub fn expr_quote(&mut self, i: usize) {
        let Some(ex) = self.all[i].ex.as_ref() else { return };
        let vals = |f: &dyn Fn(&Security) -> f64| {
            let m: std::collections::HashMap<String, Option<f64>> =
                ex.legs.iter().map(|(sym, li)| (sym.clone(), Some(f(&self.all[*li])))).collect();
            expr::evaluate_map(&ex.node, &m)
        };
        let (last, prev) = (vals(&|s| s.last), vals(&|s| s.prev_close()));
        let quoted = self.demo || ex.legs.iter().all(|(_, li)| self.all[*li].has_quote);
        let Some(last) = last else { return };
        let prev = prev.unwrap_or(last);
        let s = &mut self.all[i];
        s.last = last;
        s.chg_pct = if prev != 0.0 { (last - prev) / prev.abs() * 100.0 } else { 0.0 }; // sign follows the move
        s.has_quote = quoted;
        s.fmt = PxFmt(if last.abs() < 10.0 { 4 } else { 2 });
        if let Some(e) = s.ex.as_mut() {
            e.prev = prev;
        }
    }

    /// Demo legs share a bar grid: combine them bar by bar.
    fn expr_demo_series(&mut self, i: usize) {
        let Some(ex) = self.all[i].ex.clone() else { return };
        for tf in Tf::ALL {
            let n = ex.legs.iter().map(|(_, li)| self.all[*li].series[tf.idx()].len()).min().unwrap_or(0);
            let vals: Vec<f64> = (0..n)
                .filter_map(|k| expr::evaluate(&ex.node, &|s| ex.legs.iter().find(|(l, _)| l == s).map(|(_, li)| self.all[*li].series[tf.idx()][k])))
                .collect();
            let s = &mut self.all[i];
            s.volumes[tf.idx()] = vec![0.0; vals.len()];
            s.series[tf.idx()] = vals;
        }
        let y: Vec<Option<f64>> = self.all[i].series[Tf::Y1.idx()].iter().map(|v| Some(*v)).collect();
        if let Some(e) = self.all[i].ex.as_mut() {
            e.z = expr::zscore(&y, 252);
        }
    }

    /// After demo ticks: legs moved, so the expressions move with them.
    pub fn expr_demo_tick(&mut self) {
        for i in self.exprs() {
            self.expr_quote(i);
            self.expr_demo_series(i);
        }
    }

    /// After a live quotes refresh.
    pub fn expr_quotes(&mut self) {
        for i in self.exprs() {
            self.expr_quote(i);
        }
    }

    /// Live: ask for each leg's bars at this range and a year of dailies (z-score, 52w range), then
    /// combine whatever is already cached.
    pub fn expr_want_history(&mut self, i: usize, tf: Tf) {
        let Some(ex) = self.all[i].ex.clone() else { return };
        for (_, li) in &ex.legs {
            self.want_history(*li, tf);
            self.want_history(*li, Tf::Y1);
        }
        self.expr_history(i, tf);
        if tf != Tf::Y1 {
            self.expr_history(i, Tf::Y1);
        }
    }

    /// A leg's history landed: recombine every expression that uses it.
    pub fn expr_on_history(&mut self, yahoo: &str, tf: Tf) {
        for i in self.exprs() {
            let uses = self.all[i].ex.as_ref().is_some_and(|e| e.legs.iter().any(|(_, li)| self.all[*li].yahoo == yahoo));
            if uses {
                self.expr_history(i, tf);
            }
        }
    }

    /// Legs matched on timestamp and combined bar by bar.
    fn expr_history(&mut self, i: usize, tf: Tf) {
        let Some(ex) = self.all[i].ex.clone() else { return };
        let k = tf.idx();
        let mut series: Vec<(String, Vec<(NaiveDateTime, Option<f64>)>)> = vec![];
        for (sym, li) in &ex.legs {
            let leg = &self.all[*li];
            if leg.series[k].len() < 2 || leg.times[k].len() != leg.series[k].len() {
                return; // still loading
            }
            series.push((sym.clone(), leg.times[k].iter().copied().zip(leg.series[k].iter().map(|v| Some(*v))).collect()));
        }
        let (keys, aligned) = expr::align(&series);
        let vals = expr::evaluate_series(&ex.node, &aligned, keys.len());
        let (times, prices): (Vec<NaiveDateTime>, Vec<f64>) = keys.into_iter().zip(vals).filter_map(|(t, v)| v.map(|v| (t, v))).unzip();
        let note_key = (self.all[i].ticker.clone(), tf);
        if let Some(l) = self.live.as_mut() {
            if prices.len() < 2 {
                l.hist_note.insert(note_key, NO_COMMON.into());
            } else {
                l.hist_note.remove(&note_key);
            }
        }
        let s = &mut self.all[i];
        if tf == Tf::Y1 && prices.len() >= 2 {
            let opt: Vec<Option<f64>> = prices.iter().map(|v| Some(*v)).collect();
            if let Some(e) = s.ex.as_mut() {
                e.z = expr::zscore(&opt, 252);
            }
            s.lo52 = Some(min(&prices));
            s.hi52 = Some(max(&prices));
        }
        s.volumes[k] = vec![0.0; prices.len()];
        s.series[k] = prices;
        s.times[k] = times;
        if i == self.sel {
            self.notes();
        }
    }
}
