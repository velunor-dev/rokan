//! Updates of the one-line install, and the notice of a new version for the system packages. The download is unpacked
//! beside the installed versions, in `.update`, and the package's own `setup.sh install` moves it into place and points
//! `current` at it: until that last step the old version is the one that opens. An interrupted update leaves only
//! `.update` and perhaps a version that nothing opens, which the next update replaces.
//! Older versions are removed on the first check, a minute after the start, when the Rokan that started this one has
//! ended. Only the version `current` names removes anything, and only while no other Rokan runs from here, as each
//! needs its own `agents`. A newer version stays: setup.sh may be about to switch to it. `.install.*` is where the
//! one-line install downloads to; one that has not changed for a day was left by an install that was killed.
//! setup.sh syncs the files to disk before it switches.
//! An update can wait for a long time until Rokan quits, and the one-line install may have put a newer version there by
//! then. So it is not installed over a newer `current`; the restart opens `current` either way. The same version is
//! installed again, as setup.sh may have been stopped after the switch, with the menu entry still to write.
use super::*;
use crate::os::installation::{Installation, data_home, installation};
use rokan_update::Version;
use source::Source;
use std::{fs, io, os::unix::process::CommandExt, process::Command};

const STAGING: &str = ".update";
const APP: &str = "rokan-desktop";
const DAY: Duration = Duration::from_secs(86_400);

struct Linux {
    source: Source,
    installation: Installation,
    downloads: PathBuf,
}

pub(super) fn installed() -> Result<Arc<dyn Backend>, &'static str> {
    use rokan_app::update::update_reason;
    let source = Source::embedded().ok_or(update_reason(false, false))?;
    let installation = installation();
    if installation == Installation::Portable {
        return Err(update_reason(true, false));
    }
    let data = data_home().join(if cfg!(debug_assertions) { "rokan-dev" } else { "rokan" });
    Ok(Arc::new(Linux {
        source,
        installation,
        downloads: data.join("updates"),
    }))
}

impl Backend for Linux {
    fn check(&self) -> Result<Option<FeedItem>, UpdateError> {
        if let Installation::User(version) = &self.installation {
            remove_old_versions(version, &other_programs());
        }
        let libc = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
        self.source.latest(libc.to_str().map_err(|_| UpdateError::Version)?)
    }

    fn download(&self, item: &FeedItem, progress: &dyn Fn(u64, u64)) -> Result<PathBuf, UpdateError> {
        let Installation::User(version) = &self.installation else {
            return Err(UpdateError::File);
        };
        let package = self.source.fetch(item, &self.downloads, progress)?;
        let staging = version.with_file_name(STAGING);
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir(&staging)?;
        run(Command::new("tar").arg("-xzf").arg(package).arg("-C").arg(&staging)).inspect_err(|_| {
            let _ = fs::remove_dir_all(&staging);
        })?;
        Ok(staging.join(format!("rokan-{}", item.version)))
    }

    fn install(&self, path: &Path, relaunch: bool) -> io::Result<()> {
        let Installation::User(version) = &self.installation else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let current = version.with_file_name("current");
        if current.canonicalize().ok().and_then(|dir| number(&dir)) <= number(path) {
            run(Command::new(path.join("setup.sh")).arg("install"))?;
        }
        if relaunch {
            reopen(std::process::id(), &current.join(APP))?;
        }
        Ok(())
    }

    fn command(&self) -> Option<&str> {
        match &self.installation {
            Installation::Package(command) => Some(command),
            _ => None,
        }
    }
}

/// The version a directory is named after, installed or unpacked.
fn number(dir: &Path) -> Option<Version> {
    let name = dir.file_name()?.to_str()?;
    name.strip_prefix("rokan-").unwrap_or(name).parse().ok()
}

