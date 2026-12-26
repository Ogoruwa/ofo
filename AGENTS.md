# AGENTS.md — Ofo Engineering & Security Rules

Every human contributor and AI coding agent working in this repository MUST uphold Ofo's guiding principle, theme, terminology, and security invariants without exception.

---

## 1. Guiding Principle & Core Values

> **Privacy and security before convenience.**

When an implementation shortcut, UX convenience, or performance trick weakens a cryptographic check, widens an attack surface, leaks metadata, persists audio or transcripts, or blurs an authority boundary, **reject the shortcut**.

Ofo exists to fulfill four goals in strict balance:

1. **Efficient speech-to-text:** Local by default, sub-1.5 s end-of-speech to Action on LAN, low battery impact, volatile RAM-only audio, tuned first for English with Nigerian accents.
2. **Accurate execution:** Deterministic grammar matching first; execute what was meant, or pause and ask.
3. **Safety:** Nothing destructive happens by accident or by an outsider.
4. **User freedom:** Owners control local aliases, macros, Scripts, Plugins, and policies on their own hardware with zero cloud dependency.

### Use Vetted Third-Party Libraries — Do Not Reinvent the Wheel

**Never hand-roll infrastructure, codecs, parsers, data structures, or low-level primitives when an established, audited Rust crate or `std` type already solves the problem.** Hand-rolled boilerplate bloats project scope, hides edge-case bugs, and wastes maintenance effort.

* **Stream framing & async codecs:** Use `tokio-util` (`LengthDelimitedCodec`, `Framed`) and `bytes`—never hand-roll length-prefix parsers, manual socket read loops, or packet-size validators that `tokio-util` and `snow` already enforce.
* **Wire & schema serialization:** Use `prost` (compiled via pure-Rust `protox` + `prost-build`)—never write custom binary message encoders/decoders when Protobuf covers it.
* **Cryptography, passwords, & OTPs:** Use `snow` (`use-blake3`), `blake3`, `argon2` (`Argon2id`), `zeroize` (for wiping audio/keys in RAM), and an established RFC 6238 / RFC 4226 OTP crate—never hand-roll cryptographic primitives, volatile zeroing loops, or TOTP/HOTP truncation math.
* **Bitsets, CLI, DB, OS APIs, & discovery:** Use `bitflags` (never manual bitmask wrapper structs), `clap` (never manual `std::env::args` parsers in `ofo` / `ofod` / `ofo-elevate`), `rusqlite` / `sqlx`, `rustix` / `windows-sys` (for safe OS sleep-counting clocks and process groups instead of raw `libc` FFI), `mdns-sd`, and `flutter_rust_bridge`.
* **Standard collections first:** Prefer `std` collections and iterators unless a profile proves a bottleneck; if a specialized data structure is genuinely needed, reach for a vetted crate rather than writing custom hybrid containers.
* **Write custom code strictly for Ofo's domain logic** (policy rules, intent grammar pipeline, and Threat Model invariants that underlying libraries do not express).
* **Domain-based naming (no phase or `v1` leaks):** Never put build-phase numbers (`phase0`, `phase1`, `phase2`, ...) or explicit `v1` suffixes into file names, Rust symbols, CLI output, or code comments. Name files, tests, and symbols after the domain behavior they own (`transport.rs`, `pairing.rs`, `discovery.rs`). Reserve `v1` strictly for wire/cryptographic context strings (`"ofo:v1:node_id"`, `package ofo.v1;`, TXT `v=1`).

---

## 2. Theme & Copy Guidelines (*Measured Authority*)

Named after the Igbo *Ọfọ* (the symbol of legitimate authority, truth, and spoken decree), Ofo's interface, CLI, and documentation follow **Measured Authority**—calm, human, and direct, without being either chatty or robotic:

### Tone & Copy Rules

