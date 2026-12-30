# **Ọfọ** Local IPC Protocol

Desktop **Ọfọ** splits local IPC between two owner-only (`0600`) Unix domain sockets served by `ofod`, inside an owner-only (`0700`) directory protected by an exclusive `flock` (`<socket>.lock`). All frames are length-prefixed `ofo.Frame` protobuf messages defined in `schemas/proto/ofo/ofo.proto`.

> [!NOTE]
> Mobile clients (`ofo-ffi`) run `EmbeddedNode` in-process and do not use these sockets.

## Socket Path Resolution

Resolved identically by `ofod`, `ofo-cli`, and `UnixSocketOfoBridge`:

1. Explicit overrides: `OFO_CONTROL_SOCKET` / `OFO_ADMIN_SOCKET`.
2. Linux: `$XDG_RUNTIME_DIR/ofo/{control,admin}.sock`, falling back to `$HOME/.local/share/ofo/`.
3. macOS: `$HOME/Library/Application Support/ofo/{control,admin}.sock`.
4. Path length is checked before binding (`107` bytes on Linux, `103` bytes on macOS).
5. Windows Unix-socket IPC is not yet supported.

## `control.sock` — Everyday Controller Session Traffic

`control.sock` handles non-privileged Controller actions and ephemeral voice streaming. It never accepts `admin.*` mutations.

| Command | Purpose | Notes |
|---|---|---|
| `command.text` | Submit natural-language text (`surface_id`, `text`) through `ofo_controller::IntentPipeline` | Requires `controller` feature & Controller/Dual runtime mode; returns `ErrorCode::Denied` on Target-only nodes, `ErrorCode::UnknownCapability` if built without `controller` |
| `voice.start` | Begin microphone capture (`surface_id`) | Controller/Dual nodes with `voice` feature |
| `voice.stop` | End capture and trigger async STT + pipeline evaluation | Audio stays in volatile RAM and is wiped after inference |
| `voice.cancel` | Cancel active microphone capture immediately | Always allowed inside an authenticated session |
| `voice.subscribe` | Subscribe the owning socket to public/preview voice events (`voice.mic_active`, `voice.standby`, `voice.wake_detected`, etc.) | One persistent subscription connection per client |
| `voice.unsubscribe` | Drop preview event subscription for the owning socket (`surface_id`) | Keeps public events and control commands active |
| `voice.confirm` | Reply to a pending Tier 2 confirmation via voice (`challenge_id`, `approved`, `wake_word_triggered`, `push_to_talk`) | Rejections (`approved: false`) always allowed; approvals require `push_to_talk` (no wake-word/hands-free approval) |
| `voice.pause` / `voice.resume` | Warm standby toggle (keeps models loaded, ignores new triggers) | Never cancels an active capture |
| `voice.set_wake_word` | Toggle opt-in wake-word (KWS) listener (`enabled`, `wake_phrase`) | Requires `voice-sherpa` and verified local models |
| Canonical `pb::Command`, `pb::Plan`, `pb::Cancel`, `pb::ConfirmationReply` | Direct validated execution or replies | `TargetEngine` validates canonical `ofo-catalog` capability IDs, grants, tiers, OTP, and Kill latch; unknown IDs return `ErrorCode::UnknownCapability` |

## `admin.sock` — Privileged Local Administration

`admin.sock` verifies same-UID peer credentials on every connection. Mutating commands require fresh local authentication (`PolkitLocalAuth` via `pkcheck` by default, or `SameUidLocalAuth` with `--dev-same-uid-auth`), with a short `auth_window` unlocked via `admin.auth.unlock`.

### Node, Auth & Kill

