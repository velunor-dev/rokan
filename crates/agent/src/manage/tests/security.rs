use super::*;
use serde_json::{Value, json};

pub(super) const CLIENT: &str = r#"
echo "$*" >> "$PATH/client-args"
file=$PATH/etc/fail2ban/jail.d/rokan.local
case "$*" in
version) if [ -e "$PATH/old" ]; then echo 0.10.6; else echo 1.0.2; fi ;;
status)
 if [ -f "$file" ] && /usr/bin/grep -q '^\[sshd\]' "$file";then
 /usr/bin/awk '/^\[/{jail=substr($0,2,length($0)-2)} /^enabled = true/{list=list sep jail;sep=", "} END{print "Jail list: "list}' "$file"
 elif [ -f "$PATH/adopt" ]; then echo "Jail list: sshd, recidive, custom";elif [ -f "$PATH/empty" ]; then echo "Jail list:";else echo "Jail list: sshd, custom";fi;;
"status "*) echo "Currently banned: 1";;
"get custom ignoreip") echo 203.0.113.7;;
"get "*" banip --with-time") echo "2001:db8::b  2026-01-02 13:01:03 + 3600 = 2026-01-02 14:01:03";;
"get rokan-site-"*" banip") exit 0;;
"get "*" banip") echo "2001:db8::b";;
"get "*" actions") echo nftables;;
"get sshd maxretry") if [ -e "$PATH/bad-restore" ] && [ -e "$PATH/reloaded" ] && [ ! -e "$file" ];then echo 2; elif [ -f "$file" ] && /usr/bin/grep -q '^\[sshd\]' "$file";then /usr/bin/awk '/^maxretry/{print $3;exit}' "$file";else echo 5;fi;;
"get "*)
 if [ -f "$file" ] && /usr/bin/grep -q '^\[sshd\]' "$file";then
 if [ "$3" = ignoreip ] && [ -f "$PATH/override-ip" ] && /usr/bin/grep -q '192.0.2.8' "$file";then /bin/rm "$PATH/override-ip";echo 192.0.2.9;else
 /usr/bin/awk -v jail="[$2]" -v key="$3" '/^\[/{show=($0==jail)} show && $1==key{found=1;for(i=3;i<=NF;i++)print $i} END{if(!found&&key!="ignoreip")print 5}' "$file"
 fi
 elif [ "$3" = ignoreip ];then echo 127.0.0.1/8;echo 2001:db8::/64
 elif [ "$2" = recidive ];then echo 9;else echo 5;fi;;