* **Plain, natural English—neither chatty nor robotic:** Avoid emojis, marketing hype, conversational filler, or cute apologies (*"Oops!"*, *"Awesome, all done!"*), **and** avoid dumping raw internal identifiers or machine syntax at people. Keep raw capability IDs (`power.shutdown`, `audio.mute`) and wire details for `--explain`, `--trace`, and `--json`.
* **Short on routine success:** Confirm everyday actions in a few natural words.
  * *Good:* `Muted office-laptop.`
  * *Avoid (chatty):* `Awesome! I've muted your office laptop for you!`
  * *Avoid (robotic):* `audio.mute: ok (office-laptop)`
* **Clear on risk:** Before any Tier 2 confirmation or Tier 3/4 OTP prompt, say plainly **what** will happen, **on which device**, and any **consequence that matters** (paired with a subtle tier label/badge in UI or CLI).
  * *Good:* `Shut down workstation-01? Ofo won't be able to turn it back on.`
  * *Good:* `Permanently delete report-q4.pdf on office-laptop? Enter your Standard authenticator code.`
  * *Avoid (vague):* `Are you sure you want to shut down?`
  * *Avoid (robotic):* `Confirm [Tier 2]: power.shutdown on workstation-01 (no arguments). Target cannot be woken by Ofo.`
* **Clear failure categories (keep these three distinct for the user):**
  1. **Refusal** (policy, permission, speaker mismatch, invalid/locked-out OTP, expired token): say plainly what was refused and why (`office-laptop refused: permanent delete is not allowed for this controller.`).
  2. **Halt** (user `cancel` or Tier 9 `control.kill`): say what stopped and note if non-interruptible work is still finishing (`Remote control stopped on workstation-01. A package install is finishing in the background.`).
  3. **Connection / Network failure:** tell the user what failed on the network—missing OS local-network permission, device reachable but Ofo isn't running (`ECONNREFUSED`), firewall/Wi-Fi isolation blocking traffic, or connection timeout (mentioning re-pairing as a possible fix when `Noise_IK` counter desync is plausible).
* **Ask rather than guess:** Missing required details, ambiguous device/command matches, or low speech confidence at Tier 2+ should pause and ask a brief, natural clarifying question inside the originating `InteractionSession`—or fail closed.

### Visual & Accessibility Rules (`ui/`)

* **Palette semantics:**
  * **Deep charcoal:** Base surfaces.
  * **Warm ochre:** Active authority, listening/dispatch state, and Tier 2–4 confirmation prompts.
  * **Muted stone:** Idle, disabled, or offline Peers.
  * **Stark crimson:** **Reserved strictly** for Tier 9 Kill, controller revocations, and audit-chain integrity alerts. Never use crimson for ordinary validation errors or offline indicators.
* **Non-color redundancy:** Every state and alert MUST pair color with a distinct icon/shape and an explicit text label. Support high-contrast and reduced-motion preferences everywhere.

---

## 3. Canonical Terminology (Enforced Everywhere)

Use these exact terms across Rust types, Protobuf messages, SQLite schemas, FFI bindings, CLI subcommands, UI widgets, and comments:

