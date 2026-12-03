//! Update check against this project's GitHub releases, and in-place self-update.
//!
//! Nothing is installed without the user's click: FrameKit shows the new version and asks.
//! The new exe is downloaded with the curl.exe that ships with Windows and verified against
//! the SHA-256 GitHub publishes for the asset (or the release's `FrameKit.exe.sha256`).
//! Then it is swapped in: the running exe is renamed to `FrameKit.exe.old` (Windows allows
//! renaming a running executable), the new file takes its name, and FrameKit restarts.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const REPO: &str = "n3eonn/FrameKit";
const ASSET: &str = "FrameKit.exe";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Automatic checks reuse a result younger than this (the editor window can be reopened
/// from the tray many times a day).
const CACHE_FOR: Duration = Duration::from_secs(3 * 3600);

pub type Version = (u32, u32, u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub notes: String,
    pub url: String,
    pub sha256: Option<String>,
    pub sha256_url: Option<String>,
}

static LAST: Mutex<Option<(Instant, Release)>> = Mutex::new(None);
/// Releases the user closed with "Later" during this run (asked once per run).
static DISMISSED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn current_version() -> Version {
    parse_version(env!("CARGO_PKG_VERSION")).unwrap_or_default()
}

pub fn version_label(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// `v1.2.3`, `1.2`, `0.1.1-beta` → (major, minor, patch).
pub fn parse_version(s: &str) -> Option<Version> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+', ' ']).next()?;
    let mut it = core.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().map_or(Some(0), |p| p.parse().ok())?;
    let patch = it.next().map_or(Some(0), |p| p.parse().ok())?;
    Some((major, minor, patch))
}

pub fn is_newer(r: &Release) -> bool {
    r.version > current_version()
}

pub fn dismiss(tag: &str) {
    let mut d = DISMISSED.lock().unwrap_or_else(|e| e.into_inner());
    if !d.iter().any(|t| t == tag) {
        d.push(tag.to_string());
    }
}

pub fn dismissed(tag: &str) -> bool {
    DISMISSED.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|t| t == tag)
}

fn curl(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = std::process::Command::new("curl.exe")
        .args(["-L", "--fail", "--silent", "--show-error", "--max-time", "300"])
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("curl.exe: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// The latest published release. With `fresh == false` a recent result is reused.
pub fn latest(fresh: bool) -> Result<Release, String> {
    if !fresh {
        if let Some((at, r)) = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if at.elapsed() < CACHE_FOR {
                return Ok(r.clone());
            }
        }
    }
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = curl(&[
        "--max-time",
        "20",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "User-Agent: FrameKit-updater",
        &url,
    ])
    .map_err(|e| format!("Could not check for updates: {e}"))?;
    let r = parse_release(&body)?;
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), r.clone()));
    Ok(r)
}

pub fn parse_release(body: &[u8]) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|e| format!("Unexpected answer from GitHub: {e}"))?;
    let tag = v["tag_name"].as_str().ok_or("The latest release has no tag")?.to_string();
    let version = parse_version(&tag).ok_or_else(|| format!("Unrecognized release tag {tag}"))?;
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let asset_url = |name: &str| {
        assets
            .iter()
            .find(|a| a["name"].as_str() == Some(name))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(str::to_string)
    };
    let url = asset_url(ASSET).ok_or_else(|| format!("Release {tag} has no {ASSET}"))?;
    // Only ever download from this project's own release assets.
    // (GitHub owner and repository names are case-insensitive.)
    let prefix = format!("https://github.com/{REPO}/releases/download/").to_ascii_lowercase();
    if !url.to_ascii_lowercase().starts_with(&prefix) {
        return Err(format!("Unexpected download location {url}"));
    }
    let sha256 = assets
        .iter()
        .find(|a| a["name"].as_str() == Some(ASSET))
        .and_then(|a| a["digest"].as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .map(str::to_lowercase);
    Ok(Release {
        tag,
        version,
        notes: v["body"].as_str().unwrap_or_default().replace("\r\n", "\n"),
        url,
        sha256,
        sha256_url: asset_url(&format!("{ASSET}.sha256")),
    })
}

