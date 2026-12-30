# `ofo_ozi` — Ọfọ Flutter Client

The Flutter app for **Ọfọ**, targeting mobile (Android, iOS) and desktop (Linux, macOS, Windows, Quick Actions, and mini-HUD).

- **Building, mobile FFI packaging & codegen:** [building.md](building.md)
- **Bridge contracts & desktop/mobile/stub mapping:** [docs/bridges.md](docs/bridges.md)
- **Daemon IPC (`control.sock` / `admin.sock`):** [../docs/ipc.md](../docs/ipc.md)
- **Running compiled targets:** [../docs/quickstart.md](../docs/quickstart.md)
- **Platform matrix & known runtime issues:** [../docs/platforms.md](../docs/platforms.md)
- **Verification checklist:** [../CONTRIBUTING.md#full-verification-checklist](../CONTRIBUTING.md#full-verification-checklist)

---

## Voice Model Configuration & Security

- On startup, controller/dual Nodes look for verified models in `$OFO_VOICE_MODELS_ROOT` or `<dataDir>/models`.
- At runtime, configure a local directory or import a standalone `.zip` voice-pack bundle via **Settings → Advanced Settings → Voice Models** (**Browse ZIP** / path input, atomically extracted to `voice-models` and verified against pinned BLAKE3 digests).
- **Security → Local unlock** triggers hardware-backed OS biometric/credential unlock (`org.ofo.ofo_ozi/local_auth`) for pairing, policy changes, and clearing Tier 9 Kill.
- See [../docs/voice-pack.md](../docs/voice-pack.md) for the expected directory structure and manifest rules.

---

## Layout

- `lib/bridge/` — `OfoBridge` contract and platform adapters (see [docs/bridges.md](docs/bridges.md)).
- `lib/generated/` — generated FRB and protobuf bindings (never hand-edit; see [building.md](building.md#6-codegen--asset-generation)).
- `lib/models/`, `lib/providers/`, `lib/routes/`, `lib/widgets/` — Riverpod state, named routes, and UI components.
- `test/` — deterministic widget and provider tests backed by `StubOfoBridge`.
