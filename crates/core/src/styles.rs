//! Overlay styles: one-click color schemes that restyle a whole profile.
//!
//! A style recolors by *role*, so any layout keeps its structure: card backgrounds and borders,
//! bright text, labels, dim text, tracks and grid lines, and the series colors of values and
//! graphs. Series colors are matched in order of first appearance, so a card that shows GPU in
//! green and CPU in blue keeps two distinct colors. Threshold colors (`rules`) are never
//! changed: "red above 80 °C" carries meaning. Images and transparent boxes stay as they are.

use crate::model::{Document, NodeKind, Widget};
use crate::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayStyle {
    FrameKit,
    Neon,
    Minimal,
    Terminal,
    Sunset,
    Ice,
    Paper,
}

/// The colors a style assigns per role.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleColors {
    pub card: Color,
    /// Background of boxes nested inside a card.
    pub inner: Color,
    pub border: Color,
    pub text: Color,
    pub label: Color,
    pub dim: Color,
    pub track: Color,
    pub grid: Color,
    pub series: [Color; 4],
    /// Font family for every text widget (`None` keeps each widget's font).
    pub font: Option<&'static str>,
}

impl OverlayStyle {
    pub const ALL: [OverlayStyle; 7] = [
        OverlayStyle::FrameKit,
        OverlayStyle::Neon,
        OverlayStyle::Minimal,
        OverlayStyle::Terminal,
        OverlayStyle::Sunset,
        OverlayStyle::Ice,
        OverlayStyle::Paper,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OverlayStyle::FrameKit => "FrameKit",
            OverlayStyle::Neon => "Neon",
            OverlayStyle::Minimal => "Minimal",
            OverlayStyle::Terminal => "Terminal",
            OverlayStyle::Sunset => "Sunset",
            OverlayStyle::Ice => "Ice",
            OverlayStyle::Paper => "Paper",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            OverlayStyle::FrameKit => "Charcoal cards, green, blue and violet",
            OverlayStyle::Neon => "Black glass, cyan and magenta",
            OverlayStyle::Minimal => "Light text on a faint card, white and gray",
            OverlayStyle::Terminal => "Monospace, phosphor green on black",
            OverlayStyle::Sunset => "Deep purple, orange and pink",
            OverlayStyle::Ice => "Navy, sky blue and white",
            OverlayStyle::Paper => "Light cards with dark text",
        }
    }

    pub fn colors(self) -> StyleColors {
        let h = Color::hex;
        let white_a = |a| Color::rgba(255, 255, 255, a);
        match self {
            OverlayStyle::FrameKit => StyleColors {
                card: crate::presets::CARD_BG,
                inner: white_a(0x0A),
                border: crate::presets::CARD_BORDER,
                text: crate::presets::TEXT,
                label: crate::presets::LABEL,
                dim: crate::presets::DIM,
                track: crate::presets::TRACK,
                grid: white_a(0x10),
                series: [crate::presets::ACCENT, crate::presets::BLUE, crate::presets::VIOLET, h(0x2DD4BF)],
                font: None,
            },
            OverlayStyle::Neon => StyleColors {
                card: Color::rgba(5, 6, 12, 0xD8),
                inner: Color::rgba(34, 211, 238, 0x0C),
                border: Color::rgba(34, 211, 238, 0x50),
                text: h(0xF0FDFF),
                label: h(0x67E8F9),
                dim: h(0x3F6E7A),
                track: Color::rgba(34, 211, 238, 0x1C),
                grid: Color::rgba(34, 211, 238, 0x14),
                series: [h(0x22D3EE), h(0xF472B6), h(0xA3E635), h(0xFDE047)],
                font: None,
            },
            OverlayStyle::Minimal => StyleColors {
                card: Color::rgba(0, 0, 0, 0x70),
                inner: white_a(0x08),
                border: white_a(0x0C),
                text: h(0xFFFFFF),
                label: h(0xB4B8BF),
                dim: h(0x7A7F87),
                track: white_a(0x20),
                grid: white_a(0x0E),
                series: [h(0xFAFAFA), h(0xD4D4D8), h(0xA1A1AA), h(0xE4E4E7)],
                font: None,
            },
            OverlayStyle::Terminal => StyleColors {
                card: Color::rgba(0, 8, 2, 0xE6),
                inner: Color::rgba(57, 255, 20, 0x08),
                border: Color::rgba(57, 255, 20, 0x40),
                text: h(0xB6FFA8),
                label: h(0x4ADE59),
                dim: h(0x2F6B33),
                track: Color::rgba(57, 255, 20, 0x1A),
                grid: Color::rgba(57, 255, 20, 0x12),
                series: [h(0x39FF14), h(0xA3FF8F), h(0xFFD23F), h(0x5CFFD8)],
                font: Some("Cascadia Mono"),
            },
            OverlayStyle::Sunset => StyleColors {
                card: Color::rgba(28, 12, 38, 0xE0),
                inner: Color::rgba(251, 146, 60, 0x0C),
                border: Color::rgba(244, 114, 182, 0x38),
                text: h(0xFFF1E6),
                label: h(0xF9A8D4),
                dim: h(0x8B5E7E),
                track: Color::rgba(251, 146, 60, 0x1E),
                grid: Color::rgba(244, 114, 182, 0x14),
                series: [h(0xFB923C), h(0xF472B6), h(0xFACC15), h(0xC084FC)],
                font: None,
            },
            OverlayStyle::Ice => StyleColors {
                card: Color::rgba(8, 18, 36, 0xE0),
                inner: Color::rgba(125, 211, 252, 0x0A),
                border: Color::rgba(125, 211, 252, 0x34),
                text: h(0xF0F9FF),
                label: h(0x93C5FD),
                dim: h(0x4B6584),
                track: Color::rgba(125, 211, 252, 0x1C),
                grid: Color::rgba(125, 211, 252, 0x12),
                series: [h(0x7DD3FC), h(0xE0F2FE), h(0x818CF8), h(0x5EEAD4)],
                font: None,
            },
            OverlayStyle::Paper => StyleColors {
                card: Color::rgba(250, 250, 249, 0xEC),
                inner: Color::rgba(0, 0, 0, 0x08),
                border: Color::rgba(0, 0, 0, 0x1C),
                text: h(0x111827),
                label: h(0x4B5563),
                dim: h(0x9CA3AF),
                track: Color::rgba(0, 0, 0, 0x14),
                grid: Color::rgba(0, 0, 0, 0x0E),
                series: [h(0x16A34A), h(0x2563EB), h(0x7C3AED), h(0xDB2777)],
                font: None,
            },
        }
    }
}

