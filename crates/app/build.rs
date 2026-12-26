// The installed skill uses the bundle version maintained by rokan-app-swift.
// Embeds every `locales/<tag>.ftl` as `(tag, source)` in `OUT_DIR/locales.rs`, sorted by tag, so
// adding a language means adding one file. The tag is the file name normalized as a language
// identifier (`pt-br.ftl` becomes `pt-BR`); a name that does not parse, or two files naming the same
// language, fail the build.
// Embeds every `vendor/plugins/packages/*.tar.gz` as `(file name, bytes)` in `OUT_DIR/packages.rs`,
// sorted by name; `scripts/vendor-plugins.sh` puts them there.
use std::{env, fs, path::PathBuf};
use unic_langid::LanguageIdentifier;

fn main() {
    println!("cargo:rerun-if-changed=../app-swift/Cargo.toml");
    let manifest = fs::read_to_string("../app-swift/Cargo.toml").expect("app version manifest");
    let version = manifest
        .lines()
        .find_map(|line| line.strip_prefix("version = "))
        .expect("app version")
        .trim_matches('"');
    println!("cargo:rustc-env=ROKAN_VERSION={version}");
    println!("cargo:rerun-if-changed=locales");
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let dir = root.join("locales");
    let mut locales: Vec<(String, String)> = fs::read_dir(&dir)
        .expect("read locales")
        .map(|entry| entry.expect("read locales entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ftl"))
        .map(|path| {
            let stem = path.file_stem().expect("locale file name").to_string_lossy();
            let tag = stem
                .parse::<LanguageIdentifier>()
                .unwrap_or_else(|_| panic!("{}: file name is not a language tag", path.display()))
                .to_string();
            (tag, path.display().to_string())
        })
        .collect();
    locales.sort();
    if let Some(pair) = locales.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        panic!("{} and {} are the same language {}", pair[0].1, pair[1].1, pair[0].0);
    }
    let entries: String = locales.iter().map(|(tag, path)| format!("    ({tag:?}, include_str!({path:?})),\n")).collect();
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("locales.rs"), format!("const LOCALES: &[(&str, &str)] = &[\n{entries}];\n")).expect("write locales.rs");

    println!("cargo:rerun-if-changed=../../vendor/plugins/packages");
    let mut packages: Vec<PathBuf> = fs::read_dir(root.join("../../vendor/plugins/packages"))
        .expect("read plugin packages")
        .map(|entry| entry.expect("read plugin packages entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "gz"))
        .collect();
    packages.sort();
    let entries: String = packages
        .iter()
        .map(|path| {
            let name = path.file_name().expect("package file name").to_string_lossy();
            format!("    ({name:?}, include_bytes!({:?})),\n", path.display().to_string())
        })
        .collect();
    fs::write(out.join("packages.rs"), format!("const PACKAGES: &[(&str, &[u8])] = &[\n{entries}];\n")).expect("write packages.rs");
}