/// The new Rokan would only hand its arguments to this one if it started before this one ends.
fn reopen(pid: u32, app: &Path) -> io::Result<()> {
    Command::new("sh")
        .args(["-c", r#"while kill -0 "$0" 2>/dev/null; do sleep 0.1; done; exec "$1""#, &pid.to_string()])
        .arg(app)
        .process_group(0)
        .spawn()?;
    Ok(())
}

/// Fails with what the command wrote to standard error.
fn run(command: &mut Command) -> io::Result<()> {
    let done = command.output()?;
    if done.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    Err(io::Error::other(match said.trim() {
        "" => done.status.to_string(),
        said => said.to_owned(),
    }))
}

fn other_programs() -> Vec<PathBuf> {
    let me = std::process::id();
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|process| {
            process
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
                .is_some_and(|pid: u32| pid != me)
        })
        .filter_map(|process| fs::read_link(process.path().join("exe")).ok())
        .collect()
}

fn remove_old_versions(version: &Path, others: &[PathBuf]) {
    let root = version.parent().unwrap();
    let current = root.join("current").canonicalize().is_ok_and(|current| current == version);
    if !current || others.iter().any(|exe| exe.starts_with(root) && exe.ends_with(APP)) {
        return;
    }
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        let age = || entry.metadata().ok()?.modified().ok()?.elapsed().ok();
        let abandoned = entry.file_name().as_encoded_bytes().starts_with(b".install.") && age().is_some_and(|age| age > DAY);
        if abandoned || path.ends_with(STAGING) || number(&path).is_some_and(|old| Some(old) < number(version)) {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::poll_until,
        update::tests::{keys, reply, serve},
    };
    use std::os::unix::fs::{PermissionsExt, symlink};

    const NEW: &str = "9.0.0";

    struct Place(PathBuf);

    impl Place {
        /// The running version is the one `newest` compares with.
        fn new(name: &str) -> Self {
            let place = Self(std::env::temp_dir().join(format!("rokan 更新 {name} {}", std::process::id())));
            place.version(VERSION);
            symlink(VERSION, place.root().join("current")).unwrap();
            place
        }

        fn root(&self) -> PathBuf {
            self.0.join("share/rokan-app")
        }

        fn version(&self, version: &str) -> PathBuf {
            let dir = self.root().join(version);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(APP), format!("echo {version}")).unwrap();
            dir
        }

        fn linux(&self, key: &str, base: &str) -> Linux {
            Linux {
                source: Source::new(key, &format!("{base}/feed"), true).unwrap(),
                installation: Installation::User(self.root().join(VERSION).canonicalize().unwrap()),
                downloads: self.0.join("share/rokan/updates"),
            }
        }

        fn opens(&self) -> String {
            let said = Command::new("sh").arg(self.root().join("current").join(APP)).output().unwrap();
            String::from_utf8(said.stdout).unwrap().trim().into()
        }

        fn names(&self, dir: &str) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(self.0.join(dir))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// `stops` run before the move, between it and the switch, and after both.
    fn package(place: &Place, stops: [&str; 3]) -> Vec<u8> {
        let [before, between, after] = stops;
        let setup = format!(
            r#"#!/bin/sh
set -e
[ "$1" = install ]
here=$(cd "$(dirname "$0")" && pwd)
root=${{here%/.update/*}}
version=${{here##*/rokan-}}
{before}
rm -rf "$root/$version"
mv "$here" "$root/$version"
{between}
ln -sfn "$version" "$root/.current"
mv -T "$root/.current" "$root/current"
{after}
"#
        );
        let dir = place.0.join("made/rokan-9.0.0");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(APP), "echo 9.0.0").unwrap();
        fs::write(dir.join("setup.sh"), setup).unwrap();
        fs::set_permissions(dir.join("setup.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        let made = Command::new("tar")
            .arg("-C")
            .arg(place.0.join("made"))
            .args(["-czf", "-", "rokan-9.0.0"])
            .output()
            .unwrap();
        assert!(made.status.success());
        made.stdout
    }

    fn item(seed: &[u8; 32], base: &str, package: &[u8]) -> FeedItem {
        let (signature, _) = rokan_update::sign_file(seed, package)
            .split_once("\" ")
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .unwrap();
        let signature = signature.strip_prefix("sparkle:edSignature=\"").unwrap();
        FeedItem {
            version: NEW.parse().unwrap(),
            os: None,
            url: format!("{base}/Rokan-9.0.0-linux.tar.gz"),
            length: package.len() as u64,
            signature: base64::Engine::decode(&base64::prelude::BASE64_STANDARD, signature)
                .unwrap()
                .try_into()
                .unwrap(),
            minimum_system: None,
            notes: vec![],
            published: None,
        }
    }

    #[test]
    fn an_update_installs_the_package_of_this_architecture() {
        let place = Place::new("whole");
        let (seed, key) = keys();
        let arch = std::env::consts::ARCH;
        let package = package(&place, [""; 3]);
        let other = if arch == "x86_64" { "aarch64" } else { "x86_64" };
        let (base, server) = serve(|base| {
            let items: String = [(other, &b"wrong"[..]), (arch, &package)]
                .map(|(arch, bytes)| {
                    format!(
                        r#"<item><version>{NEW}</version><minimumSystemVersion>2.35</minimumSystemVersion>
                        <enclosure url="{base}/Rokan-{NEW}-linux-{arch}.tar.gz" sparkle:os="linux-{arch}" {}/></item>"#,
                        rokan_update::sign_file(&seed, bytes)
                    )
                })
                .concat();
            let feed = format!(r#"<rss xmlns:sparkle="s"><channel>{items}</channel></rss>"#);
            vec![reply(&rokan_update::sign_feed(&seed, feed.as_bytes())), reply(&package)]
        });
        let linux = place.linux(&key, &base);
        fs::create_dir_all(&linux.downloads).unwrap();
        fs::write(linux.downloads.join("Rokan-0.0.9-linux-x86_64.tar.gz"), "old").unwrap();
        let item = linux.check().unwrap().unwrap();
        let path = linux.download(&item, &|_, _| {}).unwrap();
        server.join().unwrap();
        assert_eq!(place.names("share/rokan/updates"), [format!("Rokan-{NEW}-linux-{arch}.tar.gz")]);
        assert_eq!(place.opens(), VERSION);
        linux.install(&path, false).unwrap();
        assert_eq!(place.opens(), NEW);
    }

    #[test]
    fn a_bad_download_changes_nothing() {
        let place = Place::new("bad");
        let (seed, key) = keys();
        let package = package(&place, [""; 3]);
        let whole = reply(&package);
        let half = whole[..whole.len() - package.len() / 2].to_vec();
        let (base, server) = serve(|_| vec![whole.clone(), whole.clone(), whole.clone(), half, whole.clone()]);
        let linux = place.linux(&key, &base);
        let good = item(&seed, &base, &package);
        let mut unsigned = good.clone();
        unsigned.signature[0] ^= 1;
        let sized = |length| FeedItem { length, ..good.clone() };
        for (item, error) in [
            (&unsigned, UpdateError::Signature),
            (&sized(good.length - 1), UpdateError::Length),
            (&sized(good.length + 1), UpdateError::Length),
            (&good, UpdateError::Network),
        ] {
            assert_eq!(linux.download(item, &|_, _| {}), Err(error));
            assert_eq!(place.names("share/rokan-app"), [VERSION, "current"]);
            assert!(place.names("share/rokan/updates").is_empty());
        }
        linux.download(&good, &|_, _| {}).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn an_interrupted_update_leaves_a_version_that_opens_and_can_be_repeated() {
        let (seed, key) = keys();
        let stop = "kill -9 $$";
        for (name, stops, opens) in [
            ("unpacking", None, VERSION),
            ("before", Some([stop, "", ""]), VERSION),
            ("between", Some(["", stop, ""]), VERSION),
            ("after", Some(["", "", stop]), NEW),
            ("refused", Some(["exit 1", "", ""]), VERSION),
        ] {
            let place = Place::new(name);
            let (broken, good) = (
                package(&place, stops.unwrap_or_default()),
                package(&place, ["", "", "touch \"$root/finished\""]),
            );
            let (base, server) = serve(|_| match stops {
                Some(_) => vec![reply(&broken), reply(&good)],
                None => vec![reply(&good)],
            });
            let linux = place.linux(&key, &base);
            if stops.is_some() {
                let path = linux.download(&item(&seed, &base, &broken), &|_, _| {}).unwrap();
                assert!(linux.install(&path, true).is_err(), "{name}");
            } else {
                let staged = place.root().join(STAGING).join("rokan-9.0.0");
                fs::create_dir_all(&staged).unwrap();
                fs::write(staged.join(APP), "ec").unwrap();
                fs::create_dir_all(&linux.downloads).unwrap();
                fs::write(linux.downloads.join("Rokan-9.0.0-linux.tar.gz.part"), "half").unwrap();
            }
            assert_eq!(place.opens(), opens, "{name}");
            let path = linux.download(&item(&seed, &base, &good), &|_, _| {}).unwrap();
            server.join().unwrap();
            linux.install(&path, false).unwrap();
            assert_eq!(place.opens(), NEW, "{name}");
            assert!(place.root().join("finished").exists(), "{name}");
        }
    }

    #[test]
    fn a_waiting_update_does_not_replace_a_newer_version() {
        let (seed, key) = keys();
        let place = Place::new("newer");
        let package = package(&place, ["echo refused >&2; exit 1", "", ""]);
        let (base, server) = serve(|_| vec![reply(&package)]);
        let linux = place.linux(&key, &base);
        let path = linux.download(&item(&seed, &base, &package), &|_, _| {}).unwrap();
        server.join().unwrap();
        assert_eq!(linux.install(&path, false).unwrap_err().to_string(), "refused");
        for (current, runs) in [("8.9.9", true), (NEW, true), ("9.0.1", false)] {
            place.version(current);
            fs::remove_file(place.root().join("current")).unwrap();
            symlink(current, place.root().join("current")).unwrap();
            assert_eq!(linux.install(&path, false).is_err(), runs, "{current}");
            assert_eq!(place.opens(), current);
        }
    }

    #[test]
    fn a_damaged_package_leaves_the_old_version() {
        let place = Place::new("damaged");
        let (seed, key) = keys();
        let mut package = package(&place, [""; 3]);
        package.truncate(package.len() / 2);
        let (base, server) = serve(|_| vec![reply(&package)]);
        let linux = place.linux(&key, &base);
        assert_eq!(linux.download(&item(&seed, &base, &package), &|_, _| {}), Err(UpdateError::File));
        server.join().unwrap();
        assert_eq!(place.opens(), VERSION);
        assert_eq!(place.names("share/rokan-app"), [VERSION, "current"]);
    }

    #[test]
    fn only_the_current_version_removes_older_ones_and_only_alone() {
        let place = Place::new("old");
        let root = place.root().canonicalize().unwrap();
        for version in ["0.0.9", "0.0.10", "0.9.0", ".update", ".install.new", ".install.old", "notes"] {
            place.version(version);
        }
        let killed = fs::File::open(root.join(".install.old")).unwrap();
        killed.set_modified(std::time::SystemTime::now() - DAY - Duration::from_secs(60)).unwrap();
        let mine = root.join(VERSION);
        let all = [
            ".install.new",
            ".install.old",
            ".update",
            "0.0.10",
            "0.0.9",
            VERSION,
            "0.9.0",
            "current",
            "notes",
        ];
        remove_old_versions(&mine, &[root.join("0.0.9").join(APP)]);
        remove_old_versions(&root.join("0.9.0"), &[]);
        assert_eq!(place.names("share/rokan-app"), all);

        let app = root.join("0.0.9").join(APP);
        assert!(
            Command::new("cp")
                .args(["--remove-destination".as_ref(), "/bin/sleep".as_ref(), app.as_os_str()])
                .status()
                .unwrap()
                .success()
        );
        let mut old = Command::new(&app).arg("60").spawn().unwrap();
        poll_until(|| other_programs().contains(&app));
        remove_old_versions(&mine, &other_programs());
        assert_eq!(place.names("share/rokan-app"), all);
        old.kill().unwrap();
        old.wait().unwrap();
        remove_old_versions(
            &mine,
            &[other_programs(), vec![root.join("0.0.9/rokan"), "/opt/rokan/rokan-desktop".into()]].concat(),
        );
        assert_eq!(place.names("share/rokan-app"), [".install.new", VERSION, "0.9.0", "current", "notes"]);
    }

    #[test]
    fn the_new_version_opens_once_this_one_has_ended() {
        let place = Place::new("reopen");
        let app = place.root().join("current").join(APP);
        fs::write(&app, "#!/bin/sh\necho > \"$0.opened\"").unwrap();
        fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
        let mut old = Command::new("sleep").arg("60").spawn().unwrap();
        reopen(old.id(), &app).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let opened = app.with_file_name("rokan-desktop.opened");
        assert!(!opened.exists());
        old.kill().unwrap();
        old.wait().unwrap();
        poll_until(|| opened.exists());
    }
}
