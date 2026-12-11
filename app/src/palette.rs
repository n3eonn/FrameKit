//! Command palette (Ctrl+K): every action in one searchable list.

use std::rc::Rc;

use framekit_core::ops::Reorder;
use framekit_core::presets::{LayoutPreset, Primitive, Smart};
use framekit_core::profile::{EditorTheme, UI_SCALES};
use framekit_core::styles::OverlayStyle;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::editor::{Editor, Modal};
use crate::theme::{Pal, MONO};
use crate::ui::*;

/// Rows shown (and selectable) at most.
const PALETTE_ROWS: usize = 60;

type Run = Rc<dyn Fn(&mut Editor, &mut Window, &mut Context<Editor>)>;

#[derive(Clone)]
pub struct Command {
    pub group: &'static str,
    pub title: String,
    /// Shortcut shown on the right.
    pub keys: &'static str,
    pub run: Run,
}

/// How well `query` matches a command (lower is better), or `None`. Every word of the query must
/// appear in "group title" (a word-start or any substring); a query that only matches the initials of the
/// title ("gc" for "GPU card") still counts, ranked last.
pub fn score(group: &str, title: &str, query: &str) -> Option<u32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let hay = format!("{} {}", group.to_lowercase(), title.to_lowercase());
    let title_l = title.to_lowercase();
    let mut total = 0u32;
    for word in q.split_whitespace() {
        if let Some(pos) = hay.find(word) {
            let word_start = pos == 0 || hay.as_bytes()[pos - 1] == b' ';
            total += pos as u32 + if word_start { 0 } else { 40 };
        } else if is_subsequence(word, &initials(&title_l)) {
            total += 200;
        } else {
            return None;
        }
    }
    if title_l.starts_with(&q) {
        total = total.saturating_sub(30);
    }
    Some(total)
}

/// First letters of the words of a title ("gpu card" -> "gc").
fn initials(title: &str) -> String {
    title.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect()
}

fn is_subsequence(needle: &str, hay: &str) -> bool {
    let mut it = hay.chars();
    needle.chars().all(|c| it.any(|h| h == c))
}

/// Indexes of `commands` matching `query`, best first (stable for equal scores).
pub fn filter(commands: &[Command], query: &str) -> Vec<usize> {
    let mut hits: Vec<(u32, usize)> = commands
        .iter()
        .enumerate()
        .filter_map(|(i, c)| score(c.group, &c.title, query).map(|s| (s, i)))
        .collect();
    hits.sort_by_key(|(s, i)| (*s, *i));
    hits.into_iter().map(|(_, i)| i).collect()
}

fn cmd(group: &'static str, title: impl Into<String>, keys: &'static str, run: impl Fn(&mut Editor, &mut Window, &mut Context<Editor>) + 'static) -> Command {
    Command {
        group,
        title: title.into(),
        keys,
        run: Rc::new(run),
    }
}

