//! Expand folder transfers and recursively remove remote trees.
//!
//! Both listings use slash-separated relative paths in component order, parents
//! first. Skipped names count toward the limit. Run local_tree on a blocking thread.
//! On Windows a drive is never removed (see path.rs).
//! Reject trailing remote separators so lstat cannot follow a directory link.
//! For deletion, never trust listing metadata alone to authorize descent. Recheck
//! each directory and refuse unaddressable children before removing anything there.
//! Process subdirectories first to spare ancestor files on failure. No rollback.
//! shortcut: a directory swapped for a symbolic link after its `lstat` is entered by the
//! following requests (SFTP v3 has no `openat`), so a tree others can write can redirect the
//! delete; upgrade when a server extension offers handle-relative removal.

use std::path::{Path, PathBuf};

use rokan_ssh::sftp::{Kind, Sftp, SftpError};

use super::path::windows_writable;
use super::transfer::{FileError, local, split_remote};

#[cfg(not(test))]
const LIMIT: usize = 1_000_000;
#[cfg(test)]
const LIMIT: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeEntry {
    pub path: String,
    pub kind: Kind,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
    pub entries: Vec<TreeEntry>,
    pub skipped: Vec<String>,
}

impl Tree {
    fn len(&self) -> usize {
        self.entries.len() + self.skipped.len()
    }

    fn add(&mut self, dirs: &mut Vec<String>, parent: &str, name: &str, kind: Option<Kind>, size: u64) {
        let path = match parent.is_empty() {
            true => name.to_owned(),
            false => format!("{parent}/{name}"),
        };
        match kind {
            Some(Kind::Dir) => {
                dirs.push(path.clone());
                self.entries.push(TreeEntry {
                    path,
                    kind: Kind::Dir,
                    size: 0,
                });
            }
            Some(Kind::File) => self.entries.push(TreeEntry { path, kind: Kind::File, size }),
            _ => self.skipped.push(path),
        }
    }

    fn sorted(mut self) -> Tree {
        self.entries.sort_by(|a, b| a.path.split('/').cmp(b.path.split('/')));
        self.skipped.sort_by(|a, b| a.split('/').cmp(b.split('/')));
        self
    }
}

pub async fn remote_tree(sftp: &Sftp, root: &str) -> Result<Tree, FileError> {
    if root != "/" && split_remote(root).is_none() {
        return Err(FileError::Invalid("remote"));
    }
    if sftp.lstat(root).await?.kind != Kind::Dir {
        return Err(FileError::NotAFile);
    }
    let mut tree = Tree::default();
    let mut dirs = vec![String::new()];
    while let Some(parent) = dirs.pop() {
        for entry in sftp.list(&join(root, &parent), LIMIT - tree.len()).await? {
            let kind = entry.addressable.then_some(entry.meta.kind);
            tree.add(&mut dirs, &parent, &entry.name, kind, entry.meta.size.unwrap_or(0));
        }
    }
    Ok(tree.sorted())
}

pub fn local_tree(root: &Path) -> Result<Tree, FileError> {
    let root = root.components().collect::<PathBuf>();
    if !root.is_absolute() {
        return Err(FileError::Invalid("local"));
    }
    if !std::fs::symlink_metadata(&root).map_err(local)?.is_dir() {
        return Err(FileError::NotAFile);
    }
    let mut tree = Tree::default();
    let mut dirs = vec![String::new()];
    while let Some(parent) = dirs.pop() {
        for entry in std::fs::read_dir(root.join(&parent)).map_err(local)? {
            if tree.len() == LIMIT {
                return Err(FileError::TooMany);
            }
            let entry = entry.map_err(local)?;
            let name = entry.file_name();
            let kind = match entry.file_type().map_err(local)? {
                _ if name.to_str().is_none() => None,
                kind if kind.is_dir() => Some(Kind::Dir),
                kind if kind.is_file() => Some(Kind::File),
                _ => None,
            };
            let size = match kind {
                Some(Kind::File) => entry.metadata().map_err(local)?.len(),
                _ => 0,
            };
            tree.add(&mut dirs, &parent, &name.to_string_lossy(), kind, size);
        }
    }
    Ok(tree.sorted())
}

