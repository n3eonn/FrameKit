//! Editor state and document operations (selection, undo/redo, profiles, persistence).
//! Rendering lives in `ui.rs`, `canvas.rs`, `props.rs` and `popovers.rs`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use framekit_core::expr::ExprCache;
use framekit_core::layout::{layout, LayoutResult, Rect};
use framekit_core::metrics::Telemetry;
use framekit_core::model::{Document, Node, NodeId};
use framekit_core::ops;
use framekit_core::presets::{self, LayoutPreset, Primitive, Smart};
use framekit_core::profile::{Profile, Settings, Store, TargetMatch};
use framekit_core::sim::Simulator;
use framekit_native::dwrite::DwMeasurer;
use framekit_native::Shared;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use crate::paint::ImageCache;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DataMode {
    Live,
    Simulated,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LeftTab {
    Widgets,
    Layers,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handle {
    N,
    S,
    E,
    W,
    NE,
    NW,
    SE,
    SW,
}

#[derive(Clone, Debug)]
pub enum Drag {
    Move {
        start: (f32, f32),
        originals: Vec<(NodeId, Rect)>,
        snapshot: Document,
        moved: bool,
        /// Auto-layout child being reordered instead of moved freely.
        reorder: Option<NodeId>,
    },
    /// Resizing the selection: one node or several (their bounding box). With scale on,
    /// the contents (text, spacing, line widths) scale with the box.
    Resize {
        items: Vec<(NodeId, Rect)>,
        handle: Handle,
        start: (f32, f32),
        /// Bounding box of `items` when the drag started.
        orig: Rect,
        snapshot: Document,
        scale: bool,
    },
    Marquee {
        start: (f32, f32),
        current: (f32, f32),
        base: Vec<NodeId>,
    },
    Pan {
        start: Point<Pixels>,
        pan: (f32, f32),
    },
    Layer {
        id: NodeId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Guide {
    V(f32),
    H(f32),
}

/// Which property a color popover edits.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorField {
    Background,
    Border,
    TextColor,
    UnitColor,
    Primary,
    Fill,
    Track,
    Grid,
    Rule(usize),
    Accent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MetricField {
    Source,
    BarSources,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PopKind {
    Target,
    Profile,
    NewProfile,
    OverlayStyle,
    Metric(MetricField),
    Font,
    Weight,
    Color(ColorField),
    Icon,
    Context,
    RuleOp(usize),
    CpuTemp,
    Decimals,
    UnitMode,
    ByteScale,
}

#[derive(Clone, Debug)]
pub struct Popover {
    pub kind: PopKind,
    pub at: Point<Pixels>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    Settings,
    Sensors,
    Update,
    Diagnostics,
    Recording,
    Shortcuts,
    Palette,
}

/// The global hotkeys that can be rebound in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeySlot {
    Toggle,
    Record,
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

/// Window list entry for the target dropdown (icon decoded once).
#[derive(Clone)]
pub struct TargetRow {
    pub info: framekit_native::targets::WindowInfo,
    pub icon: Option<Arc<RenderImage>>,
}

pub struct Editor {
    pub shared: Arc<Shared>,
    pub store: Store,
    pub settings: Settings,
    pub profiles: Vec<Profile>,
    pub active: usize,
    pub selection: Vec<NodeId>,
    pub undo: std::collections::VecDeque<Document>,
    pub redo: Vec<Document>,
    pub dirty_profile: Option<Instant>,
    pub dirty_settings: bool,
    /// The overlay style under the mouse in the style menu (shown on the canvas, not applied).
    pub style_preview: Option<framekit_core::styles::OverlayStyle>,
    /// Highlighted row and last query of the command palette.
    pub palette_sel: usize,
    pub palette_query: String,
    pub palette_scroll: ScrollHandle,
    /// Whether FrameKit starts with Windows (read from the registry at start).
    pub autostart: bool,
    /// The window is hidden in the tray: logic keeps running, drawing and editor layout do not.
    pub hidden: bool,
    hidden_since: Option<Instant>,
    trimmed: bool,
    pub clipboard: Vec<(std::collections::HashMap<NodeId, Node>, NodeId)>,

    // Canvas
    pub zoom: f32,
    pub pan: (f32, f32),
    pub fit_pending: bool,
    /// Refit the view whenever the canvas size changes (until the user zooms or pans).
    pub auto_fit: bool,
    pub canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub drag: Option<Drag>,
    pub drag_layout: Option<LayoutResult>,
    pub reorder_target: Option<(NodeId, usize)>,
    pub guides: Vec<Guide>,
    pub hover: Option<NodeId>,
    pub layout: LayoutResult,
    pub measurer: DwMeasurer,
    pub exprs: ExprCache,
    pub sim: Simulator,
    pub sim_tel: Telemetry,
    pub data_mode: DataMode,
    pub preview: bool,
    pub images: ImageCache,
    pub space_down: bool,

    // UI state
    pub left_tab: LeftTab,
    pub popover: Option<Popover>,
    pub modal: Option<Modal>,
    pub inputs: HashMap<String, Entity<InputState>>,
    pub subs: Vec<Subscription>,
    pub syncing: bool,
    pub focus: FocusHandle,
    pub targets: Vec<TargetRow>,
    pub monitors: Vec<framekit_native::targets::MonitorInfo>,
    pub fonts: Vec<String>,
    pub toast: Option<Toast>,
    /// README screenshot mode: hides environment notices (admin, hotkey conflicts).
    pub doc_shots: bool,
    pub collapsed: std::collections::HashSet<NodeId>,
    pub recording_hotkey: bool,
    /// Which hotkey `recording_hotkey` captures.
    pub hotkey_slot: HotkeySlot,
    pub last_record_presses: u64,
    /// The last finished benchmark recording (summary dialog).
    pub last_recording: Option<crate::recording::Finished>,
    pub last_seq: u64,
    pub last_target_exe: String,
    pub last_hotkey_presses: u64,
    pub elevated_task: bool,
    /// A newer release found by the update check.
    pub update: Option<crate::update::Release>,
    /// Where the update check stands (shown under the logo).
    pub update_state: UpdState,
    /// An update is being downloaded and installed.
    pub updating: bool,
    /// The hardware report shown in the Diagnostics dialog, and why it was suggested.
    pub diag_report: Option<crate::diagnostics::Report>,
    pub diag_reason: Option<String>,
}

pub const MAX_UNDO: usize = 200;

impl Editor {
    pub fn new(shared: Arc<Shared>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = Store::new(framekit_native::util::app_dir());
        let settings = store.load_settings();
        let (mut profiles, problems) = store.load_profiles();
        if profiles.is_empty() {
            for (name, preset) in [
                ("Detailed hardware", LayoutPreset::Detailed),
                ("Compact bar", LayoutPreset::CompactBar),
                ("Minimal FPS", LayoutPreset::MinimalFps),
                ("Graphs", LayoutPreset::Graphs),
            ] {
                let p = Profile::from_preset(name, preset, 1920.0, 1080.0);
                let _ = store.save_profile(&p);
                profiles.push(p);
            }
        }
        let active = settings
            .active_profile
            .as_ref()
            .and_then(|id| profiles.iter().position(|p| &p.id == id))
            .unwrap_or(0);
        let focus = cx.focus_handle();
        let mut e = Self {
            shared,
            store,
            settings,
            profiles,
            active,
            selection: Vec::new(),
            undo: std::collections::VecDeque::new(),
            redo: Vec::new(),
            dirty_profile: None,
            dirty_settings: false,
            style_preview: None,
            palette_sel: 0,
            palette_query: String::new(),
            palette_scroll: ScrollHandle::new(),
            autostart: framekit_native::autostart::enabled(),
            hidden: false,
            hidden_since: None,
            trimmed: false,
            clipboard: Vec::new(),
            zoom: 0.5,
            pan: (40.0, 40.0),
            fit_pending: true,
            auto_fit: true,
            canvas_bounds: Rc::new(Cell::new(Bounds::default())),
            drag: None,
            drag_layout: None,
            reorder_target: None,
            guides: Vec::new(),
            hover: None,
            layout: LayoutResult::default(),
            measurer: DwMeasurer::new(),
            exprs: ExprCache::default(),
            sim: Simulator::default(),
            sim_tel: Telemetry::default(),
            data_mode: DataMode::Live,
            preview: false,
            images: ImageCache::new(),
            space_down: false,
            left_tab: LeftTab::Widgets,
            popover: None,
            modal: None,
            inputs: HashMap::new(),
            subs: Vec::new(),
            syncing: false,
            focus,
            targets: Vec::new(),
            monitors: Vec::new(),
            fonts: framekit_native::dwrite::font_families(),
            toast: None,
            doc_shots: false,
            collapsed: Default::default(),
            recording_hotkey: false,
            hotkey_slot: HotkeySlot::Toggle,
            last_record_presses: 0,
            last_recording: None,
            last_seq: 0,
            last_target_exe: String::new(),
            last_hotkey_presses: 0,
            elevated_task: framekit_native::elevation::task_exists(),
            update: None,
            update_state: UpdState::Unchecked,
            updating: false,
            diag_report: None,
            diag_reason: None,
        };
        for p in problems {
            e.notify_error(format!("Skipped unreadable profile {p}"));
        }
        if framekit_core::profile::take_settings_recovered() {
            e.notify_error("Your settings file was damaged. A copy is kept as settings.json.bad in the FrameKit data folder; defaults are in use.");
        }
        e.apply_settings_to_native();
        e.publish_doc();
        e.relayout();
        e.start_ticker(window, cx);
        e.start_update_checks(window, cx);
        e.start_diagnostics_watch(window, cx);
        e
    }

    // ------------------------------------------------------------- accessors

    pub fn doc(&self) -> &Document {
        &self.profiles[self.active].document
    }

    pub fn doc_mut(&mut self) -> &mut Document {
        &mut self.profiles[self.active].document
    }

    pub fn profile(&self) -> &Profile {
        &self.profiles[self.active]
    }

    pub fn selected(&self) -> Option<&Node> {
        match self.selection.as_slice() {
            [id] => self.doc().node(*id),
            _ => None,
        }
    }

    pub fn telemetry_snapshot<R>(&self, f: impl FnOnce(&Telemetry) -> R) -> R {
        match self.data_mode {
            DataMode::Live => f(&self.shared.telemetry.read()),
            DataMode::Simulated => f(&self.sim_tel),
        }
    }

    // ------------------------------------------------------------- notifications

    pub fn notify(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            error: false,
            at: Instant::now(),
        });
    }

    pub fn notify_error(&mut self, text: impl Into<String>) {
        let text = text.into();
        framekit_native::util::log(&text);
        self.toast = Some(Toast {
            text,
            error: true,
            at: Instant::now(),
        });
    }

    // ------------------------------------------------------------- layout

    pub fn relayout(&mut self) {
        // Borrow the document (no clone per telemetry update: the fields below are disjoint).
        let doc = &self.profiles[self.active].document;
        let (w, h) = (doc.width, doc.height);
        let lay = match self.data_mode {
            DataMode::Live => {
                let tel = self.shared.telemetry.read();
                layout(doc, w, h, &*tel, &mut self.exprs, &mut self.measurer)
            }
            DataMode::Simulated => layout(doc, w, h, &self.sim_tel, &mut self.exprs, &mut self.measurer),
        };
        // Load images referenced by the document (decoded once; nothing is allocated when all are loaded).
        for n in doc.nodes.values() {
            if let Some(framekit_core::model::Widget::Image { path, .. }) = n.widget() {
                if !path.trim().is_empty() && !self.images.contains_key(path) {
                    self.images.insert(path.clone(), crate::paint::load_image(path));
                }
            }
        }
        if let Some(r) = &doc.reference_image {
            if !self.images.contains_key(r) {
                self.images.insert(r.clone(), crate::paint::load_image(r));
            }
        }
        self.layout = lay;
    }

    // ------------------------------------------------------------- edits

    /// Applies an edit with undo support. `f` returns false when nothing changed.
    pub fn edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Document, &LayoutResult) -> bool) {
        let before = self.doc().clone();
        let lay = std::mem::take(&mut self.layout);
        let changed = f(self.doc_mut(), &lay);
        self.layout = lay;
        if changed && *self.doc() != before {
            self.push_undo(before);
            self.after_change(cx);
        }
    }

    pub fn push_undo(&mut self, before: Document) {
        self.undo.push_back(before);
        if self.undo.len() > MAX_UNDO {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    pub fn after_change(&mut self, cx: &mut Context<Self>) {
        let doc = &self.profiles[self.active].document;
        self.selection.retain(|id| doc.node(*id).is_some());
        self.dirty_profile = Some(Instant::now());
        self.relayout();
        self.publish_doc();
        cx.notify();
    }

    pub fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.undo.pop_back() {
            let cur = std::mem::replace(self.doc_mut(), prev);
            self.redo.push(cur);
            self.after_change(cx);
            self.sync_inputs(window, cx);
        }
    }

    pub fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.redo.pop() {
            let cur = std::mem::replace(self.doc_mut(), next);
            self.undo.push_back(cur);
            self.after_change(cx);
            self.sync_inputs(window, cx);
        }
    }

    pub fn select(&mut self, ids: Vec<NodeId>, window: &mut Window, cx: &mut Context<Self>) {
        if ids != self.selection {
            self.selection = ids;
            self.popover = None;
            self.sync_inputs(window, cx);
        }
        cx.notify();
    }

    /// Where new widgets go: inside the selected container, or the top level.
    fn insert_parent(&self) -> Option<NodeId> {
        self.selected().filter(|n| n.is_container()).map(|n| n.id)
    }

    fn insert_point(&self, parent: Option<NodeId>) -> (f32, f32) {
        if parent.is_some() {
            return (8.0, 8.0);
        }
        // Centre of the visible canvas area, in document coordinates.
        let b = self.canvas_bounds.get();
        let cx = (f32::from(b.size.width) / 2.0 - self.pan.0) / self.zoom;
        let cy = (f32::from(b.size.height) / 2.0 - self.pan.1) / self.zoom;
        let d = self.doc();
        (cx.clamp(0.0, d.width - 40.0).round(), cy.clamp(0.0, d.height - 40.0).round())
    }

    pub fn add_primitive(&mut self, p: Primitive, at: Option<(f32, f32)>, window: &mut Window, cx: &mut Context<Self>) {
        let parent = if at.is_some() { None } else { self.insert_parent() };
        let (x, y) = at.unwrap_or_else(|| self.insert_point(parent));
        let mut new_id = None;
        self.edit(cx, |doc, _| {
            let (name, kind, mut frame, style) = presets::primitive(p);
            frame.x = x;
            frame.y = y;
            let id = ops::add_node(doc, parent, None, &name, kind, frame);
            if let Some(n) = doc.node_mut(id) {
                n.style = style;
            }
            new_id = Some(id);
            true
        });
        if let Some(id) = new_id {
            self.select(vec![id], window, cx);
            self.left_tab = LeftTab::Layers;
        }
    }

    pub fn add_smart(&mut self, s: Smart, at: Option<(f32, f32)>, window: &mut Window, cx: &mut Context<Self>) {
        let parent = if at.is_some() { None } else { self.insert_parent() };
        let (x, y) = at.unwrap_or_else(|| self.insert_point(parent));
        let mut new_id = None;
        self.edit(cx, |doc, _| {
            new_id = Some(presets::insert_smart(doc, parent, s, x, y));
            true
        });
        if let Some(id) = new_id {
            self.select(vec![id], window, cx);
        }
    }

    pub fn delete_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<NodeId> = self.selection.iter().copied().filter(|id| !self.doc().is_locked(*id)).collect();
        if ids.is_empty() {
            return;
        }
        self.edit(cx, |doc, _| {
            ops::remove_many(doc, &ids);
            true
        });
        self.select(Vec::new(), window, cx);
    }

    pub fn duplicate_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        let mut new = Vec::new();
        self.edit(cx, |doc, _| {
            new = ops::duplicate(doc, &ids, 16.0, 16.0);
            !new.is_empty()
        });
        if !new.is_empty() {
            self.select(new, window, cx);
        }
    }

    pub fn copy_selection(&mut self) {
        let doc = self.doc();
        let clip = ops::top_level(doc, &self.selection)
            .into_iter()
            .map(|id| (ops::extract_subtree(doc, id), id))
            .collect();
        self.clipboard = clip;
    }

    pub fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard.is_empty() {
            return;
        }
        let clip = self.clipboard.clone();
        let parent = self.insert_parent();
        let mut new = Vec::new();
        self.edit(cx, |doc, _| {
            for (nodes, root) in &clip {
                if let Some(id) = ops::insert_subtree(doc, parent, None, nodes, *root) {
                    if let Some(n) = doc.node_mut(id) {
                        n.frame.x += 16.0;
                        n.frame.y += 16.0;
                    }
                    new.push(id);
                }
            }
            true
        });
        self.select(new, window, cx);
    }

    pub fn group_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        if ids.is_empty() {
            return;
        }
        let mut g = None;
        self.edit(cx, |doc, lay| {
            g = ops::group(doc, lay, &ids);
            g.is_some()
        });
        if let Some(g) = g {
            self.select(vec![g], window, cx);
        }
    }

    pub fn ungroup_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        let mut kids = Vec::new();
        self.edit(cx, |doc, lay| {
            for id in &ids {
                kids.extend(ops::ungroup(doc, lay, *id));
            }
            !kids.is_empty()
        });
        if !kids.is_empty() {
            self.select(kids, window, cx);
        }
    }

    pub fn reorder_selection(&mut self, how: ops::Reorder, cx: &mut Context<Self>) {
        let ids = self.selection.clone();
        self.edit(cx, |doc, _| {
            for id in &ids {
                ops::reorder(doc, *id, how);
            }
            true
        });
    }

    pub fn toggle_lock(&mut self, id: NodeId, cx: &mut Context<Self>) {
        self.edit(cx, |doc, _| {
            if let Some(n) = doc.node_mut(id) {
                n.locked = !n.locked;
            }
            true
        });
    }

    pub fn toggle_hidden(&mut self, id: NodeId, cx: &mut Context<Self>) {
        self.edit(cx, |doc, _| {
            if let Some(n) = doc.node_mut(id) {
                n.hidden = !n.hidden;
            }
            true
        });
    }

    pub fn nudge(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        let ids: Vec<NodeId> = self
            .selection
            .iter()
            .copied()
            .filter(|id| ops::is_free(self.doc(), *id) && !self.doc().is_locked(*id))
            .collect();
        if ids.is_empty() {
            return;
        }
        self.edit(cx, |doc, _| {
            for id in ops::top_level(doc, &ids) {
                if let Some(n) = doc.node_mut(id) {
                    n.frame.x += dx;
                    n.frame.y += dy;
                }
            }
            true
        });
    }

    /// Aligns or distributes the selection (multi-select tools).
    pub fn align(&mut self, how: &str, cx: &mut Context<Self>) {
        let ids: Vec<NodeId> = ops::top_level(self.doc(), &self.selection)
            .into_iter()
            .filter(|id| ops::is_free(self.doc(), *id) && !self.doc().is_locked(*id))
            .collect();
        let rects: Vec<(NodeId, Rect)> = ids.iter().filter_map(|id| self.layout.rect(*id).map(|r| (*id, r))).collect();
        if rects.len() < 2 {
            return;
        }
        let b = rects.iter().map(|r| r.1).reduce(|a, b| a.union(&b)).unwrap_or_default();
        let screen = (self.doc().width, self.doc().height);
        let mut targets: Vec<(NodeId, Rect)> = Vec::new();
        match how {
            "left" => targets = rects.iter().map(|(i, r)| (*i, Rect { x: b.x, ..*r })).collect(),
            "right" => targets = rects.iter().map(|(i, r)| (*i, Rect { x: b.right() - r.w, ..*r })).collect(),
            "hcenter" => {
                targets = rects
                    .iter()
                    .map(|(i, r)| {
                        (
                            *i,
                            Rect {
                                x: b.x + (b.w - r.w) / 2.0,
                                ..*r
                            },
                        )
                    })
                    .collect()
            }
            "top" => targets = rects.iter().map(|(i, r)| (*i, Rect { y: b.y, ..*r })).collect(),
            "bottom" => targets = rects.iter().map(|(i, r)| (*i, Rect { y: b.bottom() - r.h, ..*r })).collect(),
            "vcenter" => {
                targets = rects
                    .iter()
                    .map(|(i, r)| {
                        (
                            *i,
                            Rect {
                                y: b.y + (b.h - r.h) / 2.0,
                                ..*r
                            },
                        )
                    })
                    .collect()
            }
            "hdist" | "vdist" => {
                let mut sorted = rects.clone();
                let horiz = how == "hdist";
                sorted.sort_by(|a, b| if horiz { a.1.x.total_cmp(&b.1.x) } else { a.1.y.total_cmp(&b.1.y) });
                let total: f32 = sorted.iter().map(|r| if horiz { r.1.w } else { r.1.h }).sum();
                let span = if horiz { b.w } else { b.h };
                let gap = (span - total) / (sorted.len() - 1) as f32;
                let mut pos = if horiz { b.x } else { b.y };
                for (i, r) in sorted {
                    let nr = if horiz { Rect { x: pos, ..r } } else { Rect { y: pos, ..r } };
                    pos += if horiz { r.w } else { r.h } + gap;
                    targets.push((i, nr));
                }
            }
            _ => {}
        }
        self.edit(cx, |doc, lay| {
            for (id, r) in &targets {
                ops::set_rect(doc, lay, *id, *r, screen);
            }
            true
        });
    }

    // ------------------------------------------------------------- profiles

    pub fn switch_profile(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.profiles.len() || idx == self.active {
            return;
        }
        self.flush_profile();
        self.activate(idx, window, cx);
    }

    fn activate(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = idx;
        self.undo.clear();
        self.redo.clear();
        self.selection.clear();
        self.settings.active_profile = Some(self.profiles[idx].id.clone());
        self.dirty_settings = true;
        self.fit_pending = true;
        self.relayout();
        self.publish_doc();
        self.sync_inputs(window, cx);
        cx.notify();
    }

    pub fn new_profile(&mut self, preset: LayoutPreset, window: &mut Window, cx: &mut Context<Self>) {
        let (w, h) = (self.doc().width, self.doc().height);
        let mut name = preset.label().to_string();
        let mut n = 2;
        while self.profiles.iter().any(|p| p.name == name) {
            name = format!("{} {}", preset.label(), n);
            n += 1;
        }
        let p = Profile::from_preset(&name, preset, w, h);
        if let Err(e) = self.store.save_profile(&p) {
            self.notify_error(format!("Could not save profile: {e}"));
        }
        self.profiles.push(p);
        let idx = self.profiles.len() - 1;
        self.switch_profile(idx, window, cx);
        self.notify(format!("Created profile \"{name}\""));
    }

    pub fn duplicate_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut p = self.profile().clone();
        p.id = framekit_core::profile::new_id();
        p.name = format!("{} copy", p.name);
        p.games.clear();
        if let Err(e) = self.store.save_profile(&p) {
            self.notify_error(format!("Could not save profile: {e}"));
        }
        self.profiles.push(p);
        let idx = self.profiles.len() - 1;
        self.switch_profile(idx, window, cx);
    }

    /// Restores default settings after asking; profiles, their assignment and the target stay.
    pub fn confirm_reset_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "Reset all settings to their defaults?",
            Some("Theme, hotkeys, refresh rates, sensor choices and startup options are reset. Your profiles are kept."),
            &["Reset", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, _, cx| {
                let old = std::mem::take(&mut this.settings);
                this.settings.active_profile = old.active_profile;
                this.settings.default_profile = old.default_profile;
                this.settings.target = old.target;
                this.settings.overlay_enabled = old.overlay_enabled;
                this.settings.skipped_update = old.skipped_update;
                this.settings.diagnostics_prompted = old.diagnostics_prompted;
                crate::ui::set_scale(this.settings.ui_scale);
                crate::theme::apply(this.settings.editor_theme, this.settings.accent, cx);
                this.settings_changed(cx);
                this.notify("Settings reset to defaults");
            });
        })
        .detach();
    }

    /// Asks before deleting the active profile (the file is removed; there is no undo).
    pub fn confirm_delete_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.len() <= 1 {
            self.notify_error("Keep at least one profile.");
            return;
        }
        let name = self.profiles[self.active].name.clone();
        let id = self.profiles[self.active].id.clone();
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Delete the profile \"{name}\"?"),
            Some("Its layout is removed from this PC and cannot be undone. Export it first to keep a copy."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                // Only if the same profile is still the active one.
                if this.profiles.get(this.active).is_some_and(|p| p.id == id) {
                    this.delete_profile(window, cx);
                }
            });
        })
        .detach();
    }

    pub fn delete_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.len() <= 1 {
            self.notify_error("Keep at least one profile.");
            return;
        }
        let p = self.profiles.remove(self.active);
        if let Err(e) = self.store.delete_profile(&p.id) {
            self.notify_error(format!("Could not delete profile file: {e}"));
        }
        if self.settings.default_profile.as_deref() == Some(p.id.as_str()) {
            self.settings.default_profile = None;
        }
        self.dirty_profile = None;
        let idx = self.active.min(self.profiles.len() - 1);
        self.activate(idx, window, cx);
        self.notify(format!("Deleted profile \"{}\"", p.name));
    }

    pub fn import_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import profile".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                match std::fs::read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| framekit_core::profile::parse_profile(&b))
                {
                    Ok(mut p) => {
                        p.id = framekit_core::profile::new_id();
                        let name = p.name.clone();
                        if let Err(e) = this.store.save_profile(&p) {
                            this.notify_error(format!("Could not save profile: {e}"));
                        }
                        this.profiles.push(p);
                        let idx = this.profiles.len() - 1;
                        this.switch_profile(idx, window, cx);
                        this.notify(format!("Imported \"{name}\""));
                    }
                    Err(e) => this.notify_error(format!("Import failed: {e}")),
                }
            });
        })
        .detach();
    }

    pub fn export_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.profile().clone();
        let dir = dirs_documents();
        let rx = cx.prompt_for_new_path(&dir, Some(&format!("{}.framekit.json", sanitize_file(&p.name))));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let res = framekit_core::profile::export_profile(&p).and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()));
            let _ = this.update_in(cx, |this, _, cx| {
                match res {
                    Ok(()) => this.notify(format!("Exported to {}", path.display())),
                    Err(e) => this.notify_error(format!("Export failed: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn flush_profile(&mut self) {
        if self.dirty_profile.take().is_some() {
            let p = self.profiles[self.active].clone();
            if let Err(e) = self.store.save_profile(&p) {
                self.notify_error(format!("Autosave failed: {e}"));
            }
        }
    }

    pub fn flush_settings(&mut self) {
        if std::mem::take(&mut self.dirty_settings) {
            if let Err(e) = self.store.save_settings(&self.settings) {
                self.notify_error(format!("Could not save settings: {e}"));
            }
        }
    }

    // ------------------------------------------------------------- native bridge

    pub fn publish_doc(&self) {
        let mut cfg = self.shared.overlay.write();
        cfg.document = Arc::new(self.doc().clone());
        cfg.revision += 1;
    }

    pub fn apply_settings_to_native(&self) {
        let s = &self.settings;
        {
            let mut cfg = self.shared.overlay.write();
            cfg.enabled = s.overlay_enabled;
            cfg.target = s.target.clone();
            cfg.auto_detect = s.auto_detect_games;
            cfg.visibility = s.visibility;
            cfg.hz = s.overlay_hz;
            cfg.hotkey = s.toggle_hotkey;
            cfg.record_hotkey = Some(s.record_hotkey);
            cfg.scale = s.overlay_scale;
        }
        let mut c = self.shared.collector.write();
        c.interval_ms = s.sensor_interval_ms;
        c.selected_gpu = s.gpu;
        c.cpu_temp_sensor = s.cpu_temp_sensor.clone();
        c.enable_hwinfo = s.enable_hwinfo;
        c.enable_lhm = s.enable_lhm;
    }

    /// Remembers where the window is so the next start opens it in the same place.
    pub fn track_window(&mut self, window: &Window) {
        use framekit_core::profile::WindowState;
        if window.is_fullscreen() {
            return;
        }
        let (b, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) => (b, true),
            WindowBounds::Fullscreen(_) => return,
        };
        let w = WindowState {
            x: f32::from(b.origin.x),
            y: f32::from(b.origin.y),
            w: f32::from(b.size.width),
            h: f32::from(b.size.height),
            maximized,
        };
        // A minimized window reports a position far off screen; keep the last real one.
        if w.x.abs() > 20000.0 || w.y.abs() > 20000.0 || w.w < 400.0 || w.h < 300.0 {
            return;
        }
        if self.settings.window != Some(w) {
            self.settings.window = Some(w);
            self.dirty_settings = true;
        }
    }

    pub fn set_hidden(&mut self, hidden: bool, cx: &mut Context<Self>) {
        self.hidden = hidden;
        if !hidden {
            self.relayout();
            cx.notify();
        }
    }

    pub fn set_autostart(&mut self, on: bool, cx: &mut Context<Self>) {
        match framekit_native::autostart::set_enabled(on, self.settings.run_as_admin) {
            Ok(note) => {
                self.autostart = framekit_native::autostart::enabled();
                match (on, note) {
                    (true, Some(n)) => self.notify(n),
                    (true, None) => self.notify("FrameKit will start with Windows, in the tray."),
                    (false, _) => self.notify("FrameKit no longer starts with Windows."),
                }
            }
            Err(e) => self.notify_error(format!("Could not change the Windows startup entry: {e}")),
        }
        cx.notify();
    }

    pub fn set_ui_scale(&mut self, s: f32, cx: &mut Context<Self>) {
        self.settings.ui_scale = s;
        self.settings.sanitize();
        crate::ui::set_scale(self.settings.ui_scale);
        crate::theme::apply(self.settings.editor_theme, self.settings.accent, cx);
        self.settings_changed(cx);
    }

    pub fn set_editor_theme(&mut self, t: framekit_core::profile::EditorTheme, cx: &mut Context<Self>) {
        self.settings.editor_theme = t;
        crate::theme::apply(t, self.settings.accent, cx);
        self.settings_changed(cx);
    }

    /// Recolors the whole profile with an overlay style (one undo step).
    pub fn apply_overlay_style(&mut self, style: framekit_core::styles::OverlayStyle, cx: &mut Context<Self>) {
        self.popover = None;
        self.style_preview = None;
        self.edit(cx, move |d, _| framekit_core::styles::apply_style(d, style));
        self.notify(format!("Applied the {} overlay style (Ctrl+Z to undo)", style.label()));
    }

    pub fn settings_changed(&mut self, cx: &mut Context<Self>) {
        self.settings.sanitize();
        self.dirty_settings = true;
        self.apply_settings_to_native();
        cx.notify();
    }

    pub fn set_target(&mut self, t: Option<TargetMatch>, cx: &mut Context<Self>) {
        self.settings.target = t;
        self.popover = None;
        self.settings_changed(cx);
    }

    pub fn refresh_targets(&mut self) {
        let presenting: Vec<u32> = self.shared.collector_status.read().presenting.iter().map(|p| p.0).collect();
        self.targets = framekit_native::targets::list_windows(&presenting)
            .into_iter()
            .map(|info| {
                let icon = framekit_native::targets::exe_icon(&info.exe_path).and_then(|(w, h, px)| crate::paint::rgba_image(w, h, &px));
                TargetRow { info, icon }
            })
            .collect();
        self.monitors = framekit_native::targets::list_monitors();
    }

    // ------------------------------------------------------------- inputs

    /// A persistent text input keyed by property name.
    pub fn input(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(i) = self.inputs.get(key) {
            return i.clone();
        }
        let state = cx.new(|cx| InputState::new(window, cx));
        let k = key.to_string();
        let sub = cx.subscribe_in(&state, window, move |this, state, ev: &InputEvent, window, cx| {
            if this.syncing {
                return;
            }
            let live = crate::props::is_live_field(&k);
            let commit = match ev {
                InputEvent::Change => live,
                InputEvent::PressEnter { .. } | InputEvent::Blur => true,
                _ => false,
            };
            if commit {
                let value = state.read(cx).value().to_string();
                crate::props::commit(this, &k, &value, window, cx);
            }
        });
        self.subs.push(sub);
        let v = crate::props::field_value(self, key);
        self.syncing = true;
        state.update(cx, |s, cx| s.set_value(v, window, cx));
        self.syncing = false;
        self.inputs.insert(key.to_string(), state.clone());
        state
    }

    /// Refreshes all input values from the document (after selection change, undo, ...).
    pub fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        let keys: Vec<String> = self.inputs.keys().cloned().collect();
        for k in keys {
            if crate::props::is_search_field(&k) {
                continue;
            }
            let v = crate::props::field_value(self, &k);
            if let Some(s) = self.inputs.get(&k).cloned() {
                let focused = s.read(cx).focus_handle(cx).is_focused(window);
                if !focused || !crate::props::is_live_field(&k) {
                    let cur = s.read(cx).value().to_string();
                    if cur != v && !focused {
                        s.update(cx, |s, cx| s.set_value(v, window, cx));
                    }
                }
            }
        }
        self.syncing = false;
    }

    pub fn input_text(&self, key: &str, cx: &App) -> String {
        self.inputs.get(key).map(|s| s.read(cx).value().to_string()).unwrap_or_default()
    }

    // ------------------------------------------------------------- ticker

    fn start_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let mut n = 0u64;
            let mut ms = 100;
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(ms)).await;
                n += 1;
                // Hidden in the tray the ticker only has to switch profiles and read hotkey presses:
                // wake at 4 Hz instead of 10 Hz.
                match this.update_in(cx, |this, window, cx| {
                    this.tick(n, window, cx);
                    this.hidden
                }) {
                    Ok(hidden) => ms = if hidden { 250 } else { 100 },
                    Err(_) => break,
                }
            }
        })
        .detach();
    }

    /// Switches to the profile assigned to the game that just got focus (or the default profile).
    /// Runs from the ticker, so it works while the window is hidden in the tray. Returns whether
    /// the target changed.
    pub fn auto_switch(&mut self, exe: String, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if exe == self.last_target_exe {
            return false;
        }
        self.last_target_exe = exe.clone();
        if self.settings.auto_switch_profiles && !exe.is_empty() {
            let found = self.profiles.iter().position(|p| p.games.iter().any(|g| g == &exe));
            let fallback = self
                .settings
                .default_profile
                .as_ref()
                .and_then(|id| self.profiles.iter().position(|p| &p.id == id));
            if let Some(i) = found.or(fallback) {
                if i != self.active {
                    let name = self.profiles[i].name.clone();
                    self.switch_profile(i, window, cx);
                    self.notify(format!("Switched to \"{name}\" for {exe}"));
                }
            }
        }
        true
    }

    fn tick(&mut self, n: u64, window: &mut Window, cx: &mut Context<Self>) {
        let mut redraw = false;
        match self.data_mode {
            DataMode::Simulated if self.hidden => {}
            DataMode::Simulated => {
                self.sim.step(&mut self.sim_tel, 0.1);
                redraw = true;
            }
            DataMode::Live => {
                let seq = self.shared.telemetry.read().seq;
                if seq != self.last_seq {
                    self.last_seq = seq;
                    redraw = true;
                }
            }
        }
        if redraw && self.drag.is_none() && !self.hidden {
            self.relayout();
        }
        // Profile auto-switching when the tracked game changes.
        // Compare without allocating; only a real change builds the lower-case name.
        let changed = !self.shared.status.read().target_exe.eq_ignore_ascii_case(&self.last_target_exe);
        if changed {
            let exe = self.shared.status.read().target_exe.to_lowercase();
            if self.auto_switch(exe, window, cx) {
                redraw = true;
            }
        }
        // A window that stays hidden gives back its pages (they come back on demand).
        if self.hidden {
            let since = *self.hidden_since.get_or_insert_with(Instant::now);
            if !self.trimmed && since.elapsed().as_secs() >= 5 {
                self.trimmed = true;
                framekit_native::util::trim_working_set();
            }
        } else {
            self.hidden_since = None;
            self.trimmed = false;
        }
        let presses = self.shared.hotkey_presses.load(std::sync::atomic::Ordering::Relaxed);
        if presses != self.last_hotkey_presses {
            self.last_hotkey_presses = presses;
            redraw = true;
        }
        if self.poll_record_hotkey(cx) {
            redraw = true;
        }
        // The toolbar timer while recording.
        if n.is_multiple_of(5) && self.is_recording() {
            redraw = true;
        }
        if let Some(t) = &self.toast {
            if t.at.elapsed().as_secs_f32() > if t.error { 6.0 } else { 3.0 } {
                self.toast = None;
                redraw = true;
            }
        }
        // Autosave one second after the last change.
        if self.dirty_profile.is_some_and(|t| t.elapsed().as_millis() > 1000) {
            self.flush_profile();
        }
        if n.is_multiple_of(10) {
            self.flush_settings();
            if self.modal.is_some() {
                redraw = true;
            }
        }
        if self.popover.as_ref().is_some_and(|p| p.kind == PopKind::Target) && n.is_multiple_of(20) {
            self.refresh_targets();
            redraw = true;
        }
        if redraw && !self.hidden {
            cx.notify();
        }
    }
}

pub fn dirs_documents() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|p| std::path::PathBuf::from(p).join("Documents"))
        .filter(|p| p.exists())
        .unwrap_or_else(std::env::temp_dir)
}

pub fn sanitize_file(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

/// Progress of the update check, for the version line under the logo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UpdState {
    Unchecked,
    Checking,
    Latest,
    Failed,
}