-t|reload) if [ "$1" = reload ];then : > "$PATH/reloaded";fi; if [ "$1" = reload ] && [ -e "$PATH/always-fail" ]; then exit 1; fi; if [ -f "$PATH/$1" ] || [ -f "$PATH/reject-ban" ]; then if [ "$1" = reload ];then /bin/rm "$PATH/reload";fi;echo rejected >&2;exit 1;fi;;
"set "*) echo 1;;
*) exit 9;;
esac"#;
fn host() -> Fixture {
    let f = Fixture::new();
    fs::create_dir_all(f.dir.path().join("etc/fail2ban/jail.d")).unwrap();
    fake(&f.dir, "fail2ban-client", &CLIENT.replace("client-args", "args"));
    f
}
fn ask(f: &Fixture, name: &str, body: Value) -> Value {
    let body = if body.is_null() { String::new() } else { body.to_string() };
    serde_json::from_slice(&f.ask(&format!("manage.security_{name}"), &body)).unwrap()
}
fn client() -> Value {
    json!({"port":22,"client":"2001:db9::1","user":"alice","method":"password"})
}
fn jail() -> Value {
    json!({"jail":"sshd","enabled":true,"settings":{"maxretry":5,"findtime":600,"bantime":3600},"link":client()})
}
#[test]
fn versions_bans_and_epel() {
    let f = host();
    let bans = ask(&f, "bans", json!({}));
    assert_eq!(bans["data"]["bans"][0]["rules"], json!(["sshd", "custom"]));
    assert_eq!(
        bans["data"]["bans"][0]["until"].as_u64().unwrap() - bans["data"]["bans"][0]["at"].as_u64().unwrap(),
        3600
    );
    assert_eq!(ask(&f, "state", Value::Null)["data"]["fail2ban"]["ready"]["banned"], 2);
    fs::write(f.dir.path().join("old"), "").unwrap();
    assert_eq!(ask(&f, "state", Value::Null)["data"]["fail2ban"]["too_old"]["version"], "0.10.6");
    assert_eq!(ask(&f, "jail", jail())["error"], "unavailable");
    fake(&f.dir, "fail2ban-client", "case $1 in version) echo 1.0;; status) echo 'Jail list:';; esac");
    assert_eq!(ask(&f, "bans", json!({}))["data"]["bans"], json!([]));
    fs::remove_file(f.dir.path().join("fail2ban-client")).unwrap();
    fake(&f.dir, "dnf", "exit 1");
    for (id, need) in [
        ("rocky", "available"),
        ("almalinux", "available"),
        ("centos", "available"),
        ("ol", "available"),
        ("rhel", "unsupported"),
        ("fedora", "none"),
    ] {
        fs::write(f.dir.path().join("etc/os-release"), format!("ID=\"{id}\"")).unwrap();
        assert_eq!(ask(&f, "state", Value::Null)["data"]["fail2ban"]["missing"]["epel"], need);
    }
}
#[test]
fn validation_rollback_and_one_time_allow() {
    let f = host();
    let path = f.dir.path().join("etc/fail2ban/jail.d/rokan.local");
    fs::write(&path, "old").unwrap();
    for step in ["-t", "reload"] {
        let flag = f.dir.path().join(step);
        fs::write(&flag, "").unwrap();
        assert_eq!(ask(&f, "jail", jail())[if step == "-t" { "output" } else { "message" }], "rejected\n");
        if step == "-t" {
            assert!(!f.args().contains("reload"));
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
        if flag.exists() {
            fs::remove_file(flag).unwrap();
        }
    }
    assert_eq!(ask(&f, "jail", jail())["data"]["added_self"], "2001:db9::1");
    let rendered = fs::read_to_string(&path).unwrap();
    assert!(rendered.contains("127.0.0.1/8") && rendered.contains("2001:db8::/64"));
    for (address, reason) in [("2001:db9::1", "current"), ("2001:db8::12", "allowed")] {
        assert_eq!(ask(&f, "ban", json!({"address":address,"hours":1,"link":client()}))["reason"], reason);
    }
    assert!(ask(&f, "allow", json!({"addresses":[]}))["error"].is_null());
    assert!(ask(&f, "jail", jail())["data"]["added_self"].is_null());
    assert!(!fs::read_to_string(&path).unwrap().contains("2001:db9::1"));
    assert!(ask(&f, "ban", json!({"address":"192.0.2.8","hours":24,"link":client()}))["error"].is_null());
    assert!(f.args().contains("set rokan-manual-alt banip 192.0.2.8"));
    assert!(fs::read_to_string(path).unwrap().contains("bantime = 86400"));
    assert!(ask(&f, "unban", json!({"address":"2001:db8::b"}))["error"].is_null());
    for name in ["sshd", "rokan-manual"] {
        assert!(f.args().contains(&format!("set {name} unbanip 2001:db8::b")));
    }
}

#[test]
fn generated_rules() {
    use crate::manage::security::render::*;
    use rokan_collect::sites::SiteBan;
    let cfg = SecuritySettings {
        allow: vec!["::1".into()],
        initialized: true,
        ..Default::default()
    };
    let ban = SiteBan {
        maxretry: 30,
        findtime: 60,
        bantime: 3600,
    };
    let out = jail_local(&cfg, &[("web", ban, false), ("cdn", ban, true)], BanBackend::Nftables, true);
    assert!(out.starts_with(
        "\n[sshd]\nenabled = true\nmaxretry = 5\nfindtime = 600\nbantime = 3600\nignoreip = ::1\nbackend = systemd\naction = nftables[type=allports]"
    ));
    assert!(out.contains("[recidive]\nenabled = true\nmaxretry = 5\nfindtime = 86400\nbantime = 604800"));
    assert!(out.contains("[rokan-manual]") && !out.contains("dbpurgeage"));
    assert!(out.contains("filter = nginx-limit-req\nlogpath = /var/log/nginx/rokan-web.error.log\nport = http,https\naction = nftables[type=multiport"));
    assert!(out.contains("action = rokan-nginx-deny[site=cdn]"));
    let out = jail_local(&cfg, &[], BanBackend::FirewalldIpset, false);
    assert!(out.contains("action = firewallcmd-ipset") && !out.contains("backend = systemd"));
}

fn ssh_host(include: bool, socket: bool) -> Fixture {
    let f = Fixture::new();
    let base = f.dir.path();
    fs::create_dir_all(base.join("etc/ssh/sshd_config.d")).unwrap();
    fs::write(
        base.join("etc/ssh/sshd_config"),
        format!(
            "{}Port 22\nMatch User alice\n",
            if include { "# global\nInclude /etc/ssh/sshd_config.d/*.conf\n" } else { "" }
        ),
    )
    .unwrap();
    fs::write(base.join("etc/ssh/sshd_config.d/50-cloud.conf"), "  Port 22\nPasswordAuthentication yes\n").unwrap();
    if socket {
        fs::write(base.join("socket"), "").unwrap();
    }
    fake(
        &f.dir,
        "systemctl",
        r#"
echo "$*" >> "$PATH/args"
case "$*" in
"is-active ssh.socket") if [ -f "$PATH/socket" ];then echo active;else echo inactive;exit 3;fi;;
"show ssh.socket"*) echo "0.0.0.0:22 (Stream)";if [ -e "$PATH/new" ];then echo "[::]:2222 (Stream)";fi;;
"is-active ssh.service") echo active;;
"restart ssh.service"|"reload ssh.service") if [ -e "$PATH/etc/ssh/sshd_config.d/00-rokan.conf" ] || /usr/bin/grep -q '^Port 2222' "$PATH/etc/ssh/sshd_config";then : > "$PATH/new";else /bin/rm -f "$PATH/new";fi;;
esac"#,
    );
    fake(
        &f.dir,
        "sshd",
        r#"
echo "sshd $*" >> "$PATH/args"
if [ "$1" = -t ] && [ -f "$PATH/delay" ];then /bin/rm "$PATH/delay"; /bin/sleep 0.3;fi
[ "$1" = -T ] || exit 0
echo port 22
if [ -f "$PATH/new" ];then echo port 2222;fi
if [ ! -f "$PATH/new" ] || [ -f "$PATH/override" ];then echo passwordauthentication yes;else echo passwordauthentication no;fi
echo kbdinteractiveauthentication no
echo pubkeyauthentication yes
echo permitrootlogin without-password"#,
    );
    f
}
fn ssh_body() -> Value {
    json!({"change":{"ssh":{"change":{"settings":{"ports":[22,2222],"password":false,"pubkey":true,"root":"prohibit_password"},"open":[],"close":[]}}},"link":{"user":"alice","client":"::1","method":"publickey","port":22},"force":false})
}
fn ssh_apply(f: &Fixture, body: Value) -> Value {
    serde_json::from_slice(&f.ask("manage.guarded_apply", &body.to_string())).unwrap()
}
#[test]
fn ssh_files_socket_and_recovery() {
    for (include, socket, generator) in [(true, true, true), (true, true, false), (false, false, false)] {
        let f = ssh_host(include, socket);
        let root = f.dir.path();
        if generator {
            let d = root.join("usr/lib/systemd/system-generators");
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("sshd-socket-generator"), "").unwrap();
        }
        let state = ask(&f, "state", Value::Null);
        assert_eq!(state["data"]["ssh"]["matches"], true);
        let p = ssh_apply(&f, ssh_body());
        assert!(p["data"]["id"].is_string(), "{p}");
        assert_eq!(ssh_apply(&f, ssh_body())["error"], "busy");
        let dir = root.join("etc/ssh");
        let conf = dir.join("sshd_config.d/00-rokan.conf");
        let main = dir.join("sshd_config");
        let other = dir.join("sshd_config.d/50-cloud.conf");
        assert_eq!(conf.exists(), include);
        assert!(
            fs::read_to_string(if include { &conf } else { &main })
                .unwrap()
                .contains("KbdInteractiveAuthentication no")
        );
        assert!(fs::read_to_string(&other).unwrap().starts_with("# Rokan:"));
        let override_file = root.join("etc/systemd/system/ssh.socket.d/rokan.conf");
        assert_eq!(override_file.exists(), socket && !generator);
        if override_file.exists() {
            assert!(
                fs::read_to_string(&override_file)
                    .unwrap()
                    .contains("ListenStream=\nListenStream=22\nListenStream=2222\n")
            );
        }
        if socket {
            assert!(f.args().contains("restart ssh.socket\nrestart ssh.service"));
        }
        guard::recover(&f.server.manager);
        assert!(!conf.exists() && !override_file.exists());
        assert_eq!(fs::read_to_string(other).unwrap(), "  Port 22\nPasswordAuthentication yes\n");
        assert!(fs::read_to_string(main).unwrap().lines().any(|line| line == "Port 22"));
    }
}
#[test]
fn ssh_lockout_overrides_and_selinux() {
    let f = ssh_host(true, false);
    for (method, user, reason) in [
        ("password", "alice", "password"),
        ("keyboard_interactive", "alice", "password"),
        ("publickey", "alice", "pubkey"),
        ("password", "root", "root"),
        ("publickey", "root", "root"),
    ] {
        let mut body = ssh_body();
        body["link"]["method"] = json!(method);
        body["link"]["user"] = json!(user);
        let cfg = &mut body["change"]["ssh"]["change"]["settings"];
        cfg["password"] = json!(reason != "password");
        cfg["pubkey"] = json!(reason != "pubkey");
        if user == "root" && method == "publickey" {
            cfg["root"] = json!("no");
        }
        assert_eq!(ssh_apply(&f, body)["reason"], reason);
    }
    let d = f.dir.path();
    fs::write(d.join("override"), "").unwrap();
    let err = ssh_apply(&f, ssh_body());
    assert_eq!(err["error"], "ssh_overridden");
    assert_eq!(err["setting"], "password");
    assert!(err["files"].to_string().contains("50-cloud.conf"));
    assert!(!d.join("etc/ssh/sshd_config.d/00-rokan.conf").exists());
    fs::remove_file(d.join("override")).unwrap();
    fs::create_dir(d.join("selinux")).unwrap();
    fs::write(d.join("selinux/enforce"), "1\n").unwrap();
    assert!(ssh_apply(&f, ssh_body())["message"].as_str().unwrap().contains("policycoreutils"));
    fake(&f.dir, "semanage", r#"echo "$*" >> "$PATH/args""#);
    let p = ssh_apply(&f, ssh_body());
    assert!(p["data"]["id"].is_string(), "{p}");
    guard::recover(&f.server.manager);
    for op in ["-a", "-d"] {
        assert!(f.args().contains(&format!("port {op} -t ssh_port_t -p tcp 2222")));
    }
}

#[test]
fn ssh_and_ufw_recover_together() {
    let f = ssh_host(true, false);
    let root = f.dir.path().join("etc");
    fs::create_dir_all(root.join("default")).unwrap();
    fs::create_dir_all(root.join("ufw")).unwrap();
    for (file, value) in [
        ("default/ufw", "DEFAULT_INPUT_POLICY=DROP"),
        ("ufw/user.rules", "ufw allow 22/tcp\n"),
        ("ufw/user6.rules", ""),
        ("ufw/ufw.conf", "ENABLED=yes\n"),
    ] {
        fs::write(root.join(file), value).unwrap();
    }
    fake(
        &f.dir,
        "ufw",
        r#"
case "$*" in
status) echo 'Status: active';;
"show added") /bin/cat "$PATH/etc/ufw/user.rules";;
"prepend allow 2222/tcp") echo 'ufw allow 2222/tcp' >> "$PATH/etc/ufw/user.rules";;
reload) exit 0;;
*) exit 9;;
esac"#,
    );
    let p = ssh_apply(&f, ssh_body());
    assert!(p["data"]["id"].is_string(), "{p}");
    assert!(fs::read_to_string(root.join("ufw/user.rules")).unwrap().contains("2222"));
    guard::recover(&f.server.manager);
    assert_eq!(fs::read_to_string(root.join("ufw/user.rules")).unwrap(), "ufw allow 22/tcp\n");
    assert!(!root.join("ssh/sshd_config.d/00-rokan.conf").exists());
}

