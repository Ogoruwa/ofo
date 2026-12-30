//! Offline-first FFI automation for `crates/ofo-ffi`.
//!
//! Provides `ffi flutter` (FRB codegen), Android/iOS builds, artifact bundling,
//! and post-build symbol/alignment/feature-isolation verification gates.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

const JNI_HALT_SYMBOL: &str =
    "Java_org_ofo_ofo_1ozi_OfoNodeForegroundService_nativeTriggerLocalHalt";
const IOS_HALT_SYMBOL: &str = "ofo_trigger_local_halt";
const MIN_LOAD_ALIGNMENT: u64 = 0x4000;
const DEFAULT_ANDROID_MIN_SDK: u32 = 24;
const OFOD_ISOLATION_FORBIDDEN: [&str; 4] = [
    "flutter_rust_bridge",
    "sherpa-onnx",
    "sherpa_rs",
    "voice-sherpa",
];
const FFI_LOG_FORBIDDEN: [&str; 2] = ["android_logger", "oslog"];
const LIBCLANG_HINT: &str = "Hint: if ffigen failed due to a missing libclang, install `libclang-dev` (Debian/Ubuntu) or `brew install llvm` (macOS), then retry.";

fn usage() -> &'static str {
    "usage:\n  cargo xtask ffi flutter\n  cargo xtask ffi android [--debug] [--no-voice] [--abi arm64-v8a|armeabi-v7a]\n  cargo xtask ffi ios [--debug] [--no-voice]\n  cargo xtask ffi check"
}

// ---------------------------------------------------------------------------
// Codegen
// ---------------------------------------------------------------------------

/// Runs `flutter_rust_bridge` v2.13.0 codegen from `ui/` using the inlined
/// `flutter_rust_bridge:` block in `ui/pubspec.yaml`.
pub fn run_codegen(repo_root: &Path) -> Result<(), String> {
    run_codegen_impl(repo_root)
}

#[cfg(feature = "codegen")]
fn run_codegen_impl(repo_root: &Path) -> Result<(), String> {
    // SAFETY: single-threaded CLI setup before any threads are spawned; this keeps
    // FRB's internal `cargo expand` invocation offline.
    unsafe {
        env::set_var("CARGO_NET_OFFLINE", "true");
    }
    lib_flutter_rust_bridge_codegen::utils::logs::configure_opinionated_logging("./logs/", false)
        .map_err(|e| format!("failed to initialize codegen logging: {e}"))?;

    let ui_dir = repo_root.join("ui");
    env::set_current_dir(&ui_dir)
        .map_err(|e| format!("failed to enter {}: {e}", ui_dir.display()))?;

    println!("==> flutter_rust_bridge_codegen generate (in-process, ui/)");
    let config = lib_flutter_rust_bridge_codegen::codegen::Config::from_files_auto().map_err(
        |e| {
            format!(
                "failed to load the inlined `flutter_rust_bridge:` config from ui/pubspec.yaml: {e}\n\
                 Ensure ui/pubspec.yaml contains a top-level `flutter_rust_bridge:` block (do not use a separate flutter_rust_bridge.yaml)."
            )
        },
    )?;
    lib_flutter_rust_bridge_codegen::codegen::generate(config, Default::default()).map_err(
        |e| {
            let msg = e.to_string();
            let lower = msg.to_ascii_lowercase();
            if lower.contains("libclang") || lower.contains("ffigen") || lower.contains("clang") {
                format!("FRB codegen failed: {msg}\n{LIBCLANG_HINT}")
            } else {
                format!("FRB codegen failed: {msg}")
            }
        },
    )?;
    println!("  OK: codegen complete");
    Ok(())
}

#[cfg(not(feature = "codegen"))]
fn run_codegen_impl(repo_root: &Path) -> Result<(), String> {
    let ui_dir = repo_root.join("ui");
    if let Some(bin) = find_on_path("flutter_rust_bridge_codegen") {
        let mut cmd = Command::new(&bin);
        cmd.arg("generate")
            .current_dir(&ui_dir)
            .env("CARGO_NET_OFFLINE", "true");
        run_streamed(&mut cmd, "flutter_rust_bridge_codegen generate (ui/)")
            .map_err(|e| format!("{e}\n{LIBCLANG_HINT}"))
    } else {
        let mut cmd = Command::new("cargo");
        cmd.args([
            "run",
            "--offline",
            "-p",
            "xtask",
            "--features",
            "codegen",
            "--",
            "ffi",
            "flutter",
        ])
        .current_dir(repo_root);
        run_streamed(&mut cmd, "xtask ffi flutter (with --features codegen)")
    }
}

// ---------------------------------------------------------------------------
// FFI command dispatch
// ---------------------------------------------------------------------------

