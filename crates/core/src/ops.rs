//! Structural edits on a [`Document`]: add, remove, duplicate, group, reorder, reparent.
//! The editor applies these and records document snapshots for undo/redo.

use std::collections::HashMap;

use crate::layout::{LayoutResult, Rect};
use crate::model::{Document, Frame, LayoutMode, Node, NodeId, NodeKind, SizeMode, Widget};

pub fn add_node(doc: &mut Document, parent: Option<NodeId>, index: Option<usize>, name: &str, kind: NodeKind, frame: Frame) -> NodeId {
    let id = doc.alloc_id();
    let node = Node {
        id,
        name: name.to_string(),
        kind,
        children: Vec::new(),
        frame,
        style: Default::default(),
        locked: false,
        hidden: false,
        visible_when: None,
    };
    doc.nodes.insert(id, node);
    let parent = parent.filter(|p| doc.node(*p).is_some_and(|n| n.is_container()));
    if let Some(sib) = doc.siblings_mut(parent) {
        let i = index.unwrap_or(sib.len()).min(sib.len());
        sib.insert(i, id);
    }
    id
}

/// Inserts a detached subtree (nodes keyed by their old ids, `root` among them), giving
/// every node a fresh id. Returns the new root id.
pub fn insert_subtree(doc: &mut Document, parent: Option<NodeId>, index: Option<usize>, nodes: &HashMap<NodeId, Node>, root: NodeId) -> Option<NodeId> {
    let mut map = HashMap::new();
    fn assign(doc: &mut Document, nodes: &HashMap<NodeId, Node>, id: NodeId, map: &mut HashMap<NodeId, NodeId>) {
        if map.contains_key(&id) || !nodes.contains_key(&id) {
            return;
        }
        let new = doc.alloc_id();
        map.insert(id, new);
        for c in &nodes[&id].children {
            assign(doc, nodes, *c, map);
        }
    }
    assign(doc, nodes, root, &mut map);
    for (old, new) in &map {
        let mut n = nodes[old].clone();
        n.id = *new;
        n.children = n.children.iter().filter_map(|c| map.get(c).copied()).collect();
        doc.nodes.insert(*new, n);
    }
    let new_root = *map.get(&root)?;
    let parent = parent.filter(|p| doc.node(*p).is_some_and(|n| n.is_container()));
    if let Some(sib) = doc.siblings_mut(parent) {
        let i = index.unwrap_or(sib.len()).min(sib.len());
        sib.insert(i, new_root);
    }
    Some(new_root)
}

/// Collects a subtree (for copy/duplicate/presets).
pub fn extract_subtree(doc: &Document, root: NodeId) -> HashMap<NodeId, Node> {
    let mut out = HashMap::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if let Some(n) = doc.node(id) {
            stack.extend(n.children.iter().copied());
            out.insert(id, n.clone());
        }
    }
    out
}

fn detach(doc: &mut Document, id: NodeId) -> Option<(Option<NodeId>, usize)> {
    let parent = doc.parent_of(id);
    let sib = doc.siblings_mut(parent)?;
    let i = sib.iter().position(|x| *x == id)?;
    sib.remove(i);
    Some((parent, i))
}

pub fn remove(doc: &mut Document, id: NodeId) {
    detach(doc, id);
    let mut stack = vec![id];
    while let Some(i) = stack.pop() {
        if let Some(n) = doc.nodes.remove(&i) {
            stack.extend(n.children);
        }
    }
}

/// Removes nodes that are not inside another removed node (avoids double work).
pub fn remove_many(doc: &mut Document, ids: &[NodeId]) {
    let tops = top_level(doc, ids);
    for id in tops {
        remove(doc, id);
    }
}

/// Filters a selection down to nodes whose ancestors are not also selected.
pub fn top_level(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    ids.iter()
        .copied()
        .filter(|id| doc.node(*id).is_some())
        .filter(|id| !ids.iter().any(|other| other != id && doc.is_descendant(*id, *other)))
        .collect()
}

