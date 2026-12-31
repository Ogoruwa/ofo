# Ọfọ

**Ọfọ** lets a person control a network of their own devices by text or voice, from any of them, without a cloud account or internet dependency.

* **Guiding principle:** Privacy and security before convenience.
* **Theme (*Measured Authority*):** Named after the Igbo *Ọfọ* (legitimate authority and spoken decree), Ọfọ's interface, CLI, and documentation are calm, plain, and direct—brief on routine success, clear in plain English about risk and consequences, honest about the difference between refusal, halt, and network failure, and never guessing silently.

---

## Core Goals

1. **Efficient speech-to-text:** Local by default, low latency (<1.5 s end-of-speech to Action on LAN), low battery use, and volatile RAM-only 16 kHz audio zeroed immediately after inference. Tuned and benchmarked first for English with Nigerian accents in noisy environments.
2. **Accurate execution:** Deterministic grammar-constrained recognition paired with a fixed, unshadowable intent pipeline. Ọfọ does what was meant, or asks.
3. **Safety:** Nothing destructive happens by accident or by an outsider. Pairing defaults to deny-all; destructive and privileged capabilities require authenticator-app OTPs and fresh local unlock; `cancel` and Tier 9 `control.kill` remain reachable at all times.
4. **User freedom:** Owners define local aliases, macros, Scripts, Plugins, and per-Controller policies without surrendering keys, accounts, or transcripts.
5. **Cross-platform interoperability:** Every Node — across Android, iOS, Linux, macOS, and Windows — speaks the same Noise-BLAKE3 + Protobuf wire protocol and discovery format so mobile and desktop devices pair and control each other seamlessly.

### Out of Scope (Initial Release)

Ọfọ intentionally excludes:

* Internet relays and remote routing
* Screen streaming
* Controlling devices owned by other people
* Simulated OS keystrokes/clicks or Android `AccessibilityService` automation
* Full `$HOME` or file-content indexing
* Hardware security keys
* **On-screen Target approval** (prohibited; Tiers 3 and 4 verify exclusively via an authenticator app)
* Offline command queuing (unreachable Targets fail fast)
* Multi-step group batches (`Plan` is single-Target; `Batch` is single-Command)
* Open-ended autonomous browser or app agents

---

## Architectural Invariants

Ọfọ is built library-first around `libofo_node`, embedded behind Unix domain sockets / named pipes in `ofod` on desktop (Linux, macOS, Windows) and in-process via FFI (`flutter_rust_bridge`) on mobile (Android, iOS).

1. **The Target is the sole authority** *(with documented Controller-enforced guardrails: Tier 2 confirmation/speaker-match and fresh local Controller unlock for Tiers 3, 4, and 9)*. A Controller can only request; the Target decides what runs.
2. **Transport, UI, and OS independence.** Core protocol and policy logic never depend on a specific UI, transport, or operating system.
3. **No language model executes directly.** Default input runs strictly in deterministic grammar mode. Any opt-in local LLM fallback may only propose a schema-validated `Command` or `Plan`.

### Subsystem Isolation & Threat Scope

* **Strict Controller / Target split:** Controller and Target run as independent subsystems with zero shared mutable state and separate SQLite databases (`controller.db`, `target.db`, `audit.db`).
  * A `controller`-only Node binds no listening port and emits zero mDNS or Bluetooth advertisements.
  * A `target`-only Node loads no microphone, `ofo-voice`, profile manager, or intent pipeline.
  * Self-commands on a `dual` Node still traverse the full Target Policy Engine, confirmation/OTP rules, concurrency locks, and hash-chained Audit Log.
* **Desktop IPC split:** `ofod` separates the user-restricted `Control API` socket (commands, lifecycle events, status) from the `Target Admin API` socket (pairing, policy mutations, visibility, OTP enrollment, revocations, clearing Tier 9 Kill—gated on fresh local OS authentication).
* **Same-UID scope & Tier 4 privilege separation:** Same-UID malware on a Target is explicitly out of scope for user-session Tiers 0–3. On Linux, Tier 4 administrative capabilities run inside `ofo-elevate`, an optional root-owned binary holding its own allowlist, TOTP replay state, and root-enrolled OTP secrets under `/var/lib/ofo-elevate/` (`0700`, files `0600` `root:root`)—never readable by `ofod`.

---

## Risk Tiers

| Tier | Scope | Examples | Default | Approval Required | Concurrency | Timeout |
| --- | --- | --- | --- | --- | --- | --- |
| **0** | Read | `device.battery`, `device.status`, `files.search` | Run | None | 10 (shared with Tier 1) | 10 s |
| **1** | Reversible | `media.pause`, `audio.mute`, `session.lock` | Run | None | 10 (shared with Tier 0) | 15 s |
| **2** | Disruptive | `app.close`, `power.suspend`, `files.trash` | Confirm | Explicit confirmation (Controller-enforced) | 1 (shared with Tiers 3–4) | 20 s |
| **3** | Destructive | `files.delete` | Verify | `<target> (Standard)` OTP + fresh local unlock | 1 (shared with Tiers 2, 4) | 30 s |
| **4** | Privileged | `service.restart`, `pkg.install` | Off | `<target> (Elevated)` OTP in `ofo-elevate` + fresh local unlock | 1 (shared with Tiers 2–3) | 60 s (`pkg.install`: 10 min, non-interruptible) |
| **9** | Kill | `control.kill` | Off (per personal Controller) | Kill-capable Controller + fresh local unlock *(no OTP)* | Always accepted | 10 s *(blocks new work immediately; `pkg.install` finishes)* |

---

## Workspace Layout

