# Ọfọ Platform Status & Known Issues

Cross-platform implementation matrix, verification status, known runtime issues, and unimplemented pieces for **Ọfọ** and **Ọfọ Ozi**. For build requirements and commands, see [building.md](building.md). For running compiled targets, see [quickstart.md](quickstart.md).

## Legend

| Symbol | Meaning |
| --- | --- |
| ✅ | Implemented and verified on that platform |
| 🟡 | Implemented in code; **untested** on that OS |
| 🚧 | Partial implementation — see platform section below |
| ❌ | Not yet implemented |
| — | Not applicable |

---

## Feature Support Matrix

| Feature / Subsystem | Linux | macOS | Windows | Android | iOS | Web |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| Core wire protocol (`ofo-proto`, Noise-BLAKE3, Protobuf) | ✅ | 🟡 | 🟡 | ✅ | 🟡 | ❌ |
| SQLite stores (`controller.db`, `target.db`, `audit.db`) | ✅ | 🟡 | 🟡 | ✅ | 🟡 | ❌ |
| OS Keyring envelope & node-scoped audit anchor (`ofo-keyring`) | ✅ | 🟡 | 🟡 | 🟡 | 🟡 | — |
| Daemon IPC server (`ofod`: Control + Admin API) | ✅ | 🟡 | ❌ | — | — | ❌ |
| Embedded mobile FFI (`ofo-ffi` / `FrbOfoBridge`) | — | — | — | ✅ | 🟡 | — |
| Desktop IPC bridge (`UnixSocketOfoBridge`) | ✅ | 🟡 | ❌ | — | — | — |
| Offline voice pipeline (`ofo-voice`, `rtrb`, `cpal-host`) | ✅ | 🟡 | 🟡 | ✅ | 🟡 | — |
| Bundled `sherpa-onnx` `v2.0.4` native libs | ✅ | 🚧 | 🚧 | ✅ | 🚧 | — |
| Fresh local OS auth (`local_auth` / admin auth gate) | 🚧 | 🟡 | 🟡 | ✅ | 🟡 | ❌ |
| Target Tier 4 privilege elevation (`ofo-elevate`) | 🚧 | ❌ | ❌ | — | — | — |
| **Ọfọ Ozi** Flutter UI (`ui/`) | ✅ | 🟡 | 🟡 | ✅ | 🟡 | ❌ |
| Home-screen widget / desktop mini-HUD | 🟡 | 🟡 | 🟡 | ✅ | ❌ | — |
| Thin local web client (`ofod --web`) | — | — | — | — | — | ❌ |

---

## Linux

### Verified
- Core Rust workspace, `ofod`, `ofo-cli`, `ofo-voice`, `libofo_node`, `ofo-keyring`, and `ofo-ffi` checks pass.
- `UnixSocketOfoBridge`, `ofod`, and `ofo-cli` all resolve IPC sockets identically: `OFO_CONTROL_SOCKET`/`OFO_ADMIN_SOCKET`, then `$XDG_RUNTIME_DIR/ofo/{control,admin}.sock` (fallback `$XDG_DATA_HOME/ofo/run/` or `~/.local/share/ofo/run/`).
- `cargo xtask ffi android` builds and verifies Android `jniLibs`.

### Known Issues
- **Secret Service keyring:** `zbus-secret-service-keyring-store` (`features = ["crypto-rust"]`) requires an unlocked Secret Service session. Headless hosts without Secret Service cannot persist the keyring-backed audit anchor.
- **Same-UID threat boundary:** Once a user's Secret Service keyring is unlocked, other processes running as the same UID can read/write entries.
- **`ofo-elevate`:** Optional root-owned Tier 4 runner crate exists in the workspace; dedicated build/packaging docs are not written yet.
- **Desktop local auth (`ofod`):** `ofod` IPC admin mutations require fresh local authentication via the daemon's auth gate; full OS-native desktop prompt verification is pending.
- **`getTemporaryDirectory()` returns shared `/tmp`:** On Linux, `path_provider`'s `getTemporaryDirectory()` points at the shared system `/tmp`. Cache sizing and clearing must use `getApplicationCacheDirectory()` (`~/.cache/org.ofo.ofo_ozi`), and `getApplicationDocumentsDirectory()` (`~/Documents`) must not be recursively deleted on desktop.

---

## macOS

### Status: Untested
No macOS host is available in the current environment; **all macOS runtime behavior, Keychain access, and Xcode builds are untested**.

