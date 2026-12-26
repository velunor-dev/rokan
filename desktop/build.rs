// gpui-fast-windows links its manifest (PerMonitorV2, Common-Controls 6) into
// every binary that depends on it, so res/rokan.rc carries no second one: MSVC
// rejects a duplicate MANIFEST resource.
use std::{env, fs, path::PathBuf};

fn main() {
    let version = env!("CARGO_PKG_VERSION");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=ROKAN_RELEASE_NOTES_DIR");
    let mut notes = Vec::new();
    if let Some(dir) = env::var_os("ROKAN_RELEASE_NOTES_DIR").map(PathBuf::from) {
        println!("cargo:rerun-if-changed={}", dir.display());
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            if let Some(tag) = name.strip_prefix(version).and_then(|s| s.strip_prefix('.')).and_then(|s| s.strip_suffix(".md")) {
                notes.push((tag.to_owned(), fs::read_to_string(path).unwrap()));
            }
        }
        notes.sort();
    }
    fs::write(out.join("notes.rs"), format!("&{notes:?}")).unwrap();

    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    println!("cargo:rerun-if-changed=res");
    let numbers = version.replace('.', ",");
    let rc = out.join("rokan.rc");
    fs::write(&rc, format!(include_str!("res/rokan.rc"), version = version, numbers = numbers)).unwrap();
    embed_resource::compile_for(rc, ["rokan-desktop"], embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
