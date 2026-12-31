# Ọfọ Building Guide

Complete guide for building **Ọfọ** and **Ọfọ Ozi** from source across desktop, Android, iOS, and Web, and referencing every Cargo feature flag, environment variable, platform backend, and `xtask` command. Once built, see [quickstart.md](quickstart.md) to set up and run compiled targets.

---

## 1. Prerequisites

- **Rust toolchain:** Pinned in [rust-toolchain.toml](../rust-toolchain.toml) (`rustfmt`, `clippy`). Do **not** unset `RUSTC_WRAPPER` if configured.
- **Python 3:** Standard library covers `tools/gen_voice_manifest.py` and `tools/check_voice_pack_release.py`. Install `blake3`, `cryptography`, and `sentencepiece` inside `.venv/` for `tools/vector_check.py` and `tools/export_bpe_vocab.py`.
- **Flutter SDK** (for **Ọfọ Ozi** under `ui/`).
- **Protocol Buffers (`cargo xtask proto dart`):** Uses pure-Rust `protox` (vendored) plus the repo-local `protoc_plugin` dev dependency in `ui/pubspec.yaml` — no system `protoc` binary required. Run `cd ui && dart run protoc_plugin` once if `ui/.dart_tool/pub/bin/protoc_plugin/` is absent.
- **Optional — offline voice (`sherpa-onnx`):** extract the pinned `v2.0.4` libraries under `third_party/sherpa-onnx/` (gitignored; see Section 2). No crate auto-downloads model weights or native binaries.
- **FRB codegen (only when changing `crates/ofo-ffi/src/api.rs`):** `libclang` — `libclang-dev` (Debian/Ubuntu), `clang-devel` (Fedora), `brew install llvm` (macOS), or LLVM/Clang on Windows.

### Platform-Specific Build Prerequisites

| Platform | Required System / SDK Tooling | Optional Voice / Extra Features |
| --- | --- | --- |
| **Linux** | C/C++ toolchain, `cmake`, `pkg-config`, GTK3 dev headers, `gstreamer-1.0` dev headers (required by `audioplayers_linux`), `dbus` dev headers (for `zbus-secret-service-keyring-store`), static `libstdc++` (required by `flutter_zxing` Linux build hook: `-l:libstdc++.a`). Debian/Ubuntu: `libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev`; Fedora: `gstreamer1-devel gstreamer1-plugins-base-devel libstdc++-static`; Arch: `gstreamer gst-plugins-base`. | `sherpa-onnx` `v2.0.4` Linux static lib + ALSA dev headers (`libasound2-dev` / `alsa-lib-devel`) for `cpal-host`; BlueZ dev headers for `ofod --features bluer`. |
| **macOS** | Xcode + Xcode Command Line Tools (`clang`, `xcodebuild`, `nm`), CocoaPods (for Flutter macOS plugins). *Untested in current environment.* | Matching `sherpa-onnx` `v2.0.4` macOS library archive (`SHERPA_ONNX_LIB_DIR`). |
| **Windows** | Visual Studio Build Tools with **Desktop development with C++** (MSVC toolchain + Windows SDK, required by Flutter Windows & Rust MSVC target). *Untested in current environment.* | Matching `sherpa-onnx` `v2.0.4` Windows library archive (`SHERPA_ONNX_LIB_DIR`). Named-pipe IPC is not yet implemented (see [platforms.md](platforms.md)). |
| **Android** | Android SDK + **Android NDK** (`toolchains/llvm/prebuilt/*/bin`), JDK, plus Rust targets:<br>`rustup target add aarch64-linux-android armv7-linux-androideabi` | `sherpa-onnx` `v2.0.4` Android `jniLibs/{arm64-v8a,armeabi-v7a}/` (omit with `--no-voice`). |
| **iOS** | **macOS host** with Xcode (`xcodebuild`, `nm`) and CocoaPods, plus Rust targets:<br>`rustup target add aarch64-apple-ios aarch64-apple-ios-sim`. *Untested in current environment.* | Matching `sherpa-onnx` `v2.0.4` iOS static libs (omit with `--no-voice`). |
| **Web** | Flutter SDK (web build not yet enabled — see Section 7 and [platforms.md](platforms.md)). | Not applicable. |

