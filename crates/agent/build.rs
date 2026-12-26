//! Icon and version information of the agent for Windows. Task Manager and notifications show its FileDescription.
//! agent.ico holds the 16, 20, 24, 32 and 48 pixel images of desktop/res/rokan.ico, whose other sizes would double the
//! size of the program. MinGW's windres compiles the resource. The other systems link nothing here.

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn main() {
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    println!("cargo:rerun-if-changed=res");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env!("CARGO_PKG_VERSION");
    let (source, object) = (out.join("agent.rc"), out.join("agent.o"));
    let resource = format!(include_str!("res/agent.rc"), version = version, numbers = version.replace('.', ","));
    fs::write(&source, resource).unwrap();
    let status = Command::new("x86_64-w64-mingw32-windres").arg(&source).arg(&object).status();
    let status = status.expect("x86_64-w64-mingw32-windres of MinGW builds the agent's resources");
    assert!(status.success(), "windres: {status}");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
