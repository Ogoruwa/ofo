# Contributing to Ọfọ

Before contributing, read:

- **[README.md](README.md)** — project overview, goals, risk tiers, and documentation index.
- **[docs/architecture.md](docs/architecture.md)** — engineering rules, security invariants, canonical terminology, *Measured Authority* copy rules, and spelling (**Ọfọ** in prose, ASCII `ofo` in code/identifiers/CLI).
- **[docs/building.md](docs/building.md)** — prerequisites, `third_party/sherpa-onnx/` setup, build commands, feature flags, environment variables, and `xtask` reference.
- **[docs/quickstart.md](docs/quickstart.md)** — setting up and running compiled targets on each platform.
- **[docs/platforms.md](docs/platforms.md)** — cross-platform feature matrix, known issues, and untested targets.
- **[AGENTS.md](AGENTS.md)** — concise entrypoint and guardrails for AI coding agents.
- **[docs/voice-pack.md](docs/voice-pack.md)** — voice-pack preparation, directory layout, `bpe.vocab` export, and fail-closed gates.
- **[ui/README.md](ui/README.md)** — Flutter client (`ofo_ozi`), mobile FFI builds, and UI verification.

For prerequisites, `third_party/sherpa-onnx/` setup, and platform build commands, see **[docs/building.md](docs/building.md)**.

---

## Full Verification Checklist

Run from the repository root before submitting changes:

```bash
# 1. Formatting
cargo fmt --all --check

# 2. Linting (zero warnings)
cargo clippy --offline --workspace --all-targets -- -D warnings

# 3. Voice-enabled lint
SHERPA_ONNX_LIB_DIR="$PWD/third_party/sherpa-onnx/sherpa-onnx-v2.0.4-linux-x64-static-lib/lib" \
  cargo clippy --offline -p ofod --all-targets --features voice-sherpa -- -D warnings

# 4. Workspace tests (unit, Noise vectors, independent Python verifier, manifest gates)
cargo test --offline --workspace

# 5. Feature-gated voice control tests
cargo test --offline -p libofo_node --features voice --test voice_control

# 6. Voice manifest drift check & release gate
cargo xtask voice manifest --dry-run
cargo xtask voice check

# 7. Target-only build isolation check
cargo build --offline -p ofod --no-default-features

# 8. FFI isolation, manifest, and log-hygiene checks
cargo xtask ffi check
```

### Regenerating Generated Files

- **Voice model table** (`crates/ofo-voice/src/generated/models_manifest.rs` from `crates/ofo-voice/voice-pack-manifest.toml`):
  ```bash
  cargo xtask voice manifest
  ```
- **Cryptographic test vectors** (`docs/vectors/ofo-vectors.json` from `tools/vector-gen`; never edit by hand):
  ```bash
  cargo xtask vectors
  cargo test --offline --workspace
  ```
- **Dart protobuf bindings** (`ui/lib/generated/proto/` from `schemas/proto/ofo/ofo.proto`; uses pure-Rust `protox` + repo-local `ui/.dart_tool/pub/bin/protoc_plugin/`, no system `protoc` needed — run `cd ui && dart run protoc_plugin` once if missing):
  ```bash
  cargo xtask proto dart
  ```
- **Flutter codegen & icons/splash** (`*.freezed.dart`, `*.g.dart`, launcher icons, native splash — configured in `ui/pubspec.yaml`, run from `ui/`):
  ```bash
  dart run build_runner build
  dart run flutter_launcher_icons
  dart run flutter_native_splash:create
  ```

For Flutter analysis, tests, and FFI builds, see [ui/README.md](ui/README.md) and [docs/building.md](docs/building.md).
