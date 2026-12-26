//! Handwritten C-locale samples. Program stubs read only files in the fixture directory.

use super::*;
use FirewallChange::*;
use RuleAction::*;
use RuleProtocol::*;

fn sample(name: &str) -> String {
    fs::read_to_string(format!("tests/fixtures/firewall/{name}")).unwrap()
}

fn ufw() -> Fixture {
    let f = Fixture::new();
    let etc = f.dir.path().join("etc");
    fs::create_dir_all(etc.join("default")).unwrap();
    fs::create_dir_all(etc.join("ufw/applications.d")).unwrap();
    fs::write(etc.join("default/ufw"), sample("default/ufw")).unwrap();
    for name in ["openssh-server", "nginx"] {
        fs::write(etc.join("ufw/applications.d").join(name), sample(&format!("applications.d/{name}"))).unwrap();
    }
    fs::write(f.dir.path().join("status"), sample("ufw-status")).unwrap();
    fs::write(f.dir.path().join("version"), sample("ufw-version")).unwrap();
    fs::write(f.dir.path().join("added"), sample("ufw-added")).unwrap();
    fake(
        &f.dir,
        "ufw",
        r#"case "$*" in
  status) /bin/cat "$PATH/status" ;;
  version) /bin/cat "$PATH/version" ;;
  "show added") /bin/cat "$PATH/added" ;;
  *) exit 1 ;;
esac"#,
    );
    f
}

fn install_firewalld(f: &Fixture) {
    for name in ["list-all", "list-all-permanent", "info-service-ssh", "firewalld-version"] {
        fs::write(f.dir.path().join(name), sample(name)).unwrap();
    }
    fs::write(f.dir.path().join("zones"), "public\n  interfaces: eth0\n").unwrap();
    fake(
        &f.dir,
        "firewall-cmd",
        r#"case "$*" in
  --state) echo running ;;
  --get-policies) exit 0 ;;
  --version) /bin/cat "$PATH/firewalld-version" ;;
  --get-default-zone) echo public ;;
  --get-active-zones) /bin/cat "$PATH/zones" ;;
  --list-all) /bin/cat "$PATH/list-all" ;;
  "--permanent --list-all") /bin/cat "$PATH/list-all-permanent" ;;
  --info-service=ssh) /bin/cat "$PATH/info-service-ssh" ;;
  *) exit 1 ;;
esac"#,
    );
}

fn firewalld() -> Fixture {
    let f = Fixture::new();
    install_firewalld(&f);
    f
}

fn read(f: &Fixture, link: Option<&SshLink>) -> FirewallState {
    let request = ManageRequest::FirewallState { link: link.cloned() }.encode().unwrap();
    let body = f.ask(request.name(), std::str::from_utf8(&request.body()).unwrap());
    let reply = ManageReply::<FirewallState>::decode(&body).unwrap();
    let ManageReply::Data { data, truncated: false } = reply else {
        panic!("{reply:?}")
    };
    data
}

fn rule(action: RuleAction, ports: &[(u16, u16)], protocol: Option<RuleProtocol>, source: Option<&str>, label: Option<&str>) -> Rule {
    Rule {
        direction: Direction::In,
        action,
        ports: ports.iter().map(|&(from, to)| PortRange { from, to }).collect(),
        protocol,
        source: source.map(str::to_owned),
        label: label.map(str::to_owned),
        comment: None,
    }
}

fn rules(state: &FirewallState) -> Vec<Rule> {
    state
        .entries
        .iter()
        .filter_map(|entry| match entry {
            FirewallEntry::Rule { rule, .. } => Some(rule.clone()),
            FirewallEntry::Raw { .. } => None,
        })
        .collect()
}

fn flags(f: &Fixture, client: &str) -> Vec<(bool, bool)> {
    let link = SshLink {
        user: "root".into(),
        method: LoginMethod::Publickey,
        port: 22,
        client: client.into(),
    };
    read(f, Some(&link))
        .entries
        .into_iter()
        .filter_map(|entry| match entry {
            FirewallEntry::Rule { current, sole, .. } => Some((current, sole)),
            FirewallEntry::Raw { .. } => None,
        })
        .collect()
}

#[test]
fn ufw_rules_in_order() {
    let f = ufw();
    fs::create_dir_all(f.dir.path().join("var/run")).unwrap();
    fs::write(f.dir.path().join("var/run/docker.sock"), "").unwrap();
    let state = read(&f, None);
    assert_eq!(state.kind, Some(FirewallKind::Ufw));
    assert!(state.enabled && state.docker);
    assert_eq!(state.entries.len(), 7);
    let mut db = rule(Allow, &[(5432, 5432)], Some(Tcp), Some("10.0.0.0/8"), None);
    db.comment = Some("db from lan".into());
    assert_eq!(
        super::super::firewall::ufw::command(&db, true),
        [
            "prepend",
            "allow",
            "from",
            "10.0.0.0/8",
            "to",
            "any",
            "port",
            "5432",
            "proto",
            "tcp",
            "comment",
            "db from lan"
        ]
    );
    assert_eq!(
        rules(&state),
        [
            rule(Allow, &[(22, 22)], Some(Tcp), None, Some("OpenSSH")),
            rule(Allow, &[(80, 80), (443, 443)], Some(Tcp), None, None),
            rule(Deny, &[(123, 123)], Some(Udp), None, None),
            rule(Reject, &[(8000, 8010)], Some(Tcp), None, None),
            db,
            rule(Limit, &[(2222, 2222)], Some(Tcp), None, None),
            rule(Allow, &[], None, Some("2001:db8::/64"), None),
        ]
    );
}

#[test]
fn ufw_disabled_still_lists_rules() {
    let f = ufw();
    fs::write(f.dir.path().join("status"), "Status: inactive\n").unwrap();
    let state = read(&f, None);
    assert!(!state.enabled);
    assert_eq!(state.entries.len(), 7);
    assert_eq!(flags(&f, "198.51.100.24")[0], (true, false));
}

#[test]
fn ufw_default_policy_from_etc_default() {
    let f = ufw();
    let state = read(&f, None);
    assert_eq!((state.incoming, state.outgoing), (Some(Deny), Some(Allow)));
    fs::write(
        f.dir.path().join("etc/default/ufw"),
        "DEFAULT_INPUT_POLICY=ACCEPT\nDEFAULT_OUTPUT_POLICY=REJECT\n",
    )
    .unwrap();
    let state = read(&f, None);
    assert_eq!((state.incoming, state.outgoing), (Some(Allow), Some(Reject)));
    assert_eq!(flags(&f, "198.51.100.24")[0], (true, false));
}

#[test]
fn ufw_manage_builtins_is_a_note() {
    let f = ufw();
    fs::write(f.dir.path().join("etc/default/ufw"), "MANAGE_BUILTINS=yes\n").unwrap();
    assert_eq!(read(&f, None).notes, [FirewallNote::ManageBuiltins]);
}

#[test]
fn ufw_app_profile_with_spaces() {
    let f = ufw();
    fs::write(f.dir.path().join("etc/ufw/applications.d/dns"), "[DNS]\nports=53/tcp|53/udp\n").unwrap();
    fs::write(f.dir.path().join("added"), "ufw allow 'Nginx Full'\nufw allow DNS\n").unwrap();
    assert_eq!(
        rules(&read(&f, None)),
        [
            rule(Allow, &[(80, 80), (443, 443)], Some(Tcp), None, Some("Nginx Full")),
            rule(Allow, &[(53, 53)], None, None, Some("DNS"))
        ]
    );
}

#[test]
fn ufw_unknown_profile_is_raw() {
    let f = ufw();
    fs::write(f.dir.path().join("etc/ufw/applications.d/openssh-server"), "").unwrap();
    assert_eq!(
        read(&f, None).entries[0],
        FirewallEntry::Raw {
            text: "ufw allow OpenSSH".into()
        }
    );
}

#[test]
fn ufw_route_and_interface_rules_are_raw() {
    let f = ufw();
    let lines = ["ufw route allow in on eth0 out on eth1", "ufw allow in on eth0 to any port 22"];
    fs::write(f.dir.path().join("added"), lines.join("\n")).unwrap();
    assert_eq!(read(&f, None).entries, lines.map(|line| FirewallEntry::Raw { text: line.into() }));
}

#[test]
fn ufw_ipv6_rule() {
    let f = ufw();
    fs::write(f.dir.path().join("added"), "ufw allow from 2001:db8::/64 to any port 22 proto tcp").unwrap();
    assert_eq!(rules(&read(&f, None)), [rule(Allow, &[(22, 22)], Some(Tcp), Some("2001:db8::/64"), None)]);
    assert_eq!(flags(&f, "2001:db8::5"), [(true, true)]);
    assert_eq!(flags(&f, "2001:db8:0:1::5"), [(false, false)]);
}

#[test]
fn firewalld_services_ports_and_rich_rules() {
    let f = firewalld();
    let state = read(&f, None);
    assert!(state.enabled);
    assert_eq!(state.zone.as_deref(), Some("public"));
    assert_eq!(
        rules(&state),
        [
            rule(Allow, &[(22, 22)], Some(Tcp), None, Some("ssh")),
            rule(Allow, &[(80, 80)], Some(Tcp), None, None),
            rule(Allow, &[(6000, 6010)], Some(Udp), None, None),
            rule(Allow, &[(5432, 5432)], Some(Tcp), Some("10.0.0.0/8"), None),
            rule(Reject, &[(22, 22)], Some(Tcp), Some("2001:db8::/64"), Some("ssh")),
            rule(Drop, &[(53, 53)], Some(Udp), Some("192.0.2.1"), None),
        ]
    );
    assert_eq!(flags(&f, "198.51.100.24")[0], (true, true));
    fs::write(f.dir.path().join("list-all"), sample("list-all").replace("target: default", "target: ACCEPT")).unwrap();
    assert_eq!(flags(&f, "198.51.100.24")[0], (true, false));
}

#[test]
fn firewalld_complex_rich_rule_is_raw() {
    let f = firewalld();
    let state = read(&f, None);
    let sample = sample("list-all");
    let raw = sample
        .lines()
        .filter(|line| line.contains("priority=") || line.contains(" log "))
        .map(|line| FirewallEntry::Raw { text: line.trim().into() })
        .collect::<Vec<_>>();
    assert_eq!(&state.entries[6..], raw);
}

#[test]
fn firewalld_runtime_differs_is_a_note() {
    let f = firewalld();
    let state = read(&f, None);
    assert!(state.notes.contains(&FirewallNote::RuntimeDiffers));
    assert_eq!(state.entries.len(), 8);
    fs::write(f.dir.path().join("list-all-permanent"), sample("list-all").replace(" (active)", "")).unwrap();
    assert!(!read(&f, None).notes.contains(&FirewallNote::RuntimeDiffers));
}

#[test]
fn firewalld_not_running_is_disabled_and_empty() {
    let f = Fixture::new();
    fake(
        &f.dir,
        "firewall-cmd",
        r#"[ "$*" = --state ] || exit 1
echo 'not running' >&2
exit 252"#,
    );
    let state = read(&f, None);
    assert_eq!(state.kind, Some(FirewallKind::Firewalld));
    assert!(!state.enabled && state.entries.is_empty());
}

