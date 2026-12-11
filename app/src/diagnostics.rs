//! Opt-in hardware compatibility report (Settings → Diagnostics).
//!
//! The report lists what FrameKit found on this PC (Windows build, device model, CPU, GPUs,
//! frame capture and sensor availability) so support for more hardware can be added. It is
//! never sent automatically: the user sees it, and "Send on GitHub" opens a pre-filled issue
//! in the browser that they submit themselves. It contains no user, computer or window
//! names and no file paths (see [`sanitize`]).

use framekit_core::metrics::{Availability, SensorInfo, Telemetry};
use framekit_core::profile::Settings;
use framekit_native::{CollectorStatus, OverlayStatus};
use windows::core::HSTRING;
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};

const REPO: &str = "n3eonn/FrameKit";
/// GitHub rejects longer issue URLs (about 8 KB); the full report goes via the clipboard.
const MAX_URL: usize = 6000;

/// Sensors whose absence is worth a report, with their display names.
const KEY_SENSORS: [(&str, &str); 6] = [
    ("fps", "FPS / frametime"),
    ("cpu.temp", "CPU temperature"),
    ("cpu.power", "CPU power"),
    ("gpu.temp", "GPU temperature"),
    ("gpu.util", "GPU utilization"),
    ("gpu.power", "GPU power"),
];

/// Everything the report shows, gathered once.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub version: String,
    pub windows: String,
    pub device: String,
    pub cpu: String,
    pub elevated: bool,
    /// `(name, details, used for gpu.*)`
    pub gpus: Vec<(String, String, bool)>,
    pub gpu_auto: bool,
    pub nvml_error: Option<String>,
    pub frames: Option<Availability>,
    pub target_exe: String,
    /// The overlay target is presenting frames right now (ETW sees them).
    pub target_presenting: bool,
    pub present_sources: [u64; 3],
    pub pawnio_driver: bool,
    pub pawnio_modules: bool,
    pub pawnio: Option<Result<(), String>>,
    pub hwinfo: Option<Availability>,
    pub lhm: Option<Availability>,
    /// Laptop firmware sensors: maker and model, status.
    pub laptop: Option<(String, Availability)>,
    /// Every sensor and whether it currently has a value.
    pub sensors: Vec<(SensorInfo, bool)>,
    /// The adapter behind the `gpu.*` aliases.
    pub used_gpu: usize,
    /// The ids of [`KEY_SENSORS`] that have a value (the `gpu.*` aliases are values only,
    /// not sensor entries).
    pub live_keys: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub title: String,
    /// Short version for the issue URL.
    pub summary: String,
    /// The whole report (Markdown).
    pub full: String,
}

