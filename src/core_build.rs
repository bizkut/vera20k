//! Build script of `vera20k-core`: test group cfgs, identities for installed
//! ice resources, and the engine's enabled gameplay features
//! (`VERA20K_CORE_FEATURES`), which a replay's build identity names.

#[path = "test_group_cfgs.rs"]
mod test_group_cfgs;

#[path = "ice_build.rs"]
mod ice_build;

#[allow(dead_code)]
#[path = "util/sha256.rs"]
mod sha256;

/// The engine's features that change what a match plays (src/Cargo.toml).
const GAMEPLAY_FEATURES: [&str; 2] = ["phobos", "verax"];

fn main() {
    println!("cargo::rerun-if-changed=core_build.rs");
    println!("cargo::rerun-if-changed=test_group_cfgs.rs");
    test_group_cfgs::emit();

    // A match may only load the terrain data that shipped with its build.
    // Generate the expected lengths and hashes; the files travel separately.
    println!("cargo::rerun-if-changed=util/sha256.rs");
    println!("cargo::rerun-if-changed=ice_build.rs");
    let files = ice_build::identities(std::path::Path::new("../Terrain"));
    let out =
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
    std::fs::write(out.join("ice_file_identities.rs"), format!("{files:?}"))
        .expect("write ice file identities");

    // The engine's enabled features that change what a match plays: a
    // build of the same sources with other gameplay features plays the same
    // commands differently. The rest (`dev-overlays`, `telemetry`,
    // `debug-tools`, test support, the browser's) change no frame of a match
    // that replays, and differ between the game's and the server's builds.
    let mut features = Vec::new();
    for feature in GAMEPLAY_FEATURES {
        let variable = format!("CARGO_FEATURE_{}", feature.to_uppercase());
        println!("cargo::rerun-if-env-changed={variable}");
        if std::env::var_os(&variable).is_some() {
            features.push(feature);
        }
    }
    println!(
        "cargo::rustc-env=VERA20K_CORE_FEATURES={}",
        features.join(",")
    );
}
