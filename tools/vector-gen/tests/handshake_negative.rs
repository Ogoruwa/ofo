//! Handshakes that must fail, run against snow.
use snow::{Builder, HandshakeState};

const PATTERNS: [&str; 3] = ["IK", "XX", "XXpsk3"];

fn pair(name: &str, prologues: [&[u8]; 2], psks: [[u8; 32]; 2]) -> [HandshakeState; 2] {
    let params: snow::params::NoiseParams = format!("Noise_{name}_25519_ChaChaPoly_BLAKE3")
        .parse()
        .unwrap();
    let keys: Vec<_> = (0..2)
        .map(|_| Builder::new(params.clone()).generate_keypair().unwrap())
        .collect();
    [0, 1].map(|side| {
        let mut b = Builder::new(params.clone())
            .prologue(prologues[side])
            .unwrap()
            .local_private_key(&keys[side].private)
            .unwrap();
        if name == "IK" && side == 0 {
            b = b.remote_public_key(&keys[1].public).unwrap();
        }
        if name == "XXpsk3" {
            b = b.psk(3, &psks[side]).unwrap();
        }
        if side == 0 {
            b.build_initiator().unwrap()
        } else {
            b.build_responder().unwrap()
        }
    })
}

/// True if every handshake message is accepted. `tamper` flips one bit in that message.
fn completes(name: &str, mut p: [HandshakeState; 2], tamper: Option<usize>) -> bool {
    let (mut wire, mut out) = (vec![0u8; 65535], vec![0u8; 65535]);
    for n in 0..if name == "IK" { 2 } else { 3 } {
        let len = p[n % 2].write_message(&[], &mut wire).unwrap();
        if tamper == Some(n) {
            wire[len - 1] ^= 1;
        }
        if p[(n + 1) % 2].read_message(&wire[..len], &mut out).is_err() {
            return false;
        }
    }
    true
}

const OK: [u8; 32] = [7; 32];

#[test]
fn honest_handshakes_complete() {
    for name in PATTERNS {
        assert!(
            completes(name, pair(name, [b"a", b"a"], [OK, OK]), None),
            "{name}"
        );
    }
}

#[test]
fn changed_preamble_fails() {
    for name in PATTERNS {
        assert!(
            !completes(
                name,
                pair(name, [b"OFO\x01\x01", b"OFO\x01\x02"], [OK, OK]),
                None
            ),
            "{name}"
        );
    }
}

#[test]
fn wrong_psk_fails() {
    assert!(!completes(
        "XXpsk3",
        pair("XXpsk3", [b"a", b"a"], [OK, [8; 32]]),
        None
    ));
}

#[test]
fn altered_message_fails() {
    for name in PATTERNS {
        for n in 0..if name == "IK" { 2 } else { 3 } {
            assert!(
                !completes(name, pair(name, [b"a", b"a"], [OK, OK]), Some(n)),
                "{name} message {}",
                n + 1
            );
        }
    }
}

#[test]
fn wrong_nonce_breaks_sas_commitment() {
    let commit =
        |r: [u8; 32]| blake3::derive_key("ofo:v1:sas-commit", &[[1; 32], [2; 32], r].concat());
    assert_ne!(commit([3; 32]), commit([4; 32]));
}