pub fn run_ffi(repo_root: &Path, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(usage().to_owned());
    };
    match sub {
        "flutter" => run_codegen(repo_root),
        "android" => run_android(repo_root, &args[1..]),
        "ios" => run_ios(repo_root, &args[1..]),
        "check" => run_check(repo_root),
        other => Err(format!("unknown `ffi` subcommand `{other}`\n{}", usage())),
    }
}

fn validate_abi(abi: &str) -> Result<&'static str, String> {
    match abi {
        "arm64-v8a" => Ok("arm64-v8a"),
        "armeabi-v7a" => Ok("armeabi-v7a"),
        other => Err(format!(
            "unsupported Android ABI `{other}` (expected arm64-v8a or armeabi-v7a)"
        )),
    }
}

struct AndroidTarget {
    abi_and_target: &'static str,
    triple: &'static str,
    enforce_16k: bool,
    clang_prefix: &'static str,
}

fn android_target_for(abi: &str) -> AndroidTarget {
    match abi {
        "arm64-v8a" => AndroidTarget {
            abi_and_target: "arm64-v8a",
            triple: "aarch64-linux-android",
            enforce_16k: true,
            clang_prefix: "aarch64-linux-android",
        },
        "armeabi-v7a" => AndroidTarget {
            abi_and_target: "armeabi-v7a",
            triple: "armv7-linux-androideabi",
            enforce_16k: false,
            clang_prefix: "armv7a-linux-androideabi",
        },
        // Validated before construction.
        other => panic!("unexpected ABI {other}"),
    }
}

fn run_android(repo_root: &Path, args: &[String]) -> Result<(), String> {
    let mut debug = false;
    let mut voice_sherpa = true;
    let mut selected: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--debug" => debug = true,
            "--no-voice" => voice_sherpa = false,
            "--abi" => {
                i += 1;
                let Some(value) = args.get(i) else {
                    return Err("--abi requires a value (arm64-v8a or armeabi-v7a)".into());
                };
                let abi = validate_abi(value)?;
                if !selected.iter().any(|s| s == abi) {
                    selected.push(abi.to_owned());
                }
            }
            arg if arg.starts_with("--abi=") => {
                let value = &arg["--abi=".len()..];
                let abi = validate_abi(value)?;
                if !selected.iter().any(|s| s == abi) {
                    selected.push(abi.to_owned());
                }
            }
            other => {
                return Err(format!(
                    "unknown argument `{other}` for `ffi android`\n{}",
                    usage()
                ));
            }
        }
        i += 1;
    }
    if selected.is_empty() {
        selected = vec!["arm64-v8a".into(), "armeabi-v7a".into()];
    }

    let profile = if debug { "debug" } else { "release" };
    let min_sdk = detect_android_min_sdk(repo_root);
    let ndk = Ndk::discover();
    let cargo_config = read_cargo_config(repo_root);

    for abi in selected {
        let target = android_target_for(&abi);
        let upper = target.triple.replace('-', "_").to_ascii_uppercase();
        let linker_env_key = format!("CARGO_TARGET_{upper}_LINKER");
        let env_linker_set = env::var_os(&linker_env_key).is_some();
        let config_linker_set = cargo_config_sets_linker(cargo_config.as_deref(), target.triple);

        let ndk_clang = find_ndk_clang(ndk.as_ref(), &target, min_sdk);
        let linker_to_set = if env_linker_set || config_linker_set {
            None
        } else {
            Some(ndk_clang.clone()?)
        };

        let mut cmd = Command::new("cargo");
        cmd.current_dir(repo_root)
            .arg("build")
            .arg("--offline")
            .arg("-p")
            .arg("ofo-ffi")
            .arg("--target")
            .arg(target.triple);
        if voice_sherpa {
            cmd.arg("--features").arg("voice-sherpa");
        }
        if !debug {
            cmd.arg("--release");
        }
        if let Some(linker) = &linker_to_set {
            cmd.env(&linker_env_key, linker);
        }
        if let Ok(clang) = &ndk_clang {
            configure_ndk_c_compiler(&mut cmd, target.triple, clang);
        }
        if voice_sherpa {
            let sherpa_root = env::var_os("SHERPA_ONNX_ROOT")
                .map(PathBuf::from)
                .unwrap_or_else(|| repo_root.join("third_party/sherpa-onnx"));
            if env::var_os("SHERPA_ONNX_ROOT").is_none() {
                cmd.env("SHERPA_ONNX_ROOT", &sherpa_root);
            }
            // Always override SHERPA_ONNX_LIB_DIR per Android ABI so a host desktop
            // value in the caller's environment cannot leak into cross-compilation.
            cmd.env(
                "SHERPA_ONNX_LIB_DIR",
                sherpa_root.join("jniLibs").join(target.abi_and_target),
            );
        }
        if target.enforce_16k {
            let existing = env::var("RUSTFLAGS").unwrap_or_default();
            const MAX_PAGE_FLAG: &str = "-C link-arg=-Wl,-z,max-page-size=16384";
            let rustflags = if existing.trim().is_empty() {
                MAX_PAGE_FLAG.to_owned()
            } else {
                format!("{} {MAX_PAGE_FLAG}", existing.trim_end())
            };
            cmd.env("RUSTFLAGS", rustflags);
        }

        run_streamed(
            &mut cmd,
            &format!(
                "Android build ({}, {})",
                target.abi_and_target, target.triple
            ),
        )?;

        let built_dir = repo_root.join("target").join(target.triple).join(profile);
        let built_lib = built_dir.join("libofo_ffi.so");
        if !built_lib.is_file() {
            return Err(format!(
                "built library not found at {}; expected crate `ofo-ffi` to produce a cdylib",
                built_lib.display()
            ));
        }

        let dest_dir = repo_root
            .join("ui/android/app/src/main/jniLibs")
            .join(target.abi_and_target);
        fs::create_dir_all(&dest_dir)
            .map_err(|e| format!("failed to create {}: {e}", dest_dir.display()))?;

        let dest_lib = dest_dir.join("libofo_ffi.so");
        copy_file(&built_lib, &dest_lib)?;
        println!("  bundled {}", dest_lib.display());

        if voice_sherpa {
            let sherpa_dir = repo_root
                .join("third_party/sherpa-onnx/jniLibs")
                .join(target.abi_and_target);
            if !sherpa_dir.is_dir() {
                return Err(format!(
                    "vendored sherpa-onnx ABI directory not found: {}",
                    sherpa_dir.display()
                ));
            }
            let mut sherpa_entries: Vec<PathBuf> = fs::read_dir(&sherpa_dir)
                .map_err(|e| format!("failed to read {}: {e}", sherpa_dir.display()))?
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|path| {
                    path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("so")
                })
                .collect();
            sherpa_entries.sort();
            let mut copied = 0usize;
            for src in sherpa_entries {
                let Some(file_name) = src.file_name() else {
                    continue;
                };
                let dest = dest_dir.join(file_name);
                copy_file(&src, &dest)?;
                println!("  bundled {}", dest.display());
                copied += 1;
            }
            if copied == 0 {
                return Err(format!(
                    "no `.so` files found in vendored sherpa-onnx directory {}",
                    sherpa_dir.display()
                ));
            }
        }

        verify_android_binaries(repo_root, &target, ndk.as_ref())?;
    }
    Ok(())
}