#[test]
fn firewalld_other_zones_and_notes() {
    let f = firewalld();
    fs::write(f.dir.path().join("zones"), "public\n  interfaces: eth0\ninternal\n  interfaces: eth1\n").unwrap();
    let state = read(&f, None);
    assert_eq!(state.other_zones, ["internal"]);
    assert_eq!(state.forwards.len(), 2);
    for note in [FirewallNote::Sources, FirewallNote::Interfaces, FirewallNote::Masquerade] {
        assert!(state.notes.contains(&note), "{note:?}");
    }
}

#[test]
fn both_installed_prefers_the_active_one() {
    let f = ufw();
    install_firewalld(&f);
    fs::write(f.dir.path().join("status"), "Status: inactive\n").unwrap();
    assert_eq!(read(&f, None).kind, Some(FirewallKind::Firewalld));
    fake(&f.dir, "firewall-cmd", "echo 'not running' >&2; exit 252");
    assert_eq!(read(&f, None).kind, Some(FirewallKind::Ufw));
    fs::write(f.dir.path().join("status"), "Status: active\n").unwrap();
    assert!(read(&f, None).enabled);
}

#[test]
fn neither_installed_has_no_kind() {
    let state = read(&Fixture::new(), None);
    assert_eq!(state.kind, None);
    assert!(!state.enabled && !state.docker && state.entries.is_empty());
    assert!(state.pending.is_none() && state.last.is_none());
}

#[test]
fn listener_matches_port_and_protocol() {
    let f = ufw();
    fs::write(f.dir.path().join("ss-output"), sample("ss")).unwrap();
    fake(&f.dir, "ss", r#"[ "$*" = "-H -ltnup" ] && /bin/cat "$PATH/ss-output""#);
    fs::write(
        f.dir.path().join("added"),
        "ufw allow 22/tcp\nufw allow 80,443/tcp\nufw allow 123/udp\nufw allow 6000:6010/udp\nufw allow 443",
    )
    .unwrap();
    let state = read(&f, None);
    let names = state
        .entries
        .iter()
        .map(|entry| match entry {
            FirewallEntry::Rule { listener, .. } => listener.as_deref(),
            _ => panic!("{entry:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(names, [Some("sshd"), Some("nginx"), None, Some("game"), Some("nginx")]);
}

#[test]
fn listeners_are_listed_once_with_their_service() {
    let f = Fixture::new();
    let more = r#"udp UNCONN 0 0 127.0.0.53%lo:53 0.0.0.0:* users:(("systemd-resolve",pid=12,fd=13))
udp UNCONN 0 0 [fe80::1]%eth0:546 [::]:* users:(("dhcp",pid=13,fd=5))
tcp LISTEN 0 9 [::ffff:127.0.0.1]:8080 *:* users:(("java",pid=14,fd=5))
tcp LISTEN 0 9 0.0.0.0:9000 0.0.0.0:* users:(("docker-proxy",pid=15,fd=4),("helper",pid=16,fd=4))
tcp LISTEN 0 9 192.0.2.1:9000 0.0.0.0:* users:(("app",pid=17,fd=4))
tcp LISTEN 0 64 0.0.0.0:2049 0.0.0.0:*
tcp LISTEN 0 9 0.0.0.0:http 0.0.0.0:*
udp UNCONN 0 0 *%eth0:67 *:* users:(("dhcpd",pid=18,fd=4))
"#;
    fs::write(f.dir.path().join("ss-output"), sample("ss") + more).unwrap();
    fake(&f.dir, "ss", r#"[ "$*" = "-H -ltnup" ] && /bin/cat "$PATH/ss-output""#);
    for (pid, group) in [
        (559, "0::/system.slice/ssh.service"),
        (730, "12:cpu:/\n1:name=systemd:/system.slice/system-nginx.slice/nginx@a.service/worker"),
        (12, "0::/system.slice/systemd-resolved.service"),
        (13, "0::/user.slice/user-0.slice/user@0.service/app.slice/dhcp.service"),
        (14, "0::/system.slice/docker-1.scope/system.slice/java.service"),
        (15, "0::/docker/1/system.slice/app.service"),
        (16, "0::/custom.slice/helper.service"),
        (17, "0::/init.scope"),
    ] {
        let directory = f.dir.path().join("proc").join(pid.to_string());
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("cgroup"), format!("{group}\n")).unwrap();
    }
    let request = ManageRequest::ListenList.encode().unwrap();
    let ManageReply::Data { data, .. } = ManageReply::<Vec<Listener>>::decode(&f.ask(request.name(), "")).unwrap() else {
        panic!()
    };
    let rows: Vec<_> = data
        .iter()
        .map(|row| {
            let address = row.address.map(|address| address.to_string());
            let text = |text: &Option<String>| text.clone().unwrap_or_default();
            format!("{} {:?} {} {} {}", row.port, row.protocol, text(&address), text(&row.process), text(&row.unit))
        })
        .collect();
    assert_eq!(
        rows,
        [
            "22 Tcp  sshd ssh.service",
            "22 Udp  other ",
            "53 Udp 127.0.0.53 systemd-resolve systemd-resolved.service",
            "67 Udp  dhcpd ",
            "123 Tcp  other ",
            "443 Tcp  nginx nginx@a.service",
            "546 Udp fe80::1 dhcp ",
            "2049 Tcp   ",
            "6004 Udp  game ",
            "8080 Tcp 127.0.0.1 java ",
            "9000 Tcp  docker-proxy, helper helper.service",
            "9000 Tcp 192.0.2.1 app ",
        ]
    );
    fs::remove_file(f.dir.path().join("ss")).unwrap();
    assert_eq!(error(&f.ask(request.name(), "")), ManageError::UNAVAILABLE);
}

#[test]
fn current_rule_is_marked() {
    let f = ufw();
    fs::write(
        f.dir.path().join("added"),
        "ufw limit 22/tcp\nufw allow from 198.51.100.0/24\nufw deny 22\nufw allow 22/udp\nufw allow 23\nufw allow from 198.51.101.0/24",
    )
    .unwrap();
    assert_eq!(
        flags(&f, "::ffff:198.51.100.24"),
        [(true, false), (true, false), (false, false), (false, false), (false, false), (false, false)]
    );
    assert!(read(&f, None).entries.iter().all(|entry| matches!(
        entry,
        FirewallEntry::Rule {
            current: false,
            sole: false,
            ..
        }
    )));
    fs::write(f.dir.path().join("added"), "ufw allow from ::/0\nufw allow from 0.0.0.0/0").unwrap();
    assert_eq!(flags(&f, "::ffff:198.51.100.24"), [(false, false), (true, true)]);
}

#[test]
fn sole_marks_the_rule_whose_removal_trips_the_check() {
    let f = ufw();
    assert_eq!(flags(&f, "198.51.100.24")[0], (true, true));
    fs::write(f.dir.path().join("added"), "ufw allow 22\nufw allow 20:25/tcp").unwrap();
    assert_eq!(flags(&f, "198.51.100.24"), [(true, false), (true, false)]);
}

#[test]
fn current_is_not_marked_with_several_active_zones() {
    let f = firewalld();
    for zones in ["public\n  interfaces: eth0\nwork\n  interfaces: eth1\n", "work\n  interfaces: eth1\n", ""] {
        fs::write(f.dir.path().join("zones"), zones).unwrap();
        assert_eq!(flags(&f, "198.51.100.24")[0], (false, false));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn mac_firewall_and_certs_are_unavailable() {
    let mut f = Fixture::new();
    f.server_mut().manager.proc.clear();
    for program in ["ufw", "firewall-cmd", "ss", "certbot"] {
        fake(&f.dir, program, r#"echo called >> "$PATH/args""#);
    }
    for (name, body) in [
        ("manage.firewall_state", "{}"),
        ("manage.guarded_apply", r#"{"change":{"firewall":{"change":"disable"}},"force":false}"#),
        ("manage.guarded_confirm", r#"{"id":"1"}"#),
        ("manage.guarded_revert", r#"{"id":"1"}"#),
        ("manage.cert_list", ""),
        ("manage.cert_renew", r#"{"name":"example.org","mode":"test"}"#),
        ("manage.cert_renew_view", ""),
        (
            "manage.cert_issue",
            r#"{"domains":["example.org"],"validation":"http","email":null,"staging":false,"renew":null,"site":{"name":"web","revision":1,"port":8443,"redirect":true,"hsts":true,"http2":true}}"#,
        ),
        ("manage.cert_issue_view", r#"{"id":null}"#),
        ("manage.cert_issue_continue", r#"{"id":"a","abort":true}"#),
        ("manage.cert_issue_deploy", r#"{"cert":"a"}"#),
    ] {
        assert_eq!(error(&f.ask(name, body)), ManageError::UNAVAILABLE);
    }
    assert!(!f.dir.path().join("args").exists());
}

#[test]
fn firewall_version_is_reported() {
    let f = ufw();
    assert_eq!(read(&f, None).version, "0.36.2");
    fs::write(f.dir.path().join("version"), "").unwrap();
    assert_eq!(read(&f, None).version, "");
    let f = firewalld();
    assert_eq!(read(&f, None).version, "2.3.1");
    fs::remove_file(f.dir.path().join("firewalld-version")).unwrap();
    assert_eq!(read(&f, None).version, "");
}

fn disk(f: &Fixture) -> PathBuf {
    f.dir.path().join("data/firewall")
}

fn editing(lines: &str) -> Fixture {
    let mut f = ufw();
    f.server_mut().manager.firewall_confirm = Duration::from_secs(1);
    let root = f.dir.path();
    fs::write(root.join("etc/ufw/user.rules"), lines).unwrap();
    fs::write(root.join("etc/ufw/user6.rules"), "original v6").unwrap();
    fs::write(root.join("etc/ufw/ufw.conf"), "ENABLED=yes\n").unwrap();
    fs::write(root.join("args"), "").unwrap();
    fake(
        &f.dir,
        "ufw",
        r#"d=$PATH
rules=$d/etc/ufw/user.rules
case "$*" in
  status) /bin/cat "$d/status"; exit ;;
  version) /bin/cat "$d/version"; exit ;;
  "show added") /bin/cat "$rules"; exit ;;
esac
echo "$*" >> "$d/args"
[ -s "$d/data/firewall/pending.json" ] && [ -f "$d/data/firewall/restore/user.rules" ] || exit 9
echo recorded > "$d/order"
if [ -f "$d/after-error" ]; then echo > "$d/data/firewall/restore/after.fail-sync"; fi
if [ -f "$d/fail" ] && [ "$*" = "$(/bin/cat "$d/fail")" ]; then echo "fixture failed" >&2; exit 1; fi
if [ -f "$d/slow" ] && [ "$*" = "allow 80/tcp" ]; then /bin/sleep 6; fi
case "$*" in
  reload) exit 0 ;;
  disable) echo 'ENABLED=no' > "$d/etc/ufw/ufw.conf"; echo 'Status: inactive' > "$d/status" ;;
  "--force enable") echo 'ENABLED=yes' > "$d/etc/ufw/ufw.conf"; echo 'Status: active' > "$d/status" ;;
  "--force delete "*) shift 2; /usr/bin/grep -Fvx "ufw $*" "$rules" > "$d/next"; /bin/mv "$d/next" "$rules" ;;
  *) [ "$1" != prepend ] || shift
     echo "ufw $*" | /usr/bin/sed 's|10.0.0.5/8|10.0.0.0/8|g' >> "$rules" ;;
esac"#,
    );
    fake(
        &f.dir,
        "iptables-restore",
        r#"echo "iptables-restore $*" >> "$PATH/args"
/bin/cat >> "$PATH/args"
if [ -f "$PATH/fail-nat" ]; then echo 'nat failed' >&2; exit 2; fi"#,
    );
    f
}

fn firewalld_edit(active: bool, enabled: bool) -> Fixture {
    let mut f = firewalld();
    f.server_mut().manager.firewall_confirm = Duration::from_secs(1);
    let root = f.dir.path();
    fs::write(root.join("args"), "").unwrap();
    fs::write(root.join("active"), if active { "active" } else { "inactive" }).unwrap();
    fs::write(root.join("enabled"), if enabled { "enabled" } else { "disabled" }).unwrap();
    for name in ["runtime", "permanent"] {
        fs::write(root.join(name), "80/tcp\nssh\n").unwrap();
    }
    fake(
        &f.dir,
        "systemctl",
        r#"case "$*" in
  "is-active firewalld") /bin/cat "$PATH/active"; [ "$(/bin/cat "$PATH/active")" = active ] || exit 3 ;;
  "is-enabled firewalld") /bin/cat "$PATH/enabled"; [ "$(/bin/cat "$PATH/enabled")" = enabled ] || exit 1 ;;
  "disable --now firewalld") echo "$*" >> "$PATH/args"; if [ -f "$PATH/replay" ]; then /bin/cp "$PATH/list-all-permanent" "$PATH/list-all"; fi ;;
  *) echo "$*" >> "$PATH/args" ;;
esac"#,
    );
    fake(
        &f.dir,
        "firewall-cmd",
        r#"d=$PATH
case "$*" in
 --get-policies|"--permanent --get-policies") if [ -e "$d/out" ];then echo rokan-out;fi;exit 0 ;;
 "--permanent --new-policy=rokan-out") echo "$*" >> "$d/args";: > "$d/out"; exit ;;
 "--permanent --delete-policy=rokan-out") echo "$*" >> "$d/args";/bin/rm -f "$d/out"; exit ;;
 "--permanent --zone=public --set-target="*|"--permanent --policy=rokan-out --add-"*) echo "$*" >> "$d/args"; exit ;;
 "--permanent --zone=public --get-target") echo default;exit ;;
 --reload) echo "$*" >> "$d/args"; if [ -e "$d/fail-reload" ];then /bin/rm "$d/fail-reload";exit 1;fi;exit 0;;
 --version) /bin/cat "$d/firewalld-version"; exit ;;
 --state) if [ "$(/bin/cat "$d/active")" = active ]; then echo running; else echo 'not running' >&2; exit 252; fi; exit ;;
 --get-default-zone) echo public; exit ;;
 --get-active-zones) /bin/cat "$d/zones"; exit ;;
 --list-all-zones) /bin/cat "$d/list-all"; exit ;;
 --list-all) /bin/cat "$d/list-all"; exit ;;
 "--permanent --list-all") /bin/cat "$d/list-all-permanent"; exit ;;
 --info-service=ssh) /bin/cat "$d/info-service-ssh"; exit ;;
 "--zone=public --list-ports") /usr/bin/grep / "$d/runtime"; exit 0 ;;
 "--permanent --zone=public --list-ports") /usr/bin/grep / "$d/permanent"; exit 0 ;;
