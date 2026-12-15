fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto/inspection.proto");
    let mut compiler = protox::Compiler::new(["proto"])?;
    compiler
        .include_imports(true)
        .open_file("proto/inspection.proto")?;
    std::fs::write(
        std::path::PathBuf::from(std::env::var("OUT_DIR")?).join("inspection.bin"),
        compiler.encode_file_descriptor_set(),
    )?;
    let descriptors = compiler.file_descriptor_set();
    tonic_prost_build::configure()
        .file_descriptor_set_path(
            std::path::PathBuf::from(std::env::var("OUT_DIR")?).join("inspection.bin"),
        )
        .compile_fds(descriptors)?;
    Ok(())
}
