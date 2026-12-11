//! Real frame timing from Event Tracing for Windows — the same providers PresentMon uses.
//!
//! A real-time ETW session listens to:
//! * `Microsoft-Windows-DXGI`    Present_Start (42), PresentMultiplaneOverlay_Start (55)
//! * `Microsoft-Windows-D3D9`    Present_Start (1)
//! * `Microsoft-Windows-DxgKrnl` Present_Info (184) — fallback for APIs that present via
//!   the kernel (OpenGL, some Vulkan paths)
//!
//! Only event headers (process id, QPC timestamp) and the swap-chain pointer / flags of
//! runtime events are read. Nothing is injected into the game. Starting an ETW session
//! needs administrator rights or membership in the "Performance Log Users" group.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use parking_lot::Mutex;
use windows::core::{GUID, PWSTR};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Diagnostics::Etw::*;

use crate::util::{qpc_to_secs, Wide};

const SESSION_NAME: &str = "FrameKit Frame Capture";

const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9);
const DXGKRNL: GUID = GUID::from_u128(0x802EC45A_1E99_4B83_9920_87C98277BA9D);

const DXGI_PRESENT_START: u16 = 42;
const DXGI_PRESENT_MPO_START: u16 = 55;
const D3D9_PRESENT_START: u16 = 1;
const DXGKRNL_PRESENT_INFO: u16 = 184;

const DXGI_PRESENT_TEST: u32 = 0x1;
const D3DPRESENT_DONOTWAIT_TEST: u32 = 0; // D3D9 has no test-only flag that skips a present

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresentSource {
    Dxgi,
    D3d9,
    Kernel,
}

