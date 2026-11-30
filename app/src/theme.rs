//! Editor look: dark charcoal surfaces, hairline borders, compact controls, one
//! configurable accent (green by default).

use framekit_core::Color;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{rgba, App, Hsla};

pub const SANS: &str = "Segoe UI";
pub const MONO: &str = "Cascadia Mono";

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub canvas: Hsla,
    pub doc: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub hover: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub dim: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_text: Hsla,
    pub danger: Hsla,
    pub warn: Hsla,
    pub guide: Hsla,
}

pub fn hsla(c: Color) -> Hsla {
    rgba(((c.r as u32) << 24) | ((c.g as u32) << 16) | ((c.b as u32) << 8) | c.a as u32).into()
}

fn hex(v: u32) -> Hsla {
    rgba((v << 8) | 0xFF).into()
}

impl Pal {
    pub fn new(accent: Color) -> Self {
        let a = hsla(accent);
        // Readable text on the accent: dark for light accents, white otherwise.
        let lum = 0.2126 * accent.r as f32 + 0.7152 * accent.g as f32 + 0.0722 * accent.b as f32;
        Pal {
            bg: hex(0x0E0F11),
            panel: hex(0x131417),
            raised: hex(0x1A1C20),
            canvas: hex(0x0A0B0D),
            doc: hex(0x15171A),
            border: hex(0x222429),
            border_strong: hex(0x2E3137),
            hover: hex(0x1D1F23),
            text: hex(0xE4E6EA),
            muted: hex(0x9097A1),
            dim: hex(0x5F6670),
            accent: a,
            accent_soft: hsla(accent.with_alpha(0x2A)),
            accent_text: if lum > 150.0 { hex(0x0B0C0E) } else { hex(0xFFFFFF) },
            danger: hex(0xF87171),
            warn: hex(0xFBBF24),
            guide: hex(0xFF4FA3),
        }
    }
}

pub fn apply(accent: Color, cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let p = Pal::new(accent);
    Theme::update(cx, |t| {
        t.font_family = SANS.into();
        t.font_size = gpui_kit::px(12.);
        t.background = p.bg;
        t.foreground = p.text;
        t.muted_foreground = p.muted;
        t.caret = p.accent;
        t.selection = p.accent.opacity(0.3);
        t.border = p.border;
        t.input = p.border;
        t.ring = p.accent.opacity(0.6);
        t.focus_ring = false;
    });
}
