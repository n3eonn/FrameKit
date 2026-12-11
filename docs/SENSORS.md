# Sensors and metrics

Every value comes from a measurement. A metric that cannot be measured is **absent** and widgets show
`N/A` (never `0`). The editor's *Simulated preview* mode generates values only for layout work. It is
labeled on the canvas and never feeds the overlay.

Open **Sensor browser** (toolbar) to see every sensor on your machine with its source, live value and
the reason it is unavailable.

## Sources

| Area | Source | Notes |
| --- | --- | --- |
| GPU list, VRAM capacity | DXGI `EnumAdapters1` | Software adapters skipped. `gpu0`, `gpu1`… follow DXGI order. |
| NVIDIA GPU | NVML (`nvml.dll`, installed with the driver) | Utilization, temperature, core/memory clock, VRAM used/total, power, fan % and RPM. |
| Any GPU utilization | PDH `GPU Engine(*)\Utilization Percentage` | Summed per engine, max over engines (Task Manager method). |
| Any GPU VRAM used | PDH `GPU Adapter Memory(*)\Dedicated Usage` | System-wide dedicated usage. |
| Any GPU temperature, core/memory clock, power (% of limit), fan RPM | D3DKMT `QueryAdapterInfo` adapter and node perf data (`KMTQAITYPE_ADAPTERPERFDATA`, `NODEPERFDATA`), the source of Task Manager's GPU temperature | WDDM 2.4+ drivers (Windows 10 1803+). Drivers report what they support; unreported fields (0) stay N/A. Used for every GPU without NVML. Matches NVML within 1 °C and exactly on clocks on an RTX 5070 Ti. No elevation. |
| CPU model | Registry `ProcessorNameString` | |
| CPU utilization | PDH `Processor Information(*)\% Processor Utility` | Total and per logical processor (Task Manager values). |
| CPU clock | PDH `% Processor Performance` × `Processor Frequency` | Effective clock, total and per logical processor. |
| RAM | `GlobalMemoryStatusEx` | |
| Disk | PDH `PhysicalDisk(_Total)` | Read/write bytes/s, active time. |
| Network | `GetIfTable2` | Sum over connected *hardware* interfaces (no loopback/virtual duplicates). |
| FPS / frametimes | ETW: `Microsoft-Windows-DXGI` Present_Start (42) and PresentMultiplaneOverlay_Start (55), `Microsoft-Windows-D3D9` Present_Start (1), `Microsoft-Windows-DxgKrnl` Present_Info (184) | Same providers and event ids as PresentMon. Needs elevation. |
| CPU temperature (Tctl/Tdie, per-CCD on AMD Zen; package on Intel) and package power | **PawnIO** (built in): AMD SMN `0x59800` and CCD registers, RAPL `MSR_PKG_ENERGY_STAT`; Intel `IA32_PACKAGE_THERM_STATUS` with TjMax, RAPL `MSR_PKG_ENERGY_STATUS` | Needs the PawnIO driver, its signed modules and an elevated FrameKit (see PERMISSIONS.md). Formulas follow LibreHardwareMonitor and Linux k10temp. |
| GPU hotspot, AMD/Intel GPU power in watts, fans, voltages (and anything the driver does not report) | HWiNFO shared memory (`Global\HWiNFO_SENS_SM2`) or LibreHardwareMonitor WMI (`root\LibreHardwareMonitor`) | Optional external providers. Read-only. |
| FrameKit overhead | `GetProcessTimes`, `GetProcessMemoryInfo` | `framekit.cpu`, `framekit.cpu.core`, `framekit.mem`. |

All PDH counters are added with `PdhAddEnglishCounterW`, so they work on localized Windows.

## Frame statistics (definitions)

- **FPS**: 1000 / mean frametime of the presents in the last second before the newest present (ETW delivers
  events in batches up to about a second late, so the window is anchored to the newest event; a target is
  considered idle after 3 s without presents).
- **Average FPS**: presented frames / accumulated frame time since the target was acquired. Gaps longer
  than 5 s (loading screens, alt-tab) are not counted.
