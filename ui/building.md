# Building **Ọfọ Ozi** (Flutter UI)

All Flutter/Dart build, codegen, and mobile FFI packaging steps for **Ọfọ Ozi** (`ui/`). For Rust daemon/CLI build requirements, Cargo feature flags, environment variables, and the `xtask` command reference, see [../docs/building.md](../docs/building.md). For runtime setup, see [../docs/quickstart.md](../docs/quickstart.md). For known runtime issues and untested targets, see [../docs/platforms.md](../docs/platforms.md).

---

## 1. Prerequisites

- **Flutter SDK** supporting **Dart `>= 3.9`** (required by `flutter_rust_bridge` `2.13.0`).
- **Linux:** GTK3 dev headers, `gstreamer-1.0` dev headers (`audioplayers_linux`), static `libstdc++` (`flutter_zxing` build hook: `-l:libstdc++.a` — Fedora: `libstdc++-static`).
- **Protobuf codegen (optional):** Uses pure-Rust `protox` in `xtask` plus the repo-local `protoc_plugin` dev dependency — no system `protoc` required.
- **Android builds:** Android NDK + Rust targets `aarch64-linux-android` (`arm64-v8a`, 16 KB aligned) and `armv7-linux-androideabi` (`armeabi-v7a`) + `third_party/sherpa-onnx/jniLibs/<abi>/`.
- **iOS builds (macOS only):** Xcode + Rust targets `aarch64-apple-ios` and `aarch64-apple-ios-sim`.

---

## 2. Desktop (**Ọfọ Ozi** — Linux, macOS, Windows)

All desktop targets (`Linux`, `macOS`, `Windows`) route through `UnixSocketOfoBridge` in `ui/lib/bridge/bridge_factory_io.dart` to connect to `ofod`'s split `0600` IPC sockets (mobile uses `FrbOfoBridge`). See [docs/bridges.md](docs/bridges.md) for bridge details.

```bash
cd ui
flutter pub get
flutter run -d linux     # or: macos | windows
```

Release builds:

```bash
cd ui
flutter build linux --release    # on Linux
flutter build macos --release    # on macOS
flutter build windows --release  # on Windows
```

---

## 3. Android (**Ọfọ Ozi** + Embedded `ofo-ffi`)

`cargo xtask ffi android` cross-compiles `crates/ofo-ffi` as a `cdylib` (`libofo_ffi.so`), bundles it (and vendored `sherpa-onnx` `.so` files when voice is enabled) into `ui/android/app/src/main/jniLibs/<abi>/` (gitignored), and runs two mandatory binary gates:

1. **JNI Halt export gate (`nm -D`):** verifies `Java_org_ofo_ofo_1ozi_OfoNodeForegroundService_nativeTriggerLocalHalt` is exported.
2. **16 KB ELF page-size alignment gate (`readelf -lW`, `arm64-v8a` only):** passes `-C link-arg=-Wl,-z,max-page-size=16384` and checks every `.so` in `jniLibs/arm64-v8a/` has `LOAD` alignment `>= 0x4000`.

### Rust targets & ABIs

| `--abi` | Rust target triple | Clang prefix | 16 KB alignment gate |
| --- | --- | --- | --- |
| `arm64-v8a` | `aarch64-linux-android` | `aarch64-linux-android` | Yes |
| `armeabi-v7a` | `armv7-linux-androideabi` | `armv7a-linux-androideabi` | No |

When `--abi` is omitted, both `arm64-v8a` and `armeabi-v7a` are built.

### Build `jniLibs`

```bash
# Release, both ABIs, with voice-sherpa (requires third_party/sherpa-onnx/jniLibs/<abi>/*.so)
cargo xtask ffi android

# Single ABI or debug profile
cargo xtask ffi android --abi arm64-v8a
cargo xtask ffi android --debug --abi arm64-v8a

# Without native voice libraries (omits --features voice-sherpa and sherpa-onnx bundling)
cargo xtask ffi android --no-voice
```

`xtask` auto-discovers the NDK from `ANDROID_NDK_HOME`, `ANDROID_NDK_ROOT`, `ANDROID_SDK_ROOT/ndk`, `ANDROID_HOME/ndk`, or `$HOME/Android/Sdk/ndk`, detects `minSdk` from `ui/android/app/build.gradle(.kts)` (default `24`), and sets `CARGO_TARGET_<TRIPLE>_LINKER`, `CC_*`, `CXX_*`, and `AR_*` unless already configured via environment or `.cargo/config.toml`.