fn reg_value(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn reg_dword(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut size = 4u32;
    unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(v)
}

/// "Windows 11 24H2 (build 26100.2894)". ProductName says "Windows 10" on Windows 11, so the
/// major version comes from the build number.
fn windows_version() -> String {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = reg_value(HKEY_LOCAL_MACHINE, KEY, "CurrentBuild").unwrap_or_default();
    let major = if build.parse::<u32>().is_ok_and(|b| b >= 22000) { "11" } else { "10" };
    let display = reg_value(HKEY_LOCAL_MACHINE, KEY, "DisplayVersion").unwrap_or_default();
    let ubr = reg_dword(HKEY_LOCAL_MACHINE, KEY, "UBR").map(|u| format!(".{u}")).unwrap_or_default();
    format!("Windows {major} {display} (build {build}{ubr})").replace("  ", " ")
}

/// Manufacturer and model, e.g. "Micro-Star International Co., Ltd. Katana 15 B13VFK".
fn device_model() -> String {
    const KEY: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
    let maker = reg_value(HKEY_LOCAL_MACHINE, KEY, "SystemManufacturer").unwrap_or_default();
    let model = reg_value(HKEY_LOCAL_MACHINE, KEY, "SystemProductName").unwrap_or_default();
    let s = format!("{maker} {model}").trim().to_string();
    if s.is_empty() {
        "unknown".into()
    } else {
        s
    }
}

pub fn gather(cs: &CollectorStatus, st: &OverlayStatus, tel: &Telemetry, settings: &Settings) -> Facts {
    let used = settings.gpu.filter(|i| *i < cs.gpus.len()).unwrap_or(cs.auto_gpu);
    Facts {
        version: env!("CARGO_PKG_VERSION").to_string(),
        windows: windows_version(),
        device: device_model(),
        cpu: tel.texts.get("cpu.name").cloned().unwrap_or_else(|| "unknown".into()),
        elevated: cs.elevated,
        gpus: cs
            .gpus
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), cs.gpu_details.get(i).cloned().unwrap_or_default(), i == used))
            .collect(),
        gpu_auto: settings.gpu.is_none(),
        nvml_error: cs.nvml_error.clone(),
        frames: cs.frames.clone(),
        target_exe: st.target_exe.clone(),
        target_presenting: st.target_pid != 0 && cs.presenting.iter().any(|(p, _)| *p == st.target_pid),
        present_sources: cs.present_sources,
        pawnio_driver: framekit_native::pawnio::driver_installed(),
        pawnio_modules: framekit_native::pawnio::modules_present(),
        pawnio: cs.pawnio.clone(),
        hwinfo: cs.hwinfo.clone(),
        lhm: cs.lhm.clone(),
        laptop: cs.laptop.clone(),
        sensors: tel
            .sensors
            .iter()
            .map(|s| (s.clone(), tel.values.contains_key(&s.id) || tel.texts.contains_key(&s.id)))
            .collect(),
        used_gpu: used,
        live_keys: KEY_SENSORS
            .iter()
            .filter(|(id, _)| tel.values.contains_key(*id))
            .map(|(id, _)| id.to_string())
            .collect(),
    }
}

/// A key sensor's entry (for `gpu.*`, the used adapter's) and whether it has a value.
fn key_state<'a>(f: &'a Facts, id: &str) -> (Option<&'a SensorInfo>, bool) {
    let own = id.strip_prefix("gpu.").map(|rest| format!("gpu{}.{rest}", f.used_gpu));
    let found = f.sensors.iter().find(|(s, _)| s.id == id || own.as_deref() == Some(s.id.as_str()));
    let live = f.live_keys.iter().any(|k| k == id) || found.is_some_and(|(_, l)| *l);
    (found.map(|(s, _)| s), live)
}

fn availability(a: &Option<Availability>) -> String {
    match a {
        None => "off".into(),
        Some(Availability::Available) => "Live".into(),
        Some(a) => format!("{}: {}", a.short(), a.reason()),
    }
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\r', '\n'], " ")
}

/// Key sensors that are not delivering values, with a short reason.
pub fn problems(f: &Facts) -> Vec<String> {
    KEY_SENSORS
        .iter()
        .filter_map(|(id, label)| {
            let (info, live) = key_state(f, id);
            if live {
                return None;
            }
            let why = match info.map(|s| &s.availability) {
                None => "not offered on this PC".to_string(),
                Some(Availability::Available) => "no value".to_string(),
                Some(a) => a.short().to_string(),
            };
            Some(format!("{label} ({why})"))
        })
        .collect()
}

/// Problems worth suggesting a report for: hardware FrameKit could not read although it was
/// set up. Missing administrator rights, a missing PawnIO setup and "no game selected" are
/// not compatibility problems.
pub fn prompt_problems(f: &Facts) -> Vec<String> {
    let pawn_ready = f.pawnio_driver && f.pawnio_modules && f.elevated;
    KEY_SENSORS
        .iter()
        .filter(|(id, _)| {
            let (info, live) = key_state(f, id);
            if live || info.is_some_and(|s| matches!(s.availability, Availability::NeedsElevation(_) | Availability::Waiting(_))) {
                return false;
            }
            match *id {
                "fps" => matches!(f.frames, Some(Availability::Unsupported(_))) || (f.target_presenting && f.elevated),
                id if id.starts_with("cpu.") => pawn_ready,
                _ => true,
            }
        })
        .map(|(_, label)| label.to_string())
        .collect()
}

