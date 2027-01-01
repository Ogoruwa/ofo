//! Generates Ofo test vectors. Keys are fixed and public: test use only.
use serde_json::{Value, json};

type K = [u8; 32];
const PSK: K = [0x77; 32];

fn x25519_public(private: K) -> K {
    use snow::resolvers::{CryptoResolver, DefaultResolver};
    let mut dh = DefaultResolver
        .resolve_dh(&snow::params::DHChoice::Curve25519)
        .unwrap();
    dh.set(&private);
    dh.pubkey().try_into().unwrap()
}

fn h(b: &[u8]) -> String {
    hex::encode(b)
}

fn handshake(name: &str, pattern_byte: u8, msg1_payload: &[u8]) -> (Value, Vec<u8>) {
    let proto = format!("Noise_{name}_25519_ChaChaPoly_BLAKE3");
    let prologue = [b'O', b'F', b'O', 1, pattern_byte];
    let (si, sr, ei, er): (K, K, K, K) = ([0x11; 32], [0x22; 32], [0x33; 32], [0x44; 32]);
    let spub_r = x25519_public(sr);
    let build = |initiator: bool| {
        let mut b = snow::Builder::new(proto.parse().unwrap())
            .prologue(&prologue)
            .unwrap()
            .local_private_key(if initiator { &si } else { &sr })
            .unwrap()
            .fixed_ephemeral_key_for_testing_only(if initiator { &ei } else { &er });
        if name == "IK" && initiator {
            b = b.remote_public_key(&spub_r).unwrap();
        }
        if name == "XXpsk3" {
            b = b.psk(3, &PSK).unwrap();
        }
        if initiator {
            b.build_initiator().unwrap()
        } else {
            b.build_responder().unwrap()
        }
    };
    let (mut i, mut r) = (build(true), build(false));
    let (mut buf, mut out) = (vec![0u8; 65535], vec![0u8; 65535]);
    let mut messages = vec![];
    let count = if name == "IK" { 2 } else { 3 };
    for n in 0..count {
        let payload: &[u8] = if n == 0 { msg1_payload } else { &[] };
        let (w, rd) = if n % 2 == 0 {
            (&mut i, &mut r)
        } else {
            (&mut r, &mut i)
        };
        let len = w.write_message(payload, &mut buf).unwrap();
        let got = rd.read_message(&buf[..len], &mut out).unwrap();
        assert_eq!(&out[..got], payload);
        messages.push(json!({"payload": h(payload), "message": h(&buf[..len])}));
    }
    let hh = i.get_handshake_hash().to_vec();
    assert_eq!(hh, r.get_handshake_hash());
    let mut i = i.into_transport_mode().unwrap();
    let mut r = r.into_transport_mode().unwrap();
    let mut transport = vec![];
    for (n, text) in ["i2r-0", "r2i-0", "i2r-1", "r2i-1"].iter().enumerate() {
        let (w, rd) = if n % 2 == 0 {
            (&mut i, &mut r)
        } else {
            (&mut r, &mut i)
        };
        let len = w.write_message(text.as_bytes(), &mut buf).unwrap();
        let got = rd.read_message(&buf[..len], &mut out).unwrap();
        assert_eq!(&out[..got], text.as_bytes());
        transport.push(json!({"payload": h(text.as_bytes()), "message": h(&buf[..len])}));
    }
    let v = json!({
        "protocol_name": proto, "preamble_and_prologue": h(&prologue),
        "initiator_static_private": h(&si), "initiator_static_public": h(&x25519_public(si)),
        "initiator_ephemeral_private": h(&ei),
        "responder_static_private": h(&sr), "responder_static_public": h(&spub_r),
        "responder_ephemeral_private": h(&er),
        "psk": if name == "XXpsk3" { Value::String(h(&PSK)) } else { Value::Null },
        "handshake_messages": messages, "handshake_hash": h(&hh), "transport_messages": transport,
    });
    (v, hh)
}

