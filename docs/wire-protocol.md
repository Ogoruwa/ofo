# Ọfọ wire protocol: framing and vectors

Schema: `schemas/proto/ofo/ofo.proto`. Vectors: `docs/vectors/ofo-vectors.json`.

## Connection

1. The initiator (Controller) sends a 5-byte preamble, unframed: `"OFO"`, version `0x01`, pattern `0x01` IK, `0x02` XX, `0x03` XXpsk3.
2. The same 5 bytes are the Noise prologue.
3. A Target accepts XX or XXpsk3 only inside a Pairing Mode window locked to that pattern. Anything else is closed silently.
4. Every Noise message after the preamble (handshake and transport) is sent as a 2-byte big-endian length, then the message. The length counts the whole Noise message including any tag, so it can be up to 65,535. Reject zero, and reject a transport length below 16, before reading further.

## Noise

- `Noise_{IK,XX,XXpsk3}_25519_ChaChaPoly_BLAKE3`.
- IK message 1 payload: exactly 8 bytes, the big-endian u64 counter. Every other handshake payload is empty.
- XXpsk3 PSK: the 32-byte one-time secret from the QR code.
- Each transport message holds exactly one serialized `Frame`. The serialized `Frame` (before encryption) is at most 65,519 bytes; there is no fragmentation, so capability lists and search results must fit.

## Messages

- `file_ref`: exactly 16 random bytes. Any other length is rejected.
- `control.kill` while a non-interruptible request is still running is answered with a `Result` (not an `Error`), status `STATUS_KILL_PENDING_NON_INTERRUPTIBLE`, listing the running requests in `pending_request_ids`. New work is already blocked.
- `ERROR_CODE_NEEDS_UNLOCK` (`11`): returned when a local IPC Admin mutation requires fresh local authentication.

## Derivations (BLAKE3 `derive_key`, inputs concatenated raw)

| Context | Input | Output |
|---|---|---|
| `ofo:v1:node_id` | static public key (32) | 32 bytes; shown as lowercase unpadded Base32 |
| `ofo:v1:sas-commit` | s_C, s_T, r_C (32 each) | 32 bytes |
| `ofo:v1:sas` | h, s_C, s_T, r_C, r_T (32 each) | code = first 8 bytes as big-endian u64, mod 1,000,000, zero-padded to 6 |
| `ofo:v1:manifest` | serialized `CapabilityList` bytes exactly as sent | 32 bytes |

## Tests each implementation must also pass (not byte vectors)

`cargo test` (`ofo-vectors` and `ofo-proto`) covers the handshake and wire checks against `snow`. The remaining runtime invariants are covered by `libofo_node` and `ofo-target` integration tests.

- A changed preamble, wrong PSK or altered handshake message fails the handshake.
- A commit that does not match the revealed nonce aborts pairing.
- IK message 1 with a counter at or below the last accepted one is dropped. The counter is stored before message 2 is sent.
- Duplicate argument names are rejected.
- Zero, too-short and oversized lengths are rejected, and a full 65,535-byte transport message is accepted.

## Not covered yet

- Canonical bytes for audit entries (the audit vector only checks the BLAKE3 context).
- Local IPC wrapper, BLE framing, OTP.

## Reproduce

    cargo xtask vectors  # regenerate docs/vectors/ofo-vectors.json
    cargo test           # workspace tests, negative handshakes, drift check, independent Python check

## BLE Discovery Service UUID

Optional BLE discovery beacons are **discovery-only hints** (Noise over TCP remains the authenticated transport). All platforms share one deterministic 128-bit service UUID formatted as UUID v4:

- **Seed (UTF-8):** `ọfọ._ofo._tcp.local.` (both `ọ` lowercase, U+1ECD, combined with `OFO_MDNS_SERVICE_TYPE`)
- **Algorithm:** `SHA-256(seed)[:16]`, setting the version nibble to `4` (`bytes[6] = (bytes[6] & 0x0F) | 0x40`) and the RFC 4122/9562 variant bits to `10xx` (`bytes[8] = (bytes[8] & 0x3F) | 0x80`).
- **UUID:** `4ea31a4e-70b1-4371-8eb0-2b2e7de9d456`

To reproduce:

```bash
python3 -c '
import hashlib, uuid
b = bytearray(hashlib.sha256("ọfọ._ofo._tcp.local.".encode("utf-8")).digest()[:16])
b[6] = (b[6] & 0x0F) | 0x40
b[8] = (b[8] & 0x3F) | 0x80
print(uuid.UUID(bytes=bytes(b)))
'
```