esac
within() { /usr/bin/awk -v "item=$item" -v "op=$1" '
  function high(s) { sub(/^[0-9]+-/, "", s); return s + 0 }
  function kind(s) { return s ~ /^[0-9]/ ? substr(s, length(s) - 2) : s }
  function inside(a, b) { return kind(a) == kind(b) && a + 0 >= b + 0 && high(a) <= high(b) }
  op == "has" && inside(item, $0) { found = 1 }
  op == "without" && !inside($0, item)
  END { exit op == "has" && !found }' "$file"; }
if [ -f "$d/replay" ]; then
  [ "$#" = 2 ] || exit 9
  echo "$*" >> "$d/args"
  [ ! -f "$d/drop" ] || exit 0
  case "$2" in
    --add-port=*) echo "  ports: ${2#*=}" >> "$d/list-all" ;;
    --add-rich-rule=*) echo "  rich rules:" >> "$d/list-all"; echo "    ${2#*=}" >> "$d/list-all" ;;
    --add-service=*) echo "  services: ${2#*=}" >> "$d/list-all" ;;
    *) exit 9 ;;
  esac
  exit
fi
if [ -f "$d/delay" ] && [ "$2" = --query-port=443/tcp ]; then /bin/sleep 1; fi
file=$d/runtime
for arg in "$@"; do
  case "$arg" in
    --permanent) file=$d/permanent ;;
    --zone=public|--policy=rokan-out) ;;
    --*-masquerade) op=$arg;item=masquerade ;;
    --query-*|--add-*|--remove-*) op=$arg; item=${arg#*=} ;;
    *) exit 9 ;;
  esac
done
case "$op" in
 --query-*) within has; exit ;;
esac
echo "$*" >> "$d/args"
if [ -f "$d/fail" ] && [ "$file" = "$d/permanent" ] && [ "$op" = "$(/bin/cat "$d/fail")" ]; then echo 'commit failed' >&2; exit 1; fi
if [ -f "$d/fail-undo" ] && [ "$op" = --remove-port=443/tcp ]; then echo 'undo failed' >&2; exit 1; fi
case "$op" in
 --add-*) within without > "$d/next"; /bin/mv "$d/next" "$file"; echo "$item" >> "$file" ;;
 --remove-*) within without > "$d/next"; /bin/mv "$d/next" "$file" ;;
 *) exit 8 ;;
esac"#,
    );
    f
}

fn tcp(port: u16) -> Rule {
    rule(Allow, &[(port, port)], Some(Tcp), None, None)
}
fn add(port: u16) -> FirewallChange {
    Add { rule: tcp(port), first: false }
}
fn delete(port: u16) -> FirewallChange {
    Delete { rule: tcp(port) }
}
fn replace(old: u16, new: u16) -> FirewallChange {
    Replace {
        old: tcp(old),
        new: tcp(new),
        first: true,
    }
}
fn link(client: &str) -> SshLink {
    SshLink {
        user: "root".into(),
        method: LoginMethod::Publickey,
        port: 22,
        client: client.into(),
    }
}

fn ask_change(f: &Fixture, request: ManageRequest) -> Vec<u8> {
    let request = request.encode().unwrap();
    f.ask(request.name(), std::str::from_utf8(&request.body()).unwrap())
}

fn apply_with(f: &Fixture, change: FirewallChange, link: Option<SshLink>, force: bool) -> Result<PendingChange, ManageError> {
    let reply = ask_change(
        f,
        ManageRequest::GuardedApply {
            change: GuardedChange::Firewall { change },
            link,
            force,
        },
    );
    match ManageReply::decode(&reply).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

fn apply(f: &Fixture, change: FirewallChange) -> Result<PendingChange, ManageError> {
    apply_with(f, change, Some(link("198.51.100.24")), false)
}

fn confirm(f: &Fixture, id: &str) -> Result<(), ManageError> {
    let reply = ask_change(f, ManageRequest::GuardedConfirm { id: id.into() });
    match ManageReply::decode(&reply).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

fn revert(f: &Fixture, id: &str) -> Result<Reverted, ManageError> {
    let reply = ask_change(f, ManageRequest::GuardedRevert { id: id.into() });
    match ManageReply::decode(&reply).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

fn contents(f: &Fixture) -> String {
    fs::read_to_string(f.dir.path().join("etc/ufw/user.rules")).unwrap()
}
fn cleared(f: &Fixture) {
    assert!(!disk(f).join("pending.json").exists());
    assert!(!disk(f).join("restore").exists());
}

fn wait_for_revert(f: &Fixture) {
    let until = Instant::now() + Duration::from_secs(4);
    while disk(f).join("restore").exists() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn confirm_keeps_the_change() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    assert_eq!(read(&f, None).pending.unwrap().id, p.id);
    assert_eq!(confirm(&f, "wrong"), Err(ManageError::NotFound));
    assert_eq!(revert(&f, "wrong"), Err(ManageError::NotFound));
    confirm(&f, &p.id).unwrap();
    cleared(&f);
    assert_eq!(contents(&f), "ufw allow 80/tcp\n");
}

#[test]
fn revert_restores_files_and_reloads() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    assert!(!revert(&f, &p.id).unwrap().other_changes);
    assert_eq!(contents(&f), "");
    assert!(f.args().ends_with("reload\n"));
    cleared(&f);
}

#[test]
fn deadline_reverts_without_confirmation() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    assert_eq!(p.seconds, 1);
    wait_for_revert(&f);
    let last = read(&f, None).last.unwrap();
    assert_eq!(last.id, p.id);
    assert_eq!(last.kind, LastKind::AutoReverted { other_changes: false });
    assert_eq!(contents(&f), "");
}

#[test]
fn pending_blocks_a_second_change() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    assert_eq!(apply(&f, add(81)), Err(ManageError::Busy));
    confirm(&f, &p.id).unwrap();
}

#[test]
fn confirm_after_deadline_is_not_found() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    std::thread::sleep(Duration::from_millis(1050));
    assert_eq!(confirm(&f, &p.id), Err(ManageError::NotFound));
    assert_eq!(contents(&f), "");
}

#[test]
fn record_is_on_disk_before_the_command_runs() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    assert!(f.dir.path().join("order").exists());
    confirm(&f, &p.id).unwrap();
}

fn crash(midway: bool) {
    let f = editing("ufw allow 80/tcp\n");
    let path = disk(&f);
    fs::create_dir_all(path.join("restore")).unwrap();
    for name in ["ufw/user.rules", "ufw/user6.rules", "ufw/ufw.conf", "default/ufw"] {
        let src = f.dir.path().join("etc").join(name);
        fs::copy(&src, path.join("restore").join(src.file_name().unwrap())).unwrap();
        if midway {
            fs::write(src, "interrupted").unwrap();
        }
    }
    let change = PendingChange {
        id: "interrupted".into(),
        seconds: 60,
        change: GuardedChange::Firewall { change: add(443) },
    };
    let bytes = ManageReply::Data {
        data: (change, 0u64, Some(FirewallKind::Ufw)),
        truncated: false,
    }
    .encode()
    .unwrap();
    fs::write(path.join("pending.json"), bytes).unwrap();
    crate::manage::guard::recover(&f.server.manager);
    cleared(&f);
    assert_eq!(contents(&f), "ufw allow 80/tcp\n");
    assert_eq!(fs::read_to_string(f.dir.path().join("etc/ufw/user6.rules")).unwrap(), "original v6");
    assert_eq!(fs::read_to_string(f.dir.path().join("etc/default/ufw")).unwrap(), sample("default/ufw"));
    assert_eq!(f.args(), "reload\n");
}

