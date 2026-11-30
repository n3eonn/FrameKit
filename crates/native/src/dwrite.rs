//! DirectWrite text measurement shared by the editor and the overlay, so both lay out
//! text identically.

use std::collections::HashMap;

use framekit_core::layout::{TextMeasurer, TextMetrics};
use windows::Win32::Graphics::DirectWrite::*;

use crate::util::{from_wide, Wide};

pub fn factory() -> windows::core::Result<IDWriteFactory> {
    unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) }
}

#[derive(Hash, PartialEq, Eq, Clone)]
pub(crate) struct FormatKey {
    pub family: String,
    pub size_q: u32,
    pub weight: u16,
}

impl FormatKey {
    pub fn new(family: &str, size: f32, weight: u16) -> Self {
        Self {
            family: family.to_string(),
            size_q: (size.clamp(1.0, 1000.0) * 64.0).round() as u32,
            weight: weight.clamp(100, 950),
        }
    }

    pub fn size(&self) -> f32 {
        self.size_q as f32 / 64.0
    }
}

pub(crate) fn create_format(f: &IDWriteFactory, key: &FormatKey) -> windows::core::Result<IDWriteTextFormat> {
    let fam = Wide::new(&key.family);
    let loc = Wide::new("en-us");
    let fmt = unsafe {
        f.CreateTextFormat(
            fam.pcwstr(),
            None,
            DWRITE_FONT_WEIGHT(key.weight as i32),
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            key.size(),
            loc.pcwstr(),
        )?
    };
    unsafe {
        let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    Ok(fmt)
}

/// Measured layout of one string: width, and the baseline offset from the layout top.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Measured {
    pub width: f32,
    pub baseline: f32,
    pub height: f32,
}

pub(crate) fn measure_layout(layout: &IDWriteTextLayout) -> Measured {
    let mut m = DWRITE_TEXT_METRICS::default();
    let mut lines = [DWRITE_LINE_METRICS::default(); 1];
    let mut count = 0u32;
    unsafe {
        let _ = layout.GetMetrics(&mut m);
        let _ = layout.GetLineMetrics(Some(&mut lines), &mut count);
    }
    Measured {
        width: m.widthIncludingTrailingWhitespace,
        baseline: lines[0].baseline,
        height: lines[0].height,
    }
}

pub struct DwMeasurer {
    factory: Option<IDWriteFactory>,
    formats: HashMap<FormatKey, IDWriteTextFormat>,
    cache: HashMap<(String, FormatKey), TextMetrics>,
}

impl DwMeasurer {
    pub fn new() -> Self {
        Self {
            factory: factory().ok(),
            formats: HashMap::new(),
            cache: HashMap::new(),
        }
    }
}

impl Default for DwMeasurer {
    fn default() -> Self {
        Self::new()
    }
}

impl TextMeasurer for DwMeasurer {
    fn measure(&mut self, text: &str, family: &str, size: f32, weight: u16) -> TextMetrics {
        let key = FormatKey::new(family, size, weight);
        let ck = (text.to_string(), key.clone());
        if let Some(m) = self.cache.get(&ck) {
            return *m;
        }
        let fallback = TextMetrics {
            width: text.chars().count() as f32 * size * 0.55,
            ascent: size * 0.95,
            descent: size * 0.3,
        };
        let Some(f) = self.factory.clone() else { return fallback };
        if !self.formats.contains_key(&key) {
            match create_format(&f, &key) {
                Ok(fmt) => {
                    self.formats.insert(key.clone(), fmt);
                }
                Err(_) => return fallback,
            }
        }
        let fmt = &self.formats[&key];
        let w: Vec<u16> = text.encode_utf16().collect();
        let Ok(layout) = (unsafe { f.CreateTextLayout(&w, fmt, 100_000.0, 10_000.0) }) else {
            return fallback;
        };
        let m = measure_layout(&layout);
        let r = TextMetrics {
            width: m.width,
            ascent: m.baseline,
            descent: (m.height - m.baseline).max(0.0),
        };
        if self.cache.len() > 4096 {
            self.cache.clear();
        }
        self.cache.insert(ck, r);
        r
    }
}

/// Installed font family names, sorted.
pub fn font_families() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(f) = factory() else { return out };
    unsafe {
        let mut coll = None;
        if f.GetSystemFontCollection(&mut coll, false).is_err() {
            return out;
        }
        let Some(coll) = coll else { return out };
        for i in 0..coll.GetFontFamilyCount() {
            let Ok(fam) = coll.GetFontFamily(i) else { continue };
            let Ok(names) = fam.GetFamilyNames() else { continue };
            let mut idx = 0u32;
            let mut exists = windows::core::BOOL(0);
            let loc = Wide::new("en-us");
            let _ = names.FindLocaleName(loc.pcwstr(), &mut idx, &mut exists);
            if !exists.as_bool() {
                idx = 0;
            }
            let len = names.GetStringLength(idx).unwrap_or(0);
            let mut buf = vec![0u16; len as usize + 1];
            if names.GetString(idx, &mut buf).is_ok() {
                out.push(from_wide(&buf));
            }
        }
    }
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_real_text() {
        let mut m = DwMeasurer::new();
        let a = m.measure("100", "Segoe UI", 20.0, 400);
        let b = m.measure("100100", "Segoe UI", 20.0, 400);
        assert!(a.width > 10.0 && a.ascent > 10.0 && a.descent > 0.0, "{a:?}");
        assert!((b.width - 2.0 * a.width).abs() < 1.0);
        let big = m.measure("100", "Segoe UI", 40.0, 400);
        assert!(big.width > a.width * 1.8);
        assert!(font_families().iter().any(|f| f == "Segoe UI"));
    }
}
