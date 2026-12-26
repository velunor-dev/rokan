//! The systemctl of these tests writes down each call with what lay in place at that moment, and starts nothing. The
//! process is a thread behind the control socket that writes down what it is asked, with the revision on disk at that
//! moment, and answers what `answer` holds. After `once` that is the first line and, from then on, the rest.

use std::net::IpAddr;
use std::os::unix::net::{UnixListener, UnixStream};
use std::thread::JoinHandle;

use rokan_collect::tunnel::*;

use super::*;
use crate::manage::sites::apply::reservation;
use crate::manage::tunnel::{check, reached, tend, vacant};

pub(super) const UNIT: &str = "etc/systemd/system/rokan-tunnel.service";
pub(super) const HOME: &str = "var/lib/private/rokan-tunnel";

pub(super) struct Host {
    pub(super) f: Fixture,
    process: Option<JoinHandle<()>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        let root = self.f.dir.path();
        fs::remove_file(root.join("answer")).unwrap();
        let asked = UnixStream::connect(root.join("run/rokan-tunnel/control.sock")).and_then(|mut stream| stream.write_all(b"status\n"));
        let ended = self.process.take().unwrap().join();
        assert!(std::thread::panicking() || asked.is_ok() && ended.is_ok());
    }
}

pub(super) fn systemd(f: &Fixture) {
    for dir in ["etc/systemd/system", "run/systemd/system", "var/lib", "proc/net"] {
        fs::create_dir_all(f.dir.path().join(dir)).unwrap();
    }
    super::wireguard::routes(f, &[("eth0", "0.0.0.0", 0), ("eth0", "10.0.0.0", 24)]);
    fake(
        &f.dir,
        "systemctl",
        r#"cd "$PATH"
line="$*:"
for file in etc/systemd/system/rokan-tunnel.service var/lib/private/rokan-tunnel/key var/lib/private/rokan-tunnel/config.json etc/wireguard/rokan0.conf; do
  if [ -f "$file" ]; then line="$line ${file##*/}"; fi
done
echo "$line" >> args
[ ! -e slow ] || /bin/sleep 1
if [ "$1" = is-active ]; then
  [ -e state ] || { echo "no bus" >&2; exit 1; }
  read -r state < state; echo "$state"; [ "$state" = active ]; exit
fi
[ ! -e fail ] || { echo broken >&2; exit 1; }
case "$*" in
  "restart wg-quick@rokan0.service") [ ! -e fail-start ] || { echo "wg-quick failed" >&2; exit 1; }; echo 0x10d1 > sys/class/net/rokan0/flags
    /usr/bin/sed -n "s/^PreUp = nft '\\(.*\\)'$/\\1/p" etc/wireguard/rokan0.conf > table
    /usr/bin/sed -n "s/^PostUp = //p" etc/wireguard/rokan0.conf > hooks
    while read -r hook; do (eval "$hook") || { /bin/rm sys/class/net/rokan0/flags; exit 1; }; done < hooks ;;
  "disable --now wg-quick@rokan0.service") [ -e stays ] || /bin/rm -f sys/class/net/rokan0/flags ;;
  "reset-failed wg-quick@rokan0.service") echo "not loaded" >&2; exit 1 ;;
esac"#,
    );
}

impl Host {
    pub(super) fn new() -> Self {
        let f = Fixture::new();
        fs::create_dir_all(f.dir.path().join("run/rokan-tunnel")).unwrap();
        systemd(&f);
        let mut host = Self { f, process: None };
        host.answer(&status(crate::VERSION, 0));
        let root = host.f.dir.path().to_owned();
        let listener = UnixListener::bind(root.join("run/rokan-tunnel/control.sock")).unwrap();
        host.process = Some(std::thread::spawn(move || {
            while let Ok((mut stream, _)) = listener.accept() {
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let Ok(answer) = fs::read_to_string(root.join("answer")) else { return };
                if line != "status\n" {
                    let state = fs::read(root.join("data/tunnels/state.json")).unwrap();
                    let state: serde_json::Value = serde_json::from_slice(&state).unwrap();
                    let mut args = fs::OpenOptions::new().append(true).open(root.join("args")).unwrap();
                    writeln!(args, "{}: {}", line.trim_end(), state["revision"]).unwrap();
                }
                let once = answer.strip_prefix("once ").and_then(|answer| answer.split_once('\n'));
                if let Some((_, rest)) = once {
                    fs::write(root.join("answer"), rest).unwrap();
                }
                stream.write_all(once.map_or(answer.as_str(), |(first, _)| first).as_bytes()).unwrap();
            }
        }));
        host
    }

