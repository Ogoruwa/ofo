# Ọfọ Roadmap (Post-PoC)

Features in this document are intentionally deferred past the PoC build phases so they can be designed, threat-modeled, and thoroughly tested on their own rather than rushed as PoC milestones.

For active architectural invariants and canonical terminology, see [architecture.md](architecture.md). For current platform support and open runtime issues, see [platforms.md](platforms.md).

---

## Linux `ofo-elevate` (Tier 4 Elevated Runner)

Root-owned companion binary isolating Tier 4 privileged Actions from the user-session `ofod` process.

**Scope & security invariants:**
- Root-owned `ofo-elevate` binary storing state strictly under `/var/lib/ofo-elevate/` (`0700` dir, `0600` `root:root` files). User-session `ofod` must never read, generate, or handle Tier 4 OTP secrets.
- Enrollment exclusively via `sudo ofo-elevate enroll <controller_node_id>` on a root console/TTY (no on-screen Target approval prompts).
- Independent Tier 4 RFC 6238 / RFC 4226 OTP verification with atomic `last_accepted_time_step` / counter persistence and 5-failure exponential backoff lockout (`5 min → 15 min → manual Target unlock`).
- Allowlisted Tier 4 Actions executed in isolated process trees (`cgroup v2` / `systemd --user` scope, falling back to `setpgid`/`killpg`).
- **Non-interruptible `pkg.install`:** ignores `cancel`, the 10-minute timeout, and Tier 9 `control.kill`. On `control.kill`, immediately block new remote work, allow `pkg.install` to finish, and respond with `Result` (`STATUS_KILL_PENDING_NON_INTERRUPTIBLE`, listing `pending_request_ids`).
- Dedicated build, packaging, and integration-test documentation before shipping.

---

## Owner Scripts

Owner-registered local executables that expose custom personal Capabilities on a Target without forking Ọfọ (for example, running a backup script, restarting a local dev service, or querying a local sensor).

**Implemented separately from OS-Sandboxed Plugins.**

**Scope & security invariants:**
- Explicit owner registration declaring Capability ID, argument schema, risk tier, timeout, interruptibility, and utterance templates.
- Never shadows safety commands (`cancel`, Tier 9 `halt`/`kill`, or active Tier 2 confirmation replies).
- Always routed through the Target Policy Engine (Grants, confirmation, OTP, concurrency locks, and `audit.db`).
- Runs inside the platform process-tree executor (`cgroup v2` / `systemd --user` scope or `setpgid`/`killpg` on Unix; Job Objects on Windows) with full timeout and cancellation reaping.
- Utterance templates integrate into the deterministic grammar matcher in `ofo-controller` alongside `ofo-catalog` and aliases.
- Script stdout/stderr outputs are treated strictly as inert data and never fed back into command parsing.

---

## OS-Sandboxed Plugins

Out-of-process third-party Capability providers (for example, OBS, Home Assistant, a specific media player, or custom hardware integrations) running isolated from `ofod`.

**Implemented separately from Owner Scripts.**

**Scope & security invariants:**
- Strict out-of-process protocol boundary — third-party code never runs in-process inside `ofod` and never gains access to static keys, OTP secrets, IPC sockets, or `audit.db`.
- OS-level sandboxing per Target platform (restricted filesystem access, explicit network/IPC policy, least privilege, resource limits, and timeout/cancel process-tree reaping).
- Explicit manifest declaring Capability IDs, schemas, risk tiers, timeouts, interruptibility, and utterance templates.
- Never shadows safety commands or bypasses Target policy, confirmation, OTP, or `audit.db`.
- Plugin outputs are treated strictly as inert data and never fed back into command parsing.
- Requires dedicated threat-model review and sandbox-escape testing per supported OS before release.

---

## BLE Connection (GATT Transport)

Cross-platform OS-bonded BLE GATT transport with framing and window/ACK flow control ([../third_party/ble.md](../third_party/ble.md)).

**Scope & security invariants:**
- Uses OS-bonded BLE RPAs/IRKs only — never broadcasts static `node_id`s, OS details, or friendly device names.
- Runs the same Noise-BLAKE3 + Protobuf wire protocol invariants as TCP LAN sessions (no plaintext shortcuts or downgrade).
- Local-only proximity transport with zero cloud relay or WAN traversal.

---

## Mesh Networking Support

Local-only multi-hop peer connectivity across paired Ọfọ Nodes without introducing internet relays or cloud coordination.

**Scope & security invariants:**
- Strictly local/LAN/proximity only — no cloud accounts, internet relays, or WAN traversal.
- Preserves end-to-end Noise-BLAKE3 session authentication and Target authority at every hop; intermediate Nodes must never weaken Grants, OTP checks, or `audit.db` attribution.
- Requires dedicated threat-model review for routing, replay prevention, and Tier 9 `control.kill` propagation before implementation.

---

## Opt-In Local LLM Fallback & Draft Wizard

Optional, disabled-by-default schema-constrained local LLM fallback for proposing `Command`/`Plan` drafts when deterministic grammar matching does not resolve an utterance.

**Scope & security invariants:**
- Disabled by default and strictly local (zero cloud APIs).
- May only propose structured `Command`/`Plan` candidates — never executes directly, never shadows safety commands, and always routes through the Target Policy Engine, confirmation, OTP, and `audit.db`.
- No raw audio, transcripts, OTPs, or passwords persisted to disk, logs, or telemetry.

---

## Web Support (Thin Local Web Client)

Optional thin local web client served from a local Ọfọ Node ([../third_party/web.md](../third_party/web.md)).

**Scope & security invariants:**
- Strictly local-only access (no cloud hosting, relays, or WAN exposure).
- Enforces the same authentication, fresh-unlock, OTP, and Target authority rules as native Controllers.
- Never persists transcripts, OTPs, passwords, or private keys in browser storage.
