//! Build or check a raw bsdiff patch for a single file in release CI.
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (apply, old, input, output) = match args.as_slice() {
        [old, new, patch] => (false, old, new, patch),
        [flag, old, patch, new] if flag == "--apply" => (true, old, patch, new),
        _ => {
            return Err(io::Error::other(
                "usage: update_patch [--apply] OLD INPUT OUTPUT",
            ))
        }
    };
    let old = fs::read(old)?;
    let data = fs::read(input)?;
    let mut result = Vec::new();
    if apply {
        bsdiff::patch(&old, &mut data.as_slice(), &mut result)?;
    } else {
        bsdiff::diff(&old, &data, &mut result)?;
        let mut rebuilt = Vec::with_capacity(data.len());
        bsdiff::patch(&old, &mut result.as_slice(), &mut rebuilt)?;
        if rebuilt != data {
            return Err(io::Error::other("bsdiff round trip failed"));
        }
    }
    fs::File::create_new(Path::new(output))?.write_all(&result)
}
