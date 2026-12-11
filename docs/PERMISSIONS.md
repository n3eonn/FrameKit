# Permissions

| Feature | Requirement |
| --- | --- |
| Overlay, window tracking, hotkey, editor | Standard user |
| GPU (NVML, DXGI, WDDM counters, D3DKMT perf data), CPU utilization/clock, RAM, disk, network | Standard user |
| FPS, frametimes, 1%/0.1% lows, frame pacing (ETW real-time session) | Administrator, **or** membership in the local *Performance Log Users* group |
| CPU temperature and package power (built in, via PawnIO) | Administrator, plus the PawnIO driver and its two signed modules (one-time setup) |
| GPU hotspot, AMD/Intel GPU power in watts | Optional external provider: HWiNFO (shared memory on) or LibreHardwareMonitor |

## How FrameKit gets administrator rights

By default FrameKit asks for administrator rights when it starts, with the normal UAC prompt. It never
elevates silently. If you decline, it keeps running and shows a notice under the toolbar with a
**Restart as administrator** button. Turn this off in **Settings → Administrator rights → At start**.

- **Administrator accounts** can enable **No prompt**, which creates a scheduled task ("FrameKit
  (elevated)", highest privileges, run on demand) after one UAC prompt. Later starts go through the task
  with no prompt.
- **Standard accounts** elevate with another account's credentials (for example `PC\Main`). The elevated
  FrameKit then runs as that account, so FrameKit passes your data folder along (`--data-dir`) and keeps
  using *your* profiles and settings in `%APPDATA%\FrameKit`. The no-prompt task is not offered in this
  setup, because a task cannot elevate a standard account.

## Start with Windows

**Settings → Overlay → Login** adds a value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
(`FrameKit.exe --tray --autostart`), so it starts in the tray and never opens the window at login. A
Run entry cannot start elevated without a prompt, and FrameKit never shows UAC at login. If administrator
rights are on and your account can use a scheduled task, turning the toggle on also creates a second
task, "FrameKit (autostart)" (at logon, highest privileges), after one UAC prompt; login then starts
elevated with no prompt. Otherwise the login start runs without administrator rights (frame timing and CPU
sensors show N/A until you restart as administrator). Turning the toggle off, or uninstalling, removes both.

A second launch of FrameKit (elevated or not) only brings the running copy to the front.

## Frame timing without administrator rights

Members of *Performance Log Users* can capture frames without elevation (sign out and in after joining):

```powershell
net localgroup "Performance Log Users" $env:USERNAME /add
```

(On localized Windows the group name is localized, e.g. *Leistungsprotokollbenutzer*. Its SID is
`S-1-5-32-559`.) CPU temperature/power still need an elevated FrameKit.

## CPU temperature and power setup (PawnIO)

Windows has no API for CPU temperature or power. (On Windows 11 FrameKit shows CPU package power from the Windows energy meter without any setup, and some gaming laptops report CPU temperature through their firmware; see SENSORS.md.) For CPU temperature on every PC FrameKit reads the CPU's thermal and energy registers
through [PawnIO](https://pawnio.eu), the signed, open-source driver LibreHardwareMonitor uses. FrameKit
ships no driver of its own. **Settings → CPU temperature & power** walks through it:

1. *Install PawnIO*: downloads the official signed installer (`github.com/namazso/PawnIO.Setup`, release
   2.2.0, `PawnIO_setup.exe`) with `curl.exe`, checks it against a pinned SHA-256 and starts it. You
   confirm the installer (and its UAC prompt if FrameKit is not elevated). winget is not needed. You can
   also install PawnIO yourself from [pawnio.eu](https://pawnio.eu).
2. *Download signed modules*: fetches the official release
   (`github.com/namazso/PawnIO.Modules`, `release_0_2_12.zip`, 83 KB, LGPL-2.1) with the `curl.exe` and
   `tar.exe` that ship with Windows. It keeps only `AMDFamily17.bin` and `IntelMSR.bin` in
   `%APPDATA%\FrameKit\pawnio`. Modules next to `FrameKit.exe` in a `pawnio` folder are also found.
3. Run FrameKit elevated.

The modules only allow-list reading the thermal, SMN temperature and RAPL energy registers FrameKit uses.
FrameKit is the only component that talks to the driver. Uninstall PawnIO from *Apps & features*.

If the driver is installed but does not start, FrameKit says so and mentions Memory integrity (Windows
Security → Device security → Core isolation) when it is on. On Windows on ARM PawnIO is not available.

## Laptop firmware sensors

On MSI, Lenovo, Acer, Dell/Alienware and HP gaming laptops FrameKit reads temperatures and fan speeds
through the manufacturer's WMI interface, which usually needs an elevated FrameKit. Only an allow-list of
read methods is ever called; FrameKit never changes fan, power or lighting settings.
