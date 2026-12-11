//! `FrameKit.exe --selftest <dir>`: drives the editor through its real input handlers
//! (synthetic mouse events on the canvas, the same edit paths the UI uses), checks the
//! results, captures screenshots of the window and writes `selftest.txt`.

use std::fmt::Write as _;
use std::time::Duration;

use framekit_core::model::{NodeId, SizeMode};
use framekit_core::presets::{Primitive, Smart};
use gpui_kit::*;

use crate::editor::{DataMode, Editor, MetricField, Modal, PopKind, Popover};

fn shot(dir: &str, name: &str) -> String {
    // Only this process's window: another FrameKit instance may be running (hidden in the tray).
    let Some(h) = framekit_native::diag::own_window("FrameKit") else {
        return "window not found".into();
    };
    let path = format!("{dir}\\{name}.png");
    match framekit_native::diag::capture_window_png(h, &path) {
        Ok(()) => path,
        Err(e) => format!("capture failed: {e}"),
    }
}

fn down(e: &Editor, x: f32, y: f32, clicks: usize, mods: Modifiers) -> MouseDownEvent {
    MouseDownEvent {
        button: MouseButton::Left,
        position: e.view().pt(x, y),
        modifiers: mods,
        click_count: clicks,
        first_mouse: false,
    }
}

fn find(e: &Editor, name: &str) -> Option<NodeId> {
    e.doc().nodes.values().find(|n| n.name == name).map(|n| n.id)
}

/// A synthetic dusk landscape used as the canvas reference in README screenshots
/// (no game artwork involved).
fn backdrop(path: &str) {
    let (w, h) = (1920u32, 1080u32);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        let t = t.clamp(0.0, 1.0);
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
    };
    let (top, mid, horizon) = ([8.0, 12.0, 30.0], [44.0, 36.0, 86.0], [232.0, 126.0, 82.0]);
    let sun = (760.0f32, 600.0f32);
    // Far to near: base height, amplitudes, colour.
    let ridges: [(f32, f32, [f32; 3]); 4] = [
        (610.0, 60.0, [86.0, 60.0, 104.0]),
        (680.0, 80.0, [52.0, 38.0, 76.0]),
        (780.0, 95.0, [24.0, 22.0, 44.0]),
        (900.0, 70.0, [10.0, 12.0, 22.0]),
    ];
    let ridge = |i: usize, x: f32| {
        let (base, amp, _) = ridges[i];
        let k = i as f32 + 1.0;
        base - amp * (0.55 * (x * 0.0021 * k + k * 1.7).sin() + 0.3 * (x * 0.0057 * k + k * 4.1).sin() + 0.15 * (x * 0.013 + k * 2.3).sin())
    };
    let mut img = image::RgbImage::new(w, h);
    for x in 0..w {
        let xf = x as f32;
        let tops: Vec<f32> = (0..ridges.len()).map(|i| ridge(i, xf)).collect();
        for y in 0..h {
            let yf = y as f32;
            let t = yf / 640.0;
            let mut c = if t < 0.55 {
                mix(top, mid, t / 0.55)
            } else {
                mix(mid, horizon, (t - 0.55) / 0.45)
            };
            let d = ((xf - sun.0).powi(2) + (yf - sun.1).powi(2)).sqrt();
            let glow = (1.0 - d / 520.0).max(0.0).powi(2) * 0.8 + if d < 70.0 { 1.0 } else { 0.0 };
            c = mix(c, [255.0, 214.0, 160.0], glow);
            for (i, (_, _, col)) in ridges.iter().enumerate() {
                if yf >= tops[i] {
                    let haze = 0.35 * (1.0 - i as f32 / 3.0);
                    c = mix(mix(*col, horizon, haze), [4.0, 6.0, 12.0], ((yf - tops[i]) / 500.0).min(0.6));
                }
            }
            // Sparse stars in the upper sky.
            let hsh = (x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663)) % 4000;
            if hsh == 0 && yf < 360.0 {
                c = mix(c, [255.0, 255.0, 255.0], 0.7);
            }
            img.put_pixel(x, y, image::Rgb([c[0] as u8, c[1] as u8, c[2] as u8]));
        }
    }
    let _ = img.save(path);
}

