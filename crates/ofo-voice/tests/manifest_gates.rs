use std::fs;
use std::path::Path;
use std::process::Command;

use ofo_voice::{
    DEFAULT_MODELS, ModelFileSpec, ModelSpec, RedistributionStatus, VoicePackError,
    check_release_redistribution, verify_model_dir,
};
use tempfile::TempDir;

fn write_test_model(dir: &Path, name: &'static str, contents: &[u8]) -> ModelSpec {
    let path = dir.join(name);
    fs::write(&path, contents).unwrap();
    let digest = blake3::hash(contents).to_hex().to_string();
    let leaked_digest: &'static str = Box::leak(digest.into_boxed_str());
    let files: &'static [ModelFileSpec] = Box::leak(Box::new([ModelFileSpec {
        path: name,
        blake3: leaked_digest,
    }]));
    ModelSpec {
        id: "test-model",
        role: "stt",
        source_url: "https://example.invalid/model.tar.bz2",
        archive_blake3: None,
        stated_license: "Apache-2.0",
        training_data: "synthetic",
        redistribution_status: RedistributionStatus::Cleared,
        bundled: true,
        files,
    }
}

#[test]
fn runtime_loader_passes_valid_model_and_rejects_tampered_missing_and_unexpected_files() {
    let dir = TempDir::new().unwrap();
    let spec = write_test_model(dir.path(), "model.int8.onnx", b"clean-model-bytes");

    // 1. Clean directory passes.
    let paths = verify_model_dir(&spec, dir.path()).unwrap();
    assert_eq!(paths, vec![dir.path().join("model.int8.onnx")]);

    // 2. Unexpected extra file is rejected.
    let extra = dir.path().join("surprise.onnx");
    fs::write(&extra, b"extra").unwrap();
    let err = verify_model_dir(&spec, dir.path()).unwrap_err();
    assert!(matches!(err, VoicePackError::UnexpectedFile { .. }));
    fs::remove_file(&extra).unwrap();

    // 3. Tampered file fails BLAKE3 check.
    fs::write(dir.path().join("model.int8.onnx"), b"tampered-bytes").unwrap();
    let err = verify_model_dir(&spec, dir.path()).unwrap_err();
    assert!(matches!(err, VoicePackError::HashMismatch { .. }));

    // 4. Missing expected file is rejected.
    fs::remove_file(dir.path().join("model.int8.onnx")).unwrap();
    let err = verify_model_dir(&spec, dir.path()).unwrap_err();
    assert!(matches!(err, VoicePackError::MissingFile { .. }));
}

#[test]
fn release_gate_allows_cleared_bundled_and_refuses_uncleared_bundled_models() {
    // DEFAULT_MODELS bundles only the cleared LibriSpeech-only STT model.
    assert!(check_release_redistribution(DEFAULT_MODELS).is_ok());

    // Any bundled uncleared model must still fail closed.
    let mut bundled_uncleared = DEFAULT_MODELS[1];
    bundled_uncleared.bundled = true;
    let err = check_release_redistribution(&[bundled_uncleared]).unwrap_err();
    assert!(matches!(
        err,
        VoicePackError::UnclearedRedistribution {
            status: "uncleared",
            ..
        }
    ));
}

#[test]
fn python_release_gate_script_passes_bundled_cleared_and_matches_rust_manifest() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("voice-pack-manifest.toml");
    let script_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/check_voice_pack_release.py");

    // 1. Release mode passes because only `stt-zipformer-en-2023-06-26` (cleared) has `bundled = true`.
    let release_out = Command::new("python3")
        .args([
            script_path.to_str().unwrap(),
            "--manifest",
            manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        release_out.status.success(),
        "release gate failed: {}",
        String::from_utf8_lossy(&release_out.stderr)
    );

    // 2. A manifest marking an uncleared model as `bundled = true` MUST fail closed.
    let dir = TempDir::new().unwrap();
    let bad_manifest = dir.path().join("bad-manifest.toml");
    let raw = fs::read_to_string(&manifest_path).unwrap();
    let mutated = raw.replacen("bundled = false", "bundled = true", 1);
    fs::write(&bad_manifest, mutated).unwrap();
    let bad_out = Command::new("python3")
        .args([
            script_path.to_str().unwrap(),
            "--manifest",
            bad_manifest.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        !bad_out.status.success(),
        "release gate must reject bundled uncleared models"
    );
}