    pub(super) fn answer(&self, text: &str) {
        fs::write(self.f.dir.path().join("answer"), text).unwrap();
    }

    pub(super) fn refuse(&self, reason: &str) {
        self.answer(&format!("once error: {reason}\n{}", status(crate::VERSION, 0)));
    }

    pub(super) fn begin(&self) -> Result<(), ManageError> {
        *self.manager().tunnel_write.lock().unwrap() = false;
        tend(self.manager())
    }

    pub(super) fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.f.dir.path().join(path)).ok()
    }

    pub(super) fn log(&self) -> Vec<String> {
        let log = self.read("args").unwrap_or_default();
        let _ = fs::remove_file(self.f.dir.path().join("args"));
        log.lines().map(str::to_owned).collect()
    }

    pub(super) fn ask<T: serde::de::DeserializeOwned>(&self, request: &ManageRequest) -> Result<T, ManageError> {
        let encoded = request.encode().unwrap();
        let body = self.f.ask(encoded.name(), std::str::from_utf8(&encoded.body()).unwrap());
        match ManageReply::decode(&body).unwrap() {
            ManageReply::Data { data, .. } => Ok(data),
            ManageReply::Error(error) => Err(error),
        }
    }

    pub(super) fn state(&self, request: &ManageRequest) -> Result<TunnelState, ManageError> {
        let mut state: TunnelState = self.ask(request)?;
        assert!(crate::now() - std::mem::take(&mut state.now) < 30);
        Ok(state)
    }

    pub(super) fn list(&self) -> TunnelState {
        self.state(&ManageRequest::TunnelList).unwrap()
    }

    pub(super) fn revision(&self) -> u64 {
        self.list().revision
    }

    pub(super) fn apply(&self, revision: u64, peer: TunnelPeer) -> Result<TunnelState, ManageError> {
        let address = matches!(peer.kind, TunnelKind::WireGuard { .. }).then_some(super::wireguard::OWN);
        self.state(&ManageRequest::TunnelApply { revision, peer, address })
    }

    pub(super) fn remove(&self, revision: u64, key: PublicKey, rule: Option<u32>) -> Result<TunnelState, ManageError> {
        self.state(&ManageRequest::TunnelRemove { revision, key, rule })
    }

    pub(super) fn config(&self) -> Option<Config> {
        Some(serde_json::from_str(&self.read(&format!("{HOME}/config.json"))?).unwrap())
    }

    pub(super) fn manager(&self) -> &Manager {
        &self.f.server.manager
    }
}

pub(super) fn key(n: u8) -> PublicKey {
    PublicKey::from_raw(&[n; 32]).unwrap()
}

pub(super) fn rule(id: u32, protocol: Protocol, side: Side) -> TunnelRule {
    TunnelRule {
        id,
        protocol,
        side,
        opened: false,
        service: None,
    }
}

pub(super) fn entry(id: u32, port: u16) -> TunnelRule {
    rule(id, Protocol::Tcp, Side::Entry { port, source: None })
}

pub(super) fn exit(id: u32, address: Option<&str>) -> TunnelRule {
    let address = address.map(|address| address.parse().unwrap());
    rule(id, Protocol::Tcp, Side::Exit { address, port: 80 })
}

const DIRECT: TunnelKind = TunnelKind::Direct { transport: Transport::Quic };

pub(super) fn peer(n: u8, rules: Vec<TunnelRule>) -> TunnelPeer {
    TunnelPeer {
        key: key(n),
        host: Some(format!("host-{n}")),
        name: format!("Server {n}"),
        dial: Some("192.0.2.1:23456".into()),
        kind: DIRECT,
        opened: None,
        rules,
    }
}

const FAULTS: ListenFaults = ListenFaults {
    tcp: None,
    quic: Some(ListenFault::PortInUse),
};

pub(super) fn status(version: &str, active: u32) -> String {
    let rule = RuleStatus {
        id: 1,
        active,
        refused: 0,
        received: 5,
        sent: 6,
        fault: None,
    };
    let peer = PeerStatus {
        key: key(1),
        link: LinkState::Up,
        down: None,
        handshake: Some(7),
        rtt: Some(800),
        rules: vec![rule],
        traffic: None,
    };
    let status = Status {
        version: version.into(),
        since: 1,
        listen: FAULTS,
        refused: 0,
        peers: vec![peer],
    };
    serde_json::to_string(&status).unwrap()
}