#[test]
fn recover_after_crash_before_execution() {
    crash(false);
}
#[test]
fn recover_after_crash_mid_execution() {
    crash(true);
}

#[test]
fn failed_command_reverts_immediately() {
    let f = editing("");
    fs::write(f.dir.path().join("fail"), "allow 80/tcp").unwrap();
    assert!(matches!(apply(&f, add(80)), Err(ManageError::Failed { .. })));
    assert_eq!(f.args(), "allow 80/tcp\nreload\n");
    cleared(&f);
    fs::remove_file(f.dir.path().join("fail")).unwrap();
    fs::write(f.dir.path().join("slow"), "").unwrap();
    assert_eq!(apply(&f, add(80)), Err(ManageError::Timeout));
    cleared(&f);
    fs::write(f.dir.path().join("etc/ufw/ufw.conf"), "").unwrap();
    assert_eq!(apply(&f, add(443)), Err(ManageError::Invalid));
    assert!(!f.args().contains("443"));
}

#[test]
fn revert_failure_is_reported_and_kept() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    fs::write(f.dir.path().join("fail"), "reload").unwrap();
    assert!(matches!(revert(&f, &p.id), Err(ManageError::RevertFailed { .. })));
    assert!(matches!(read(&f, None).last.unwrap().kind, LastKind::RevertFailed { .. }));
    assert!(disk(&f).join("restore/user.rules").exists());
    assert!(disk(&f).join("pending.json").exists());
    assert_eq!(confirm(&f, &p.id), Err(ManageError::NotFound));
}

#[test]
fn retry_revert_clears_the_record() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    fs::write(f.dir.path().join("fail"), "reload").unwrap();
    assert!(matches!(revert(&f, &p.id), Err(ManageError::RevertFailed { .. })));
    fs::remove_file(f.dir.path().join("fail")).unwrap();
    assert!(!revert(&f, &p.id).unwrap().other_changes);
    cleared(&f);
    assert!(read(&f, None).last.is_none());
}

#[test]
fn revert_notes_other_changes() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    fs::write(f.dir.path().join("etc/ufw/user6.rules"), "other").unwrap();
    assert!(revert(&f, &p.id).unwrap().other_changes);
    assert_eq!(fs::read_to_string(f.dir.path().join("etc/ufw/user6.rules")).unwrap(), "original v6");
}

#[test]
fn firewalld_apply_is_runtime_only() {
    let f = firewalld_edit(true, true);
    let p = apply(&f, add(443)).unwrap();
    assert_eq!(f.args(), "--zone=public --add-port=443/tcp\n");
    revert(&f, &p.id).unwrap();
}

#[test]
fn firewalld_confirm_repeats_with_permanent() {
    let f = firewalld_edit(true, true);
    let p = apply(&f, add(443)).unwrap();
    confirm(&f, &p.id).unwrap();
    assert_eq!(f.args(), "--zone=public --add-port=443/tcp\n--permanent --zone=public --add-port=443/tcp\n");
}

#[test]
fn firewalld_revert_runs_the_inverse() {
    let f = firewalld_edit(true, true);
    let p = apply(&f, delete(80)).unwrap();
    revert(&f, &p.id).unwrap();
    assert_eq!(f.args(), "--zone=public --remove-port=80/tcp\n--zone=public --add-port=80/tcp\n");
}

#[test]
fn firewalld_commit_failure_reverts_runtime() {
    let f = firewalld_edit(true, true);
    fs::write(f.dir.path().join("fail"), "--add-port=443/tcp").unwrap();
    let p = apply(&f, replace(80, 443)).unwrap();
    assert!(matches!(confirm(&f, &p.id), Err(ManageError::Failed { .. })));
    for file in ["runtime", "permanent"] {
        assert_eq!(fs::read_to_string(f.dir.path().join(file)).unwrap(), "ssh\n80/tcp\n");
    }
    cleared(&f);
    fs::write(f.dir.path().join("fail"), "--add-port=80/udp").unwrap();
    let both = Replace {
        old: tcp(80),
        new: rule(Allow, &[(80, 80)], None, None, None),
        first: false,
    };
    let p = apply(&f, both).unwrap();
    assert!(matches!(confirm(&f, &p.id), Err(ManageError::Failed { .. })));
    for file in ["runtime", "permanent"] {
        assert_eq!(fs::read_to_string(f.dir.path().join(file)).unwrap(), "ssh\n80/tcp\n");
    }
    let p = apply(&f, replace(80, 443)).unwrap();
    fs::write(f.dir.path().join("fail-undo"), "").unwrap();
    assert!(matches!(revert(&f, &p.id), Err(ManageError::RevertFailed { .. })));
    assert!(fs::read_to_string(f.dir.path().join("runtime")).unwrap().contains("80/tcp"));
    fs::remove_file(f.dir.path().join("fail-undo")).unwrap();
    revert(&f, &p.id).unwrap();
    cleared(&f);
}

#[test]
fn firewalld_replace_commit_and_revert() {
    for commit in [true, false] {
        let f = firewalld_edit(true, true);
        let p = apply(&f, replace(80, 443)).unwrap();
        if commit {
            confirm(&f, &p.id).unwrap();
        } else {
            revert(&f, &p.id).unwrap();
        }
        let start = "--zone=public --remove-port=80/tcp\n--zone=public --add-port=443/tcp\n";
        let end = if commit {
            "--permanent --zone=public --remove-port=80/tcp\n--permanent --zone=public --add-port=443/tcp\n"
        } else {
            "--zone=public --add-port=80/tcp\n--zone=public --remove-port=443/tcp\n"
        };
        assert_eq!(f.args(), format!("{start}{end}"));
    }
}

#[test]
fn firewalld_replace_leaves_what_both_rules_have() {
    let wider = |ports: &[(u16, u16)], protocol| Replace {
        old: tcp(80),
        new: rule(Allow, ports, protocol, None, None),
        first: false,
    };
    for (change, added) in [(wider(&[(80, 80)], None), "80/udp"), (wider(&[(80, 80), (443, 443)], Some(Tcp)), "443/tcp")] {
        for commit in [true, false] {
            let f = firewalld_edit(true, true);
            let read = |name: &str| fs::read_to_string(f.dir.path().join(name)).unwrap();
            let (before, after) = ("80/tcp\nssh\n", format!("80/tcp\nssh\n{added}\n"));
            let p = apply(&f, change.clone()).unwrap();
            assert_eq!((read("runtime"), read("permanent")), (after.clone(), before.into()));
            let expected = if commit {
                confirm(&f, &p.id).unwrap();
                after
            } else {
                revert(&f, &p.id).unwrap();
                before.into()
            };
            assert_eq!((read("runtime"), read("permanent")), (expected.clone(), expected));
            assert!(!f.args().contains("80/tcp"), "{}", f.args());
        }
    }
}

#[test]
fn firewalld_undo_restores_the_ports_a_new_range_took_in() {
    let both = Replace {
        old: tcp(80),
        new: rule(Allow, &[(80, 80), (70, 90)], Some(Tcp), None, None),
        first: false,
    };
    let range = Add {
        rule: rule(Allow, &[(70, 90), (4000, 4000)], Some(Tcp), None, None),
        first: false,
    };
    for (change, last) in [(both, "--add-port=70-90/tcp"), (range, "--add-port=4000/tcp")] {
        for commit in [true, false] {
            let f = firewalld_edit(true, true);
            let files = ["runtime", "permanent"].map(|name| f.dir.path().join(name));
            for file in &files {
                fs::write(file, "ssh\n5000/tcp\n80/udp\n80/tcp\n").unwrap();
            }
            let p = apply(&f, change.clone()).unwrap();
            fs::write(&files[0], fs::read_to_string(&files[0]).unwrap().replace("5000/tcp\n", "")).unwrap();
            if commit {
                fs::write(f.dir.path().join("fail"), last).unwrap();
                assert!(matches!(confirm(&f, &p.id), Err(ManageError::Failed { .. })));
            } else {
                revert(&f, &p.id).unwrap();
            }
            assert_eq!(fs::read_to_string(&files[0]).unwrap(), "ssh\n80/udp\n80/tcp\n");
            assert_eq!(fs::read_to_string(&files[1]).unwrap(), "ssh\n5000/tcp\n80/udp\n80/tcp\n");
            cleared(&f);
        }
    }
}

#[test]
fn firewalld_commit_adds_a_shared_target_the_permanent_rules_lack() {
    let f = firewalld_edit(true, true);
    let permanent = f.dir.path().join("permanent");
    fs::write(&permanent, "ssh\n").unwrap();
    let change = Replace {
        old: tcp(80),
        new: rule(Allow, &[(80, 80)], None, None, None),
        first: false,
    };
    let p = apply(&f, change).unwrap();
    confirm(&f, &p.id).unwrap();
    assert_eq!(fs::read_to_string(&permanent).unwrap(), "ssh\n80/tcp\n80/udp\n");
}

#[test]
fn replace_deletes_then_adds() {
    let f = editing("ufw allow 80/tcp\n");
    let p = apply(&f, replace(80, 443)).unwrap();
    assert_eq!(f.args(), "--force delete allow 80/tcp\nprepend allow 443/tcp\n");
    confirm(&f, &p.id).unwrap();
}

#[test]
fn replace_revert_restores_the_old_rule() {
    let f = editing("ufw allow 80/tcp\n");
    let p = apply(&f, replace(80, 443)).unwrap();
    assert_eq!(contents(&f), "ufw allow 443/tcp\n");
    revert(&f, &p.id).unwrap();
    assert_eq!(contents(&f), "ufw allow 80/tcp\n");
}

#[test]
fn replace_keeps_the_old_rule_when_the_add_fails() {
    let f = editing("ufw allow 80/tcp\n");
    fs::write(f.dir.path().join("fail"), "prepend allow 443/tcp").unwrap();
    assert!(matches!(apply(&f, replace(80, 443)), Err(ManageError::Failed { .. })));
    assert_eq!(contents(&f), "ufw allow 80/tcp\n");
    cleared(&f);
}

#[test]
fn replace_missing_old_or_existing_new_is_conflict() {
    let f = editing("ufw allow 80/tcp\nufw allow 443/tcp\n");
    for change in [replace(80, 443), replace(81, 82)] {
        assert_eq!(apply(&f, change), Err(ManageError::Conflict));
    }
    assert!(f.args().is_empty());
}

#[test]
fn firewalld_enable_and_disable_arguments() {
    for (active, cmd) in [(false, "enable"), (true, "disable")] {
        let f = firewalld_edit(active, false);
        let p = apply(&f, if active { Disable } else { Enable { allow_ssh: false } }).unwrap();
        confirm(&f, &p.id).unwrap();
        assert_eq!(f.args(), format!("{cmd} --now firewalld\n"));
    }
}

#[test]
fn firewalld_revert_restores_active_and_enabled() {
    for active in [true, false] {
        for enabled in [true, false] {
            let f = firewalld_edit(active, enabled);
            let p = apply(&f, if active { Disable } else { Enable { allow_ssh: false } }).unwrap();
            revert(&f, &p.id).unwrap();
            let run = if active { "start" } else { "stop" };
            let boot = if enabled { "enable" } else { "disable" };
            assert!(f.args().ends_with(&format!("{run} firewalld\n{boot} firewalld\n")));
        }
    }
}

