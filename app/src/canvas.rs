//! The interactive canvas: paints the overlay exactly as the game will show it (same
//! layout engine and display list as the native renderer) and handles selection,
//! dragging, resizing, snapping, marquee selection, zoom and pan.

use framekit_core::display;
use framekit_core::layout::{Rect, Resolver};
use framekit_core::model::{LayoutMode, NodeId, SizeMode};
use framekit_core::ops;
use framekit_core::presets::{Primitive, Smart};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::editor::{DataMode, Drag, Editor, Guide, Handle, PopKind, Popover};
use crate::paint::{paint_list, View};
use crate::theme::{hsla, Pal, MONO};

#[derive(Clone, Copy, Debug)]
pub enum PaletteItem {
    Primitive(Primitive),
    Smart(Smart),
}

pub struct DragPreview {
    pub label: SharedString,
    pub pal: Pal,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.pal;
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(4.))
            .bg(p.raised)
            .border_1()
            .border_color(p.accent)
            .text_size(px(12.))
            .text_color(p.text)
            .child(self.label.clone())
    }
}

const HANDLE: f32 = 7.0;
const SNAP_PX: f32 = 6.0;

/// Zoom and pan that center a `dw` x `dh` document in a canvas of `size`, with a margin.
/// None while the canvas is too small to fit into (e.g. before the first layout).
pub(crate) fn fit_view(size: Size<Pixels>, dw: f32, dh: f32) -> Option<(f32, (f32, f32))> {
    let (bw, bh) = (f32::from(size.width), f32::from(size.height));
    if bw < 50.0 || bh < 50.0 || dw <= 0.0 || dh <= 0.0 {
        return None;
    }
    let z = ((bw - 80.0) / dw).min((bh - 80.0) / dh).clamp(0.05, 4.0);
    Some((z, ((bw - dw * z) / 2.0, (bh - dh * z) / 2.0)))
}

impl Editor {
    pub fn view(&self) -> View {
        let b = self.canvas_bounds.get();
        View {
            origin: point(b.origin.x + px(self.pan.0), b.origin.y + px(self.pan.1)),
            zoom: self.zoom,
        }
    }

    /// Fits the document into the canvas, and keeps it fitted while the canvas resizes
    /// (window maximized, fullscreen, preview toggled) until the user zooms or pans.
    pub fn fit(&mut self) {
        let b = self.canvas_bounds.get();
        if let Some((z, pan)) = fit_view(b.size, self.doc().width, self.doc().height) {
            self.zoom = z;
            self.pan = pan;
            self.fit_pending = false;
        }
        self.auto_fit = true;
    }

    /// The user took control of the view: stop refitting it when the canvas resizes.
    pub fn manual_view(&mut self) {
        self.auto_fit = false;
        self.fit_pending = false;
    }

    pub fn zoom_at(&mut self, factor: f32, at: Point<Pixels>) {
        self.manual_view();
        let v = self.view();
        let (dx, dy) = v.to_doc(at);
        let z = (self.zoom * factor).clamp(0.05, 8.0);
        let b = self.canvas_bounds.get();
        self.pan.0 = f32::from(at.x) - f32::from(b.origin.x) - dx * z;
        self.pan.1 = f32::from(at.y) - f32::from(b.origin.y) - dy * z;
        self.zoom = z;
    }

    /// Front-most visible node under a document point.
    fn hit_deepest(&self, x: f32, y: f32) -> Option<NodeId> {
        let walk = self.doc().walk();
        walk.iter()
            .rev()
            .map(|(id, _)| *id)
            .find(|id| self.layout.is_visible(*id) && !self.doc().is_locked(*id) && self.layout.rect(*id).is_some_and(|r| r.contains(x, y)))
    }

    /// Ancestor chain from the top level down to `id`.
    fn chain(&self, id: NodeId) -> Vec<NodeId> {
        let mut v = vec![id];
        let mut cur = id;
        while let Some(p) = self.doc().parent_of(cur) {
            v.push(p);
            cur = p;
        }
        v.reverse();
        v
    }