pub async fn remove_tree(sftp: &Sftp, path: &str, windows: bool) -> Result<(), FileError> {
    if split_remote(path).is_none() || windows && !windows_writable(path) {
        return Err(FileError::Invalid("remote"));
    }
    let mut stack: Vec<(String, Option<Vec<String>>)> = vec![(path.to_owned(), None)];
    while let Some((dir, files)) = stack.pop() {
        let Some(files) = files else {
            if sftp.lstat(&dir).await?.kind != Kind::Dir {
                sftp.remove(&dir).await?;
                continue;
            }
            let entries = sftp.list(&dir, LIMIT).await?;
            if let Some(entry) = entries.iter().find(|entry| !entry.addressable) {
                return Err(FileError::Remote(SftpError::Failure(format!("cannot address {:?} in {dir}", entry.name))));
            }
            let (dirs, files): (Vec<_>, Vec<_>) = entries.into_iter().partition(|entry| entry.meta.kind == Kind::Dir);
            stack.push((dir.clone(), Some(files.iter().map(|entry| join(&dir, &entry.name)).collect())));
            stack.extend(dirs.iter().map(|entry| (join(&dir, &entry.name), None)));
            continue;
        };
        for file in files {
            sftp.remove(&file).await?;
        }
        sftp.rmdir(&dir).await?;
    }
    Ok(())
}