impl Editor {
    /// Closes the dialog; after the palette the keyboard goes back to the canvas, so editing
    /// shortcuts (Delete, arrows, Ctrl+Z) work right away instead of typing into the search field.
    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was = self.modal.take();
        self.recording_hotkey = false;
        if was == Some(Modal::Palette) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.popover = None;
        self.modal = Some(Modal::Palette);
        self.palette_sel = 0;
        self.palette_query.clear();
        let input = self.input("search_palette", window, cx);
        input.update(cx, |s, cx| s.set_value("", window, cx));
        let handle = input.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Every command, including one per profile, widget, style and theme.
    pub fn commands(&self) -> Vec<Command> {
        let mut v: Vec<Command> = Vec::new();
        let elevated = self.shared.collector_status.read().elevated;

        v.push(cmd("Window", "Open settings", "", |e, _, cx| {
            e.modal = Some(Modal::Settings);
            cx.notify();
        }));
        v.push(cmd("Window", "Open the sensor browser", "", |e, _, cx| {
            e.modal = Some(Modal::Sensors);
            cx.notify();
        }));
        v.push(cmd("Window", "Show keyboard shortcuts", "F1", |e, _, cx| {
            e.modal = Some(Modal::Shortcuts);
            cx.notify();
        }));
        v.push(cmd("Window", "View the hardware report", "", |e, _, cx| e.open_diagnostics(None, cx)));
        if !elevated {
            v.push(cmd("Window", "Restart as administrator", "", |e, _, cx| e.restart_as_admin(cx)));
        }
        v.push(cmd("Overlay", "Turn the overlay on or off", "", |e, _, cx| {
            e.settings.overlay_enabled = !e.settings.overlay_enabled;
            e.settings_changed(cx);
        }));
        v.push(cmd("Overlay", "Start or stop a benchmark recording", "Ctrl+Shift+F11", |e, _, cx| {
            e.toggle_recording(cx)
        }));

        v.push(cmd("Edit", "Undo", "Ctrl+Z", |e, w, cx| e.undo(w, cx)));
        v.push(cmd("Edit", "Redo", "Ctrl+Y", |e, w, cx| e.redo(w, cx)));
        v.push(cmd("Edit", "Duplicate the selection", "Ctrl+D", |e, w, cx| e.duplicate_selection(w, cx)));
        v.push(cmd("Edit", "Delete the selection", "Delete", |e, w, cx| e.delete_selection(w, cx)));
        v.push(cmd("Edit", "Group the selection", "Ctrl+G", |e, w, cx| e.group_selection(w, cx)));
        v.push(cmd("Edit", "Ungroup the selection", "Ctrl+Shift+G", |e, w, cx| e.ungroup_selection(w, cx)));
        v.push(cmd("Edit", "Select everything", "Ctrl+A", |e, w, cx| {
            let all = e.doc().roots.clone();
            e.select(all, w, cx)
        }));
        v.push(cmd("Edit", "Bring to front", "Ctrl+]", |e, _, cx| e.reorder_selection(Reorder::ToFront, cx)));
        v.push(cmd("Edit", "Send to back", "Ctrl+[", |e, _, cx| e.reorder_selection(Reorder::ToBack, cx)));
        v.push(cmd("Edit", "Lock or unlock the selection", "Ctrl+L", |e, _, cx| {
            for id in e.selection.clone() {
                e.toggle_lock(id, cx);
            }
        }));
        v.push(cmd("Edit", "Hide or show the selection", "Ctrl+Shift+H", |e, _, cx| {
            for id in e.selection.clone() {
                e.toggle_hidden(id, cx);
            }
        }));

        v.push(cmd("View", "Fit the canvas to the window", "Ctrl+0", |e, _, cx| {
            e.fit();
            cx.notify();
        }));
        v.push(cmd("View", "Zoom in", "Ctrl+=", |e, _, cx| {
            let c = e.canvas_bounds.get().center();
            e.zoom_at(1.25, c);
            cx.notify();
        }));
        v.push(cmd("View", "Zoom out", "Ctrl+-", |e, _, cx| {
            let c = e.canvas_bounds.get().center();
            e.zoom_at(0.8, c);
            cx.notify();
        }));
        v.push(cmd("View", "Preview without selection and guides", "P", |e, _, cx| {
            e.preview = !e.preview;
            cx.notify();
        }));
        v.push(cmd("View", "Show or hide the grid", "", |e, _, cx| {
            e.settings.show_grid = !e.settings.show_grid;
            e.settings_changed(cx);
        }));
        v.push(cmd("View", "Snap to grid on or off", "", |e, _, cx| {
            e.settings.snap_to_grid = !e.settings.snap_to_grid;
            e.settings_changed(cx);
        }));
        v.push(cmd("View", "Scale content when resizing on or off", "K", |e, _, cx| e.toggle_scale_content(cx)));

        for s in Smart::ALL {
            v.push(cmd("Add", s.label(), "", move |e, w, cx| e.add_smart(s, None, w, cx)));
        }
        for pr in Primitive::ALL {
            v.push(cmd("Add", pr.label(), "", move |e, w, cx| e.add_primitive(pr, None, w, cx)));
        }

        for (i, p) in self.profiles.iter().enumerate() {
            v.push(cmd("Profile", format!("Switch to {}", p.name), "", move |e, w, cx| e.switch_profile(i, w, cx)));
        }
        for preset in LayoutPreset::ALL {
            v.push(cmd("Profile", format!("New profile from {}", preset.label()), "", move |e, w, cx| {
                e.new_profile(preset, w, cx)
            }));
        }
        v.push(cmd("Profile", "Duplicate this profile", "", |e, w, cx| e.duplicate_profile(w, cx)));
        v.push(cmd("Profile", "Import a profile…", "", |e, w, cx| e.import_profile(w, cx)));
        v.push(cmd("Profile", "Export this profile…", "", |e, w, cx| e.export_profile(w, cx)));
        v.push(cmd("Profile", "Delete this profile…", "", |e, w, cx| e.confirm_delete_profile(w, cx)));

        for style in OverlayStyle::ALL {
            v.push(cmd("Overlay style", format!("Restyle this profile: {}", style.label()), "", move |e, _, cx| {
                e.apply_overlay_style(style, cx)
            }));
        }
        for t in EditorTheme::ALL {
            v.push(cmd("Theme", format!("Editor theme: {}", t.label()), "", move |e, _, cx| {
                e.set_editor_theme(t, cx)
            }));
        }
        for s in UI_SCALES {
            v.push(cmd("Theme", format!("UI size: {:.0} %", s * 100.0), "", move |e, _, cx| e.set_ui_scale(s, cx)));
        }
        v.push(cmd("Settings", "Reset settings to defaults…", "", |e, w, cx| e.confirm_reset_settings(w, cx)));
        v
    }

