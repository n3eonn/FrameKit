//! Embeds the setup's icon and manifest, and the FrameKit.exe it installs.
//!
//! The payload is the release FrameKit.exe named by `FRAMEKIT_SETUP_PAYLOAD`:
//!
//! ```powershell
//! cargo build --release -p framekit --target-dir target/dist-build
//! $env:FRAMEKIT_SETUP_PAYLOAD = "target\dist-build\release\FrameKit.exe"
//! cargo build --release -p framekit-setup --target-dir target/dist-build
//! ```
//!
//! Without it (ordinary workspace builds, clippy, tests) the payload is empty and the
//! setup only reports that it was built without FrameKit.

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=setup.rc");
    println!("cargo:rerun-if-changed=setup.manifest");
    println!("cargo:rerun-if-changed=../app/assets/brand/framekit.ico");
    println!("cargo:rerun-if-env-changed=FRAMEKIT_SETUP_PAYLOAD");
    embed_resource::compile("setup.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("compile setup.rc");

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("payload.exe");
    match std::env::var_os("FRAMEKIT_SETUP_PAYLOAD") {
        Some(p) => {
            let p = PathBuf::from(p);
            let p = if p.is_absolute() {
                p
            } else {
                // Relative paths are relative to the workspace root.
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(p)
            };
            println!("cargo:rerun-if-changed={}", p.display());
            std::fs::copy(&p, &out).unwrap_or_else(|e| panic!("FRAMEKIT_SETUP_PAYLOAD {}: {e}", p.display()));
        }
        None => {
            std::fs::write(&out, []).expect("write empty payload");
        }
    }
}
