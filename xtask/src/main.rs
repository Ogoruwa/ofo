use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod ffi;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask must live under workspace root")
        .to_path_buf()
}

fn usage() -> &'static str {
    "usage:\n  cargo xtask ci [--release] [--skip-flutter|--rust-only|--flutter-only]\n  cargo xtask vectors\n  cargo xtask proto dart\n  cargo xtask ffi flutter\n  cargo xtask ffi android [--debug] [--no-voice] [--abi arm64-v8a|armeabi-v7a]\n  cargo xtask ffi ios [--debug] [--no-voice]\n  cargo xtask ffi check\n  cargo xtask voice check\n  cargo xtask voice manifest [--dry-run]\n  cargo xtask voice bundle [--models-root <dir>] [--output <zip>] [--model <id>] [--dry-run]"
}

fn run_step(label: &str, dir: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    println!("==> {label}");
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .status()
        .map_err(|e| format!("failed to run `{program}` for {label}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} exited with status {status}"))
    }
}

fn run_ci(repo_root: &Path, args: &[String]) -> Result<(), String> {
    let mut skip_flutter = false;
    let mut flutter_only = false;
    let mut release = false;
    for arg in args {
        match arg.as_str() {
            "--skip-flutter" | "--rust-only" => skip_flutter = true,
            "--flutter-only" => flutter_only = true,
            "--release" => release = true,
            other => return Err(format!("unknown `ci` flag `{other}`\n{}", usage())),
        }
    }
    if flutter_only && skip_flutter {
        return Err(format!(
            "`--flutter-only` cannot be combined with `--skip-flutter`/`--rust-only`\n{}",
            usage()
        ));
    }

    if !flutter_only {
        let profile_step = |label: &str, base: &[&str]| -> Result<(), String> {
            let mut cmd_args = base.to_vec();
            if release {
                cmd_args.push("--release");
            }
            run_step(label, repo_root, "cargo", &cmd_args)
        };

        run_step("cargo fmt", repo_root, "cargo", &["fmt", "--all"])?;
        run_step(
            "regenerate flutter_rust_bridge bindings",
            repo_root,
            "cargo",
            &[
                "run",
                "--offline",
                "-p",
                "xtask",
                "--features",
                "codegen",
                "--",
                "ffi",
                "flutter",
            ],
        )?;
        run_step(
            "cargo clippy (workspace, default features)",
            repo_root,
            "cargo",
            &[
                "clippy",
                "--offline",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        // Feature-matrix clippy/typechecks (also covers isolated role builds not hit by workspace defaults).
        run_step(
            "cargo clippy (ofod controller-only)",
            repo_root,
            "cargo",
            &[
                "clippy",
                "--offline",
                "-p",
                "ofod",
                "--no-default-features",
                "--features",
                "controller",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        run_step(
            "cargo clippy (ofod target-only)",
            repo_root,
            "cargo",
            &[
                "clippy",
                "--offline",
                "-p",
                "ofod",
                "--no-default-features",
                "--features",
                "target",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        run_step(
            "cargo clippy (ofod all features: voice-sherpa, bluer)",
            repo_root,
            "cargo",
            &[
                "clippy",
                "--offline",
                "-p",
                "ofod",
                "--features",
                "voice-sherpa,bluer",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        run_step(
            "cargo clippy (ofo-ffi all features: voice-sherpa)",
            repo_root,
            "cargo",
            &[
                "clippy",
                "--offline",
                "-p",
                "ofo-ffi",
                "--features",
                "voice-sherpa",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        run_step(
            "cargo clippy (ofo-voice all features)",
            repo_root,
            "cargo",
            &[
                "clippy",
                "--offline",
                "-p",
                "ofo-voice",
                "--all-features",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        run_step(
            "cargo clippy (libofo_node all features)",
            repo_root,
            "cargo",
            &[
                "clippy",
                "--offline",
                "-p",
                "libofo_node",
                "--all-features",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        profile_step(
            "cargo build (workspace, all targets)",
            &["build", "--offline", "--workspace", "--all-targets"],
        )?;
        profile_step(
            "cargo build (ofod all features: voice-sherpa, bluer)",
            &[
                "build",
                "--offline",
                "-p",
                "ofod",
                "--features",
                "voice-sherpa,bluer",
                "--all-targets",
            ],
        )?;
        profile_step(
            "cargo build (ofo-ffi all features: voice-sherpa)",
            &[
                "build",
                "--offline",
                "-p",
                "ofo-ffi",
                "--features",
                "voice-sherpa",
                "--all-targets",
            ],
        )?;
        profile_step(
            "cargo test --offline --workspace",
            &["test", "--offline", "--workspace"],
        )?;
        ffi::run_ffi(repo_root, &["check".to_owned()])?;
        run_voice(repo_root, &["check".to_owned()])?;
    }

    if !skip_flutter {
        let ui_dir = repo_root.join("ui");
        run_step(
            "dart build_runner",
            &ui_dir,
            "dart",
            &["run", "build_runner", "build"],
        )?;
        run_step("dart format", &ui_dir, "dart", &["format", "."])?;
        run_step("flutter analyze", &ui_dir, "flutter", &["analyze"])?;
        run_step("flutter test", &ui_dir, "flutter", &["test"])?;
    }

    println!("==> All CI checks passed.");
    Ok(())
}

fn run_python_tool(repo_root: &Path, script: &str, args: &[String]) -> Result<(), String> {
    let status = Command::new("python3")
        .arg(repo_root.join(script))
        .args(args)
        .current_dir(repo_root)
        .status()
        .map_err(|e| format!("failed to run python3 {script}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{script} exited with status {status}"))
    }
}

fn run_voice(repo_root: &Path, args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(usage().to_owned());
    };
    match sub {
        "check" => run_python_tool(repo_root, "tools/check_voice_pack_release.py", &args[1..]),
        "manifest" => run_python_tool(repo_root, "tools/gen_voice_manifest.py", &args[1..]),
        "bundle" => run_python_tool(repo_root, "tools/bundle_voice_pack.py", &args[1..]),
        other => Err(format!("unknown `voice` subcommand `{other}`\n{}", usage())),
    }
}

#[derive(prost::Message)]
struct CodeGeneratorRequest {
    #[prost(string, repeated, tag = "1")]
    file_to_generate: Vec<String>,
    #[prost(message, repeated, tag = "15")]
    proto_file: Vec<prost_types::FileDescriptorProto>,
}

#[derive(prost::Message)]
struct CodeGeneratorResponseFile {
    #[prost(string, optional, tag = "1")]
    name: Option<String>,
    #[prost(string, optional, tag = "15")]
    content: Option<String>,
}

#[derive(prost::Message)]
struct CodeGeneratorResponse {
    #[prost(string, optional, tag = "1")]
    error: Option<String>,
    #[prost(message, repeated, tag = "15")]
    file: Vec<CodeGeneratorResponseFile>,
}

fn find_local_protoc_plugin(ui_dir: &Path) -> Option<PathBuf> {
    let bin_dir = ui_dir.join(".dart_tool/pub/bin/protoc_plugin");
    let entries = std::fs::read_dir(bin_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn run_proto(repo_root: &Path, args: &[String]) -> Result<(), String> {
    use prost::Message;
    use std::io::Write;
    use std::process::Stdio;

    let Some(sub) = args.first().map(String::as_str) else {
        return Err(usage().to_owned());
    };
    match sub {
        "dart" => {
            let ui_dir = repo_root.join("ui");
            let Some(plugin) = find_local_protoc_plugin(&ui_dir) else {
                return Err(format!(
                    "protoc_plugin binary not found in {}/.dart_tool/pub/bin/protoc_plugin.\n\
                     Run `cd ui && dart run protoc_plugin` once to build it.",
                    ui_dir.display()
                ));
            };

            let proto_root = repo_root.join("schemas/proto");
            let proto_file = proto_root.join("ofo/ofo.proto");
            let fds = protox::compile([&proto_file], [&proto_root])
                .map_err(|e| format!("protox failed to compile ofo.proto: {e}"))?;

            let req = CodeGeneratorRequest {
                file_to_generate: vec!["ofo/ofo.proto".to_owned()],
                proto_file: fds.file,
            };
            let req_bytes = req.encode_to_vec();

            let mut child = Command::new("dart")
                .arg(&plugin)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .map_err(|e| format!("failed to spawn `dart {}`: {e}", plugin.display()))?;

            {
                let mut stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| "failed to open stdin for protoc_plugin".to_owned())?;
                stdin
                    .write_all(&req_bytes)
                    .map_err(|e| format!("failed to write CodeGeneratorRequest: {e}"))?;
            }

            let output = child
                .wait_with_output()
                .map_err(|e| format!("failed to wait on protoc_plugin: {e}"))?;
            if !output.status.success() {
                return Err(format!(
                    "protoc_plugin exited with status {}",
                    output.status
                ));
            }

            let resp = CodeGeneratorResponse::decode(output.stdout.as_slice())
                .map_err(|e| format!("failed to decode CodeGeneratorResponse: {e}"))?;
            if let Some(err) = resp.error.filter(|s| !s.is_empty()) {
                return Err(format!("protoc_plugin error: {err}"));
            }

            let out_dir = ui_dir.join("lib/generated/proto");
            for f in resp.file {
                let (Some(name), Some(content)) = (f.name, f.content) else {
                    continue;
                };
                let target = out_dir.join(&name);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
                }
                std::fs::write(&target, content)
                    .map_err(|e| format!("failed to write {}: {e}", target.display()))?;
                println!("  wrote {}", target.display());
            }

            println!("==> Generated Dart protobuf files in {}", out_dir.display());
            Ok(())
        }
        other => Err(format!("unknown `proto` subcommand `{other}`\n{}", usage())),
    }
}

fn main() -> ExitCode {
    let root = repo_root();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("{}", usage());
        return ExitCode::FAILURE;
    };

    let res = match sub {
        "ci" => run_ci(&root, &args[1..]),
        "vectors" => {
            let vectors_path = root.join("docs/vectors/ofo-vectors.json");
            std::fs::write(&vectors_path, ofo_vectors::generate_vectors_json())
                .map_err(|e| format!("write failed: {e}"))
        }
        "proto" => run_proto(&root, &args[1..]),
        "ffi" => ffi::run_ffi(&root, &args[1..]),
        "voice" => run_voice(&root, &args[1..]),
        other => Err(format!("unknown subcommand `{other}`\n{}", usage())),
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}
