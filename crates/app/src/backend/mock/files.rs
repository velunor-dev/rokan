//! Per-connection fake remote trees and scripted local entries. Reject a mismatched route
//! before recording the open or consuming an injected failure. Link calls use the remote
//! generation independently of the backend lifecycle.
//!
//! shortcut: `stat` follows a link only as the last path component, so a path through a link is
//! `NotFound`, resolve every component when a test needs it.
//! shortcut: `stat` of a cyclic link never returns, bound the hops when a test needs it.
//! shortcut: `list` and `tree` have no entry limit and `tree` skips core's root check, add them
//! when a test needs it.
//! shortcut: invalid renames and removes succeed (a directory into its own subtree, of `/`, onto the
//! name of an entry that is not `addressable`), refuse them when a test needs it.
//! shortcut: a `fail_next` error is returned before a killed link's `Closed`, check the kill first
//! when a test needs it.

use super::*;

pub struct MockRemote {
    pub(super) connection: Uuid,
    state: Mutex<Remote>,
}

pub(super) struct Remote {
    home: String,
    pub(super) revision: u64,
    pub(super) generation: u64,
    ignore_modes: bool,
    lsetstat: bool,
    windows: bool,
    nodes: Vec<Node>,
}

struct Node {
    dir: String,
    entry: Entry,
    to: Option<String>,
}

impl MockRemote {
    fn new(connection: Uuid) -> Arc<MockRemote> {
        let remote = Arc::new(MockRemote {
            connection,
            state: Mutex::new(Remote {
                home: String::new(),
                revision: 0,
                generation: 0,
                ignore_modes: false,
                lsetstat: false,
                windows: false,
                nodes: Vec::new(),
            }),
        });
        remote.set_home("/home/mock");
        remote
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Remote> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_home(&self, path: &str) {
        let mut remote = self.lock();
        remote.home = path.to_owned();
        remote.put(path, bare(Kind::Dir), None);
    }

    pub fn set_route(&self, revision: u64) {
        self.lock().revision = revision;
    }

    pub fn ignore_modes(&self) {
        self.lock().ignore_modes = true;
    }

    pub fn lsetstat(&self) {
        self.lock().lsetstat = true;
    }

    pub fn windows(&self, on: bool) {
        self.lock().windows = on;
    }

    pub fn put_dir(&self, path: &str) {
        self.lock().put(path, bare(Kind::Dir), None);
    }

    pub fn put_file(&self, path: &str, size: u64, modified: u64, mode: u32) {
        let meta = Metadata {
            kind: Kind::File,
            size: Some(size),
            modified: Some(modified),
            mode: Some(mode),
            ids: None,
        };
        self.lock().put(path, meta, None);
    }

    pub fn put_link(&self, path: &str, to: &str) {
        self.lock().put(path, bare(Kind::Symlink), Some(to.to_owned()));
    }

    pub fn put_other(&self, path: &str) {
        self.lock().put(path, bare(Kind::Other), None);
    }

    pub fn put_raw(&self, dir: &str, entry: Entry) {
        self.lock().nodes.push(Node {
            dir: dir.to_owned(),
            entry,
            to: None,
        });
    }

    pub fn remove(&self, path: &str) {
        self.lock().remove(path, true).unwrap();
    }

    pub fn names(&self, dir: &str) -> Vec<String> {
        let mut names: Vec<_> = self
            .lock()
            .nodes
            .iter()
            .filter(|node| node.dir == dir)
            .map(|node| node.entry.name.clone())
            .collect();
        names.sort();
        names
    }

    pub fn kill(&self) {
        self.lock().generation += 1;
    }
}

pub(super) fn bare(kind: Kind) -> Metadata {
    Metadata {
        kind,
        size: None,
        modified: None,
        mode: None,
        ids: None,
    }
}

pub(super) fn split(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(0) => ("/", &path[1..]),
        Some(at) => (&path[..at], &path[at + 1..]),
        None => ("", path),
    }
}