#[derive(Clone, Copy, Debug)]
pub struct PresentEvent {
    pub t: f64,
    pub source: PresentSource,
    /// Swap chain pointer for runtime events (distinguishes multiple swap chains).
    pub key: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EtwState {
    Running,
    NeedsElevation,
    Failed(String),
}

#[derive(Default)]
struct Inbox {
    /// Present events of the target process since the last drain.
    events: Vec<PresentEvent>,
    /// Present counts per process since the last drain (for game detection):
    /// (runtime DXGI/D3D9 presents, kernel presents).
    counts: HashMap<u32, (u32, u32)>,
}

struct Ctx {
    target: AtomicU32,
    inbox: Mutex<Inbox>,
}

pub struct FrameCapture {
    ctx: Arc<Ctx>,
    control: CONTROLTRACE_HANDLE,
    thread: Option<JoinHandle<()>>,
    stopped: AtomicBool,
}

// The session handle is a plain integer; access is synchronized by `stop`.
unsafe impl Send for FrameCapture {}
unsafe impl Sync for FrameCapture {}

fn props_buffer() -> (Vec<u64>, *mut EVENT_TRACE_PROPERTIES) {
    let name_bytes = (SESSION_NAME.len() + 1) * 2;
    let size = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() + name_bytes + 16;
    let mut buf = vec![0u64; size.div_ceil(8)];
    let p = buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES;
    unsafe {
        (*p).Wnode.BufferSize = size as u32;
        (*p).Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        (*p).Wnode.ClientContext = 1; // QPC timestamps
        (*p).LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        (*p).BufferSize = 64; // KB
        (*p).MinimumBuffers = 8;
        (*p).MaximumBuffers = 64;
        (*p).FlushTimer = 1; // seconds; events still arrive as buffers fill
        (*p).LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    }
    (buf, p)
}

fn stop_session_by_name() {
    let (_buf, p) = props_buffer();
    let name = Wide::new(SESSION_NAME);
    unsafe {
        let _ = ControlTraceW(CONTROLTRACE_HANDLE::default(), name.pcwstr(), p, EVENT_TRACE_CONTROL_STOP);
    }
}

/// Enables a provider limited to the given event ids.
fn enable(handle: CONTROLTRACE_HANDLE, guid: &GUID, any: u64, ids: &[u16]) -> WIN32_ERROR {
    // EVENT_FILTER_EVENT_ID { BOOLEAN FilterIn; UCHAR Reserved; USHORT Count; USHORT Events[]; }
    let mut filter: Vec<u8> = vec![1, 0];
    filter.extend_from_slice(&(ids.len() as u16).to_le_bytes());
    for id in ids {
        filter.extend_from_slice(&id.to_le_bytes());
    }
    let desc = EVENT_FILTER_DESCRIPTOR {
        Ptr: filter.as_ptr() as u64,
        Size: filter.len() as u32,
        Type: EVENT_FILTER_TYPE_EVENT_ID,
    };
    let params = ENABLE_TRACE_PARAMETERS {
        Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
        EnableProperty: EVENT_ENABLE_PROPERTY_IGNORE_KEYWORD_0,
        ControlFlags: 0,
        SourceId: GUID::zeroed(),
        EnableFilterDesc: &desc as *const _ as *mut _,
        FilterDescCount: 1,
    };
    unsafe {
        EnableTraceEx2(
            handle,
            guid,
            EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
            TRACE_LEVEL_INFORMATION as u8,
            any,
            0,
            0,
            Some(&params),
        )
    }
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    let Some(r) = (unsafe { record.as_ref() }) else { return };
    let ctx = r.UserContext as *const Ctx;
    let Some(ctx) = (unsafe { ctx.as_ref() }) else { return };
    let h = &r.EventHeader;
    let id = h.EventDescriptor.Id;
    let source = if h.ProviderId == DXGI && (id == DXGI_PRESENT_START || id == DXGI_PRESENT_MPO_START) {
        PresentSource::Dxgi
    } else if h.ProviderId == D3D9 && id == D3D9_PRESENT_START {
        PresentSource::D3d9
    } else if h.ProviderId == DXGKRNL && id == DXGKRNL_PRESENT_INFO {
        PresentSource::Kernel
    } else {
        return;
    };
    let mut key = 0u64;
    if source != PresentSource::Kernel && !r.UserData.is_null() {
        // Payload: pSwapChain (pointer), Flags (u32), ...
        let ptr64 = (h.Flags as u32 & EVENT_HEADER_FLAG_64_BIT_HEADER) != 0;
        let psize = if ptr64 { 8 } else { 4 };
        let len = r.UserDataLength as usize;
        let data = unsafe { std::slice::from_raw_parts(r.UserData as *const u8, len) };
        if len >= psize {
            key = if ptr64 {
                u64::from_le_bytes(data[..8].try_into().unwrap_or_default())
            } else {
                u32::from_le_bytes(data[..4].try_into().unwrap_or_default()) as u64
            };
        }
        if len >= psize + 4 {
            let flags = u32::from_le_bytes(data[psize..psize + 4].try_into().unwrap_or_default());
            let test = match source {
                PresentSource::Dxgi => DXGI_PRESENT_TEST,
                _ => D3DPRESENT_DONOTWAIT_TEST,
            };
            if test != 0 && flags & test != 0 {
                return; // occlusion test, not a frame
            }
        }
    }
    let pid = h.ProcessId;
    let t = qpc_to_secs(h.TimeStamp);
    let target = ctx.target.load(Ordering::Relaxed);
    let mut inbox = ctx.inbox.lock();
    let c = inbox.counts.entry(pid).or_insert((0, 0));
    if source == PresentSource::Kernel {
        c.1 += 1;
    } else {
        c.0 += 1;
    }
    if target != 0 && pid == target && inbox.events.len() < 100_000 {
        inbox.events.push(PresentEvent { t, source, key });
    }
}

impl FrameCapture {
    /// Starts the ETW session. Fails with `NeedsElevation` without administrator rights.
    pub fn start() -> Result<FrameCapture, EtwState> {
        let name = Wide::new(SESSION_NAME);
        let mut handle = CONTROLTRACE_HANDLE::default();
        let (mut buf, mut p) = props_buffer();
        let mut err = unsafe { StartTraceW(&mut handle, name.pcwstr(), p) };
        if err == ERROR_ALREADY_EXISTS {
            // A previous run did not shut down cleanly.
            stop_session_by_name();
            let fresh = props_buffer();
            buf = fresh.0;
            p = fresh.1;
            err = unsafe { StartTraceW(&mut handle, name.pcwstr(), p) };
        }
        drop(buf);
        // A stale session left by an elevated run can only be stopped with elevation.
        if err == ERROR_ACCESS_DENIED || (err == ERROR_ALREADY_EXISTS && !crate::util::is_elevated()) {
            return Err(EtwState::NeedsElevation);
        }
        if err.0 == 1450 {
            // ERROR_NO_SYSTEM_RESOURCES: every ETW session slot (64 by default) is taken.
            return Err(EtwState::Failed(
                "Windows has no free event-tracing sessions (all 64 are in use by other tools, e.g. capture or monitoring software). Close some of them, or restart Windows.".into(),
            ));
        }
        if err != ERROR_SUCCESS {
            return Err(EtwState::Failed(format!("StartTrace failed ({})", err.0)));
        }
        let mut failures = Vec::new();
        for (guid, any, ids, label) in [
            (&DXGI, 0x8000_0000_0000_0002u64, &[DXGI_PRESENT_START, DXGI_PRESENT_MPO_START][..], "DXGI"),
            (&D3D9, 0x8000_0000_0000_0002u64, &[D3D9_PRESENT_START][..], "D3D9"),
            (&DXGKRNL, 0x0000_0000_0800_0001u64, &[DXGKRNL_PRESENT_INFO][..], "DxgKrnl"),
        ] {
            let e = enable(handle, guid, any, ids);
            if e != ERROR_SUCCESS {
                failures.push(format!("{label}: {}", e.0));
            }
        }
        if failures.len() == 3 {
            stop_session_by_name();
            return Err(EtwState::Failed(format!("could not enable providers ({})", failures.join(", "))));
        }
        let ctx = Arc::new(Ctx {
            target: AtomicU32::new(0),
            inbox: Mutex::new(Inbox::default()),
        });
        let ctx_ptr = Arc::as_ptr(&ctx) as usize;
        let thread = std::thread::Builder::new()
            .name("framekit-etw".into())
            .spawn(move || {
                let mut name = Wide::new(SESSION_NAME);
                let mut logfile = EVENT_TRACE_LOGFILEW {
                    LoggerName: PWSTR(name.0.as_mut_ptr()),
                    Anonymous1: EVENT_TRACE_LOGFILEW_0 {
                        ProcessTraceMode: PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP,
                    },
                    Anonymous2: EVENT_TRACE_LOGFILEW_1 {
                        EventRecordCallback: Some(on_event),
                    },
                    Context: ctx_ptr as *mut _,
                    ..Default::default()
                };
                let h = unsafe { OpenTraceW(&mut logfile) };
                if h.Value == u64::MAX {
                    crate::util::log("ETW: OpenTrace failed");
                    return;
                }
                let e = unsafe { ProcessTrace(&[h], None, None) };
                if e != ERROR_SUCCESS {
                    crate::util::log(format!("ETW: ProcessTrace ended ({})", e.0));
                }
                unsafe {
                    let _ = CloseTrace(h);
                }
            })
            .map_err(|e| EtwState::Failed(e.to_string()))?;
        if !failures.is_empty() {
            crate::util::log(format!("ETW: some providers failed: {}", failures.join(", ")));
        }
        Ok(FrameCapture {
            ctx,
            control: handle,
            thread: Some(thread),
            stopped: AtomicBool::new(false),
        })
    }

