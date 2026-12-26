//! Import the supplied OpenSSH user config and its includes without loading system defaults.
//! Never execute directives. Match exec is unsupported and ProxyCommand is only reported.

mod eval;
mod options;
mod read;

use std::path::PathBuf;

pub use options::import;

pub struct SshEnv {
    pub home: PathBuf,
    pub local_user: String,
    pub config: PathBuf,
}

#[cfg(test)]
fn home(files: &[(&str, &str)]) -> (tempfile::TempDir, SshEnv) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        put(dir.path(), path, text.as_bytes());
    }
    let env = SshEnv {
        home: dir.path().to_owned(),
        local_user: "me".to_owned(),
        config: dir.path().join(".ssh/config"),
    };
    (dir, env)
}

#[cfg(test)]
fn put(home: &std::path::Path, path: &str, bytes: &[u8]) {
    let path = home.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}