fn sas(hh: &[u8], s_c: K, s_t: K, r_c: K, r_t: K) -> Value {
    let commit = blake3::derive_key("ofo:v1:sas-commit", &[s_c, s_t, r_c].concat());
    let raw = blake3::derive_key("ofo:v1:sas", &[hh, &s_c, &s_t, &r_c, &r_t].concat());
    let code = u64::from_be_bytes(raw[..8].try_into().unwrap()) % 1_000_000;
    json!({"handshake_hash": h(hh), "s_c": h(&s_c), "s_t": h(&s_t), "r_c": h(&r_c), "r_t": h(&r_t),
           "commit": h(&commit), "sas_raw": h(&raw), "code": format!("{code:06}")})
}

/// Generates the pretty-printed Ofo test vectors JSON document (with trailing newline).
pub fn generate_vectors_json() -> String {
    let counter: u64 = 1_798_156_800_000;
    let (ik, _) = handshake("IK", 1, &counter.to_be_bytes());
    let (xx, xx_hash) = handshake("XX", 2, &[]);
    let (psk, _) = handshake("XXpsk3", 3, &[]);
    let (s_c, s_t) = (x25519_public([0x11; 32]), x25519_public([0x22; 32]));
    let normal = sas(&xx_hash, s_c, s_t, [0x55; 32], [0x66; 32]);
    // Search for a code below 100000 to pin zero padding.
    let padded = (0u32..)
        .map(|n| {
            let mut r_t = [0x66; 32];
            r_t[..4].copy_from_slice(&n.to_be_bytes());
            sas(&xx_hash, s_c, s_t, [0x55; 32], r_t)
        })
        .find(|v| v["code"].as_str().unwrap().starts_with('0'))
        .unwrap();
    let node = |k: K| {
        let id = blake3::derive_key("ofo:v1:node_id", &k);
        json!({"static_public": h(&k), "node_id": h(&id),
               "display": data_encoding::BASE32_NOPAD.encode(&id).to_lowercase()})
    };
    let derive = |ctx: &str, input: &[u8]| json!({"context": ctx, "input": h(input), "output": h(&blake3::derive_key(ctx, input))});
    let disc_key: K = [0x88; 32];
    let disc_tag = |raw_label: &str| {
        let mut norm = raw_label.trim().to_ascii_lowercase();
        if let Some(s) = norm.strip_suffix("._ofo._tcp.local.") {
            norm = s.to_owned();
        } else if let Some(s) = norm.strip_suffix("._ofo._tcp.local") {
            norm = s.to_owned();
        } else if let Some(s) = norm.strip_suffix(".local.") {
            norm = s.to_owned();
        } else if let Some(s) = norm.strip_suffix(".local") {
            norm = s.to_owned();
        }
        norm = norm.trim_end_matches('.').trim().to_owned();
        let mut hasher = blake3::Hasher::new_keyed(&disc_key);
        hasher.update(b"ofo-disc-v1\0");
        hasher.update(norm.as_bytes());
        let out = hasher.finalize();
        json!({
            "discovery_key": h(&disc_key),
            "raw_label": raw_label,
            "canonical_label": norm,
            "tag": h(&out.as_bytes()[..8]),
        })
    };
    let all = json!({
        "version": 1,
        "generator": "snow 0.10.3, blake3 1.8.9",
        "warning": "Fixed public keys. Never use outside tests.",
        "noise": {"IK": ik, "XX": xx, "XXpsk3": psk},
        "ik_msg1_counter": counter,
        "sas": [normal, padded],
        "node_id": [node(s_c), node(s_t)],
        "derive_key": [derive("ofo:v1:manifest", b"manifest-bytes"), derive("ofo:v1:audit", b"prev-and-entry-bytes")],
        "discovery_tag": [
            disc_tag("ofo-0123456789abcdef"),
            disc_tag("OFO-0123456789ABCDEF"),
            disc_tag("OFO-0123456789AbCdEf._ofo._tcp.local."),
        ],
    });
    format!("{}\n", serde_json::to_string_pretty(&all).unwrap())
}