#[test]
fn an_offer_stays_the_same() {
    let host = Host::new();
    assert_eq!(
        host.list(),
        TunnelState {
            revision: 0,
            now: 0,
            key: None,
            port: None,
            listen: ListenFaults::default(),
            wireguard: None,
            tunnels: vec![]
        }
    );
    let offer: TunnelOffer = host.ask(&ManageRequest::TunnelPrepare { peer: None }).unwrap();
    assert!((20000..60000).contains(&offer.port));
    assert_eq!(host.ask::<TunnelOffer>(&ManageRequest::TunnelPrepare { peer: None }).unwrap(), offer);
    assert_eq!((offer.wireguard.support, offer.wireguard.port), (WireGuardSupport::Kernel, None));
    let state = host.list();
    assert_eq!((state.revision, state.key, state.port), (0, Some(offer.key), Some(offer.port)));
    for file in ["key", "state.json"] {
        let mode = host.f.dir.path().join("data/tunnels").join(file).metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(host.log().is_empty() && host.read(UNIT).is_none());
    fs::remove_dir(host.f.dir.path().join("run/systemd/system")).unwrap();
    assert_eq!(host.ask::<TunnelState>(&ManageRequest::TunnelList).unwrap_err(), ManageError::UNAVAILABLE);
}

#[test]
fn an_offer_tells_where_the_peer_is_from_here() {
    let host = Host::new();
    let offer = |peer: &str| host.ask::<TunnelOffer>(&ManageRequest::TunnelPrepare { peer: Some(peer.into()) });
    let local = |address: &str| Some(address.parse().unwrap());
    for (peer, resolved, egress) in [
        ("127.0.0.1", local("127.0.0.1"), local("127.0.0.1")),
        ("::1", local("::1"), local("::1")),
        ("no-such-host.invalid", None, None),
    ] {
        let offer = offer(peer).unwrap();
        assert_eq!((offer.resolved, offer.egress), (resolved, egress), "{peer}");
    }
    let named = offer("localhost").unwrap();
    assert!(named.resolved.is_some_and(|address| address.is_loopback()) && named.egress == named.resolved);
    for bad in ["", "a b", "a/b", "[::1]", "127.0.0.1:80", "-\n"] {
        assert_eq!(offer(bad).unwrap_err(), ManageError::Invalid, "{bad:?}");
    }
}

#[test]
fn changes_reach_the_process_before_the_state() {
    let host = Host::new();
    let first = peer(1, vec![entry(1, 8080), entry(2, 8081)]);
    let begun = crate::now();
    let state = host.apply(0, first.clone()).unwrap();
    assert_eq!(
        host.log(),
        [
            "daemon-reload: rokan-tunnel.service",
            "enable --now rokan-tunnel.service: rokan-tunnel.service key config.json",
            "reload: 0",
        ]
    );
    assert!(state.revision >= begun);
    assert_eq!(state.listen, FAULTS);
    assert_eq!(state.tunnels[0].peer, first);
    assert_eq!(state.tunnels[0].status.as_ref().unwrap().rtt, Some(800));
    assert_eq!(host.list(), state);
    assert!(
        host.read(UNIT)
            .unwrap()
            .starts_with("# rokan-agent managed\n[Unit]\nDescription=Rokan tunnel\n")
    );
    let config = host.config().unwrap();
    let plain = |rule: &TunnelRule| (rule.id, rule.protocol, rule.side);
    assert_eq!(config.listen, state.port);
    assert!(
        config.peers[0]
            .rules
            .iter()
            .map(|rule| (rule.id, rule.protocol, rule.side))
            .eq(first.rules.iter().map(plain))
    );
    let private = |path: &str| host.f.dir.path().join(path).metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!((private(HOME), private(&format!("{HOME}/key"))), (0o700, 0o600));
    assert_eq!(
        fs::read(host.f.dir.path().join(HOME).join("key")).unwrap(),
        fs::read(host.f.dir.path().join("data/tunnels/key")).unwrap()
    );

    assert_eq!(host.apply(0, first.clone()).unwrap_err(), ManageError::Conflict);
    assert_eq!(host.remove(0, key(1), None).unwrap_err(), ManageError::Conflict);
    assert_eq!(host.remove(state.revision, key(2), None).unwrap_err(), ManageError::NotFound);
    assert_eq!(host.remove(state.revision, key(1), Some(3)).unwrap_err(), ManageError::NotFound);
    assert!(host.log().is_empty());

    let mut limited = rule(
        1,
        Protocol::Tcp,
        Side::Entry {
            port: 8080,
            source: Some("192.0.2.0/24".parse().unwrap()),
        },
    );
    limited.service = Some(TunnelService {
        address: Some("192.0.2.7".parse().unwrap()),
        port: 5432,
        name: Some("postgres".into()),
        unit: Some("postgresql.service".into()),
    });
    limited.opened = true;
    let mut opened = peer(1, vec![limited.clone(), entry(2, 8081)]);
    opened.opened = Some(Opening {
        source: Some("192.0.2.9".parse().unwrap()),
    });
    let last = state.revision;
    let state = host.apply(last, opened.clone()).unwrap();
    assert_eq!(state.tunnels[0].peer, opened);
    assert_eq!(host.list().tunnels[0].peer, opened);
    let state = host.apply(state.revision, peer(2, vec![exit(1, None)])).unwrap();
    assert!(state.revision >= last + 2 && state.tunnels.len() == 2);
    assert_eq!(state.tunnels[1].status, None);
    let state = host.remove(state.revision, key(1), Some(2)).unwrap();
    assert_eq!(state.tunnels[0].peer.rules, std::slice::from_ref(&limited));
    assert_eq!(host.config().unwrap().peers[0].rules[0].side, limited.side);
    assert!(host.read("data/tunnels/state.json").unwrap().contains("postgres"));
    let config = host.read(&format!("{HOME}/config.json")).unwrap();
    assert!(!config.contains("service") && !config.contains("opened"));
    host.log();
    let last = state.revision;
    let state = host.remove(last, key(1), None).unwrap();
    let state = host.remove(state.revision, key(2), None).unwrap();
    assert!(state.revision >= last + 2 && state.tunnels.is_empty());
    assert_eq!(
        host.log(),
        [
            "enable --now rokan-tunnel.service: rokan-tunnel.service key config.json".to_owned(),
            format!("reload: {last}"),
            "disable --now rokan-tunnel.service: rokan-tunnel.service key config.json".to_owned(),
            "daemon-reload:".to_owned(),
        ]
    );
    assert!(host.read(UNIT).is_none());
    assert_eq!(host.list().key, state.key);
}

#[test]
fn a_revision_of_an_earlier_installation_is_refused() {
    let host = Host::new();
    let earlier = host.apply(0, peer(1, vec![])).unwrap().revision;
    fs::remove_dir_all(host.f.dir.path().join("data/tunnels")).unwrap();
    while crate::now() <= earlier {
        std::thread::sleep(Duration::from_millis(20));
    }
    let state = host.apply(0, peer(2, vec![])).unwrap();
    assert_eq!(host.apply(earlier, peer(1, vec![])).unwrap_err(), ManageError::Conflict);
    assert_eq!(host.list(), state);
}

#[test]
fn a_change_that_fails_leaves_everything_as_it_was() {
    let host = Host::new();
    host.refuse("no such luck");
    let error = host.apply(0, peer(1, vec![entry(1, 8080)])).unwrap_err();
    assert!(
        matches!(&error, ManageError::Failed { message } if message == "rokan-tunnel: no such luck"),
        "{error:?}"
    );
    assert!(host.read(UNIT).is_none());
    assert_eq!((host.list().revision, host.list().tunnels.len()), (0, 0));

    let before = host.apply(0, peer(1, vec![entry(1, 8080)])).unwrap();
    let config = host.config();
    host.refuse("no such luck");
    host.apply(before.revision, peer(1, vec![entry(1, 9090)])).unwrap_err();
    assert_eq!((host.list(), host.config()), (before.clone(), config.clone()));
    host.refuse("no such luck");
    host.log();
    host.apply(before.revision, peer(2, vec![])).unwrap_err();
    assert_eq!(host.log().iter().filter(|line| **line == format!("reload: {}", before.revision)).count(), 2);
    let blocked = host.f.dir.path().join("data/tunnels/state.fail-write");
    fs::write(&blocked, "").unwrap();
    host.apply(before.revision, peer(2, vec![])).unwrap_err();
    assert_eq!((host.list(), host.config()), (before.clone(), config.clone()));
    host.remove(before.revision, key(1), None).unwrap_err();
    fs::remove_file(blocked).unwrap();
    assert_eq!((host.list(), host.config()), (before.clone(), config));
    assert!(host.read(UNIT).is_some());
    fs::write(host.f.dir.path().join("fail"), "").unwrap();
    let error = host.apply(before.revision, peer(2, vec![])).unwrap_err();
    assert!(matches!(&error, ManageError::Failed { message } if message == "broken\n"), "{error:?}");
    assert_eq!(host.list(), before);
}

#[test]
fn a_change_has_the_time_of_its_request() {
    let mut host = Host::new();
    host.f.server_mut().manager.limits.timeout = Duration::from_millis(1700);
    let slow = host.f.dir.path().join("slow");
    fs::write(&slow, "").unwrap();
    assert_eq!(host.apply(0, peer(1, vec![])).unwrap_err(), ManageError::Timeout);
    fs::remove_file(slow).unwrap();
    host.apply(0, peer(1, vec![])).unwrap();
}

#[test]
fn a_foreign_unit_is_left_alone() {
    let host = Host::new();
    let path = host.f.dir.path().join(UNIT);
    fs::write(&path, "[Service]\nExecStart=/bin/true\n").unwrap();
    assert_eq!(host.apply(0, peer(1, vec![])).unwrap_err(), ManageError::Conflict);
    assert_eq!(host.read(UNIT).unwrap(), "[Service]\nExecStart=/bin/true\n");
    let marked = "[Service]\nExecStart=/bin/true\n# rokan-agent managed\n";
    fs::write(&path, marked).unwrap();
    assert_eq!(host.apply(0, peer(1, vec![])).unwrap_err(), ManageError::Conflict);
    assert_eq!(host.read(UNIT).unwrap(), marked);
    fs::remove_file(&path).unwrap();
    symlink("/dev/null", &path).unwrap();
    assert_eq!(host.apply(0, peer(1, vec![])).unwrap_err(), ManageError::Conflict);
    assert_eq!(path.read_link().unwrap(), Path::new("/dev/null"));
    assert!(host.log().is_empty() && host.config().is_none());

    fs::remove_file(&path).unwrap();
    host.apply(0, peer(1, vec![])).unwrap();
    host.log();
    fs::write(&path, marked).unwrap();
    host.answer(&status("0.0.1", 0));
    assert_eq!(tend(host.manager()), Err(ManageError::Conflict));
    for _ in 0..2 {
        assert_eq!(host.begin(), Err(ManageError::Conflict));
    }
    assert!(host.log().is_empty(), "a foreign service is not restarted");
}

#[test]
fn a_process_without_a_unit_ends_with_the_last_peer() {
    let host = Host::new();
    let path = |name: &str| host.f.dir.path().join(name);
    host.apply(0, peer(1, vec![])).unwrap();
    let revision = host.revision();
    fs::remove_file(path(UNIT)).unwrap();
    fs::write(path("fail"), "").unwrap();
    for state in [None, Some("active\n"), Some("deactivating\n")] {
        if let Some(state) = state {
            fs::write(path("state"), state).unwrap();
        }
        assert!(matches!(host.remove(revision, key(1), None), Err(ManageError::Failed { .. })), "{state:?}");
        assert_eq!(host.list().tunnels.len(), 1);
    }
    fs::write(path("state"), "inactive\n").unwrap();
    host.log();
    host.remove(revision, key(1), None).unwrap();
    let files = "rokan-tunnel.service: key config.json";
    assert_eq!(host.log(), [format!("stop {files}"), format!("is-active {files}")]);
}

#[test]
fn the_copy_of_the_key_goes_with_the_last_peer() {
    let host = Host::new();
    let path = |name: &str| host.f.dir.path().join(name);
    symlink("private/rokan-tunnel", path("var/lib/rokan-tunnel")).unwrap();
    host.apply(0, peer(1, vec![])).unwrap();
    host.apply(host.revision(), peer(2, vec![])).unwrap();
    host.remove(host.revision(), key(1), None).unwrap();
    assert!(path(HOME).join("key").exists());
    host.remove(host.revision(), key(2), None).unwrap();
    assert!(!path(HOME).exists());
    assert!(path("var/lib/rokan-tunnel").symlink_metadata().is_err());
    assert!(path("data/tunnels/key").exists(), "the host keeps its key");
}

#[test]
fn a_directory_of_that_name_that_is_not_ours_is_left_alone() {
    let host = Host::new();
    let mine = |host: &Host, name: &str| {
        let path = host.f.dir.path().join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("mine"), "").unwrap();
        path.join("mine")
    };
    let files = [HOME, "var/lib/rokan-tunnel"].map(|name| mine(&host, name));
    host.begin().unwrap();
    assert!(files.iter().all(|file| file.exists()), "without our unit");

    let host = Host::new();
    let link = host.f.dir.path().join("var/lib/rokan-tunnel");
    let there = mine(&host, "elsewhere");
    symlink("../../elsewhere", &link).unwrap();
    host.apply(0, peer(1, vec![])).unwrap();
    host.remove(host.revision(), key(1), None).unwrap();
    assert!(link.symlink_metadata().is_ok() && there.exists(), "not the link of systemd");
    assert!(!host.f.dir.path().join(HOME).exists());
}

