fn main() {
    placeholder_binaries();
    tauri_build::build()
}

/// `bundle.externalBin` (the `cockpit` CLI and the compiled Claude sidecar) must exist for
/// `tauri_build` even in a debug build, where nothing uses them: `bun tauri build` makes the real ones
/// first (app/scripts/build-binaries.sh, via `beforeBuildCommand`). A debug build (`cargo test`,
/// `bun tauri dev`) gets stand-ins that say so; a release build without the real ones fails here.
fn placeholder_binaries() {
    let target = std::env::var("TARGET").unwrap_or_default();
    let debug = std::env::var("PROFILE").as_deref() == Ok("debug");
    for name in ["cockpit", "cockpit-sidecar"] {
        let path = std::path::PathBuf::from(format!("binaries/{name}-{target}"));
        println!("cargo:rerun-if-changed={}", path.display());
        if path.exists() || !debug {
            continue;
        }
        std::fs::create_dir_all("binaries").expect("create binaries/");
        std::fs::write(&path, "#!/bin/sh\necho 'placeholder: bun tauri build makes the real one (app/scripts/build-binaries.sh)' >&2\nexit 1\n").expect("write placeholder");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod placeholder");
    }
}