fn join(dir: &str, name: &str) -> String {
    match name.is_empty() {
        true => dir.to_owned(),
        false => format!("{}/{name}", dir.trim_end_matches('/')),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::Path;

    use rokan_ssh::sftp::SftpError;
    use rokan_ssh_testkit::SftpConfig;

    use super::*;
    use crate::ssh::Mode;
    use crate::ssh::forward::tests::pattern;
    use crate::ssh::sftp::tests::served;

    fn build(root: &Path) {
        std::fs::create_dir_all(root.join("a/c")).unwrap();
        std::fs::write(root.join("a/b.txt"), pattern(3)).unwrap();
        std::fs::write(root.join("a/c/d.txt"), pattern(700)).unwrap();
        std::fs::write(root.join("z.txt"), pattern(42)).unwrap();
        symlink("a", root.join("link")).unwrap();
    }

    fn expected() -> Tree {
        let entry = |path: &str, kind, size| TreeEntry {
            path: path.to_owned(),
            kind,
            size,
        };
        Tree {
            entries: vec![
                entry("a", Kind::Dir, 0),
                entry("a/b.txt", Kind::File, 3),
                entry("a/c", Kind::Dir, 0),
                entry("a/c/d.txt", Kind::File, 700),
                entry("z.txt", Kind::File, 42),
            ],
            skipped: vec!["link".to_owned()],
        }
    }

    fn spread(root: &Path) {
        for i in 0..17 {
            let dir = root.join(if i % 2 == 0 { "d1" } else { "d2" });
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("f{i}")), pattern(i + 1)).unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remote_tree_lists_depth_first_without_entering_links() {
        let (env, root, path) = served(SftpConfig::new).await;
        build(&root.path().join("t"));
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert_eq!(remote_tree(&sftp, &format!("{path}/t")).await.unwrap(), expected());
    }

    #[test]
    fn local_tree_has_the_same_shape() {
        let root = tempfile::tempdir().unwrap();
        build(root.path());
        assert_eq!(local_tree(root.path()).unwrap(), expected());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_name_that_cannot_be_addressed_is_skipped() {
        let (env, root, path) = served(SftpConfig::new).await;
        build(&root.path().join("t"));
        env.server.sftp().extra_name(&format!("{path}/t/a"), b"x\xffy");
        env.server.sftp().extra_name(&format!("{path}/t/a"), b"../z.txt");
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        let tree = remote_tree(&sftp, &format!("{path}/t")).await.unwrap();
        assert_eq!(tree.entries, expected().entries);
        assert_eq!(tree.skipped, ["a/../z.txt", "a/x\u{fffd}y", "link"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_tree_past_the_limit_is_refused() {
        let (env, root, path) = served(SftpConfig::new).await;
        spread(&root.path().join("t"));
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert!(matches!(remote_tree(&sftp, &format!("{path}/t")).await, Err(FileError::TooMany)));
        let local = tempfile::tempdir().unwrap();
        spread(local.path());
        assert!(matches!(local_tree(local.path()), Err(FileError::TooMany)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tree_roots_must_be_absolute_directories() {
        let (env, root, path) = served(SftpConfig::new).await;
        build(&root.path().join("t"));
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert!(matches!(remote_tree(&sftp, "t").await, Err(FileError::Invalid(_))));
        assert!(matches!(remote_tree(&sftp, &format!("{path}/t/z.txt")).await, Err(FileError::NotAFile)));
        assert!(matches!(remote_tree(&sftp, &format!("{path}/t/link")).await, Err(FileError::NotAFile)));
        assert!(matches!(remote_tree(&sftp, &format!("{path}/t/link/")).await, Err(FileError::Invalid(_))));
        assert!(matches!(local_tree(Path::new("t")), Err(FileError::Invalid(_))));
        assert!(matches!(local_tree(&root.path().join("t/z.txt")), Err(FileError::NotAFile)));
        assert!(matches!(local_tree(&root.path().join("t/link")), Err(FileError::NotAFile)));
        assert!(matches!(local_tree(&root.path().join("t/link/")), Err(FileError::NotAFile)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_tree_deletes_children_first_and_only_unlinks_links() {
        let (env, root, path) = served(SftpConfig::new).await;
        let tree = root.path().join("t");
        build(&tree);
        std::fs::create_dir(root.path().join("outside")).unwrap();
        std::fs::write(root.path().join("outside/keep.txt"), pattern(5)).unwrap();
        symlink(root.path().join("outside"), tree.join("a/c/out")).unwrap();
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert!(matches!(
            remove_tree(&sftp, &format!("{path}/t/a/c/out/"), false).await,
            Err(FileError::Invalid(_))
        ));
        assert_eq!(std::fs::read(root.path().join("outside/keep.txt")).unwrap(), pattern(5));
        remove_tree(&sftp, &format!("{path}/t"), false).await.unwrap();
        assert!(std::fs::symlink_metadata(&tree).is_err());
        assert_eq!(std::fs::read(root.path().join("outside/keep.txt")).unwrap(), pattern(5));
        let ops = env.server.sftp().ops();
        assert_eq!(ops.last().unwrap(), &format!("rmdir {path}/t"));
        assert!(ops.iter().all(|op| !op.contains("/out/")), "{ops:?}");
        for (at, op) in ops.iter().enumerate() {
            if let Some(dir) = op.strip_prefix("opendir ") {
                assert_eq!(ops[at - 1], format!("lstat {dir}"), "{ops:?}");
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_tree_on_a_file_removes_it() {
        let (env, root, path) = served(SftpConfig::new).await;
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        remove_tree(&sftp, &format!("{path}/a"), false).await.unwrap();
        assert!(std::fs::symlink_metadata(root.path().join("a")).is_err());
        assert!(matches!(
            remove_tree(&sftp, &format!("{path}/a"), false).await,
            Err(FileError::Remote(SftpError::NotFound))
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_tree_refuses_a_relative_path() {
        let (env, root, _path) = served(SftpConfig::new).await;
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert!(matches!(remove_tree(&sftp, "a", false).await, Err(FileError::Invalid(_))));
        assert!(root.path().join("a").exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_tree_leaves_a_drive_alone() {
        let drive = |root| SftpConfig {
            mount: Some("/C:".into()),
            ..SftpConfig::new(root)
        };
        let (env, root, _) = served(drive).await;
        build(&root.path().join("t"));
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        for path in ["/C:", "/C:/t/../../C:"] {
            assert!(matches!(remove_tree(&sftp, path, true).await, Err(FileError::Invalid(_))), "{path}");
        }
        assert!(env.server.sftp().ops().is_empty());
        remove_tree(&sftp, "/C:/t/a", true).await.unwrap();
        assert!(!root.path().join("t/a").exists() && root.path().join("t/z.txt").exists());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn remove_tree_stops_at_a_name_it_cannot_address() {
        let (env, root, path) = served(SftpConfig::new).await;
        let tree = root.path().join("t");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("ok.txt"), pattern(4)).unwrap();
        std::fs::write(tree.join("sub/real.txt"), pattern(6)).unwrap();
        env.server.sftp().extra_name(&format!("{path}/t/sub"), b"../ok.txt");
        let sftp = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert!(matches!(
            remove_tree(&sftp, &format!("{path}/t"), false).await,
            Err(FileError::Remote(SftpError::Failure(_)))
        ));
        assert_eq!(std::fs::read(tree.join("sub/real.txt")).unwrap(), pattern(6));
        assert_eq!(std::fs::read(tree.join("ok.txt")).unwrap(), pattern(4));
        let ops = env.server.sftp().ops();
        assert!(ops.iter().all(|op| !op.contains("..")), "{ops:?}");
    }
}
