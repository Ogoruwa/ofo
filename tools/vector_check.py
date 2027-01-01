#!/usr/bin/env python3
"""Third-party / independent Noise-BLAKE3 check for Ofo vectors.
Verifies IK, XX, and XXpsk3 (including standard Noise PSK mixing), IK msg1 counter,
SAS commit/reveal, node_id Base32, and manifest/audit BLAKE3 key derivations.
"""
import argparse, base64, json, struct
from blake3 import blake3
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

def h(data: bytes) -> bytes:
    return blake3(data).digest()

def hmac_blake3(key: bytes, data: bytes) -> bytes:
    block = key.ljust(64, b"\x00")
    inner = h(bytes(b ^ 0x36 for b in block) + data)
    return h(bytes(b ^ 0x5C for b in block) + inner)

def hkdf(ck: bytes, ikm: bytes, count: int):
    temp = hmac_blake3(ck, ikm)
    out = []
    prev = b""
    for i in range(1, count + 1):
        prev = hmac_blake3(temp, prev + bytes([i]))
        out.append(prev)
    return out

def pubkey(priv: bytes) -> bytes:
    return X25519PrivateKey.from_private_bytes(priv).public_key().public_bytes(Encoding.Raw, PublicFormat.Raw)

def dh(priv: bytes, peer_pub: bytes) -> bytes:
    return X25519PrivateKey.from_private_bytes(priv).exchange(X25519PublicKey.from_public_bytes(peer_pub))

def aead_nonce(n: int) -> bytes:
    return b"\x00\x00\x00\x00" + struct.pack("<Q", n)

PATTERNS = {
    "IK": [["e", "es", "s", "ss"], ["e", "ee", "se"]],
    "XX": [["e"], ["e", "ee", "s", "es"], ["s", "se"]],
    "XXpsk3": [["e"], ["e", "ee", "s", "es"], ["s", "se", "psk"]],
}

def verify_pattern(name: str, v: dict) -> None:
    proto = v["protocol_name"].encode("ascii")
    hash_state = proto.ljust(32, b"\x00") if len(proto) <= 32 else h(proto)
    ck = hash_state
    k = None
    n = 0

    def mix_hash(data: bytes) -> None:
        nonlocal hash_state
        hash_state = h(hash_state + data)

    def mix_key(ikm: bytes) -> None:
        nonlocal ck, k, n
        ck, k = hkdf(ck, ikm, 2)
        n = 0

    def encrypt_and_hash(pt: bytes) -> bytes:
        nonlocal n
        if k is None:
            ct = pt
        else:
            ct = ChaCha20Poly1305(k).encrypt(aead_nonce(n), pt, hash_state)
            n += 1
        mix_hash(ct)
        return ct

    s_priv = [bytes.fromhex(v["initiator_static_private"]), bytes.fromhex(v["responder_static_private"])]
    e_priv = [bytes.fromhex(v["initiator_ephemeral_private"]), bytes.fromhex(v["responder_ephemeral_private"])]
    preamble = bytes.fromhex(v["preamble_and_prologue"])
    assert len(preamble) == 5 and preamble[:3] == b"OFO" and preamble[3] == 1
    mix_hash(preamble)
    if name == "IK":
        mix_hash(pubkey(s_priv[1]))

    psk = bytes.fromhex(v["psk"]) if v["psk"] is not None else None

    for idx, (tokens, msg) in enumerate(zip(PATTERNS[name], v["handshake_messages"])):
        side = idx % 2
        out = bytearray()
        for tok in tokens:
            if tok == "e":
                ep = pubkey(e_priv[side])
                out.extend(ep)
                mix_hash(ep)
                if psk is not None:
                    mix_key(ep)
            elif tok == "s":
                out.extend(encrypt_and_hash(pubkey(s_priv[side])))
            elif tok == "psk":
                assert psk is not None
                ck, temp_h, k = hkdf(ck, psk, 3)
                mix_hash(temp_h)
                n = 0
            else:
                ini = e_priv[0] if tok[0] == "e" else s_priv[0]
                res = e_priv[1] if tok[1] == "e" else s_priv[1]
                mix_key(dh(ini, pubkey(res)))
        payload = bytes.fromhex(msg["payload"])
        out.extend(encrypt_and_hash(payload))
        assert out.hex() == msg["message"], f"{name} handshake msg {idx+1} mismatch"

    assert hash_state.hex() == v["handshake_hash"], f"{name} handshake_hash mismatch"

    tx_i, tx_r = hkdf(ck, b"", 2)
    counters = [0, 0]
    for idx, tmsg in enumerate(v["transport_messages"]):
        side = idx % 2
        key = tx_i if side == 0 else tx_r
        pt = bytes.fromhex(tmsg["payload"])
        ct = ChaCha20Poly1305(key).encrypt(aead_nonce(counters[side]), pt, b"")
        counters[side] += 1
        assert ct.hex() == tmsg["message"], f"{name} transport msg {idx} mismatch"

def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("vectors_json")
    args = ap.parse_args()
    data = json.load(open(args.vectors_json, "r", encoding="utf-8"))
    for name, vec in data["noise"].items():
        verify_pattern(name, vec)
        print(f"PASS noise:{name}")
    ik_msg1 = bytes.fromhex(data["noise"]["IK"]["handshake_messages"][0]["payload"])
    assert ik_msg1 == struct.pack(">Q", data["ik_msg1_counter"])
    print("PASS ik_msg1_counter")

    for sas in data["sas"]:
        hh = bytes.fromhex(sas["handshake_hash"])
        sc, st, rc, rt = (bytes.fromhex(sas[k]) for k in ("s_c", "s_t", "r_c", "r_t"))
        commit = blake3(sc + st + rc, derive_key_context="ofo:v1:sas-commit").digest()
        assert commit.hex() == sas["commit"]
        raw = blake3(hh + sc + st + rc + rt, derive_key_context="ofo:v1:sas").digest()
        assert raw.hex() == sas["sas_raw"]
        code = f"{int.from_bytes(raw[:8], 'big') % 1_000_000:06d}"
        assert code == sas["code"]
    print("PASS sas")

    for nid in data["node_id"]:
        digest = blake3(bytes.fromhex(nid["static_public"]), derive_key_context="ofo:v1:node_id").digest()
        assert digest.hex() == nid["node_id"]
        b32 = base64.b32encode(digest).decode("ascii").rstrip("=").lower()
        assert b32 == nid["display"]
    print("PASS node_id")

    for dk in data["derive_key"]:
        out = blake3(bytes.fromhex(dk["input"]), derive_key_context=dk["context"]).digest()
        assert out.hex() == dk["output"]
    print("PASS derive_key")

    for dt in data.get("discovery_tag", []):
        norm = dt["raw_label"].strip().lower()
        for suf in ("._ofo._tcp.local.", "._ofo._tcp.local", ".local.", ".local"):
            if norm.endswith(suf):
                norm = norm[: -len(suf)]
                break
        norm = norm.rstrip(".").strip()
        assert norm == dt["canonical_label"], f"canonical mismatch for {dt['raw_label']!r}"
        key = bytes.fromhex(dt["discovery_key"])
        digest = blake3(b"ofo-disc-v1\x00" + norm.encode("utf-8"), key=key).digest()
        assert digest[:8].hex() == dt["tag"], f"discovery_tag mismatch for {dt['raw_label']!r}"
    print("PASS discovery_tag")

if __name__ == "__main__":
    main()