#[test]
fn logins_journal_files_and_limits() {
    let f = Fixture::new();
    let now = crate::now();
    let journal = format!(
        "{now}.1 host sshd[12]: Failed password for invalid user bad from 2001:db8::7 port 8000 ssh2\n{now}.2 host sshd[12]: Invalid user bad from 2001:db8::7 port 8000\n{now}.3 host sshd[13]: Accepted publickey for sentinel from ::1 port 3333 ssh2"
    );
    fake(&f.dir, "journalctl", &format!("echo \"$*\" > \"$PATH/args\"\necho '{journal}'"));
    let data = ask(&f, "logins", Value::Null)["data"].clone();
    assert_eq!(data["scanned"], 3);
    assert_eq!(data["attackers"][0]["failed"], 1);
    assert_eq!(data["recent"][0]["user"], "sentinel");
    assert_eq!(data["days"].as_array().unwrap().len(), 7);
    assert!(f.args().contains("-u ssh -u sshd"));
    fs::remove_file(f.dir.path().join("journalctl")).unwrap();
    let mut time = unsafe { std::mem::zeroed::<libc::tm>() };
    unsafe {
        libc::localtime_r(&(now as _), &mut time);
    }
    let stamp = format!(
        "{} {:2} {:02}:{:02}:{:02}",
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][time.tm_mon as usize],
        time.tm_mday,
        time.tm_hour,
        time.tm_min,
        time.tm_sec
    );
    fs::write(
        f.logs.join("auth.log.1"),
        format!("{stamp} host sshd[73]: Accepted keyboard-interactive/pam for user from 192.0.2.2 port 22 ssh2\n"),
    )
    .unwrap();
    fs::write(
        f.logs.join("auth.log"),
        format!("{stamp} host sshd[75]: Invalid user name from 192.0.2.1 port 5555\n"),
    )
    .unwrap();
    fs::set_permissions(&f.logs, fs::Permissions::from_mode(0o775)).unwrap();
    let data = ask(&f, "logins", Value::Null)["data"].clone();
    assert_eq!(data["recent"][0]["method"], "keyboard_interactive");
    assert_eq!(data["attackers"][0]["address"], "192.0.2.1");
    fs::write(f.logs.join("auth.log"), "ignored\n".repeat(200001)).unwrap();
    let data = ask(&f, "logins", Value::Null)["data"].clone();
    assert_eq!(data["scanned"], 200000);
    assert_eq!(data["truncated"], true);
}

