//! What a person reads about containers and their resources. Docker answers in English, with a decimal point and no
//! grouping: its states, durations, ports and sizes are read here and rendered in the language of the app, in the unit
//! and precision Docker chose. Rows and details carry the finished texts and are rendered again when their data or the
//! language changes, so neither app formats while it paints.

use super::images::display_quantity;
use super::resources::{anonymous, reason};
use super::{
    Container, ContainerDetails, ContainerFilter, ContainerImage, ContainerRow, ContainerStatus, ContainersSnapshot, HostContainer, ImageRow, NetworkRow,
    State, Tab, VolumeRow,
};
use crate::format::decimal;
use crate::i18n::{Arg, Text, tf_in};
use rokan_core::collect::docker;
use std::collections::HashMap;

fn duration(raw: &str, lang: &str) -> String {
    let mut words = raw.split_whitespace();
    let Some(first) = words.next() else { return "—".into() };
    let unit = words.next_back().unwrap_or(first);
    let id = match unit.strip_suffix('s').unwrap_or(unit) {
        "second" => "ui-container-duration-second",
        "minute" => "ui-container-duration-minute",
        "hour" => "ui-container-duration-hour",
        "day" => "ui-container-duration-day",
        "week" => "ui-container-duration-week",
        "month" => "ui-container-duration-month",
        "year" => "ui-container-duration-year",
        _ => return "—".into(),
    };
    tf_in(lang, id, &[("n", Arg::Num(first.parse().unwrap_or(1)))])
}

fn uptime(state: &str, status: &str, lang: &str) -> String {
    match status.strip_prefix("Up ") {
        Some(raw) if state == "running" => duration(raw.split('(').next().unwrap_or_default(), lang),
        _ => String::new(),
    }
}

fn exited(status: &str) -> Option<(&str, &str)> {
    let (code, time) = status.strip_prefix("Exited (")?.strip_suffix(" ago")?.split_once(") ")?;
    (!code.is_empty() && code.bytes().all(|b| b.is_ascii_digit()) && !time.is_empty() && !time.contains(['\r', '\n'])).then_some((code, time))
}

fn status(state: &str, raw: &str, lang: &str) -> String {
    let id = match state {
        "running" if raw.contains("(healthy)") => "ui-container-healthy",
        "running" if raw.contains("(unhealthy)") => "ui-container-unhealthy",
        "running" if raw.contains("starting") => "ui-container-starting",
        "running" => "ui-container-no-health",
        "paused" => "ui-container-paused",
        "restarting" => "ui-container-starting-again",
        "created" => "ui-container-created-state",
        _ => {
            if let Some((code, time)) = exited(raw) {
                let id = if code == "0" { "ui-container-exited" } else { "ui-container-exit-code" };
                return tf_in(lang, id, &[("time", Arg::Str(duration(time, lang))), ("code", Arg::Str(code.into()))]);
            }
            "ui-forwards-scope-stopped"
        }
    };
    Text::new(id).render(lang)
}

fn distinct(values: impl Iterator<Item = String>) -> String {
    let mut list = Vec::new();
    for value in values {
        if !list.contains(&value) {
            list.push(value);
        }
    }
    list.join(", ")
}

fn ports(raw: &str) -> String {
    distinct(raw.split(", ").map(|port| {
        let port = port.strip_suffix("/tcp").unwrap_or(port);
        let local = ["0.0.0.0:", "[::]:", ":::"].into_iter().find_map(|any| port.strip_prefix(any));
        local.unwrap_or(port).replace("->", " → ")
    }))
}

