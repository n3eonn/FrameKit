//! Paints an FrameKit display list with GPUI primitives. The overlay paints the same
//! list with Direct2D, so the canvas shows what the game will show.

use std::collections::HashMap;
use std::sync::Arc;

use framekit_core::display::{DisplayList, DrawCmd};
use framekit_core::layout::Rect;
use gpui_kit::*;

use crate::theme::hsla;

/// Maps document coordinates to window coordinates.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub origin: Point<Pixels>,
    pub zoom: f32,
}

impl View {
    pub fn pt(&self, x: f32, y: f32) -> Point<Pixels> {
        point(self.origin.x + px(x * self.zoom), self.origin.y + px(y * self.zoom))
    }

    pub fn rect(&self, r: Rect) -> Bounds<Pixels> {
        Bounds {
            origin: self.pt(r.x, r.y),
            size: size(px(r.w * self.zoom), px(r.h * self.zoom)),
        }
    }

    /// Window position back to document coordinates.
    pub fn to_doc(self, p: Point<Pixels>) -> (f32, f32) {
        (
            (f32::from(p.x) - f32::from(self.origin.x)) / self.zoom,
            (f32::from(p.y) - f32::from(self.origin.y)) / self.zoom,
        )
    }
}

pub type ImageCache = HashMap<String, Option<Arc<RenderImage>>>;

/// The FrameKit mark (64×64, transparent) for the toolbar.
pub fn brand_mark() -> Option<Arc<RenderImage>> {
    static MARK: std::sync::OnceLock<Option<Arc<RenderImage>>> = std::sync::OnceLock::new();
    MARK.get_or_init(|| {
        let img = image::load_from_memory(include_bytes!("../assets/brand/mark-64.png")).ok()?.into_rgba8();
        rgba_image(img.width(), img.height(), img.as_raw())
    })
    .clone()
}

/// Decodes an image file into a GPUI render image (BGRA).
pub fn load_image(path: &str) -> Option<Arc<RenderImage>> {
    let img = image::open(path).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    let mut data = img.into_raw();
    for px in data.chunks_mut(4) {
        px.swap(0, 2);
    }
    let buf = image::ImageBuffer::from_raw(w, h, data)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)])))
}

/// RGBA pixels (e.g. an extracted window icon) to a GPUI render image.
pub fn rgba_image(w: u32, h: u32, rgba: &[u8]) -> Option<Arc<RenderImage>> {
    let mut data = rgba.to_vec();
    for px in data.chunks_mut(4) {
        px.swap(0, 2);
    }
    let buf = image::ImageBuffer::from_raw(w, h, data)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)])))
}

fn path_of(pts: &[(f32, f32)], v: View, mut builder: PathBuilder, closed: bool) -> Option<Path<Pixels>> {
    let first = pts.first()?;
    builder.move_to(v.pt(first.0, first.1));
    for p in &pts[1..] {
        builder.line_to(v.pt(p.0, p.1));
    }
    if closed {
        builder.close();
    }
    builder.build().ok()
}

pub fn paint_list(dl: &DisplayList, v: View, images: &ImageCache, window: &mut Window, cx: &mut App) {
    let mut i = 0;
    paint_range(&dl.cmds, &mut i, v, images, window, cx);
}

fn paint_range(cmds: &[DrawCmd], i: &mut usize, v: View, images: &ImageCache, window: &mut Window, cx: &mut App) {
    while *i < cmds.len() {
        let c = &cmds[*i];
        *i += 1;
        match c {
            DrawCmd::Rect { rect, radius, fill, stroke } => {
                let b = v.rect(*rect);
                let bg: Hsla = fill.map(hsla).unwrap_or(transparent_black());
                let (bw, bc) = match stroke {
                    Some((c, w)) => (px(w * v.zoom), hsla(*c)),
                    None => (px(0.), transparent_black()),
                };
                window.paint_quad(quad(b, px(radius * v.zoom), bg, bw, bc, BorderStyle::Solid));
            }
            DrawCmd::Text {
                x,
                baseline,
                text,
                family,
                size,
                weight,
                color,
            } => {
                if text.is_empty() {
                    continue;
                }
                let mut f = font(SharedString::from(family.clone()));
                f.weight = FontWeight(*weight as f32);
                let fs = px((size * v.zoom).max(0.5));
                let run = TextRun {
                    len: text.len(),
                    font: f,
                    color: hsla(*color),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped = window.text_system().shape_line(SharedString::from(text.clone()), fs, &[run], None);
                let asc = shaped.ascent;
                let lh = shaped.ascent + shaped.descent;
                let o = v.pt(*x, *baseline);
                let origin = point(o.x, o.y - asc);
                let _ = shaped.paint(origin, lh, TextAlign::Left, None, window, cx);
            }
            DrawCmd::Polyline { points, color, width, closed } => {
                if let Some(p) = path_of(points, v, PathBuilder::stroke(px((width * v.zoom).max(0.5))), *closed) {
                    window.paint_path(p, hsla(*color));
                }
            }
            DrawCmd::Polygon { points, color } => {
                if let Some(p) = path_of(points, v, PathBuilder::fill(), true) {
                    window.paint_path(p, hsla(*color));
                }
            }
            DrawCmd::Image { rect, path, fit, opacity } => {
                if let Some(Some(img)) = images.get(path) {
                    let s = img.size(0);
                    let r = framekit_native::overlay::fit_rect(*rect, s.width.0 as f32, s.height.0 as f32, *fit);
                    let _ = opacity;
                    let _ = window.paint_image(v.rect(*rect), v.rect(r), Corners::default(), img.clone(), 0, false);
                }
            }
            DrawCmd::PushClip { rect, .. } => {
                let clip = v.rect(*rect);
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    paint_range(cmds, i, v, images, window, cx);
                });
            }
            DrawCmd::PopClip => return,
        }
    }
}