/// Duplicates nodes next to the originals, offset by (dx, dy). Returns the new ids.
pub fn duplicate(doc: &mut Document, ids: &[NodeId], dx: f32, dy: f32) -> Vec<NodeId> {
    let mut out = Vec::new();
    for id in top_level(doc, ids) {
        let parent = doc.parent_of(id);
        let idx = doc.siblings(parent).iter().position(|x| *x == id).map(|i| i + 1);
        let sub = extract_subtree(doc, id);
        if let Some(new) = insert_subtree(doc, parent, idx, &sub, id) {
            if let Some(n) = doc.node_mut(new) {
                n.frame.x += dx;
                n.frame.y += dy;
                n.name = format!("{} copy", n.name);
            }
            out.push(new);
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reorder {
    Forward,
    Backward,
    ToFront,
    ToBack,
}

pub fn reorder(doc: &mut Document, id: NodeId, how: Reorder) {
    let parent = doc.parent_of(id);
    let Some(sib) = doc.siblings_mut(parent) else { return };
    let Some(i) = sib.iter().position(|x| *x == id) else { return };
    let last = sib.len() - 1;
    let j = match how {
        Reorder::Forward => (i + 1).min(last),
        Reorder::Backward => i.saturating_sub(1),
        Reorder::ToFront => last,
        Reorder::ToBack => 0,
    };
    let v = sib.remove(i);
    sib.insert(j, v);
}

/// Moves `id` into `new_parent` at `index`, keeping its on-screen position when the new
/// parent lays children out absolutely.
pub fn reparent(doc: &mut Document, layout: Option<&LayoutResult>, id: NodeId, new_parent: Option<NodeId>, index: usize) -> bool {
    if let Some(p) = new_parent {
        if doc.is_descendant(p, id) || !doc.node(p).is_some_and(|n| n.is_container()) {
            return false;
        }
    }
    let Some((old_parent, old_i)) = detach(doc, id) else { return false };
    let mut index = index;
    if old_parent == new_parent && old_i < index {
        index -= 1;
    }
    if let (Some(l), Some(r)) = (layout, layout.and_then(|l| l.rect(id))) {
        let origin = new_parent.and_then(|p| content_origin(doc, l, p)).unwrap_or((0.0, 0.0));
        if let Some(n) = doc.node_mut(id) {
            n.frame.anchor = crate::model::Anchor::TopLeft;
            n.frame.x = (r.x - origin.0).round();
            n.frame.y = (r.y - origin.1).round();
        }
    }
    if let Some(sib) = doc.siblings_mut(new_parent) {
        let i = index.min(sib.len());
        sib.insert(i, id);
    }
    true
}

fn content_origin(doc: &Document, l: &LayoutResult, id: NodeId) -> Option<(f32, f32)> {
    let r = l.rect(id)?;
    let p = doc.node(id)?.style.padding;
    Some((r.x + p.l, r.y + p.t))
}

/// Wraps the given siblings in a new absolute group sized to their bounds. Nodes from
/// different parents are moved into the first node's parent.
pub fn group(doc: &mut Document, layout: &LayoutResult, ids: &[NodeId]) -> Option<NodeId> {
    let ids = top_level(doc, ids);
    let first = *ids.first()?;
    let parent = doc.parent_of(first);
    let bounds = ids.iter().filter_map(|i| layout.rect(*i)).reduce(|a, b| a.union(&b))?;
    let index = doc.siblings(parent).iter().position(|x| *x == first).unwrap_or(0);
    let parent_origin = parent.and_then(|p| content_origin(doc, layout, p)).unwrap_or((0.0, 0.0));
    let parent_is_auto = parent
        .and_then(|p| doc.node(p))
        .and_then(|n| n.container())
        .is_some_and(|c| c.mode != LayoutMode::Absolute);
    let g = add_node(
        doc,
        parent,
        Some(index),
        "Group",
        NodeKind::Container(Default::default()),
        Frame {
            x: (bounds.x - parent_origin.0).round(),
            y: (bounds.y - parent_origin.1).round(),
            w: bounds.w,
            h: bounds.h,
            width: SizeMode::Hug,
            height: SizeMode::Hug,
            ..Default::default()
        },
    );
    let _ = parent_is_auto;
    // Keep paint order: sort by current walk order.
    let order: HashMap<NodeId, usize> = doc.walk().into_iter().enumerate().map(|(i, (id, _))| (id, i)).collect();
    let mut sorted = ids.clone();
    sorted.sort_by_key(|i| order.get(i).copied().unwrap_or(usize::MAX));
    for id in sorted {
        let r = layout.rect(id).unwrap_or_default();
        detach(doc, id);
        if let Some(n) = doc.node_mut(id) {
            n.frame.anchor = crate::model::Anchor::TopLeft;
            n.frame.x = (r.x - bounds.x).round();
            n.frame.y = (r.y - bounds.y).round();
        }
        if let Some(gn) = doc.node_mut(g) {
            gn.children.push(id);
        }
    }
    Some(g)
}

/// Replaces a container by its children, keeping their on-screen positions.
pub fn ungroup(doc: &mut Document, layout: &LayoutResult, id: NodeId) -> Vec<NodeId> {
    let Some(node) = doc.node(id) else { return Vec::new() };
    if !node.is_container() {
        return Vec::new();
    }
    let kids = node.children.clone();
    let parent = doc.parent_of(id);
    let parent_origin = parent.and_then(|p| content_origin(doc, layout, p)).unwrap_or((0.0, 0.0));
    let Some((_, idx)) = detach(doc, id) else { return Vec::new() };
    for (k, kid) in kids.iter().enumerate() {
        if let Some(r) = layout.rect(*kid) {
            if let Some(n) = doc.node_mut(*kid) {
                n.frame.anchor = crate::model::Anchor::TopLeft;
                n.frame.x = (r.x - parent_origin.0).round();
                n.frame.y = (r.y - parent_origin.1).round();
                if n.frame.width == SizeMode::Fill {
                    n.frame.width = SizeMode::Fixed;
                    n.frame.w = r.w;
                }
                if n.frame.height == SizeMode::Fill {
                    n.frame.height = SizeMode::Fixed;
                    n.frame.h = r.h;
                }
            }
        }
        if let Some(sib) = doc.siblings_mut(parent) {
            let i = (idx + k).min(sib.len());
            sib.insert(i, *kid);
        }
    }
    doc.nodes.remove(&id);
    kids
}

/// Converts a screen-space rectangle back into the node's frame (respecting its anchor
/// and parent), used after dragging or resizing on the canvas.
pub fn set_rect(doc: &mut Document, layout: &LayoutResult, id: NodeId, r: Rect, screen: (f32, f32)) {
    let parent = doc.parent_of(id);
    let parent_box = match parent {
        Some(p) => {
            let Some(pr) = layout.rect(p) else { return };
            let pad = doc.node(p).map(|n| n.style.padding).unwrap_or_default();
            pr.inset(pad.l, pad.t, pad.r, pad.b)
        }
        None => Rect::new(0.0, 0.0, screen.0, screen.1),
    };
    let Some(n) = doc.node_mut(id) else { return };
    let (ax, ay) = n.frame.anchor.factors();
    n.frame.x = (r.x - parent_box.x - parent_box.w * ax + r.w * ax).round();
    n.frame.y = (r.y - parent_box.y - parent_box.h * ay + r.h * ay).round();
    if n.frame.width == SizeMode::Fixed {
        n.frame.w = r.w.round().max(1.0);
    }
    if n.frame.height == SizeMode::Fixed {
        n.frame.h = r.h.round().max(1.0);
    }
}

/// Scales everything a node draws by `f` (Figma's scale tool): text sizes, padding, spacing,
/// radii, line widths, and the frames of all descendants. The node's own frame is left to the
/// caller, which positions it with [`set_rect`].
pub fn scale_content(doc: &mut Document, id: NodeId, f: f32) {
    fn s(v: &mut f32, f: f32) {
        *v = (*v * f * 100.0).round() / 100.0;
    }
    let mut stack = vec![(id, true)];
    while let Some((cur, root)) = stack.pop() {
        let Some(n) = doc.node_mut(cur) else { continue };
        if !root {
            s(&mut n.frame.x, f);
            s(&mut n.frame.y, f);
            s(&mut n.frame.w, f);
            s(&mut n.frame.h, f);
        }
        s(&mut n.style.border_width, f);
        s(&mut n.style.radius, f);
        let p = &mut n.style.padding;
        for v in [&mut p.l, &mut p.t, &mut p.r, &mut p.b] {
            s(v, f);
        }
        match &mut n.kind {
            NodeKind::Container(c) => s(&mut c.spacing, f),
            NodeKind::Widget(w) => match w {
                Widget::Value { text, .. } | Widget::Text { text, .. } => {
                    s(&mut text.size, f);
                    text.size = text.size.max(1.0);
                }
                Widget::Graph { thickness, .. } | Widget::Gauge { thickness, .. } | Widget::Divider { thickness, .. } => s(thickness, f),
                Widget::BarChart { gap, .. } => s(gap, f),
                Widget::Icon { stroke, .. } => s(stroke, f),
                Widget::Progress { .. } | Widget::Rect | Widget::Image { .. } => {}
            },
        }
        stack.extend(n.children.iter().map(|c| (*c, false)));
    }
}

/// Whether the node is positioned by its frame (not by an auto-layout parent).
pub fn is_free(doc: &Document, id: NodeId) -> bool {
    match doc.parent_of(id).and_then(|p| doc.node(p)).and_then(|n| n.container()) {
        Some(c) => c.mode == LayoutMode::Absolute,
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expr::ExprCache;
    use crate::layout::{layout, ApproxMeasurer};
    use crate::metrics::Telemetry;
    use crate::model::{Anchor, TextStyle};

    #[test]
    fn scale_content_scales_text_and_children() {
        let mut d = Document::default();
        let a = rect(&mut d, None, 100.0, 100.0);
        let l = lay(&d);
        let g = group(&mut d, &l, &[a]).unwrap();
        d.node_mut(g).unwrap().style.padding = crate::model::Insets::all(4.0);
        let t = add_node(
            &mut d,
            Some(g),
            None,
            "t",
            NodeKind::Widget(Widget::Text {
                content: "FPS".into(),
                text: TextStyle::default(),
            }),
            Frame {
                x: 10.0,
                y: 6.0,
                ..Default::default()
            },
        );
        let before = d.node(g).unwrap().frame;
        scale_content(&mut d, g, 2.0);
        // The scaled node's own frame is the caller's job.
        assert_eq!(d.node(g).unwrap().frame, before);
        assert_eq!(d.node(g).unwrap().style.padding, crate::model::Insets::all(8.0));
        let tn = d.node(t).unwrap();
        assert_eq!((tn.frame.x, tn.frame.y), (20.0, 12.0));
        match tn.widget() {
            Some(Widget::Text { text, .. }) => assert_eq!(text.size, 28.0),
            _ => unreachable!(),
        }
        assert_eq!(d.node(a).unwrap().frame.w, 20.0);
    }

    fn lay(d: &Document) -> LayoutResult {
        layout(d, 1000.0, 1000.0, &Telemetry::default(), &mut ExprCache::default(), &mut ApproxMeasurer)
    }

    fn rect(d: &mut Document, parent: Option<NodeId>, x: f32, y: f32) -> NodeId {
        add_node(
            d,
            parent,
            None,
            "r",
            NodeKind::Widget(Widget::Rect),
            Frame {
                x,
                y,
                w: 10.0,
                h: 10.0,
                ..Default::default()
            },
        )
    }

    #[test]
    fn group_and_ungroup_preserve_positions() {
        let mut d = Document::default();
        let a = rect(&mut d, None, 100.0, 100.0);
        let b = rect(&mut d, None, 150.0, 120.0);
        let before = lay(&d);
        let g = group(&mut d, &before, &[a, b]).unwrap();
        let after = lay(&d);
        assert_eq!(after.rect(a), before.rect(a));
        assert_eq!(after.rect(b), before.rect(b));
        assert_eq!(after.rect(g).unwrap(), Rect::new(100.0, 100.0, 60.0, 30.0));
        assert_eq!(d.roots, vec![g]);
        let kids = ungroup(&mut d, &after, g);
        assert_eq!(kids, vec![a, b]);
        let again = lay(&d);
        assert_eq!(again.rect(a), before.rect(a));
        assert!(d.node(g).is_none());
    }

    #[test]
    fn duplicate_deep_copies_with_new_ids() {
        let mut d = Document::default();
        let a = rect(&mut d, None, 0.0, 0.0);
        let l = lay(&d);
        let g = group(&mut d, &l, &[a]).unwrap();
        let dup = duplicate(&mut d, &[g], 10.0, 10.0);
        assert_eq!(dup.len(), 1);
        let new = d.node(dup[0]).unwrap();
        assert_eq!(new.children.len(), 1);
        assert_ne!(new.children[0], a);
        assert_eq!(d.nodes.len(), 4);
    }

    #[test]
    fn reorder_and_reparent_guard_cycles() {
        let mut d = Document::default();
        let a = rect(&mut d, None, 0.0, 0.0);
        let b = rect(&mut d, None, 0.0, 0.0);
        reorder(&mut d, a, Reorder::ToFront);
        assert_eq!(d.roots, vec![b, a]);
        let l = lay(&d);
        let g = group(&mut d, &l, &[a]).unwrap();
        assert!(!reparent(&mut d, None, g, Some(g), 0));
        assert!(reparent(&mut d, None, b, Some(g), 0));
        assert_eq!(d.node(g).unwrap().children, vec![b, a]);
    }

    #[test]
    fn set_rect_respects_anchor() {
        let mut d = Document::default();
        let a = rect(&mut d, None, 0.0, 0.0);
        d.node_mut(a).unwrap().frame.anchor = Anchor::BottomRight;
        let l = lay(&d);
        set_rect(&mut d, &l, a, Rect::new(980.0, 970.0, 10.0, 20.0), (1000.0, 1000.0));
        let f = d.node(a).unwrap().frame;
        assert_eq!((f.x, f.y, f.h), (-10.0, -10.0, 20.0));
        assert_eq!(lay(&d).rect(a).unwrap(), Rect::new(980.0, 970.0, 10.0, 20.0));
    }

    #[test]
    fn remove_deletes_subtree() {
        let mut d = Document::default();
        let a = rect(&mut d, None, 0.0, 0.0);
        let l = lay(&d);
        let g = group(&mut d, &l, &[a]).unwrap();
        remove_many(&mut d, &[g, a]);
        assert!(d.nodes.is_empty() && d.roots.is_empty());
    }
}