fn configure_ndk_c_compiler(cmd: &mut Command, triple: &str, clang: &Path) {
    let underscored = triple.replace('-', "_");
    let clang_str = clang.to_string_lossy().into_owned();
    let cxx = {
        let mut s = clang_str.clone();
        s.push_str("++");
        s
    };
    let ar = clang
        .parent()
        .map(|dir| dir.join(format!("llvm-ar{}", env::consts::EXE_SUFFIX)))
        .filter(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned());

    for key in [&format!("CC_{underscored}"), &format!("CC_{triple}")] {
        if env::var_os(key).is_none() {
            cmd.env(key, &clang_str);
        }
    }
    for key in [&format!("CXX_{underscored}"), &format!("CXX_{triple}")] {
        if env::var_os(key).is_none() {
            cmd.env(key, &cxx);
        }
    }
    if let Some(ar) = ar {
        for key in [&format!("AR_{underscored}"), &format!("AR_{triple}")] {
            if env::var_os(key).is_none() {
                cmd.env(key, &ar);
            }
        }
    }
}

fn verify_android_binaries(
    repo_root: &Path,
    target: &AndroidTarget,
    ndk: Option<&Ndk>,
) -> Result<(), String> {
    let dest_dir = repo_root
        .join("ui/android/app/src/main/jniLibs")
        .join(target.abi_and_target);
    let installed_lib = dest_dir.join("libofo_ffi.so");

    let nm = find_tool_or_ndk("nm", ndk, "llvm-nm")?;
    let mut nm_cmd = Command::new(&nm);
    nm_cmd.arg("-D").arg(&installed_lib);
    let nm_output = run_capture(&mut nm_cmd, &format!("nm -D {}", installed_lib.display()))?;
    check_defined_symbol(&nm_output, JNI_HALT_SYMBOL).map_err(|e| {
        format!(
            "JNI Halt export gate failed for {}: {e}",
            installed_lib.display()
        )
    })?;
    println!("  JNI Halt symbol gate OK: {JNI_HALT_SYMBOL}");

    if target.enforce_16k {
        let readelf = find_tool_or_ndk("readelf", ndk, "llvm-readelf")?;
        let mut sos: Vec<PathBuf> = fs::read_dir(&dest_dir)
            .map_err(|e| format!("failed to read {}: {e}", dest_dir.display()))?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| {
                path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("so")
            })
            .collect();
        sos.sort();
        if sos.is_empty() {
            return Err(format!(
                "16 KB alignment gate found no `.so` files in {}",
                dest_dir.display()
            ));
        }
        for so in sos {
            let mut readelf_cmd = Command::new(&readelf);
            readelf_cmd.arg("-lW").arg(&so);
            let output = run_capture(&mut readelf_cmd, &format!("readelf -lW {}", so.display()))?;
            check_readelf_load_alignments(&output).map_err(|e| {
                format!("16 KB ELF alignment gate failed for {}: {e}", so.display())
            })?;
            println!("  16 KB ELF alignment gate OK: {}", so.display());
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// iOS
// ---------------------------------------------------------------------------

fn run_ios(repo_root: &Path, args: &[String]) -> Result<(), String> {
    let mut debug = false;
    let mut voice_sherpa = true;
    for arg in args {
        match arg.as_str() {
            "--debug" => debug = true,
            "--no-voice" => voice_sherpa = false,
            other => {
                return Err(format!(
                    "unknown argument `{other}` for `ffi ios`\n{}",
                    usage()
                ));
            }
        }
    }

    if env::consts::OS != "macos" {
        return Err(format!(
            "`cargo xtask ffi ios` requires macOS with Xcode installed (current host OS: {}).",
            env::consts::OS
        ));
    }

    let profile = if debug { "debug" } else { "release" };
    let targets = ["aarch64-apple-ios", "aarch64-apple-ios-sim"];
    let mut archives = Vec::new();

    for triple in targets {
        let mut cmd = Command::new("cargo");
        cmd.current_dir(repo_root)
            .arg("build")
            .arg("--offline")
            .arg("-p")
            .arg("ofo-ffi")
            .arg("--target")
            .arg(triple);
        if voice_sherpa {
            cmd.arg("--features").arg("voice-sherpa");
        }
        if !debug {
            cmd.arg("--release");
        }
        if voice_sherpa {
            // Do not let a host desktop SHERPA_ONNX_LIB_DIR leak into iOS cross-compiles.
            cmd.env_remove("SHERPA_ONNX_LIB_DIR");
            if env::var_os("SHERPA_ONNX_ROOT").is_none() {
                cmd.env(
                    "SHERPA_ONNX_ROOT",
                    repo_root.join("third_party/sherpa-onnx"),
                );
            }
        }
        run_streamed(&mut cmd, &format!("iOS build ({triple})"))?;

        let archive = repo_root
            .join("target")
            .join(triple)
            .join(profile)
            .join("libofo_ffi.a");
        if !archive.is_file() {
            return Err(format!(
                "built static archive not found at {}; expected crate `ofo-ffi` to produce a staticlib",
                archive.display()
            ));
        }
        let mut nm_cmd = Command::new("nm");
        nm_cmd.arg(&archive);
        let nm_output = run_capture(&mut nm_cmd, &format!("nm {}", archive.display()))?;
        check_defined_symbol(&nm_output, IOS_HALT_SYMBOL).map_err(|e| {
            format!(
                "C-ABI Halt symbol gate failed for {}: {e}",
                archive.display()
            )
        })?;
        println!("  C-ABI Halt symbol gate OK: {IOS_HALT_SYMBOL} ({triple})");
        archives.push(archive);
    }

    let frameworks_dir = repo_root.join("ui/ios/Frameworks");
    fs::create_dir_all(&frameworks_dir)
        .map_err(|e| format!("failed to create {}: {e}", frameworks_dir.display()))?;
    let xcframework = frameworks_dir.join("OfoFfi.xcframework");
    if xcframework.exists() {
        remove_path(&xcframework)
            .map_err(|e| format!("failed to remove existing {}: {e}", xcframework.display()))?;
    }

    let headers_dir = repo_root.join("crates/ofo-ffi/include");
    let mut xcodebuild = Command::new("xcodebuild");
    xcodebuild.arg("-create-xcframework");
    for archive in &archives {
        xcodebuild.arg("-library").arg(archive);
        if headers_dir.is_dir() {
            xcodebuild.arg("-headers").arg(&headers_dir);
        }
    }
    xcodebuild.arg("-output").arg(&xcframework);
    xcodebuild.current_dir(repo_root);
    run_streamed(&mut xcodebuild, "Package OfoFfi.xcframework")?;
    Ok(())
}

fn remove_path(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

// ---------------------------------------------------------------------------
// Verification gates
// ---------------------------------------------------------------------------

fn run_check(repo_root: &Path) -> Result<(), String> {
    println!("==> FFI verification gates");

    let mut tree_cmd = Command::new("cargo");
    tree_cmd
        .current_dir(repo_root)
        .arg("tree")
        .arg("--offline")
        .arg("-p")
        .arg("ofod")
        .arg("--no-default-features");
    let tree = run_capture(
        &mut tree_cmd,
        "cargo tree --offline -p ofod --no-default-features",
    )?;
    check_forbidden_crates(&tree, &OFOD_ISOLATION_FORBIDDEN)
        .map_err(|e| format!("feature isolation gate failed: {e}"))?;
    println!("  feature isolation OK: ofod --no-default-features is clean");

    let ffi_manifest = repo_root.join("crates/ofo-ffi/Cargo.toml");
    if ffi_manifest.is_file() {
        let manifest = fs::read_to_string(&ffi_manifest)
            .map_err(|e| format!("failed to read {}: {e}", ffi_manifest.display()))?;
        check_ofo_ffi_manifest(&manifest)
            .map_err(|e| format!("ofo-ffi manifest gate failed: {e}"))?;
        println!(
            "  ofo-ffi manifest gate OK: cdylib+staticlib, flutter_rust_bridge =2.13.0 without defaults"
        );

        let mut ffi_tree_cmd = Command::new("cargo");
        ffi_tree_cmd
            .current_dir(repo_root)
            .arg("tree")
            .arg("--offline")
            .arg("-p")
            .arg("ofo-ffi");
        let ffi_tree = run_capture(&mut ffi_tree_cmd, "cargo tree --offline -p ofo-ffi")?;
        check_forbidden_crates(&ffi_tree, &FFI_LOG_FORBIDDEN)
            .map_err(|e| format!("ofo-ffi log-hygiene gate failed: {e}"))?;
        println!("  ofo-ffi log-hygiene gate OK: no android_logger/oslog");
    } else {
        println!("  ofo-ffi crate not present; skipping FFI crate hygiene gate");
    }
    Ok(())
}

fn read_cargo_config(repo_root: &Path) -> Option<String> {
    for name in [".cargo/config.toml", ".cargo/config"] {
        let path = repo_root.join(name);
        if let Ok(content) = fs::read_to_string(path) {
            return Some(content);
        }
    }
    None
}

fn cargo_config_sets_linker(config: Option<&str>, triple: &str) -> bool {
    let Some(config) = config else {
        return false;
    };
    let mut in_target_section = false;
    for raw_line in config.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line.trim_start_matches('[').trim_end_matches(']').trim();
            let normalized = section.replace(['\'', '"'], "");
            in_target_section = normalized == format!("target.{triple}");
            continue;
        }
        if in_target_section && line.starts_with("linker") && line.contains('=') {
            return true;
        }
    }
    false
}

fn detect_android_min_sdk(repo_root: &Path) -> u32 {
    for name in ["build.gradle.kts", "build.gradle"] {
        let path = repo_root.join("ui/android/app").join(name);
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        for line in content.lines() {
            let trimmed = line.trim();
            let Some(pos) = trimmed.find("minSdk") else {
                continue;
            };
            let mut rest = trimmed[pos + "minSdk".len()..].trim_start();
            if let Some(stripped) = rest.strip_prefix("Version") {
                rest = stripped.trim_start();
            }
            if let Some(stripped) = rest.strip_prefix('=') {
                rest = stripped.trim_start();
            }
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(value) = digits.parse::<u32>()
                && value > 0
            {
                return value;
            }
        }
    }
    DEFAULT_ANDROID_MIN_SDK
}

struct Ndk {
    bin_dir: PathBuf,
}

impl Ndk {
    fn discover() -> Option<Self> {
        let mut roots: Vec<PathBuf> = Vec::new();
        for key in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT"] {
            if let Some(value) = env::var_os(key)
                && !value.is_empty()
            {
                roots.push(PathBuf::from(value));
            }
        }
        for key in ["ANDROID_SDK_ROOT", "ANDROID_HOME"] {
            if let Some(sdk) = env::var_os(key)
                && let Some(ndk) = latest_ndk_under(&Path::new(&sdk).join("ndk"))
            {
                roots.push(ndk);
            }
        }
        if let Some(home) = env::var_os("HOME")
            && let Some(ndk) = latest_ndk_under(&Path::new(&home).join("Android/Sdk/ndk"))
        {
            roots.push(ndk);
        }

        for root in roots {
            let prebuilt = root.join("toolchains/llvm/prebuilt");
            let Ok(entries) = fs::read_dir(&prebuilt) else {
                continue;
            };
            let mut host_dirs: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok().map(|e| e.path()))
                .filter(|path| path.is_dir())
                .collect();
            host_dirs.sort();
            for host_dir in host_dirs {
                let bin_dir = host_dir.join("bin");
                if !bin_dir.is_dir() {
                    continue;
                }
                let has_llvm_nm = bin_dir
                    .join(format!("llvm-nm{}", env::consts::EXE_SUFFIX))
                    .is_file()
                    || bin_dir.join("llvm-nm").is_file();
                let has_llvm_readelf = bin_dir
                    .join(format!("llvm-readelf{}", env::consts::EXE_SUFFIX))
                    .is_file()
                    || bin_dir.join("llvm-readelf").is_file();
                if has_llvm_nm || has_llvm_readelf {
                    return Some(Self { bin_dir });
                }
            }
        }
        None
    }
}

