use super::*;
use crate::manage::{
    job::Output,
    repository::{RepoTarget, existing, publish, target},
};

#[test]
fn an_address_is_looked_for_in_the_files_of_others() {
    let dir = tempfile::tempdir().unwrap();
    let lists = dir.path().join("apt/sources.list.d");
    fs::create_dir_all(&lists).unwrap();
    let (own, other) = (lists.join("rokan-redis.list"), lists.join("custom.sources"));
    let find = || existing(dir.path(), true, Some(&own), |url| url == "https://packages.redis.io/deb").unwrap();
    fs::write(&own, "deb https://packages.redis.io/deb bookworm main").unwrap();
    assert_eq!(find(), None);
    fs::write(&other, "Types: deb\nURIs: https://packages.redis.io/deb").unwrap();
    assert_eq!(find(), Some(other));
}

#[test]
fn a_withdrawal_leaves_what_was_there_before() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let outputs = ["key", "pin", "list"].map(|name| (root.join(name), name.as_bytes().to_vec()));
    let [key, pin, list] = outputs.each_ref().map(|(path, _)| path);
    fs::write(key, "key").unwrap();
    let output = Output::default();
    let published = publish(&outputs, &output).unwrap();
    assert!(pin.exists() && list.exists());
    fs::write(pin, "changed").unwrap();
    published.withdraw(&output);
    assert!(key.exists() && pin.exists() && !list.exists());
    assert_eq!(output.since(0), "");
}

#[test]
fn targets() {
    assert_eq!(
        target("ID=ubuntu\nVERSION_CODENAME=noble", "x86_64"),
        Some(RepoTarget::Apt {
            distro: "ubuntu",
            codename: "noble".into()
        })
    );
    for id in ["rhel", "rocky", "almalinux", "centos", "ol"] {
        assert_eq!(
            target(&format!("ID={id}\nVERSION_ID=9.1"), "aarch64"),
            Some(RepoTarget::Dnf {
                major: "9".into(),
                arch: "aarch64".into()
            })
        );
    }
    assert_eq!(target("ID=debian\nVERSION_CODENAME=../../bad", "x86_64"), None);
}