#[test]
fn firewalld_enable_skips_the_check() {
    let f = firewalld_edit(false, true);
    let p = apply(&f, Enable { allow_ssh: true }).unwrap();
    assert_eq!(f.args(), "enable --now firewalld\n");
    confirm(&f, &p.id).unwrap();
}

#[test]
fn changes_proceed_with_manage_builtins_and_runtime_differs() {
    let f = editing("");
    fs::write(f.dir.path().join("etc/default/ufw"), "MANAGE_BUILTINS=yes").unwrap();
    for f in [f, firewalld_edit(true, false)] {
        assert!(!read(&f, None).notes.is_empty());
        let p = apply(&f, add(443)).unwrap();
        confirm(&f, &p.id).unwrap();
    }
}

#[test]
fn rejects_actions_the_backend_lacks() {
    for (f, action) in [(editing(""), Drop), (firewalld_edit(true, false), Deny), (firewalld_edit(true, true), Limit)] {
        assert_eq!(
            apply(
                &f,
                Add {
                    rule: Rule { action, ..tcp(443) },
                    first: false
                }
            ),
            Err(ManageError::Invalid)
        );
        assert!(f.args().is_empty());
    }
}

#[test]
fn adding_an_existing_rule_is_conflict() {
    assert_eq!(apply(&editing("ufw allow 80/tcp\n"), add(80)), Err(ManageError::Conflict));
}

#[test]
fn deleting_a_missing_rule_is_conflict() {
    assert_eq!(apply(&editing(""), delete(80)), Err(ManageError::Conflict));
}

#[test]
fn raw_entries_cannot_be_deleted_or_replaced() {
    let f = editing("ufw allow in on eth0 to any port 22 proto tcp\n");
    for change in [delete(22), replace(22, 80)] {
        assert_eq!(apply(&f, change), Err(ManageError::Conflict));
    }
    assert!(f.args().is_empty());
}

#[test]
fn deleting_the_only_ssh_allow_is_locked_out() {
    let f = editing("ufw allow 22/tcp\n");
    assert_eq!(apply(&f, delete(22)), Err(ManageError::SshLockout));
    assert!(f.args().is_empty());
    cleared(&f);
}

#[test]
fn force_skips_the_check_and_still_needs_confirmation() {
    let f = editing("ufw allow 22/tcp\n");
    apply_with(&f, delete(22), Some(link("198.51.100.24")), true).unwrap();
    assert_eq!(contents(&f), "");
    wait_for_revert(&f);
    assert_eq!(contents(&f), "ufw allow 22/tcp\n");
}

#[test]
fn replace_is_checked_against_the_resulting_rules() {
    let f = editing("ufw allow 22/tcp\n");
    assert_eq!(apply(&f, replace(22, 23)), Err(ManageError::SshLockout));
    let p = apply(
        &f,
        Replace {
            old: tcp(22),
            new: Rule { action: Limit, ..tcp(22) },
            first: false,
        },
    )
    .unwrap();
    confirm(&f, &p.id).unwrap();
}

#[test]
fn another_allow_rule_permits_deletion() {
    let f = editing("ufw allow 22/tcp\nufw allow 20:25/tcp\n");
    let p = apply(&f, delete(22)).unwrap();
    confirm(&f, &p.id).unwrap();
}

#[test]
fn limit_rule_counts_as_allow() {
    let f = editing("ufw limit 22/tcp\n");
    assert_eq!(
        apply(
            &f,
            Delete {
                rule: Rule { action: Limit, ..tcp(22) }
            }
        ),
        Err(ManageError::SshLockout)
    );
}

#[test]
fn source_restriction_must_cover_the_client() {
    let f = editing("ufw allow 22/tcp\nufw allow from 198.51.101.0/24\n");
    assert_eq!(apply(&f, delete(22)), Err(ManageError::SshLockout));
}

fn inactive(f: &Fixture) {
    fs::write(f.dir.path().join("status"), "Status: inactive\n").unwrap();
    fs::write(f.dir.path().join("etc/ufw/ufw.conf"), "ENABLED=no\n").unwrap();
}

#[test]
fn default_allow_or_disabled_is_not_checked() {
    for disabled in [true, false] {
        let f = editing("ufw allow 22/tcp\n");
        if disabled {
            inactive(&f);
        } else {
            fs::write(f.dir.path().join("etc/default/ufw"), "DEFAULT_INPUT_POLICY=ACCEPT").unwrap();
        }
        let p = apply(&f, delete(22)).unwrap();
        confirm(&f, &p.id).unwrap();
    }
}

#[test]
fn adding_rules_is_never_blocked() {
    let f = editing("");
    let p = apply(&f, add(443)).unwrap();
    confirm(&f, &p.id).unwrap();
    let profile = Rule {
        label: Some("OpenSSH".into()),
        ..tcp(22)
    };
    let p = apply(&f, Add { rule: profile, first: false }).unwrap();
    assert!(f.args().ends_with("allow OpenSSH\n"));
    confirm(&f, &p.id).unwrap();
}

#[test]
fn no_link_skips_the_check() {
    let f = editing("ufw allow 22/tcp\n");
    let p = apply_with(&f, delete(22), None, false).unwrap();
    confirm(&f, &p.id).unwrap();
}

#[test]
fn firewalld_check_needs_a_single_active_zone() {
    let f = firewalld_edit(true, false);
    let change = Delete {
        rule: Rule {
            label: Some("ssh".into()),
            ..tcp(22)
        },
    };
    assert_eq!(apply(&f, change.clone()), Err(ManageError::SshLockout));
    fs::write(f.dir.path().join("zones"), "public\nwork\n").unwrap();
    let p = apply(&f, change).unwrap();
    confirm(&f, &p.id).unwrap();
}

#[test]
fn precheck_handles_ipv6_and_mapped_clients() {
    for (client, net, other) in [
        ("::ffff:198.51.100.24", "198.51.100.0/24", "2001:db8::/64"),
        ("2001:db8::5", "2001:db8::/64", "198.51.100.0/24"),
    ] {
        let f = editing(&format!("ufw allow 22/tcp\nufw allow from {other}\n"));
        assert_eq!(apply_with(&f, delete(22), Some(link(client)), false), Err(ManageError::SshLockout));
        let f = editing(&format!("ufw allow 22/tcp\nufw allow from {net}\n"));
        let p = apply_with(&f, delete(22), Some(link(client)), false).unwrap();
        confirm(&f, &p.id).unwrap();
    }
}

#[test]
fn enable_with_allow_ssh_adds_the_rule_first() {
    let f = editing("");
    inactive(&f);
    let p = apply(&f, Enable { allow_ssh: true }).unwrap();
    assert_eq!(f.args(), "allow 22/tcp\n--force enable\n");
    confirm(&f, &p.id).unwrap();
}

#[test]
fn enable_without_link_never_adds_a_rule() {
    let f = editing("");
    inactive(&f);
    let p = apply_with(&f, Enable { allow_ssh: true }, None, false).unwrap();
    assert_eq!(f.args(), "--force enable\n");
    confirm(&f, &p.id).unwrap();
}

#[test]
fn enable_and_added_rule_revert_together() {
    let f = editing("");
    inactive(&f);
    let p = apply(&f, Enable { allow_ssh: true }).unwrap();
    revert(&f, &p.id).unwrap();
    assert_eq!(contents(&f), "");
    assert_eq!(fs::read_to_string(f.dir.path().join("etc/ufw/ufw.conf")).unwrap(), "ENABLED=no\n");
    assert!(f.args().ends_with("disable\n"));
}

#[test]
fn added_rule_matches_after_normalization() {
    let f = editing("");
    let mut r = Rule {
        source: Some("10.0.0.5/8".into()),
        ..tcp(5432)
    };
    let p = apply(&f, Add { rule: r.clone(), first: false }).unwrap();
    confirm(&f, &p.id).unwrap();
    r.source = Some("10.0.0.0/8".into());
    let p = apply(&f, Delete { rule: r }).unwrap();
    confirm(&f, &p.id).unwrap();
    assert!(contents(&f).is_empty());
}

#[test]
fn rejects_bad_ports_ranges_and_sources() {
    let f = editing("");
    for r in [
        tcp(0),
        rule(Allow, &[(23, 22)], Some(Tcp), None, None),
        Rule {
            source: Some("10.0.0.1/33".into()),
            ..tcp(80)
        },
        Rule {
            source: Some("--rootdir=/tmp".into()),
            ..tcp(80)
        },
        Rule {
            label: Some("--rootdir=/tmp".into()),
            ..tcp(80)
        },
        Rule {
            label: Some("OpenSSH".into()),
            ..tcp(80)
        },
    ] {
        assert_eq!(apply(&f, Add { rule: r, first: false }), Err(ManageError::Invalid));
    }
    assert!(f.args().is_empty());
}

#[test]
fn rejects_more_than_15_ports() {
    let f = editing("");
    let r = Rule {
        direction: Direction::In,
        ports: (1..=16).map(|p| PortRange { from: p, to: p }).collect(),
        ..tcp(80)
    };
    assert_eq!(apply(&f, Add { rule: r, first: false }), Err(ManageError::Invalid));
}

#[test]
fn comment_rules() {
    let f = editing("");
    for c in ["x".repeat(81), "-a".into(), "'".into(), "\"".into(), "\\".into(), "\n".into()] {
        let r = Rule { comment: Some(c), ..tcp(80) };
        assert_eq!(apply(&f, Add { rule: r, first: false }), Err(ManageError::Invalid));
    }
    assert!(f.args().is_empty());
}

#[test]
fn upgrade_is_busy_while_pending() {
    let f = editing("");
    let p = apply(&f, add(443)).unwrap();
    let mut stream = f.stream("agent.upgrade", "{}");
    let mut head = String::new();
    stream.read_line(&mut head).unwrap();
    assert_eq!(head, "error busy\n");
    confirm(&f, &p.id).unwrap();
}

#[test]
fn disable_replays_runtime_only_and_checks_result() {
    for drop_write in [true, false] {
        let f = firewalld_edit(true, true);
        let root = f.dir.path();
        let rich = r#"rule family="ipv4" source address="192.0.2.0/24" log prefix="local ssh " accept"#;
        let permanent = "public (active)\n  ports: 80/tcp\n";
        fs::write(root.join("list-all-permanent"), permanent).unwrap();
        fs::write(
            root.join("list-all"),
            format!("{permanent}  ports: 2222/tcp\n  services: ssh\n  rich rules:\n    {rich}\n"),
        )
        .unwrap();
        fs::write(root.join("replay"), "").unwrap();
        let p = apply(&f, Disable).unwrap();
        if drop_write {
            fs::write(root.join("drop"), "").unwrap();
            assert!(matches!(revert(&f, &p.id), Err(ManageError::RevertFailed { .. })));
            fs::remove_file(root.join("drop")).unwrap();
        }
        revert(&f, &p.id).unwrap();
        let args = f.args();
        for item in ["port=2222/tcp", "service=ssh", &format!("rich-rule={rich}")] {
            assert!(args.contains(&format!("--zone=public --add-{item}\n")), "{args}");
        }
        assert!(!args.contains("--permanent") && !args.contains("--add-port=80/tcp"));
    }
}