pub(super) fn clean(base: &str, path: &str) -> String {
    let full = if path.starts_with('/') { path.to_owned() } else { format!("{base}/{path}") };
    let mut parts = Vec::new();
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

fn below(dir: &str, root: &str) -> bool {
    dir == root || dir.starts_with(&format!("{}/", root.trim_end_matches('/')))
}

impl Remote {
    fn put(&mut self, path: &str, meta: Metadata, to: Option<String>) {
        let path = clean("/", path);
        let (dir, name) = split(&path);
        if name.is_empty() {
            return;
        }
        if self.node(dir).is_none() {
            self.put(dir, bare(Kind::Dir), None);
        }
        self.nodes.retain(|node| node.dir != dir || node.entry.name != name);
        self.nodes.push(Node {
            dir: dir.to_owned(),
            entry: Entry {
                name: name.to_owned(),
                addressable: true,
                meta,
                owner: Some("root".into()),
            },
            to,
        });
    }

    pub(super) fn node(&self, path: &str) -> Option<(Metadata, Option<String>)> {
        if path == "/" {
            return Some((bare(Kind::Dir), None));
        }
        let (dir, name) = split(path);
        self.nodes
            .iter()
            .find(|node| node.dir == dir && node.entry.name == name && node.entry.addressable)
            .map(|node| (node.entry.meta.clone(), node.to.clone()))
    }

    fn lstat(&self, path: &str) -> Result<Metadata, SftpError> {
        self.node(path).map(|(meta, _)| meta).ok_or(SftpError::NotFound)
    }

    fn real(&self, path: &str) -> String {
        path.split('/').filter(|part| !part.is_empty()).fold("/".to_owned(), |dir, part| {
            let path = clean(&dir, part);
            match self.node(&path) {
                Some((_, Some(to))) => self.real(&clean(&dir, &to)),
                _ => path,
            }
        })
    }

    fn stat(&self, path: &str) -> Result<(String, Metadata), SftpError> {
        let mut path = path.to_owned();
        loop {
            match self.node(&path).ok_or(SftpError::NotFound)? {
                (_, Some(to)) => path = clean(split(&path).0, &to),
                (meta, None) => return Ok((path, meta)),
            }
        }
    }

    fn list(&self, dir: &str) -> Result<Vec<Entry>, SftpError> {
        let (dir, meta) = self.stat(dir)?;
        if meta.kind != Kind::Dir {
            return Err(SftpError::Failure("not a directory".into()));
        }
        Ok(self.nodes.iter().filter(|node| node.dir == dir).map(|node| node.entry.clone()).collect())
    }

    fn make_dir(&mut self, path: &str, mode: Option<u32>) -> Result<(), SftpError> {
        if self.node(path).is_some() {
            return Err(SftpError::Failure("exists".into()));
        }
        if self.lstat(split(path).0)?.kind != Kind::Dir {
            return Err(SftpError::NotFound);
        }
        self.put(path, Metadata { mode, ..bare(Kind::Dir) }, None);
        Ok(())
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), SftpError> {
        self.lstat(from)?;
        if self.node(to).is_some() {
            return Err(SftpError::Failure("exists".into()));
        }
        if self.lstat(split(to).0)?.kind != Kind::Dir {
            return Err(SftpError::NotFound);
        }
        let ((old_dir, old_name), (new_dir, new_name)) = (split(from), split(to));
        for node in &mut self.nodes {
            if node.dir == old_dir && node.entry.name == old_name && node.entry.addressable {
                node.dir = new_dir.to_owned();
                node.entry.name = new_name.to_owned();
            } else if below(&node.dir, from) {
                node.dir = format!("{to}{}", &node.dir[from.len()..]);
            }
        }
        Ok(())
    }

    fn set_mode(&mut self, path: &str, mode: u32) -> Result<bool, SftpError> {
        let path = match self.lsetstat {
            true if self.lstat(path)?.kind == Kind::Symlink => return Err(SftpError::Failure("Operation not supported".into())),
            true => path.to_owned(),
            false => self.stat(path)?.0,
        };
        let (dir, name) = split(&path);
        for node in &mut self.nodes {
            if !self.ignore_modes && node.dir == dir && node.entry.name == name && node.entry.addressable {
                node.entry.meta.mode = Some(mode);
            }
        }
        Ok(self.lsetstat)
    }

    fn remove(&mut self, path: &str, tree: bool) -> Result<(), SftpError> {
        let dir = self.lstat(path)?.kind == Kind::Dir;
        if dir && !tree {
            return Err(SftpError::Failure("is a directory".into()));
        }
        let (parent, name) = split(path);
        self.nodes
            .retain(|node| !(node.dir == parent && node.entry.name == name && node.entry.addressable) && !(dir && below(&node.dir, path)));
        Ok(())
    }

    fn tree(&self, root: &str) -> Result<Tree, FileError> {
        if self.lstat(root)?.kind != Kind::Dir {
            return Err(FileError::NotAFile);
        }
        let mut tree = Tree::default();
        for node in self.nodes.iter().filter(|node| below(&node.dir, root)) {
            let path = match node.dir[root.trim_end_matches('/').len()..].trim_start_matches('/') {
                "" => node.entry.name.clone(),
                dir => format!("{dir}/{}", node.entry.name),
            };
            match (node.entry.addressable, node.entry.meta.kind) {
                (true, Kind::Dir) => tree.entries.push(TreeEntry {
                    path,
                    kind: Kind::Dir,
                    size: 0,
                }),
                (true, Kind::File) => tree.entries.push(TreeEntry {
                    path,
                    kind: Kind::File,
                    size: node.entry.meta.size.unwrap_or(0),
                }),
                _ => tree.skipped.push(path),
            }
        }
        tree.entries.sort_by(|a, b| a.path.split('/').cmp(b.path.split('/')));
        tree.skipped.sort_by(|a, b| a.split('/').cmp(b.split('/')));
        Ok(tree)
    }
}

pub(super) struct MockFiles {
    pub(super) mock: Arc<MockBackend>,
    pub(super) remote: Arc<MockRemote>,
    pub(super) generation: u64,
    pub(super) route: Route,
}

pub(super) fn file_error(error: impl Into<FileError>) -> BackendError {
    BackendError::File(error.into())
}

pub(super) fn local_missing() -> BackendError {
    file_error(FileError::Local(std::io::ErrorKind::NotFound))
}

impl MockFiles {
    fn run<'a, T: Send + 'a>(
        &'a self,
        op: &'static str,
        detail: String,
        work: impl FnOnce(&mut Remote) -> BResult<T> + Send + 'a,
    ) -> BoxFuture<'a, BResult<T>> {
        self.mock.run_with(op, Some(detail), move |_| {
            let mut remote = self.remote.lock();
            if remote.generation != self.generation {
                return Err(file_error(SftpError::Closed));
            }
            work(&mut remote)
        })
    }

    fn at<'a, T: Send + 'a>(
        &'a self,
        op: &'static str,
        path: String,
        work: impl FnOnce(&mut Remote, &str) -> Result<T, SftpError> + Send + 'a,
    ) -> BoxFuture<'a, BResult<T>> {
        self.run(op, format!("{op} {path}"), move |remote| {
            let path = clean(&remote.home, &path);
            work(remote, &path).map_err(file_error)
        })
    }
}

