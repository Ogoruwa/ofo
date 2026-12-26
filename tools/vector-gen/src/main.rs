//! CLI entry point emitting Ofo test vectors JSON to stdout.
use std::io::Write;

fn main() {
    std::io::stdout()
        .write_all(ofo_vectors::generate_vectors_json().as_bytes())
        .unwrap();
}
