# Game compatibility

FrameKit is an **external** overlay: a separate, topmost, click-through window placed over the game's
client area. It never injects code, hooks graphics APIs, or reads or writes game memory. Game processes
are only queried for their executable path (`PROCESS_QUERY_LIMITED_INFORMATION`), and icons are read from
the executable file on disk.

| Presentation mode | Overlay visible? |
| --- | --- |
| Windowed | Yes |
| Borderless fullscreen | Yes |
| "Exclusive" fullscreen under Windows fullscreen optimizations (default for DX10/11/12 flip-model games on Windows 10/11) | Yes. Windows composes the overlay. The game may lose independent flip while the overlay is shown, which can add a little latency. |
| True exclusive fullscreen (fullscreen optimizations disabled, many DX9 games, some older titles) | No. The display is owned by the game and no other window can appear over it without injection. Use borderless mode. |
| Vulkan / OpenGL | Overlay: yes in windowed/borderless. FPS: measured from DxgKrnl present events when the app presents through the kernel. Some driver paths may not emit them, and FPS then shows N/A. |
| OpenGL fullscreen with a window that covers the monitor exactly (e.g. Minecraft, also with "borderless" mods) | Often no. NVIDIA's legacy OpenGL present path sends such a window straight to the display, past the Windows compositor. Fix: use a real windowed mode (Cubes Without Borders: fullscreen type "Windowed"), or set NVIDIA Control Panel → Manage 3D settings → Program settings → `javaw.exe` → "Vulkan/OpenGL present method" = "Prefer layered on DXGI Swapchain". |
| UWP / Microsoft Store games | Overlay: yes (window tracking works). FPS: yes when elevated. |

## Anti-cheat

FrameKit uses only standard, documented user-mode APIs (window enumeration, ETW, performance counters,
NVML) and creates its own window. It does not bypass or interact with anti-cheat systems. Some anti-cheat
software may still dislike topmost windows or ETW sessions in general. If a game refuses to run with
overlays, close FrameKit for that game.

## Window tracking

The overlay follows the target's client rectangle (physical pixels; the process is per-monitor DPI aware),
including moves between monitors with different DPI, resizing and resolution changes. It hides when the
game is minimized or, by default, when the game is not in the foreground (Settings → Overlay → Show).
When the game exits, FrameKit waits and re-attaches when an executable with the same name starts.

Auto-detection treats a window as a game when its executable is in a typical game library folder
(Steam, Epic, GOG, Xbox, Riot, Ubisoft, EA, Battle.net, `\Games\`), or when it covers its monitor and
presents frames (or ETW is unavailable). Browsers and desktop apps are never auto-detected, even when they
play fullscreen video: known executables, Gecko browsers (`xul.dll` next to the exe) and Electron/CEF apps
(`resources.pak` with `chrome_100_percent.pak`) are excluded unless they run from a game library folder.

## Known limitations

- HDR games: the overlay is drawn in SDR (8-bit BGRA). Colors look correct but are not HDR-boosted.
- Screen capture tools capture the overlay like any other window.
- Multiple overlay targets at once are not supported. One target per session (monitor or window).