    /// Figma-style selection target: the ancestor of the hit node that sits one level
    /// below the current selection's parent (or the top level).
    fn pick_target(&self, deepest: NodeId, deep: bool) -> NodeId {
        if deep {
            return deepest;
        }
        let chain = self.chain(deepest);
        let scope: Vec<Option<NodeId>> = self.selection.iter().map(|s| self.doc().parent_of(*s)).collect();
        // If the hit is inside a selected node's subtree, go one level deeper (double-click handled separately).
        for (i, id) in chain.iter().enumerate() {
            let parent = if i == 0 { None } else { Some(chain[i - 1]) };
            if scope.contains(&parent) || i == 0 && scope.is_empty() {
                return *id;
            }
        }
        chain[0]
    }

    /// The selected nodes that can be resized together, with their rects (outermost only,
    /// locked ones skipped).
    pub(crate) fn resizable(&self) -> Vec<(NodeId, Rect)> {
        let doc = self.doc();
        if self.selection.iter().any(|id| doc.is_locked(*id)) {
            return Vec::new();
        }
        ops::top_level(doc, &self.selection)
            .into_iter()
            .filter_map(|id| self.layout.rect(id).map(|r| (id, r)))
            .collect()
    }

    fn handle_at(&self, pos: Point<Pixels>) -> Option<Handle> {
        let items = self.resizable();
        let r = items.iter().map(|i| i.1).reduce(|a, b| a.union(&b))?;
        let v = self.view();
        let b = v.rect(r);
        let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (x1, y1) = (x0 + f32::from(b.size.width), y0 + f32::from(b.size.height));
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (px_, py_) = (f32::from(pos.x), f32::from(pos.y));
        let near = |x: f32, y: f32| (px_ - x).abs() <= HANDLE && (py_ - y).abs() <= HANDLE;
        let hs = [
            (x0, y0, Handle::NW),
            (x1, y0, Handle::NE),
            (x0, y1, Handle::SW),
            (x1, y1, Handle::SE),
            (mx, y0, Handle::N),
            (mx, y1, Handle::S),
            (x0, my, Handle::W),
            (x1, my, Handle::E),
        ];
        hs.iter().find(|h| near(h.0, h.1)).map(|h| h.2)
    }

