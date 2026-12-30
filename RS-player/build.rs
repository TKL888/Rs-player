//! Embeds the FFmpeg library directory into the binary's runtime search path.
//!
//! The project may be built against an FFmpeg installation outside the system
//! paths (for example the unpacked RPM Fusion copy under ~/.local/opt). Without
//! an rpath the loader would silently fall back to the system libavcodec at
//! runtime, which on Fedora is ffmpeg-free and has no H.264/HEVC decoders.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");

    let modules = ["libavcodec", "libavformat", "libavutil", "libswscale", "libswresample"];
    let output = match Command::new("pkg-config")
        .arg("--variable=libdir")
        .args(modules)
        .output()
    {
        Ok(o) if o.status.success() => o,
        _ => return,
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut dirs: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .collect();
    dirs.sort_unstable();
    dirs.dedup();
    if !dirs.is_empty() {
        // DT_RPATH (not DT_RUNPATH): the FFmpeg libraries in that directory
        // depend on further libraries next to them (x264, x265, ...).
        let rpath = dirs.join(":");
        println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags,-rpath,{rpath}");
    }
}
