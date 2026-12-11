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
