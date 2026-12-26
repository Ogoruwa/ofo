use bytes::{BufMut, BytesMut};
use futures_util::{SinkExt, StreamExt};
use ofo_proto::{
    AuditEntry, HandshakePattern, IkReplayGuard, NoiseFrameCodec, PlainFrameCodec, Preamble,
    ProtoError, derive_node_id, derive_sas_code, derive_sas_commit, pb, validate_file_ref,
    validate_unique_arg_names, verify_audit_chain, verify_sas_commit, wire_length_codec,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::codec::{Decoder, Encoder, Framed};

fn build_ik_transport_pair() -> (snow::TransportState, snow::TransportState) {
    let preamble = Preamble::new(HandshakePattern::Ik);
    let prologue = preamble.to_bytes();
    let params = HandshakePattern::Ik.noise_params();

    let initiator_kp = snow::Builder::new(params.clone())
        .generate_keypair()
        .unwrap();
    let responder_kp = snow::Builder::new(params.clone())
        .generate_keypair()
        .unwrap();

    let mut initiator = snow::Builder::new(params.clone())
        .prologue(&prologue)
        .unwrap()
        .local_private_key(&initiator_kp.private)
        .unwrap()
        .remote_public_key(&responder_kp.public)
        .unwrap()
        .build_initiator()
        .unwrap();

    let mut responder = snow::Builder::new(params)
        .prologue(&prologue)
        .unwrap()
        .local_private_key(&responder_kp.private)
        .unwrap()
        .build_responder()
        .unwrap();

    let mut wire = [0u8; 256];
    let mut out = [0u8; 256];
    let counter = 1_798_156_800_000_u64.to_be_bytes();

    let len1 = initiator.write_message(&counter, &mut wire).unwrap();
    let got1 = responder.read_message(&wire[..len1], &mut out).unwrap();
    assert_eq!(&out[..got1], &counter);

    let len2 = responder.write_message(&[], &mut wire).unwrap();
    let got2 = initiator.read_message(&wire[..len2], &mut out).unwrap();
    assert_eq!(got2, 0);

    (
        initiator.into_transport_mode().unwrap(),
        responder.into_transport_mode().unwrap(),
    )
}

#[test]
fn preamble_roundtrip_and_rejections() {
    let p = Preamble::new(HandshakePattern::XxPsk3);
    let bytes = p.to_bytes();
    assert_eq!(bytes, [b'O', b'F', b'O', 1, 3]);
    assert_eq!(Preamble::parse(&bytes).unwrap(), p);

    let mut bad_magic = bytes;
    bad_magic[0] = b'X';
    assert!(matches!(
        Preamble::parse(&bad_magic),
        Err(ProtoError::InvalidPreamble)
    ));

    let mut bad_ver = bytes;
    bad_ver[3] = 2;
    assert!(matches!(
        Preamble::parse(&bad_ver),
        Err(ProtoError::UnsupportedVersion(2))
    ));

    let mut bad_pat = bytes;
    bad_pat[4] = 9;
    assert!(matches!(
        Preamble::parse(&bad_pat),
        Err(ProtoError::UnknownPattern(9))
    ));
}

#[test]
fn domain_arg_and_file_ref_checks() {
    assert!(validate_file_ref(&[7u8; 16]).is_ok());
    assert!(matches!(
        validate_file_ref(&[7u8; 15]),
        Err(ProtoError::InvalidFileRefLen(15))
    ));

    assert!(validate_unique_arg_names(["query", "limit"]).is_ok());
    assert!(matches!(
        validate_unique_arg_names(["query", "query"]),
        Err(ProtoError::DuplicateArgName(ref n)) if n == "query"
    ));

    let names: Vec<String> = (0..24).map(|i| format!("arg_{i}")).collect();
    assert!(validate_unique_arg_names(names.iter().map(String::as_str)).is_ok());

    let mut with_dup = names;
    with_dup.push("arg_19".to_string());
    assert!(matches!(
        validate_unique_arg_names(with_dup.iter().map(String::as_str)),
        Err(ProtoError::DuplicateArgName(ref n)) if n == "arg_19"
    ));
}

#[tokio::test]
async fn noise_and_plain_codecs_frame_over_async_streams_and_enforce_bounds() {
    let (tx_noise, rx_noise) = build_ik_transport_pair();
    let (a, b) = tokio::io::duplex(131_072);

    let mut sender = Framed::new(a, NoiseFrameCodec::new(tx_noise));
    let mut receiver = Framed::new(b, NoiseFrameCodec::new(rx_noise));

    let cmd_frame = pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: Some(pb::RequestMeta {
                id: vec![0xAA; 16],
                protocol_version: 1,
                target_node: vec![0xBB; 32],
                freshness_token: vec![0xCC; 16],
                user_id: String::new(),
                auth_method: pb::AuthMethod::DeviceUnlock as i32,
                origin: pb::Origin::Text as i32,
                issued_at_unix_ms: 1_798_156_800_000,
                dry_run: false,
            }),
            batch_id: None,
            capability: "audio.mute".into(),
            args: vec![pb::Arg {
                name: "muted".into(),
                value: Some(pb::arg::Value::BoolValue(true)),
            }],
        })),
    };

    sender.send(&cmd_frame).await.unwrap();
    let received = receiver.next().await.unwrap().unwrap();
    assert_eq!(received, cmd_frame);

    // Local IPC PlainFrameCodec roundtrip over duplex stream.
    let (ipc_a, ipc_b) = tokio::io::duplex(4096);
    let mut ipc_tx = Framed::new(ipc_a, PlainFrameCodec::new());
    let mut ipc_rx = Framed::new(ipc_b, PlainFrameCodec::new());
    ipc_tx.send(&cmd_frame).await.unwrap();
    assert_eq!(ipc_rx.next().await.unwrap().unwrap(), cmd_frame);
}