fn clean_availability(a: &Availability) -> Availability {
    match a {
        Availability::Available => Availability::Available,
        Availability::Unsupported(s) => Availability::Unsupported(sanitize(s)),
        Availability::NeedsElevation(s) => Availability::NeedsElevation(sanitize(s)),
        Availability::NeedsProvider(s) => Availability::NeedsProvider(sanitize(s)),
        Availability::Waiting(s) => Availability::Waiting(sanitize(s)),
    }
}

/// [`sanitize`]s the free-text fields (error messages, the target's exe name, sensor device
/// names). Hardware names from firmware and drivers are kept: a computer named like part of
/// the board model ("B850 AORUS …") must not garble it.
fn cleaned(f: &Facts) -> Facts {
    let mut f = f.clone();
    f.nvml_error = f.nvml_error.as_deref().map(sanitize);
    f.frames = f.frames.as_ref().map(clean_availability);
    f.target_exe = sanitize(&f.target_exe);
    f.pawnio = f.pawnio.map(|r| r.map_err(|e| sanitize(&e)));
    f.hwinfo = f.hwinfo.as_ref().map(clean_availability);
    f.lhm = f.lhm.as_ref().map(clean_availability);
    f.laptop = f.laptop.map(|(m, a)| (m, clean_availability(&a)));
    for (s, _) in &mut f.sensors {
        s.availability = clean_availability(&s.availability);
        s.device = s.device.as_deref().map(sanitize);
    }
    f
}

pub fn render(f: &Facts) -> Report {
    let f = &cleaned(f);
    let used_gpu = f.gpus.iter().find(|g| g.2).map(|g| g.0.clone()).unwrap_or_else(|| "no GPU".into());
    let mut title = format!("[Hardware report] {} / {used_gpu}", f.cpu);
    if title.chars().count() > 120 {
        title = title.chars().take(120).collect();
    }
    let gpu_list = f
        .gpus
        .iter()
        .enumerate()
        .map(|(i, g)| format!("gpu{i} {}{}", g.0, if g.2 { " (used)" } else { "" }))
        .collect::<Vec<_>>()
        .join("; ");
    let problems = problems(f);
    let not_working = if problems.is_empty() { "nothing".to_string() } else { problems.join(", ") };

    let mut summary = String::new();
    summary += &format!("**FrameKit** {} · {}\n", f.version, f.windows);
    summary += &format!("**Device** {}\n", f.device);
    summary += &format!("**CPU** {}\n", f.cpu);
    summary += &format!("**GPUs** {gpu_list}\n");
    summary += &format!("**Not working** {not_working}\n\n");
    summary += "**What doesn't work, and in which game?**\n\n\n\n";
    summary += "**Full report** (FrameKit copied it to the clipboard: click below and press Ctrl+V)\n\n";

    let mut t = String::new();
    t += "## FrameKit hardware report\n\n| | |\n| --- | --- |\n";
    let mut row = |k: &str, v: &str| t += &format!("| {k} | {} |\n", cell(v));
    row("FrameKit", &format!("{} (administrator: {})", f.version, if f.elevated { "yes" } else { "no" }));
    row("Windows", &f.windows);
    row("Device", &f.device);
    row("CPU", &f.cpu);
    for (i, g) in f.gpus.iter().enumerate() {
        let used = if g.2 {
            if f.gpu_auto {
                " · used (automatic)"
            } else {
                " · used (chosen)"
            }
        } else {
            ""
        };
        row(&format!("GPU {i}"), &format!("{} · {}{used}", g.0, g.1));
    }
    row("NVML", f.nvml_error.as_deref().unwrap_or("ok or not needed"));
    row("Frame capture", &availability(&f.frames));
    row("Overlay target", if f.target_exe.is_empty() { "none" } else { &f.target_exe });
    let [dxgi, d3d9, kernel] = f.present_sources;
    row("Target present events", &format!("DXGI {dxgi} · D3D9 {d3d9} · DxgKrnl {kernel}"));
    row(
        "PawnIO",
        &format!(
            "driver {} · modules {} · {}",
            if f.pawnio_driver { "installed" } else { "missing" },
            if f.pawnio_modules { "present" } else { "missing" },
            match &f.pawnio {
                None => "not started".to_string(),
                Some(Ok(())) => "CPU sensors running".to_string(),
                Some(Err(e)) => e.clone(),
            }
        ),
    );
    row("HWiNFO", &availability(&f.hwinfo));
    row("LibreHardwareMonitor", &availability(&f.lhm));
    if let Some((model, a)) = &f.laptop {
        row("Laptop sensors", &format!("{model} · {}", availability(&Some(a.clone()))));
    }
    row("Not working", &not_working);

    let live = f.sensors.iter().filter(|s| s.1).count();
    t += &format!(
        "\n<details><summary>Sensors: {} total, {live} with a value</summary>\n\n| Sensor | Source | Device | Status |\n| --- | --- | --- | --- |\n",
        f.sensors.len()
    );
    for (s, has) in &f.sensors {
        let status = match (&s.availability, has) {
            (_, true) => "value".to_string(),
            (Availability::Available, false) => "available, no value".to_string(),
            (a, false) => format!("{}: {}", a.short(), a.reason()),
        };
        t += &format!(
            "| `{}` | {} | {} | {} |\n",
            cell(&s.id),
            cell(&s.source),
            cell(s.device.as_deref().unwrap_or("")),
            cell(&status)
        );
    }
    t += "\n</details>\n";

    Report { title, summary, full: t }
}

