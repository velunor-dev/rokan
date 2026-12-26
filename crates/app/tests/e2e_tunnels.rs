//! Port forwards between real servers: the app with its real backend, real SSH, the agents of this build and real
//! firewalls. Run only through scripts/e2e.sh --run e2e_tunnels_real or e2e_wireguard_real, which start the three hosts.
//!
//! `web` and `spare` are Debian with ufw, `db` is Rocky with firewalld. `spare` is the visitor from outside, with two
//! addresses, and the server that a setup does not reach.
//!
//! The scenarios share one setup and follow each other. What only time shows, a tunnel that is down for a minute and a
//! setup that waits for a minute, runs at the same time. A direct tunnel notices up to 45 s after a cut that it is silent.
//!
//! `Host::records` is what a server has of its own: its firewall, interfaces, units, ports and files. The key and the port
//! of a server's tunnels are made once and stay, so `records` leaves them out and `identity` shows them. Some of what a
//! server had takes a moment to go, like an SSH session that ended, so the comparison waits for it.
//!
//! `e2e_wireguard_real` has the app install wireguard-tools from the mirrors of the distributions. Packages stay, so
//! `records` leaves out what they bring (`PACKAGES`), on Rocky systemd-resolved with its account too. Two more things stay
//! by design. ufw loads its rules without flushing, so the chains of the forwards are left in the kernel, empty, and
//! `records` leaves those out as well. firewalld keeps the masquerading and the IP forwarding that a forward to another
//! host has switched on, so the test takes back these two, and only these, before it compares. All hosts begin without IP
//! forwarding, which a container may have from its host.

pub mod support;
use support::*;

use rokan_app::app::App;
use rokan_app::backend::Backend;
use rokan_app::backend::real::{RealBackend, RealConfig};
use rokan_app::manage::{FirewallNotice, ManageSection, ManageStatus, StepMark};
use rokan_app::monitor::{MonitorAgentState, UninstallPrompt};
use rokan_app::tunnels::{HostForwardAction, HostForwardRow, HostForwardsView, TunnelChange, TunnelForm, TunnelStage, TunnelTarget, TunnelVia, TunnelWay};
use rokan_core::connections::{AuthRef, SecretChange};
use rokan_core::ssh::{Endpoint, TrustKind};
use serde_json::{Value, json};
use ssh_key::PublicKey;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use zeroize::Zeroizing;