#[test]
fn undo_continues_after_one_query_times_out() {
    let f = firewalld_edit(true, true);
    let mut recovery = f.server.manager.clone();
    recovery.limits.timeout = Duration::from_millis(400);
    let mut new = tcp(443);
    new.ports.push(PortRange { from: 8443, to: 8443 });
    let p = apply(
        &f,
        Replace {
            old: tcp(80),
            new,
            first: false,
        },
    )
    .unwrap();
    fs::write(f.dir.path().join("delay"), "").unwrap();
    assert!(matches!(crate::manage::guard::revert(&recovery, &p.id), Err(ManageError::RevertFailed { .. })));
    assert!(f.args().ends_with("--add-port=80/tcp\n--zone=public --remove-port=8443/tcp\n"));
    fs::remove_file(f.dir.path().join("delay")).unwrap();
    revert(&f, &p.id).unwrap();
    assert!(f.args().ends_with("--remove-port=443/tcp\n"));
}

#[test]
fn automatic_revert_retries_failed_reload() {
    let f = editing("");
    fs::write(f.dir.path().join("fail"), "reload").unwrap();
    let p = apply(&f, add(80)).unwrap();
    let until = Instant::now() + Duration::from_secs(4);
    while !disk(&f).join("last.json").exists() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(confirm(&f, &p.id), Err(ManageError::NotFound));
    fs::remove_file(f.dir.path().join("fail")).unwrap();
    wait_for_revert(&f);
    assert_eq!(read(&f, None).last.unwrap().kind, LastKind::AutoReverted { other_changes: false });
    assert_eq!(f.args().matches("reload").count(), 2);
}

#[test]
fn unreadable_auxiliary_files_do_not_block_restore() {
    for marker in ["after", "other-changes", "other-changes.fail-sync"] {
        let f = editing("");
        let p = apply(&f, add(80)).unwrap();
        let path = disk(&f).join("restore").join(marker);
        if path.exists() {
            fs::remove_file(&path).unwrap();
        }
        fs::create_dir(path).unwrap();
        assert!(revert(&f, &p.id).unwrap().other_changes);
        assert_eq!(contents(&f), "");
        assert!(f.args().ends_with("reload\n"));
    }
}

#[test]
fn failed_snapshot_still_exposes_retry() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    fs::write(f.dir.path().join("fail"), "reload").unwrap();
    assert!(revert(&f, &p.id).is_err());
    fs::write(f.dir.path().join("status"), "broken").unwrap();
    assert_eq!(read(&f, None).last.unwrap().id, p.id);
    fs::remove_file(f.dir.path().join("ufw")).unwrap();
    fs::remove_file(disk(&f).join("last.json")).unwrap();
    assert!(matches!(read(&f, None).last.unwrap().kind, LastKind::RevertFailed { .. }));
}