#[test]
fn an_interrupted_cleanup_is_finished_at_the_next_start() {
    let host = Host::new();
    let path = |name: &str| host.f.dir.path().join(name);
    host.apply(0, peer(1, vec![])).unwrap();
    host.remove(host.revision(), key(1), None).unwrap();
    let empty = fs::read(path("data/tunnels/state.json")).unwrap();
    host.apply(host.revision(), peer(1, vec![])).unwrap();
    fs::write(path("data/tunnels/state.json"), empty).unwrap();
    let mode = |mode| fs::set_permissions(path("var/lib"), fs::Permissions::from_mode(mode)).unwrap();
    mode(0o777);
    host.begin().unwrap_err();
    assert!(path(UNIT).exists(), "the unit is what says that the copy is ours");
    mode(0o755);
    host.begin().unwrap();
    assert!(!path(UNIT).exists() && !path(HOME).exists());
}

#[test]
fn a_lost_key_is_not_replaced() {
    let host = Host::new();
    host.apply(0, peer(1, vec![])).unwrap();
    let path = host.f.dir.path().join("data/tunnels/key");
    fs::remove_file(&path).unwrap();
    let lost = |error: ManageError| matches!(error, ManageError::Failed { message } if message.contains("data/tunnels/key"));
    assert!(lost(host.ask::<TunnelOffer>(&ManageRequest::TunnelPrepare { peer: None }).unwrap_err()));
    assert!(lost(host.apply(host.revision(), peer(2, vec![])).unwrap_err()));
    assert!(lost(host.begin().unwrap_err()));
    assert!(!path.exists());
}