/// Removes the user profile path, user name and computer name, in case a sensor's reason or
/// a device name contains them.
pub fn sanitize(s: &str) -> String {
    let mut out = s.to_string();
    let mut secrets: Vec<(String, &str)> = Vec::new();
    for (var, shown) in [("USERPROFILE", "%USERPROFILE%"), ("USERNAME", "<user>"), ("COMPUTERNAME", "<pc>")] {
        if let Ok(v) = std::env::var(var) {
            if v.len() >= 2 {
                secrets.push((v, shown));
            }
        }
    }
    for (v, shown) in secrets {
        out = replace_ignore_case(&out, &v, shown);
    }
    out
}

/// Replaces whole-word, case-insensitive occurrences (a user named "User" must not turn
/// "Performance Log Users" into "Performance Log <user>s").
fn replace_ignore_case(s: &str, needle: &str, with: &str) -> String {
    let lower = s.to_lowercase();
    let n = needle.to_lowercase();
    // Byte offsets of `lower` only match `s` when lowercasing kept the lengths.
    let (hay, n) = if lower.len() == s.len() && n.len() == needle.len() {
        (lower, n)
    } else {
        (s.to_string(), needle.to_string())
    };
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut from = 0;
    while let Some(p) = hay[from..].find(&n).map(|p| p + from) {
        let end = p + n.len();
        if word(s[..p].chars().next_back()) || word(s[end..].chars().next()) {
            from = p + n.chars().next().map_or(1, char::len_utf8);
            continue;
        }
        out += &s[i..p];
        out += with;
        i = end;
        from = end;
    }
    out += &s[i..];
    out
}

/// Percent-encodes a URL query value.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// The "new issue" URL with title and summary, kept under GitHub's length limit.
pub fn issue_url(r: &Report) -> String {
    let base = format!("https://github.com/{REPO}/issues/new?title={}&body=", encode(&r.title));
    let mut body = r.summary.clone();
    loop {
        let url = base.clone() + &encode(&body);
        if url.len() <= MAX_URL || body.is_empty() {
            return url;
        }
        let keep = body.chars().count() * 3 / 4;
        body = body.chars().take(keep).collect();
    }
}