fn restart(policy: &str, short: bool, lang: &str) -> String {
    let id = match policy {
        "unless-stopped" if short => "ui-container-unless-short",
        "unless-stopped" => "ui-container-unless",
        "on-failure" => "ui-container-failure",
        "always" => "ui-container-always",
        "no" => "ui-container-never",
        _ => return policy.into(),
    };
    Text::new(id).render(lang)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn restart_label(policy: String) -> String {
    restart(&policy, true, crate::i18n::current_tag())
}

fn health(status: Option<&str>, interval_ns: Option<u64>, lang: &str) -> String {
    let id = match status {
        Some("healthy") => "ui-container-passed",
        Some("starting") => "ui-container-starting",
        Some(_) => "ui-container-unhealthy",
        None => "ui-container-no-health",
    };
    let mut text = Text::new(id).render(lang);
    if let Some(ns) = interval_ns.filter(|ns| *ns > 0 && status.is_some()) {
        let seconds = decimal((ns as f64 / 1e9).to_string(), lang);
        text.push_str(" · ");
        text.push_str(&tf_in(lang, "ui-container-interval", &[("n", Arg::Str(seconds))]));
    }
    text
}

fn short_id(id: &str) -> String {
    id.rsplit(':').find(|part| !part.is_empty()).unwrap_or_default().chars().take(12).collect()
}

pub(super) fn image_name(image: &ContainerImage) -> String {
    if image.dangling {
        "<none>:<none>".into()
    } else {
        format!("{}:{}", image.repository, image.tag)
    }
}

fn bytes(size: &str) -> Option<f64> {
    let end = size.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let unit = size[end..].trim().to_ascii_uppercase();
    let power = ["B", "KB", "MB", "GB", "TB"].iter().position(|name| *name == unit.replace('I', ""))?;
    let base: f64 = if unit.contains('I') { 1024. } else { 1000. };
    Some(size[..end].parse::<f64>().ok()? * base.powi(power as i32))
}

fn memory_share(used: &str, limit: &str) -> Option<f64> {
    let limit = bytes(limit).filter(|limit| *limit > 0.)?;
    Some((bytes(used)? / limit).min(1.))
}

fn compact_usage(used: &str, limit: &str) -> Option<String> {
    let (amount, unit) = used.split_once(' ')?;
    (limit.rsplit(' ').next() == Some(unit)).then(|| format!("{amount} / {limit}"))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn container_fix(status: ContainerStatus, user: &str) -> Option<String> {
    let named = user.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    match status {
        ContainerStatus::PermissionDenied => Some(format!("sudo usermod -aG docker {}", if named { user } else { "$USER" })),
        ContainerStatus::DaemonDown => Some("sudo systemctl start docker".into()),
        _ => None,
    }
}

impl State {
    pub(super) fn describe(&self, view: &mut ContainersSnapshot) {
        let text = |id: &'static str| tf_in(self.lang, id, &[]);
        let filters = |active: Vec<bool>, [yes, no]: [&'static str; 2]| {
            let on = active.iter().filter(|on| **on).count();
            [("ui-activity-all", active.len()), (yes, on), (no, active.len() - on)]
                .map(|(title, count)| ContainerFilter {
                    title: text(title),
                    count: count.to_string(),
                })
                .into()
        };
        let rows = &self.rows;
        match view.tab {
            Tab::Containers => {
                let active = rows.containers.iter().map(|row| row.running).collect();
                view.filters = filters(active, ["ui-forwards-scope-running", "ui-forwards-scope-stopped"]);
                let compose = view.compose.as_ref().map(|version| format!(" · Compose {version}")).unwrap_or_default();
                view.note = format!("Docker {}{compose} · {}", view.version, text("ui-container-frequency"));
            }
            Tab::Images => {
                let active = rows.images.iter().map(|row| row.disabled_reason.is_some()).collect();
                view.filters = filters(active, ["ui-container-used", "ui-container-unused"]);
                let sizes: Vec<_> = rows.images.iter().filter(|row| row.image.dangling).map(|row| row.size.as_str()).collect();
                view.note = format!("{} {}", text("ui-container-dangling"), sizes.len());
                if !sizes.is_empty() {
                    view.note += &format!(" · {}", sizes.join(" + "));
                }
            }
            Tab::Volumes => {
                let used = rows.volumes.iter().filter(|row| !row.mounts.is_empty()).count();
                let counts = [("n", Arg::Str(rows.volumes.len().to_string())), ("used", Arg::Str(used.to_string()))];
                view.summary = tf_in(self.lang, "ui-container-volume-count", &counts);
                view.note = text("ui-container-volume-hint");
            }
            Tab::Networks => view.summary = format!("{} {}", text("ui-container-networks"), rows.networks.len()),
        }
    }
}

impl ContainerRow {
    pub(super) fn new(raw: &Container, lang: &str) -> Self {
        let cpu = raw.cpu.as_deref().unwrap_or_default();
        let percent = cpu.trim_end_matches('%').parse::<f64>().ok().filter(|value| value.is_finite());
        let memory = raw.memory.as_deref().unwrap_or_default();
        let (used, limit) = memory.split_once(" / ").unwrap_or((memory, ""));
        Self {
            id: raw.id.clone(),
            short_id: short_id(&raw.id),
            name: raw.name.clone(),
            image: raw.image.clone(),
            project: raw.project.clone(),
            running: raw.state == "running",
            status: status(&raw.state, &raw.status, lang),
            uptime: uptime(&raw.state, &raw.status, lang),
            ports: ports(&raw.ports),
            cpu: display_quantity(cpu, lang),
            load: percent.map(|value| format!("{value:.0}%")).unwrap_or_default(),
            cpu_share: percent.map(|value| (value / 100.).clamp(0., 1.)),
            memory: display_quantity(used, lang),
            memory_usage: display_quantity(compact_usage(used, limit).as_deref().unwrap_or(memory), lang),
            memory_limit: display_quantity(limit, lang),
            memory_share: memory_share(used, limit),
            state: raw.state.clone(),
        }
    }
}

impl HostContainer {
    pub(crate) fn new(raw: &Container, lang: &str) -> Self {
        let status = status(&raw.state, &raw.status, lang);
        let uptime = uptime(&raw.state, &raw.status, lang);
        Self {
            id: raw.id.clone(),
            name: raw.name.clone(),
            running: raw.state == "running",
            load: raw.cpu.as_deref().map_or_else(|| status.clone(), |cpu| display_quantity(cpu, lang)),
            standing: if uptime.is_empty() {
                status
            } else {
                tf_in(lang, "ui-running-for", &[("time", Arg::Str(uptime))])
            },
        }
    }
}

impl ImageRow {
    pub(super) fn new(image: ContainerImage, users: &[String], lang: &str) -> Self {
        let name = image_name(&image);
        let mut row = Self {
            row_id: format!("{}@{}:{}", image.id, image.repository, image.tag),
            short_id: short_id(&image.id),
            reference: if image.dangling { image.id.clone() } else { name.clone() },
            name,
            size: String::new(),
            usage: String::new(),
            disabled_reason: None,
            image,
        };
        row.localize(users, lang);
        row
    }

    pub(super) fn localize(&mut self, users: &[String], lang: &str) {
        self.size = display_quantity(&self.image.size, lang);
        self.usage = if users.is_empty() {
            Text::new("ui-container-unused").render(lang)
        } else {
            users[..users.len().min(3)].join(", ")
        };
        self.disabled_reason = reason("containers-image-in-use", users.iter().cloned(), lang);
    }
}

impl VolumeRow {
    pub(super) fn new(volume: docker::Volume, mounts: HashMap<String, String>, lang: &str) -> Self {
        let anonymous = anonymous(&volume.name);
        let mut row = Self {
            name: if anonymous { short_id(&volume.name) } else { volume.name.clone() },
            anonymous,
            mounted: String::new(),
            size: String::new(),
            disabled_reason: None,
            volume,
            mounts,
        };
        row.localize(lang);
        row
    }

    pub(super) fn localize(&mut self, lang: &str) {
        let mut mounts: Vec<_> = self.mounts.iter().map(|(name, path)| format!("{name} → {path}")).collect();
        mounts.sort();
        self.mounted = if mounts.is_empty() {
            Text::new("ui-container-unmounted").render(lang)
        } else {
            mounts.join(", ")
        };
        self.size = display_quantity(&self.volume.size, lang);
        self.disabled_reason = reason("containers-in-use", self.mounts.keys().cloned(), lang);
    }
}

impl NetworkRow {
    pub(super) fn new(network: docker::Network, addresses: HashMap<String, String>, lang: &str) -> Self {
        let mut row = Self {
            short_id: short_id(&network.id),
            builtin: matches!(network.name.as_str(), "bridge" | "host" | "none"),
            attached: String::new(),
            disabled_reason: None,
            network,
            addresses,
        };
        row.localize(lang);
        row
    }

    pub(super) fn localize(&mut self, lang: &str) {
        let mut names: Vec<_> = self.addresses.keys().cloned().collect();
        names.sort();
        self.attached = if names.is_empty() {
            Text::new("ui-container-no-users").render(lang)
        } else {
            names.join(", ")
        };
        self.disabled_reason = if self.builtin {
            Some(Text::new("containers-builtin").render(lang))
        } else {
            let count = names.len() as i64;
            (count > 0).then(|| tf_in(lang, "containers-network-in-use", &[("n", Arg::Num(count))]))
        };
    }
}

impl ContainerDetails {
    pub(super) fn new(raw: &docker::Details, env: &HashMap<String, String>, listed_ports: &str, lang: &str) -> Self {
        let mut env_keys: Vec<_> = env.keys().cloned().collect();
        env_keys.sort();
        let ports = distinct(raw.ports.iter().map(|port| match port.host_port.as_str() {
            "" => port.container_port.clone(),
            host => format!("{host} → {}", port.container_port),
        }));
        Self {
            id: raw.id.clone(),
            name: raw.name.clone(),
            image: raw.image.clone(),
            image_created: raw.image_created.clone(),
            command: raw.command.clone(),
            env_keys,
            ports: if ports.is_empty() { listed_ports.into() } else { ports },
            forward: raw
                .ports
                .iter()
                .find(|port| !port.host_port.is_empty() && port.container_port.ends_with("/tcp"))
                .cloned(),
            mounts: raw.mounts.clone(),
            networks: raw.networks.iter().cloned().collect(),
            restart: restart(&raw.restart, false, lang),
            restart_count: raw.restart_count,
            health: health(raw.health.as_deref(), raw.health_interval_ns, lang),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_keep_the_unit_of_docker() {
        for (raw, en, zh, ru) in [
            ("About an hour", "1 hour", "1 小时", "1 час"),
            ("About a minute", "1 minute", "1 分钟", "1 минута"),
            ("Less than a second", "1 second", "1 秒", "1 секунда"),
            ("3 seconds", "3 seconds", "3 秒", "3 секунды"),
            ("5 days", "5 days", "5 天", "5 дней"),
            ("2 weeks", "2 weeks", "2 周", "2 недели"),
            ("4 months", "4 months", "4 个月", "4 месяца"),
            ("2 years", "2 years", "2 年", "2 года"),
            ("nonsense", "—", "—", "—"),
            ("", "—", "—", "—"),
        ] {
            assert_eq!(["en", "zh-Hans", "ru"].map(|lang| duration(raw, lang)), [en, zh, ru], "{raw}");
        }
    }

    #[test]
    fn states_name_health_and_the_way_a_container_ended() {
        for (state, raw, shown, up) in [
            ("running", "Up 2 hours (healthy)", "健康检查通过", "2 小时"),
            ("running", "Up 3 days (unhealthy)", "未通过", "3 天"),
            ("running", "Up 4 seconds (health: starting)", "检查中", "4 秒"),
            ("running", "Up About a minute", "无健康检查", "1 分钟"),
            ("running", "", "无健康检查", ""),
            ("paused", "Up 2 hours (Paused)", "已暂停", ""),
            ("restarting", "Restarting (1) 2 seconds ago", "正在重新启动", ""),
            ("created", "Created", "已创建", ""),
            ("exited", "Exited (0) 2 hours ago", "2 小时前正常退出", ""),
            ("exited", "Exited (137) 3 days ago", "3 天前退出（退出码 137）", ""),
            ("exited", "Exited () 2 hours ago", "已停止", ""),
            ("exited", "Exited (1) ago", "已停止", ""),
            ("exited", "Exited (1) 2\nhours ago", "已停止", ""),
            ("dead", "Dead", "已停止", ""),
        ] {
            assert_eq!(
                (status(state, raw, "zh-Hans").as_str(), uptime(state, raw, "zh-Hans").as_str()),
                (shown, up),
                "{raw}"
            );
        }
    }

    #[test]
    fn ports_and_ids_are_shortened() {
        for (raw, shown) in [
            ("0.0.0.0:8080->80/tcp, [::]:8080->80/tcp", "8080 → 80"),
            (":::53->53/udp, 127.0.0.1:5432->5432/tcp", "53 → 53/udp, 127.0.0.1:5432 → 5432"),
            ("6379/tcp", "6379"),
            ("", ""),
        ] {
            assert_eq!(ports(raw), shown);
        }
        for (id, short) in [
            ("sha256:0123456789abcdef", "0123456789ab"),
            ("0123456789abcdef", "0123456789ab"),
            ("sha256:", "sha256"),
            ("", ""),
        ] {
            assert_eq!(short_id(id), short);
        }
    }

    #[test]
    fn restart_policies_and_health_checks_read_as_sentences() {
        for (policy, long, short) in [
            ("unless-stopped", "除非手动停止，否则自动重新启动", "除非手动停止（unless-stopped）"),
            ("always", "总是重新启动", "总是重新启动"),
            ("no", "不自动重新启动", "不自动重新启动"),
            ("custom", "custom", "custom"),
        ] {
            assert_eq!([false, true].map(|brief| restart(policy, brief, "zh-Hans")), [long, short]);
        }
        for (state, ns, lang, shown) in [
            (Some("healthy"), Some(30_000_000_000), "zh-Hans", "已通过 · 每 30 秒检查"),
            (Some("starting"), Some(1_500_000_000), "zh-Hans", "检查中 · 每 1.5 秒检查"),
            (Some("healthy"), Some(1_500_000_000), "ru", "Норма · Раз в 1,5 с"),
            (Some("unhealthy"), Some(0), "zh-Hans", "未通过"),
            (None, Some(30_000_000_000), "zh-Hans", "无健康检查"),
        ] {
            assert_eq!(health(state, ns, lang), shown);
        }
    }

    fn raw(cpu: Option<&str>, memory: Option<&str>) -> Container {
        Container {
            id: "a".repeat(64),
            name: "web".into(),
            image: "nginx".into(),
            state: "running".into(),
            status: "Up 2 hours".into(),
            ports: String::new(),
            project: None,
            cpu: cpu.map(str::to_owned),
            memory: memory.map(str::to_owned),
        }
    }

    #[test]
    fn the_containers_of_a_host_show_load_and_time() {
        let stopped = Container {
            state: "exited".into(),
            status: "Exited (0) 2 hours ago".into(),
            ..raw(None, None)
        };
        for (container, running, load, standing) in [
            (raw(Some("0.25%"), None), true, "0.25%", "已运行 2 小时"),
            (raw(None, None), true, "无健康检查", "已运行 2 小时"),
            (stopped, false, "2 小时前正常退出", "2 小时前正常退出"),
        ] {
            let row = HostContainer::new(&container, "zh-Hans");
            assert_eq!((row.running, row.load.as_str(), row.standing.as_str()), (running, load, standing));
        }
        assert_eq!(HostContainer::new(&raw(Some("0.25%"), None), "ru").load, "0,25%");
    }

    #[test]
    fn measured_values_follow_the_language() {
        for (lang, cpu, used, usage, limit) in [
            ("en", "12.60%", "52.5 MiB", "52.5 MiB / 1.5 GiB", "1.5 GiB"),
            ("ru", "12,60%", "52,5 MiB", "52,5 MiB / 1,5 GiB", "1,5 GiB"),
        ] {
            let row = ContainerRow::new(&raw(Some("12.60%"), Some("52.5 MiB / 1.5 GiB")), lang);
            assert_eq!((row.cpu.as_str(), row.load.as_str(), row.cpu_share), (cpu, "13%", Some(0.126)));
            assert_eq!([&row.memory, &row.memory_usage, &row.memory_limit], [used, usage, limit]);
            assert_eq!(row.memory_share, Some(52.5 / 1536.));
        }
        for (memory, usage, share) in [
            ("512 MiB / 1024 MiB", "512 / 1024 MiB", Some(0.5)),
            ("3 GB / 2 GB", "3 / 2 GB", Some(1.)),
            ("1 kB / 1 MB", "1 kB / 1 MB", Some(0.001)),
            ("12 MB", "12 MB", None),
            ("1 GB / 0 GB", "1 / 0 GB", None),
        ] {
            let row = ContainerRow::new(&raw(None, Some(memory)), "en");
            assert_eq!((row.memory_usage.as_str(), row.memory_share), (usage, share));
        }
        let idle = ContainerRow::new(&raw(None, None), "en");
        assert_eq!(
            (idle.cpu.as_str(), idle.load.as_str(), idle.cpu_share, idle.memory.as_str()),
            ("", "", None, "")
        );
    }

    fn image(dangling: bool) -> ContainerImage {
        ContainerImage {
            id: format!("sha256:{}", "ab".repeat(32)),
            repository: "acme/app".into(),
            tag: "2.4".into(),
            size: "1.25GB".into(),
            created_at: String::new(),
            dangling,
            architecture: String::new(),
            layers: None,
            command: String::new(),
            workdir: String::new(),
        }
    }

    fn volume(name: &str) -> docker::Volume {
        docker::Volume {
            name: name.into(),
            driver: "local".into(),
            mountpoint: String::new(),
            created_at: String::new(),
            size: "36.5MB".into(),
            project: None,
        }
    }

    #[test]
    fn a_repair_command_names_only_a_plain_account() {
        use ContainerStatus::*;
        for (status, user, command) in [
            (PermissionDenied, "deploy.app-1", Some("sudo usermod -aG docker deploy.app-1")),
            (PermissionDenied, "x;id", Some("sudo usermod -aG docker $USER")),
            (PermissionDenied, "1st", Some("sudo usermod -aG docker $USER")),
            (PermissionDenied, "", Some("sudo usermod -aG docker $USER")),
            (DaemonDown, "deploy", Some("sudo systemctl start docker")),
            (ConnectionFailed, "deploy", None),
        ] {
            assert_eq!(container_fix(status, user).as_deref(), command);
        }
    }

    #[test]
    fn each_tab_counts_what_it_lists() {
        let mut state = State {
            lang: "en",
            ..Default::default()
        };
        let mut stopped = raw(None, None);
        stopped.state = "exited".into();
        state.rows.containers = vec![ContainerRow::new(&raw(None, None), "en"), ContainerRow::new(&stopped, "en")];
        state.rows.images = [(false, vec!["web".to_owned()]), (true, vec![]), (true, vec![])]
            .map(|(dangling, users)| ImageRow::new(image(dangling), &users, "en"))
            .into();
        let mounts = HashMap::from([("web".into(), "/data".into())]);
        state.rows.volumes = vec![VolumeRow::new(volume("cache"), mounts, "en")];
        for (tab, counts, summary, note) in [
            (
                Tab::Containers,
                &["2", "1", "1"][..],
                "",
                "Docker 29.1.2 · Compose 2.29.7 · Refresh every 2 seconds",
            ),
            (Tab::Images, &["3", "1", "2"], "", "Dangling 2 · 1.25GB + 1.25GB"),
            (Tab::Volumes, &[], "Volumes 1 · In use 1", "“—” means the driver does not report size"),
            (Tab::Networks, &[], "Networks 0", ""),
        ] {
            let mut view = ContainersSnapshot {
                tab,
                version: "29.1.2".into(),
                compose: Some("2.29.7".into()),
                ..Default::default()
            };
            state.describe(&mut view);
            assert_eq!(view.filters.iter().map(|filter| filter.count.as_str()).collect::<Vec<_>>(), counts);
            assert_eq!(view.summary, summary);
            assert_eq!(view.note, note);
        }
    }

    #[test]
    fn resources_name_their_users_in_the_language() {
        let users = ["a", "b", "c", "d"].map(str::to_owned);
        for (dangling, users, lang, name, usage, size) in [
            (false, &users[..], "en", "acme/app:2.4", "a, b, c", "1.25GB"),
            (true, &[][..], "ru", "<none>:<none>", "Не используется", "1,25GB"),
        ] {
            let row = ImageRow::new(image(dangling), users, lang);
            assert_eq!([&row.name, &row.short_id, &row.usage, &row.size], [name, "abababababab", usage, size]);
            assert_eq!(row.reference == row.image.id, dangling);
            assert_eq!(row.disabled_reason.is_some(), !dangling);
        }
        let mounts = HashMap::from([("web".into(), "/data".into()), ("db".into(), "/var".into())]);
        let named = VolumeRow::new(volume("cache"), mounts, "zh-Hans");
        assert_eq!([&named.name, &named.mounted, &named.size], ["cache", "db → /var, web → /data", "36.5MB"]);
        let free = VolumeRow::new(volume(&"f".repeat(64)), HashMap::new(), "ru");
        assert_eq!([&free.name, &free.mounted, &free.size], ["ffffffffffff", "Не смонтирован", "36,5MB"]);
        let network = |name: &str| docker::Network {
            id: "c".repeat(64),
            name: name.into(),
            driver: "bridge".into(),
            scope: "local".into(),
            subnet: String::new(),
            gateway: String::new(),
            project: None,
        };
        let joined = HashMap::from([("web".into(), "10.0.0.2".into()), ("db".into(), "10.0.0.3".into())]);
        let used = NetworkRow::new(network("app"), joined, "zh-Hans");
        assert_eq!([&used.short_id, &used.attached], ["cccccccccccc", "db, web"]);
        assert!(!used.builtin && used.disabled_reason.is_some());
        let builtin = NetworkRow::new(network("host"), HashMap::new(), "zh-Hans");
        assert_eq!(
            (builtin.attached.as_str(), builtin.builtin, builtin.disabled_reason.is_some()),
            ("无", true, true)
        );
    }
}
