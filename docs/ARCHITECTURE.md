# Architecture

```
            ┌──────────────── FrameKit.exe ─────────────────────────────────┐
            │                                                                │
  GPUI main thread              collector thread            overlay thread   │
  ───────────────               ────────────────            ──────────────   │
  editor UI (canvas,            NVML / DXGI / PDH /         target tracking  │
  panels, popovers)             GlobalMemoryStatusEx /      hotkey (WM_HOTKEY)
        │                       GetIfTable2 / HWiNFO SHM /  layout + display │
        │ document (Arc)        LHM WMI, frame statistics   list → Direct2D  │
        ▼                              │                    → DXGI swap chain │
   Shared { overlay config, telemetry, status }  ◄──────────  → DComp visual  │
        ▲                              ▲                                     │
        │                     ETW consumer thread                            │
        │                     (ProcessTrace: DXGI/D3D9/DxgKrnl presents)     │
            └────────────────────────────────────────────────────────────────┘
```

## One model, two renderers

The editor and the overlay share the same pipeline from `framekit-core`:

1. `model::Document` — a tree of containers and widgets (serialized in profiles).
2. `layout::layout()` — measures text with a `TextMeasurer` and arranges nodes (anchors, absolute
   positioning, row/column auto layout, hug/fixed/fill). Both sides use the DirectWrite measurer
   from `framekit-native`, so sizes are identical.
3. `display::build()` — produces a flat `DisplayList` of rectangles, text runs (positioned by
   baseline), polylines, polygons, images and clips.
4. Painting: `app/src/paint.rs` maps the list to GPUI primitives on the canvas;
   `crates/native/src/overlay.rs` maps it to Direct2D. Text is DirectWrite in both cases.

What you see on the canvas is the same display list the game shows.

## Threads and data flow

- **Collector** (`native/collector.rs`): runs a 100 ms frame tick (drains ETW events, updates FPS
  statistics) and a full sensor sample at the configured interval (default 500 ms). It writes into
  `Shared::telemetry` under a short write lock. Histories are bounded ring buffers (`metrics::History`:
  1200 samples per metric, 4096 frametimes).
- **ETW consumer** (`native/etw.rs`): a real-time session receives only event headers plus the swap-chain
  pointer and flags of present events, filtered by event id in the kernel. Events of the target process
  go into a small inbox; per-process present counts feed game detection.
- **Overlay** (`native/overlay.rs`): polls the target's client rectangle, focus, minimized state and DPI,
  repositions its window, and redraws only when telemetry or the document changed, at most at the
  configured rate. While hidden it does not render and polls at 10 Hz.
- **Editor** (`app`): never blocks on native work. It reads telemetry snapshots, publishes the document
  (`Arc<Document>` plus a revision number) on every edit, and autosaves.

## Unsafe code and resources

All FFI lives in `crates/native`. COM objects are reference counted by `windows-rs`; handles are wrapped in
`OwnedHandle`; mapped views (HWiNFO) are unmapped on drop; the ETW session is stopped on drop and a stale
session from a crash is stopped before a new one starts. The core crate contains no unsafe code.

## Persistence

`%APPDATA%\FrameKit\settings.json` and `profiles\<id>.json`, written atomically (temp file + rename).
Imported or hand-edited documents are repaired (dangling ids, cycles, orphaned nodes) on load.
