use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // GPUI Kit selects gpui-fast's windows-manifest-provided-by-host feature.
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/rustman.exe.manifest");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg-bin=rustman=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=rustman=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