    /// Runs the `n`-th match of the current query and closes the palette.
    pub fn run_palette(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let q = self.input_text("search_palette", cx);
        let commands = self.commands();
        let hits = filter(&commands, &q);
        let Some(&i) = hits.get(n) else { return };
        let run = commands[i].run.clone();
        self.close_modal(window, cx);
        run(self, window, cx);
    }

    /// Moves the highlighted row (arrow keys); wraps around.
    pub fn palette_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let q = self.input_text("search_palette", cx);
        // Only the rows that are drawn can be selected.
        let n = filter(&self.commands(), &q).len().min(PALETTE_ROWS) as isize;
        if n == 0 {
            return;
        }
        self.palette_sel = (self.palette_sel as isize + delta).rem_euclid(n) as usize;
        self.palette_scroll.scroll_to_item(self.palette_sel);
        cx.notify();
    }

    pub fn palette_body(&mut self, p: Pal, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let input = self.input("search_palette", window, cx);
        let q = self.input_text("search_palette", cx);
        if q != self.palette_query {
            self.palette_query = q.clone();
            self.palette_sel = 0;
        }
        let commands = self.commands();
        let hits = filter(&commands, &q);
        self.palette_sel = self.palette_sel.min(hits.len().min(PALETTE_ROWS).saturating_sub(1));
        let sel = self.palette_sel;

        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .p(sp(6.))
            .max_h(sp(420.))
            .overflow_y_scroll()
            .track_scroll(&self.palette_scroll);
        if hits.is_empty() {
            list = list.child(
                div()
                    .p(sp(14.))
                    .text_size(sp(12.))
                    .text_color(p.dim)
                    .child("No command matches. Try a shorter word."),
            );
        }
        for (row, &i) in hits.iter().enumerate().take(PALETTE_ROWS) {
            let c = &commands[i];
            let active = row == sel;
            list = list.child(
                div()
                    .id(SharedString::from(format!("cmd-{row}")))
                    .flex()
                    .items_center()
                    .gap(sp(10.))
                    .h(sp(30.))
                    .px(sp(10.))
                    .rounded(sp(4.))
                    .cursor_pointer()
                    .when(active, |d| d.bg(p.accent_soft))
                    .hover(|d| d.bg(p.hover))
                    .child(div().w(sp(92.)).flex_none().text_size(sp(10.)).text_color(p.dim).child(c.group.to_uppercase()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(sp(0.))
                            .text_size(sp(12.))
                            .text_color(if active { p.text } else { p.muted })
                            .child(c.title.clone()),
                    )
                    .when(!c.keys.is_empty(), |d| {
                        d.child(div().text_size(sp(10.)).font_family(MONO).text_color(p.dim).child(c.keys))
                    })
                    .on_click(cx.listener(move |e, _: &ClickEvent, w, cx| e.run_palette(row, w, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(8.))
                    .px(sp(14.))
                    .py(sp(10.))
                    .border_b_1()
                    .border_color(p.border)
                    .child(icon("search", 14., p.dim))
                    .child(field(&input, p, false)),
            )
            .child(list)
            .child(
                div()
                    .px(sp(14.))
                    .py(sp(6.))
                    .border_t_1()
                    .border_color(p.border)
                    .text_size(sp(10.))
                    .text_color(p.dim)
                    .child("↑ ↓ choose  ·  Enter run  ·  Esc close"),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Explicit imports: `super::*` would bring in gpui's own `test` macro.
    use super::{cmd, filter, score};

    #[test]
    fn matches_words_prefixes_and_initials() {
        assert_eq!(score("Add", "GPU card", ""), Some(0));
        assert!(score("Add", "GPU card", "gpu").is_some());
        assert!(score("Add", "GPU card", "add card").is_some(), "words may come from the group and the title");
        assert!(score("Add", "GPU card", "gc").is_some(), "initials");
        assert!(score("Add", "GPU card", "zzz").is_none());
        assert!(score("Add", "GPU card", "cpu").is_none(), "letters must follow in order");
        assert!(
            score("Theme", "Editor theme: Light", "light").unwrap() < score("Theme", "Editor theme: Light", "ight").unwrap(),
            "word starts beat the middle of a word"
        );
    }

    #[test]
    fn best_match_first() {
        let mk = |g: &'static str, t: &str| cmd(g, t, "", |_, _, _| {});
        let cs = vec![
            mk("Edit", "Undo"),
            mk("Add", "Text"),
            mk("Profile", "Switch to Detailed hardware"),
            mk("Window", "Open settings"),
        ];
        assert_eq!(filter(&cs, "set"), vec![3]);
        assert_eq!(filter(&cs, "un"), vec![0]);
        assert_eq!(filter(&cs, "").len(), 4);
        let cs = vec![mk("Edit", "Redo undone"), mk("Edit", "Undo")];
        assert_eq!(filter(&cs, "undo")[0], 1, "a title that starts with the query wins");
    }
}
