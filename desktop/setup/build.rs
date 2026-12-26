// Only the fixed release inventory can become installation paths. Reuse the
// desktop version and VERSIONINFO so the two binaries cannot drift. Setup does
// not link gpui, so it adds its own manifest to the shared resource.
use lzma_rust2::{XzOptions, XzWriter};
use std::{env, fs, io::Write, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=ROKAN_SETUP_PAYLOAD");
    let mut files = String::from("&[");
    if let Some(dir) = env::var_os("ROKAN_SETUP_PAYLOAD").map(PathBuf::from) {
        for name in [
            "rokan-desktop.exe",
            "rokan.exe",
            "LICENSE",
            "agents/rokan-agent-linux-x86_64",
            "agents/rokan-agent-linux-aarch64",
            "agents/rokan-agent-darwin-x86_64",
            "agents/rokan-agent-darwin-aarch64",
            "agents/rokan-agent-windows-x86_64.exe",
        ] {
            let path = dir.join(name);
            println!("cargo:rerun-if-changed={}", path.display());
            let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(!bytes.is_empty(), "empty {name}");
            let packed = out.join(name.replace('/', "_") + ".xz");
            let mut writer = XzWriter::new(fs::File::create(&packed).unwrap(), XzOptions::with_preset(9)).unwrap();
            writer.write_all(&bytes).unwrap();
            writer.finish().unwrap();
            files.push_str(&format!("({name:?}, include_bytes!({packed:?}) as &[u8], {}),", bytes.len()));
        }
    }
    fs::write(out.join("files.rs"), files + "]").unwrap();
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    println!("cargo:rerun-if-changed=../Cargo.toml");
    println!("cargo:rerun-if-changed=../res");
    println!("cargo:rerun-if-changed=setup.manifest");
    let manifest = fs::read_to_string("../Cargo.toml").unwrap();
    let version = manifest.lines().find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"')).unwrap();
    println!("cargo:rustc-env=ROKAN_VERSION={version}");
    let rc = out.join("setup.rc");
    let resource = format!(include_str!("../res/rokan.rc"), version = version, numbers = version.replace('.', ","))
        .replace("res/rokan.ico", "../res/rokan.ico")
        + "1 24 \"setup.manifest\"\n";
    fs::write(&rc, resource).unwrap();
    embed_resource::compile_for(rc, ["setup"], embed_resource::NONE).manifest_required().unwrap();
}
