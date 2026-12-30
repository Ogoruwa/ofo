# **Ọfọ Ozi** Bridges

All UI layers talk to **Ọfọ** through a single abstract interface: [`OfoBridge`](../lib/bridge/ofo_bridge.dart). Platform-specific implementations are selected at startup (see [`main.dart`](../lib/main.dart) and [`bridge_factory.dart`](../lib/bridge/bridge_factory.dart)).

## Bridge Matrix

| Bridge | File | Target Platforms | Transport / Backend | Status |
|---|---|---|---|---|
| `FrbOfoBridge` | [`lib/bridge/frb_bridge.dart`](../lib/bridge/frb_bridge.dart) | Android, iOS | In-process Rust via `flutter_rust_bridge` (`ofo-ffi`) | Implemented (Android verified on device; iOS untested) |
| `UnixSocketOfoBridge` | [`lib/bridge/unix_socket_bridge.dart`](../lib/bridge/unix_socket_bridge.dart) | Linux, macOS, Windows (routed) | Split local `0600` Unix domain sockets (`control.sock` + `admin.sock`) to `ofod` | Implemented on Linux; macOS untested; Windows IPC not supported yet |
| `WebSocketOfoBridge` | [`lib/bridge/web_socket_bridge.dart`](../lib/bridge/web_socket_bridge.dart) | Web | Local WebSocket endpoint | Placeholder / stub (`_notImplemented`) |
| `StubOfoBridge` | [`lib/bridge/stub_bridge.dart`](../lib/bridge/stub_bridge.dart) | Tests & fallback | Deterministic in-memory mock (`dual`, `controller`, `target` presets) | Implemented for widget/unit tests |

## Selection Logic

- [`bridge_factory.dart`](../lib/bridge/bridge_factory.dart) uses conditional exports:
  - [`bridge_factory_io.dart`](../lib/bridge/bridge_factory_io.dart): Linux, macOS, and Windows → `UnixSocketOfoBridge`; Android and iOS → `FrbOfoBridge`.
  - [`bridge_factory_web.dart`](../lib/bridge/bridge_factory_web.dart): Web → `WebSocketOfoBridge`.
  - [`bridge_factory_stub.dart`](../lib/bridge/bridge_factory_stub.dart): unsupported targets.
- [`lib/main.dart`](../lib/main.dart) initializes `OfoRustLib` + `FrbOfoBridge` on Android/iOS, uses `UnixSocketOfoBridge` on desktop (`Linux`, `macOS`, `Windows`), and falls back to `StubOfoBridge.dual()` on bootstrap error.

## Key Differences: `FrbOfoBridge` vs `UnixSocketOfoBridge`

| Area | `FrbOfoBridge` (mobile) | `UnixSocketOfoBridge` (desktop) |
|---|---|---|
| Process model | `EmbeddedNode` runs inside the Flutter app process | Separate `ofod` daemon process |
| Text commands | Calls `submit_command_text(surface_id, text)` in Rust (`ofo-ffi`) | Sends `command.text` frame over `control.sock` (`ofod` runs `ofo_controller::IntentPipeline` when built with `controller`) |
| Voice events | Rust `StreamSink` callbacks | Persistent subscription socket on `control.sock` (`voice.subscribe`) |
| Fresh local unlock | Android BiometricPrompt / iOS LocalAuthentication token | OS Polkit prompt via `pkcheck` on Linux (`--dev-same-uid-auth` for dev/testing) |
| Socket paths | N/A | Mirrors `libofo_node::resolve_ipc_socket_paths()` (`OFO_CONTROL_SOCKET` / `OFO_ADMIN_SOCKET`, then `$XDG_RUNTIME_DIR/ofo/`, then platform fallback) |
| Timeouts | Direct async Rust call | `5 s` default; `60 s` for `admin.voice.configure`, `admin.auth.unlock`, and `admin.pair.start` |

## Adding or Changing a Bridge Method

1. Update the interface in [`lib/bridge/ofo_bridge.dart`](../lib/bridge/ofo_bridge.dart).
2. Update all implementations (`frb_bridge.dart`, `unix_socket_bridge.dart`, `web_socket_bridge.dart`, `stub_bridge.dart`) and test fakes.
3. If the Rust `ofo-ffi` API signature changes, regenerate bindings on your host with `cargo run --offline -p xtask --features codegen -- ffi flutter` — never hand-edit `frb_generated.rs` or `lib/generated/`.
4. Run `cd ui && flutter analyze && flutter test`.
