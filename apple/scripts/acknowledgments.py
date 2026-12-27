#!/usr/bin/python3
# Write the third-party notices of the Mac app, or of the desktop app for `windows` or `linux`, to stdout. Cargo metadata
# unifies workspace features, so use cargo tree to select normal dependencies for each set of release targets.
# russh shares a repository license. Several registry packages omit license files:
# use CC0 from bip39, the Apache option for dual-licensed crates and the SPDX MPL text
# for UniFFI. kem ships only the Apache header. Sparkle's binary distribution also includes notices for its dependencies.
# qrcodegen puts its notice in lib.rs. taffy and seahash ship only Cargo
# attribution, so pair it with the MIT terms also shipped by vte.
# rquickjs-core and rquickjs-sys share the LICENSE of rquickjs, from the same repository and version; rquickjs-sys
# also carries QuickJS-NG's own licence for the C sources it builds. Crates vendored under vendor/ (rokan-plugin-core)
# are path packages with their repository's LICENSE one level up, and are listed like registry crates.
# An older harfrust and two parts of zed-xim take the LICENSE of a crate from the same repository.
# onig_sys carries Oniguruma's own licence for the C sources it builds. two-face bundles syntax definitions of others, whose
# notices it only has as data: the file is what two_face::acknowledgement::listing().for_syntaxes() of that version says.
# The disposable Windows fixture ships agent placeholders and omits crates/agent.
# Three runtimes are linked in without being a crate: Rust's standard library everywhere, the musl of the Rust toolchain
# in the Linux agents and the MinGW-w64 startup code and libraries in the Windows agent. An upgrade of Rust can bring
# another musl, one of the MinGW-w64 package another runtime. The GCC and LLVM parts among them carry exceptions that ask for no notice.
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

os.chdir(Path(__file__).resolve().parents[2])
licenses = Path("apple/scripts/licenses")
system = sys.argv[1] if len(sys.argv) > 1 else "mac"
tool = [] if system != "mac" else [shutil.which("mise") or "/opt/homebrew/bin/mise", "exec", "--"]
packages = {}
shipped = set()


def collect(manifest, targets, roots):
    def cargo(command, *args):
        return subprocess.check_output([*tool, "cargo", command, "--locked", "--manifest-path", manifest, *args], encoding="utf-8")

    metadata = json.loads(cargo("metadata", "--format-version=1", *[f"--filter-platform={t}" for t in targets]))
    packages.update({(p["name"], p["version"]): p for p in metadata["packages"]})
    tree = cargo("tree", "--prefix=none", "--edges=normal",
                 *[f"--target={t}" for t in targets], *[f"--package={p}" for p in roots])
    for line in tree.splitlines():
        if line:
            name, version, *_ = line.split()
            shipped.add((name, version.removeprefix("v")))


mac = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
agents = ["aarch64-unknown-linux-musl", "x86_64-unknown-linux-musl", "x86_64-pc-windows-gnu"]
desktop = {
    "windows": (["x86_64-pc-windows-msvc"], ["rokan-desktop", "rokan-setup"]),
    "linux": (["aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu"], ["rokan-desktop"]),
}
if system == "mac":
    collect("Cargo.toml", mac, ["rokan-app-swift", "rokan-cli", "rokan-agent"])
    collect("Cargo.toml", agents, ["rokan-agent"])
else:
    targets, roots = desktop[system]
    collect("desktop/Cargo.toml", targets, roots)
    collect("Cargo.toml", targets, ["rokan-cli"])
    if Path("crates/agent").is_dir():
        collect("Cargo.toml", mac + agents, ["rokan-agent"])

vendored = Path("vendor").resolve()
cc0 = next(Path(p["manifest_path"]).with_name("LICENSE") for p in packages.values() if p["name"] == "bip39")
apache = Path("crates/term/LICENSE-APACHE")
texts = {}


def entry(name, version, license_id, repository, files):
    refs = []
    for path in files:
        text = (path.read_text(encoding="utf-8") if isinstance(path, Path) else path).strip()
        refs.append(texts.setdefault(text, len(texts) + 1))
    print(f"{name} {version} | {license_id} | {repository} |", *[f"[{n}]" for n in refs])