#[test]
fn snow_and_tokio_util_reject_zero_short_oversized_and_invalid_domain_frames() {
    let (tx_noise, rx_noise) = build_ik_transport_pair();
    let mut enc = NoiseFrameCodec::new(tx_noise);
    let mut dec = NoiseFrameCodec::new(rx_noise);

    // 1. Oversized plaintext (> 65,519 bytes) rejected natively by `snow`.
    let oversized = pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Event(pb::Event {
            name: "big".into(),
            values: vec![pb::Arg {
                name: "blob".into(),
                value: Some(pb::arg::Value::BytesValue(vec![0u8; 65_520])),
            }],
        })),
    };
    let mut dst = BytesMut::new();
    assert!(matches!(
        enc.encode(&oversized, &mut dst),
        Err(ProtoError::Noise(_))
    ));

    // 2. Zero-length and < 16-byte framed packets rejected natively by `snow`.
    for bad_len in [0usize, 15usize] {
        let mut raw = BytesMut::new();
        raw.put_u16(bad_len as u16);
        raw.extend_from_slice(&vec![0u8; bad_len]);
        assert!(matches!(dec.decode(&mut raw), Err(ProtoError::Noise(_))));
    }

    // 3. Domain rejections: ConfirmationReply with freshness_token, bad file_ref, duplicate args.
    let bad_confirm_reply = pb::Frame {
        freshness_token: Some(vec![0x11; 16]),
        body: Some(pb::frame::Body::ConfirmationReply(pb::ConfirmationReply {
            challenge_id: vec![0x22; 16],
            approved: true,
            otp: None,
        })),
    };
    assert!(matches!(
        enc.encode(&bad_confirm_reply, &mut BytesMut::new()),
        Err(ProtoError::ConfirmationReplyHasFreshnessToken)
    ));

    let bad_file_result = pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Result(pb::Result {
            request_id: vec![0x33; 16],
            status: pb::Status::Ok as i32,
            values: Vec::new(),
            files: vec![pb::FileEntry {
                file_ref: vec![0x44; 15],
                name: "report.pdf".into(),
                size: 1024,
                modified_unix_ms: 0,
            }],
            items: Vec::new(),
            pending_request_ids: Vec::new(),
        })),
    };
    assert!(matches!(
        enc.encode(&bad_file_result, &mut BytesMut::new()),
        Err(ProtoError::InvalidFileRefLen(15))
    ));

    let dup_arg_cmd = pb::Frame {
        freshness_token: None,
        body: Some(pb::frame::Body::Command(pb::Command {
            meta: None,
            batch_id: None,
            capability: "files.search".into(),
            args: vec![
                pb::Arg {
                    name: "query".into(),
                    value: Some(pb::arg::Value::StringValue("a".into())),
                },
                pb::Arg {
                    name: "query".into(),
                    value: Some(pb::arg::Value::StringValue("b".into())),
                },
            ],
        })),
    };
    assert!(matches!(
        enc.encode(&dup_arg_cmd, &mut BytesMut::new()),
        Err(ProtoError::DuplicateArgName(ref n)) if n == "query"
    ));
}