/// Downloads and verifies `r`, then swaps it in for the running exe. Returns the exe path
/// to restart. Blocking: call it off the UI thread.
pub fn install(r: &Release) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let name = exe.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| ASSET.into());
    let dir = exe.parent().ok_or("FrameKit's folder is unknown")?.to_path_buf();
    let new = dir.join(format!("{name}.new"));
    let old = dir.join(format!("{name}.old"));
    let expected = match &r.sha256 {
        Some(s) => s.clone(),
        None => {
            let u = r.sha256_url.as_deref().ok_or("The release publishes no checksum; not installing it")?;
            let body = curl(&[u]).map_err(|e| format!("Could not download the checksum: {e}"))?;
            String::from_utf8_lossy(&body).split_whitespace().next().unwrap_or_default().to_lowercase()
        }
    };
    if expected.len() != 64 {
        return Err("The release publishes no valid checksum; not installing it".into());
    }
    let _ = std::fs::remove_file(&new);
    curl(&["--retry", "2", "-o", &new.to_string_lossy(), &r.url]).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        if e.contains("Failed to open") || e.contains("ermission") {
            format!("FrameKit cannot write to {}. Download the new version from GitHub instead.", dir.display())
        } else {
            format!("Download failed: {e}")
        }
    })?;
    let bytes = std::fs::read(&new).map_err(|e| e.to_string())?;
    if framekit_native::util::sha256_hex(&bytes).as_deref() != Some(expected.as_str()) {
        let _ = std::fs::remove_file(&new);
        return Err("The downloaded update does not match its published checksum; it was not installed.".into());
    }
    drop(bytes);
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("Could not replace {}: {e}", exe.display())
    })?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        let _ = std::fs::remove_file(&new);
        return Err(format!("Could not replace {}: {e}", exe.display()));
    }
    crate::uninstall::record_version(&exe, &version_label(r.version));
    framekit_native::util::log(format!("updated to {} ({})", r.tag, exe.display()));
    Ok(exe)
}

/// Starts the updated exe with this run's arguments. It waits for this process to exit
/// before taking over (single instance, ETW session). The caller quits right after.
pub fn restart(exe: &Path) -> Result<(), String> {
    let mut args: Vec<String> = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--after-update" | "--data-dir" => {
                it.next();
            }
            "--elevated-restart" => {}
            _ => args.push(a),
        }
    }
    args.push("--elevated-restart".into());
    args.push("--after-update".into());
    args.push(std::process::id().to_string());
    args.push("--data-dir".into());
    args.push(framekit_native::util::app_dir().to_string_lossy().to_string());
    std::process::Command::new(exe)
        .args(&args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not restart FrameKit: {e}"))
}

/// At start: with `--after-update <pid>`, waits (up to 20 s) until the previous FrameKit
/// has exited. Then removes the previous exe left by an update.
pub fn finish_pending(args: &[String]) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    if let Some(pid) = args
        .iter()
        .position(|a| a == "--after-update")
        .and_then(|i| args.get(i + 1))
        .and_then(|p| p.parse::<u32>().ok())
    {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(h, 20_000);
                let _ = CloseHandle(h);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) {
            let name = name.to_string_lossy();
            for leftover in [format!("{name}.old"), format!("{name}.new")] {
                let p = dir.join(leftover);
                if p.exists() {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.1.2"), Some((0, 1, 2)));
        assert_eq!(parse_version("1.4"), Some((1, 4, 0)));
        assert_eq!(parse_version("v2.0.1-beta.1"), Some((2, 0, 1)));
        assert_eq!(parse_version("nightly"), None);
        assert!((0, 1, 10) > (0, 1, 9));
    }

    #[test]
    fn parses_github_release() {
        let body = br#"{
            "tag_name": "v9.0.0",
            "body": "Fixes\r\n- one",
            "assets": [
                {"name": "FrameKit.exe", "digest": "sha256:ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789",
                 "browser_download_url": "https://github.com/n3eonn/FrameKit/releases/download/v9.0.0/FrameKit.exe"},
                {"name": "FrameKit.exe.sha256",
                 "browser_download_url": "https://github.com/n3eonn/FrameKit/releases/download/v9.0.0/FrameKit.exe.sha256"}
            ]
        }"#;
        let r = parse_release(body).unwrap();
        assert_eq!(r.version, (9, 0, 0));
        assert!(is_newer(&r));
        assert_eq!(r.notes, "Fixes\n- one");
        assert_eq!(r.sha256.as_deref(), Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"));
        assert!(r.sha256_url.is_some());
    }

    #[test]
    fn rejects_foreign_download_urls() {
        let body = br#"{"tag_name": "v9.0.0", "assets": [
            {"name": "FrameKit.exe", "browser_download_url": "https://example.com/FrameKit.exe"}]}"#;
        assert!(parse_release(body).is_err());
    }
}