#[test]
fn large_jail_keeps_total_and_unbans_beyond_page() {
    let f = host();
    let mut file = fs::File::create(f.dir.path().join("bans")).unwrap();
    for i in 1..=30000 {
        writeln!(file, "2001:db8::{i:x} 2026-01-02 13:01:03 + 3600 = 2026-01-02 14:01:03").unwrap();
    }
    fake(
        &f.dir,
        "fail2ban-client",
        r#"
case "$*" in
 version) echo 1.0.2;;
 status) echo 'Jail list: sshd';;
 "get sshd banip --with-time") /bin/cat "$PATH/bans";;
 "get sshd banip") /usr/bin/cut -d ' ' -f 1 "$PATH/bans";;
 "set sshd unbanip "*) echo "$*" > "$PATH/args";;
 *) exit 9;;
esac"#,
    );
    let data = ask(&f, "bans", json!({}));
    assert_eq!(data["data"]["total"], 30000);
    assert_eq!(data["data"]["truncated"], true);
    assert_eq!(data["data"]["bans"].as_array().unwrap().len(), 1000);
    ask(&f, "unban", json!({"address":"2001:db8::7530"}));
    assert!(f.args().contains("set sshd unbanip 2001:db8::7530"));
}

#[test]
fn adoption_preserves_jails_and_checks_live_exceptions() {
    let f = host();
    let d = f.dir.path();
    fs::write(d.join("adopt"), "").unwrap();
    let result = ask(&f, "allow", json!({"addresses":["192.0.2.4"]}));
    assert!(result["error"].is_null(), "{result}");
    let path = d.join("etc/fail2ban/jail.d/rokan.local");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("[recidive]\nenabled = true\nmaxretry = 9\nfindtime = 9\nbantime = 9"), "{text}");
    assert!(text.contains("[sshd]\nenabled = true\nmaxretry = 5\nfindtime = 5\nbantime = 5"));
    assert!(!text.contains("[DEFAULT]") && !text.contains("203.0.113.7"));
    assert!(text.matches("ignoreip = 192.0.2.4").count() >= 2);
    fs::write(d.join("override-ip"), "").unwrap();
    let result = ask(&f, "allow", json!({"addresses":["192.0.2.8"]}));
    assert!(result["error"].is_string(), "{result}");
    assert_eq!(fs::read_to_string(path).unwrap(), text);
    assert_eq!(f.args().lines().filter(|l| *l == "reload").count(), 3);
}
#[test]
fn rollback_failure_is_distinct() {
    let f = host();
    fs::write(f.dir.path().join("always-fail"), "").unwrap();
    assert_eq!(ask(&f, "jail", jail())["error"], "security_restore_failed");
}
#[test]
fn jail_parent_cannot_be_redirected() {
    let f = host();
    let p = f.dir.path().join("etc/fail2ban/jail.d");
    let other = p.with_file_name("other");
    fs::rename(&p, &other).unwrap();
    std::os::unix::fs::symlink(&other, &p).unwrap();
    assert!(ask(&f, "jail", jail())["error"].is_string());
    assert!(!other.join("rokan.local").exists());
}
#[test]
fn ssh_deadline_stops_mutation_before_restore() {
    let mut f = ssh_host(true, true);
    f.server_mut().manager.firewall_confirm = Duration::from_millis(120);
    let d = f.dir.path();
    fs::write(d.join("delay"), "").unwrap();
    let r = ssh_apply(&f, ssh_body());
    assert_eq!(r["error"], "timeout", "{r}");
    assert_eq!(f.args().matches("restart ssh.socket").count(), 1);
    assert!(!d.join("etc/ssh/sshd_config.d/00-rokan.conf").exists());
}