/// Captures the README screenshots: preset layouts with simulated values over a synthetic backdrop.
/// Run with `FRAMEKIT_README_SHOTS=1 FrameKit.exe --selftest <dir>`.
fn readme_shots(view: Entity<Editor>, dir: String, window: &mut Window, cx: &mut App) {
    use framekit_core::presets::LayoutPreset;
    let bg = format!("{dir}\\backdrop.png");
    backdrop(&bg);
    // Keep whatever is running on this PC out of the pictures.
    view.update(cx, |e, cx| {
        e.settings.auto_detect_games = false;
        e.settings_changed(cx);
    });
    window
        .spawn(cx, async move |cx| {
            let exec = cx.background_executor().clone();
            let wait = move |ms: u64| exec.timer(Duration::from_millis(ms));
            wait(1500).await;
            let setup = |e: &mut Editor, preset: LayoutPreset, w: &mut Window, cx: &mut Context<Editor>| {
                e.doc_shots = true;
                e.new_profile(preset, w, cx);
                let bg = bg.clone();
                e.edit(cx, |d, _| {
                    d.reference_image = Some(bg);
                    true
                });
                e.data_mode = DataMode::Simulated;
                for _ in 0..80 {
                    e.sim.step(&mut e.sim_tel, 0.1);
                }
                e.toast = None;
                e.fit();
                e.relayout();
                cx.notify();
            };

            // 1. Detailed preset, zoomed in, with a card selected.
            let _ = view.update_in(cx, |e, w, cx| {
                setup(e, LayoutPreset::Detailed, w, cx);
                e.manual_view();
                e.zoom = 0.72;
                e.pan = (28.0, 24.0);
                if let Some(card) = find(e, "GPU card") {
                    e.select(vec![card], w, cx);
                }
                e.toast = None;
            });
            wait(1200).await;
            shot(&dir, "editor");

            // 2. Graph overlay preset in preview mode.
            let _ = view.update_in(cx, |e, w, cx| {
                setup(e, LayoutPreset::Graphs, w, cx);
                e.select(vec![], w, cx);
                e.left_tab = crate::editor::LeftTab::Widgets;
                e.preview = true;
                e.toast = None;
            });
            let center = |e: &mut Editor, x: f32, y: f32, z: f32| {
                let b = e.canvas_bounds.get();
                e.manual_view();
                e.zoom = z;
                e.pan = (f32::from(b.size.width) / 2.0 - x * z, f32::from(b.size.height) / 2.0 - y * z);
            };
            let _ = view.update_in(cx, |e, _, cx| {
                center(e, 1460.0, 330.0, 1.0);
                cx.notify();
            });
            wait(1200).await;
            shot(&dir, "graphs");

            // 3. Compact performance bar.
            let _ = view.update_in(cx, |e, w, cx| {
                setup(e, LayoutPreset::CompactBar, w, cx);
                e.select(vec![], w, cx);
                e.preview = true;
                e.toast = None;
                center(e, 946.0, 200.0, 1.6);
            });
            wait(1200).await;
            shot(&dir, "compact");

            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
}

pub fn run(view: Entity<Editor>, dir: String, window: &mut Window, cx: &mut App) {
    let _ = std::fs::create_dir_all(&dir);
    if std::env::var_os("FRAMEKIT_README_SHOTS").is_some() {
        return readme_shots(view, dir, window, cx);
    }
    window
        .spawn(cx, async move |cx| {
            let mut log = String::new();
            let mut ok = true;
            macro_rules! check {
                ($cond:expr, $($msg:tt)*) => {{
                    let c = $cond;
                    ok &= c;
                    let _ = writeln!(log, "{} {}", if c { "PASS" } else { "FAIL" }, format!($($msg)*));
                }};
            }
            let exec = cx.background_executor().clone();
            let wait = move |ms: u64| exec.timer(Duration::from_millis(ms));
            wait(1500).await;
            // 0. At startup the canvas is fitted to the window's real size (no explicit fit).
            let fitted = |e: &Editor| {
                let b = e.canvas_bounds.get();
                match crate::canvas::fit_view(b.size, e.doc().width, e.doc().height) {
                    Some((z, (px_, py_))) => {
                        let good = (e.zoom - z).abs() < 1e-3 && (e.pan.0 - px_).abs() < 0.5 && (e.pan.1 - py_).abs() < 0.5;
                        (good, format!("canvas {:?}, zoom {:.3} vs {z:.3}", b.size, e.zoom))
                    }
                    None => (false, format!("canvas too small {:?}", b.size)),
                }
            };
            if let Ok((good, msg)) = view.update_in(cx, |e, _, _| fitted(e)) {
                check!(good, "view is fitted at startup ({msg})");
            }
            // Start from a known layout.
            let _ = view.update_in(cx, |e, w, cx| {
                e.new_profile(framekit_core::presets::LayoutPreset::Detailed, w, cx);
                e.fit();
                cx.notify();
            });
            wait(600).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "01-editor"));

            // 1. Click selects the top-level group (Figma semantics).
            let r = view.update_in(cx, |e, w, cx| {
                let card = find(e, "GPU card").unwrap();
                let rect = e.layout.rect(card).unwrap();
                let (cx_, cy_) = rect.center();
                let ev = down(e, cx_, cy_, 1, Modifiers::default());
                e.canvas_mouse_down(&ev, w, cx);
                e.drag_end(w, cx);
                let root = e.doc().roots[0];
                (e.selection.clone(), root)
            });
            if let Ok((sel, root)) = r {
                check!(sel == vec![root], "click selects top-level group (got {sel:?}, root {root})");
            }
            // 2. Double-click enters the group, again selects the card.
            let r = view.update_in(cx, |e, w, cx| {
                let card = find(e, "GPU card").unwrap();
                let rect = e.layout.rect(card).unwrap();
                let (x, y) = (rect.x + 30.0, rect.y + 60.0);
                let ev = down(e, x, y, 2, Modifiers::default());
                e.canvas_mouse_down(&ev, w, cx);
                e.drag_end(w, cx);
                let ev = down(e, x, y, 2, Modifiers::default());
                e.canvas_mouse_down(&ev, w, cx);
                e.drag_end(w, cx);
                (e.selection.clone(), card)
            });
            if let Ok((sel, card)) = r {
                check!(sel.len() == 1 && sel[0] != card, "double-click drills into children ({sel:?})");
            }
            wait(300).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "02-child-selected"));

            // 3. Move the whole stack by dragging; position follows, undo restores.
            let r = view.update_in(cx, |e, w, cx| {
                let root = e.doc().roots[0];
                e.select(vec![root], w, cx);
                let before = e.layout.rect(root).unwrap();
                let (x, y) = (before.x + 20.0, before.y + 20.0);
                let ev = down(e, x, y, 1, Modifiers::default());
                e.canvas_mouse_down(&ev, w, cx);
                e.drag_move(e.view().pt(x + 400.0, y + 150.0), Modifiers::default(), cx);
                e.drag_end(w, cx);
                let after = e.layout.rect(root).unwrap();
                e.undo(w, cx);
                let undone = e.layout.rect(root).unwrap();
                e.redo(w, cx);
                let redone = e.layout.rect(root).unwrap();
                (before, after, undone, redone)
            });
            if let Ok((b, a, u, rd)) = r {
                check!(
                    (a.x - b.x - 400.0).abs() < 9.0 && (a.y - b.y - 150.0).abs() < 9.0,
                    "drag moves group by ~(400,150): {b:?} -> {a:?}"
                );
                check!(u == b, "undo restores position");
                check!(rd == a, "redo reapplies move");
            }

            // 4a. Scale mode: select two texts, drag the selection's SE handle to double the
            // width; font sizes and positions scale with the box, undo restores.
            let r = view.update_in(cx, |e, w, cx| {
                e.settings.scale_content = true;
                e.select(vec![], w, cx);
                e.add_primitive(Primitive::Text, Some((200.0, 700.0)), w, cx);
                let a = e.selection[0];
                e.add_primitive(Primitive::Text, Some((400.0, 760.0)), w, cx);
                let b = e.selection[0];
                e.select(vec![a, b], w, cx);
                let size = |e: &Editor, id| match e.doc().node(id).and_then(|n| n.widget()) {
                    Some(framekit_core::model::Widget::Text { text, .. }) => text.size,
                    _ => 0.0,
                };
                let (ra, rb) = (e.layout.rect(a).unwrap(), e.layout.rect(b).unwrap());
                let bbox = ra.union(&rb);
                let before = (size(e, a), size(e, b));
                let se = (bbox.right(), bbox.bottom());
                let ev = down(e, se.0, se.1, 1, Modifiers::default());
                e.canvas_mouse_down(&ev, w, cx);
                e.drag_move(e.view().pt(se.0 + bbox.w, se.1 + bbox.h), Modifiers::default(), cx);
                e.drag_end(w, cx);
                let after = (size(e, a), size(e, b));
                let (na, nb) = (e.layout.rect(a).unwrap(), e.layout.rect(b).unwrap());
                e.undo(w, cx);
                let undone = (size(e, a), size(e, b));
                e.select(vec![a, b], w, cx);
                e.delete_selection(w, cx);
                (before, after, undone, ra, rb, na, nb)
            });
            if let Ok((before, after, undone, ra, rb, na, nb)) = r {
                check!(
                    (after.0 - before.0 * 2.0).abs() < 0.2 && (after.1 - before.1 * 2.0).abs() < 0.2,
                    "scale-resize of two texts doubles font sizes {before:?} -> {after:?}"
                );
                check!(
                    na.x == ra.x && ((nb.x - na.x) - 2.0 * (rb.x - ra.x)).abs() < 1.5,
                    "scale-resize keeps the anchor corner and scales positions ({ra:?},{rb:?} -> {na:?},{nb:?})"
                );
                check!(undone == before, "undo restores font sizes");
            }

            // 4b. Plain resize (scale off): add a rectangle, resize it with the SE handle.
            let r = view.update_in(cx, |e, w, cx| {
                e.settings.scale_content = false;
                e.select(vec![], w, cx);
                e.add_primitive(Primitive::Rect, Some((1200.0, 600.0)), w, cx);
                let id = e.selection[0];
                let before = e.layout.rect(id).unwrap();
                let se = (before.right(), before.bottom());
                let ev = down(e, se.0, se.1, 1, Modifiers::default());
                e.canvas_mouse_down(&ev, w, cx);
                e.drag_move(e.view().pt(se.0 + 100.0, se.1 + 50.0), Modifiers::default(), cx);
                e.drag_end(w, cx);
                (before, e.layout.rect(id).unwrap())
            });
            if let Ok((b, a)) = r {
                check!(
                    (a.w - b.w - 100.0).abs() < 1.5 && (a.h - b.h - 50.0).abs() < 1.5 && a.x == b.x,
                    "SE handle resizes {b:?} -> {a:?}"
                );
            }

            // 5. Snapping guide: drag the rect near the canvas centre line.
            let r = view.update_in(cx, |e, w, cx| {
                let id = e.selection[0];
                let rr = e.layout.rect(id).unwrap();
                let (x, y) = rr.center();
                let target_dx = e.doc().width / 2.0 - x + 3.0; // 3 px off centre
                let ev = down(e, x, y, 1, Modifiers::default());
                e.canvas_mouse_down(&ev, w, cx);
                e.drag_move(e.view().pt(x + target_dx, y), Modifiers::default(), cx);
                let guides = e.guides.len();
                e.drag_end(w, cx);
                let a = e.layout.rect(id).unwrap();
                (guides, a.center().0, e.doc().width / 2.0)
            });
            if let Ok((g, cxv, mid)) = r {
                check!(g > 0 && (cxv - mid).abs() < 0.6, "snaps to centre guide (guides={g}, centre {cxv} vs {mid})");
            }

            // 6. Duplicate, group, ungroup, delete.
            let r = view.update_in(cx, |e, w, cx| {
                let id = e.selection[0];
                e.duplicate_selection(w, cx);
                let dup = e.selection[0];
                e.select(vec![id, dup], w, cx);
                e.group_selection(w, cx);
                let g = e.selection[0];
                let grouped = e.doc().node(g).map(|n| n.children.len()).unwrap_or(0);
                e.ungroup_selection(w, cx);
                let after = e.selection.len();
                e.delete_selection(w, cx);
                (grouped, after, e.doc().node(id).is_none() && e.doc().node(dup).is_none())
            });
            if let Ok((g, u, deleted)) = r {
                check!(g == 2, "group contains both duplicates");
                check!(u == 2, "ungroup selects children");
                check!(deleted, "delete removes them");
            }

            // 7. Smart widget is editable: retarget its value to temperature, remove graph.
            let r = view.update_in(cx, |e, w, cx| {
                e.add_smart(Smart::Gpu, Some((900.0, 80.0)), w, cx);
                let util = e.doc().nodes.values().filter(|n| n.name == "GPU utilization").map(|n| n.id).max().unwrap();
                e.select(vec![util], w, cx);
                e.set_metric(&MetricField::Source, "gpu.temp", w, cx);
                let src = e.doc().node(util).and_then(|n| n.widget()).and_then(|w| w.source()).map(|s| s.metric.clone());
                let graph = e.doc().nodes.values().filter(|n| n.name == "Utilization graph").map(|n| n.id).max().unwrap();
                e.select(vec![graph], w, cx);
                e.delete_selection(w, cx);
                (src, e.doc().node(graph).is_none())
            });
            if let Ok((src, gone)) = r {
                check!(src.as_deref() == Some("gpu.temp"), "smart widget value retargeted to gpu.temp");
                check!(gone, "smart widget graph removed");
            }
            wait(400).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "03-props"));

            // 8. Property edit through the commit path (typed W, auto-layout spacing).
            let r = view.update_in(cx, |e, w, cx| {
                let card = e.doc().nodes.values().filter(|n| n.name == "GPU card").map(|n| n.id).max().unwrap();
                e.select(vec![card], w, cx);
                crate::props::commit(e, "w", "300+20", w, cx);
                crate::props::commit(e, "spacing", "12", w, cx);
                let n = e.doc().node(card).unwrap();
                (n.frame.w, n.frame.width, n.container().map(|c| c.spacing), e.layout.rect(card).map(|r| r.w))
            });
            if let Ok((fw, mode, sp, lw)) = r {
                check!(
                    fw == 320.0 && mode == SizeMode::Fixed && lw == Some(320.0),
                    "typed width expression 300+20 applies"
                );
                check!(sp == Some(12.0), "auto-layout spacing edit applies");
            }

            // 9. Popovers and modals render.
            let _ = view.update_in(cx, |e, _, cx| {
                e.refresh_targets();
                e.popover = Some(Popover {
                    kind: PopKind::Target,
                    at: point(px(300.), px(44.)),
                });
                cx.notify();
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "04-target-picker"));
            let _ = view.update_in(cx, |e, _, cx| {
                e.popover = Some(Popover {
                    kind: PopKind::Metric(MetricField::Source),
                    at: point(px(820.), px(200.)),
                });
                cx.notify();
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "05-metric-picker"));
            let _ = view.update_in(cx, |e, _, cx| {
                e.popover = Some(Popover {
                    kind: PopKind::OverlayStyle,
                    at: point(px(300.), px(44.)),
                });
                cx.notify();
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "05s-overlay-styles"));
            let _ = view.update_in(cx, |e, _, cx| {
                e.popover = None;
                e.modal = Some(Modal::Sensors);
                cx.notify();
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "06-sensors"));
            let _ = view.update_in(cx, |e, _, cx| {
                e.modal = Some(Modal::Settings);
                cx.notify();
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "07-settings"));

            // 9a. Editor themes: every theme renders Settings and the sensor browser; the
            // choice persists in settings.
            use framekit_core::profile::EditorTheme;
            for (theme, name) in [
                (EditorTheme::Light, "light"),
                (EditorTheme::Midnight, "midnight"),
                (EditorTheme::Graphite, "graphite"),
            ] {
                let _ = view.update_in(cx, |e, _, cx| {
                    e.set_editor_theme(theme, cx);
                    e.modal = Some(Modal::Settings);
                    cx.notify();
                });
                wait(500).await;
                let _ = writeln!(log, "screenshot {}", shot(&dir, &format!("07t-settings-{name}")));
                let _ = view.update_in(cx, |e, _, cx| {
                    e.modal = None;
                    cx.notify();
                });
                wait(400).await;
                let _ = writeln!(log, "screenshot {}", shot(&dir, &format!("07t-editor-{name}")));
                let _ = view.update_in(cx, |e, _, cx| {
                    e.modal = Some(Modal::Sensors);
                    cx.notify();
                });
                wait(500).await;
                let _ = writeln!(log, "screenshot {}", shot(&dir, &format!("07t-sensors-{name}")));
            }
            let _ = view.update_in(cx, |e, _, cx| {
                e.modal = Some(Modal::Shortcuts);
                cx.notify();
            });
            wait(400).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "07t-shortcuts-graphite"));
            // The real F1 key path (not just setting the modal).
            let _ = view.update_in(cx, |e, _, cx| {
                e.modal = None;
                cx.notify();
            });
            let _ = cx.update(|w, cx| {
                w.dispatch_keystroke(gpui_kit::Keystroke::parse("f1").unwrap(), cx);
            });
            wait(300).await;
            let f1 = view.update_in(cx, |e, _, _| e.modal == Some(Modal::Shortcuts));
            check!(f1.unwrap_or(false), "F1 opens the keyboard shortcuts");
            let back = view.update_in(cx, |e, _, cx| {
                e.modal = None;
                e.set_editor_theme(EditorTheme::Dark, cx);
                e.settings.editor_theme
            });
            check!(back.ok() == Some(EditorTheme::Dark), "editor theme switches and back");

            // 9a". Window state, UI scale, live style preview, command palette.
            let tracked = view.update_in(cx, |e, _, _| e.settings.window.is_some());
            check!(tracked.unwrap_or(false), "the window position and size are tracked for the next start");
            let _ = view.update_in(cx, |e, _, cx| {
                e.set_ui_scale(1.3, cx);
                e.modal = Some(Modal::Settings);
                cx.notify();
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "07u-scale-130"));
            let _ = view.update_in(cx, |e, _, cx| {
                e.modal = None;
                cx.notify();
            });
            wait(400).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "07u-editor-scale-130"));
            let _ = view.update_in(cx, |e, _, cx| e.set_ui_scale(1.0, cx));
            let preview = view.update_in(cx, |e, _, cx| {
                let before = e.doc().clone();
                e.popover = Some(Popover {
                    kind: PopKind::OverlayStyle,
                    at: point(px(300.), px(44.)),
                });
                e.style_preview = Some(framekit_core::styles::OverlayStyle::Sunset);
                cx.notify();
                before
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "05p-style-preview"));
            if let Ok(before) = preview {
                let same = view.update_in(cx, |e, _, cx| {
                    e.popover = None;
                    cx.notify();
                    *e.doc() == before
                });
                check!(same.unwrap_or(false), "previewing an overlay style does not change the document");
            }
            let _ = cx.update(|w, cx| {
                w.dispatch_keystroke(gpui_kit::Keystroke::parse("ctrl-k").unwrap(), cx);
            });
            wait(400).await;
            let open = view.update_in(cx, |e, _, _| e.modal == Some(Modal::Palette));
            check!(open.unwrap_or(false), "Ctrl+K opens the command palette");
            let _ = writeln!(log, "screenshot {}", shot(&dir, "10-palette"));
            let before = view.update_in(cx, |e, w, cx| {
                let b = e.doc().clone();
                let input = e.input("search_palette", w, cx);
                input.update(cx, |s, cx| s.set_value("restyle neon", w, cx));
                cx.notify();
                b
            });
            wait(400).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "10-palette-search"));
            // Arrow keys: a broader query has several rows to move through.
            let _ = view.update_in(cx, |e, w, cx| {
                let input = e.input("search_palette", w, cx);
                input.update(cx, |s, cx| s.set_value("restyle", w, cx));
            });
            wait(300).await;
            let _ = cx.update(|w, cx| {
                w.dispatch_keystroke(gpui_kit::Keystroke::parse("down").unwrap(), cx);
            });
            wait(200).await;
            let moved = view.update_in(cx, |e, _, _| e.palette_sel).ok();
            check!(moved == Some(1), "palette: the Down key moves the highlighted row ({moved:?})");
            let _ = view.update_in(cx, |e, w, cx| {
                let input = e.input("search_palette", w, cx);
                input.update(cx, |s, cx| s.set_value("restyle neon", w, cx));
            });
            wait(300).await;
            let _ = cx.update(|w, cx| {
                w.dispatch_keystroke(gpui_kit::Keystroke::parse("enter").unwrap(), cx);
            });
            wait(400).await;
            if let Ok(before) = before {
                let r = view.update_in(cx, |e, _, _| (e.modal.is_none(), *e.doc() != before));
                check!(
                    r.map(|(closed, changed)| closed && changed).unwrap_or(false),
                    "palette: typing a command and pressing Enter runs it"
                );
                // Focus is back on the canvas, so a real Ctrl+Z undoes it (not the search field).
                let focused = view.update_in(cx, |e, w, _| e.focus.is_focused(w));
                check!(focused.unwrap_or(false), "after the palette closes, the canvas has keyboard focus");
                let _ = cx.update(|w, cx| {
                    w.dispatch_keystroke(gpui_kit::Keystroke::parse("ctrl-z").unwrap(), cx);
                });
                wait(300).await;
                let restored = view.update_in(cx, |e, _, _| *e.doc() == before);
                check!(restored.unwrap_or(false), "a real Ctrl+Z right after the palette restores the document");
            }

            // 9a'. Overlay style: one undo step restores the document exactly.
            let styled = view.update_in(cx, |e, w, cx| {
                let before = e.doc().clone();
                e.apply_overlay_style(framekit_core::styles::OverlayStyle::Neon, cx);
                let changed = *e.doc() != before;
                (before, changed, w.window_handle())
            });
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "07s-style-neon"));
            if let Ok((before, changed, _)) = styled {
                let restored = view.update_in(cx, |e, w, cx| {
                    e.undo(w, cx);
                    *e.doc() == before
                });
                check!(
                    changed && restored.unwrap_or(false),
                    "overlay style restyles the profile and Ctrl+Z restores it"
                );
            }

            // 9b. Benchmark recording: start, feed frames, stop -> summary dialog and files.
            let rec_dir = std::path::Path::new(&dir).join("recordings");
            std::env::set_var("FRAMEKIT_RECORDINGS_DIR", &rec_dir);
            let started = view.update_in(cx, |e, _, cx| {
                e.modal = None;
                e.toggle_recording(cx);
                e.is_recording()
            });
            check!(started.unwrap_or(false), "record button starts a recording");
            // The in-game hotkey path: the overlay thread counts presses, the ticker toggles.
            let _ = view.update_in(cx, |e, _, cx| {
                e.toggle_recording(cx); // stop (summary)
                e.modal = None;
            });
            let _ = view.update_in(cx, |e, _, _| e.shared.record_presses.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            wait(400).await;
            let by_key = view.update_in(cx, |e, _, _| e.is_recording()).unwrap_or(false);
            check!(by_key, "recording hotkey starts a recording");
            wait(300).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "07b-recording"));
            let r = view.update_in(cx, |e, _, cx| {
                if let Some(rec) = e.shared.recording.lock().as_mut() {
                    let t0 = rec.start;
                    for i in 1..=600 {
                        let ms = if i % 100 == 0 { 40.0 } else { 8.0 };
                        rec.frame(t0 + i as f64 * 0.008, ms);
                    }
                    rec.sample(t0 + 5.0, &framekit_core::metrics::Telemetry::default());
                }
                e.toggle_recording(cx);
                let f = e.last_recording.clone();
                (
                    e.is_recording(),
                    e.modal == Some(Modal::Recording),
                    f.as_ref().map(|f| (f.summary.frames, f.summary.stutters, f.summary.low1.map(|v| v.round()))),
                    f.and_then(|f| f.csv).is_some_and(|c| c.is_file()),
                )
            });
            if let Ok((still, modal, stats, saved)) = r {
                check!(!still && modal, "stopping shows the summary dialog");
                check!(stats == Some((600, 6, Some(25.0))), "summary counts frames, stutters and 1% low: {stats:?}");
                check!(saved, "recording CSV written to {}", rec_dir.display());
            }
            wait(400).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "07c-recording-summary"));

            // 10. Simulated preview is labeled; live mode never uses simulated values.
            let r = view.update_in(cx, |e, w, cx| {
                e.modal = None;
                e.select(vec![], w, cx);
                e.data_mode = DataMode::Simulated;
                for _ in 0..60 {
                    e.sim.step(&mut e.sim_tel, 0.1);
                }
                e.relayout();
                cx.notify();
                (e.sim_tel.simulated, e.shared.telemetry.read().simulated)
            });
            if let Ok((sim, live)) = r {
                check!(sim && !live, "simulated telemetry flagged, live telemetry not");
            }
            wait(500).await;
            let _ = writeln!(log, "screenshot {}", shot(&dir, "08-simulated"));

            // 11. Overlay receives the document revision.
            let r = view.update_in(cx, |e, _, _| {
                let cfg = e.shared.overlay.read();
                (cfg.revision, cfg.document.nodes.len() == e.doc().nodes.len())
            });
            if let Ok((rev, same)) = r {
                check!(rev > 5 && same, "overlay config mirrors the edited document (rev {rev})");
            }

            // 12. The fitted view follows the window: resize, fullscreen, and back. A manual
            //     zoom is kept (same zoom, same document point in the middle).
            let original = view.update_in(cx, |e, w, cx| {
                e.select(vec![], w, cx);
                e.fit();
                cx.notify();
                w.viewport_size()
            });
            let original = original.unwrap_or(size(px(1400.), px(900.)));
            for (name, target) in [("smaller", size(px(1000.), px(700.))), ("larger", size(px(1700.), px(1050.)))] {
                let _ = view.update_in(cx, |_, w, _| w.resize(target));
                wait(700).await;
                if let Ok((good, msg)) = view.update_in(cx, |e, _, _| fitted(e)) {
                    check!(good, "fitted view follows a {name} window ({msg})");
                }
            }
            let _ = view.update_in(cx, |_, w, _| w.toggle_fullscreen());
            wait(1200).await;
            if let Ok((good, msg)) = view.update_in(cx, |e, w, _| {
                let (good, msg) = fitted(e);
                (good, format!("{msg}, fullscreen {}", w.is_fullscreen()))
            }) {
                check!(good, "fitted view follows fullscreen ({msg})");
            }
            let _ = writeln!(log, "screenshot {}", shot(&dir, "09-fullscreen"));
            let _ = view.update_in(cx, |_, w, _| w.toggle_fullscreen());
            wait(1200).await;
            if let Ok((good, msg)) = view.update_in(cx, |e, _, _| fitted(e)) {
                check!(good, "fitted view follows leaving fullscreen ({msg})");
            }
            let manual = view.update_in(cx, |e, _, _| {
                let c = e.canvas_bounds.get().center();
                e.zoom_at(1.25, c);
                (e.zoom, e.view().to_doc(e.canvas_bounds.get().center()))
            });
            let _ = view.update_in(cx, |_, w, _| w.resize(size(px(1000.), px(700.))));
            wait(700).await;
            if let (Ok((z0, c0)), Ok((z1, c1))) = (manual, view.update_in(cx, |e, _, _| (e.zoom, e.view().to_doc(e.canvas_bounds.get().center())))) {
                check!(
                    (z0 - z1).abs() < 1e-4 && (c0.0 - c1.0).abs() < 1.0 && (c0.1 - c1.1).abs() < 1.0,
                    "manual zoom survives a resize, centered (zoom {z0}->{z1}, center {c0:?}->{c1:?})"
                );
            }
            let _ = view.update_in(cx, |e, w, cx| {
                w.resize(original);
                e.fit();
                cx.notify();
            });
            wait(500).await;

            // Tray mode: with the window hidden the editor keeps working (auto-switching profiles) and
            // skips drawing; showing it again brings the layout back.
            let orig = view.update_in(cx, |e, w, cx| {
                let orig = e.active;
                e.profiles.push(framekit_core::profile::Profile {
                    name: "Tray test".into(),
                    games: vec!["traytest.exe".into()],
                    ..Default::default()
                });
                crate::set_window_visible(w, false);
                e.set_hidden(true, cx);
                e.auto_switch("traytest.exe".into(), w, cx);
                orig
            });
            wait(600).await;
            if let Ok(orig) = orig {
                let state = view.update_in(cx, |e, w, _| (e.active, e.profiles.len(), e.hidden, crate::window_visible(w)));
                if let Ok((active, n, hidden, visible)) = state {
                    check!(!visible && hidden, "the window is really hidden (visible {visible}, hidden flag {hidden})");
                    check!(
                        active == n - 1 && active != orig,
                        "auto-switch still works while the window is hidden (active {active} of {n})"
                    );
                }
                let _ = view.update_in(cx, |e, w, cx| {
                    crate::set_window_visible(w, true);
                    e.set_hidden(false, cx);
                    e.switch_profile(orig, w, cx);
                    e.profiles.pop();
                });
                wait(300).await;
                let shown = view.update_in(cx, |_, w, _| crate::window_visible(w));
                check!(shown.unwrap_or(false), "the window shows again");
            }

            // Clean up the test profile.
            let _ = view.update_in(cx, |e, w, cx| {
                e.data_mode = DataMode::Live;
                e.delete_profile(w, cx);
            });
            let _ = writeln!(log, "{}", if ok { "ALL PASSED" } else { "FAILURES" });
            let _ = std::fs::write(format!("{dir}\\selftest.txt"), &log);
            let _ = cx.update(|_, cx| cx.quit());
        })
        .detach();
}