/// Gray (low saturation) colors are text roles; colorful ones are series colors.
fn is_gray(c: Color) -> bool {
    let max = c.r.max(c.g).max(c.b) as i32;
    let min = c.r.min(c.g).min(c.b) as i32;
    max - min < 40
}

fn luminance(c: Color) -> f32 {
    0.2126 * c.r as f32 + 0.7152 * c.g as f32 + 0.0722 * c.b as f32
}

enum Role {
    Text,
    Label,
    Dim,
    Series(usize),
}

/// The role a color has in any built-in style (so restyling a restyled profile is stable).
fn known_role(c: Color) -> Option<Role> {
    let c = c.with_alpha(255);
    for st in OverlayStyle::ALL {
        let s = st.colors();
        if c == s.text {
            return Some(Role::Text);
        }
        if c == s.label {
            return Some(Role::Label);
        }
        if c == s.dim {
            return Some(Role::Dim);
        }
        if let Some(i) = s.series.iter().position(|x| *x == c) {
            return Some(Role::Series(i));
        }
    }
    None
}

fn role_color(r: Role, s: &StyleColors) -> Color {
    match r {
        Role::Text => s.text,
        Role::Label => s.label,
        Role::Dim => s.dim,
        Role::Series(i) => s.series[i % s.series.len()],
    }
}

/// Maps a text color to the style's text, label or dim color by how bright it was.
fn text_role(c: Color, s: &StyleColors, series: &mut Series) -> Color {
    if let Some(r) = known_role(c) {
        return role_color(r, s);
    }
    if !is_gray(c) {
        return series.map(c);
    }
    let l = luminance(c);
    if l > 180.0 {
        s.text
    } else if l > 110.0 {
        s.label
    } else {
        s.dim
    }
}

/// Assigns style series colors to the document's colors in order of first appearance.
struct Series<'a> {
    seen: Vec<Color>,
    palette: &'a [Color; 4],
}

impl Series<'_> {
    fn map(&mut self, c: Color) -> Color {
        if let Some(Role::Series(i)) = known_role(c) {
            return self.palette[i % self.palette.len()];
        }
        let key = c.with_alpha(255);
        let i = match self.seen.iter().position(|s| *s == key) {
            Some(i) => i,
            None => {
                self.seen.push(key);
                self.seen.len() - 1
            }
        };
        self.palette[i % self.palette.len()]
    }
}

