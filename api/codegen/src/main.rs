//! Compiles `api/proto` to the Rust messages `vera20k-api` commits as
//! `api/src/proto.rs`, in pure Rust (protox), so no machine needs `protoc`.
//!
//! Usage: `vera20k-api-codegen <proto root> <output file>`; run through
//! `python -m tools.api_proto --write`.

use std::path::{Path, PathBuf};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (Some(root), Some(output)) = (args.next(), args.next()) else {
        eprintln!("usage: vera20k-api-codegen <proto root> <output file>");
        std::process::exit(2);
    };
    let root = PathBuf::from(root);
    let mut files = Vec::new();
    collect(&root, &root, &mut files);
    files.sort();
    let descriptors = protox::compile(&files, [&root]).unwrap_or_else(|error| {
        eprintln!("{error}");
        std::process::exit(1);
    });
    let out_dir = std::env::temp_dir().join(format!("vera20k-api-codegen-{}", std::process::id()));
    std::fs::create_dir_all(&out_dir).expect("create the scratch folder");
    let mut config = prost_build::Config::new();
    config.out_dir(&out_dir);
    // One file for the one package: prost names it after the package.
    config
        .compile_fds(descriptors)
        .expect("generate the messages");
    let generated = std::fs::read_to_string(out_dir.join("vera20k.api.rs"))
        .expect("prost wrote the package's file");
    let _ = std::fs::remove_dir_all(&out_dir);
    let header =
        "// Generated from api/proto by `python -m tools.api_proto --write`. Do not edit.\n";
    std::fs::write(output, format!("{header}{generated}")).expect("write the output file");
}

/// Every `.proto` under `dir`, named relative to `root` with `/` separators,
/// which is how the files import each other.
fn collect(root: &Path, dir: &Path, files: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("read the proto folder") {
        let path = entry.expect("read a folder entry").path();
        if path.is_dir() {
            collect(root, &path, files);
        } else if path.extension().is_some_and(|ext| ext == "proto") {
            let relative = path.strip_prefix(root).expect("a path under the root");
            let name: Vec<_> = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            files.push(name.join("/"));
        }
    }
}
