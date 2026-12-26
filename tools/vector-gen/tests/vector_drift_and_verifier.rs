//! Ensures committed `docs/vectors/ofo-vectors.json` has zero drift from
//! `ofo-vectors` and passes the independent from-spec Python Noise-BLAKE3 check.
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("tools/vector-gen must live two levels below workspace root")
        .to_path_buf()
}

fn python_bin(root: &Path) -> PathBuf {
    if let Ok(py) = std::env::var("PYTHON") {
        return PathBuf::from(py);
    }
    for rel in [".venv/bin/python", ".venv/Scripts/python.exe"] {
        let candidate = root.join(rel);
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from("python3")
}

#[test]
fn committed_vectors_have_zero_drift() {
    let root = repo_root();
    let vectors_path = root.join("docs/vectors/ofo-vectors.json");
    let committed = std::fs::read_to_string(&vectors_path)
        .unwrap_or_else(|e| panic!("missing {}: {e}", vectors_path.display()));
    let generated = ofo_vectors::generate_vectors_json();
    assert_eq!(
        generated, committed,
        "docs/vectors/ofo-vectors.json is out of date; run `cargo xtask regen`"
    );
}

#[test]
fn independent_python_noise_verifier_passes() {
    let root = repo_root();
    let verifier = root.join("tools/third_party_noise_check.py");
    let vectors_path = root.join("docs/vectors/ofo-vectors.json");
    let py = python_bin(&root);

    let out = Command::new(&py)
        .arg(&verifier)
        .arg(&vectors_path)
        .current_dir(&root)
        .output()
        .unwrap_or_else(|e| {
            panic!(
                "failed to spawn independent Python verifier ({}): {e}",
                py.display()
            )
        });

    assert!(
        out.status.success(),
        "independent Python Noise-BLAKE3 check failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
