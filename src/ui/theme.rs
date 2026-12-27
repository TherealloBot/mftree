//! Zed's One Dark colours, and the icons we use.
use gpui::{Rgba, rgb};

pub const FONT: &str = "Segoe UI";
pub const ICONS: &str = "Segoe Fluent Icons";
pub const DRIVE: &str = "\u{eda2}";
pub const FOLDER: &str = "\u{e8b7}";
pub const SEARCH: &str = "\u{e721}";
pub const CLEAR: &str = "\u{e711}";
pub const SHIELD: &str = "\u{ea18}";
pub const ARROW_DOWN: &str = "\u{e70d}";
pub const ARROW_UP: &str = "\u{e70e}";
pub const ARROW_RIGHT: &str = "\u{e76c}";

pub const TITLE_BAR: u32 = 0x3b414d;
pub const PANEL: u32 = 0x2f343e;
pub const EDITOR: u32 = 0x282c33;
pub const BORDER: u32 = 0x464b57;
pub const BORDER_SOFT: u32 = 0x363c46;
pub const HOVER: u32 = 0x363c46;
pub const SELECTED: u32 = 0x37475c;
pub const SCROLLBAR: u32 = 0x5b6270;
pub const TEXT: u32 = 0xdce0e5;
pub const MUTED: u32 = 0xa9afbc;
pub const FAINT: u32 = 0x878a98;
pub const ACCENT: u32 = 0x74ade8;
pub const YELLOW: u32 = 0xdec184;
pub const WHITE: u32 = 0xffffff;
pub const BLACK: u32 = 0x000000;
pub const GREEN: u32 = 0xa1c181;
pub const RED: u32 = 0xd07277;

/// By extension rank; the rest are grey.
const TYPES: [u32; 12] =
    [0x74ade8, 0xa1c181, 0xdec184, 0xb477cf, 0xd07277, 0x6eb4bf, 0xbf956a, 0x7f8fe0, 0x5fa88a, 0xd48fb8, 0x9aa856, 0x5a8fb8];

pub fn type_color(rank: Option<u32>) -> Rgba {
    rgb(rank.and_then(|r| TYPES.get(r as usize)).copied().unwrap_or(0x5d636f))
}

/// Blends `c` toward `to`; `t` is 0 to 1.
pub fn mix(c: Rgba, to: u32, t: f32) -> Rgba {
    let to = rgb(to);
    let f = |a: f32, b: f32| a + (b - a) * t;
    Rgba { r: f(c.r, to.r), g: f(c.g, to.g), b: f(c.b, to.b), a: 1.0 }
}
