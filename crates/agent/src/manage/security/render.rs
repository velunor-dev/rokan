//! Keep disabled jail parameters in their original files. Active jails need
//! explicit exceptions because a jail-local ignoreip overrides DEFAULT.
//! Reset the nginx map on service startup before fail2ban replays live tickets.
//! The directory lock also serializes agent recovery with action updates.
use rokan_collect::{manage::SecuritySettings, sites::SiteBan};
use std::fmt::Write;
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum BanBackend {
    Nftables,
    FirewalldIpset,
}
pub(crate) fn jail_local(settings: &SecuritySettings, sites: &[(&str, SiteBan, bool)], backend: BanBackend, journal: bool) -> String {
    let (all, web) = match backend {
        BanBackend::Nftables => ("nftables[type=allports]", "nftables[type=multiport, port=\"http,https\"]"),
        BanBackend::FirewalldIpset => ("firewallcmd-ipset[actiontype=<allports>]", "firewallcmd-ipset[port=\"http,https\"]"),
    };
    let mut out = String::new();
    let ignore = |name: &str| {
        settings
            .allow
            .iter()
            .chain(settings.exceptions.get(name).into_iter().flatten())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (name, enabled, params) in [
        ("sshd", settings.sshd_enabled, settings.sshd),
        ("recidive", settings.recidive_enabled, settings.recidive),
    ] {
        writeln!(out, "\n[{name}]\nenabled = {enabled}").unwrap();
        if !enabled {
            continue;
        }
        writeln!(
            out,
            "maxretry = {}\nfindtime = {}\nbantime = {}",
            params.maxretry, params.findtime, params.bantime
        )
        .unwrap();
        writeln!(out, "ignoreip = {}", ignore(name)).unwrap();
        if name == "sshd" && journal {
            out.push_str("backend = systemd\n");
        }
        writeln!(out, "action = {all}").unwrap();
    }
    if !settings.initialized {
        return out;
    }
    for hours in [1, 24] {
        let name = manual(settings, hours);
        writeln!(
            out,
            "\n[{name}]\nenabled = true\nbackend = polling\nfilter =\nfailregex = ^(?!)<HOST>$\nlogpath = /dev/null\nbantime = {}\naction = {all}",
            u32::from(hours) * 3600
        )
        .unwrap();
        writeln!(out, "ignoreip = {}", ignore(name)).unwrap();
    }
    for (name, ban, nginx) in sites {
        let action = if *nginx { format!("rokan-nginx-deny[site={name}]") } else { web.to_owned() };
        writeln!(out,"\n[rokan-site-{name}]\nenabled = true\nmaxretry = {}\nfindtime = {}\nbantime = {}\nfilter = nginx-limit-req\nlogpath = /var/log/nginx/rokan-{name}.error.log\nport = http,https\naction = {action}",ban.maxretry,ban.findtime,ban.bantime).unwrap();
        writeln!(out, "ignoreip = {}", ignore(&format!("rokan-site-{name}"))).unwrap();
    }
    out
}

pub(super) const ACTION: &str = r#"[Definition]
actionstart = <begin> : > "$tmp" <finish>
actionban = <begin> awk -v target='<ip> 1;' '$0 != target' <file> > "$tmp" && echo '<ip> 1;' >> "$tmp" <finish>
actionunban = <begin> awk -v target='<ip> 1;' '$0 != target' <file> > "$tmp" <finish>

[Init]
actionstart_on_demand = false
dir = /etc/nginx/rokan/bans
file = <dir>/<site>.conf
begin = umask 077; exec 9< <dir>; flock -x 9 && tmp=$(mktemp <file>.XXXXXXXX) && trap 'rm -f "$tmp"' EXIT &&
finish = && mv -f "$tmp" <file> && systemctl reload nginx
"#;

pub(super) fn manual(settings: &SecuritySettings, hours: u8) -> &'static str {
    if hours == settings.manual_hours { "rokan-manual" } else { "rokan-manual-alt" }
}