> - Always build Android via `cargo xtask ffi android` rather than `cargo build --target aarch64-linux-android` directly — direct `cargo build` skips NDK clang auto-discovery (which breaks `blake3`).
> - `cargo xtask ffi android` always overrides `SHERPA_ONNX_LIB_DIR` to `<sherpa_root>/jniLibs/<abi>` per ABI so a host desktop value in your shell cannot leak into cross-compilation.

### Build the APK

```bash
cd ui
flutter pub get
flutter build apk --debug      # or: --release
```

---

## 4. iOS (**Ọfọ Ozi** + Embedded `ofo-ffi`)

`cargo xtask ffi ios` **must be run on macOS with Xcode installed**. It cross-compiles `crates/ofo-ffi` as a `staticlib` (`libofo_ffi.a`) for both:

- `aarch64-apple-ios` (physical devices)
- `aarch64-apple-ios-sim` (Apple Silicon Simulator)

For each archive it runs the **C-ABI Halt symbol gate (`nm`)** verifying `ofo_trigger_local_halt` is defined, then packages both slices (plus C headers from `crates/ofo-ffi/include/` if present) into `ui/ios/Frameworks/OfoFfi.xcframework` via `xcodebuild -create-xcframework`.

### Build the XCFramework

```bash
# Release, with voice-sherpa (defaults SHERPA_ONNX_ROOT to third_party/sherpa-onnx)
cargo xtask ffi ios

# Debug profile
cargo xtask ffi ios --debug

# Without native voice libraries
cargo xtask ffi ios --no-voice
```

> When `voice-sherpa` is enabled, `cargo xtask ffi ios` clears `SHERPA_ONNX_LIB_DIR` from the child build environment so a host macOS desktop value cannot leak into iOS device or simulator cross-compiles.

### Build the iOS app bundle

```bash
cd ui
flutter pub get
flutter build ios --no-codesign
```

---

## 5. Web (Thin Local Client)

> **Status:** Not yet implemented. Core prerequisite `cargo xtask proto dart` is already wired; the daemon WebSocket listener (`crates/ofod/src/web.rs`), shared `frame_bridge.dart`, and conditional imports for the `dart:io` files under `ui/lib/` are still pending.

### Planned architecture & security constraints
- Opt-in only (`ofod --web`), bound strictly to loopback `127.0.0.1:15815` (never `0.0.0.0`).
- Same-origin static assets + binary `ofo.v1.Frame` WebSockets on `/ofo/control` and `/ofo/admin` (exact `Origin`/`Host` checks, one-time `ofo web code` bootstrap, no codes/tokens in URLs or browser storage).
- Uses FRB web glue (`web: true` in `ui/pubspec.yaml`) for Dart DTOs **without** compiling WASM from `ofo-ffi`.
- Requires an explicit amendment to `docs/architecture.md` §4.1 before implementing `ofod --web`.

### Web build command (once web gates are complete)

```bash
cd ui
flutter pub get
flutter build web --release --no-web-resources-cdn
```

`--no-web-resources-cdn` is mandatory so the bundle makes zero internet requests.

---

## 6. Codegen & Asset Generation

Run from the **repository root**:

```bash
# Regenerate Rust/Dart flutter_rust_bridge bindings (auto-invokes --features codegen if needed)
cargo xtask ffi flutter

# Regenerate Dart protobuf bindings from schemas/proto/ofo/ofo.proto
# (run `cd ui && dart run protoc_plugin` once if missing)
cargo xtask proto dart
```

Run from `ui/` when changing annotated Dart models/providers (`freezed`, `json_serializable`, `riverpod_generator`) or app icon/splash assets (all configured in `ui/pubspec.yaml`):

```bash
# Regenerate *.freezed.dart and *.g.dart
dart run build_runner build

# Regenerate launcher icons (Android, iOS, macOS, Windows, Web) from assets/app/icon.png
dart run flutter_launcher_icons

# Regenerate native splash screens (Android + Android 12, iOS)
dart run flutter_native_splash:create
```

Keep `ui/android/app/src/main/jniLibs/` and `third_party/` out of git.

---

## 7. Verification

See [../CONTRIBUTING.md#full-verification-checklist](../CONTRIBUTING.md#full-verification-checklist).