/// Writes the report to `%APPDATA%\FrameKit\diagnostics.md`.
pub fn save(r: &Report) -> std::io::Result<std::path::PathBuf> {
    let p = framekit_native::util::app_dir().join("diagnostics.md");
    std::fs::write(&p, format!("{}\n\n{}", r.title, r.full))?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use framekit_core::metrics::{Category, Unit};

    fn facts() -> Facts {
        Facts {
            version: "9.9.9".into(),
            windows: "Windows 11 24H2 (build 26100.1)".into(),
            device: "Micro-Star Katana".into(),
            cpu: "Intel i7-13620H".into(),
            gpus: vec![
                ("Intel UHD".into(), "Intel, 128 MB dedicated, NVML no".into(), false),
                ("RTX 4060 | Laptop".into(), "Nvidia, 8188 MB dedicated, NVML #0".into(), true),
            ],
            gpu_auto: true,
            frames: Some(Availability::Available),
            target_exe: "game.exe".into(),
            sensors: vec![
                (SensorInfo::new("fps", "FPS", Category::Frames, "ETW", Unit::Fps), true),
                (
                    SensorInfo::new("cpu.temp", "CPU", Category::Cpu, "PawnIO", Unit::Celsius).availability(Availability::Unsupported("Unknown CPU".into())),
                    false,
                ),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn report_lists_problems_and_escapes_cells() {
        let r = render(&facts());
        assert!(r.title.contains("Intel i7-13620H / RTX 4060"));
        assert!(r.full.contains("RTX 4060 \\| Laptop"));
        assert!(r.full.contains("used (automatic)"));
        assert!(r.summary.contains("CPU temperature (Unsupported)"));
        assert!(r.summary.contains("GPU temperature (not offered on this PC)"));
        assert!(!r.summary.contains("FPS / frametime"));
    }

    #[test]
    fn report_has_no_user_or_computer_name() {
        let mut f = facts();
        let user = std::env::var("USERNAME").unwrap_or_default();
        let pc = std::env::var("COMPUTERNAME").unwrap_or_default();
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        assert!(user.len() >= 2 && pc.len() >= 2 && !profile.is_empty());
        f.device = format!("B850 {pc} Katana");
        f.target_exe = format!("{pc}-tool.exe");
        f.sensors[1].0.availability = Availability::Unsupported(format!("failed in {profile}\\AppData as {}; ask Performance Log Users", user.to_uppercase()));
        let r = render(&f);
        assert!(
            r.full.contains("failed in %USERPROFILE%\\AppData as <user>; ask Performance Log Users"),
            "{}",
            r.full
        );
        // Hardware names stay intact; free text loses the computer name.
        assert!(r.full.contains(&format!("B850 {pc} Katana")));
        assert!(r.full.contains("| <pc>-tool.exe |"), "{}", r.full);
        for s in [&r.title, &r.summary, &r.full] {
            assert!(!s.contains(&profile), "{s}");
        }
    }

    #[test]
    fn prompts_only_for_real_compatibility_problems() {
        let mut f = facts();
        // PawnIO not set up: a missing CPU temperature is a setup step, not a report.
        assert_eq!(prompt_problems(&f), vec!["GPU temperature", "GPU utilization", "GPU power"]);
        f.pawnio_driver = true;
        f.pawnio_modules = true;
        f.elevated = true;
        assert!(prompt_problems(&f).contains(&"CPU temperature".to_string()));
        // FPS: only when the target presents frames but none arrive.
        f.sensors[0].1 = false;
        assert!(!prompt_problems(&f).iter().any(|p| p.starts_with("FPS")));
        f.target_presenting = true;
        assert!(prompt_problems(&f).iter().any(|p| p.starts_with("FPS")));
    }

    #[test]
    fn gpu_aliases_resolve_to_the_used_adapter() {
        let mut f = facts();
        f.used_gpu = 1;
        f.live_keys = vec!["gpu.temp".into()];
        f.sensors.push((
            SensorInfo::new("gpu1.power", "Power", Category::Gpu, "NVML", Unit::Watts).availability(Availability::NeedsProvider("x".into())),
            false,
        ));
        let p = problems(&f);
        assert!(!p.iter().any(|p| p.starts_with("GPU temperature")), "{p:?}");
        assert!(p.contains(&"GPU power (Needs provider)".to_string()), "{p:?}");
    }

    #[test]
    fn replaces_whole_words_only() {
        assert_eq!(replace_ignore_case("User users USER_x a.user", "user", "<u>"), "<u> users USER_x a.<u>");
    }

    #[test]
    fn url_is_encoded_and_bounded() {
        assert_eq!(encode("a b&c=ä"), "a%20b%26c%3D%C3%A4");
        let mut r = render(&facts());
        let url = issue_url(&r);
        assert!(url.starts_with("https://github.com/n3eonn/FrameKit/issues/new?title=%5BHardware"));
        assert!(!url.contains(' ') && !url.contains('\n'));
        r.summary = "x\n".repeat(10_000);
        assert!(issue_url(&r).len() <= MAX_URL);
    }
}
