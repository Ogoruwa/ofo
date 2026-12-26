# Ofo

**Ofo** lets a person control a network of their own devices by text or voice, from any of them, without a cloud account or internet dependency.

* **Guiding principle:** Privacy and security before convenience.
* **Theme (*Measured Authority*):** Named after the Igbo *Ọfọ* (legitimate authority and spoken decree), Ofo's interface, CLI, and documentation are calm, plain, and direct—brief on routine success, clear in plain English about risk and consequences, honest about the difference between refusal, halt, and network failure, and never guessing silently.

---

## Core Goals

1. **Efficient speech-to-text:** Local by default, low latency (<1.5 s end-of-speech to Action on LAN), low battery use, and volatile RAM-only 16 kHz audio zeroed immediately after inference. Tuned and benchmarked first for English with Nigerian accents in noisy environments.
2. **Accurate execution:** Deterministic grammar-constrained recognition paired with a fixed, unshadowable intent pipeline. Ofo does what was meant, or asks.
3. **Safety:** Nothing destructive happens by accident or by an outsider. Pairing defaults to deny-all; destructive and privileged capabilities require authenticator-app OTPs and fresh local unlock; `cancel` and Tier 9 `control.kill` remain reachable at all times.
4. **User freedom:** Owners define local aliases, macros, Scripts, Plugins, and per-Controller policies without surrendering keys, accounts, or transcripts.

### Out of Scope (Initial Release)

Ofo intentionally excludes:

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

Ofo is built library-first around `libofo_node`, embedded behind Unix domain sockets / named pipes in `ofod` on desktop (Linux, macOS, Windows) and in-process via FFI (`flutter_rust_bridge`) on mobile (Android, iOS).

1. **The Target is the sole authority** *(with documented Controller-enforced guardrails: Tier 2 confirmation/speaker-match and fresh local Controller unlock for Tiers 3, 4, and 9)*. A Controller can only request; the Target decides what runs.
2. **Transport, UI, and OS independence.** Core protocol and policy logic never depend on a specific UI, transport, or operating system.
3. **No language model executes directly.** Default input runs strictly in deterministic grammar mode. Any opt-in local LLM fallback (Phase 6) may only propose a schema-validated `Command` or `Plan`.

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
│   ├── ofo-target/      # Policy engine, Tier 3 OTP verifier, concurrency locks, process-tree executor
│   ├── ofo-voice/       # Off-UI-thread RAM-only audio pipeline (denoiser, VAD, KWS, grammar STT, speaker ID)
│   ├── libofo_node/     # Embeddable Node runtime wiring enabled roles, storage, transports, and APIs
│   ├── ofod/            # Desktop daemon exposing libofo_node over Control API and Target Admin API IPC
│   ├── ofo-cli/         # `ofo` CLI (run, shell, pair, policy, visibility, kill, log, doctor)
│   └── ofo-elevate/     # Optional Linux root-owned Tier 4 runner with isolated policy and OTP secrets
├── schemas/
│   └── proto/ofo/       # Canonical Protocol Buffers schema (ofo.proto)
├── docs/
│   ├── wire-protocol.md             # Wire framing, Noise handshakes, and BLAKE3 key-derivation spec
│   └── vectors/ofo-vectors.json     # Runtime-generated Noise, SAS, node_id, and KDF test vectors
├── tools/
│   ├── vector-gen/                  # Pinned vector generator (`ofo-vectors`) & negative handshake tests
│   └── third_party_noise_check.py   # Independent from-spec Python Noise-BLAKE3 & KDF verifier (no snow)
├── xtask/               # Protocol vector regeneration, drift checks, and cross-implementation verification
└── ui/                  # Flutter client (`ofo_ozi`) for mobile, desktop, Quick Actions, and mini-HUD
```

---

## Development & Verification

### Prerequisites

* **Rust:** Pinned in `rust-toolchain.toml` (`rustfmt`, `clippy`).
* **Python 3 (for independent cryptographic vector verification):** `blake3` and `cryptography` packages (automatically picked up from `.venv/bin/python` if present, or `$PYTHON` / `python3`).

### Commands

Run all workspace unit, integration, vector-drift, negative-handshake, and independent Python Noise-BLAKE3 tests:

```bash
cargo test
```

Regenerate `docs/vectors/ofo-vectors.json` from `tools/vector-gen` (never edit test vectors by hand):

```bash
cargo xtask regen
```

Format and lint the workspace:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

---

## Build Phases

* **Phase 2:** Single-flight mode-locked pairing (`Noise_XX` SAS commit-then-reveal & `Noise_XXpsk3` QR), `Noise_IK` monotonic counter, sleep-counting freshness tokens, warm mDNS, Happy-Eyeballs reconnection, Android FGS, `> 60 s` suspend/resume expiry verification.
* **Phase 3:** `ofo-voice` native pipeline + Flutter UI, Quick Actions, and desktop mini-HUD.
* **Phase 4:** Windows (`Job Objects`) and macOS Targets + Linux `ofo-elevate` with non-interruptible `pkg.install`.
* **Phase 5:** Cross-platform OS-bonded BLE GATT transport with framing and window/ACK flow control.
* **Phase 6:** Opt-in schema-constrained local LLM fallback, draft wizard, and OS-sandboxed Plugins.