#[test]
fn changes_do_not_meet_other_changes_or_an_upgrade() {
    let host = Host::new();
    let busy = || {
        assert_eq!(host.apply(0, peer(1, vec![])).unwrap_err(), ManageError::Busy);
        assert_eq!(
            host.ask::<TunnelOffer>(&ManageRequest::TunnelPrepare { peer: None }).unwrap_err(),
            ManageError::Busy
        );
        assert_eq!(host.begin(), Err(ManageError::Busy));
        host.list();
    };
    let held = reservation(host.manager()).unwrap();
    busy();
    drop(held);
    host.apply(0, peer(1, vec![])).unwrap();
    let _held = host.manager().tunnel_write.lock().unwrap();
    let mut header = String::new();
    host.f.stream("agent.upgrade", "{}").read_line(&mut header).unwrap();
    assert_eq!(header, "error busy\n");
}

#[test]
fn a_port_that_the_firewall_redirects_is_not_chosen() {
    let forward = |port| Forward {
        protocol: RuleProtocol::Tcp,
        port,
        source: None,
        to_address: None,
        to_port: 80,
    };
    let mut free = [21000, 21001, 21002].into_iter();
    let port = vacant(&[forward(21001), forward(21000)], || Ok(free.next().unwrap())).unwrap();
    assert_eq!(port, 21002);
    let mut tries = 0;
    let never = || {
        tries += 1;
        assert!(tries < 1000);
        Ok(21000)
    };
    assert!(vacant(&[forward(21000)], never).is_err());

    let host = Host::new();
    fake(&host.f.dir, "ufw", "echo locked >&2; exit 1");
    let prepare = || host.ask::<TunnelOffer>(&ManageRequest::TunnelPrepare { peer: None });
    assert!(matches!(prepare(), Err(ManageError::Failed { .. })));
    assert_eq!(host.list().port, None);
    fs::remove_file(host.f.dir.path().join("ufw")).unwrap();
    let port = prepare().unwrap().port;
    fake(&host.f.dir, "ufw", "echo locked >&2; exit 1");
    assert_eq!(prepare().unwrap().port, port, "a port that is chosen stays");
}

