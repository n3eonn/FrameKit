//! Small, consistent controls used across the editor.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::editor::Editor;
use crate::theme::{Pal, MONO};

pub fn icon(path: &str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(SharedString::from(format!("icons/{path}.svg")))
        .size(sp(size))
        .flex_none()
        .text_color(color)
}

/// Square icon button with tooltip.
pub fn icon_btn(
    id: impl Into<ElementId>,
    name: &str,
    p: Pal,
    active: bool,
    tip: &'static str,
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(sp(26.))
        .rounded(sp(4.))
        .cursor_pointer()
        .when(active, |d| d.bg(p.accent_soft))
        .hover(|s| s.bg(p.hover))
        .child(icon(name, 15., if active { p.accent } else { p.muted }))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| f(this, window, cx)))
}

/// Text button. `primary` uses the accent color.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: Pal,
    primary: bool,
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(sp(6.))
        .h(sp(26.))
        .px(sp(10.))
        .rounded(sp(4.))
        .text_size(sp(12.))
        .cursor_pointer()
        .when(primary, |d| d.bg(p.accent).text_color(p.accent_text).hover(|s| s.opacity(0.9)))
        .when(!primary, |d| {
            d.bg(p.raised).border_1().border_color(p.border).text_color(p.text).hover(|s| s.bg(p.hover))
        })
        .child(label.into())
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| f(this, window, cx)))
}

/// Segmented control: one option active.
pub fn segmented<T: Clone + PartialEq + 'static>(
    id: &str,
    options: Vec<(T, SharedString)>,
    current: &T,
    p: Pal,
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, T, &mut Window, &mut Context<Editor>) + 'static,
) -> Div {
    let f = std::rc::Rc::new(f);
    div()
        .flex()
        .flex_1()
        .h(sp(24.))
        .p(sp(2.))
        .gap(sp(2.))
        .rounded(sp(4.))
        .bg(p.bg)
        .border_1()
        .border_color(p.border)
        .children(options.into_iter().enumerate().map(|(i, (v, label))| {
            let active = &v == current;
            let f = f.clone();
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .rounded(sp(3.))
                .text_size(sp(11.))
                .cursor_pointer()
                .when(active, |d| {
                    if p.light {
                        // raised and the strip are nearly the same gray in Light: use white with a border.
                        d.bg(p.panel).border_1().border_color(p.border_strong).text_color(p.text)
                    } else {
                        d.bg(p.raised).text_color(p.text)
                    }
                })
                .when(!active, |d| d.text_color(p.muted).hover(|s| s.text_color(p.text)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| f(this, v.clone(), window, cx)))
        }))
}

pub fn toggle(
    id: impl Into<ElementId>,
    on: bool,
    p: Pal,
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, bool, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(sp(28.))
        .h(sp(16.))
        .rounded(sp(8.))
        .p(sp(2.))
        .cursor_pointer()
        .bg(if on { p.accent } else { p.border_strong })
        .child(
            div()
                .size(sp(12.))
                .rounded(sp(6.))
                .bg(if on { p.accent_text } else { p.muted })
                .when(on, |d| d.ml(sp(12.))),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| f(this, !on, window, cx)))
}

/// Compact bordered text field around a gpui-component input.
pub fn field(state: &Entity<InputState>, p: Pal, mono: bool) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w(sp(0.))
        .items_center()
        .h(sp(24.))
        .px(sp(6.))
        .rounded(sp(4.))
        .bg(p.bg)
        .border_1()
        .border_color(p.border)
        .text_size(sp(12.))
        .when(mono, |d| d.font_family(MONO))
        .child(Input::new(state).appearance(false))
}

/// A field with a short leading label (X, Y, W, H...).
pub fn labeled_field(label: &'static str, state: &Entity<InputState>, p: Pal) -> Div {
    div()
        .flex()
        .flex_1()
        .min_w(sp(0.))
        .items_center()
        .h(sp(24.))
        .pl(sp(6.))
        .pr(sp(4.))
        .gap(sp(4.))
        .rounded(sp(4.))
        .bg(p.bg)
        .border_1()
        .border_color(p.border)
        .text_size(sp(12.))
        .font_family(MONO)
        .child(div().flex_none().text_color(p.dim).text_size(sp(10.)).child(label))
        .child(div().flex_1().min_w(sp(0.)).child(Input::new(state).appearance(false)))
}