| Command | Auth | Purpose |
|---|---|---|
| `admin.status` | Same UID | Node identity, mode, ports, `active_target_node_id`, kill latch, visibility, audit health, `local_unlocked` |
| `admin.visibility.get` | Same UID | Read discovery visibility |
| `admin.visibility.set` | Fresh auth (`SetVisibility`) | Set discovery visibility (`discoverable` / `hidden`) |
| `admin.kill.local` | Unrestricted to latch (`killed: true`) unless `require_auth_for_local_halt != 0`; fresh auth to clear | Engage or clear local Tier 9 Halt latch |
| `admin.kill.remote` | Fresh auth (`SetKill`) | Send Tier 9 `control.kill` to a paired Target (appends to `audit.db`) |
| `admin.auth.status` | Same UID | Read `auth_window` lock status and remaining time |
| `admin.auth.unlock` | Fresh auth (`SetPolicy`) | Unlock the temporary admin `auth_window` (60 s) |
| `admin.auth.lock` | Same UID | Lock the admin `auth_window` immediately |
| `admin.voice.configure` | Fresh auth (`SetSettings`) | Verify (BLAKE3) and hot-load a local voice model pack |

### Pairing, Peers & Discovery

| Command | Auth | Purpose |
|---|---|---|
| `admin.pair.start` | Fresh auth (`StartPairing`) | Open Target pairing window (`qr` or `short_code`) |
| `admin.pair.status` | Same UID | Poll pairing window state (`active`, `pending_sas`, `last_peer_display_id`, `last_error`) |
| `admin.pair.confirm` | Fresh auth (`StartPairing`) | Accept or reject pending SAS comparison |
| `admin.pair.cancel` | Same UID | Close active pairing window immediately |
| `admin.pair.list` | Same UID | List paired peers/controllers |
| `admin.pair.revoke` | Fresh auth (`RevokePeer`) | Revoke a paired peer and clear its trust |
| `admin.discovery.list` | Same UID | List LAN endpoints discovered by mDNS/BLE |
| `admin.target.set` | Same UID | Set or clear the Controller's active target peer |

### Profiles, Grants, Capabilities & OTP

| Command | Auth | Purpose |
|---|---|---|
| `admin.profiles.list` | Same UID | List Controller profiles |
| `admin.profiles.upsert` | Same UID (step-up for Owner) | Create or update a profile |
| `admin.profiles.select` | Same UID (step-up for Owner) | Switch active profile |
| `admin.profiles.delete` | Same UID (step-up if Owner involved) | Delete a profile |
| `admin.grant.list` | Same UID | List local Target grants |
| `admin.grant.query` | Same UID | Query grants from a paired Target over `Noise_IK` (uses `WarmDiscoveryCache` + Happy Eyeballs) |
| `admin.grant.set` | Fresh auth (`SetPolicy`) | Set/update/remove a Controller grant (`controller`, `capability`, `policy`, optional `label`); returns `controller_node_id_hex` |
| `admin.capabilities.list` | Same UID | List capabilities exposed by local Target or a paired peer |
| `admin.otp.enroll` | Fresh auth (`EnrollOtp`) | Enroll a Tier 3 Standard TOTP secret for a paired Controller |

### Audit & Settings

| Command | Auth | Purpose |
|---|---|---|
| `admin.audit.list` | Same UID | Paginated audit log (`limit`, optional `cursor` = `before_seq`); includes `actor_node_id`, `payload_digest`, `prev_hash`, `entry_hash`, `recorded_at_boottime_ms`, `recorded_at_unix_ms`, `actor_mode` |
| `admin.audit.verify` | Same UID | Verify BLAKE3 audit chain integrity and anchor state |
| `admin.audit.export` | Same UID | Export audit entries as JSON |
| `admin.audit.rotate` | Fresh auth (`SetSettings`) | Archive a failed audit ledger and start a clean chain |
| `admin.settings.get` | Same UID | Read validated node settings |
| `admin.settings.set` | Fresh auth (`SetSettings`) | Update validated node settings |

## Security Rules

- Unknown `admin.*` operations return `ErrorCode::UnknownCapability`.
- When `audit.db` is degraded (`Unavailable` or `Failed`), non-`control.kill` commands and `admin.grant.set` (except turning permissions off) fail closed.
- Raw audio, voice transcripts, OTP codes, and passwords are never written to `audit.db`, logs, or disk.
- See [wire-protocol.md](wire-protocol.md) for LAN Noise transport framing and [architecture.md](architecture.md) for security invariants.