| Term | Exact Meaning | Common Misuse to Avoid |
| --- | --- | --- |
| **Device** | Physical hardware (phone, laptop, desktop, server). | Do not confuse with `Node`; a multi-user Device may host multiple Nodes. |
| **Node** | One OS user's cryptographic identity (`node_id` + static X25519 key) and `libofo_node` instance. | Never call a `Node` an "account" or "instance". |
| **Controller** | Role a Node takes when interpreting input, managing profiles/`InteractionSession`s, and sending Commands. | Do not call it "client" in protocol or policy code. |
| **Target** | Role a Node takes when receiving Commands, enforcing policy, verifying OTPs, and running Actions. | Do not call it "server", "agent", or "worker". |
| **Peer** | Any paired remote Node. | Do not use for unpaired discovered endpoints. |
| **Capability** | Declared operation a Target can perform (ID, schema, tier, timeout, interruptibility). | Do not call it "tool", "skill", or "endpoint". |
| **Command** | Request from a Controller asking one Target to run one Capability with validated arguments. | Do not use `Command` to mean the execution on the Target (`Action`). |
| **Action** | Execution of a Capability on a Target in response to a Command, tracked in progress and `audit.db`. | Do not use `Action` for UI shortcuts (`Quick Action`). |
| **Plan** | Ordered, sequential list of steps aimed at a **single** Target. | Never multi-Target. |
| **Batch** | A **single** Command fanned out to a group of Targets sharing a `batch_id`. | Never multi-step. |
| **Quick Action** | Pinned one-tap UI tile bound to a `Command`, `Plan`, or `Batch` routed through full policy and audit. | Never bypasses policy, confirmation, OTP, or audit logging. |
| **InteractionSession** | Short-lived Controller-side clarification context scoped per UI surface. | Never share across concurrent UI surfaces (e.g., CLI vs. HUD). |
| **Adapter** | Built-in OS-specific implementation of standard `ofo-catalog` Capabilities inside `ofo-target`. | Distinct from owner `Script`s and third-party `Plugin`s. |
| **Elevated Runner** | Root-owned `ofo-elevate` binary executing allowlisted Tier 4 Actions on Linux. | Never conflate with user-session `ofod`. |
| **Script** / **Plugin** | Owner-registered executable (`Script`) vs. out-of-process third-party provider (`Plugin`). | Neither may shadow safety commands or bypass Target policy. |

---

## 4. Non-Negotiable Architectural & Security Invariants

### 4.1 Authority & Subsystem Isolation

1. **Target authority:** A Controller only requests; the Target enforces policy, capability allowlists, OTP verification, concurrency locks, and audit logging. Documented Controller-side guardrails (Tier 2 confirmation/speaker-match and fresh local Controller unlock for Tiers 3, 4, and 9) supplement—never replace—Target authorization.
2. **Self-commands take the full path:** When a `dual` Node targets itself, the request MUST pass through the Target Policy Engine, confirmation/OTP checks, concurrency locks, and `audit.db`—no in-memory shortcut.
3. **Zero shared mutable state:** Controller and Target run independent async tasks and separate SQLite databases (`controller.db`, `target.db`, `audit.db`).
4. **Strict role gating:**
   * A `controller`-only Node MUST NOT bind a TCP listening port or emit mDNS/BLE advertisements.
   * A `target`-only Node MUST NOT link/load microphone capture, `ofo-voice`, profile management, or the intent pipeline.
5. **Split local IPC (`ofod`):** Keep `Control API` and `Target Admin API` on separate `0600` Unix sockets (or user-restricted Windows named pipes). Sensitive Target Admin mutations (pairing, policy grants, visibility, OTP enrollment, revocations, clearing Tier 9 Kill) MUST require fresh local user authentication.
6. **Same-UID threat boundary:** User-session `ofod` does not claim isolation against same-UID malware for Tiers 0–3. Tier 4 isolation on Linux relies strictly on root-owned `ofo-elevate` (`/var/lib/ofo-elevate/`, `0700` dir, `0600` `root:root` files). `ofod` MUST NEVER read, generate, or handle Tier 4 OTP secrets.

### 4.2 Cryptography, Wire Protocol, and Pairing

1. **Never hand-write or LLM-generate cryptographic vectors:** All test vectors in `docs/vectors/ofo-vectors.json` MUST be produced by `cargo xtask regen` (`tools/vector-gen` using pinned `snow =0.10.3` with `use-blake3` and `blake3 =1.8.9`) and verified against `tools/third_party_noise_check.py` during `cargo test`.
2. **BLAKE3 domain separation vs. Argon2id:**
   * Use `blake3::derive_key` with exact domain-separation context strings (`"ofo:v1:node_id"`, `"ofo:v1:sas-commit"`, `"ofo:v1:sas"`, `"ofo:v1:manifest"`, `"ofo:v1:audit"`).
   * **Never** hash passwords or PINs with BLAKE3; local profile passwords MUST use **Argon2id**.
   * Static X25519 private keys and OTP secrets MUST be wrapped at rest via OS-native envelope encryption.
