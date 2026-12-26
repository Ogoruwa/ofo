use std::path::PathBuf;

use prost::Message;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let proto_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/ofo-proto must live two levels below workspace root")
        .join("schemas/proto");
    let proto_file = proto_root.join("ofo/ofo.proto");

    println!("cargo:rerun-if-changed={}", proto_file.display());

    let fds_bytes = protox::Compiler::new([&proto_root])?
        .include_imports(true)
        .include_source_info(true)
        .open_file("ofo/ofo.proto")?
        .encode_file_descriptor_set();

    let fds = prost_types::FileDescriptorSet::decode(fds_bytes.as_slice())?;
    prost_build::Config::new().compile_fds(fds)?;
    Ok(())
}