/// Dropdown-looking button that opens a popover.
pub fn dropdown(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: Pal,
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, Point<Pixels>, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_1()
        .min_w(sp(0.))
        .items_center()
        .justify_between()
        .gap(sp(4.))
        .h(sp(24.))
        .px(sp(6.))
        .rounded(sp(4.))
        .bg(p.bg)
        .border_1()
        .border_color(p.border)
        .text_size(sp(12.))
        .cursor_pointer()
        .hover(|s| s.border_color(p.border_strong))
        .child(
            div()
                .flex_1()
                .min_w(sp(0.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.into()),
        )
        .child(icon("chevron-down", 12., p.dim))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                f(this, point(ev.position.x, ev.position.y + sp(14.)), window, cx)
            }),
        )
}

pub fn swatch(
    id: impl Into<ElementId>,
    color: Option<framekit_core::Color>,
    p: Pal,
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, Point<Pixels>, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    let inner = match color {
        Some(c) => div().size_full().rounded(sp(3.)).bg(crate::theme::hsla(c)),
        None => div()
            .size_full()
            .rounded(sp(3.))
            .flex()
            .items_center()
            .justify_center()
            .child(icon("x", 10., p.dim)),
    };
    div()
        .id(id)
        .flex_none()
        .size(sp(24.))
        .p(sp(3.))
        .rounded(sp(4.))
        .bg(p.bg)
        .border_1()
        .border_color(p.border)
        .cursor_pointer()
        .hover(|s| s.border_color(p.border_strong))
        .child(inner)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                f(this, ev.position, window, cx)
            }),
        )
}

pub fn section(title: &'static str, p: Pal) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(sp(6.))
        .px(sp(12.))
        .py(sp(10.))
        .border_b_1()
        .border_color(p.border)
        .child(div().text_size(sp(11.)).font_weight(FontWeight::SEMIBOLD).text_color(p.muted).child(title))
}

pub fn row(label: &'static str, p: Pal) -> Div {
    div()
        .flex()
        .items_center()
        .gap(sp(6.))
        .min_h(sp(24.))
        .child(div().w(sp(64.)).flex_none().text_size(sp(11.)).text_color(p.dim).child(label))
}

pub fn hstack() -> Div {
    div().flex().items_center().gap(sp(6.))
}

/// Status pill (Live / N/A / Needs admin ...).
pub fn pill(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .flex_none()
        .px(sp(5.))
        .py(sp(1.))
        .rounded(sp(3.))
        .text_size(sp(10.))
        .bg(color.opacity(0.14))
        .text_color(color)
        .child(text.into())
}

pub fn menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    p: Pal,
    active: bool,
    cx: &mut Context<Editor>,
    f: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(sp(8.))
        .h(sp(26.))
        .px(sp(8.))
        .rounded(sp(4.))
        .text_size(sp(12.))
        .cursor_pointer()
        .text_color(if active { p.accent } else { p.text })
        .hover(|s| s.bg(p.hover))
        .child(label.into())
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| f(this, window, cx)))
}

pub fn menu_sep(p: Pal) -> Div {
    div().h(sp(1.)).my(sp(4.)).bg(p.border)
}

pub fn panel(p: Pal) -> Div {
    div()
        .flex()
        .flex_col()
        .p(sp(4.))
        .rounded(sp(6.))
        .bg(p.raised)
        .border_1()
        .border_color(p.border_strong)
        .shadow_lg()
        .text_color(p.text)
}

static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000); // 1.0

/// The editor's UI scale (Settings → Appearance). Only the window chrome uses it, never the
/// canvas (whose size is the zoom) or the overlay.
pub fn set_scale(s: f32) {
    SCALE.store(s.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn scale() -> f32 {
    f32::from_bits(SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

/// A length in UI pixels, scaled by the UI scale setting.
pub fn sp(v: f32) -> Pixels {
    px(v * scale())
}