3. **Authenticated `source_node` derivation:** Never include or trust `source_node` on the network wire. Targets MUST derive `source_node` exclusively from `blake3::derive_key("ofo:v1:node_id", remote_static_pubkey)` of the authenticated Noise transport session.
4. **`Noise_IK` Message 1 anti-replay & zero 0-RTT:**
   * `Noise_IK` Msg 1 payload is **strictly** the 8-byte big-endian `u64` monotonic counter `max(now_ms, last_sent + 1)`. No application frames in Msg 1.
   * Controllers MUST flush the incremented counter to `controller.db` *before* writing Msg 1 to the socket.
   * Targets MUST reject `counter <= last_seen`, persist `last_seen` *before* sending Msg 2, and silently drop failed/replayed handshakes with zero error payload.
   * Controllers MUST NEVER evict or overwrite a cached Peer `IP:port` on connection failure—update endpoints only after `Noise_IK` authenticates the Peer's static key.
5. **Pairing invariants:**
   * Single-flight, single-shot, 90 s Pairing Mode locked to **one** pattern (`short_code` `Noise_XX` or `qr` `Noise_XXpsk3`—never both simultaneously). Reject any second concurrent connection immediately; close Pairing Mode on any mismatch, rejection, or timeout.
   * `short_code` MUST complete the encrypted commit-then-reveal SAS exchange before displaying the 6-digit zero-padded code.
   * `qr` (`Noise_XXpsk3`) MUST verify the scanned `static_pubkey` and 256-bit PSK and MUST NEVER downgrade or fall back to `short_code`.
   * Pairing grants **zero** permissions (default deny-all, one-way policy).
6. **Wire hygiene:** Reject zero transport length, transport length `< 16`, plaintext `Frame` `> 65,519` bytes, `file_ref` length `!= 16` bytes, duplicate `Arg` names, and any `ConfirmationReply` carrying a `freshness_token`.

### 4.3 Clocks, Tokens, OTPs, and Execution Hygiene

1. **Sleep-counting clocks only:** Every security TTL—`freshness_token` (30 s TTL, proactive refresh past 20 s), `ConfirmationRequest` challenge (60 s TTL, max 3 pending per Controller), and `file_ref` (5 min TTL)—MUST be measured with an OS **sleep-counting monotonic clock** (`CLOCK_BOOTTIME` on Linux/Android, `GetTickCount64` on Windows, `mach_continuous_time` on macOS/iOS). Never use wall-clock `SystemTime` or a monotonic clock that pauses across system suspend.
2. **Freshness & reconnect rules:**
   * Stale-token rejections (`ERROR_CODE_STALE_TOKEN`) MUST NEVER be automatically retried.
   * `cancel` and Tier 9 `control.kill` bypass `freshness_token` age checks inside an authenticated session.
   * Pending approval challenges bind to `(authenticated_controller_node_id, challenge_id)` in Target memory—not to a single TCP socket—allowing 1-RTT `Noise_IK` reconnect after switching to an authenticator app.
3. **Authenticator-app OTPs & lockouts:**
   * **On-screen Target approval is strictly prohibited.**
   * TOTP (RFC 6238, ±1 step) MUST atomically persist `last_accepted_time_step` and reject `step <= last_accepted_time_step`. HOTP (RFC 4226) must persist its counter atomically.
   * Enforce independent 5-failure exponential backoff lockouts (`5 min -> 15 min -> manual Target unlock`) for Tier 3 (`ofod`) and Tier 4 (`ofo-elevate`), without blocking other Controllers, local commands, or Tier 9 `control.kill`.
   * Enroll `Elevated` Tier 4 OTP secrets exclusively via `sudo ofo-elevate enroll <controller_node_id>` on a root console/TTY.