#[test]
fn published_pending_without_timer_is_retryable() {
    let f = editing("");
    fs::create_dir_all(disk(&f)).unwrap();
    fs::set_permissions(disk(&f), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(disk(&f).join("pending.fail-sync"), "").unwrap();
    assert!(apply(&f, add(80)).is_err());
    assert!(f.args().is_empty());
    let state = read(&f, None);
    let last = state.last.unwrap();
    assert_eq!(state.pending.unwrap().id, last.id);
    assert_eq!(last.kind, LastKind::RevertFailed { message: String::new() });
}

#[test]
fn committed_change_survives_cleanup_failure() {
    let f = editing("");
    let p = apply(&f, add(80)).unwrap();
    fs::rename(disk(&f).join("restore"), disk(&f).join("moved")).unwrap();
    confirm(&f, &p.id).unwrap();
    assert!(!disk(&f).join("pending.json").exists());
    assert_eq!(contents(&f), "ufw allow 80/tcp\n");
}

#[test]
fn early_revert_is_distinct_and_not_stale() {
    let f = editing("");
    apply(&f, add(80)).unwrap();
    crate::manage::guard::recover(&f.server.manager);
    let last = read(&f, None).last.unwrap();
    assert!(matches!(last.kind, LastKind::Unconfirmed { .. }));
    let p = apply(&f, add(80)).unwrap();
    confirm(&f, &p.id).unwrap();
    assert!(read(&f, None).last.is_none());
}

#[test]
fn source_free_rich_rules_round_trip() {
    let f = firewalld();
    fs::write(
        f.dir.path().join("list-all"),
        r#"public
  rich rules:
    rule port port="443" protocol="tcp" reject
    rule service name="ssh" drop
    rule priority="1" port port="443" protocol="tcp" reject
"#,
    )
    .unwrap();
    let state = read(&f, None);
    assert_eq!(
        rules(&state),
        vec![
            rule(Reject, &[(443, 443)], Some(Tcp), None, None),
            rule(Drop, &[(22, 22)], Some(Tcp), None, Some("ssh"))
        ]
    );
    assert!(matches!(state.entries[2], FirewallEntry::Raw { .. }));
}

#[test]
fn ufw_limits_files_and_profile_directory() {
    let f = editing("");
    let etc = f.dir.path().join("etc");
    let path = etc.join("ufw/user6.rules");
    fs::File::create(&path).unwrap().set_len(16 << 20).unwrap();
    assert!(apply(&f, add(80)).is_err());
    fs::write(path, "").unwrap();
    let default = etc.join("default/ufw");
    fs::remove_file(&default).unwrap();
    symlink(etc.join("ufw/ufw.conf"), &default).unwrap();
    assert!(crate::manage::firewall::state(&f.server.manager, None).is_err());
    fs::remove_file(default).unwrap();
    let profile = etc.join("ufw/applications.d");
    for i in 0..9 {
        fs::File::create(profile.join(i.to_string())).unwrap().set_len(1 << 20).unwrap();
    }
    assert!(crate::manage::firewall::state(&f.server.manager, None).is_err());
    for i in 0..513 {
        fs::write(profile.join(i.to_string()), "").unwrap();
    }
    assert!(crate::manage::firewall::state(&f.server.manager, None).is_err());
}

#[test]
fn invalid_existing_comments_are_raw() {
    let f = ufw();
    let lines = ["-bad", "foo\\bar", &"x".repeat(81), "two words"].map(|s| format!("ufw allow 80/tcp comment '{s}'"));
    fs::write(f.dir.path().join("added"), lines.join("\n")).unwrap();
    assert_eq!(rules(&read(&f, None)).len(), 1);
}

#[test]
fn digest_publish_failure_restores_and_preserves_warning() {
    let f = editing("");
    fs::write(f.dir.path().join("after-error"), "").unwrap();
    fs::write(f.dir.path().join("fail"), "reload").unwrap();
    assert!(matches!(apply(&f, add(80)), Err(ManageError::RevertFailed { .. })));
    assert_eq!(contents(&f), "");
    let id = read(&f, None).pending.unwrap().id;
    fs::remove_file(f.dir.path().join("fail")).unwrap();
    assert!(revert(&f, &id).unwrap().other_changes);
}

#[test]
fn exhausted_retries_leave_manual_recovery_available() {
    let f = editing("");
    fs::write(f.dir.path().join("fail"), "reload").unwrap();
    let p = apply(&f, add(80)).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while f.server.manager.firewall_write.lock().unwrap().is_some() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(f.args().matches("reload").count(), 11);
    let state = read(&f, None);
    assert!(matches!(state.last.unwrap().kind, LastKind::RevertFailed { .. }));
    assert_eq!(state.pending.unwrap().id, p.id);
    fs::remove_file(f.dir.path().join("fail")).unwrap();
    revert(&f, &p.id).unwrap();
    cleared(&f);
}

fn forward(address: Option<&str>) -> Forward {
    Forward {
        protocol: Tcp,
        port: 9090,
        source: None,
        to_port: 90,
        to_address: address.map(str::to_owned),
    }
}
fn limited(source: &str, address: Option<&str>) -> Forward {
    Forward {
        source: Some(source.into()),
        ..forward(address)
    }
}
fn routed(f: &Fixture) -> PathBuf {
    let base = f.dir.path();
    for file in ["before.rules", "before6.rules", "sysctl.conf"] {
        fs::write(base.join("etc/ufw").join(file), if file == "before.rules" { "*filter\nCOMMIT\n" } else { "" }).unwrap();
    }
    fs::create_dir_all(base.join("proc/sys/net/ipv4")).unwrap();
    fs::write(base.join("proc/sys/net/ipv4/ip_forward"), "1\n").unwrap();
    base.join("etc/ufw/before.rules")
}
#[test]
fn ufw_direction_policy_and_forward_recovery() {
    let f = editing("");
    let root = f.dir.path();
    let policy = Policy {
        direction: Direction::In,
        action: PolicyAction::Deny,
    };
    assert_eq!(apply(&f, policy), Err(ManageError::SshLockout));
    let p = apply(
        &f,
        Policy {
            direction: Direction::Out,
            action: PolicyAction::Reject,
        },
    )
    .unwrap();
    assert!(f.args().contains("default reject outgoing"));
    revert(&f, &p.id).unwrap();
    let rule = Rule {
        direction: Direction::Out,
        ..tcp(22)
    };
    let p = apply(
        &f,
        Add {
            rule: rule.clone(),
            first: false,
        },
    )
    .unwrap();
    assert!(f.args().contains("allow out 22/tcp"));
    assert_eq!(rules(&read(&f, None)), [rule]);
    assert_eq!(flags(&f, "192.0.2.1"), [(false, false)]);
    revert(&f, &p.id).unwrap();
    let ufw = root.join("etc/ufw");
    let sys = root.join("proc/sys/net/ipv4");
    fs::create_dir_all(&sys).unwrap();
    fs::write(sys.join("ip_forward"), "0\n").unwrap();
    fs::write(ufw.join("sysctl.conf"), "#net/ipv4/ip_forward=1\nkeep=yes\n").unwrap();
    for (v, proto) in [("", "icmp"), ("6", "ipv6-icmp")] {
        fs::write(ufw.join(format!("before{v}.rules")),format!("*filter\n-A ufw{v}-before-input -p {proto} --icmp{v}-type echo-request -j ACCEPT\n-A ufw{v}-before-forward -p {proto} --icmp{v}-type echo-request -j ACCEPT\nCOMMIT\n")).unwrap();
    }
    let p = apply(&f, Ping { block: true }).unwrap();
    for file in ["before.rules", "before6.rules"] {
        let text = fs::read_to_string(ufw.join(file)).unwrap();
        assert_eq!(text.matches("-j DROP").count(), 1);
        assert!(text.lines().nth(2).unwrap().ends_with("ACCEPT"));
    }
    assert_eq!(read(&f, None).ping_blocked, Some(true));
    revert(&f, &p.id).unwrap();
    assert_eq!(read(&f, None).ping_blocked, Some(false));
    for addr in ["127.0.0.2", "::1", "bad"] {
        assert_eq!(apply(&f, AddForward { forward: forward(Some(addr)) }), Err(ManageError::Invalid));
    }
    let dest = forward(Some("192.0.2.20"));
    let p = apply(&f, AddForward { forward: dest.clone() }).unwrap();
    let before = fs::read_to_string(ufw.join("before.rules")).unwrap();
    assert!(before.contains("*nat") && before.contains("DNAT --to-destination 192.0.2.20:90") && before.contains("MASQUERADE"));
    assert!(before.contains(
        "-A ufw-before-forward -p tcp -d 192.0.2.20 --dport 90 -m conntrack --ctstate DNAT --ctorigdstport 9090 -m comment --comment rokan-forward -j ACCEPT\nCOMMIT\n"
    ));
    assert_eq!(read(&f, None).forwards, [dest]);
    fs::write(sys.join("ip_forward"), "1\n").unwrap();
    revert(&f, &p.id).unwrap();
    assert_eq!(fs::read_to_string(sys.join("ip_forward")).unwrap(), "0\n");
    assert!(fs::read_to_string(ufw.join("before.rules")).unwrap().starts_with("*filter"));
    assert_eq!(fs::read_to_string(ufw.join("sysctl.conf")).unwrap(), "#net/ipv4/ip_forward=1\nkeep=yes\n");
}
#[test]
fn firewalld_permanent_and_runtime_changes() {
    let f = firewalld_edit(true, true);
    let root = f.dir.path();
    fs::write(root.join("list-all-permanent"), sample("list-all").replace(" (active)", "")).unwrap();
    fs::create_dir_all(root.join("etc/firewalld")).unwrap();
    fs::write(root.join("etc/firewalld/firewalld.conf"), "FirewallBackend=iptables\n").unwrap();
    fake(&f.dir, "fail2ban-client", "exit 0");
    let target = Policy {
        direction: Direction::In,
        action: PolicyAction::Allow,
    };
    fs::write(root.join("fail-reload"), "").unwrap();
    assert!(apply(&f, target).is_err());
    assert!(f.args().contains("--set-target=ACCEPT\n--reload\n"));
    assert!(f.args().contains("--set-target=default\n--reload\nrestart fail2ban"));
    let change = Add {
        rule: Rule {
            direction: Direction::Out,
            ..tcp(80)
        },
        first: false,
    };
    fs::write(root.join("firewalld-version"), "0.8.9").unwrap();
    assert_eq!(apply(&f, change.clone()), Err(ManageError::UNAVAILABLE));
    fs::write(root.join("firewalld-version"), "1.0.1").unwrap();
    let p = apply(&f, change).unwrap();
    assert!(f.args().contains("--new-policy=rokan-out"));
    assert!(f.args().contains("--add-ingress-zone=HOST"));
    assert!(f.args().contains("--add-egress-zone=ANY"));
    assert!(f.args().contains("--policy=rokan-out --add-rich-rule=rule port"));
    revert(&f, &p.id).unwrap();
    assert!(f.args().contains("--delete-policy=rokan-out"));
    let p = apply(
        &f,
        AddForward {
            forward: forward(Some("192.0.2.5")),
        },
    )
    .unwrap();
    assert!(f.args().contains("--add-forward-port=port=9090:proto=tcp:toport=90:toaddr=192.0.2.5"));
    assert!(f.args().contains("--add-masquerade"));
    revert(&f, &p.id).unwrap();
    let p = apply(&f, Ping { block: true }).unwrap();
    confirm(&f, &p.id).unwrap();
    assert!(f.args().contains("--permanent --zone=public --add-icmp-block=echo-request"));
}

#[test]
fn a_link_range_must_fit_in_the_rule() {
    let f = editing("ufw allow from 2001:db8::/32 to any port 22 proto tcp\n");
    assert_eq!(flags(&f, "2001:db8:1::/48")[0], (true, true));
}

#[test]
fn a_port_belongs_to_a_forward_or_to_a_tunnel() {
    let f = editing("");
    let base = f.dir.path();
    fs::create_dir_all(base.join("run/systemd/system")).unwrap();
    for file in ["before.rules", "before6.rules", "sysctl.conf"] {
        fs::write(base.join("etc/ufw").join(file), if file == "before.rules" { "*filter\nCOMMIT\n" } else { "" }).unwrap();
    }
    fs::create_dir_all(base.join("proc/sys/net/ipv4")).unwrap();
    fs::write(base.join("proc/sys/net/ipv4/ip_forward"), "1\n").unwrap();
    let key = String::from(rokan_collect::tunnel::PublicKey::from_raw(&[7; 32]).unwrap());
    let peer = |protocol: &str, port: u16| {
        format!(
            r#"{{"key":"{key}","host":null,"name":"","dial":"192.0.2.1:1","kind":{{"direct":{{"transport":"quic"}}}},"rules":[{{"id":1,"protocol":"{protocol}","side":{{"entry":{{"port":{port},"source":null}}}},"opened":false,"service":null}}]}}"#
        )
    };
    let save = |port: u16, peers: &str| {
        fs::create_dir_all(base.join("data/tunnels")).unwrap();
        fs::write(
            base.join("data/tunnels/state.json"),
            format!(r#"{{"revision":1,"port":{port},"peers":[{peers}]}}"#),
        )
        .unwrap();
    };
    save(9090, "");
    assert_eq!(apply(&f, AddForward { forward: forward(None) }), Err(ManageError::Conflict));
    save(20000, &peer("tcp", 9090));
    assert_eq!(apply(&f, AddForward { forward: forward(None) }), Err(ManageError::Conflict));
    for other in [peer("udp", 9090), peer("tcp", 9091)] {
        save(20000, &other);
        let pending = apply(&f, AddForward { forward: forward(None) }).unwrap();
        revert(&f, &pending.id).unwrap();
    }
    let pending = apply(&f, AddForward { forward: forward(None) }).unwrap();
    confirm(&f, &pending.id).unwrap();
    fs::set_permissions(base.join("data/tunnels"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(base.join("data/tunnels/key"), rokan_tunnel::generate().0).unwrap();
    let ask = |peer: &str| error(&f.ask("manage.tunnel_apply", &format!(r#"{{"revision":1,"peer":{peer}}}"#)));
    assert_eq!(ask(&peer("tcp", 9090)), ManageError::Conflict);
    for free in [peer("udp", 9090), peer("tcp", 9092)] {
        assert_eq!(ask(&free), ManageError::NotFound, "past the check, no directory for the unit");
    }
    save(20000, &peer("tcp", 9090));
    assert_eq!(ask(&peer("tcp", 9090)), ManageError::NotFound, "an entry that exists is not compared");
}

#[test]
fn a_wireguard_entry_and_its_forward_share_a_port() {
    use rokan_collect::tunnel::{TunnelOffer, TunnelState};
    let f = editing("");
    routed(&f);
    super::wireguard::tools(&f);
    let ask = |name: &str, json: &str| f.ask(name, json);
    let state = |body: Vec<u8>| match ManageReply::<TunnelState>::decode(&body).unwrap() {
        ManageReply::Data { data, .. } => data,
        ManageReply::Error(error) => panic!("{error:?}"),
    };
    let peer = |revision: u64, rules: &str| {
        let key = String::from(rokan_collect::tunnel::PublicKey::from_raw(&[7; 32]).unwrap());
        let kind = r#"{"wire_guard":{"key":"BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=","address":"10.86.0.7"}}"#;
        let peer = format!(r#"{{"key":"{key}","host":null,"name":"","dial":null,"kind":{kind},"opened":null,"rules":[{rules}]}}"#);
        state(ask(
            "manage.tunnel_apply",
            &format!(r#"{{"revision":{revision},"peer":{peer},"address":"10.86.0.100"}}"#),
        ))
    };
    let entry = r#"{"id":1,"protocol":"tcp","side":{"entry":{"port":9090,"source":null}},"opened":false,"service":null}"#;
    let first = peer(0, entry);
    let to = || forward(Some("10.86.0.7"));
    let pending = apply(&f, AddForward { forward: to() }).unwrap();
    confirm(&f, &pending.id).unwrap();
    let without = peer(first.revision, "");
    assert_eq!(peer(without.revision, entry).tunnels, first.tunnels, "the forward may be there first");
    let offer = ManageReply::<TunnelOffer>::decode(&ask("manage.tunnel_prepare", r#"{"peer":null}"#)).unwrap();
    let ManageReply::Data { data: offer, .. } = offer else { panic!() };
    let mut own = to();
    own.port = offer.wireguard.port.unwrap();
    assert_eq!(
        apply(&f, AddForward { forward: own }),
        Err(ManageError::Conflict),
        "WireGuard itself listens there"
    );
}

#[test]
fn reload_requires_saved_runtime() {
    for change in [
        Policy {
            direction: Direction::In,
            action: PolicyAction::Allow,
        },
        Add {
            rule: Rule {
                direction: Direction::Out,
                ..tcp(80)
            },
            first: false,
        },
    ] {
        let f = firewalld_edit(true, true);
        assert!(read(&f, None).notes.contains(&FirewallNote::RuntimeDiffers));
        assert_eq!(apply(&f, change), Err(ManageError::RuntimeDiffers));
        assert!(!f.args().contains("--reload") && !f.args().contains("--new-policy") && !f.args().contains("--set-target"));
    }
}

#[test]
fn forward_scope_and_last_route() {
    let f = editing("");
    let base = f.dir.path();
    let ufw = base.join("etc/ufw");
    let sys = base.join("proc/sys/net/ipv4/ip_forward");
    fs::create_dir_all(sys.parent().unwrap()).unwrap();
    fs::write(&sys, "0\n").unwrap();
    fs::write(ufw.join("sysctl.conf"), "net.ipv4.ip_forward=0\n").unwrap();
    let rules = "*filter\nCOMMIT\n";
    for name in ["before.rules", "before6.rules"] {
        fs::write(ufw.join(name), rules).unwrap();
    }
    for address in [None, Some("192.0.2.2")] {
        let p = apply(&f, AddForward { forward: forward(address) }).unwrap();
        confirm(&f, &p.id).unwrap();
        assert!(!f.args().contains("allow"), "{}", f.args());
        if address.is_none() {
            assert!(
                fs::read_to_string(ufw.join("before.rules"))
                    .unwrap()
                    .contains("--ctstate DNAT --ctorigdstport 9090")
            );
            assert_eq!(fs::read_to_string(ufw.join("sysctl.conf")).unwrap(), "net.ipv4.ip_forward=0\n");
        } else {
            fs::write(&sys, "1\n").unwrap();
        }
        let p = apply(&f, DeleteForward { forward: forward(address) }).unwrap();
        confirm(&f, &p.id).unwrap();
        assert_eq!(fs::read_to_string(&sys).unwrap(), "0\n");
        assert_eq!(fs::read_to_string(ufw.join("sysctl.conf")).unwrap(), "net.ipv4.ip_forward=0\n");
        assert_eq!(fs::read_to_string(ufw.join("before.rules")).unwrap(), rules);
    }
}

#[test]
fn forward_sources_are_checked() {
    let ufw = editing("");
    let before = routed(&ufw);
    let rules = fs::read_to_string(&before).unwrap();
    let firewalld = firewalld_edit(true, true);
    for (f, source, address) in [
        (&ufw, "10.0.0", None),
        (&ufw, "10.0.0.0/33", None),
        (&ufw, "2001:db8::/32", None),
        (&ufw, "2001:db8::/32", Some("192.0.2.20")),
        (&firewalld, "2001:db8::/32", Some("192.0.2.20")),
        (&firewalld, "10.0.0.0/8", Some("2001:db8::1")),
        (&firewalld, "any", None),
    ] {
        let forward = limited(source, address);
        assert_eq!(apply(f, AddForward { forward }), Err(ManageError::Invalid), "{source} {address:?}");
    }
    assert_eq!(fs::read_to_string(before).unwrap(), rules);
    assert!(!firewalld.args().contains("forward-port"));
}

#[test]
fn ufw_forward_with_a_source() {
    let f = editing("");
    let before = routed(&f);
    let rules = fs::read_to_string(&before).unwrap();
    for (address, target) in [(None, "REDIRECT --to-ports 90"), (Some("192.0.2.20"), "DNAT --to-destination 192.0.2.20:90")] {
        let p = apply(
            &f,
            AddForward {
                forward: limited("10.0.0.5/8", address),
            },
        )
        .unwrap();
        confirm(&f, &p.id).unwrap();
        let text = fs::read_to_string(&before).unwrap();
        assert!(
            text.contains(&format!("-A rokan-prerouting -s 10.0.0.0/8 -p tcp --dport 9090 -j {target}\n")),
            "{text}"
        );
        assert_eq!(read(&f, None).forwards, [limited("10.0.0.0/8", address)]);
        for source in [forward(address), limited("192.0.2.0/24", address)] {
            assert_eq!(apply(&f, AddForward { forward: source.clone() }), Err(ManageError::Conflict));
            assert_eq!(apply(&f, DeleteForward { forward: source }), Err(ManageError::Conflict));
        }
        let p = apply(
            &f,
            DeleteForward {
                forward: limited("10.1.2.3/8", address),
            },
        )
        .unwrap();
        confirm(&f, &p.id).unwrap();
        assert_eq!(fs::read_to_string(&before).unwrap(), rules);
    }
}

#[test]
fn ufw_nat_block_reads_with_and_without_sources() {
    let f = editing("");
    let before = routed(&f);
    let block = "# BEGIN Rokan forwards\n*nat\n:PREROUTING ACCEPT [0:0]\n:POSTROUTING ACCEPT [0:0]\n\
                 :rokan-prerouting - [0:0]\n:rokan-postrouting - [0:0]\n\
                 -A PREROUTING -j rokan-prerouting\n-A POSTROUTING -j rokan-postrouting\n\
                 -A rokan-prerouting -p tcp --dport 9090 -j REDIRECT --to-ports 90\n\
                 -A rokan-prerouting -s 192.0.2.1 -p udp --dport 9091 -j REDIRECT --to-ports 91\n\
                 COMMIT\n# END Rokan forwards\n*filter\nCOMMIT\n";
    fs::write(&before, block).unwrap();
    let second = Forward {
        protocol: Udp,
        port: 9091,
        to_port: 91,
        ..limited("192.0.2.1", None)
    };
    assert_eq!(read(&f, None).forwards, [forward(None), second]);
    let free = Forward { port: 9092, ..forward(None) };
    for (from, to, error) in [
        ("-s 192.0.2.1 ", "-s 192.0.2.1/8 ", ManageError::Conflict),
        ("-s 192.0.2.1 ", "-s 192.0.2.1  ", ManageError::Conflict),
        ("-s 192.0.2.1 ", "-s 2001:db8::1 ", ManageError::Invalid),
        ("-s 192.0.2.1 ", "! -s 192.0.2.1 ", ManageError::Invalid),
        ("-A PREROUTING -j rokan-prerouting\n", "", ManageError::Conflict),
        ("rokan-prerouting -", "PREROUTING -", ManageError::Conflict),
    ] {
        fs::write(&before, block.replace(from, to)).unwrap();
        assert_eq!(apply(&f, AddForward { forward: free.clone() }), Err(error), "{to}");
    }
    let old = "# BEGIN Rokan forwards\n*nat\n:PREROUTING ACCEPT [0:0]\n:POSTROUTING ACCEPT [0:0]\n\
               -A PREROUTING -p tcp --dport 9090 -j REDIRECT --to-ports 90\nCOMMIT\n# END Rokan forwards\n*filter\nCOMMIT\n";
    fs::write(&before, old).unwrap();
    assert_eq!(apply(&f, AddForward { forward: free }), Err(ManageError::Conflict));
}

#[test]
fn ufw_empties_the_nat_chains_before_the_reload_once_no_forward_is_left() {
    const EMPTY: &str = "iptables-restore -n\n*nat\n:rokan-prerouting - [0:0]\n:rokan-postrouting - [0:0]\nCOMMIT\nreload\n";
    let f = editing("");
    let before = routed(&f);
    let other = Forward { port: 9091, ..forward(None) };
    let done = |change: FirewallChange| {
        fs::write(f.dir.path().join("args"), "").unwrap();
        let p = apply(&f, change).unwrap();
        confirm(&f, &p.id).unwrap();
        f.args()
    };
    assert_eq!(done(AddForward { forward: forward(None) }), "reload\n");
    assert_eq!(done(AddForward { forward: other.clone() }), "reload\n");
    assert_eq!(done(DeleteForward { forward: other }), "reload\n");
    let block = fs::read_to_string(&before).unwrap();
    assert_eq!(done(DeleteForward { forward: forward(None) }), EMPTY);

    let p = apply(&f, AddForward { forward: forward(None) }).unwrap();
    fs::write(f.dir.path().join("args"), "").unwrap();
    revert(&f, &p.id).unwrap();
    assert_eq!(f.args(), EMPTY);

    done(AddForward { forward: forward(None) });
    fs::write(f.dir.path().join("fail-nat"), "").unwrap();
    let failed = ManageError::Failed {
        message: "nat failed\n".into(),
    };
    assert_eq!(apply(&f, DeleteForward { forward: forward(None) }), Err(failed));
    assert_eq!(fs::read_to_string(&before).unwrap(), block);
    fs::remove_file(f.dir.path().join("fail-nat")).unwrap();
    done(DeleteForward { forward: forward(None) });
    let p = apply(&f, AddForward { forward: forward(None) }).unwrap();
    fs::write(f.dir.path().join("fail-nat"), "").unwrap();
    assert!(matches!(revert(&f, &p.id), Err(ManageError::RevertFailed { .. })));
    assert!(f.args().ends_with(EMPTY));
}

#[test]
fn firewalld_forward_with_a_source() {
    let f = firewalld_edit(true, true);
    let root = f.dir.path();
    for (source, wanted, address, line) in [
        (
            "10.0.0.5/8",
            "10.0.0.0/8",
            Some("192.0.2.5"),
            r#"rule family="ipv4" source address="10.0.0.0/8" forward-port port="9090" protocol="tcp" to-port="90" to-addr="192.0.2.5""#,
        ),
        (
            "2001:db8::/32",
            "2001:db8::/32",
            None,
            r#"rule family="ipv6" source address="2001:db8::/32" forward-port port="9090" protocol="tcp" to-port="90""#,
        ),
    ] {
        fs::write(root.join("args"), "").unwrap();
        let add = AddForward {
            forward: limited(source, address),
        };
        let p = apply(&f, add.clone()).unwrap();
        assert!(f.args().contains(&format!("--zone=public --add-rich-rule={line}\n")), "{}", f.args());
        assert_eq!(f.args().contains("--add-masquerade"), address.is_some());
        assert!(!f.args().contains("--permanent"));
        revert(&f, &p.id).unwrap();
        assert!(f.args().contains(&format!("--zone=public --remove-rich-rule={line}\n")));
        let p = apply(&f, add).unwrap();
        confirm(&f, &p.id).unwrap();
        assert!(f.args().contains(&format!("--permanent --zone=public --add-rich-rule={line}\n")));
        for name in ["list-all", "list-all-permanent"] {
            fs::write(root.join(name), format!("public\n  rich rules:\n    {line}\n")).unwrap();
        }
        let state = read(&f, None);
        assert_eq!(state.forwards, [limited(wanted, address)]);
        assert!(state.entries.is_empty());
        assert_eq!(apply(&f, AddForward { forward: forward(None) }), Err(ManageError::Conflict));
        let p = apply(
            &f,
            DeleteForward {
                forward: limited(source, address),
            },
        )
        .unwrap();
        confirm(&f, &p.id).unwrap();
        assert!(f.args().contains(&format!("--permanent --zone=public --remove-rich-rule={line}\n")));
        for name in ["runtime", "permanent"] {
            assert!(!fs::read_to_string(root.join(name)).unwrap().contains("rule "));
        }
        fs::write(root.join("list-all"), "public\n").unwrap();
    }
}

#[test]
fn firewalld_rules_with_other_parts_or_another_spelling_are_raw() {
    let f = firewalld();
    let lines = [
        r#"rule family="ipv4" source address="10.0.0.0/8" forward-port port="2201" protocol="tcp" to-port="22" to-addr="10.0.3.8" log prefix="x""#,
        r#"rule family="ipv4" source address="10.0.0.0/8" forward-port port="2201" protocol="tcp" to-port="22" log"#,
        r#"rule family="ipv4" source address="10.0.0.0/8" forward-port port="2201" protocol="tcp" to-port="22" audit"#,
        r#"rule family="ipv4" source NOT address="10.0.0.0/8" forward-port port="2201" protocol="tcp" to-port="22""#,
        r#"rule priority="1" family="ipv4" source address="10.0.0.0/8" forward-port port="2201" protocol="tcp" to-port="22""#,
        r#"rule family="ipv4" source address="10.0.0.0/8" destination address="10.0.0.1" forward-port port="2201" protocol="tcp" to-port="22""#,
        r#"rule family="ipv4" source address="10.0.0.0/8" forward-port port="2201-2210" protocol="tcp" to-port="22""#,
        r#"rule family="ipv4" source ipset="office" forward-port port="2201" protocol="tcp" to-port="22""#,
        r#"rule family="ipv4" forward-port port="2201" protocol="tcp" to-port="22""#,
        r#"rule family="ipv4" source address="192.0.2.7/32" port port="443" protocol="tcp" accept"#,
        r#"rule family="ipv4" source address="10.0.0.5/8" port port="443" protocol="tcp" accept"#,
    ];
    fs::write(f.dir.path().join("list-all"), format!("public\n  rich rules:\n    {}\n", lines.join("\n    "))).unwrap();
    let state = read(&f, None);
    assert!(state.forwards.is_empty());
    assert_eq!(state.entries, lines.map(|line| FirewallEntry::Raw { text: line.into() }));
}

#[test]
fn ufw_rejects_redirected_parent() {
    let f = editing("");
    let dir = f.dir.path().join("etc/ufw");
    let other = dir.with_file_name("elsewhere");
    fs::rename(&dir, &other).unwrap();
    symlink(&other, &dir).unwrap();
    assert!(apply(&f, add(80)).is_err());
    assert!(!f.args().contains("allow 80"));
}