impl FilesLink for MockFiles {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn windows(&self) -> bool {
        self.remote.lock().windows
    }

    fn home(&self) -> BoxFuture<'_, BResult<String>> {
        self.run(method::FILES_HOME, method::FILES_HOME.into(), |remote| Ok(remote.home.clone()))
    }

    fn resolve(&self, path: String) -> BoxFuture<'_, BResult<String>> {
        self.at(method::FILES_RESOLVE, path, |remote, path| Ok(remote.real(path)))
    }

    fn list(&self, dir: String) -> BoxFuture<'_, BResult<Vec<Entry>>> {
        self.at(method::FILES_LIST, dir, |remote, dir| remote.list(dir))
    }

    fn stat(&self, path: String) -> BoxFuture<'_, BResult<Metadata>> {
        self.at(method::FILES_STAT, path, |remote, path| remote.stat(path).map(|(_, meta)| meta))
    }

    fn lstat(&self, path: String) -> BoxFuture<'_, BResult<Metadata>> {
        self.at(method::FILES_LSTAT, path, |remote, path| remote.lstat(path))
    }

    fn make_dir(&self, path: String) -> BoxFuture<'_, BResult<()>> {
        self.at(method::FILES_MAKE_DIR, path, |remote, path| remote.make_dir(path, None))
    }

    fn make_private_dir(&self, path: String) -> BoxFuture<'_, BResult<()>> {
        self.at(method::FILES_MAKE_PRIVATE_DIR, path, |remote, path| {
            let mode = if remote.ignore_modes { 0o755 } else { 0o700 };
            remote.make_dir(path, Some(mode))
        })
    }

    fn rename(&self, from: String, to: String) -> BoxFuture<'_, BResult<()>> {
        self.run(method::FILES_RENAME, format!("{} {from} {to}", method::FILES_RENAME), move |remote| {
            let (from, to) = (clean(&remote.home, &from), clean(&remote.home, &to));
            remote.rename(&from, &to).map_err(file_error)
        })
    }

    fn set_mode(&self, path: String, mode: u32) -> BoxFuture<'_, BResult<bool>> {
        self.run(method::FILES_SET_MODE, format!("{} {path} {mode:o}", method::FILES_SET_MODE), move |remote| {
            let path = clean(&remote.home, &path);
            remote.set_mode(&path, mode).map_err(file_error)
        })
    }

    fn remove(&self, path: String, tree: bool) -> BoxFuture<'_, BResult<()>> {
        self.run(method::FILES_REMOVE, format!("{} {path} tree={tree}", method::FILES_REMOVE), move |remote| {
            let path = clean(&remote.home, &path);
            remote.remove(&path, tree).map_err(file_error)
        })
    }

    fn tree(&self, root: String) -> BoxFuture<'_, BResult<Tree>> {
        self.run(method::FILES_TREE, format!("{} {root}", method::FILES_TREE), move |remote| {
            let root = clean(&remote.home, &root);
            remote.tree(&root).map_err(file_error)
        })
    }
}

impl MockBackend {
    pub fn remote(&self, connection: Uuid) -> Arc<MockRemote> {
        self.lock().remote(connection)
    }

    pub fn set_local(&self, path: PathBuf, entry: LocalEntry) {
        self.lock().locals.insert(path, entry);
    }

    pub fn set_local_tree(&self, root: PathBuf, tree: Tree) {
        self.lock().local_trees.insert(root, tree);
    }

    pub fn local_dirs(&self) -> Vec<PathBuf> {
        self.lock().local_dirs.clone()
    }

    pub fn local_removed(&self) -> Vec<PathBuf> {
        self.lock().local_removed.clone()
    }
}

impl State {
    pub(super) fn remote(&mut self, connection: Uuid) -> Arc<MockRemote> {
        self.remotes.entry(connection).or_insert_with(|| MockRemote::new(connection)).clone()
    }
}