---

## 2. Third-Party Setup (`third_party/sherpa-onnx/`)

Only required when building with `voice-sherpa`, `cpal-host`, or `ofo-ffi` without `--no-voice`. `third_party/` is gitignored — never commit native binaries, archives, or model weights.

**Ọfọ** pins `sherpa-onnx` to **`v2.0.4`** and does not auto-download libraries. Obtain the release archives for your target platform from the official `sherpa-onnx` `v2.0.4` release, verify their checksums (`sha256sum`) before extracting, and never run unpinned remote installers.

### Directory layout

```text
third_party/sherpa-onnx/
├── sherpa-onnx-v2.0.4-linux-x64-static-lib/
│   └── lib/                     # libsherpa-onnx-*.a, libonnxruntime.a, libkaldi-*.a, ...
└── jniLibs/
    ├── arm64-v8a/               # libonnxruntime.so, libsherpa-onnx-{c-api,cxx-api,jni}.so
    └── armeabi-v7a/             # libonnxruntime.so, libsherpa-onnx-{c-api,cxx-api,jni}.so
```

### Extract the pinned archives

```bash
mkdir -p third_party/sherpa-onnx
cd third_party/sherpa-onnx

# Linux static library (for ofod --features voice-sherpa and ofo-voice --features cpal-host)
tar -xjf sherpa-onnx-v2.0.4-linux-x64-static-lib.tar.bz2

# Android shared libraries (for cargo xtask ffi android)
tar -xjf sherpa-onnx-v2.0.4-android.tar.bz2
```

For macOS, Windows, or iOS builds with voice enabled, extract the matching `sherpa-onnx` `v2.0.4` archive into `third_party/sherpa-onnx/` and set `SHERPA_ONNX_LIB_DIR` (or `SHERPA_ONNX_ROOT` for `xtask`) to the extracted directory. To skip native voice libraries entirely, omit `--features voice-sherpa` on desktop or pass `--no-voice` to `cargo xtask ffi android` / `cargo xtask ffi ios`.

---

## 3. Daemon (`ofod`) & CLI (`ofo-cli`)

### Minimal build (target-only; no voice, mic, or `sherpa-onnx`)
```bash
cargo build --offline --release -p ofod -p ofo-cli
cargo build --offline -p ofod --no-default-features   # dev isolation check
```

### With local microphone capture & offline STT/KWS (`voice-sherpa`)
```bash
export SHERPA_ONNX_LIB_DIR="$PWD/third_party/sherpa-onnx/sherpa-onnx-v2.0.4-linux-x64-static-lib/lib"
cargo build --offline --release -p ofod --features voice-sherpa
cargo build --offline --release -p ofo-cli
```

### Local dev push-to-talk smoke run
```bash
export SHERPA_ONNX_LIB_DIR="$PWD/third_party/sherpa-onnx/sherpa-onnx-v2.0.4-linux-x64-static-lib/lib"
cargo run --offline -p ofod --features voice-sherpa -- \
  --mode controller --data-dir /tmp/ofo-dev --models-root models/extracted

# In another terminal (Enter stops, Ctrl+C cancels)
cargo run --offline -p ofo-cli -- --data-dir /tmp/ofo-dev voice listen
```

> **Note on other workspace components:** `crates/ofo-elevate` (optional Linux root-owned Tier 4 runner) and `benchmarks/ng-voice/` (Python voice accuracy/latency harness) live in the workspace; their dedicated build and usage guides have not been written yet.

---

## 4. Flutter Client (**Ọfọ Ozi** — Desktop, Android, iOS, Web)