/// Keeps the original alpha of a translucent color (area fills, faint tracks).
fn keep_alpha(new: Color, old: Color) -> Color {
    if old.a == 255 {
        new
    } else {
        new.with_alpha(((new.a as u32 * old.a as u32) / 255) as u8)
    }
}

/// Recolors every node of `doc` with `style`. Returns whether anything changed.
pub fn apply_style(doc: &mut Document, style: OverlayStyle) -> bool {
    let s = style.colors();
    let mut series = Series {
        seen: Vec::new(),
        palette: &s.series,
    };
    let before = doc.clone();
    // Ancestors of the node being visited, with whether each has a visible background: the
    // outermost visible box is the card, boxes inside a visible box are inner boxes.
    let mut ancestors: Vec<(usize, bool)> = Vec::new();
    for (id, depth) in doc.walk() {
        while ancestors.last().is_some_and(|(d, _)| *d >= depth) {
            ancestors.pop();
        }
        let covered = ancestors.iter().any(|(_, bg)| *bg);
        let Some(n) = doc.node_mut(id) else { continue };
        let mut visible = false;
        if let Some(bg) = n.style.background {
            // A box that was deliberately see-through stays see-through.
            if bg.a > 0 {
                visible = true;
                n.style.background = Some(if covered { s.inner } else { s.card });
            }
        }
        ancestors.push((depth, visible));
        if n.style.border.is_some() {
            n.style.border = Some(s.border);
        }
        let NodeKind::Widget(w) = &mut n.kind else { continue };
        match w {
            Widget::Value { text, unit_color, .. } => {
                text.color = text_role(text.color, &s, &mut series);
                if let Some(u) = unit_color {
                    *u = match known_role(*u) {
                        Some(r) => role_color(r, &s),
                        None if is_gray(*u) => s.label,
                        None => series.map(*u),
                    };
                }
                if let Some(f) = s.font {
                    text.family = f.into();
                }
            }
            Widget::Text { text, .. } => {
                text.color = text_role(text.color, &s, &mut series);
                if let Some(f) = s.font {
                    text.family = f.into();
                }
            }
            Widget::Graph { color, fill, grid_color, .. } => {
                let old = *color;
                *color = series.map(old);
                if let Some(f) = fill {
                    *f = keep_alpha(*color, *f);
                }
                *grid_color = s.grid;
            }
            Widget::BarChart { color, track, .. } => {
                *color = series.map(*color);
                if let Some(t) = track {
                    *t = s.track;
                }
            }
            Widget::Progress { color, track, .. } | Widget::Gauge { color, track, .. } => {
                *color = series.map(*color);
                *track = s.track;
            }
            Widget::Divider { color, .. } => *color = s.border.with_alpha(s.border.a.max(0x20)),
            Widget::Icon { color, .. } => *color = text_role(*color, &s, &mut series),
            Widget::Rect | Widget::Image { .. } => {}
        }
    }
    *doc != before
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ColorRule;
    use crate::presets::LayoutPreset;

    fn colors(doc: &Document) -> Vec<Color> {
        let mut out = Vec::new();
        for (id, _) in doc.walk() {
            let n = doc.node(id).unwrap();
            out.extend(n.style.background);
            if let NodeKind::Widget(w) = &n.kind {
                if let Some(c) = w.clone().primary_color_mut() {
                    out.push(*c);
                }
            }
        }
        out
    }

    #[test]
    fn every_style_restyles_every_preset_and_is_idempotent() {
        for preset in LayoutPreset::ALL {
            for style in OverlayStyle::ALL {
                let mut doc = preset.build(1920.0, 1080.0);
                let structure: Vec<_> = doc.walk();
                apply_style(&mut doc, style);
                assert_eq!(doc.walk(), structure, "a style never changes the layout");
                let once = doc.clone();
                apply_style(&mut doc, style);
                assert_eq!(doc, once, "{} on {} is stable", style.label(), preset.label());
                // Through every other style and back lands on the same colors.
                // (Terminal also switches the font, which other styles leave alone.)
                for other in OverlayStyle::ALL.into_iter().filter(|o| o.colors().font.is_none() || *o == style) {
                    let mut d = once.clone();
                    apply_style(&mut d, other);
                    apply_style(&mut d, style);
                    assert_eq!(d, once, "{} -> {} -> {} on {}", style.label(), other.label(), style.label(), preset.label());
                }
            }
        }
    }

    #[test]
    fn role_colors_are_unique_across_styles() {
        let mut seen: Vec<(Color, String)> = Vec::new();
        for st in OverlayStyle::ALL {
            let s = st.colors();
            let mut roles = vec![(s.text, "text".to_string()), (s.label, "label".into()), (s.dim, "dim".into())];
            roles.extend(s.series.iter().enumerate().map(|(i, c)| (*c, format!("series{i}"))));
            for (c, r) in roles {
                if let Some((_, other)) = seen.iter().find(|(x, _)| *x == c) {
                    assert_eq!(*other, r, "{:?} is {} in one style and {} in {}", c, other, r, st.label());
                }
                seen.push((c, r));
            }
        }
    }

    #[test]
    fn paper_turns_cards_light_and_text_dark() {
        let mut doc = LayoutPreset::ALL[0].build(1920.0, 1080.0);
        assert!(apply_style(&mut doc, OverlayStyle::Paper));
        let s = OverlayStyle::Paper.colors();
        let cs = colors(&doc);
        assert!(cs.contains(&s.card));
        assert!(
            cs.iter().all(|c| luminance(*c) < 200.0 || *c == s.card || c.a < 0x40),
            "no light text left on light cards"
        );
    }

    #[test]
    fn keeps_threshold_colors_transparent_boxes_and_series_distinct() {
        let mut doc = LayoutPreset::ALL[0].build(1920.0, 1080.0);
        let hot = Color::hex(0xF87171);
        let mut target = None;
        let mut clear = None;
        for (id, _) in doc.walk() {
            let n = doc.node_mut(id).unwrap();
            if let NodeKind::Widget(Widget::Value { rules, .. }) = &mut n.kind {
                if target.is_none() {
                    rules.push(ColorRule {
                        op: crate::model::CompareOp::Gt,
                        value: 80.0,
                        expr: None,
                        color: hot,
                    });
                    target = Some(id);
                }
            } else if clear.is_none() && matches!(n.kind, NodeKind::Container(_)) && n.style.background.is_none() {
                clear = Some(id);
            }
        }
        apply_style(&mut doc, OverlayStyle::Neon);
        let n = doc.node(target.expect("preset has a value widget")).unwrap();
        let NodeKind::Widget(Widget::Value { rules, .. }) = &n.kind else {
            unreachable!()
        };
        assert_eq!(rules.last().unwrap().color, hot);
        if let Some(c) = clear {
            assert_eq!(doc.node(c).unwrap().style.background, None);
        }
        let mut s = Series {
            seen: Vec::new(),
            palette: &OverlayStyle::Neon.colors().series,
        };
        assert_ne!(s.map(crate::presets::ACCENT), s.map(crate::presets::BLUE));
        assert_eq!(s.map(crate::presets::ACCENT), s.map(crate::presets::ACCENT.with_alpha(0x40)));
    }
}

