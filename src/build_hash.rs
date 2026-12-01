//! The build hash of the checkout, for build.rs and api/build.rs. A package
//! version alone cannot identify two different development builds. It hashes
//! portable source inputs (`network_build::add_source`), never paths on the
//! build machine, retail data, credentials or timestamps, and, for the
//! network build, every enabled Cargo feature of the crate being built but
//! the test groups, the browser's thread pool and the Android library's
//! fallback fonts (`network_build::add_features`). The same source (and
//! features) therefore give the same hash on every platform.
//!
//! - `VERA20K_NETWORK_BUILD` (build.rs): sources and the game's features;
//!   which builds play together (docs/Networking.md, "Build check").
//! - `VERA20K_SOURCE_BUILD` (build.rs and api/build.rs): sources alone, the
//!   same in the game and `vera20k-server` built from one checkout; a replay
//!   names the build that recorded it with it (RFC 0002 section 17).
//!
//! The including build script declares `network_build`, `ice_build` and
//! `sha256`.

use std::path::{Path, PathBuf};

/// Hash the checkout at `root` once for each `(variable, features)` of
/// `outputs`, with this build script's enabled features where `features`,
/// and set each hash as the compile-time variable named. The sources are
/// read once.
pub fn emit(root: &Path, outputs: &[(&str, bool)]) {
    fn sources(directory: &Path, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(directory).expect("read build source directory") {
            let entry = entry.expect("read build source entry");
            let kind = entry.file_type().expect("read build source type");
            if kind.is_dir() {
                sources(&entry.path(), files);
            } else if kind.is_file() && !entry.file_name().to_string_lossy().starts_with('.') {
                // Compiled lookup tables and shader sources are inputs too.
                // Restricting this walk to Rust misses include_bytes!/include_str!.
                files.push(entry.path());
            }
        }
    }
    let mut files = Vec::new();
    for directory in ["src", "services/relay-protocol/src"] {
        let directory = root.join(directory);
        println!("cargo::rerun-if-changed={}", directory.display());
        sources(&directory, &mut files);
    }
    for file in [
        "Cargo.toml",
        "Cargo.lock",
        "src/Cargo.toml",
        "build.rs",
        "services/relay-protocol/Cargo.toml",
    ] {
        let file = root.join(file);
        println!("cargo::rerun-if-changed={}", file.display());
        files.push(file);
    }
    files.sort();
    let mut input = b"VERA20k multiplayer build v1\0".to_vec();
    for file in files {
        crate::network_build::add_source(
            &mut input,
            &file
                .strip_prefix(root)
                .expect("source below root")
                .to_string_lossy(),
            &std::fs::read(&file).expect("read build source"),
        );
    }
    // The MIX is binary; hash its raw identity instead of normalizing CRLF
    // as the source walk does. The runtime checks these exact release bytes.
    for (name, _, digest) in crate::ice_build::identities(&root.join("Terrain")) {
        crate::network_build::add_source(
            &mut input,
            &format!("Terrain/{name}"),
            crate::sha256::digest_hex(digest).as_bytes(),
        );
    }
    for &(variable, features) in outputs {
        let mut input = input.clone();
        if features {
            let variables = std::env::vars().map(|(name, _)| name);
            for feature in crate::network_build::add_features(&mut input, variables) {
                println!("cargo::rerun-if-env-changed={feature}");
            }
        }
        println!(
            "cargo::rustc-env={variable}={}",
            crate::sha256::sha256_hex(&input)
        );
    }
}
