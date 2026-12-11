//! Editor look: dark charcoal surfaces, hairline borders, compact controls, one
//! configurable accent (green by default).

use framekit_core::profile::EditorTheme;
use framekit_core::Color;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{rgba, App, Hsla};

pub const SANS: &str = "Segoe UI";
pub const MONO: &str = "Cascadia Mono";

#[derive(Clone, Copy)]
pub struct Pal {
    /// True for the Light theme (a few controls need an extra border there).
    pub light: bool,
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
    pub fn new(theme: EditorTheme, accent: Color) -> Self {
        let a = hsla(accent);
        // Readable text on the accent: dark for light accents, white otherwise.
        let lum = 0.2126 * accent.r as f32 + 0.7152 * accent.g as f32 + 0.0722 * accent.b as f32;
        let accent_text = if lum > 150.0 { hex(0x0B0C0E) } else { hex(0xFFFFFF) };
        // The canvas stands in for a game frame, so it stays dark in every theme: overlay
        // text is light and would vanish on a light canvas.
        let (canvas, doc) = (hex(0x0A0B0D), hex(0x15171A));
        match theme {
            EditorTheme::Dark => Pal {
                light: false,
                bg: hex(0x0E0F11),
                panel: hex(0x131417),
                raised: hex(0x1A1C20),
                canvas,
                doc,
                border: hex(0x222429),
                border_strong: hex(0x2E3137),
                hover: hex(0x1D1F23),
                text: hex(0xE4E6EA),
                muted: hex(0x9097A1),
                dim: hex(0x5F6670),
                accent: a,
                accent_soft: hsla(accent.with_alpha(0x2A)),
                accent_text,
                danger: hex(0xF87171),
                warn: hex(0xFBBF24),
                guide: hex(0xFF4FA3),
            },
            EditorTheme::Midnight => Pal {
                light: false,
                bg: hex(0x000000),
                panel: hex(0x050506),
                raised: hex(0x0E0F11),
                canvas: hex(0x000000),
                doc: hex(0x0B0C0E),
                border: hex(0x18191C),
                border_strong: hex(0x26282C),
                hover: hex(0x121316),
                text: hex(0xE8EAED),
                muted: hex(0x8A9099),
                dim: hex(0x555B63),
                accent: a,
                accent_soft: hsla(accent.with_alpha(0x26)),
                accent_text,
                danger: hex(0xF87171),
                warn: hex(0xFBBF24),
                guide: hex(0xFF4FA3),
            },
            EditorTheme::Graphite => Pal {
                light: false,
                bg: hex(0x1E2024),
                panel: hex(0x25282D),
                raised: hex(0x2E3238),
                canvas: hex(0x131417),
                doc: hex(0x1C1E22),
                border: hex(0x353940),
                border_strong: hex(0x434851),
                hover: hex(0x30343A),
                text: hex(0xECEEF1),
                muted: hex(0xA3AAB4),
                dim: hex(0x737A85),
                accent: a,
                accent_soft: hsla(accent.with_alpha(0x30)),
                accent_text,
                danger: hex(0xF87171),
                warn: hex(0xFBBF24),
                guide: hex(0xFF4FA3),
            },
            EditorTheme::Light => {
                // Light accents (the default green) are too pale as text on white, so text
                // and icons drawn in the accent use a darkened shade.
                let deep = darken_for_light(accent);
                Pal {
                    light: true,
                    bg: hex(0xF4F5F7),
                    panel: hex(0xFFFFFF),
                    raised: hex(0xEDEFF2),
                    canvas,
                    doc,
                    border: hex(0xDDE0E5),
                    border_strong: hex(0xC5CAD1),
                    hover: hex(0xE8EBEF),
                    text: hex(0x16181C),
                    muted: hex(0x555C66),
                    dim: hex(0x8A919B),
                    accent: hsla(deep),
                    accent_soft: hsla(accent.with_alpha(0x33)),
                    accent_text: {
                        let l = 0.2126 * deep.r as f32 + 0.7152 * deep.g as f32 + 0.0722 * deep.b as f32;
                        if l > 150.0 {
                            hex(0x0B0C0E)
                        } else {
                            hex(0xFFFFFF)
                        }
                    },
                    danger: hex(0xDC2626),
                    warn: hex(0xB45309),
                    guide: hex(0xDB2777),
                }
            }
        }
    }
}

/// Darkens a color until it reads as text on white (relative luminance at most a quarter).
fn darken_for_light(c: Color) -> Color {
    let mut c = c;
    for _ in 0..12 {
        let l = 0.2126 * c.r as f32 + 0.7152 * c.g as f32 + 0.0722 * c.b as f32;
        if l <= 120.0 {
            break;
        }
        c = Color::rgba((c.r as f32 * 0.85) as u8, (c.g as f32 * 0.85) as u8, (c.b as f32 * 0.85) as u8, c.a);
    }
    c
}

pub fn apply(theme: EditorTheme, accent: Color, cx: &mut App) {
    Theme::change(if theme.is_light() { ThemeMode::Light } else { ThemeMode::Dark }, None, cx);
    let p = Pal::new(theme, accent);
    Theme::update(cx, |t| {
        t.font_family = SANS.into();
        t.font_size = gpui_kit::px(12. * crate::ui::scale());
        t.background = p.bg;
        t.foreground = p.text;
        t.muted_foreground = p.muted;
        t.caret = p.accent;
        t.selection = p.accent.opacity(0.3);
        t.border = p.border;
        t.input = p.border;
        t.ring = p.accent.opacity(0.6);
        t.focus_ring = false;
        t.popover = p.panel;
        t.popover_foreground = p.text;
        t.secondary = p.raised;
        t.secondary_foreground = p.text;
        t.accent = p.hover;
        t.accent_foreground = p.text;
        t.list_hover = p.hover;
    });
}