#[test]
fn a_check_that_finds_the_directory_reserved_comes_again_soon() {
    let host = Host::new();
    let held = reservation(host.manager()).unwrap();
    assert_eq!(check(host.manager()), Duration::from_secs(10));
    drop(held);
    assert_eq!(check(host.manager()), Duration::from_secs(600));
}

#[test]
fn an_address_with_a_route_goes_first() {
    let [six, four, other] = ["2001:db8::1", "192.0.2.1", "192.0.2.2"].map(|address| address.parse::<IpAddr>().unwrap());
    let route = |address: IpAddr| address.is_ipv4().then_some(other);
    assert_eq!(reached(&[six, four, other], route), (Some(four), Some(other)));
    assert_eq!(reached(&[six], route), (Some(six), None));
    assert_eq!(reached(&[], route), (None, None));
}

#[test]
fn input_that_cannot_work_is_refused() {
    let host = Host::new();
    let offer: TunnelOffer = host.ask(&ManageRequest::TunnelPrepare { peer: None }).unwrap();
    host.apply(0, peer(1, vec![entry(1, 8080)])).unwrap();
    host.log();
    let leads = |port, name| TunnelRule {
        service: Some(TunnelService {
            address: None,
            port,
            name,
            unit: None,
        }),
        ..entry(1, 81)
    };
    let udp = |id, port| rule(id, Protocol::Udp, Side::Entry { port, source: None });
    let with = |change: &dyn Fn(&mut TunnelPeer)| {
        let mut peer = peer(2, vec![]);
        change(&mut peer);
        peer
    };
    for (what, peer) in [
        ("our own key", with(&|p| p.key = offer.key.clone())),
        ("a rule number twice", peer(2, vec![entry(1, 81), entry(1, 82)])),
        ("an entry port twice", peer(2, vec![entry(1, 81), entry(2, 81)])),
        ("the entry port of another peer", peer(2, vec![entry(1, 8080)])),
        ("the port of the tunnel", peer(2, vec![entry(1, offer.port)])),
        ("the port of the tunnel for UDP", peer(2, vec![udp(1, offer.port)])),
        ("entry port 0", peer(2, vec![entry(1, 0)])),
        ("an address of another host", peer(2, vec![exit(1, Some("192.0.2.1"))])),
        ("no address", peer(2, vec![exit(1, Some("0.0.0.0"))])),
        ("a multicast address", peer(2, vec![exit(1, Some("224.0.0.1"))])),
        ("no address, as IPv6", peer(2, vec![exit(1, Some("::ffff:0.0.0.0"))])),
        (
            "UDP over TCP",
            with(&|p| (p.kind, p.rules) = (TunnelKind::Direct { transport: Transport::Tcp }, vec![udp(1, 81)])),
        ),
        ("a dial address without a port", with(&|p| p.dial = Some("192.0.2.1".into()))),
        ("a dial address with a path", with(&|p| p.dial = Some("a/b:1".into()))),
        ("a name of two lines", with(&|p| p.name = "a\nb".into())),
        ("a long name", with(&|p| p.name = "a".repeat(129))),
        ("a long host", with(&|p| p.host = Some("a".repeat(129)))),
        ("service port 0", peer(2, vec![leads(0, None)])),
        ("a long service name", peer(2, vec![leads(80, Some("é".repeat(65)))])),
        ("a service name with a control character", peer(2, vec![leads(80, Some("a\u{1b}[1m".into()))])),
        ("too many rules", peer(2, (1..=256).map(|id| entry(id, 10000 + id as u16)).collect())),
    ] {
        assert_eq!(host.apply(host.revision(), peer).unwrap_err(), ManageError::Invalid, "{what}");
    }
    let source = r#"{"revision":1,"peer":{"key":"KEY","host":null,"name":"","dial":null,"kind":{"direct":{"transport":"tcp"}},"opened":null,"rules":[{"id":1,"protocol":"tcp","side":{"entry":{"port":81,"source":"192.0.2.0/33"}},"opened":false,"service":null}]}}"#;
    let source = source
        .replace("KEY", &String::from(key(2)))
        .replace(r#""revision":1,"#, &format!(r#""revision":{},"#, host.revision()));
    assert_eq!(error(&host.f.ask("manage.tunnel_apply", &source)), ManageError::Invalid);
    assert_eq!(
        error(&host.f.ask(
            "manage.tunnel_apply",
            &source.replace("/33", "/24").replace("\"transport\":\"tcp\"", "\"transport\":\"sctp\"")
        )),
        ManageError::Invalid
    );
    assert!(host.log().is_empty());

    let longest = TunnelRule {
        id: 4,
        ..leads(80, Some("é".repeat(64)))
    };
    host.apply(host.revision(), peer(2, vec![udp(1, 8080), exit(2, Some("127.0.0.1")), exit(3, None), longest]))
        .unwrap();
    for n in 3..=64 {
        host.apply(host.revision(), peer(n, vec![])).unwrap();
    }
    assert_eq!(host.apply(host.revision(), peer(65, vec![])).unwrap_err(), ManageError::Invalid);
}

#[test]
fn the_agent_repairs_what_it_finds_at_its_start() {
    let host = Host::new();
    host.begin().unwrap();
    assert!(host.log().is_empty());
    host.apply(0, peer(1, vec![entry(1, 8080)])).unwrap();
    let (unit, config) = (host.read(UNIT).unwrap(), host.config());
    host.log();
    host.begin().unwrap();
    assert_eq!(host.log().len(), 2);
    fs::write(host.f.dir.path().join(UNIT), "# rokan-agent managed\nold\n").unwrap();
    fs::write(host.f.dir.path().join(HOME).join("config.json"), "{}").unwrap();
    host.begin().unwrap();
    assert_eq!((host.read(UNIT).unwrap(), host.config()), (unit.clone(), config.clone()));
    assert_eq!(host.log()[0], "daemon-reload: rokan-tunnel.service key config.json");
    fs::remove_file(host.f.dir.path().join(UNIT)).unwrap();
    fs::remove_dir_all(host.f.dir.path().join("var/lib/private")).unwrap();
    host.begin().unwrap();
    assert_eq!((host.read(UNIT).unwrap(), host.config()), (unit, config));
    fs::remove_file(host.f.dir.path().join("data/tunnels/state.json")).unwrap();
    host.begin().unwrap();
    assert!(host.read(UNIT).is_none());
}

#[test]
fn a_rollback_that_fails_is_made_up_for() {
    let host = Host::new();
    host.begin().unwrap();
    host.apply(0, peer(1, vec![entry(1, 8080)])).unwrap();
    host.log();
    tend(host.manager()).unwrap();
    assert!(host.log().is_empty());
    let fail = host.f.dir.path().join("fail");
    fs::write(&fail, "").unwrap();
    host.apply(host.revision(), peer(2, vec![])).unwrap_err();
    tend(host.manager()).unwrap_err();
    fs::remove_file(fail).unwrap();
    host.log();
    tend(host.manager()).unwrap();
    assert_eq!(*host.log().last().unwrap(), format!("reload: {}", host.revision()));
    tend(host.manager()).unwrap();
    assert!(host.log().is_empty());
}

#[test]
fn only_an_idle_process_of_another_version_is_restarted() {
    let host = Host::new();
    tend(host.manager()).unwrap();
    host.apply(0, peer(1, vec![entry(1, 8080)])).unwrap();
    host.log();
    for (version, active, restarted) in [(crate::VERSION, 0, false), ("0.0.1", 1, false), ("0.0.1", 0, true)] {
        host.answer(&status(version, active));
        tend(host.manager()).unwrap();
        let log = host.log();
        assert_eq!(!log.is_empty(), restarted, "{version} {active} {log:?}");
        assert!(log.iter().all(|line| line.starts_with("restart rokan-tunnel.service:")));
    }
    let later = r#"{"version":"0.0.1","load":1,"peers":[{"rules":[{"active":0,"limit":2}]}]}"#;
    host.answer(later);
    tend(host.manager()).unwrap();
    assert_eq!(host.log().len(), 1);
    host.answer(&format!("once error: unknown field\n{later}"));
    assert!(host.begin().is_err());
    assert!(host.log().last().unwrap().starts_with("restart "), "an old process that refuses the new files");
    host.answer("not a status\n");
    *host.manager().tunnel_write.lock().unwrap() = true;
    assert!(tend(host.manager()).is_err());
    assert_eq!(host.list().tunnels[0].status, None);
    assert!(host.log().is_empty());
}