### Known Issues & Unimplemented Items
- **Default socket path:** `UnixSocketOfoBridge`, `ofod`, and `ofo-cli` all default to `$HOME/Library/Application Support/ofo/run/{control,admin}.sock` (unless `OFO_CONTROL_SOCKET`/`OFO_ADMIN_SOCKET` is set), but this has not been runtime-verified on macOS.
- **`sherpa-onnx` `v2.0.4` archive:** Only Linux and Android `v2.0.4` archives are present locally; macOS `SHERPA_ONNX_LIB_DIR` layout and CoreML execution provider benchmarking remain unverified.
- **Keychain behavior:** `apple-native-keyring-store` access rules, locked-keychain handling, and reboot recovery are untested on macOS.

---

## Windows

### Status: Untested
No Windows host is available in the current environment; **all Windows runtime behavior, Credential Manager access, and builds are untested**.

### Known Issues & Unimplemented Items
- **Windows named-pipe IPC is NOT implemented:**
  - **Rust server (`crates/libofo_node/src/ipc.rs`):** Currently uses `tokio::net::UnixListener` only. Needs a `#[cfg(windows)]` `tokio::net::windows::named_pipe::ServerOptions` backend with an owner-only DACL for `\\.\pipe\ofo-control` and `\\.\pipe\ofo-admin`.
  - **Flutter client (`ui/lib/bridge/unix_socket_bridge.dart`):** `dart:io`'s `Socket.connect(..., InternetAddressType.unix)` cannot open Windows `\\.\pipe\...` endpoints without a Win32 FFI wrapper (`CreateFileW` / `ReadFile` / `WriteFile`) or routing Windows IPC through an `ofo-ffi` helper. Until then, connecting on Windows throws an explicit `UnsupportedError`.
- **`sherpa-onnx` `v2.0.4` archive:** Windows native library layout and linking are not yet configured or tested.
- **Credential Manager:** `windows-native-keyring-store` persistence across reboot and same-UID DPAPI limitations are untested on Windows.
- **Target Tier 4 / Job Objects:** Windows Target privilege isolation and Job Object executor enforcement are not yet implemented.

---

## Android

### Status
- `cargo xtask ffi android` builds `arm64-v8a` (with 16 KB ELF alignment gate) and `armeabi-v7a` `libofo_ffi.so` plus bundled `sherpa-onnx` `.so` libraries and verifies the JNI Halt symbol gate.
- Flutter tests, widget layout (including the 4×3 home-screen widget), and debug APK build pass on host.

### Known Issues
- **Live Keystore & reboot tests:** `OfoOziKeystoreEnvelope` JNI registration, locked-device/Keystore unavailable handling, and paired rollback smoke tests still need verification on a physical device.
- **Never use NNAPI:** Deprecated Android NNAPI is explicitly excluded; future acceleration benchmarking will compare CPU vs. XNNPACK (logging the resolved execution provider so silent CPU fallbacks are caught).
- **Audio interruption smoke test:** Incoming-call / competing-mic interruption recovery during KWS has not yet been verified on physical hardware.
- **Hotspot-host routing (unverified across devices):** Some Android hotspot hosts have shown intermittent TCP timeouts or `EINVAL` on port `15615` (even when `ping` succeeds), while QR pairing has worked on a tested hotspot host. Behavior across Android versions and directions remains unverified; prefer a regular Wi-Fi router if connections fail.

---

## iOS

### Status: Untested
No macOS/Xcode host is available in the current environment; **`cargo xtask ffi ios`, `OfoFfi.xcframework`, and all iOS runtime behavior are untested**.

### Known Issues & Unimplemented Items
- **`sherpa-onnx` `v2.0.4` archive:** iOS static library layout and CoreML execution provider benchmarking are unverified.
- **Keychain & background audio:** `apple-native-keyring-store` locked/reboot behavior and iOS audio-session interruption recovery are untested.
- **Home-screen widget:** iOS WidgetKit extension is not yet implemented.

---

## Web

### Status: Not Implemented
The thin local web client is **not yet implemented**.

### Missing Pieces
- Explicit amendment to [architecture.md](architecture.md) §4.1 allowing the opt-in loopback (`127.0.0.1:15815`) listener.
- FRB web glue (`web: true` in `ui/pubspec.yaml`, without compiling WASM from `ofo-ffi`).
- Shared `frame_bridge.dart` / `frame_channel.dart` extracted from `unix_socket_bridge.dart`.
- Conditional imports for the 18 `dart:io`-importing files under `ui/lib/`.
- `ofod --web` listener (`crates/ofod/src/web.rs`), `Origin`/`Host` checks, one-time `ofo web code` CLI bootstrap, and strict CSP.