All UI build steps, mobile FFI packaging (`cargo xtask ffi android` / `cargo xtask ffi ios`), Dart/FRB codegen, and asset generation live in [../ui/docs/building.md](../ui/docs/building.md).

---

## 5. Cargo Feature Flags

All crates default to `features = []` so core builds stay fast, offline, and free of native audio or Bluetooth dependencies.

| Crate | Feature | Enables | Notes |
| --- | --- | --- | --- |
| `ofo-voice` | `sherpa-onnx` | `dep:sherpa-onnx` | Verified offline STT/VAD/KWS loaders (`=2.0.4`, no auto-download). Requires `SHERPA_ONNX_LIB_DIR`. |
| `ofo-voice` | `cpal-host` | `dep:cpal`, `sherpa-onnx` | Shared `cpal` `0.18.2` lock-free `rtrb` ring capture, `LinearResampler`, `PreRollBuffer`, and KWS listener helpers (`ofo_voice::cpal_host`). |
| `libofo_node` | `voice` | `dep:ofo-controller`, `dep:ofo-voice` | RAM-only `VoiceController` and lifecycle hooks without native inference libraries. |
| `libofo_node` | `voice-sherpa` | `voice`, `ofo-voice/sherpa-onnx` | Enables `sherpa-onnx` model support inside `libofo_node`. |
| `ofod` | `voice` | `libofo_node/voice` | Voice lifecycle control without microphone capture or `sherpa-onnx`. |
| `ofod` | `voice-sherpa` | `voice`, `ofo-voice/cpal-host`, `libofo_node/voice-sherpa`, `dep:sherpa-onnx` | Full Linux desktop mic capture and STT/KWS via `ofo_voice::cpal_host`. |
| `ofod` | `bluer` | `dep:bluer`, `dep:futures-util` | Optional Linux BlueZ Bluetooth support. |
| `ofo-ffi` | `voice-sherpa` | `dep:ndk-context`, `dep:sherpa-onnx`, `ofo-voice/cpal-host`, `libofo_node/voice-sherpa` | Full embedded mobile/desktop voice capture and STT/KWS via `ofo_voice::cpal_host`. |
| `xtask` | `codegen` | `dep:flutter_rust_bridge_codegen` | In-process FRB Dart/Rust binding regeneration (`ffi flutter`). |

---

## 6. Environment Variables

| Variable | Used by | Purpose |
| --- | --- | --- |
| `SHERPA_ONNX_LIB_DIR` | `ofo-voice`, `ofod`, `ofo-ffi`, `ffi android` | Directory containing `sherpa-onnx` `v2.0.4` libraries (e.g., `$PWD/third_party/sherpa-onnx/sherpa-onnx-v2.0.4-linux-x64-static-lib/lib`). Always overridden per ABI by `ffi android` and stripped by `ffi ios`. |
| `SHERPA_ONNX_ROOT` | `ffi android`, `ffi ios` | Root directory for vendored `sherpa-onnx` artifacts (defaults to `third_party/sherpa-onnx`). |
| `OFO_CONTROL_SOCKET` / `OFO_ADMIN_SOCKET` | `ofod`, `ofo-cli`, `UnixSocketOfoBridge` | Override default IPC socket paths (Linux: `$XDG_RUNTIME_DIR/ofo/`, fallback `$XDG_DATA_HOME/ofo/run/` or `~/.local/share/ofo/run/`; macOS: `~/Library/Application Support/ofo/run/`). |
| `OFO_VOICE_MODELS_ROOT` | `ofod`, **Ọfọ Ozi** | Default directory where controller/dual nodes look for verified offline voice models on startup. |
| `ANDROID_NDK_HOME` / `ANDROID_NDK_ROOT` | `ffi android` | Explicit Android NDK path for clang linker, `llvm-nm`, and `llvm-readelf`. |
| `ANDROID_SDK_ROOT` / `ANDROID_HOME` | `ffi android` | Fallback SDK root; `xtask` selects the highest version under `ndk/`. |
| `CARGO_TARGET_<TRIPLE>_LINKER` | `ffi android` | Override auto-detected NDK clang linker for a target triple. |
| `CC_<triple>` / `CXX_<triple>` / `AR_<triple>` | `ffi android` | Override NDK C/C++/archiver tools (set automatically if unset). |