const SERVICES: &str = r#"
import socketserver, sys, threading
name = sys.argv[1]
class Page(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.recv(4096)
        port = self.server.server_address[1]
        self.request.sendall(f"HTTP/1.0 200 OK\r\n\r\npage {port} of {name}".encode())
class Echo(socketserver.BaseRequestHandler):
    def handle(self):
        data, sock = self.request
        sock.sendto(name.encode() + b" " + data, self.client_address)
socketserver.TCPServer.allow_reuse_address = True
for service in sys.argv[2:]:
    kind, address, port = service.split(",")
    made = socketserver.ThreadingTCPServer((address, int(port)), Page) if kind == "tcp" else socketserver.UDPServer((address, int(port)), Echo)
    threading.Thread(target=made.serve_forever).start()
"#;

const DATAGRAMS: &str = r#"
import socket, sys
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.settimeout(2)
back = 0
for i in range(50):
    sock.sendto(b"%d" % i, (sys.argv[1], int(sys.argv[2])))
    try:
        back += sock.recv(100) == sys.argv[3].encode() + b" %d" % i
    except TimeoutError:
        break
print(back)
"#;

const RECORDS: &str = r#"
exec 2>/dev/null
echo == firewall
if command -v ufw >/dev/null; then
    ufw status verbose
    for save in iptables-save ip6tables-save; do $save | sed '/^#/d; s/ \[[0-9]*:[0-9]*\]$//; /^:rokan-[a-z]* -$/d; /-j rokan-[a-z]*$/d'; done
    nft list ruleset inet
else
    firewall-cmd --list-all-zones
    firewall-cmd --permanent --list-all-zones
    firewall-cmd --direct --get-all-rules
    nft list ruleset | sed 's/ counter packets [0-9]* bytes [0-9]*//'
fi
echo == network
ip -br link
ip route
cat /proc/sys/net/ipv4/ip_forward
echo == units
systemctl list-unit-files --plain --no-legend | awk '{print $1, $2}'
systemctl list-units --all --type=service,socket --plain --no-legend | awk '!/systemd-hostnamed/ {print $1, $3}'
echo == ports
ss -Hlntup | awk '{print $1, $5, $7}' | sed 's/,fd=[0-9]*//g' | sort
echo == files
find /etc /var/lib /run /opt/rokan-agent /tmp \( -path /run/systemd -o -path /run/user -o -path /run/udev -o -path /run/log -o -path /var/lib/apt -o -path /var/lib/dpkg \
    -o -path '/tmp/systemd-private-*' \) -prune \
    -o ! -path '/opt/rokan-agent/data/tunnels*' ! -path /opt/rokan-agent/data/firewall ! -name '*.xml.old' -printf '%y %m %u:%g %p %l\n' | sort
find /etc /opt/rokan-agent/data -type f ! -path '/opt/rokan-agent/data/tunnels*' ! -name '*.db*' ! -name history ! -name '*.xml.old' \
    ! -name 'passwd*' ! -name 'group*' ! -name 'shadow*' ! -name 'gshadow*' -exec sha256sum {} + | sort -k 2
echo == accounts
cat /etc/passwd /etc/group
"#;

const PACKAGES: [&str; 4] = ["wg-quick@.service ", "wg-quick.target ", " /etc/wireguard ", "systemd-resolve"];

const CUT: &str = "nft -f - <<'RULES'
table inet cut {
    chain in { type filter hook prerouting priority -400; ip saddr 203.0.113.11 drop; }
    chain out { type filter hook output priority -400; ip daddr 203.0.113.11 drop; }
}
RULES";

struct Host {
    name: &'static str,
    address: &'static str,
    container: String,
    id: String,
}

impl Host {
    fn run(&self, args: &[&str], input: &str) -> (bool, String) {
        let mut child = Command::new("docker")
            .args(["exec", "-i", &self.container])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        let said = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8_lossy(&said).trim().to_owned())
    }

    fn sh(&self, script: &str) -> String {
        let (good, said) = self.run(&["sh", "-ec", script], "");
        assert!(good, "{}: {script}: {said}", self.name);
        said
    }

    fn ask(&self, request: &str, body: Value) -> Value {
        let body = if body.is_null() { String::new() } else { body.to_string() };
        let line = format!("{request} {}\n{body}", body.len());
        let (_, said) = self.run(&["/opt/rokan-agent/bin/rokan-agent", "connect"], &line);
        let reply: Value = serde_json::from_str(said.split_once('\n').unwrap().1).unwrap();
        assert!(reply.get("error").is_none(), "{reply}");
        reply["data"].clone()
    }

    fn serve(&self, services: &[&str]) {
        let args = ["exec", "-d", &self.container, "python3", "-c", SERVICES, self.name];
        assert!(Command::new("docker").args(args).args(services).status().unwrap().success());
    }

    fn page(&self, from: &str, at: &Host, port: u16) -> Option<String> {
        self.fetch(from, at.address, port)
    }

    fn fetch(&self, from: &str, address: &str, port: u16) -> Option<String> {
        let url = format!("http://{address}:{port}/");
        let (good, said) = self.run(&["curl", "-fsS", "--interface", from, "-m", "3", &url], "");
        good.then_some(said)
    }

    fn records(&self) -> Vec<String> {
        let records = self.sh(RECORDS);
        let passing = |line: &&str| ["session-", "ssh-"].iter().chain(&PACKAGES).any(|name| line.contains(name));
        records.lines().filter(|line| !passing(line)).map(str::to_owned).collect()
    }

    fn identity(&self) -> String {
        self.sh("cd /opt/rokan-agent/data/tunnels && ls && sed 's/\"revision\":[0-9]*,//' state.json")
    }
}

fn say(begun: Instant, what: &str) {
    println!("ok {:6.1} s  {what}", begun.elapsed().as_secs_f32());
}

