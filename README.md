<p align="center"><img src="app/assets/brand/logo-512.png" alt="FrameKit" width="256"></p>

<p align="center">
  A lightweight, fully customizable real-time performance overlay for Windows games, written in Rust.
</p>

<p align="center">
  <a href="https://github.com/N3EONN/FrameKit/releases/latest"><b>Download the latest release</b></a>
</p>

![The FrameKit editor](docs/images/editor.png)

- **Editor**: a Figma-style canvas built with [GPUI](https://gpui.rs) and gpui-component (via `gpui-kit`).
- **Overlay**: a separate click-through window drawn with Direct2D on a DirectComposition swap chain.
- **Data**: real measurements only — NVML, AMD ADL, DXGI, the WDDM kernel GPU perf data (temperature and clocks
  on NVIDIA, AMD and Intel), the Windows energy meter (CPU power without a driver on Windows 11), laptop
  firmware sensors (MSI, Lenovo, ASUS, Acer, Dell/Alienware, HP), battery and power mode, Windows performance
  counters (PDH), ETW present events (the same events PresentMon uses), and optional HWiNFO /
  LibreHardwareMonitor sensors. Hybrid-laptop dGPUs are not woken. See [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md#laptops). Anything that
  cannot be measured shows **N/A**.

No Electron, webviews or C#, and nothing is injected into game processes.

## Download and install

1. Download **`FrameKit-Setup.exe`** from the [latest release](https://github.com/N3EONN/FrameKit/releases/latest)
   and run it. It installs FrameKit for your Windows account into `%LOCALAPPDATA%\Programs\FrameKit` (no
   administrator rights needed), adds Start Menu and desktop shortcuts and an entry under
   **Settings → Apps**. The setup is not code-signed, so Windows SmartScreen may show *"Windows protected
   your PC"*: click **More info → Run anyway**.
2. Start FrameKit. It asks for administrator rights (UAC). They are needed for FPS/frametimes and CPU
   temperature/power. Everything else also works without them; see [docs/PERMISSIONS.md](docs/PERMISSIONS.md).

Prefer no installation? The release also has the portable `FrameKit.exe`: put it anywhere and start it.

Requirements: Windows 10 or 11 (x64) and a DirectX 11 capable GPU. Settings, profiles and the log live in
`%APPDATA%\FrameKit`. To uninstall, use **Settings → Apps → FrameKit → Uninstall** (it asks whether to
keep your profiles and settings); for the portable exe, delete it and that folder.

FrameKit checks this repository's releases at start and asks before updating (Settings → Updates). An update
downloads the new `FrameKit.exe`, verifies its published SHA-256, replaces the old file and restarts.

**Hardware reports (opt-in).** If FPS or a sensor doesn't work on your PC, turn on Settings → Diagnostics.
FrameKit then suggests a report when it finds such a problem (or click **View report…**). The report lists
FrameKit's version, the Windows build, the PC model, CPU, GPUs and which sensors and FPS sources work. It
contains no user, computer or window names and no file paths. Nothing is sent automatically: **Send on
GitHub** opens a new issue in your browser with the report on the clipboard, and you submit it yourself.

## Quick start

1. Pick a game in the toolbar's target dropdown, or leave **Auto-detect game** on.
2. Pick or edit a profile (four presets are created on first start), or add widgets from the left panel.
3. Click **Activate overlay**. Toggle it in game with **Ctrl+Shift+F10** (configurable).

CPU temperature/power also need a one-time PawnIO setup (Settings → CPU temperature & power). Alternatively
add your account to the *Performance Log Users* group for FPS without elevation. See
[docs/PERMISSIONS.md](docs/PERMISSIONS.md).

The overlay works in windowed, borderless and (on Windows 10/11) most "fullscreen" games. Some OpenGL games
in exact-fullscreen windows (e.g. Minecraft) need a windowed mode; see
[docs/COMPATIBILITY.md](docs/COMPATIBILITY.md).

| Graph overlay | Compact performance bar |
| --- | --- |
| ![Graph overlay preset](docs/images/graphs.png) | ![Compact performance bar preset](docs/images/compact.png) |

*Screenshots use the editor's simulated preview over a generated backdrop.*

## Features

- **Target selection**: searchable list of windows with icons, executable, pid and size; likely games
  first; whole-monitor targets; automatic re-attach when the game starts again; follows window
  movement, resizing, focus, minimizing and DPI.
- **Editor**: unlimited widgets, drag/resize with 8 handles (also around a multi-selection), scale mode
  (`K`, on by default: resizing scales text sizes, spacing and line widths with the box, for one or several
  elements at once; hold Ctrl while dragging to invert), multi-select (shift-click, marquee), group /
  ungroup (Ctrl+G / Ctrl+Shift+G), nested containers, duplicate, copy/paste, reorder (drag in the Layers
  panel, `[` `]`), lock/hide, undo/redo (200 steps), zoom/pan, alignment guides and grid snapping, 9-point
  screen anchors, exact X/Y/W/H input (accepts arithmetic like `1920/2`), align and distribute tools,
  reference screenshot (load a file or capture the target), preview mode.
- **Widgets**: numeric value, text with live `{metric}` templates, line/area/bar graphs, bar chart
  (e.g. per-core load), progress bar, circular gauge, rectangle, divider, image, icon, container.
  Smart widgets (GPU, CPU, FPS & frametime, memory, compact bar, temperatures, network) are ordinary
  groups of these primitives: every child can be removed, retargeted, restyled or rearranged.
- **Auto layout**: row/column containers with padding, spacing, alignment, distribution, hug/fixed/fill
  sizing, clipping, background and border.
- **Styling**: font family/size/weight, colors with alpha, opacity, radius, padding, prefixes/suffixes,
  decimals, unit display (auto/hidden/custom, byte scale, Fahrenheit), graph history, thickness, auto or
  manual scale, grid lines, conditional colors (threshold or expression) and conditional visibility.
- **Expressions**: a small, safe language (`x / 1024`, `max(gpu.temp, gpu.hotspot)`,
  `fps < 60 && gpu.util > 95`) with no loops, assignments or side effects.
- **Profiles**: unlimited, per-game assignment with automatic switching, a default profile,
  duplicate, import/export (`.framekit.json`), autosave (one second after the last change).
- **Benchmark recordings**: Record button or Ctrl+Shift+F11 in game; every frametime plus GPU/CPU sensors to
  CSV, a summary with average FPS, 1% / 0.1% lows, worst frame and stutters, and a REC timer on the overlay.
  See [docs/SENSORS.md](docs/SENSORS.md#benchmark-recordings).
- **Themes**: four editor themes (Dark, Midnight, Graphite, Light) with accent presets, and seven one-click
  overlay styles that restyle a whole profile (undoable). See [docs/THEMES.md](docs/THEMES.md).
- **Command palette**: Ctrl+K searches every action. The editor remembers its window position and offers a UI size
  setting (85–150 %). Hover an overlay style to preview it before applying.
- **Overlay size**: *Auto* (new installs) draws the overlay in proportion to the game's height, so a layout
  designed at 1080p looks the same at 1440p or 4K; fixed sizes 75–150 % are available. Existing installs keep 100 %.
- **Battery card** (laptops): charge, state, time left, power mode and CPU/GPU power in one smart widget.
- **Tray mode that really runs**: starting in the tray or closing the window to the tray only hides it. Profile
  auto-switching, the record hotkey and the overlay settings keep working, and a hidden window does no layout or
  drawing. A damaged `settings.json` is kept as `settings.json.bad` instead of being overwritten.
- **Start with Windows**: *Settings → Overlay → Login*. Starts in the tray, never shows a UAC prompt at login.
- **Shortcuts**: F1 shows every keyboard shortcut; destructive actions (delete profile, reset settings) ask first.
- **Sensor browser**: every sensor with its source API, device, live value, unit and availability
  (with the reason when unavailable). Choose the GPU and the CPU temperature sensor in Settings.
- **System tray**, single instance, global show/hide hotkey, configurable refresh rates.

## Anti-cheat

FrameKit is an external overlay: it only uses documented user-mode APIs and its own window, and never
reads or writes game memory. It does not bypass or interact with anti-cheat systems. Details in
[docs/COMPATIBILITY.md](docs/COMPATIBILITY.md).

## Building from source

Requires a recent stable Rust toolchain (MSVC) on Windows.

```powershell
cargo run --release -p framekit
```

| Crate | Purpose |
| --- | --- |
| `crates/core` | Platform-independent model: document tree, layout engine, display list, metrics, expressions, frame statistics, presets, profiles. Fully unit tested. |
| `crates/native` | Windows layer: sensor collectors, ETW frame capture, window tracking, DirectWrite measuring, the Direct2D/DirectComposition overlay. |
| `app` | The GPUI editor (`FrameKit.exe`). |
| `installer` | `FrameKit-Setup.exe`: per-user installer that embeds the release `FrameKit.exe`. |

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), [docs/SENSORS.md](docs/SENSORS.md),
[docs/COMPATIBILITY.md](docs/COMPATIBILITY.md), [docs/PERMISSIONS.md](docs/PERMISSIONS.md) and
[docs/PERFORMANCE.md](docs/PERFORMANCE.md).

### Development

```powershell
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
cargo build --release
```

Release files (the setup embeds the FrameKit.exe named by `FRAMEKIT_SETUP_PAYLOAD`; without it the
setup is built empty and only reports that):

```powershell
cargo build --release -p framekit --target-dir target/dist-build
$env:FRAMEKIT_SETUP_PAYLOAD = "target\dist-build\release\FrameKit.exe"
cargo build --release -p framekit-setup --target-dir target/dist-build
```

The app icon (exe, window, taskbar, tray) and the toolbar mark are generated from
`app/assets/brand/framekit-logo.webp`. After changing the artwork, regenerate them with
`cargo run -p framekit --example brand_assets`. `app/build.rs` embeds `framekit.ico` as icon resource 1.

Diagnostics:

```powershell
cargo run -p framekit-native --example probe                 # live sensor values and availability
cargo run -p framekit-native --example gpu_kmt               # kernel GPU perf data next to NVML, per adapter
cargo run -p framekit-native --example probe -- overlay 20   # show the overlay on monitor 1 and measure it
cargo run -p framekit-native --example probe -- frames game.exe   # frame statistics (run elevated)
target\debug\FrameKit.exe --selftest C:\temp\framekit-selftest --data-dir C:\temp\framekit-data   # scripted editor test with screenshots
```

The README screenshots come from the same harness:
`$env:FRAMEKIT_README_SHOTS=1; target\debug\FrameKit.exe --selftest C:\temp\shots --data-dir C:\temp\shots-data`.

## License

MIT, see [LICENSE](LICENSE). Icons: [Lucide](https://lucide.dev) (ISC, see `app/assets/LICENSE-LUCIDE`).