print("Third-party software\n")
for name, version in sorted(shipped):
    package = packages[name, version]
    directory = Path(package["manifest_path"]).parent
    if not package["source"] and name.startswith("rokan-") and not directory.is_relative_to(vendored):
        continue
    license_id = package["license"]
    repository = package["repository"]
    if package["source"] and package["source"].startswith("git+"):
        repository = package["source"][4:].split("?")[0]
    files = sorted(p for p in directory.iterdir() if p.is_file() and p.name.upper().startswith(("LICENSE", "UNLICENSE")))
    if not files:
        if name in ("russh", "russh-cryptovec", "russh-util", "pageant") and (directory.parent / "LICENSE.txt").exists():
            files = [directory.parent / "LICENSE.txt"]
        elif name in ("rquickjs-core", "rquickjs-sys") and ("rquickjs", version) in packages:
            files = [Path(packages["rquickjs", version]["manifest_path"]).with_name("LICENSE")]
        elif directory.is_relative_to(vendored) and (directory.parent / "LICENSE").exists():
            files = [directory.parent / "LICENSE"]
        elif license_id == "MPL-2.0":
            files = [licenses / "MPL-2.0.txt"]
        elif license_id == "CC0-1.0":
            files = [cc0]
        elif name in ("harfrust", "zed-xim-ctext", "zed-xim-parser"):
            siblings = [Path(p["manifest_path"]).with_name("LICENSE") for p in packages.values() if p["repository"] == repository]
            files = [next(path for path in siblings if path.exists())]
        elif name == "qrcodegen":
            files = [(directory / "src/lib.rs").read_text(encoding="utf-8").split("*/", 1)[0] + "*/"]
        elif name in ("taffy", "seahash"):
            mit = Path("crates/vte/LICENSE-MIT").read_text(encoding="utf-8").split("\n", 1)[1]
            files = ["Authors: " + ", ".join(package["authors"]) + "\n" + mit]
        elif "Apache-2.0" in license_id and " AND " not in license_id:
            files = [apache]
        else:
            raise SystemExit(f"Missing license for {name} {version}")
    if name == "kem":
        files.append(apache)
    if name == "rquickjs-sys":
        files.append(directory / "quickjs/LICENSE")
    if name == "onig_sys":
        files.append(directory / "oniguruma/COPYING")
    if name == "two-face":
        files.append(licenses / f"two-face-{version}.txt")
    for pattern in ("COPYING*", "COPYRIGHT*", "NOTICE*"):
        files.extend(sorted(directory.glob(pattern)))
    entry(name, version, license_id, repository, files)

entry("alacritty_terminal", "0.26.0", "Apache-2.0", "https://github.com/alacritty/alacritty", [apache])
entry("vte", "0.15.0", "Apache-2.0 OR MIT", "https://github.com/alacritty/vte", sorted(Path("crates/vte").glob("LICENSE*")))
if system == "mac":
    entry("Sparkle", "2.10.1", "MIT", "https://github.com/sparkle-project/Sparkle", [licenses / "Sparkle-2.10.1.txt"])
entry("Simple Icons", "16.40.0", "CC0-1.0", "https://github.com/simple-icons/simple-icons", [cc0])
entry("Phosphor Icons", "2.1.5", "MIT", "https://github.com/phosphor-icons/core", [licenses / "Phosphor-2.1.5.txt"])
entry("JetBrains Mono", "2.304", "OFL-1.1", "https://github.com/JetBrains/JetBrainsMono", [Path("apple/RokanKit/Sources/RokanTerminal/Fonts/OFL.txt")])
rust = re.search(r'^channel = "(.+)"', Path("rust-toolchain.toml").read_text(encoding="utf-8"), re.M)[1]
entry("Rust standard library", rust, "MIT OR Apache-2.0", "https://github.com/rust-lang/rust", [apache])
entry("musl", "1.2.5", "MIT", "https://musl.libc.org", [licenses / "musl-1.2.5.txt"])
entry("MinGW-w64 runtime", "14", "ZPL-2.1 AND others", "https://www.mingw-w64.org", [licenses / "MinGW-w64-runtime.txt"])

print("\nLicense texts and notices")
for text, number in texts.items():
    print(f"\n[{number}]\n{text}")
