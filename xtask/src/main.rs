use std::path::PathBuf;
use std::process::ExitCode;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live under workspace root")
        .to_path_buf()
}

fn main() -> ExitCode {
    let vectors_path = repo_root().join("docs/vectors/ofo-vectors.json");
    let sub = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "regen".to_string());

    let res = match sub.as_str() {
        "regen" => std::fs::write(&vectors_path, ofo_vectors::generate_vectors_json())
            .map_err(|e| format!("write failed: {e}")),
        _ => Err("usage: cargo xtask regen".into()),
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}
