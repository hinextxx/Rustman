//! Bounded selected-file loading shared by independent gRPC client/service editors.
use rustman_application::protocol::grpc::{MAX_GRPC_FILES, MAX_GRPC_SCHEMA_BYTES, ProtoSource};

pub(crate) fn read_proto_files(paths: Vec<std::path::PathBuf>) -> Result<Vec<ProtoSource>, String> {
    use std::io::Read;
    if paths.is_empty() || paths.len() > MAX_GRPC_FILES {
        return Err("Select 1 to 64 .proto files".into());
    }
    let mut root = paths[0]
        .parent()
        .ok_or("Proto files require a parent directory")?
        .to_path_buf();
    while !paths.iter().all(|p| p.starts_with(&root)) {
        if !root.pop() {
            return Err("Proto files require a shared directory".into());
        }
    }
    let mut total = 0;
    let mut files = vec![];
    for path in paths {
        let mut content = String::new();
        let file = std::fs::File::open(&path).map_err(|_| "Could not open selected proto file")?;
        if !file
            .metadata()
            .map_err(|_| "Could not inspect proto file")?
            .is_file()
        {
            return Err("Select regular proto files".into());
        }
        file.take((MAX_GRPC_SCHEMA_BYTES + 1) as u64)
            .read_to_string(&mut content)
            .map_err(|_| "Proto input must be readable UTF-8")?;
        total += content.len();
        if total > MAX_GRPC_SCHEMA_BYTES {
            return Err("Combined proto input exceeds 256 KiB".into());
        }
        files.push(ProtoSource {
            name: path
                .strip_prefix(&root)
                .map_err(|_| "Invalid proto path")?
                .to_string_lossy()
                .replace('\\', "/"),
            content,
        });
    }
    Ok(files)
}
