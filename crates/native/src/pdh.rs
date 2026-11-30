//! Windows performance counters (PDH). Counter paths are added with
//! `PdhAddEnglishCounterW`, so they work on localized Windows installations.

use windows::Win32::System::Performance::*;

use crate::util::{from_wide, Wide};

pub struct Query {
    q: PDH_HQUERY,
}

unsafe impl Send for Query {}

#[derive(Clone, Copy)]
pub struct Counter(PDH_HCOUNTER);

unsafe impl Send for Counter {}

const PDH_CSTATUS_VALID_DATA: u32 = 0;
const PDH_CSTATUS_NEW_DATA: u32 = 1;

impl Query {
    pub fn new() -> Option<Self> {
        let mut q = PDH_HQUERY::default();
        let r = unsafe { PdhOpenQueryW(None, 0, &mut q) };
        (r == 0).then_some(Self { q })
    }

    pub fn add(&mut self, path: &str) -> Option<Counter> {
        let w = Wide::new(path);
        let mut c = PDH_HCOUNTER::default();
        let r = unsafe { PdhAddEnglishCounterW(self.q, w.pcwstr(), 0, &mut c) };
        (r == 0).then_some(Counter(c))
    }

    pub fn collect(&mut self) -> bool {
        unsafe { PdhCollectQueryData(self.q) == 0 }
    }

    pub fn value(&self, c: Counter) -> Option<f64> {
        let mut v = PDH_FMT_COUNTERVALUE::default();
        let r = unsafe { PdhGetFormattedCounterValue(c.0, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), None, &mut v) };
        if r != 0 || (v.CStatus != PDH_CSTATUS_VALID_DATA && v.CStatus != PDH_CSTATUS_NEW_DATA) {
            return None;
        }
        let d = unsafe { v.Anonymous.doubleValue };
        d.is_finite().then_some(d)
    }

    /// Values of a wildcard counter as `(instance name, value)`.
    pub fn array(&self, c: Counter, out: &mut Vec<(String, f64)>) -> bool {
        out.clear();
        let mut size = 0u32;
        let mut count = 0u32;
        let _ = unsafe { PdhGetFormattedCounterArrayW(c.0, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), &mut size, &mut count, None) };
        if size == 0 {
            return false;
        }
        let mut buf = vec![0u8; size as usize + 64];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        let r = unsafe { PdhGetFormattedCounterArrayW(c.0, PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000), &mut size, &mut count, Some(items)) };
        if r != 0 {
            return false;
        }
        for i in 0..count as usize {
            let it = unsafe { &*items.add(i) };
            if it.FmtValue.CStatus != PDH_CSTATUS_VALID_DATA && it.FmtValue.CStatus != PDH_CSTATUS_NEW_DATA {
                continue;
            }
            let name = unsafe { it.szName.to_string() }.unwrap_or_default();
            let v = unsafe { it.FmtValue.Anonymous.doubleValue };
            if v.is_finite() {
                out.push((name, v));
            }
        }
        true
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.q);
        }
    }
}

#[allow(dead_code)]
pub(crate) fn wide_to_string(buf: &[u16]) -> String {
    from_wide(buf)
}