- **1% / 0.1% low**: 1000 / mean of the slowest 1% / 0.1% of frametimes in a rolling 60 s window.
  They need at least 100 / 1000 frames. Until then they are N/A.
- **Frametime**: mean of the last 8 present intervals. The frametime graph plots every frame, with peaks
  kept when it is downsampled to pixels.
- **Frame pacing**: mean absolute change between consecutive frametimes in the last second (jitter).

Frames are present-to-present intervals of the target process (`MsBetweenPresents` in PresentMon terms).
Runtime events (DXGI/D3D9) take precedence. Kernel events are used only for processes that present
without them. If a process has several swap chains, the busiest one is used. `DXGI_PRESENT_TEST` calls
are ignored.

## Unsupported or provider-only readings

| Reading | Status without a provider | Why |
| --- | --- | --- |
| CPU temperature | N/A until PawnIO is set up and FrameKit runs elevated | Windows has no supported API. ACPI thermal zones are not CPU temperatures, so they are deliberately not used. Intel per-core temperatures are not read (package only). |
| CPU package power | N/A until PawnIO is set up and FrameKit runs elevated | No supported Windows API. The first value appears after two samples (energy counter delta). |
| GPU hotspot temperature | N/A, *needs provider* (all vendors) | Not exposed by NVML on GeForce or by WDDM. |
| AMD / Intel GPU power in watts, fan % | N/A, *needs provider* | The kernel perf data gives power only as a share of the board limit (`gpu.power.pct`). Temperature, clocks and fan RPM come from it when the driver reports them. |
| FPS, frametimes, lows, pacing | N/A, *needs admin* | ETW real-time sessions need elevation or *Performance Log Users*. |
| Per-process GPU usage of the game | not offered | |

**AMD ADLX / Intel IGCL**: not integrated. Since 0.2.0 the vendor-neutral kernel perf data covers temperature,
clocks and power share on any WDDM 2.4+ GPU (validated on an RTX 5070 Ti against NVML and on an AMD Radeon
iGPU). Readings it lacks (watts, hotspot, voltages) still come from HWiNFO or LibreHardwareMonitor, which
override the kernel values when they provide the same reading.

## Benchmark recordings

The toolbar's **Record** button (or **Ctrl+Shift+F11** in game, configurable) records until pressed again.
While recording, the overlay shows a small *REC* timer at the top center. When it stops, FrameKit shows a
summary and writes three files to `Documents\FrameKit\Recordings`:

- `<game>_<time>.csv`: one row per sensor sample (`time_s`, FPS, frametime, GPU load/temperature/clock/power,
  VRAM, CPU load/temperature/clock/power, RAM). Values that were not measured are empty, never 0.
- `<game>_<time>_frames.csv`: every frametime (`MsBetweenPresents`), for tools such as CapFrameX.
- `<game>_<time>_summary.txt`: duration, frames, average FPS, 1% / 0.1% low (over the whole recording,
  same definitions as above), worst frame, stutters (frames over twice the median) and per-sensor avg/max.

## Choosing devices and sensors

- **Settings → Sensors → GPU** chooses which adapter `gpu.*` refers to. `gpu0.*`, `gpu1.*` always address
  a specific adapter.
- **Settings → Sensors → CPU temp** chooses the provider reading used for `cpu.temp`. *Automatic* prefers
  `CPU Package`, then `Tctl/Tdie`, then similar names.
- Any provider reading can be used directly by its id (`hw.hwinfo.<sensor>.<reading>`,
  `hw.lhm./amdcpu/0/temperature/2`) in widgets, expressions and text templates.

## Providers

- **HWiNFO**: enable *Settings → Shared Memory Support*. The free version limits shared memory to 12 hours
  per session. FrameKit opens the mapping read-only.
- **LibreHardwareMonitor**: run it as administrator so its driver can read the sensors. FrameKit queries
  the `root\LibreHardwareMonitor` WMI namespace. Builds without the WMI provider are not detected.
