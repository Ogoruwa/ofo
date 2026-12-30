//! Target-triple-aware local `sherpa-onnx` library resolution for offline mobile/desktop builds.
//!
//! Resolution order: `SHERPA_ONNX_LIB_DIR` → `SHERPA_ONNX_ROOT` → repository
//! `third_party/sherpa-onnx` vendored layout. Never downloads artifacts.

use std::env;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_ROOT");
    println!("cargo:rerun-if-env-changed=SHERPA_ONNX_LIB_DIR");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let target = env::var("TARGET").unwrap_or_default();

    // Android 15+ 16 KB page-size devices require 16 KB-aligned shared libraries.
    if target_os == "android" && target_arch == "aarch64" {
        println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
    }

    if env::var_os("CARGO_FEATURE_VOICE_SHERPA").is_none() {
        return;
    }

    let Some(lib_dir) = resolve_lib_dir(&target_os, &target_arch, &target) else {
        println!(
            "cargo:warning=sherpa-onnx vendored libraries not found for {target_os}/{target_arch}; \
             set SHERPA_ONNX_ROOT or SHERPA_ONNX_LIB_DIR"
        );
        return;
    };

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    if matches!(target_os.as_str(), "android" | "ios") {
        // Shared linking on mobile; `sherpa-onnx-sys` emits the same directives when its
        // `SHERPA_ONNX_LIB_DIR` points at this directory.
        println!("cargo:rustc-link-lib=dylib=sherpa-onnx-c-api");
        println!("cargo:rustc-link-lib=dylib=onnxruntime");
    }
}

fn resolve_lib_dir(target_os: &str, target_arch: &str, target: &str) -> Option<PathBuf> {
    if let Some(dir) = env::var_os("SHERPA_ONNX_LIB_DIR") {
        let path = PathBuf::from(dir);
        if path.is_dir() {
            return Some(path);
        }
    }

    let root = env::var_os("SHERPA_ONNX_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/sherpa-onnx")
        });
    let root = root.canonicalize().unwrap_or(root);

    let candidates: Vec<PathBuf> = match (target_os, target_arch) {
        ("android", "aarch64") => vec![root.join("jniLibs/arm64-v8a")],
        ("android", "arm") => vec![root.join("jniLibs/armeabi-v7a")],
        ("android", "x86_64") => vec![root.join("jniLibs/x86_64")],
        ("android", "x86") => vec![root.join("jniLibs/x86")],
        ("ios", _) => {
            if target.contains("sim") || target_arch == "x86_64" {
                vec![root.join("ios/sim"), root.join("ios/simulator")]
            } else {
                vec![root.join("ios/device")]
            }
        }
        ("linux", "x86_64") => vec![root.join("sherpa-onnx-v2.0.4-linux-x64-static-lib/lib")],
        ("macos", _) => vec![root.join("macos")],
        _ => Vec::new(),
    };

    candidates.into_iter().find(|dir| dir.is_dir())
}
