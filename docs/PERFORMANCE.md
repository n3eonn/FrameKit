# Measured performance

Measured on the development machine (Ryzen 7 9800X3D, GeForce RTX 5070 Ti, 2560×1440 monitors,
Windows 11), release build, overlay showing the *Detailed hardware* preset (4 cards, 3 graphs, per-core bars,
about 90 nodes) on a 2560×1440 target. Numbers come from the tools in this repository, so you can
reproduce them:

```powershell
cargo build --release --workspace --examples
target\release\examples\probe.exe overlay 60 "" 60            # normal behavior
$env:STRESS=1; target\release\examples\probe.exe overlay 30 "" 60   # forced redraw every frame
```

| Scenario | Overlay CPU time per frame | Redraws/s | Process CPU (collector + overlay) | Working set |
| --- | --- | --- | --- | --- |
| Normal (redraw on change, 500 ms sensor interval) | 0.82–0.87 ms avg, ≤ 3.3 ms max (two 60 s runs) | 2 | 1.4–1.7 % of one core (≈ 0.1 % of the machine) | ≈ 82 MB |
| Worst case: full layout + redraw at 60 Hz | 0.63 ms avg, 1.5 ms max | 59 | 6.2 % of one core (0.39 % of the machine) | ≈ 82 MB |
| Full app with the editor window open and idle | — | — | 2.6 % of one core | 101 MB |

"Per frame" covers layout, display-list building, Direct2D drawing and `Present`, measured with QPC on the
overlay thread. The first frame after the device is created (about 0.6 s of one-time D3D11/DirectComposition
setup) is excluded. Sensor sampling takes about 3 ms per sample on the collector thread.

While a game presents frames and frame capture is active, the frame statistics change ten times per second,
so the overlay redraws at about 10 Hz (bounded by the configured refresh rate). Expect costs between the
two rows above. Closing the editor window (it stays in the tray) removes the editor's share.

## Design choices behind the numbers

- Sensor collection, ETW consumption and overlay rendering run on their own threads. The GPUI thread
  only reads snapshots.
- The overlay redraws only when telemetry or the document changes. While hidden (game not focused,
  minimized, hotkey) it does not render and polls window state at 10 Hz.
- The editor window is hidden (not destroyed) when FrameKit lives in the tray, so auto-switching and hotkeys
  keep working; while hidden it skips layout and drawing. The per-update layout no longer clones the document.
- Bounded buffers everywhere: 1200 samples per metric history, 4096 frametimes, a 60 s frame-statistics
  window. DirectWrite text formats and layouts, expressions, icons and decoded images are cached.
- Graph series are bucketed to one point per pixel (keeping peaks) before drawing.

## A problem found by measuring

The first measurement showed occasional 0.5 s stalls inside `Present`, every 10–20 s. The cause was the
LibreHardwareMonitor provider retrying a WMI connection to a namespace that did not exist, which disturbed
the whole system. The provider now connects only while a LibreHardwareMonitor process is running, and the
stalls are gone (max frame 3.3 ms over 60 s). The overlay logs any frame slower than 50 ms to
`%APPDATA%\FrameKit\framekit.log`, with a breakdown.

## Round 2: many small changes

An audit against common Windows performance practice found no single big problem, but several small
sources of wasted work. Measured with `probe overlay 25 "" 60`, alternating old and new builds, five runs
each (release, same machine): process CPU **2.1 % → 1.2 % of one core** (old 1.75–2.31, new 0.87–1.62);
render time per frame is unchanged (about 0.8 ms). Run-to-run noise is large, so treat it as "roughly
40 % less".

- **Idle overlay loop.** When nothing needed drawing, the overlay thread woke every 2 ms (about 500 Hz) and
  ran the full window-tracking pass each time. It now wakes at 50–125 Hz. This is most of the saving.
- **Unchanged frames are not drawn.** If the display list equals the last one presented (steady fps, text-only
  overlays), the Direct2D pass, `Present` and DWM composition are skipped.
- **Background threads run below normal priority** (collector and overlay), so they never compete with the
  game for a core. The ETW consumer thread keeps normal priority so it cannot lose buffers.
- **Collector:** no telemetry write lock while no game is presenting; the 1 % / 0.1 % lows (a sort of the
  whole 60 s window) refresh once a second instead of ten times a second; the settings struct is no longer
  cloned on every 100 ms tick.
- **Hidden editor:** the ticker slows from 10 Hz to 4 Hz, skips the simulation, compares the target name
  without allocating, and gives its idle pages back to Windows after the window has been hidden for 5 s.
- **Editor:** the sensor browser copies only the values it shows (not every sensor's history buffer); the undo
  stack is a deque (no O(n) shift when it is full).
- **Build:** release profile uses fat LTO with one codegen unit.

Not changed on purpose (measured benefit too small or not testable without hardware): per-frame string keys
in the text caches, SipHash maps, the PDH two-call buffer pattern, caching the PCI mutex handle (needs a
PawnIO machine), the LibreHardwareMonitor sensor table (needs LibreHardwareMonitor), and `panic = "abort"`
(it would turn a panic on a worker thread into a crash).