fn latest_ndk_under(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut versions: Vec<(Vec<u64>, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(version) = parse_version(name) else {
            continue;
        };
        versions.push((version, path));
    }
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    versions.pop().map(|(_, path)| path)
}

fn parse_version(name: &str) -> Option<Vec<u64>> {
    let mut parts = Vec::new();
    for part in name.split('.') {
        parts.push(part.parse::<u64>().ok()?);
    }
    if parts.is_empty() { None } else { Some(parts) }
}

fn find_ndk_clang(
    ndk: Option<&Ndk>,
    target: &AndroidTarget,
    min_sdk: u32,
) -> Result<PathBuf, String> {
    let Some(ndk) = ndk else {
        return Err(format!(
            "Android NDK not found. Set ANDROID_NDK_HOME or ANDROID_NDK_ROOT (expecting NDK `toolchains/llvm/prebuilt/*/bin`), or configure a linker for `{}` in .cargo/config.toml or via CARGO_TARGET_{}_LINKER.",
            target.triple,
            target.triple.replace('-', "_").to_ascii_uppercase()
        ));
    };
    let base = format!("{}{min_sdk}-clang", target.clang_prefix);
    let candidates = [
        ndk.bin_dir
            .join(format!("{base}{}", env::consts::EXE_SUFFIX)),
        ndk.bin_dir.join(format!("{base}.cmd")),
        ndk.bin_dir.join(&base),
    ];
    if let Some(found) = candidates.iter().find(|path| path.is_file()) {
        return Ok(found.clone());
    }
    Err(format!(
        "NDK clang linker not found for {}: expected `{}` in {}. Check the Android minSdk (detected {min_sdk}) against the installed NDK, or configure the linker manually.",
        target.triple,
        base,
        ndk.bin_dir.display()
    ))
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let exe_suffix = env::consts::EXE_SUFFIX;
    for dir in env::split_paths(&path_var) {
        let direct = dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
        if !exe_suffix.is_empty() {
            let with_suffix = dir.join(format!("{name}{exe_suffix}"));
            if with_suffix.is_file() {
                return Some(with_suffix);
            }
        }
    }
    None
}