#[cfg(test)]
mod card_tests {
    use super::*;
    use crate::presets::LayoutPreset;

    /// A box with a visible background and no ancestor that has one is a "card".
    fn cards(doc: &Document) -> Vec<crate::model::NodeId> {
        let mut stack: Vec<(usize, bool)> = Vec::new(); // (depth, has visible background)
        let mut out = Vec::new();
        for (id, depth) in doc.walk() {
            while stack.last().is_some_and(|(d, _)| *d >= depth) {
                stack.pop();
            }
            let covered = stack.iter().any(|(_, bg)| *bg);
            let bg = doc.node(id).unwrap().style.background.is_some_and(|c| c.a > 0);
            if bg && !covered {
                out.push(id);
            }
            stack.push((depth, bg));
        }
        out
    }

    #[test]
    fn outermost_boxes_with_a_background_get_the_card_color() {
        for preset in LayoutPreset::ALL {
            for style in OverlayStyle::ALL {
                let mut doc = preset.build(1920.0, 1080.0);
                let before = cards(&doc);
                apply_style(&mut doc, style);
                for id in before {
                    assert_eq!(
                        doc.node(id).unwrap().style.background,
                        Some(style.colors().card),
                        "{} on {}: node {id} lost its card color",
                        style.label(),
                        preset.label()
                    );
                }
            }
        }
    }

    #[test]
    fn every_visible_background_ends_up_as_card_or_inner() {
        for preset in LayoutPreset::ALL {
            for style in OverlayStyle::ALL {
                let mut doc = preset.build(1920.0, 1080.0);
                apply_style(&mut doc, style);
                let s = style.colors();
                for (id, _) in doc.walk() {
                    if let Some(bg) = doc.node(id).unwrap().style.background {
                        assert!(
                            bg == s.card || bg == s.inner || bg.a == 0,
                            "{} on {}: unexpected background {bg:?}",
                            style.label(),
                            preset.label()
                        );
                    }
                }
            }
        }
    }
}