4. **`pkg.install` non-interruptibility:** Inside `ofo-elevate`, an active `pkg.install` MUST NOT be killed by `cancel`, the 10-minute timeout, or Tier 9 `control.kill`. On `control.kill`, immediately block all new remote work, let `pkg.install` finish, and respond with `Result` (`STATUS_KILL_PENDING_NON_INTERRUPTIBLE`, listing `pending_request_ids`)—not `Error`.
5. **Process-tree & `file_ref` hygiene:**
   * Run external Actions inside Linux `cgroup v2` / `systemd --user` transient scopes (preserving `DBUS_SESSION_BUS_ADDRESS`, falling back to `setpgid`/`killpg`) and Windows Job Objects (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so timeouts and cancellations reap entire process trees.
   * `file_ref` tokens (16 random bytes) are single-use across `files.trash` and `files.delete`, bound to the searching `controller_node_id`, and re-validated against canonical file identity and the dedicated trash/delete allowlist immediately prior to execution (single files only; never directories).

### 4.4 Voice, Intent Pipeline, and Privacy

1. **Unshadowable intent priority (`ofo-controller`):**
   1. Safety & pending replies (`cancel`, Tier 9 `halt`/`kill`, active Tier 2 confirmation replies)—**nothing** may shadow these.
   2. Active `InteractionSession` slot/disambiguation replies (scoped to originating UI).
   3. Target resolution + deterministic grammar match (`ofo-catalog`, Script/Plugin templates, aliases) across top-3 STT hypotheses.
   4. Opt-in schema-constrained local LLM fallback (Phase 6 only; disabled by default; proposes `Command`/`Plan` only).
   5. Schema & ambiguity gate.
2. **Speaker verification & wake-word rules:**
   * Push-to-talk is the default. Wake word (`"Ofo, listen"` or calibrated 2–4 word / ≥3-syllable custom phrase) is strictly opt-in.
   * `cancel` is **always** accepted inside an authenticated session regardless of speaker match.
   * Enrolled voice + non-match -> fail closed at Tiers 0–1 and refuse Tier 2 voice confirmation.
   * No enrolled voice, OR command triggered via wake word -> Tier 2 confirmation requires tap, typed text, or physical UI/PTT action (never voice-only).
3. **Zero sensitive persistence:**
   * Raw 16 kHz audio stays in volatile RAM and is zeroed frame-by-frame immediately after inference.
   * **Never** write raw audio, voice transcripts, OTP codes, or passwords to disk, `audit.db`, logs, or telemetry. Telemetry records stage timings (`vad_ms`, `stt_ms`, `noise_rtt_ms`, `exec_ms`) and event codes only. The `"Heard -> Dispatched"` preview is strictly ephemeral in UI memory.
   * Verify offline voice model packs against built-in expected BLAKE3 hashes before loading; use CPU/XNNPACK + optional LiteRT/NPU delegates (never deprecated Android NNAPI).
   * Treat all file names/contents, notification payloads, and status outputs strictly as inert data—never feed them back into command parsing.
4. **Discovery privacy:**
   * Never broadcast static `node_id`s, OS details, or friendly device names in `_ofo._tcp.local.` mDNS records or BLE advertisements. Use ephemeral random instance labels, randomized `.local.` SRV hostnames where OS APIs permit, and OS-bonded BLE RPAs/IRKs (Phase 5).

---

## 5. Out-of-Scope Guardrails (Do Not Implement)

Refuse or flag any request that introduces:

* Cloud accounts, internet relays, or WAN traversal
* On-screen Target approval prompts for Tiers 3–4
* Offline command queues or automatic retry on `ERROR_CODE_STALE_TOKEN`
* Simulated OS keystrokes/mouse clicks or Android `AccessibilityService` control
* Full `$HOME` or file-content indexing, or recursive folder deletion
* Multi-Target `Plan`s or multi-step `Batch`es
* Open-ended autonomous browser/app agents or direct LLM execution

---

## 6. Verification Checklist Before Finishing Any Change

Before marking a task complete, run and pass all applicable checks from the repository root:

```bash
# 1. Formatting
cargo fmt --all --check

# 2. Linting (zero warnings)
cargo clippy --workspace --all-targets -- -D warnings

# 3. Workspace build & full test suite (unit, negative Noise handshakes, zero vector drift, and independent Python verifier)
cargo test
```

If you intentionally modify `tools/vector-gen`, run `cargo xtask regen` and confirm `cargo test` passes.