    pub fn canvas_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.popover = None;
        let v = self.view();
        let (x, y) = v.to_doc(ev.position);
        if self.space_down || ev.button == MouseButton::Middle {
            self.drag = Some(Drag::Pan {
                start: ev.position,
                pan: self.pan,
            });
            return;
        }
        if self.preview {
            return;
        }
        if let Some(handle) = self.handle_at(ev.position) {
            let items = self.resizable();
            let orig = items.iter().map(|i| i.1).reduce(|a, b| a.union(&b)).unwrap_or_default();
            self.drag = Some(Drag::Resize {
                items,
                handle,
                start: (x, y),
                orig,
                snapshot: self.doc().clone(),
                scale: self.settings.scale_content != ev.modifiers.control,
            });
            self.drag_layout = Some(self.layout.clone());
            return;
        }
        let deep = ev.modifiers.control;
        let hit = self.hit_deepest(x, y);
        match hit {
            Some(deepest) => {
                let mut target = self.pick_target(deepest, deep);
                // Double-click enters a group.
                if ev.click_count >= 2 {
                    if let Some(sel) = self.selection.first().copied() {
                        let chain = self.chain(deepest);
                        if let Some(i) = chain.iter().position(|c| *c == sel) {
                            if i + 1 < chain.len() {
                                target = chain[i + 1];
                            }
                        }
                    }
                }
                if ev.modifiers.shift {
                    let mut s = self.selection.clone();
                    if let Some(i) = s.iter().position(|x| *x == target) {
                        s.remove(i);
                    } else {
                        s.push(target);
                    }
                    self.select(s, window, cx);
                    return;
                }
                if !self.selection.contains(&target) {
                    self.select(vec![target], window, cx);
                }
                let doc = self.doc();
                let reorder = (self.selection.len() == 1 && !ops::is_free(doc, target)).then_some(target);
                let originals: Vec<(NodeId, Rect)> = ops::top_level(doc, &self.selection)
                    .into_iter()
                    .filter(|id| ops::is_free(doc, *id) && !doc.is_locked(*id))
                    .filter_map(|id| self.layout.rect(id).map(|r| (id, r)))
                    .collect();
                self.drag = Some(Drag::Move {
                    start: (x, y),
                    originals,
                    snapshot: self.doc().clone(),
                    moved: false,
                    reorder,
                });
                self.drag_layout = Some(self.layout.clone());
            }
            None => {
                let base = if ev.modifiers.shift { self.selection.clone() } else { Vec::new() };
                if !ev.modifiers.shift {
                    self.select(Vec::new(), window, cx);
                }
                self.drag = Some(Drag::Marquee {
                    start: (x, y),
                    current: (x, y),
                    base,
                });
            }
        }
        cx.notify();
    }

    pub fn canvas_right_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (x, y) = self.view().to_doc(ev.position);
        if let Some(deepest) = self.hit_deepest(x, y) {
            let t = self.pick_target(deepest, ev.modifiers.control);
            if !self.selection.contains(&t) {
                self.select(vec![t], window, cx);
            }
        }
        self.popover = Some(Popover {
            kind: PopKind::Context,
            at: ev.position,
        });
        cx.notify();
    }

    fn snap_candidates(&self, exclude: &[NodeId]) -> (Vec<f32>, Vec<f32>) {
        let d = self.doc();
        let mut xs = vec![0.0, d.width / 2.0, d.width];
        let mut ys = vec![0.0, d.height / 2.0, d.height];
        for (id, _) in d.walk() {
            if exclude.iter().any(|e| d.is_descendant(id, *e)) || !self.layout.is_visible(id) {
                continue;
            }
            if let Some(r) = self.drag_layout.as_ref().and_then(|l| l.rect(id)) {
                xs.extend([r.x, r.x + r.w / 2.0, r.right()]);
                ys.extend([r.y, r.y + r.h / 2.0, r.bottom()]);
            }
        }
        (xs, ys)
    }

    pub fn drag_move(&mut self, pos: Point<Pixels>, mods: Modifiers, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.clone() else { return };
        let v = self.view();
        let (x, y) = v.to_doc(pos);
        let screen = (self.doc().width, self.doc().height);
        let grid = self.settings.snap_to_grid.then_some(self.settings.grid_size);
        match drag {
            Drag::Pan { start, pan } => {
                self.manual_view();
                self.pan = (pan.0 + f32::from(pos.x - start.x), pan.1 + f32::from(pos.y - start.y));
            }
            Drag::Marquee { start, base, .. } => {
                let r = Rect::new(start.0.min(x), start.1.min(y), (x - start.0).abs(), (y - start.1).abs());
                let mut sel = base.clone();
                for id in self.doc().roots.clone() {
                    if self.layout.is_visible(id) && !self.doc().is_locked(id) && self.layout.rect(id).is_some_and(|nr| nr.intersects(&r)) && !sel.contains(&id)
                    {
                        sel.push(id);
                    }
                }
                self.selection = sel;
                self.drag = Some(Drag::Marquee { start, current: (x, y), base });
            }
            Drag::Move {
                start,
                originals,
                snapshot,
                reorder,
                ..
            } => {
                let (mut dx, mut dy) = (x - start.0, y - start.1);
                if mods.shift {
                    if dx.abs() > dy.abs() {
                        dy = 0.0;
                    } else {
                        dx = 0.0;
                    }
                }
                if let Some(id) = reorder {
                    self.reorder_target = self.reorder_index(id, x, y);
                    self.drag = Some(Drag::Move {
                        start,
                        originals,
                        snapshot,
                        moved: true,
                        reorder,
                    });
                    cx.notify();
                    return;
                }
                if originals.is_empty() {
                    return;
                }
                let bbox = originals.iter().map(|o| o.1).reduce(|a, b| a.union(&b)).unwrap_or_default();
                let moved_box = Rect::new(bbox.x + dx, bbox.y + dy, bbox.w, bbox.h);
                let ids: Vec<NodeId> = originals.iter().map(|o| o.0).collect();
                let (xs, ys) = self.snap_candidates(&ids);
                let th = SNAP_PX / self.zoom;
                self.guides.clear();
                let best = |cands: &[f32], edges: [f32; 3]| -> Option<(f32, f32)> {
                    let mut best: Option<(f32, f32)> = None;
                    for c in cands {
                        for e in edges {
                            let d = c - e;
                            if d.abs() <= th && best.is_none_or(|b| d.abs() < b.0.abs()) {
                                best = Some((d, *c));
                            }
                        }
                    }
                    best
                };
                if !mods.alt {
                    match best(&xs, [moved_box.x, moved_box.x + moved_box.w / 2.0, moved_box.right()]) {
                        Some((d, line)) => {
                            dx += d;
                            self.guides.push(Guide::V(line));
                        }
                        None => {
                            if let Some(g) = grid {
                                dx += (moved_box.x / g).round() * g - moved_box.x;
                            }
                        }
                    }
                    match best(&ys, [moved_box.y, moved_box.y + moved_box.h / 2.0, moved_box.bottom()]) {
                        Some((d, line)) => {
                            dy += d;
                            self.guides.push(Guide::H(line));
                        }
                        None => {
                            if let Some(g) = grid {
                                dy += (moved_box.y / g).round() * g - moved_box.y;
                            }
                        }
                    }
                }
                let lay = self.drag_layout.clone().unwrap_or_default();
                let mut doc = snapshot.clone();
                for (id, r) in &originals {
                    ops::set_rect(&mut doc, &lay, *id, Rect::new(r.x + dx, r.y + dy, r.w, r.h), screen);
                }
                *self.doc_mut() = doc;
                self.drag = Some(Drag::Move {
                    start,
                    originals,
                    snapshot,
                    moved: dx.abs() > 0.0 || dy.abs() > 0.0,
                    reorder,
                });
                self.relayout();
                self.publish_doc();
            }
            Drag::Resize {
                items,
                handle,
                start,
                orig,
                snapshot,
                ..
            } => {
                // Ctrl inverts the scale-content setting for this drag.
                let scale = self.settings.scale_content != mods.control;
                let (dx, dy) = (x - start.0, y - start.1);
                let (mut l, mut t, mut r, mut b) = (orig.x, orig.y, orig.right(), orig.bottom());
                let (hx, hy) = match handle {
                    Handle::N => (0, -1),
                    Handle::S => (0, 1),
                    Handle::E => (1, 0),
                    Handle::W => (-1, 0),
                    Handle::NE => (1, -1),
                    Handle::NW => (-1, -1),
                    Handle::SE => (1, 1),
                    Handle::SW => (-1, 1),
                };
                let snap = |v: f32| if scale { v } else { grid.map(|g| (v / g).round() * g).unwrap_or(v) };
                if hx < 0 {
                    l = snap(l + dx).min(r - 1.0);
                }
                if hx > 0 {
                    r = snap(r + dx).max(l + 1.0);
                }
                if hy < 0 {
                    t = snap(t + dy).min(b - 1.0);
                }
                if hy > 0 {
                    b = snap(b + dy).max(t + 1.0);
                }
                let mut factor = None;
                if scale && orig.w > 0.0 && orig.h > 0.0 {
                    // Uniform scale. Edge handles follow their axis; corners project the new size
                    // onto the box diagonal. The opposite edge (or corner) stays put, edge handles
                    // keep the cross axis centered.
                    let (nw, nh) = (r - l, b - t);
                    let f = match (hx, hy) {
                        (0, _) => nh / orig.h,
                        (_, 0) => nw / orig.w,
                        _ => (nw * orig.w + nh * orig.h) / (orig.w * orig.w + orig.h * orig.h),
                    }
                    .max(0.05);
                    let (w, h) = (orig.w * f, orig.h * f);
                    (l, r) = match hx {
                        -1 => (orig.right() - w, orig.right()),
                        1 => (orig.x, orig.x + w),
                        _ => (orig.x + (orig.w - w) / 2.0, orig.x + (orig.w + w) / 2.0),
                    };
                    (t, b) = match hy {
                        -1 => (orig.bottom() - h, orig.bottom()),
                        1 => (orig.y, orig.y + h),
                        _ => (orig.y + (orig.h - h) / 2.0, orig.y + (orig.h + h) / 2.0),
                    };
                    factor = Some(f);
                } else if mods.shift && hx != 0 && hy != 0 && orig.h > 0.0 {
                    let aspect = orig.w / orig.h;
                    let w = r - l;
                    let h = w / aspect;
                    if hy < 0 {
                        t = b - h;
                    } else {
                        b = t + h;
                    }
                }
                let nb = Rect::new(l, t, r - l, b - t);
                // Maps a rect from the original selection box into the new one.
                let map = |o: Rect| {
                    let sx = if orig.w > 0.0 { nb.w / orig.w } else { 1.0 };
                    let sy = if orig.h > 0.0 { nb.h / orig.h } else { 1.0 };
                    Rect::new(nb.x + (o.x - orig.x) * sx, nb.y + (o.y - orig.y) * sy, o.w * sx, o.h * sy)
                };
                let lay = self.drag_layout.clone().unwrap_or_default();
                let mut doc = snapshot.clone();
                for (id, o) in &items {
                    let id = *id;
                    let nr = map(*o);
                    match factor {
                        Some(f) => ops::scale_content(&mut doc, id, f),
                        None => {
                            // Plain resize: the dragged axes get a fixed size.
                            if let Some(n) = doc.node_mut(id) {
                                if hx != 0 {
                                    n.frame.width = SizeMode::Fixed;
                                }
                                if hy != 0 {
                                    n.frame.height = SizeMode::Fixed;
                                }
                            }
                        }
                    }
                    if ops::is_free(&doc, id) {
                        ops::set_rect(&mut doc, &lay, id, nr, screen);
                    } else if let Some(n) = doc.node_mut(id) {
                        if n.frame.width == SizeMode::Fixed {
                            n.frame.w = nr.w.round().max(1.0);
                        }
                        if n.frame.height == SizeMode::Fixed {
                            n.frame.h = nr.h.round().max(1.0);
                        }
                    }
                }
                *self.doc_mut() = doc;
                self.drag = Some(Drag::Resize {
                    items,
                    handle,
                    start,
                    orig,
                    snapshot,
                    scale,
                });
                self.relayout();
                self.publish_doc();
            }
            Drag::Layer { .. } => {}
        }
        cx.notify();
    }

    /// Index among auto-layout siblings where `id` would be dropped.
    fn reorder_index(&self, id: NodeId, x: f32, y: f32) -> Option<(NodeId, usize)> {
        let parent = self.doc().parent_of(id)?;
        let pn = self.doc().node(parent)?;
        let row = pn.container()?.mode == LayoutMode::Row;
        let mut idx = 0;
        for (i, c) in pn.children.iter().enumerate() {
            if let Some(r) = self.layout.rect(*c) {
                let mid = if row { r.x + r.w / 2.0 } else { r.y + r.h / 2.0 };
                if (if row { x } else { y }) > mid {
                    idx = i + 1;
                }
            }
        }
        Some((parent, idx))
    }

    pub fn drag_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else { return };
        self.guides.clear();
        match drag {
            Drag::Move { snapshot, moved, reorder, .. } => {
                if let (Some(id), Some((parent, idx))) = (reorder, self.reorder_target.take()) {
                    if moved {
                        self.edit(cx, |d, lay| ops::reparent(d, Some(lay), id, Some(parent), idx));
                    }
                } else if moved {
                    self.push_undo(snapshot);
                    self.after_change(cx);
                }
            }
            Drag::Resize { snapshot, .. } => {
                if snapshot != *self.doc() {
                    self.push_undo(snapshot);
                    self.after_change(cx);
                }
            }
            Drag::Layer { .. } => {}
            Drag::Marquee { .. } => {
                self.sync_inputs(window, cx);
            }
            Drag::Pan { .. } => {}
        }
        self.drag_layout = None;
        self.reorder_target = None;
        self.sync_inputs(window, cx);
        cx.notify();
    }

    pub fn canvas_scroll(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let d = ev.delta.pixel_delta(px(20.));
        if ev.modifiers.control {
            let f = (1.0 + f32::from(d.y) * 0.0025).clamp(0.5, 2.0);
            self.zoom_at(f, ev.position);
        } else if ev.modifiers.shift {
            self.manual_view();
            self.pan.0 += f32::from(d.y);
        } else {
            self.manual_view();
            self.pan.0 += f32::from(d.x);
            self.pan.1 += f32::from(d.y);
        }
        cx.notify();
    }

    pub fn render_canvas(&mut self, p: Pal, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.fit_pending {
            self.fit();
        }
        let mut doc = self.doc().clone();
        // Hovering a style in the Overlay style menu previews it here (colors only, nothing is changed).
        if matches!(
            self.popover,
            Some(Popover {
                kind: PopKind::OverlayStyle,
                ..
            })
        ) {
            if let Some(style) = self.style_preview {
                framekit_core::styles::apply_style(&mut doc, style);
            }
        } else {
            self.style_preview = None;
        }
        let lay = self.layout.clone();
        let dl = match self.data_mode {
            DataMode::Live => {
                let tel = self.shared.telemetry.read();
                display::build(
                    &doc,
                    &lay,
                    Resolver {
                        metrics: &*tel,
                        exprs: &mut self.exprs,
                    },
                )
            }
            DataMode::Simulated => display::build(
                &doc,
                &lay,
                Resolver {
                    metrics: &self.sim_tel,
                    exprs: &mut self.exprs,
                },
            ),
        };
        let images = self.images.clone();
        let bounds_cell = self.canvas_bounds.clone();
        let (pan, zoom) = (self.pan, self.zoom);
        let auto_fit = self.auto_fit || self.fit_pending;
        let preview = self.preview;
        let sel_rects: Vec<(Rect, bool)> = self
            .selection
            .iter()
            .filter_map(|id| lay.rect(*id).map(|r| (r, self.doc().is_locked(*id))))
            .collect();
        // Resize handles around the whole selection (one node or several).
        let resize_box = self.resizable().into_iter().map(|i| i.1).reduce(|a, b| a.union(&b));
        let scale_mode = match &self.drag {
            Some(Drag::Resize { scale, .. }) => *scale,
            _ => self.settings.scale_content,
        };
        let badge = resize_box.map(|r| match &self.drag {
            Some(Drag::Resize { orig, scale: true, .. }) if orig.w > 0.0 => {
                format!("{:.0} %  ·  {} × {}", r.w / orig.w * 100.0, r.w.round(), r.h.round())
            }
            _ => format!("{} × {}", r.w.round(), r.h.round()),
        });
        let hover = self.hover.filter(|h| !self.selection.contains(h)).and_then(|h| lay.rect(h));
        let guides = self.guides.clone();
        let marquee = match &self.drag {
            Some(Drag::Marquee { start, current, .. }) => Some(Rect::new(
                start.0.min(current.0),
                start.1.min(current.1),
                (current.0 - start.0).abs(),
                (current.1 - start.1).abs(),
            )),
            _ => None,
        };
        let reorder_line = self.reorder_target.and_then(|(parent, idx)| {
            let pn = self.doc().node(parent)?;
            let row = pn.container()?.mode == LayoutMode::Row;
            let pr = lay.rect(parent)?;
            let kids: Vec<Rect> = pn.children.iter().filter_map(|c| lay.rect(*c)).collect();
            let pos = if idx < kids.len() {
                if row {
                    kids[idx].x
                } else {
                    kids[idx].y
                }
            } else if let Some(last) = kids.last() {
                if row {
                    last.right()
                } else {
                    last.bottom()
                }
            } else if row {
                pr.x
            } else {
                pr.y
            };
            Some(if row {
                (true, pos, pr.y, pr.bottom())
            } else {
                (false, pos, pr.x, pr.right())
            })
        });
        let show_grid = self.settings.show_grid && !preview;
        let grid = self.settings.grid_size;
        let reference = doc
            .reference_image
            .clone()
            .filter(|_| self.settings.show_reference)
            .and_then(|r| images.get(&r).cloned().flatten());
        let dragging = self.drag.is_some();
        let entity = cx.entity().downgrade();
        let (dw, dh) = (doc.width, doc.height);

        let view_entity = entity.clone();
        let cnv = canvas(
            // Settle the view from this frame's real canvas bounds. The pan/zoom captured
            // during render were computed against the previous frame's size, which is stale
            // on the first frames after startup and whenever the window is resized,
            // maximized or made fullscreen.
            move |bounds, _, cx| {
                let old = bounds_cell.replace(bounds).size;
                let fitted = if auto_fit { fit_view(bounds.size, dw, dh) } else { None };
                let (new_zoom, new_pan) = match fitted {
                    Some(v) => v,
                    // Both sizes must be usable, so a collapse to 0 (minimized) and the
                    // restore are both skipped and the view comes back unchanged.
                    None if !auto_fit && old != bounds.size && old.width.min(old.height) >= px(50.) && bounds.size.width.min(bounds.size.height) >= px(50.) => {
                        // Manual view: keep the same document point in the middle of the canvas.
                        let dx = f32::from(bounds.size.width - old.width) / 2.0;
                        let dy = f32::from(bounds.size.height - old.height) / 2.0;
                        (zoom, (pan.0 + dx, pan.1 + dy))
                    }
                    None => (zoom, pan),
                };
                let moved = (new_zoom - zoom).abs() > 1e-4 || (new_pan.0 - pan.0).abs() > 0.01 || (new_pan.1 - pan.1).abs() > 0.01;
                if moved || fitted.is_some() {
                    // Keep the editor (hit testing, zoom label) in step with what is painted.
                    let _ = view_entity.update(cx, |e, _| {
                        e.zoom = new_zoom;
                        e.pan = new_pan;
                        if fitted.is_some() {
                            e.fit_pending = false;
                        }
                    });
                }
                if moved {
                    // Re-render the rest of the UI (zoom %) once this frame is done. Only when
                    // something changed, so a settled view does not redraw forever.
                    let ent = view_entity.clone();
                    cx.defer(move |cx| {
                        let _ = ent.update(cx, |_, cx| cx.notify());
                    });
                }
                (new_pan, new_zoom)
            },
            move |bounds, (pan, zoom), window, cx| {
                let v = View {
                    origin: point(bounds.origin.x + px(pan.0), bounds.origin.y + px(pan.1)),
                    zoom,
                };
                let doc_rect = v.rect(Rect::new(0.0, 0.0, dw, dh));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    window.paint_quad(fill(doc_rect, p.doc));
                    if let Some(img) = &reference {
                        let _ = window.paint_image(doc_rect, doc_rect, Corners::default(), img.clone(), 0, false);
                        window.paint_quad(fill(doc_rect, p.doc.opacity(0.35)));
                    }
                    if show_grid && grid * zoom >= 6.0 {
                        let line = p.border.opacity(0.45);
                        let major = p.border_strong.opacity(0.6);
                        let mut gx = 0.0;
                        let mut k = 0;
                        while gx <= dw {
                            let a = v.pt(gx, 0.0);
                            window.paint_quad(fill(
                                Bounds {
                                    origin: a,
                                    size: size(px(1.), doc_rect.size.height),
                                },
                                if k % 8 == 0 { major } else { line },
                            ));
                            gx += grid;
                            k += 1;
                        }
                        let mut gy = 0.0;
                        k = 0;
                        while gy <= dh {
                            let a = v.pt(0.0, gy);
                            window.paint_quad(fill(
                                Bounds {
                                    origin: a,
                                    size: size(doc_rect.size.width, px(1.)),
                                },
                                if k % 8 == 0 { major } else { line },
                            ));
                            gy += grid;
                            k += 1;
                        }
                    }
                    window.with_content_mask(Some(ContentMask { bounds: doc_rect }), |window| {
                        paint_list(&dl, v, &images, window, cx);
                    });
                    window.paint_quad(outline(doc_rect, p.border_strong, BorderStyle::Solid));
                    if !preview {
                        if let Some(h) = hover {
                            window.paint_quad(outline(v.rect(h), p.accent.opacity(0.6), BorderStyle::Solid));
                        }
                        for (r, locked) in &sel_rects {
                            window.paint_quad(outline(v.rect(*r), if *locked { p.dim } else { p.accent }, BorderStyle::Solid));
                        }
                        if let (Some(r), Some(label)) = (resize_box, badge.clone()) {
                            {
                                let b = v.rect(r);
                                if sel_rects.len() > 1 {
                                    window.paint_quad(outline(b, p.accent.opacity(0.7), BorderStyle::Dashed));
                                }
                                let (x0, y0) = (b.origin.x, b.origin.y);
                                let (x1, y1) = (x0 + b.size.width, y0 + b.size.height);
                                let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
                                for (hx, hy) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1), (mx, y0), (mx, y1), (x0, my), (x1, my)] {
                                    let hb = Bounds {
                                        origin: point(hx - px(3.5), hy - px(3.5)),
                                        size: size(px(7.), px(7.)),
                                    };
                                    // Scale mode: filled handles, so the mode is visible before dragging.
                                    let (bg, fg) = if scale_mode { (p.accent, white()) } else { (white(), p.accent) };
                                    window.paint_quad(quad(hb, px(1.), bg, px(1.), fg, BorderStyle::Solid));
                                }
                                // Size badge under the selection.
                                let label: SharedString = label.into();
                                let run = TextRun {
                                    len: label.len(),
                                    font: font(MONO),
                                    color: p.accent_text,
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                };
                                let shaped = window.text_system().shape_line(label, px(10.), &[run], None);
                                let w = shaped.width + px(10.);
                                let bb = Bounds {
                                    origin: point(mx - w / 2.0, y1 + px(6.)),
                                    size: size(w, px(16.)),
                                };
                                window.paint_quad(quad(bb, px(3.), p.accent, px(0.), transparent_black(), BorderStyle::Solid));
                                let _ = shaped.paint(point(bb.origin.x + px(5.), bb.origin.y + px(1.)), px(14.), TextAlign::Left, None, window, cx);
                            }
                        }
                        for g in &guides {
                            match g {
                                Guide::V(x) => window.paint_quad(fill(
                                    Bounds {
                                        origin: point(v.pt(*x, 0.0).x, bounds.origin.y),
                                        size: size(px(1.), bounds.size.height),
                                    },
                                    p.guide,
                                )),
                                Guide::H(y) => window.paint_quad(fill(
                                    Bounds {
                                        origin: point(bounds.origin.x, v.pt(0.0, *y).y),
                                        size: size(bounds.size.width, px(1.)),
                                    },
                                    p.guide,
                                )),
                            }
                        }
                        if let Some(m) = marquee {
                            window.paint_quad(quad(v.rect(m), px(0.), p.accent.opacity(0.08), px(1.), p.accent, BorderStyle::Solid));
                        }
                        if let Some((row, pos, a, b)) = reorder_line {
                            let r = if row {
                                Rect::new(pos - 1.0, a, 2.0, b - a)
                            } else {
                                Rect::new(a, pos - 1.0, b - a, 2.0)
                            };
                            window.paint_quad(fill(v.rect(r), p.guide));
                        }
                    }
                });
                // While dragging, follow the mouse anywhere in the window.
                if dragging {
                    let e1 = entity.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                        if phase == DispatchPhase::Bubble {
                            let _ = e1.update(cx, |e, cx| e.drag_move(ev.position, ev.modifiers, cx));
                        }
                    });
                    let e2 = entity.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble {
                            let _ = e2.update(cx, |e, cx| e.drag_end(window, cx));
                        }
                    });
                }
            },
        )
        .size_full();

        let sim = self.data_mode == DataMode::Simulated;
        div()
            .id("canvas")
            .relative()
            .flex_1()
            .h_full()
            .min_w(px(0.))
            .overflow_hidden()
            .bg(p.canvas)
            .when(self.space_down, |d| d.cursor(CursorStyle::OpenHand))
            .on_mouse_down(MouseButton::Left, cx.listener(|e, ev: &MouseDownEvent, w, cx| e.canvas_mouse_down(ev, w, cx)))
            .on_mouse_down(MouseButton::Middle, cx.listener(|e, ev: &MouseDownEvent, w, cx| e.canvas_mouse_down(ev, w, cx)))
            .on_mouse_down(MouseButton::Right, cx.listener(|e, ev: &MouseDownEvent, w, cx| e.canvas_right_down(ev, w, cx)))
            .on_mouse_move(cx.listener(|e, ev: &MouseMoveEvent, _, cx| {
                if e.drag.is_none() && !e.preview {
                    let (x, y) = e.view().to_doc(ev.position);
                    let h = e.hit_deepest(x, y).map(|d| e.pick_target(d, ev.modifiers.control));
                    if h != e.hover {
                        e.hover = h;
                        cx.notify();
                    }
                }
            }))
            .on_scroll(cx.listener(|e, ev: &ScrollEvent, _, cx| e.canvas_scroll(ev, cx)))
            .on_drop(cx.listener(|e, item: &PaletteItem, window, cx| {
                let (x, y) = e.view().to_doc(window.mouse_position());
                let at = Some((x.round(), y.round()));
                match *item {
                    PaletteItem::Primitive(pr) => e.add_primitive(pr, at, window, cx),
                    PaletteItem::Smart(s) => e.add_smart(s, at, window, cx),
                }
            }))
            .child(cnv)
            .when(sim, |d| {
                d.child(
                    div().absolute().top(px(10.)).left_0().right_0().flex().justify_center().child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .bg(p.warn.opacity(0.16))
                            .border_1()
                            .border_color(p.warn.opacity(0.5))
                            .text_size(px(11.))
                            .text_color(p.warn)
                            .child("SIMULATED PREVIEW — values are generated for layout only, not measured"),
                    ),
                )
            })
            .when(preview, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(10.))
                        .right(px(10.))
                        .px(px(8.))
                        .py(px(3.))
                        .rounded(px(4.))
                        .bg(p.raised)
                        .text_size(px(11.))
                        .text_color(p.muted)
                        .child("Preview — press P or Esc to edit"),
                )
            })
            .into_any_element()
    }
}

#[allow(dead_code)]
fn _h(c: framekit_core::Color) -> Hsla {
    hsla(c)
}
