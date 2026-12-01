//! Build script of `vera20k-api`: the checkout's source build hash
//! (`VERA20K_SOURCE_BUILD`, src/build_hash.rs), which names the build a
//! replay was recorded with, the same in the game built from this checkout.

#[path = "../src/build_hash.rs"]
mod build_hash;
#[path = "../src/ice_build.rs"]
mod ice_build;
#[path = "../src/app/shell_network_setup/network_build.rs"]
#[allow(dead_code)]
mod network_build;
#[allow(dead_code)]
#[path = "../src/util/sha256.rs"]
mod sha256;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let manifest = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo manifest directory"),
    );
    let root = manifest
        .parent()
        .expect("the api crate sits in the checkout");
    build_hash::emit(root, &[("VERA20K_SOURCE_BUILD", false)]);
}