fn find_tool_or_ndk(tool: &str, ndk: Option<&Ndk>, ndk_tool: &str) -> Result<PathBuf, String> {
    if let Some(found) = find_on_path(tool) {
        return Ok(found);
    }
    if let Some(ndk) = ndk {
        for candidate in [
            ndk.bin_dir
                .join(format!("{ndk_tool}{}", env::consts::EXE_SUFFIX)),
            ndk.bin_dir.join(ndk_tool),
        ] {
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!(
        "`{tool}` was not found on PATH and NDK `{ndk_tool}` is unavailable. Install binutils (providing `{tool}`) or configure ANDROID_NDK_HOME/ANDROID_NDK_ROOT."
    ))
}

// ---------------------------------------------------------------------------
// Process helpers
// ---------------------------------------------------------------------------

fn format_command(command: &Command) -> String {
    let mut parts = vec![command.get_program().to_string_lossy().into_owned()];
    for arg in command.get_args() {
        parts.push(arg.to_string_lossy().into_owned());
    }
    parts.join(" ")
}

fn run_streamed(command: &mut Command, label: &str) -> Result<(), String> {
    let rendered = format_command(command);
    println!("==> {label}: {rendered}");
    let status = command
        .status()
        .map_err(|e| format!("failed to spawn {label} (`{rendered}`): {e}"))?;
    if !status.success() {
        return Err(format!("{label} failed with {status} (`{rendered}`)"));
    }
    println!("  OK: {label}");
    Ok(())
}

fn run_capture(command: &mut Command, label: &str) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|e| format!("failed to run {label}: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("{label} failed with {}", output.status)
        } else {
            format!("{label} failed with {}: {detail}", output.status)
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn copy_file(src: &Path, dest: &Path) -> Result<(), String> {
    fs::copy(src, dest).map_err(|e| {
        format!(
            "failed to copy {} -> {}: {e}",
            src.display(),
            dest.display()
        )
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Pure verification parsers (unit-tested offline on any host)
// ---------------------------------------------------------------------------

/// Parses `readelf -lW` output and requires every `LOAD` segment to be aligned to at
/// least `0x4000` and a multiple of `0x4000` (Android 16 KB page size).
pub(crate) fn check_readelf_load_alignments(readelf_output: &str) -> Result<(), String> {
    let mut load_count = 0usize;
    for line in readelf_output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.first().copied() != Some("LOAD") {
            continue;
        }
        load_count += 1;
        let Some(align_token) = tokens.last().copied() else {
            return Err("LOAD program header is missing its alignment column".into());
        };
        let Some(alignment) = parse_hex_u64(align_token) else {
            return Err(format!("unparseable LOAD alignment `{align_token}`"));
        };
        if alignment < MIN_LOAD_ALIGNMENT || alignment % MIN_LOAD_ALIGNMENT != 0 {
            return Err(format!(
                "LOAD alignment `{align_token}` must be >= 0x4000 and divisible by 0x4000"
            ));
        }
    }
    if load_count == 0 {
        return Err("no LOAD program headers found".into());
    }
    Ok(())
}

fn parse_hex_u64(token: &str) -> Option<u64> {
    let trimmed = token.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() {
        return None;
    }
    u64::from_str_radix(hex, 16).ok()
}

/// Checks that `symbol` appears as a defined (non-`U`) symbol in `nm` output.
///
/// Accepts Apple's leading-underscore convention (`_ofo_trigger_local_halt`) for both
/// Android and Darwin symbol listings.
pub(crate) fn check_defined_symbol(nm_output: &str, symbol: &str) -> Result<(), String> {
    let target = symbol.trim_start_matches('_');
    let mut saw_undefined = false;
    for line in nm_output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 2 {
            continue;
        }
        let name = tokens[tokens.len() - 1];
        if name.trim_start_matches('_') != target {
            continue;
        }
        let kind_token = tokens[tokens.len() - 2];
        let mut chars = kind_token.chars();
        let (Some(kind), None) = (chars.next(), chars.next()) else {
            continue;
        };
        if matches!(kind, 'U' | 'w' | 'v') {
            saw_undefined = true;
            continue;
        }
        return Ok(());
    }
    if saw_undefined {
        Err(format!(
            "required symbol `{symbol}` is undefined (U) instead of defined/exported"
        ))
    } else {
        Err(format!("required defined symbol `{symbol}` was not found"))
    }
}

/// Fails when any forbidden crate name appears in `cargo tree` output.
pub(crate) fn check_forbidden_crates(tree_output: &str, forbidden: &[&str]) -> Result<(), String> {
    let lower = tree_output.to_ascii_lowercase();
    let found: Vec<&str> = forbidden
        .iter()
        .copied()
        .filter(|name| lower.contains(&name.to_ascii_lowercase()))
        .collect();
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "forbidden crate(s) found in dependency tree: {}",
            found.join(", ")
        ))
    }
}