async fn wait<T>(what: &str, limit: u64, mut look: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(limit);
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(Instant::now() < deadline, "{what}: not within {limit} s");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn as_before(host: &Host, before: &[String]) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let now = host.records();
        if now == before {
            return;
        }
        let gone = before.iter().filter(|line| !now.contains(line)).map(|line| format!("- {line}"));
        let new = now.iter().filter(|line| !before.contains(line)).map(|line| format!("+ {line}"));
        let changes: Vec<_> = gone.chain(new).collect();
        assert!(Instant::now() < deadline, "{} is not as before:\n{}", host.name, changes.join("\n"));
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

struct Net {
    _env: Env,
    app: Arc<App>,
    web: Host,
    db: Host,
    spare: Host,
}

impl Net {
    async fn new() -> Self {
        let env = Env::new();
        let agent = std::env::var("ROKAN_E2E_AGENT_AARCH64").expect("requires scripts/e2e.sh");
        let agents = Path::new(&agent).parent().unwrap().to_owned();
        let config = RealConfig {
            agents: Some(agents),
            ..env.config()
        };
        let backend = RealBackend::new(config, Handle::current());
        let app = booted(backend.clone()).await;
        let key = Zeroizing::new(std::fs::read_to_string(std::env::var("ROKAN_E2E_USER_KEY").unwrap()).unwrap());
        let key = backend.import_key("e2e".into(), key, None).await.unwrap().id;
        let host = async |name: &'static str, address| {
            let container = format!("{}-{name}", std::env::var("ROKAN_E2E_CONTAINER").unwrap());
            let mut host = Host {
                name,
                address,
                container,
                id: String::new(),
            };
            let published = Command::new("docker").args(["port", &host.container, "22/tcp"]).output().unwrap();
            let published = String::from_utf8(published.stdout).unwrap();
            let port = published.trim().rsplit_once(':').unwrap().1.parse().unwrap();
            let mut draft = draft(name, &format!("{name}.localhost"), port, vec![AuthRef::Key(key)]);
            draft.user = "root".into();
            let endpoint = Endpoint {
                host: draft.host.clone(),
                port,
            };
            let profile = create(&backend, draft, SecretChange::Keep).await;
            let known = PublicKey::from_openssh(&host.sh("cat /etc/ssh/ssh_host_ed25519_key.pub")).unwrap();
            backend
                .resolve_host_key(profile.id, profile.revision, endpoint, known, TrustKind::Unknown, vec![])
                .await
                .unwrap();
            host.id = profile.id.to_string();
            host
        };
        let net = Self {
            web: host("web", "203.0.113.11").await,
            db: host("db", "203.0.113.12").await,
            spare: host("spare", "203.0.113.13").await,
            app,
            _env: env,
        };
        net.app.hosts().reload().await.unwrap();
        net
    }

    async fn begin(&self) {
        let hosts = [&self.web, &self.db, &self.spare];
        for host in [&self.web, &self.spare] {
            host.sh("ufw allow 22/tcp; ufw --force enable");
        }
        self.db.sh("for i in $(seq 100); do firewall-cmd --state && exit 0; sleep .1; done; exit 1");
        for host in hosts {
            self.app.sessions().connect(host.id.clone());
        }
        self.install(&hosts).await;
    }

    async fn install(&self, hosts: &[&Host]) {
        let monitor = self.app.monitor();
        let agent = |host: &Host| monitor.agent(host.id.clone());
        for host in hosts {
            wait("the agent is looked for", 30, || {
                agent(host).filter(|agent| agent.state == MonitorAgentState::Absent)
            })
            .await;
            monitor.install_agent(host.id.clone()).await.unwrap();
        }
        for host in hosts {
            wait("the agent runs", 60, || {
                let agent = agent(host)?;
                assert!(!agent.failed, "{agent:?}");
                (agent.state == MonitorAgentState::Running).then_some(())
            })
            .await;
        }
    }

    async fn uninstall(&self, host: &Host) -> UninstallPrompt {
        let monitor = self.app.monitor();
        let prompt = monitor.uninstall_confirmation(host.id.clone()).await.unwrap();
        monitor.uninstall_agent(host.id.clone(), false).await.unwrap();
        wait("the agent is gone", 60, || {
            let agent = monitor.agent(host.id.clone())?;
            assert!(!agent.failed, "{agent:?}");
            (agent.state == MonitorAgentState::Absent).then_some(())
        })
        .await;
        prompt
    }

    async fn show(&self, host: &Host) {
        let manage = self.app.manage();
        manage.watch(host.id.clone());
        wait("the page can be read", 30, || (manage.state().status == ManageStatus::Available).then_some(())).await;
        manage.select_section(ManageSection::Firewall);
        manage.show_forwards(true);
        manage.refresh(false).wait().await;
    }

    fn list(&self, host: &Host) -> HostForwardsView {
        self.app.tunnels().forwards(host.id.clone())
    }

    fn rows(&self, host: &Host) -> Vec<String> {
        self.list(host).rows.iter().map(line).collect()
    }

    async fn reads(&self, host: &Host, limit: u64, wanted: &[&str]) {
        let deadline = Instant::now() + Duration::from_secs(limit);
        while self.rows(host) != wanted {
            assert!(Instant::now() < deadline, "{:#?} instead of {wanted:?}", self.list(host));
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn form(&self) -> TunnelForm {
        self.app.tunnels().form().expect("a dialog")
    }

    async fn fill(&self, entry: &Host, target: &Host, port: u16, service: (Option<&str>, u16), changes: Vec<TunnelChange>) {
        let tunnels = self.app.tunnels();
        tunnels.open(entry.id.clone());
        tunnels.edit(TunnelChange::Target { target: TunnelTarget::Host });
        tunnels.edit(TunnelChange::Host { connection: target.id.clone() });
        tunnels.edit(TunnelChange::Port { text: port.to_string() });
        changes.into_iter().for_each(|change| tunnels.edit(change));
        let service = TunnelChange::Service {
            address: service.0.map(str::to_owned),
            port: service.1,
        };
        wait("both hosts are read", 40, || {
            let form = self.form();
            assert!(form.missing.is_none(), "{form:#?}");
            (form.reading.is_none() && form.services.iter().any(|row| row.change == service)).then_some(())
        })
        .await;
        tunnels.edit(service);
        let form = self.form();
        assert!(form.can_continue, "{form:#?}");
        tunnels.next();
    }

    async fn add(&self, entry: &Host, target: &Host, port: u16, service: (Option<&str>, u16), changes: Vec<TunnelChange>) -> Vec<String> {
        self.fill(entry, target, port, service, changes).await;
        let TunnelStage::Confirm { sides, .. } = self.form().stage else {
            panic!("{:#?}", self.form())
        };
        self.app.tunnels().start();
        self.done().await;
        self.app.tunnels().close();
        let rows = sides.into_iter().flat_map(|side| {
            let title = side.title;
            side.rows.into_iter().map(move |row| format!("{title}: {} {}", row.label, row.text))
        });
        rows.collect()
    }

    async fn done(&self) {
        wait("the steps are done", 300, || match self.form().stage {
            TunnelStage::Running { .. } => None,
            TunnelStage::Done { .. } => Some(()),
            other => panic!("{other:#?}"),
        })
        .await;
    }

    async fn delete(&self, host: &Host, row: &HostForwardRow) -> (String, bool) {
        let tunnels = self.app.tunnels();
        tunnels.act(host.id.clone(), row.delete.clone().unwrap().action);
        let TunnelStage::Question { message, tunnel } = self.form().stage else {
            panic!("{:#?}", self.form())
        };
        assert!(tunnel.as_ref().is_none_or(|tunnel| tunnel.on));
        tunnels.start();
        wait("the forward is deleted", 60, || match tunnels.form().map(|form| form.stage) {
            None => Some(()),
            Some(TunnelStage::Running { .. }) => None,
            Some(other) => panic!("{other:#?}"),
        })
        .await;
        (message, tunnel.is_some())
    }

    async fn answer(&self) {
        let manage = self.app.manage();
        let question = wait("the question of the firewall", 10, || manage.guard_state().question).await;
        manage.answer_firewall(question.ticket, true, false).wait().await;
        let notice = manage.guard_state().notice;
        assert!(
            !matches!(notice, Some(FirewallNotice::Failed { .. } | FirewallNotice::Reverted { .. })),
            "{notice:?}"
        );
    }
}

fn line(row: &HostForwardRow) -> String {
    let state = row.state.as_ref().map(|state| format!(" [{}]", state.text)).unwrap_or_default();
    format!(
        "{}/{} {} → {} {} {}{state}",
        row.port, row.protocol, row.source, row.target, row.target_port, row.via
    )
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires scripts/e2e.sh --run e2e_tunnels_real"]
async fn e2e_tunnels_real() {
    let begun = Instant::now();
    let net = Net::new().await;
    let (web, db, spare) = (&net.web, &net.db, &net.spare);
    spare.sh("ip address add 203.0.113.14/24 dev eth0");
    db.serve(&["tcp,127.0.0.1,8080", "tcp,127.0.0.1,8090", "tcp,0.0.0.0,8081"]);
    web.serve(&["udp,127.0.0.1,5300", "tcp,127.0.0.1,8070"]);
    net.begin().await;
    let port = |host: &Host| host.ask("manage.tunnel_prepare", json!({ "peer": null }))["port"].as_u64().unwrap();
    let ports = [web, db].map(port);
    web.sh(&format!("ufw allow {}/tcp comment 'mine'; ufw allow 18080/tcp", ports[0]));
    db.sh(&format!(
        "firewall-cmd --permanent --add-rich-rule='rule family=ipv4 source address=203.0.113.0/24 port port={} protocol=tcp accept'
        firewall-cmd --permanent --add-port=18070/tcp; firewall-cmd --reload",
        ports[1]
    ));
    let before = [web, db, spare].map(Host::records);
    say(begun, "three agents installed by the app");

    net.show(web).await;
    let sides = net.add(web, db, 18080, (Some("127.0.0.1"), 8080), vec![]).await;
    println!("{}", sides.join("\n"));
    assert_eq!(spare.page(spare.address, web, 18080).as_deref(), Some("page 8080 of db"));
    assert_eq!(spare.page(spare.address, db, 8080), None);
    let first = "18080/TCP Any → db 8080 Direct TLS";
    net.reads(web, 10, &[first]).await;
    say(begun, "a visitor gets the page of 127.0.0.1:8080 on db through web:18080");

    let source = TunnelChange::Source {
        text: "203.0.113.13/32".into(),
    };
    net.add(web, db, 18090, (Some("127.0.0.1"), 8090), vec![source]).await;
    let peers = web.ask("manage.tunnel_list", Value::Null)["tunnels"].as_array().unwrap().len();
    assert_eq!(peers, 1);
    let only = |when: &str| {
        assert_eq!(spare.page("203.0.113.13", web, 18090).as_deref(), Some("page 8090 of db"), "{when}");
        assert_eq!(spare.page("203.0.113.14", web, 18090), None, "{when}");
        assert_eq!(spare.page("203.0.113.14", web, 18080).as_deref(), Some("page 8080 of db"), "{when}");
    };
    only("with the firewall");
    web.sh("ufw disable");
    only("without the firewall");
    web.sh("ufw --force enable");
    let second = "18090/TCP 203.0.113.13 → db 8090 Direct TLS";
    net.reads(web, 10, &[first, second]).await;
    say(begun, "a source limits the second forward, also without the firewall");

    let there = db.ask("manage.tunnel_list", Value::Null);
    let mut peer = there["tunnels"][0]["peer"].clone();
    peer["rules"][0]["side"]["exit"]["port"] = json!(8081);
    db.ask("manage.tunnel_apply", json!({ "revision": there["revision"], "peer": peer }));
    net.reads(web, 45, &[&format!("{first} [Settings differ]"), second]).await;
    net.app.manage().select_forward(Some(net.list(web).rows[0].key.clone()));
    let banner = wait("the inspector", 5, || net.list(web).detail?.banner).await;
    println!("{} {}", banner.title, banner.text);
    let reapply = banner.button.unwrap().action;
    assert!(matches!(reapply, HostForwardAction::Reapply { .. }));
    net.app.tunnels().act(web.id.clone(), reapply);
    wait("what the target is to have", 30, || {
        matches!(net.form().stage, TunnelStage::Confirm { .. }).then_some(())
    })
    .await;
    net.app.tunnels().start();
    net.done().await;
    net.app.tunnels().close();
    net.reads(web, 10, &[first, second]).await;
    assert_eq!(spare.page(spare.address, web, 18080).as_deref(), Some("page 8080 of db"));
    say(begun, "the settings of the target differ and are repaired");

    let waiting = [web, spare].map(Host::records);
    spare.sh(CUT);
    net.fill(web, spare, 18022, (None, 22), vec![]).await;
    net.app.tunnels().start();
    db.sh(CUT);
    let states = |state: &str| [first, second].map(|row| format!("{row} [{state}]"));
    let [one, two] = states("Connecting");
    net.reads(web, 60, &[&one, &two]).await;
    say(begun, "the link is cut: Connecting");
    let [one, two] = states("Target host unreachable");
    net.reads(web, 75, &[&one, &two]).await;
    say(begun, "after a minute: Target host unreachable");
    let slow = wait("the hint", 75, || match net.form().stage {
        TunnelStage::Running { slow, .. } => slow,
        other => panic!("{other:#?}"),
    })
    .await;
    println!("{} {} {:?}", slow.title, slow.hint, slow.facts);
    db.sh("nft delete table inet cut");
    net.reads(web, 60, &[first, second]).await;
    say(begun, "the link is back: Normal");
    net.app.tunnels().cancel();
    wait("the setup is undone", 60, || net.app.tunnels().form().is_none().then_some(())).await;
    spare.sh("nft delete table inet cut");
    assert_eq!(spare.page(spare.address, web, 18080).as_deref(), Some("page 8080 of db"));
    as_before(web, &waiting[0]).await;
    as_before(spare, &waiting[1]).await;
    say(begun, "the setup that could not connect left nothing");

    let rows = net.list(web).rows;
    let (message, whole) = net.delete(web, &rows[0]).await;
    println!("{message}");
    assert!(!whole);
    net.reads(web, 10, &[second]).await;
    assert_eq!(spare.page(spare.address, web, 18080), None);
    assert_eq!(spare.page(spare.address, web, 18090).as_deref(), Some("page 8090 of db"));
    let (_, whole) = net.delete(web, &rows[1]).await;
    assert!(whole);
    net.reads(web, 10, &[]).await;
    as_before(web, &before[0]).await;
    as_before(db, &before[1]).await;
    println!("{}", db.identity());
    say(begun, "after the last one both hosts are as before the first");

    db.sh("firewall-cmd --add-port=8081/tcp");
    net.fill(web, db, 18081, (None, 8081), vec![TunnelChange::Via { via: TunnelVia::Plain }]).await;
    net.answer().await;
    assert_eq!(spare.page(spare.address, web, 18081).as_deref(), Some("page 8081 of db"));
    net.reads(web, 10, &["18081/TCP Any → 203.0.113.12 8081 —"]).await;
    let row = net.list(web).rows.remove(0);
    net.app.tunnels().act(web.id.clone(), row.delete.unwrap().action);
    net.answer().await;
    net.reads(web, 10, &[]).await;
    assert_eq!(spare.page(spare.address, web, 18081), None);
    db.sh("firewall-cmd --remove-port=8081/tcp");
    say(begun, "a forward without encryption works and goes again");

    net.show(db).await;
    let changes = vec![TunnelChange::Protocol { udp: true }, TunnelChange::Way { way: TunnelWay::Target }];
    let sides = net.add(db, web, 15300, (Some("127.0.0.1"), 5300), changes).await;
    println!("{}", sides.join("\n"));
    let udp = "15300/UDP Any → web 5300 Direct TLS · QUIC";
    net.reads(db, 10, &[udp]).await;
    let (_, back) = spare.run(&["python3", "-c", DATAGRAMS, db.address, "15300", "web"], "");
    println!("{back} of 50 datagrams came back");
    assert_eq!(back, "50");
    let dial = |host: &Host| host.ask("manage.tunnel_list", Value::Null)["tunnels"][0]["peer"]["dial"].is_string();
    assert_eq!((dial(db), dial(web)), (false, true));
    net.add(db, web, 18070, (Some("127.0.0.1"), 8070), vec![]).await;
    assert_eq!(spare.page(spare.address, db, 18070).as_deref(), Some("page 8070 of web"));
    say(begun, "UDP and TCP over QUIC, connected by the target");

    let prompt = net.uninstall(web).await;
    println!("{:?} {:?}", prompt.stops_title, prompt.stops);
    assert_eq!(prompt.stops.len(), 2);
    println!("{}", web.sh("systemctl list-unit-files 'rokan*' --no-legend || :; ls -d /var/lib/rokan-tunnel /var/lib/private/rokan-tunnel /run/rokan-tunnel /opt/rokan-agent 2>&1 || :"));
    web.sh(
        "for path in /etc/systemd/system/rokan-tunnel.service /etc/systemd/system/multi-user.target.wants/rokan-tunnel.service \
            /var/lib/rokan-tunnel /var/lib/private/rokan-tunnel /run/rokan-tunnel /opt/rokan-agent; do
            if [ -e \"$path\" ] || [ -L \"$path\" ]; then echo \"left behind: $path\"; exit 1; fi
        done
        for exe in /proc/[0-9]*/exe; do case $(readlink \"$exe\" || :) in *rokan-agent*) echo \"still running: $exe\"; exit 1 ;; esac; done",
    );
    assert_eq!(spare.page(spare.address, db, 18070), None);
    say(begun, "nothing of the tunnel is left where the agent was uninstalled");
    shut(net).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires scripts/e2e.sh --run e2e_wireguard_real"]
async fn e2e_wireguard_real() {
    let begun = Instant::now();
    let net = Net::new().await;
    let (web, db, spare) = (&net.web, &net.db, &net.spare);
    let hosts = [web, db, spare];
    for host in hosts {
        host.sh("echo 0 >/proc/sys/net/ipv4/ip_forward; ! command -v wg");
    }
    db.serve(&["tcp,0.0.0.0,8080", "tcp,0.0.0.0,8081"]);
    web.serve(&["udp,0.0.0.0,5300"]);
    net.begin().await;
    db.sh("firewall-cmd --permanent --add-port=8081/tcp; firewall-cmd --reload");
    let before = hosts.map(Host::records);
    let via = || TunnelChange::Via { via: TunnelVia::WireGuard };
    let tools = |sides: &[String]| sides.iter().filter(|row| row.contains("wireguard-tools")).count();
    say(begun, "three agents installed by the app");

    net.show(web).await;
    let sides = net.add(web, db, 18080, (None, 8080), vec![via()]).await;
    println!("{}", sides.join("\n"));
    assert_eq!(tools(&sides), 2);
    let page = || spare.page(spare.address, web, 18080);
    assert_eq!(page().as_deref(), Some("page 8080 of db"));
    assert_eq!(spare.page(spare.address, db, 8080), None);
    let tcp = "18080/TCP Any → db 8080 WireGuard";
    net.reads(web, 10, &[tcp]).await;
    let list = |host: &Host| host.ask("manage.tunnel_list", Value::Null);
    let inner = list(db)["wireguard"]["address"].as_str().unwrap().to_owned();
    assert_eq!(web.fetch("rokan0", &inner, 8080).as_deref(), Some("page 8080 of db"));
    assert_eq!(spare.page(spare.address, db, 8081).as_deref(), Some("page 8081 of db"));
    assert_eq!(web.fetch("rokan0", &inner, 8081), None);
    say(begun, "a visitor gets the page of db through web:18080, and the tunnel leads to no other port");

    net.show(db).await;
    let sides = net.add(db, web, 15300, (None, 5300), vec![TunnelChange::Protocol { udp: true }, via()]).await;
    println!("{}", sides.join("\n"));
    assert_eq!(tools(&sides), 0);
    let datagrams = || spare.run(&["python3", "-c", DATAGRAMS, db.address, "15300", "web"], "").1;
    assert_eq!(datagrams(), "50");
    let udp = "15300/UDP Any → web 5300 WireGuard";
    net.reads(db, 10, &[udp]).await;
    assert_eq!(hosts[..2].iter().map(|host| list(host)["tunnels"].as_array().unwrap().len()).sum::<usize>(), 2);
    say(begun, "firewalld at the entry, without another installation");

    let waiting = web.records();
    spare.sh(CUT);
    net.show(web).await;
    net.fill(web, spare, 18022, (None, 22), vec![via()]).await;
    net.app.tunnels().start();
    wait("the setup waits for the tunnel", 300, || match net.form().stage {
        TunnelStage::Running { steps, .. } => steps
            .iter()
            .any(|step| step.mark == StepMark::Running && step.title == "Wait for the tunnel")
            .then_some(()),
        other => panic!("{other:#?}"),
    })
    .await;
    assert_eq!(web.sh("wg show rokan0 peers | wc -l"), "2");
    net.app.tunnels().cancel();
    wait("the setup is undone", 60, || net.app.tunnels().form().is_none().then_some(())).await;
    spare.sh("nft delete table inet cut");
    as_before(web, &waiting).await;
    as_before(spare, &before[2]).await;
    assert_eq!(page().as_deref(), Some("page 8080 of db"));
    say(begun, "the setup that could not connect left nothing");

    let port = spare.ask("manage.tunnel_prepare", json!({ "peer": null }))["wireguard"]["port"]
        .as_u64()
        .unwrap();
    spare.serve(&[&format!("udp,0.0.0.0,{port}")]);
    let taken = wait("the port is taken", 10, || {
        let records = spare.records();
        records.iter().any(|line| line.contains(&format!("0.0.0.0:{port} "))).then_some(records)
    })
    .await;
    net.fill(web, spare, 18022, (None, 22), vec![via()]).await;
    net.app.tunnels().start();
    let (steps, failure, left) = wait("the setup fails", 90, || match net.form().stage {
        TunnelStage::Running { .. } => None,
        TunnelStage::Failed { steps, failure, left } => Some((steps, failure, left)),
        other => panic!("{other:#?}"),
    })
    .await;
    let failed = steps.into_iter().find(|step| step.mark == StepMark::Failed).unwrap();
    println!("{}: {:?}\n{} {:?}", failed.title, failed.detail, failure.title, failure.detail);
    assert_eq!(failed.title, "Set up spare");
    assert_eq!(failed.detail.as_deref(), Some(&*format!("{port}/UDP on spare is in use by another program.")));
    assert_eq!(left, [""; 0]);
    net.app.tunnels().close();
    as_before(web, &waiting).await;
    as_before(spare, &taken).await;
    assert_eq!(page().as_deref(), Some("page 8080 of db"));
    say(begun, "the setup whose port was taken left nothing");

    let index = || db.sh("cat /sys/class/net/rokan0/ifindex");
    let (interface, identity) = (index(), db.identity());
    let prompt = net.uninstall(db).await;
    println!("{:?} {:?}", prompt.keeps_title, prompt.keeps);
    assert_eq!((prompt.stops.len(), prompt.keeps.len()), (0, 2));
    db.sh("[ ! -e /opt/rokan-agent ]");
    assert_eq!(page().as_deref(), Some("page 8080 of db"));
    assert_eq!(datagrams(), "50");
    net.install(&[db]).await;
    assert_eq!((index(), db.identity()), (interface, identity));
    net.reads(web, 45, &[tcp]).await;
    net.show(db).await;
    net.reads(db, 45, &[udp]).await;
    assert_eq!(page().as_deref(), Some("page 8080 of db"));
    say(begun, "the tunnel works without the agent of db, and a new one takes it up");

    let (_, whole) = net.delete(db, &net.list(db).rows[0]).await;
    assert!(!whole);
    assert_eq!(datagrams(), "0");
    say(begun, "the forward of db is deleted");
    net.show(web).await;
    net.reads(web, 45, &[tcp]).await;
    let (message, whole) = net.delete(web, &net.list(web).rows[0]).await;
    println!("{message}");
    assert!(whole);
    assert_eq!(page(), None);
    db.sh("for when in '' --permanent; do firewall-cmd $when --remove-masquerade; done; echo 0 >/proc/sys/net/ipv4/ip_forward");
    as_before(web, &before[0]).await;
    as_before(db, &before[1]).await;
    say(begun, "after the last one both hosts are as before the first");
    shut(net).await;
}

async fn shut(net: Net) {
    let app = net.app;
    tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
}
