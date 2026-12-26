//! Docker CLI output is untrusted. Keep complete container IDs and match stats by ID only.
//! Each JSON record is bounded by the SSH capture limit. Reject oversized fields instead of
//! shortening identities or file paths. Compose reports its config paths as a comma-separated string.
//! Run arguments are shell words after the Docker prefix. Values are sent separately using a quoted
//! here-document. Every entry must contain "=" so it cannot close that document. Details and RunSpec deliberately have no Debug implementation.

use std::collections::HashMap;
use std::fmt::Write;

use serde_json::Value;

use crate::script::quote;
use crate::script::{C_MESSAGES, first, split};

const FIELD_LIMIT: usize = 4096;
const RECORD_LIMIT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefix {
    Docker,
    SudoDocker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeResult {
    Ready { version: String, compose: Option<String> },
    PermissionDenied,
    NotInstalled,
    DaemonDown,
    SudoNeedsPassword,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
    pub project: Option<String>,
    pub cpu: Option<String>,
    pub memory: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub status: String,
    pub config_files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Image {
    pub id: String,
    pub repository: String,
    pub tag: String,
    pub size: String,
    pub created_at: String,
    pub dangling: bool,
    pub architecture: String,
    pub layers: Option<u32>,
    pub command: String,
    pub workdir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Volume {
    pub name: String,
    pub driver: String,
    pub mountpoint: String,
    pub created_at: String,
    pub size: String,
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub subnet: String,
    pub gateway: String,
    pub project: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Details {
    pub image_id: String,
    pub image_created: String,
    pub command: String,
    pub id: String,
    pub name: String,
    pub image: String,
    pub env: Vec<String>,
    pub ports: Vec<Port>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<(String, String)>,
    pub restart: String,
    pub restart_count: u64,
    pub health: Option<String>,
    pub health_interval_ns: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub container_port: String,
    pub host_ip: String,
    pub host_port: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub kind: String,
    pub source: String,
    pub destination: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullLine {
    Layer {
        id: String,
        status: String,
        current: Option<u64>,
        total: Option<u64>,
    },
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
    Debug,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Restart,
    Remove { volumes: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposeAction {
    Start,
    Stop,
    Restart,
    Rebuild,
    Down,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct RunSpec {
    pub image: String,
    pub name: String,
    pub ports: Vec<String>,
    pub env: Vec<String>,
    pub mounts: Vec<String>,
    pub restart: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    Newline,
    InvalidImage,
    InvalidEnv,
    Nul,
}

impl Prefix {
    pub fn command(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::SudoDocker => "sudo -n docker",
        }
    }
}

pub fn probe_script(prefix: Prefix) -> String {
    let docker = prefix.command();
    format!(
        r#"{C_MESSAGES}{docker} version --format '{{{{json .}}}}' 2>&1 || exit $?
{docker} compose version --short 2>/dev/null || :"#
    )
}

pub fn probe(output: &str, exit: Option<u32>) -> ProbeResult {
    use ProbeResult::*;
    if exit == Some(0)
        && let Some(version) = rows(output).find_map(|row| field(&row["Server"], "Version"))
    {
        let compose = output.lines().map(str::trim).find(|line| {
            let number = line.strip_prefix('v').unwrap_or(line);
            line.len() <= FIELD_LIMIT
                && number
                    .split_once('.')
                    .is_some_and(|(major, rest)| rest.starts_with(|c: char| c.is_ascii_digit()) && major.parse().is_ok_and(|major: u32| major >= 2))
                && !line.contains(char::is_whitespace)
        });
        return Ready {
            version,
            compose: compose.map(str::to_owned),
        };
    }
    let error = output.to_ascii_lowercase();
    if error.contains("a password is required") {
        SudoNeedsPassword
    } else if (error.contains("permission denied") && error.contains("docker.sock"))
        || error.contains("sudo: not found")
        || error.contains("sudo: command not found")
    {
        PermissionDenied
    } else if exit == Some(127) || error.contains("docker: not found") || error.contains("docker: command not found") {
        NotInstalled
    } else {
        DaemonDown
    }
}

fn sampling(prefix: Prefix) -> String {
    let docker = prefix.command();
    let fields = quote(
        r#"{"ID":{{json .ID}},"Names":{{json .Names}},"Image":{{json .Image}},"State":{{json .State}},"Status":{{json .Status}},"Ports":{{json .Ports}},"Project":{{json (.Label "com.docker.compose.project")}}}"#,
    );
    format!(
        r#"printf '\n==> ps <==\n'
{C_MESSAGES}{docker} ps -a --no-trunc --format {fields} || exit $?"#
    )
}

pub fn panel_script(prefix: Prefix) -> String {
    format!(
        r#"{}
printf '\n==> end <==\n'"#,
        sampling(prefix)
    )
}

pub fn refresh_script(prefix: Prefix) -> String {
    let docker = prefix.command();
    let panel = sampling(prefix);
    format!(
        r#"{panel}
printf '\n==> compose <==\n'
{docker} compose ls -a --format json
printf '\n==> end <==\n'"#
    )
}

pub fn refresh(output: &str) -> Option<(Vec<Container>, Vec<Project>)> {
    let parts = split(output)?;
    let ps = first(&parts, "ps")?;
    let stats = first(&parts, "stats").unwrap_or_default();
    Some((containers(ps, stats), projects(first(&parts, "compose").unwrap_or_default())))
}

fn json(record: &str) -> Option<Value> {
    if record.len() > RECORD_LIMIT {
        return None;
    }
    serde_json::from_str(record).ok()
}

fn rows(output: &str) -> impl Iterator<Item = Value> {
    output.lines().filter_map(json)
}

fn records(output: &str) -> impl Iterator<Item = Value> {
    let mut items = Vec::new();
    let mut start = None;
    let mut offset = 0;
    for line in output.split_inclusive('\n') {
        let from = offset;
        offset += line.len();
        match line.trim_end() {
            "[" => start = Some((from, items.len())),
            "]" => {
                if let Some((from, count)) = start.take()
                    && let Some(Value::Array(array)) = json(&output[from..offset])
                {
                    items.truncate(count);
                    items.extend(array);
                }
            }
            _ => match json(line) {
                Some(Value::Array(array)) => items.extend(array),
                Some(row) => items.push(row),
                None => {}
            },
        }
    }
    items.into_iter()
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| s.len() <= FIELD_LIMIT && !s.contains('\0'))
}

fn field(row: &Value, key: &str) -> Option<String> {
    text(&row[key]).filter(|s| !s.is_empty()).map(str::to_owned)
}

fn container_id(id: &Value) -> Option<&str> {
    text(id).filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn project(row: &Value) -> Option<String> {
    if row.get("Project").is_some() {
        return field(row, "Project");
    }
    text(&row["Labels"])?
        .split(',')
        .find_map(|label| label.strip_prefix("com.docker.compose.project="))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

pub fn apply_stats(containers: &mut [Container], stats: &str) {
    let mut usage: HashMap<_, _> = rows(stats)
        .filter_map(|row| {
            let id = container_id(&row["ID"])?;
            Some((id.to_owned(), (field(&row, "CPUPerc"), field(&row, "MemUsage"))))
        })
        .collect();
    for row in containers {
        if let Some((cpu, memory)) = usage.remove(row.id.as_str()) {
            row.cpu = cpu;
            row.memory = memory;
        }
    }
}

pub fn containers(ps: &str, stats: &str) -> Vec<Container> {
    let mut list: Vec<_> = rows(ps)
        .filter_map(|row| {
            let id = container_id(&row["ID"])?;
            let name = field(&row, "Names")?;
            let image = field(&row, "Image")?;
            let state = field(&row, "State")?;
            let status = field(&row, "Status")?;

            Some(Container {
                id: id.to_owned(),
                name,
                image,
                state,
                status,
                ports: field(&row, "Ports").unwrap_or_default(),
                project: project(&row),
                cpu: None,
                memory: None,
            })
        })
        .collect();
    apply_stats(&mut list, stats);
    list
}

pub fn project_members<'a>(rows: impl Iterator<Item = &'a Container>, project: &str) -> Vec<(String, String)> {
    let mut members: Vec<_> = rows
        .filter(|r| r.project.as_deref() == Some(project))
        .map(|r| (r.id.clone(), r.name.clone()))
        .collect();
    members.sort();
    members
}

pub fn projects(compose_ls: &str) -> Vec<Project> {
    records(compose_ls)
        .filter_map(|row| {
            let files = text(&row["ConfigFiles"])?;
            if files.split(',').any(|path| path.is_empty() || path.contains(['\r', '\n'])) {
                return None;
            }
            Some(Project {
                name: field(&row, "Name")?,
                status: field(&row, "Status")?,
                config_files: files.split(',').map(str::to_owned).collect(),
            })
        })
        .collect()
}

pub fn images(output: &str) -> Vec<Image> {
    rows(output)
        .filter_map(|row| {
            let repository = field(&row, "Repository")?;
            let tag = field(&row, "Tag")?;
            Some(Image {
                id: field(&row, "ID")?,
                dangling: repository == "<none>" && tag == "<none>",
                repository,
                tag,
                size: field(&row, "Size")?,
                created_at: field(&row, "CreatedAt").unwrap_or_default(),
                ..Default::default()
            })
        })
        .collect()
}

pub fn volumes(output: &str) -> Vec<Volume> {
    rows(output)
        .filter_map(|row| {
            Some(Volume {
                name: field(&row, "Name")?,
                driver: field(&row, "Driver")?,
                mountpoint: field(&row, "Mountpoint").unwrap_or_default(),
                size: field(&row, "Size").unwrap_or_default(),
                project: project(&row),
                ..Default::default()
            })
        })
        .collect()
}

pub fn networks(output: &str) -> Vec<Network> {
    rows(output)
        .filter_map(|row| {
            Some(Network {
                id: field(&row, "ID")?,
                name: field(&row, "Name")?,
                driver: field(&row, "Driver")?,
                scope: field(&row, "Scope")?,
                project: project(&row),
                ..Default::default()
            })
        })
        .collect()
}

fn command(program: Option<&str>, args: &Value) -> String {
    let mut result = program.unwrap_or_default().to_owned();
    for arg in args.as_array().into_iter().flatten() {
        let Some(part) = text(arg) else { return String::new() };
        if result.len() + part.len() + 1 > FIELD_LIMIT {
            return String::new();
        }
        if !result.is_empty() {
            result.push(' ');
        }
        result.push_str(part);
    }
    result
}

fn indexed(output: &str, key: &str) -> HashMap<String, Value> {
    rows(output).filter_map(|row| Some((field(&row, key)?, row))).collect()
}

pub fn image_details(images: &mut [Image], output: &str) {
    let records = indexed(output, "Id");
    for image in images {
        let Some(row) = records.get(&image.id) else { continue };
        if let Some(created) = field(row, "Created") {
            image.created_at = created;
        }
        if let (Some(os), Some(arch)) = (field(row, "Os"), field(row, "Architecture")) {
            image.architecture = format!("{os}/{arch}");
        }
        image.layers = row["RootFS"]["Layers"].as_array().map(|layers| layers.len() as u32);
        let config = &row["Config"];
        image.command = command(None, &config["Cmd"]);
        image.workdir = field(config, "WorkingDir").unwrap_or_default();
    }
}

pub fn volume_details(volumes: &mut [Volume], output: &str) {
    let records = indexed(output, "Name");
    for volume in volumes {
        let Some(row) = records.get(&volume.name) else { continue };
        volume.created_at = field(row, "CreatedAt").unwrap_or_default();
        if let Some(path) = field(row, "Mountpoint") {
            volume.mountpoint = path;
        }
    }
}

pub fn network_details(networks: &mut [Network], output: &str) {
    let records = indexed(output, "Id");
    for network in networks {
        let Some(row) = records.get(&network.id) else { continue };
        let addresses = |key| {
            row["IPAM"]["Config"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|config| field(config, key))
                .collect::<Vec<_>>()
                .join(", ")
        };
        network.subnet = addresses("Subnet");
        network.gateway = addresses("Gateway");
    }
}

pub fn inspect(output: &str) -> Option<Details> {
    records(output).find_map(|row| {
        let id = container_id(&row["Id"])?;
        let name = text(&row["Name"])?.strip_prefix('/')?;
        if name.is_empty() {
            return None;
        }
        let config = &row["Config"];
        let settings = &row["NetworkSettings"];
        let mut ports = Vec::new();
        if let Some(bindings) = settings["Ports"].as_object() {
            for (container_port, addresses) in bindings {
                if container_port.len() > "65535/sctp".len() {
                    continue;
                }
                for address in addresses.as_array().into_iter().flatten() {
                    if let Some(host_port) = field(address, "HostPort") {
                        ports.push(Port {
                            container_port: container_port.clone(),
                            host_ip: field(address, "HostIp").unwrap_or_default(),
                            host_port,
                        });
                    }
                }
            }
        }
        let networks = settings["Networks"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.len() <= FIELD_LIMIT)
            .map(|(name, net)| (name.clone(), field(net, "IPAddress").unwrap_or_default()))
            .collect();
        let mounts = row["Mounts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|mount| {
                let kind = field(mount, "Type")?;
                let source = if kind == "volume" {
                    field(mount, "Name")?
                } else {
                    text(&mount["Source"])?.to_owned()
                };
                Some(Mount {
                    kind,
                    source,
                    destination: field(mount, "Destination")?,
                    read_only: !mount["RW"].as_bool()?,
                })
            })
            .collect();
        Some(Details {
            command: command(text(&row["Path"]), &row["Args"]),
            image_created: String::new(),
            image_id: field(&row, "Image").unwrap_or_default(),
            id: id.to_owned(),
            name: name.to_owned(),
            image: field(config, "Image")?,
            env: config["Env"].as_array().into_iter().flatten().filter_map(text).map(str::to_owned).collect(),
            ports,
            mounts,
            networks,
            restart: field(&row["HostConfig"]["RestartPolicy"], "Name").unwrap_or_default(),
            restart_count: row["RestartCount"].as_u64().unwrap_or_default(),
            health: field(&row["State"]["Health"], "Status"),
            health_interval_ns: config["Healthcheck"]["Interval"].as_u64(),
        })
    })
}

pub fn bytes(size: &str) -> Option<u64> {
    let size = size.trim();
    let (number, unit) = size.split_at(size.find(|c: char| c.is_ascii_alphabetic())?);
    let factor = match unit {
        "B" => 1.,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    let n = number.trim().parse::<f64>().ok()? * factor;
    (0.0..u64::MAX as f64).contains(&n).then(|| n.round() as u64)
}

pub fn pull_line(line: &str) -> PullLine {
    let Some((id, message)) = line
        .trim()
        .split_once(": ")
        .filter(|(id, msg)| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()) && !msg.is_empty() && msg.len() <= FIELD_LIMIT)
    else {
        return PullLine::Other(line[..line.floor_char_boundary(FIELD_LIMIT)].to_owned());
    };
    let (status, progress) = message.split_once('[').unwrap_or((message, ""));
    let amounts = progress
        .split_once(']')
        .and_then(|(_, sizes)| sizes.split_once('/'))
        .and_then(|(current, total)| bytes(current).zip(bytes(total)));
    let (current, total) = amounts.unzip();
    PullLine::Layer {
        id: id.to_owned(),
        status: status.trim().to_owned(),
        current,
        total,
    }
}

pub fn log_level(line: &str) -> (Level, &str) {
    for word in line.split(|c: char| !c.is_alphanumeric() && c != '_') {
        if word.eq_ignore_ascii_case("info") {
            return (Level::Info, word);
        }
        if word.eq_ignore_ascii_case("warn") || word.eq_ignore_ascii_case("warning") {
            return (Level::Warn, word);
        }
        if word.eq_ignore_ascii_case("error") || word.eq_ignore_ascii_case("fatal") {
            return (Level::Error, word);
        }
        if word.eq_ignore_ascii_case("debug") {
            return (Level::Debug, word);
        }
    }
    (Level::Other, &line[..0])
}

pub fn is_container_shell(line: Option<&str>) -> bool {
    line.is_some_and(|s| s.starts_with("exec docker exec -it ") || s.starts_with("exec sudo -n docker exec -it "))
}

pub fn exec_command(prefix: Prefix, id: &str) -> String {
    format!(
        "exec {} exec -it {} sh -c 'command -v bash >/dev/null && exec bash || exec sh'",
        prefix.command(),
        quote(id)
    )
}

pub fn action_script(prefix: Prefix, action: Action, id: &str) -> String {
    let command = match action {
        Action::Start => "start",
        Action::Stop => "stop",
        Action::Restart => "restart",
        Action::Remove { volumes: false } => "rm",
        Action::Remove { volumes: true } => "rm -v",
    };
    format!("{} {command} -- {}", prefix.command(), quote(id))
}

pub fn compose_script(prefix: Prefix, project: &Project, action: ComposeAction) -> String {
    let mut script = format!("{} compose -p {}", prefix.command(), quote(&project.name));
    for file in &project.config_files {
        write!(script, " -f {}", quote(file)).unwrap();
    }
    script.push_str(match action {
        ComposeAction::Start => " start",
        ComposeAction::Stop => " stop",
        ComposeAction::Restart => " restart",
        ComposeAction::Rebuild => " up -d --build",
        ComposeAction::Down => " down",
    });
    script
}

pub const SYSTEM_PRUNE: &str = "system prune -f";
pub const SYSTEM_DF: &str = "system df --format '{{json .}}'";
pub const DANGLING_IMAGES: &str = "image ls --filter dangling=true --no-trunc --format '{{json .}}'";

pub fn prune_estimate(df: &str, dangling: &str) -> Option<u64> {
    let summary = indexed(df, "Type");
    let mut total = 0u64;
    for kind in ["Containers", "Build Cache"] {
        let size = field(summary.get(kind)?, "Reclaimable")?;
        total = total.checked_add(bytes(size.split('(').next()?)?)?;
    }
    for row in indexed(dangling, "ID").values() {
        total = total.checked_add(bytes(text(&row["Size"])?)?)?;
    }
    Some(total)
}

fn valid_arg(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= FIELD_LIMIT && !s.contains(['\0', '\n', '\r'])
}

pub fn create_volume(name: &str, driver: &str) -> Option<String> {
    let driver = if driver.is_empty() { "local" } else { driver };
    (valid_arg(name) && valid_arg(driver)).then(|| format!("volume create --driver {} -- {}", quote(driver), quote(name)))
}

pub fn create_network(name: &str, driver: &str, subnet: &str) -> Option<String> {
    let driver = if driver.is_empty() { "bridge" } else { driver };
    if !valid_arg(name) || !valid_arg(driver) || (!subnet.is_empty() && !valid_arg(subnet)) {
        return None;
    }
    let mut args = format!("network create --driver {}", quote(driver));
    if !subnet.is_empty() {
        let _ = write!(args, " --subnet {}", quote(subnet));
    }
    Some(format!("{args} -- {}", quote(name)))
}

pub fn run_args(spec: &RunSpec) -> Result<Vec<String>, RunError> {
    let mut args = vec!["run".to_owned(), "-d".to_owned()];
    let mut option = |flag: &str, value: &str| {
        args.push(flag.to_owned());
        args.push(quote(value));
    };
    if !spec.name.is_empty() {
        option("--name", &spec.name);
    }
    for port in &spec.ports {
        option("-p", port);
    }
    if !spec.env.is_empty() {
        option("--env-file", "/dev/stdin");
    }
    for mount in &spec.mounts {
        option("-v", mount);
    }
    if !spec.restart.is_empty() {
        option("--restart", &spec.restart);
    }
    args.push(quote(&spec.image));
    if args.iter().chain(&spec.env).any(|arg| arg.contains(['\n', '\r'])) {
        return Err(RunError::Newline);
    }
    if args.iter().chain(&spec.env).any(|arg| arg.contains('\0')) {
        return Err(RunError::Nul);
    }
    if spec.env.iter().any(|s| {
        !s.split_once('=')
            .is_some_and(|(key, _)| !key.is_empty() && !key.starts_with('#') && !key.contains(char::is_whitespace))
    }) {
        return Err(RunError::InvalidEnv);
    }
    if spec.image.trim().is_empty() || spec.image.starts_with('-') {
        return Err(RunError::InvalidImage);
    }
    Ok(args)
}

pub fn run_preview(spec: &RunSpec) -> String {
    run_args(spec).map(|args| format!("docker {}", args.join(" "))).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "af13b4723ee7dc256278d80341de9f55bba07652316543bf6fd7fa5eb9bc8acf";
    const PS: &str = r#"{"Command":"\"nginx -g 'daemon off;'\"","CreatedAt":"2024-12-03 10:00:00 +0000 UTC","ID":"af13b4723ee7dc256278d80341de9f55bba07652316543bf6fd7fa5eb9bc8acf","Image":"nginx:1.27","Labels":"com.docker.compose.service=web,com.docker.compose.project=site,com.docker.compose.version=2.29.7","LocalVolumes":"0","Mounts":"/srv/www","Names":"site-web-1","Networks":"site_default","Ports":"0.0.0.0:8080-\u003e80/tcp","RunningFor":"2 hours ago","Size":"0B","State":"running","Status":"Up 2 hours (healthy)"}"#;
    const STATS: &str = r#"{"BlockIO":"0B / 0B","CPUPerc":"113.20%","Container":"af13b4723ee7dc256278d80341de9f55bba07652316543bf6fd7fa5eb9bc8acf","ID":"af13b4723ee7dc256278d80341de9f55bba07652316543bf6fd7fa5eb9bc8acf","MemPerc":"0.51%","MemUsage":"20.89MiB / 4GiB","Name":"site-web-1","NetIO":"1.02kB / 0B","PIDs":"3"}"#;

    #[test]
    fn probe_classifies_outputs() {
        use ProbeResult::*;
        let version = r#"{"Client":{"Version":"27.3.0","ApiVersion":"1.47"},"Server":{"Version":"27.3.1","ApiVersion":"1.47","Os":"linux"}}"#;
        let mixed = format!("WARNING: deprecated option\n\n{{\"Client\":\n{version}\n2.29.7\n");
        assert_eq!(
            probe(&mixed, Some(0)),
            Ready {
                version: "27.3.1".into(),
                compose: Some("2.29.7".into())
            }
        );
        assert_eq!(
            probe(version, Some(0)),
            Ready {
                version: "27.3.1".into(),
                compose: None
            }
        );
        for (line, known) in [
            ("5.5.0", true),
            ("v5.6.0", true),
            ("v2.40.3-desktop.1", true),
            ("10.0.0", true),
            ("1.29.2", false),
            ("2.x", false),
            ("5", false),
        ] {
            let found = Ready {
                version: "27.3.1".into(),
                compose: known.then(|| line.to_owned()),
            };
            assert_eq!(probe(&format!("{version}\n{line}\n"), Some(0)), found, "{line}");
        }
        for (line, exit, want) in [
            (
                "permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock",
                1,
                PermissionDenied,
            ),
            ("permission denied opening ~/.docker/config.json", 1, DaemonDown),
            ("dial unix /var/run/docker.sock:\nconnect: Permission denied", 1, PermissionDenied),
            (
                "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?",
                1,
                DaemonDown,
            ),
            ("sh: docker: not found", 127, NotInstalled),
            ("sudo: a password is required", 1, SudoNeedsPassword),
            ("sh: 1: sudo: not found", 127, PermissionDenied),
            (r#"{"Client":{"Version":"27.3.1"},"Server":null}"#, 1, DaemonDown),
            (version, 1, DaemonDown),
        ] {
            assert_eq!(probe(line, Some(exit)), want, "{line}");
        }
    }

    #[test]
    fn containers_skip_bad_lines() {
        let mixed = format!(
            "WARNING: stale config\n{PS}\n\n{{\"ID\":\"bad\"\n{{}}\n{}\n{}",
            PS.replace(ID, "af13b4723ee7"),
            PS.replace("site-web-1", &"界".repeat(5000))
        );
        let rows = containers(&mixed, "");
        assert_eq!(rows.len(), 1);
        let web = &rows[0];
        assert_eq!(web.id, ID);
        assert_eq!(web.name, "site-web-1");
        assert_eq!(web.project.as_deref(), Some("site"));
        assert_eq!(web.ports, "0.0.0.0:8080->80/tcp");
        assert_eq!(web.cpu, None);
        assert_eq!(web.memory, None);
    }

    #[test]
    fn stats_join_by_id() {
        let other = PS.replace(ID, &"b".repeat(64));
        let rows = containers(&format!("{other}\n{PS}"), &format!("WARNING: swap disabled\n{{\"ID\":\n{STATS}"));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].cpu, None);
        assert_eq!(rows[1].cpu.as_deref(), Some("113.20%"));
        assert_eq!(rows[1].memory.as_deref(), Some("20.89MiB / 4GiB"));
    }

    #[test]
    fn compose_projects_keep_config_files() {
        let ls = r#"WARNING: obsolete version
[{"Name":"cut"
[{"Name":"site","Status":"running(2)","ConfigFiles":"/opt/web site/compose.yaml,/opt/it's $prod.yaml"},{}]"#;
        let rows = projects(ls);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].config_files, ["/opt/web site/compose.yaml", "/opt/it's $prod.yaml"]);
        assert_eq!(
            compose_script(Prefix::SudoDocker, &rows[0], ComposeAction::Rebuild),
            r"sudo -n docker compose -p 'site' -f '/opt/web site/compose.yaml' -f '/opt/it'\''s $prod.yaml' up -d --build"
        );
        let pretty = "[\n  {\"Name\":\"site\",\"Status\":\"running(1)\",\"ConfigFiles\":\"/opt/compose.yaml\"}\n]";
        assert_eq!(projects(pretty).len(), 1);
        assert_eq!(projects(&pretty.replace("  ", "")).len(), 1);
        assert_eq!(projects(&format!("[\n{ls}")).len(), 1);
    }

    #[test]
    fn images_mark_dangling() {
        let rows = images(
            r#"{"Containers":"N/A","CreatedAt":"2024-12-03 10:00:00 +0000 UTC","CreatedSince":"2 hours ago","Digest":"\u003cnone\u003e","ID":"e23bfae0d838","Repository":"nginx","SharedSize":"N/A","Size":"192MB","Tag":"1.27","UniqueSize":"N/A","VirtualSize":"192MB"}
WARNING: deprecated
{"ID":
{"ID":"5a34d8d64b8f","Repository":"\u003cnone\u003e","Size":"22MB","Tag":"\u003cnone\u003e"}
{"ID":"7608546b8f72","Repository":"busybox","Size":"4MB","Tag":"<none>"}"#,
        );
        assert_eq!(rows.iter().map(|i| i.dangling).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn pull_line_parses_layers() {
        assert_eq!(
            pull_line("e4fff0779e6d: Downloading [=>    ]  983kB/29.13MB"),
            PullLine::Layer {
                id: "e4fff0779e6d".into(),
                status: "Downloading".into(),
                current: Some(983000),
                total: Some(29130000)
            }
        );
        assert_eq!(
            pull_line("f731d18a38a3: Pull complete"),
            PullLine::Layer {
                id: "f731d18a38a3".into(),
                status: "Pull complete".into(),
                current: None,
                total: None
            }
        );
        for text in ["latest: Pulling from library/nginx", "Digest: sha256:abc", "WARNING: error", ""] {
            assert_eq!(pull_line(text), PullLine::Other(text.to_owned()));
        }
    }

    #[test]
    fn log_level_keywords() {
        for (line, want) in [
            ("2024-12-03T10:00:00Z [INFO] done", Level::Info),
            ("level=warning", Level::Warn),
            ("ERROR: failed", Level::Error),
            ("[debug] errors", Level::Debug),
            ("information errorless", Level::Other),
        ] {
            assert_eq!(log_level(line).0, want);
        }
    }

    fn spec() -> RunSpec {
        RunSpec {
            image: "nginx:1.27".into(),
            name: "site".into(),
            ports: vec!["8080:80".into()],
            env: vec!["MSG=it's $HOME".into()],
            mounts: vec!["/srv/web site:/usr/share/nginx/html:ro".into()],
            restart: "unless-stopped".into(),
        }
    }

    #[test]
    fn run_args_quote_and_reject_newlines() {
        assert_eq!(
            run_args(&spec()).unwrap().join(" "),
            r"run -d --name 'site' -p '8080:80' --env-file '/dev/stdin' -v '/srv/web site:/usr/share/nginx/html:ro' --restart 'unless-stopped' 'nginx:1.27'"
        );
        for i in 0..6 {
            let mut s = spec();
            let field = match i {
                0 => &mut s.name,
                1 => &mut s.image,
                2 => &mut s.ports[0],
                3 => &mut s.env[0],
                4 => &mut s.mounts[0],
                _ => &mut s.restart,
            };
            field.push_str("\nwhoami");
            assert_eq!(run_args(&s), Err(RunError::Newline));
            assert!(run_preview(&s).is_empty());
        }
        let mut s = spec();
        s.env[0].push('\r');
        assert_eq!(run_args(&s), Err(RunError::Newline));
        s.env[0].pop();
        s.mounts[0].push('\0');
        assert_eq!(run_args(&s), Err(RunError::Nul));
        s.mounts[0].pop();
        s.image = "--privileged".into();
        assert_eq!(run_args(&s), Err(RunError::InvalidImage));
    }

    #[test]
    fn preview_matches_args() {
        let s = spec();
        assert_eq!(run_preview(&s), format!("docker {}", run_args(&s).unwrap().join(" ")));
        let minimal = RunSpec {
            image: "alpine".into(),
            ..Default::default()
        };
        assert_eq!(run_preview(&minimal), "docker run -d 'alpine'");
    }

    #[test]
    fn refresh_and_actions_keep_sections_and_arguments_separate() {
        let output = crate::join(&[("ps", PS.as_bytes()), ("stats", STATS.as_bytes()), ("compose", b"[]")]);
        let (rows, projects) = refresh(std::str::from_utf8(&output).unwrap()).unwrap();
        assert_eq!(rows[0].cpu.as_deref(), Some("113.20%"));
        assert!(projects.is_empty());
        assert!(refresh("==> ps <==\n").is_none());
        let script = refresh_script(Prefix::SudoDocker);
        assert!(script.contains("sudo -n docker ps -a --no-trunc"));
        assert!(script.contains("|| exit") && !script.contains("docker stats"));
        assert!(script.contains("com.docker.compose.project"));
        assert!(script.contains("sudo -n docker compose ls -a"));
        assert_eq!(
            action_script(Prefix::Docker, Action::Remove { volumes: true }, "a'b"),
            r"docker rm -v -- 'a'\''b'"
        );
        assert_eq!(action_script(Prefix::SudoDocker, Action::Stop, ID), format!("sudo -n docker stop -- '{ID}'"));
    }

    #[test]
    fn volumes_and_networks_skip_bad_rows() {
        let v = volumes(
            "WARNING: old\n{\"Name\":\n{\"Driver\":\"local\",\"Labels\":\"\",\"Links\":\"N/A\",\"Mountpoint\":\"/srv/data\",\"Name\":\"data\",\"Scope\":\"local\",\"Size\":\"N/A\"}",
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "data");
        let n = networks(
            r#"{"CreatedAt":"2024-12-03 10:00:00 +0000 UTC","Driver":"bridge","ID":"dcbb91d66b2b","IPv6":"false","Internal":"false","Labels":"","Name":"bridge","Scope":"local"}
{"ID":
WARNING: obsolete"#,
        );
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].driver, "bridge");
    }

    #[test]
    fn inspect_reads_identity_and_details() {
        let raw = r#"WARNING: deprecated
[
  {
    "Id":"af13b4723ee7dc256278d80341de9f55bba07652316543bf6fd7fa5eb9bc8acf","Name":"/site-web-1",
    "Config":{"Image":"nginx:1.27","Env":["MODE=a=b"],"Healthcheck":{"Interval":30000000000}},
    "HostConfig":{"RestartPolicy":{"Name":"unless-stopped"}},
    "RestartCount":2,"State":{"Health":{"Status":"healthy"}},
    "Mounts":[{"Type":"volume","Source":"/var/lib/docker/volumes/cache/_data","Name":"cache","Destination":"/cache","RW":false}],
    "NetworkSettings":{"Networks":{"site_default":{"IPAddress":"172.18.0.3"}},"Ports":{"80/tcp":[{"HostIp":"0.0.0.0","HostPort":"8080"}]}}
  }
]"#;
        let d = inspect(raw).unwrap();
        assert!(inspect(&raw.replace('\n', "\r\n")).is_some());
        assert!(inspect(&raw.replace("80/tcp", &"x".repeat(1024))).unwrap().ports.is_empty());
        assert_eq!(d.id, ID);
        assert_eq!(d.name, "site-web-1");
        assert_eq!(d.env, ["MODE=a=b"]);
        assert_eq!(d.mounts[0].source, "cache");
        assert!(d.mounts[0].read_only);
        assert_eq!(d.networks, [("site_default".into(), "172.18.0.3".into())]);
        assert_eq!(d.ports[0].host_port, "8080");
        assert_eq!(d.health.as_deref(), Some("healthy"));
        assert_eq!(d.health_interval_ns, Some(30_000_000_000));
        assert_eq!(d.restart_count, 2);
        assert_eq!(d.restart, "unless-stopped");
        assert!(inspect(&raw.replace(ID, "af13b4723ee7")).is_none());
        assert!(inspect(&raw[..raw.len() - 2]).is_none());
    }
    #[test]
    fn resource_commands_and_default_prune_scope() {
        assert_eq!(create_volume("cache", "").unwrap(), "volume create --driver 'local' -- 'cache'");
        assert_eq!(create_network("net", "", "").unwrap(), "network create --driver 'bridge' -- 'net'");
        assert_eq!(
            create_network("a'b", "$driver", "10.1.0.0/16").unwrap(),
            r"network create --driver '$driver' --subnet '10.1.0.0/16' -- 'a'\''b'"
        );
        assert!(create_volume("  ", "").is_none());
        assert!(create_network("ok", "bridge", "a\nb").is_none());
        assert_eq!(SYSTEM_PRUNE, "system prune -f");
        let df = r#"WARNING: stale
{"Type":"Images","Reclaimable":"200GB (92%)"}
{"Type":"Local Volumes","Reclaimable":"7GB (12%)"}
{"Type":"Containers","Reclaimable":"20MB (10%)"}
{"bad":
{"Type":"Build Cache","Reclaimable":"1.5GB (50%)"}"#;
        let dangling = r#"{"ID":"x","Size":"5MB"}
{"ID":"x","Size":"5MB"}"#;
        assert_eq!(prune_estimate(df, dangling), Some(1_525_000_000));
        assert_eq!(prune_estimate("", dangling), None);
    }

    #[test]
    fn inspect_matches_resource_identity() {
        let mut images = images(r#"{"ID":"sha256:a","Repository":"app","Tag":"latest","Size":"1 MB"}"#);
        image_details(
            &mut images,
            r#"WARNING: docker
{"Id":"wrong","Architecture":"arm64"}
{"Id":"sha256:a","Created":"today","Os":"linux","Architecture":"amd64","RootFS":{"Layers":["a","b"]},"Config":{"Cmd":["node","server.js"],"WorkingDir":"/app"}}"#,
        );
        assert_eq!(images[0].architecture, "linux/amd64");
        assert_eq!(images[0].layers, Some(2));
        assert_eq!(images[0].command, "node server.js");
        assert_eq!(images[0].workdir, "/app");
        let mut volumes = volumes(r#"{"Name":"cache","Driver":"local"}"#);
        volume_details(&mut volumes, r#"{"Name":"cache","CreatedAt":"now","Mountpoint":"/data"}"#);
        assert_eq!(volumes[0].created_at, "now");
        let mut networks = networks(r#"{"ID":"n","Name":"app","Scope":"local","Driver":"bridge"}"#);
        network_details(&mut networks, r#"{"Id":"n","IPAM":{"Config":[{"Subnet":"10.0.0.0/8","Gateway":"10.0.0.1"}]}}"#);
        assert_eq!(networks[0].subnet, "10.0.0.0/8");
        assert_eq!(networks[0].gateway, "10.0.0.1");
        let d = inspect(&format!(
            r#"{{"Id":"{ID}","Name":"/app","Config":{{"Image":"app"}},"Path":"node","Args":["server.js"]}}"#
        ))
        .unwrap();
        assert_eq!(d.command, "node server.js");
    }
    #[test]
    fn project_projection_wins_over_ambiguous_labels() {
        let mut row = json(PS).unwrap();
        row["Project"] = "web".into();
        row["Labels"] = format!("other={},com.docker.compose.project=wrong", "x".repeat(6000)).into();
        assert_eq!(containers(&row.to_string(), "")[0].project.as_deref(), Some("web"));
    }
}