/// Validates `crates/ofo-ffi/Cargo.toml` prerequisites.
pub(crate) fn check_ofo_ffi_manifest(manifest: &str) -> Result<(), String> {
    let crate_type_line = manifest
        .lines()
        .find(|line| line.trim_start().starts_with("crate-type"))
        .ok_or_else(|| "missing `crate-type` declaration in [lib]".to_owned())?;
    if !(crate_type_line.contains("\"cdylib\"") && crate_type_line.contains("\"staticlib\"")) {
        return Err(format!(
            "`crate-type` must declare both \"cdylib\" and \"staticlib\" (found: {})",
            crate_type_line.trim()
        ));
    }

    let lines: Vec<&str> = manifest.lines().collect();
    let mut frb_ok = false;
    let mut i = 0usize;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.starts_with("flutter_rust_bridge") && trimmed.contains('=') {
            let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.contains("\"=2.13.0\"")
                && (compact.contains("default-features=false")
                    || compact.contains("default_features=false"))
            {
                frb_ok = true;
            }
        } else if trimmed == "[dependencies.flutter_rust_bridge]" {
            let mut section = String::new();
            let mut j = i + 1;
            while j < lines.len() {
                let next = lines[j].trim();
                if next.starts_with('[') {
                    break;
                }
                section.extend(next.chars().filter(|c| !c.is_whitespace()));
                j += 1;
            }
            if section.contains("\"=2.13.0\"")
                && (section.contains("default-features=false")
                    || section.contains("default_features=false"))
            {
                frb_ok = true;
            }
        }
        i += 1;
    }
    if !frb_ok {
        return Err(
            "`flutter_rust_bridge` must be pinned to version `=2.13.0` with `default-features = false`"
                .into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const READELF_TWO_LOADS: &str = "\
Elf file type is DYN (Shared object file)
Entry point 0x0
There are 9 program headers, starting at offset 64

Program Headers:
  Type           Offset   VirtAddr           PhysAddr           FileSiz  MemSiz   Flg Align
  PHDR           0x000040 0x0000000000000040 0x0000000000000040 0x0001f8 0x0001f8 R   0x8
  LOAD           0x000000 0x0000000000000000 0x0000000000000000 0x31a5b0 0x31a5b0 R   0x4000
  LOAD           0x31a5b0 0x000000000031e5b0 0x000000000031e5b0 0x8411e0 0x8411e0 R E 0x10000
  DYNAMIC        0x034000 0x0000000000034000 0x0000000000034000 0x000100 0x000100 RW  0x8
";

    #[test]
    fn readelf_parser_accepts_16k_and_larger_multiples() {
        assert!(check_readelf_load_alignments(READELF_TWO_LOADS).is_ok());
    }

    #[test]
    fn readelf_parser_rejects_4k_and_non_multiples() {
        assert!(
            check_readelf_load_alignments(&READELF_TWO_LOADS.replace("0x4000", "0x1000")).is_err()
        );
        assert!(
            check_readelf_load_alignments(&READELF_TWO_LOADS.replace("0x4000", "0x6000")).is_err()
        );
        assert!(
            check_readelf_load_alignments(&READELF_TWO_LOADS.replace("0x10000", "0x9000")).is_err()
        );
    }

    #[test]
    fn readelf_parser_rejects_unparseable_alignment() {
        assert!(
            check_readelf_load_alignments(&READELF_TWO_LOADS.replace("0x4000", "not-a-number"))
                .is_err()
        );
        assert!(
            check_readelf_load_alignments(&READELF_TWO_LOADS.replace("0x4000", "0xZZZZ")).is_err()
        );
    }

    #[test]
    fn readelf_parser_rejects_missing_load_segments() {
        let without_loads = "\
  Type           Offset   VirtAddr           PhysAddr           FileSiz  MemSiz   Flg Align
  PHDR           0x000040 0x0000000000000040 0x0000000000000040 0x0001f8 0x0001f8 R   0x8
  DYNAMIC        0x034000 0x0000000000034000 0x0000000000034000 0x000100 0x000100 RW  0x8
";
        assert!(check_readelf_load_alignments(without_loads).is_err());
        assert!(check_readelf_load_alignments("").is_err());
    }

    #[test]
    fn nm_checker_accepts_defined_android_and_apple_symbols() {
        let android = "000000000039b1e4 T Java_org_ofo_ofo_1ozi_OfoNodeForegroundService_nativeTriggerLocalHalt\n";
        assert!(check_defined_symbol(android, JNI_HALT_SYMBOL).is_ok());

        let apple = "0000000000000000 T _ofo_trigger_local_halt\n";
        assert!(check_defined_symbol(apple, IOS_HALT_SYMBOL).is_ok());

        let plain = "0000000000000000 T ofo_trigger_local_halt\n";
        assert!(check_defined_symbol(plain, IOS_HALT_SYMBOL).is_ok());
    }

    #[test]
    fn nm_checker_rejects_missing_and_undefined_symbols() {
        let undefined_android = "                 U Java_org_ofo_ofo_1ozi_OfoNodeForegroundService_nativeTriggerLocalHalt\n";
        assert!(check_defined_symbol(undefined_android, JNI_HALT_SYMBOL).is_err());

        let undefined_apple = "                 U _ofo_trigger_local_halt\n";
        assert!(check_defined_symbol(undefined_apple, IOS_HALT_SYMBOL).is_err());

        let missing = "0000000000000000 T some_other_symbol\n";
        assert!(check_defined_symbol(missing, IOS_HALT_SYMBOL).is_err());

        assert!(check_defined_symbol("", JNI_HALT_SYMBOL).is_err());
    }

    #[test]
    fn cargo_tree_checker_catches_all_forbidden_crates() {
        let clean = "\
ofod v0.1.0 (/home/user/ofo/crates/ofod)
├── libofo_node v0.1.0 (/home/user/ofo/crates/libofo_node)
│   ├── blake3 v1.8.9
│   └── snow v0.10.3
└── ofo-proto v0.1.0
";
        let forbidden = [
            "flutter_rust_bridge",
            "sherpa-onnx",
            "sherpa_rs",
            "voice-sherpa",
            "android_logger",
            "oslog",
        ];
        assert!(check_forbidden_crates(clean, &forbidden).is_ok());

        for name in forbidden {
            let dirty = format!("ofod v0.1.0\n└── {name} v0.1.0\n");
            let err = check_forbidden_crates(&dirty, &forbidden)
                .expect_err(&format!("expected `{name}` to be caught"));
            assert!(err.contains(name), "error `{err}` should name `{name}`");
        }
    }

    #[test]
    fn manifest_checker_requires_crate_types_pin_and_disabled_defaults() {
        let good = r#"
[lib]
crate-type = ["cdylib", "staticlib"]

[dependencies]
flutter_rust_bridge = { version = "=2.13.0", default-features = false, features = ["rust-async"] }
"#;
        assert!(check_ofo_ffi_manifest(good).is_ok());

        let missing_staticlib = r#"
[lib]
crate-type = ["cdylib"]

[dependencies]
flutter_rust_bridge = { version = "=2.13.0", default-features = false }
"#;
        assert!(check_ofo_ffi_manifest(missing_staticlib).is_err());

        let wrong_version = r#"
[lib]
crate-type = ["cdylib", "staticlib"]

[dependencies]
flutter_rust_bridge = { version = "2.13.0", default-features = false }
"#;
        assert!(check_ofo_ffi_manifest(wrong_version).is_err());

        let defaults_enabled = r#"
[lib]
crate-type = ["cdylib", "staticlib"]

[dependencies]
flutter_rust_bridge = { version = "=2.13.0" }
"#;
        assert!(check_ofo_ffi_manifest(defaults_enabled).is_err());
    }
}