---

## 7. Platform OS Keyring Backends (`ofo-keyring`)

`ofo-keyring` uses `keyring-core` directly with target-gated persistent store crates (no `keyutils` fallback, no file-based desktop anchor fallback):

| Target OS | Store Crate | Persistence & Notes |
| --- | --- | --- |
| **Linux** | `zbus-secret-service-keyring-store` (`features = ["crypto-rust"]`) | Persistent Secret Service over D-Bus. Unavailable without an unlocked session keyring. |
| **macOS / iOS** | `apple-native-keyring-store` | Keychain (`apple_native_keyring_store::keychain::Store`). |
| **Windows** | `windows-native-keyring-store` | Credential Manager (`windows_native_keyring_store::Store`). |
| **Android** | Kotlin `OfoOziKeystoreEnvelope` (JNI) | Registered via `ofo_keyring::register_process_envelope(...)`. |

Audit anchors are scoped to the full 52-character Base32 `display_id` (`audit-tip:<display_id>`).

---

## 8. Complete `xtask` Command Reference

Matches `xtask/src/main.rs`:

| Command | Purpose |
| --- | --- |
| `cargo xtask ci [--release] [--skip-flutter\|--rust-only\|--flutter-only]` | Run full CI: `cargo fmt --all`, FRB regen, feature-matrix `cargo clippy`, workspace + all-feature `cargo build` (`ofod`, `ofo-ffi`), `cargo test`, `ffi check`, `voice check`, and Flutter CI (`dart run build_runner build`, `dart format .`, `flutter analyze`, `flutter test`). Does not build Android/iOS mobile artifacts. |
| `cargo xtask vectors` | Regenerate `docs/vectors/ofo-vectors.json` (never hand-edit). |
| `cargo xtask proto dart` | Regenerate `ui/lib/generated/proto/` via pure-Rust `protox` + repo-local `protoc_plugin` (run `cd ui && dart run protoc_plugin` once if missing). |
| `cargo run --offline -p xtask --features codegen -- ffi flutter` | Regenerate FRB Rust/Dart bindings (`crates/ofo-ffi/src/frb_generated.rs` & `ui/lib/generated/bridge/`) using `ui/pubspec.yaml`. |
| `cargo xtask ffi android [--debug] [--no-voice] [--abi arm64-v8a\|armeabi-v7a]` | Cross-compile `libofo_ffi.so`, bundle `jniLibs/<abi>/`, and run JNI Halt + 16 KB alignment gates. |
| `cargo xtask ffi ios [--debug] [--no-voice]` | Cross-compile `libofo_ffi.a` for device + simulator, verify `ofo_trigger_local_halt`, and package `ui/ios/Frameworks/OfoFfi.xcframework` (macOS only). |
| `cargo xtask ffi check` | Run `ofod --no-default-features` isolation, `ofo-ffi` manifest, and log-hygiene gates. |
| `cargo xtask voice check` | Run `tools/check_voice_pack_release.py`. |
| `cargo xtask voice manifest [--dry-run]` | Regenerate `crates/ofo-voice/src/generated/models_manifest.rs` via `tools/gen_voice_manifest.py` (never hand-edit). |
| `cargo xtask voice bundle [--models-root <dir>] [--output <zip>] [--model <id>] [--dry-run]` | Bundle a verified voice pack via `tools/bundle_voice_pack.py`. |

For Flutter codegen and asset generation (`build_runner`, `flutter_launcher_icons`, `flutter_native_splash`), see [../ui/building.md#6-codegen--asset-generation](../ui/building.md#6-codegen--asset-generation).

---

## 9. Verification

See [../CONTRIBUTING.md#full-verification-checklist](../CONTRIBUTING.md#full-verification-checklist).
