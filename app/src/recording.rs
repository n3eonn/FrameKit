//! Benchmark recording: start/stop from the toolbar or the in-game hotkey, files in
//! `Documents\FrameKit\Recordings`, and the summary dialog shown when it stops.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use framekit_core::capture::{format_duration, Recording, Summary};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::editor::{dirs_documents, sanitize_file, Editor, Modal};
use crate::theme::{Pal, MONO};
use crate::ui::*;

/// The result of the last recording, shown in [`Modal::Recording`].
#[derive(Clone, Debug)]
pub struct Finished {
    pub summary: Summary,
    /// The samples CSV; the frames CSV and summary sit next to it.
    pub csv: Option<PathBuf>,
    pub error: Option<String>,
}

/// `Documents\FrameKit\Recordings` of the user who started FrameKit. An elevated FrameKit
/// may run as another account, so the profile is taken from the data directory
/// (`<profile>\AppData\Roaming\FrameKit`) when it has that shape.
/// `FRAMEKIT_RECORDINGS_DIR` overrides it (the selftest uses this).
pub fn recordings_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("FRAMEKIT_RECORDINGS_DIR") {
        return PathBuf::from(d);
    }
    let data = framekit_native::util::app_dir();
    let profile = data
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("Roaming")))
        .and_then(|p| p.parent())
        .filter(|p| p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("AppData")))
        .and_then(|p| p.parent());
    let docs = profile.map(|p| p.join("Documents")).filter(|d| d.is_dir()).unwrap_or_else(dirs_documents);
    docs.join("FrameKit").join("Recordings")
}

fn write_files(rec: &Recording, summary: &Summary) -> std::io::Result<PathBuf> {
    let dir = recordings_dir();
    std::fs::create_dir_all(&dir)?;
    let base = format!("{}_{}", sanitize_file(&rec.label), framekit_native::util::local_stamp());
    let csv = dir.join(format!("{base}.csv"));
    rec.write_samples_csv(std::io::BufWriter::new(std::fs::File::create(&csv)?))?;
    rec.write_frames_csv(std::io::BufWriter::new(std::fs::File::create(dir.join(format!("{base}_frames.csv")))?))?;
    std::fs::write(dir.join(format!("{base}_summary.txt")), summary.to_text())?;
    Ok(csv)
}

impl Editor {
    pub fn is_recording(&self) -> bool {
        self.shared.recording.lock().is_some()
    }

    /// Seconds recorded so far, if a recording runs.
    pub fn recording_elapsed(&self) -> Option<f64> {
        self.shared.recording.lock().as_ref().map(|r| r.elapsed())
    }

