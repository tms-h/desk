//! One palette for the whole app: near-black, one amber accent, green/red only for moves.
use ratatui::style::{Color, Modifier, Style};

pub const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const BG: Color = rgb(0x0b0d11);
pub const PANEL: Color = rgb(0x0f1217);
pub const RAISED: Color = rgb(0x151922);
pub const BORDER: Color = rgb(0x222833);
pub const GRID: Color = rgb(0x2a313d);
pub const TEXT: Color = rgb(0xd7dce4);
/// Text tiers clear the 3:1 floor on every surface (BG, PANEL, RAISED, SELECT_BG, ITM_BG and the
/// OMON spread wash) and aim for 4.5:1: TEXT 11.7–14, MUTED 6.2–7.5, DIM 4.4–5.3 (3.2 on the widest wash).
pub const MUTED: Color = rgb(0x98a1b1);
pub const DIM: Color = rgb(0x7d8697);
/// Non-text line marks (the previous-close dash): stays quieter than any text tier.
pub const RULE: Color = rgb(0x5a6372);
pub const ACCENT: Color = rgb(0xf2a541);
pub const ACCENT_BG: Color = rgb(0x2a2113);
pub const UP: Color = rgb(0x3ecf8e);
pub const DOWN: Color = rgb(0xf0616d);
pub const UP_FILL: Color = rgb(0x123a2a);
pub const DOWN_FILL: Color = rgb(0x3d1a1f);
pub const VOL: Color = rgb(0x323a47);
pub const SELECT_BG: Color = rgb(0x1b2130);
pub const CALL: Color = rgb(0x5fb3f9);
pub const PUT: Color = rgb(0xc792ea);
pub const ITM_BG: Color = rgb(0x131821);

pub fn lerp(a: Color, b: Color, t: f64) -> Color {
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round().clamp(0.0, 255.0) as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        _ => a,
    }
}

/// A hue faded for secondary text (far strikes, the ECO "now" rule): 70% of the hue over PANEL,
/// which keeps ACCENT, CALL and PUT at 4.4:1 or better on PANEL. Never fade text further than this.
pub fn soft(c: Color) -> Color {
    lerp(c, PANEL, 0.3)
}

/// Accent at 70% over the background: focused panel borders.
pub fn accent_border() -> Color {
    lerp(BG, ACCENT, 0.7)
}

pub fn fg(c: Color) -> Style {
    Style::new().fg(c)
}
pub fn fgb(c: Color) -> Style {
    Style::new().fg(c).add_modifier(Modifier::BOLD)
}
pub fn bg(c: Color) -> Style {
    Style::new().bg(c)
}
pub fn fg_bg(f: Color, b: Color) -> Style {
    Style::new().fg(f).bg(b)
}
pub fn mv(x: f64) -> Style {
    fg(if x >= 0.0 { UP } else { DOWN })
}
pub fn mvb(x: f64) -> Style {
    fgb(if x >= 0.0 { UP } else { DOWN })
}
/// Add a background to a style only when Some.
pub fn on(st: Style, b: Option<Color>) -> Style {
    match b {
        Some(c) => st.bg(c),
        None => st,
    }
}