    pub fn set_target(&self, pid: u32) {
        if self.ctx.target.swap(pid, Ordering::Relaxed) != pid {
            self.ctx.inbox.lock().events.clear();
        }
    }

    /// Takes the target's present events and the per-process present counts
    /// `(runtime DXGI/D3D9, kernel)`. A DXGI game produces both, so combine them with max, not sum.
    pub fn drain(&self, events: &mut Vec<PresentEvent>, counts: &mut HashMap<u32, (u32, u32)>) {
        let mut inbox = self.ctx.inbox.lock();
        events.clear();
        events.append(&mut inbox.events);
        counts.clear();
        counts.extend(inbox.counts.drain());
    }

    pub fn stop(&mut self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let (_buf, p) = props_buffer();
        unsafe {
            let _ = ControlTraceW(self.control, None, p, EVENT_TRACE_CONTROL_STOP);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for FrameCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Chooses which events of the target to count as frames: runtime (DXGI/D3D9) events
/// win over kernel events, and the busiest swap chain wins when there are several.
#[derive(Default)]
pub struct PresentFilter {
    current: Option<(PresentSource, u64)>,
    last_runtime: f64,
    counts: HashMap<(PresentSource, u64), u32>,
}

impl PresentFilter {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Returns timestamps of accepted presents and whether the stream switched (the
    /// analyzer should then be reset).
    pub fn filter(&mut self, events: &[PresentEvent], out: &mut Vec<f64>) -> bool {
        out.clear();
        self.counts.clear();
        for e in events {
            *self.counts.entry((e.source, e.key)).or_insert(0) += 1;
            if e.source != PresentSource::Kernel {
                self.last_runtime = self.last_runtime.max(e.t);
            }
        }
        let newest = events.iter().map(|e| e.t).fold(f64::NEG_INFINITY, f64::max);
        let runtime_active = newest.is_finite() && newest - self.last_runtime < 1.0;
        let best = self
            .counts
            .iter()
            .filter(|((s, _), _)| !runtime_active || *s != PresentSource::Kernel)
            .max_by_key(|(_, c)| **c)
            .map(|(k, _)| *k);
        let mut switched = false;
        if let Some(b) = best {
            let keep = self.current.is_some_and(|c| self.counts.get(&c).copied().unwrap_or(0) * 2 >= self.counts[&b]);
            if !keep && self.current != Some(b) {
                switched = self.current.is_some();
                self.current = Some(b);
            }
        }
        if let Some(cur) = self.current {
            out.extend(events.iter().filter(|e| (e.source, e.key) == cur).map(|e| e.t));
        }
        switched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(t: f64, source: PresentSource, key: u64) -> PresentEvent {
        PresentEvent { t, source, key }
    }

    #[test]
    fn runtime_events_win_over_kernel() {
        let mut f = PresentFilter::default();
        let mut out = Vec::new();
        let evs: Vec<_> = (0..10)
            .flat_map(|i| {
                [
                    ev(i as f64 * 0.01, PresentSource::Dxgi, 7),
                    ev(i as f64 * 0.01 + 0.001, PresentSource::Kernel, 0),
                ]
            })
            .collect();
        f.filter(&evs, &mut out);
        assert_eq!(out.len(), 10);
    }

    #[test]
    fn busiest_swapchain_wins() {
        let mut f = PresentFilter::default();
        let mut out = Vec::new();
        let mut evs: Vec<_> = (0..20).map(|i| ev(i as f64 * 0.01, PresentSource::Dxgi, 1)).collect();
        evs.extend((0..3).map(|i| ev(i as f64 * 0.05, PresentSource::Dxgi, 2)));
        f.filter(&evs, &mut out);
        assert_eq!(out.len(), 20);
    }

    #[test]
    fn kernel_only_apps_still_counted() {
        let mut f = PresentFilter::default();
        let mut out = Vec::new();
        let evs: Vec<_> = (0..5).map(|i| ev(10.0 + i as f64 * 0.01, PresentSource::Kernel, 0)).collect();
        f.filter(&evs, &mut out);
        assert_eq!(out.len(), 5);
    }
}