    pub fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        let taken = self.shared.recording.lock().take();
        match taken {
            None => {
                let st = self.shared.status.read().clone();
                let label = if !st.target_exe.is_empty() {
                    st.target_exe.trim_end_matches(".exe").to_string()
                } else if !st.target_title.is_empty() {
                    st.target_title.clone()
                } else {
                    "system".to_string()
                };
                *self.shared.recording.lock() = Some(Recording::new(label.clone(), framekit_native::util::now()));
                let hk = self.settings.record_hotkey.label();
                self.notify(format!("Recording {label}. Press {hk} or the record button to stop."));
            }
            Some(rec) => {
                self.toast = None;
                let summary = rec.summary();
                let (csv, error) = match write_files(&rec, &summary) {
                    Ok(p) => (Some(p), None),
                    Err(e) => (None, Some(format!("Could not save the recording: {e}"))),
                };
                framekit_native::util::log(format!(
                    "recording stopped: {} frames, {:.0} s, saved={}",
                    summary.frames,
                    summary.duration,
                    csv.is_some()
                ));
                self.last_recording = Some(Finished { summary, csv, error });
                self.modal = Some(Modal::Recording);
            }
        }
        cx.notify();
    }

    /// Called from the ticker: reacts to the in-game hotkey.
    pub fn poll_record_hotkey(&mut self, cx: &mut Context<Self>) -> bool {
        let presses = self.shared.record_presses.load(Ordering::Relaxed);
        if presses == self.last_record_presses {
            return false;
        }
        self.last_record_presses = presses;
        self.toggle_recording(cx);
        true
    }

    /// The toolbar's record button: idle "Record", or a red "● 1:23" while recording.
    pub fn record_button(&self, p: Pal, cx: &mut Context<Self>) -> Stateful<Div> {
        let elapsed = self.recording_elapsed();
        let hk = self.settings.record_hotkey.label();
        let tip: SharedString = if elapsed.is_some() {
            format!("Stop recording and show the summary ({hk})").into()
        } else {
            format!("Record a benchmark: every frametime plus GPU/CPU sensors to CSV ({hk})").into()
        };
        div()
            .id("record")
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(10.))
            .rounded(px(4.))
            .cursor_pointer()
            .text_size(px(12.))
            .border_1()
            .map(|d| match elapsed {
                Some(secs) => d
                    .bg(p.danger.opacity(0.16))
                    .border_color(p.danger)
                    .text_color(p.text)
                    .child(div().size(px(8.)).rounded(px(4.)).bg(p.danger))
                    .child(div().font_family(MONO).child(format_duration(secs))),
                None => d
                    .bg(p.raised)
                    .border_color(p.border)
                    .text_color(p.muted)
                    .hover(|s| s.bg(p.hover).text_color(p.text))
                    .child(icon("circle-dot", 13., p.danger))
                    .child("Record"),
            })
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_click(cx.listener(|e, _: &ClickEvent, _, cx| e.toggle_recording(cx)))
    }

    pub fn recording_body(&mut self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = self.last_recording.clone() else {
            return div().p(px(16.)).child("No recording.").into_any_element();
        };
        let rows = f.summary.rows();
        let no_frames = f.summary.frames == 0;
        let folder = f.csv.as_ref().and_then(|c| c.parent().map(|d| d.to_path_buf()));
        let mut grid = div().flex().flex_col().rounded(px(6.)).border_1().border_color(p.border).overflow_hidden();
        for (i, (k, v)) in rows.into_iter().enumerate() {
            let headline = (2..=4).contains(&i); // average FPS and the lows
            grid = grid.child(
                hstack()
                    .px(px(12.))
                    .py(px(6.))
                    .when(i % 2 == 1, |d| d.bg(p.raised))
                    .child(div().w(px(190.)).text_size(px(12.)).text_color(p.muted).child(k))
                    .child(
                        div()
                            .flex_1()
                            .font_family(MONO)
                            .text_size(if headline { px(14.) } else { px(12.) })
                            .when(headline, |d| d.font_weight(FontWeight::SEMIBOLD).text_color(p.text))
                            .child(v),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(f.summary.label.clone()),
            )
            .when(no_frames, |d| {
                d.child(div().text_size(px(12.)).text_color(p.warn).child(
                    "No frames were captured. FPS needs FrameKit to run as administrator and a game that is presenting frames. Sensor values were still recorded.",
                ))
            })
            .child(grid)
            .when_some(f.error.clone(), |d, err| d.child(div().text_size(px(12.)).text_color(p.danger).child(err)))
            .when_some(f.csv.clone(), |d, csv| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.dim)
                        .child(format!("Saved {} (+ _frames.csv, _summary.txt)", csv.display())),
                )
            })
            .child(
                hstack()
                    .gap(px(8.))
                    .when_some(folder, |d, dir| {
                        d.child(button("rec-open", "Open folder", p, true, cx, move |e, _, cx| {
                            if let Err(err) = std::process::Command::new("explorer").arg(&dir).spawn() {
                                e.notify_error(format!("Could not open the folder: {err}"));
                            }
                            cx.notify();
                        }))
                    })
                    .child(button("rec-copy", "Copy summary", p, false, cx, |e, _, cx| {
                        if let Some(f) = &e.last_recording {
                            cx.write_to_clipboard(ClipboardItem::new_string(f.summary.to_text()));
                            e.notify("Summary copied to the clipboard.");
                        }
                        cx.notify();
                    }))
                    .child(button("rec-close", "Close", p, false, cx, |e, _, cx| {
                        e.modal = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}