#[tokio::test]
async fn wire_length_codec_frames_full_65535_byte_noise_packet() {
    let (mut raw_tx, mut raw_rx) = tokio::io::duplex(131_072);
    let max_packet = vec![0x5A_u8; u16::MAX as usize];

    let send_copy = max_packet.clone();
    let writer = tokio::spawn(async move {
        let mut framed = Framed::new(&mut raw_tx, wire_length_codec());
        framed.send(bytes::Bytes::from(send_copy)).await.unwrap();
        raw_tx.shutdown().await.unwrap();
    });

    let mut wire_bytes = Vec::new();
    raw_rx.read_to_end(&mut wire_bytes).await.unwrap();
    writer.await.unwrap();

    assert_eq!(wire_bytes.len(), 2 + (u16::MAX as usize));
    assert_eq!(&wire_bytes[..2], &[0xFF, 0xFF]);

    let mut reader = Framed::new(wire_bytes.as_slice(), wire_length_codec());
    let decoded = reader.next().await.unwrap().unwrap();
    assert_eq!(decoded.as_ref(), max_packet.as_slice());
}

#[test]
fn ik_replay_guard_enforces_strict_monotonicity() {
    let mut guard = IkReplayGuard { last_accepted: 100 };
    assert!(matches!(
        guard.check_and_advance(100),
        Err(ProtoError::ReplayedIkCounter {
            got: 100,
            last_accepted: 100
        })
    ));
    assert!(guard.check_and_advance(101).is_ok());
    assert_eq!(guard.last_accepted, 101);
}

#[test]
fn audit_chain_encoding_and_middle_tamper_detection() {
    let genesis = [0u8; 32];
    let actor = [0x11; 32];
    let digest = blake3::hash(b"cmd-meta").into();

    let e0 = AuditEntry {
        seq: 0,
        prev_hash: genesis,
        actor_node_id: actor,
        capability: "device.battery",
        status_code: 1,
        payload_digest: digest,
    };
    let h0 = e0.chain_hash();

    let e1 = AuditEntry {
        seq: 1,
        prev_hash: h0,
        actor_node_id: actor,
        capability: "files.trash",
        status_code: 1,
        payload_digest: digest,
    };
    let h1 = e1.chain_hash();

    let chain = vec![(e0.clone(), h0), (e1.clone(), h1)];
    assert_eq!(verify_audit_chain(&chain, genesis).unwrap(), h1);

    let mut tampered_e0 = e0;
    tampered_e0.status_code = 2;
    let bad_chain = vec![(tampered_e0, h0), (e1, h1)];
    assert!(matches!(
        verify_audit_chain(&bad_chain, genesis),
        Err(ProtoError::AuditChainMismatch { seq: 0 })
    ));
}

#[test]
fn node_id_vector_matches() {
    let pubkey_hex = "7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13";
    let bytes: [u8; 32] = hex::decode(pubkey_hex).unwrap().try_into().unwrap();
    let (id, display) = derive_node_id(&bytes);
    assert_eq!(
        hex::encode(id),
        "7d20ec35d0f13813486fd9c2bcd9c872057960b77d26a3743ca26c198964b864"
    );
    assert_eq!(
        display,
        "puqoynoq6e4bgsdp3hblzwoioicxsyfxputkg5b4ujwbtclexbsa"
    );
}

#[test]
fn sas_commit_and_zero_padded_code_match_runtime_vectors() {
    let parse32 = |s: &str| -> [u8; 32] { hex::decode(s).unwrap().try_into().unwrap() };
    let hh = parse32("edf588561a5b741fb722f87f5fab6f5c9a3c41bf27c0730d1b54423196e6c85e");
    let s_c = parse32("7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13");
    let s_t = parse32("0faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20");
    let r_c = parse32("5555555555555555555555555555555555555555555555555555555555555555");
    let r_t_normal = parse32("6666666666666666666666666666666666666666666666666666666666666666");
    let r_t_padded = parse32("0000000a66666666666666666666666666666666666666666666666666666666");
    let expected_commit =
        parse32("f6e564c96fb4fbd51a4d3c386f29bf70a08f220258e83d5ec81de486e665f095");

    let commit = derive_sas_commit(&s_c, &s_t, &r_c);
    assert_eq!(commit, expected_commit);
    assert!(verify_sas_commit(&expected_commit, &s_c, &s_t, &r_c));
    assert!(!verify_sas_commit(
        &expected_commit,
        &s_c,
        &s_t,
        &[0x99; 32]
    ));

    let (raw_norm, code_norm) = derive_sas_code(&hh, &s_c, &s_t, &r_c, &r_t_normal);
    assert_eq!(
        hex::encode(raw_norm),
        "970e51bfcd10f1332faf9fcae87d1a71e321a0467a0f56a1c3dded4af4e23793"
    );
    assert_eq!(code_norm, "110515");

    let (_, code_pad) = derive_sas_code(&hh, &s_c, &s_t, &r_c, &r_t_padded);
    assert_eq!(code_pad, "038291");
}