```text
.
├── crates/
│   ├── ofo-proto/       # Wire framing, Noise-BLAKE3 primitives, replay guard, node_id, audit hash chain
│   ├── ofo-catalog/     # Built-in semantic Capabilities, argument schemas, tiers, timeouts, templates
│   ├── ofo-controller/  # Peer directory, groups, profiles, InteractionSessions, priority intent pipeline
│   ├── ofo-target/      # Policy engine, shared OTP store/verifier, concurrency locks, process-tree executor
│   ├── ofo-keyring/     # Cross-platform OS keyring envelope & audit anchor store (keyring-core + Android JNI)
│   ├── ofo-voice/       # Off-UI-thread RAM-only audio pipeline (denoiser, VAD, KWS, grammar STT, speaker ID)
│   ├── libofo_node/     # Embeddable Node runtime wiring enabled roles, storage, transports, and APIs
│   ├── ofo-ffi/         # Mobile `flutter_rust_bridge` v2.13 bindings & native Halt exports
│   ├── ofod/            # Desktop daemon exposing libofo_node over Control API and Target Admin API IPC
│   ├── ofo-cli/         # `ofo` CLI (run, shell, pair, policy, visibility, kill, log, doctor, voice)
│   └── ofo-elevate/     # Optional Linux root-owned Tier 4 runner with isolated policy and OTP secrets
├── benchmarks/
│   └── ng-voice/        # Python voice accuracy/latency benchmark harness
├── schemas/
│   └── proto/ofo/       # Canonical Protocol Buffers schema (ofo.proto)
├── docs/
│   ├── architecture.md              # Guiding principle, security invariants, terminology, copy rules
│   ├── capabilities.md              # Per-platform capability support matrix and command templates
│   ├── ipc.md                       # Local desktop IPC (`control.sock` & `admin.sock`) contract
│   ├── quickstart.md                # Setting up and running compiled targets on each platform
│   ├── building.md                  # Building from source, feature flags, env vars, and xtask reference
│   ├── platforms.md                 # Cross-platform runtime support matrix and open OS issues
│   ├── voice-pack.md                # Voice-pack prep, bpe.vocab export, and fail-closed BLAKE3/CI gates
│   ├── wire-protocol.md             # Wire framing, Noise handshakes, and BLAKE3 key-derivation spec
│   └── vectors/ofo-vectors.json     # Runtime-generated Noise, SAS, node_id, and KDF test vectors
├── tools/
│   ├── bundle_voice_pack.py         # Packages verified offline voice-pack archives
│   ├── check_voice_pack_release.py  # Fail-closed CI gate requiring bundled models to be "cleared"
│   ├── gen_voice_manifest.py        # Generates crates/ofo-voice/src/generated/models_manifest.rs
│   ├── export_bpe_vocab.py          # Deterministic SentencePiece bpe.model -> bpe.vocab exporter
│   ├── vector-gen/                  # Pinned vector generator (`ofo-vectors`) & negative handshake tests
│   └── vector_check.py              # Independent from-spec Python Noise-BLAKE3 & KDF verifier (no snow)
├── xtask/               # CI, vectors, FFI codegen/builds/checks, and voice manifest/release commands
└── ui/                  # Flutter client (`ofo_ozi`) for mobile, desktop, Quick Actions, and mini-HUD
```

---

## Documentation

| Document | Audience / Scope |
| --- | --- |
| [docs/architecture.md](docs/architecture.md) | Guiding principle, terminology, *Measured Authority* copy/visual rules, security invariants |
| [docs/capabilities.md](docs/capabilities.md) | Per-platform capability support matrix and command templates |
| [docs/ipc.md](docs/ipc.md) | Local desktop IPC (`control.sock` & `admin.sock`) op names, auth gates, and socket contracts |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Building, testing, and verifying the Rust workspace, `ofod`, and CLI |
| [ui/README.md](ui/README.md) | Flutter client (`ofo_ozi`) overview, voice, and security |
| [ui/docs/building.md](ui/docs/building.md) | Flutter client builds, mobile FFI, FRB/proto/`build_runner` codegen, and asset generation |
| [ui/docs/bridges.md](ui/docs/bridges.md) | Dart bridge contracts and desktop/mobile/stub mapping |
| [docs/voice-pack.md](docs/voice-pack.md) | Voice-pack directory layout, `bpe.vocab` export, BLAKE3 & release gates |
| [docs/wire-protocol.md](docs/wire-protocol.md) | Wire framing, Noise handshakes, and BLAKE3 key-derivation spec |
| [docs/quickstart.md](docs/quickstart.md) | Setting up and running compiled targets on each platform, pairing, and key notes |
| [docs/building.md](docs/building.md) | Building from source, Cargo feature flags, OS keyring backends, and `xtask` commands |
| [docs/platforms.md](docs/platforms.md) | Cross-platform runtime support matrix and unimplemented OS features |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | Licenses and attribution for bundled models and native libraries |
| [AGENTS.md](AGENTS.md) | Engineering, security, terminology, and copy rules for AI coding agents |

---

## Build Phases

* **Phase 4:** Windows (`Job Objects`) and macOS Targets, Linux `ofo-elevate` with non-interruptible `pkg.install`, and OS-sandboxed Plugins.
* **Phase 5:** Cross-platform OS-bonded BLE GATT transport with framing and window/ACK flow control ([third_party/ble.md](third_party/ble.md)).
* **Phase 6:** Opt-in schema-constrained local LLM fallback and draft wizard; deferred Phase 3 voice/audio items (CoreML/XNNPACK execution provider benchmarking — never NNAPI, live speaker verification enrollment, `ng-voice` benchmark) and the thin local web client ([third_party/web.md](third_party/web.md)).
