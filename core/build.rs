// Generates Rust types for the link protocol from ../proto/droiddeck.proto
// using protox (pure Rust), so no protoc install is needed.
fn main() {
    let proto_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto");
    let file = proto_dir.join("droiddeck.proto");
    println!("cargo:rerun-if-changed={}", file.display());
    let fds = protox::compile([&file], [&proto_dir]).expect("compile droiddeck.proto");
    prost_build::Config::new().compile_fds(fds).expect("generate link protocol");
}