#[test]
fn rollback_checks_live_parameters() {
    let f = host();
    for flag in ["reload", "bad-restore"] {
        fs::write(f.dir.path().join(flag), "").unwrap();
    }
    assert_eq!(ask(&f, "jail", jail())["error"], "security_restore_failed");
}
#[test]
fn ssh_defaults_are_independent_of_manual_protection() {
    let f = host();
    fs::write(f.dir.path().join("empty"), "").unwrap();
    assert!(ask(&f, "ban", json!({"address":"192.0.2.7","hours":1,"link":client()}))["error"].is_null());
    assert!(ask(&f, "jail", jail())["error"].is_null());
    assert!(
        fs::read_to_string(f.dir.path().join("etc/fail2ban/jail.d/rokan.local"))
            .unwrap()
            .contains("[recidive]\nenabled = true")
    );
}

#[test]
fn allow_does_not_configure_dormant_jails() {
    let f = host();
    fs::write(f.dir.path().join("empty"), "").unwrap();
    let result = ask(&f, "allow", json!({"addresses":["192.0.2.4"]}));
    assert!(result["error"].is_null(), "{result}");
    let text = fs::read_to_string(f.dir.path().join("etc/fail2ban/jail.d/rokan.local")).unwrap();
    assert_eq!(text.trim(), "[sshd]\nenabled = false\n\n[recidive]\nenabled = false");
}
