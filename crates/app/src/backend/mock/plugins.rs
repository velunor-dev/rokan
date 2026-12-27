//! Plugins of the mock agent: the `manage.plugin_*` requests as `crates/agent/src/manage/plugin` answers them, with its
//! checks in its order. What a plugin declares comes from its manifest, those of the hosts and scenes from the
//! embedded packages; `fixed` has the values that only a real server could give.
//! A run moves on by the clock, `STEP` for each step, and is brought up to date by whoever looks at the host: a request,
//! a viewer, a test. Nothing is spawned, so it also goes on without a viewer and follows a paused clock.
//! `held_step` keeps a run at the end of that step until it is released or cancelled.
//! `Run::chunks` is what viewers get, whole, however late they come. A viewer keeps the run it subscribed to, and loses
//! its stream when the sender is gone before `Done` (another agent process, a lost connection).
//! A query or an action holds its plugin from the call to the answer, so one that waits at a gate makes the next `busy`.
//! Recorded calls name the plugin, the query or action and the keys of its arguments, never a value. To see that a value
//! arrived, expect it as the secret `plugin_action.<key>`. An uninstall names the options that are on.
//! A package is on the host when a plugin added it or a service of its name is listed; so a service of that name is what
//! the package brought.
//! A restart forgets the last run number. Numbers come from the clock, so a later one may repeat.
//! A fixed service next to those a query names only starts them, so it is listed as `exited`.
//! `manage.plugin_check` refuses what the package manager of the host has no packages for. What only a real server could
//! have, such as another version, comes from `set_plugin_options`; an installation does not look at it.
//! The scene `NoDocker` refuses every package, because no embedded one needs Docker.
//! shortcut: outputs and replies are not cut (64 KiB, `REPLY_LIMIT`), and no log files are added to the log list; add
//! both when a test needs them.
//! shortcut: a certificate order is not refused while a run works, as the agent does when it comes to the deployment.

use super::manage::{Fixture, answer, data};
use super::{BoxFuture, MockBackend, NOW, SHOWCASE_HOSTS, State, method};
use crate::plugins::manager_name;
use crate::plugins::official::{Bundle, official, sha256};
use rokan_core::collect::manage::{ManageError, ManageRequest, Scope, Service};
use rokan_core::collect::plugins::{
    InstalledPlugin, PluginActionReply, PluginCause, PluginChunk, PluginFailure, PluginFault, PluginOption, PluginOptions, PluginRefusal, PluginRelease,
    PluginRows, PluginSource, PluginStarted, PluginState, PluginStep, PluginTask, PluginUnsupported, ScriptErrorKind, UninstallOptions,
};
use rokan_core::collect::sites::{InstallFailure, Installer};
use rokan_core::collect::{AGENT_VERSION, newer};
use rokan_core::ssh::ManageFault;
use rokan_plugin_core::call::{self, Function};
use rokan_plugin_core::manifest::{Action, ColumnKind, FieldKind, Manifest, Query, QueryKind, plugin_id};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use uuid::Uuid;

const STEP: Duration = Duration::from_millis(500);

/// Contents of one host, for tests and pictures of both apps. The plugin is PostgreSQL where the host uses apt, Redis
/// elsewhere. `Many` has eleven plugins, the last of which failed. `Running` waits in the package step. `RunningScript`
/// adds a plugin from a file to what the host starts with, and waits in its install script. `Refused` starts as the host does, and the next installation finds that another client has begun to
/// remove the plugin, and failed. `Done` set through the app is a run that app started; set here it is another client's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginScene {
    None,
    Stopped,
    Many,
    NoDocker,
    Running,
    RunningScript,
    Done,
    InstallFailed,
    UpdateFailed,
    UninstallFailed,
    Damaged,
    Refused,
}

/// What the next run does differently: the output of some steps, and the step it fails at.
#[derive(Debug, Clone, Default)]
pub struct MockRun {
    pub output: Vec<(PluginStep, String)>,
    pub failure: Option<PluginFailure>,
}

type Refuse = Box<dyn Fn(Option<&str>) -> Option<PluginRefusal> + Send>;

#[derive(Default)]
pub(super) struct Plugins {
    mac: bool,
    unknown: bool,
    list: Vec<InstalledPlugin>,
    rows: HashMap<(String, String), Result<PluginRows, ManageError>>,
    packages: BTreeSet<String>,
    judged: BTreeSet<String>,
    units: BTreeSet<String>,
    run: Option<Run>,
    last: u64,
    asked: BTreeSet<String>,
    held_step: Option<PluginStep>,
    script: MockRun,
    refusal: Option<ManageError>,
    overtaken: bool,
    no_docker: bool,
    lose_reply: bool,
    refuse: Option<Refuse>,
    #[cfg(test)]
    busy_action: bool,
    fail_views: bool,
    fail_lists: bool,
}

struct Run {
    number: u64,
    id: String,
    task: PluginTask,
    at: Option<PluginStep>,
    left: VecDeque<PluginStep>,
    next: Option<Instant>,
    cancelled: bool,
    script: MockRun,
    chunks: watch::Sender<Vec<PluginChunk>>,
}

fn fault(fault: PluginFault) -> ManageError {
    ManageError::Plugin { fault }
}

fn refused(state: PluginState) -> ManageError {
    fault(PluginFault::State { state: Some(state) })
}

fn script(kind: ScriptErrorKind, message: String) -> ManageError {
    fault(PluginFault::Script { kind, message })
}

pub(super) fn excluded(request: &ManageRequest) -> bool {
    use ManageRequest as R;
    matches!(
        request,
        R::Package { .. }
            | R::NginxInclude
            | R::SelinuxAllow
            | R::SiteSave { .. }
            | R::SiteState { .. }
            | R::SiteBanCleanup { .. }
            | R::SiteRestore
            | R::SiteFileWrite { .. }
            | R::CertUpload { .. }
            | R::CertDelete { .. }
    )
}

pub(super) fn is_plugin(request: &ManageRequest) -> bool {
    use ManageRequest as R;
    matches!(
        request,
        R::PluginList
            | R::PluginCheck { .. }
            | R::PluginInstall { .. }
            | R::PluginRetry { .. }
            | R::PluginUninstall { .. }
            | R::PluginQuery { .. }
            | R::PluginAction { .. }
            | R::PluginView
            | R::PluginCancel { .. }
    )
}

fn changes(request: &ManageRequest) -> bool {
    use ManageRequest as R;
    matches!(
        request,
        R::PluginInstall { .. } | R::PluginRetry { .. } | R::PluginUninstall { .. } | R::PluginAction { .. }
    )
}

fn release(b: &Bundle, source: PluginSource, scripts_ok: bool) -> PluginRelease {
    let script = |name| b.package.files.iter().find(|f| f.path == name);
    PluginRelease {
        version: b.package.manifest.version.clone(),
        source,
        sha256: b.sha256.clone(),
        manifest: String::from_utf8_lossy(&b.package.manifest_json).into_owned(),
        files: ["server.js", "ui.js"]
            .into_iter()
            .filter_map(script)
            .map(|f| (f.path.clone(), sha256(&f.data)))
            .collect(),
        scripts_ok,
        source_version: None,
    }
}

fn edited(b: &Bundle, edit: impl FnOnce(&mut Map<String, Value>)) -> String {
    let mut m = serde_json::from_slice(&b.package.manifest_json).unwrap_or_default();
    edit(&mut m);
    Value::Object(m).to_string()
}

fn older(b: &Bundle) -> PluginRelease {
    let mut parts: Vec<u32> = b.package.manifest.version.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    for n in parts.iter_mut().rev() {
        if *n > 0 {
            *n -= 1;
            break;
        }
        *n = 9;
    }
    let version = parts.iter().map(u32::to_string).collect::<Vec<_>>().join(".");
    let mut r = release(b, PluginSource::Official, true);
    r.manifest = edited(b, |m| {
        m.insert("version".into(), version.clone().into());
    });
    r.sha256 = sha256(r.manifest.as_bytes());
    if let Some(server) = r.files.get_mut("server.js") {
        *server = r.sha256.clone();
    }
    r.version = version;
    r
}

fn local(id: &str, name: &str, summary: &str) -> InstalledPlugin {
    let b = &official()[0];
    let manifest = edited(b, |m| {
        m.retain(|key, _| matches!(key.as_str(), "api" | "agent" | "version"));
        m.extend([
            ("id".into(), id.into()),
            ("name".into(), json!({ "en": name })),
            ("summary".into(), json!({ "en": summary })),
            ("author".into(), "example-ops".into()),
        ]);
    });
    installed(
        id,
        PluginRelease {
            version: b.package.manifest.version.clone(),
            source: PluginSource::File,
            sha256: sha256(manifest.as_bytes()),
            manifest,
            files: Default::default(),
            scripts_ok: false,
            source_version: None,
        },
    )
}

fn node_exporter() -> InstalledPlugin {
    let mut p = local("node-exporter", "Node Exporter", "Host metrics exporter");
    if let Some(r) = &mut p.current {
        let mut m: Value = serde_json::from_str(&r.manifest).unwrap_or_default();
        let package = "prometheus-node-exporter";
        m["packages"] = json!({"apt": [package], "dnf": [package], "pacman": [package]});
        m["services"] = json!([{"unit": format!("{package}.service")}]);
        r.manifest = m.to_string();
        r.files = [("server.js".into(), sha256(r.manifest.as_bytes()))].into();
        r.scripts_ok = true;
    }
    p
}

fn installed(id: &str, release: PluginRelease) -> InstalledPlugin {
    InstalledPlugin {
        id: id.into(),
        current: Some(release),
        target: None,
        state: PluginState::Installed,
        step: None,
        failure: None,
        adopted: false,
        added: vec![],
        uninstall: None,
        output: None,
    }
}

fn failed(p: &mut InstalledPlugin, failure: PluginFailure, output: Option<String>) {
    p.state = match p.state {
        PluginState::Installing => PluginState::InstallFailed,
        PluginState::Updating => PluginState::UpdateFailed,
        PluginState::Uninstalling => PluginState::UninstallFailed,
        _ => return,
    };
    p.step = Some(failure.step);
    p.failure = Some(failure);
    p.output = output;
}

fn blocked(mut p: InstalledPlugin, manager: Installer) -> InstalledPlugin {
    p.target = p.current.take();
    p.state = PluginState::Installing;
    let cause = PluginCause::Package {
        failure: InstallFailure::Locked,
    };
    let step = PluginStep::Packages;
    failed(&mut p, PluginFailure { step, cause }, Some(locked(manager).into()));
    p
}

fn subject(p: &InstalledPlugin) -> Option<&PluginRelease> {
    match p.state {
        PluginState::Installing | PluginState::InstallFailed | PluginState::Updating | PluginState::UpdateFailed => p.target.as_ref(),
        _ => p.current.as_ref().or(p.target.as_ref()),
    }
}

fn manifest(release: Option<&PluginRelease>) -> Option<Manifest> {
    Manifest::from_json(release?.manifest.as_bytes()).ok()
}

fn steps(p: &InstalledPlugin) -> VecDeque<PluginStep> {
    use PluginStep::*;
    let all = match p.state {
        PluginState::Installing => vec![Prepare, Repository, Packages, Install, Services],
        PluginState::Updating => vec![Prepare, Repository, Packages, Update, Switch],
        _ => vec![StopServices, Uninstall, RemovePackages, Remove],
    };
    let source = subject(p).is_some_and(|r| r.source_version.is_some());
    let packages = p.uninstall.is_none_or(|options| options.remove_packages);
    let left = all.into_iter().skip_while(|step| Some(*step) != p.step);
    left.filter(|step| (*step != RemovePackages || packages) && (*step != Repository || source))
        .collect()
}

fn versions(m: &Manifest) -> Vec<Option<String>> {
    let mut versions: Vec<&String> = m.sources.iter().flat_map(|s| s.releases.values().flatten()).collect();
    versions.sort_by_key(|v| std::cmp::Reverse(v.split('.').map(|part| part.parse().unwrap_or(0)).collect::<Vec<u64>>()));
    versions.dedup();
    [None].into_iter().chain(versions.into_iter().cloned().map(Some)).collect()
}

fn units(m: &Manifest, manager: Option<Installer>, version: Option<&str>) -> Vec<String> {
    manager.map(|manager| m.units(manager_name(manager), version)).unwrap_or_default()
}

fn packages(m: &Manifest, manager: Option<Installer>, version: Option<&str>) -> Vec<String> {
    manager.map(|manager| m.install_packages(manager_name(manager), version)).unwrap_or_default()
}

fn feeds(m: &Manifest, query: &str) -> bool {
    m.services.iter().chain(&m.logs).any(|s| s.from.as_deref() == Some(query))
}

fn locked(manager: Installer) -> &'static str {
    match manager {
        Installer::Apt => {
            "Reading package lists...\nE: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 2231 (unattended-upgr)\nE: Unable to acquire the dpkg frontend lock (/var/lib/dpkg/lock-frontend), is another process using it?\n"
        }
        Installer::Dnf => "Error: Failed to obtain the transaction lock (logged in as: root).\n",
        Installer::Pacman => "unable to lock database\n",
    }
}

fn output(step: PluginStep, m: &Manifest, manager: Option<Installer>, version: Option<&str>, scripts: bool, names: Vec<String>) -> String {
    let lines = |names: Vec<String>, line: &dyn Fn(&str) -> String| names.iter().map(|name| line(name)).collect::<String>();
    let own = |text: String| if scripts { text } else { String::new() };
    let id = &m.id;
    match step {
        PluginStep::Packages => {
            if names.is_empty() {
                return String::new();
            }
            let all = names.join(" ");
            match manager {
                Some(Installer::Apt) => {
                    let head = "Reading package lists...\nBuilding dependency tree...\nReading state information...\n";
                    format!("{head}The following NEW packages will be installed:\n  {all}\n") + &lines(names, &|name| format!("Setting up {name} ...\n"))
                }
                Some(Installer::Dnf) => format!("Installing:\n {all}\nRunning transaction\nComplete!\n"),
                _ => "resolving dependencies...\n".to_owned() + &lines(names, &|name| format!("installing {name}...\n")),
            }
        }
        PluginStep::Install => own(format!("Checking the configuration of {id}\nConfiguration of {id} is ready\n")),
        PluginStep::Update => own(format!("Checking the configuration of {id}\n")),
        PluginStep::Uninstall => own(format!("Restoring the configuration of {id}\n")),
        PluginStep::Services => lines(units(m, manager, version), &|unit| format!("Enabled and started {unit}.\n")),
        PluginStep::StopServices => lines(units(m, manager, version), &|unit| format!("Stopped and disabled {unit}.\n")),
        PluginStep::RemovePackages => lines(names, &|name| format!("Removing {name} ...\n")),
        PluginStep::Action => "Working\n".into(),
        PluginStep::Prepare | PluginStep::Repository | PluginStep::Switch | PluginStep::Remove => String::new(),
    }
}

fn fixed(id: &str, query: &str, manager: Option<Installer>) -> Option<Value> {
    let apt = manager == Some(Installer::Apt);
    Some(match (id, query) {
        ("postgresql", "databases") => json!([
            {"name": "app", "owner": "app", "size": 1_932_735_283_u64},
            {"name": "billing", "owner": "billing", "size": 327_155_712},
            {"name": "crm 2024", "owner": "app", "size": 100_663_296},
            {"name": "postgres", "owner": "postgres", "size": 7_864_320},
        ]),
        ("postgresql", "roles") => json!([
            {"name": "app", "login": true, "superuser": false},
            {"name": "billing", "login": true, "superuser": false},
            {"name": "postgres", "login": true, "superuser": true},
            {"name": "readonly", "login": true, "superuser": false},
        ]),
        ("postgresql", "units") if apt => json!([{"unit": "postgresql@15-main.service"}]),
        ("postgresql", "logs") if apt => json!([{"source": "/var/log/postgresql/postgresql-15-main.log"}]),
        ("postgresql", "logs") => json!([{"source": "postgresql.service"}]),
        ("redis", "status") => json!([{"version": "7.2.8", "memory": 432_013_312, "clients": 18, "address": "127.0.0.1:6379, [::1]:6379 (optional)"}]),
        ("redis", "settings") => json!([
            {"bind": "127.0.0.1 -::1", "port": 6379, "max_memory": "2gb", "max_memory_policy": "allkeys-lru", "password_required": true},
        ]),
        ("redis", "logs") if apt => json!([{"source": "/var/log/redis/redis-server.log"}]),
        ("redis", "logs") => json!([{"source": "/var/log/valkey/valkey.log"}]),
        _ => return None,
    })
}

fn sample(m: &Manifest, q: &Query) -> Value {
    let count = match q.kind {
        _ if feeds(m, &q.id) => 0,
        QueryKind::Status => 1,
        QueryKind::Table => 3,
    };
    let cell = |kind, id: &str, n: usize| match kind {
        ColumnKind::Text => json!(format!("{id}_{n}")),
        ColumnKind::Number => json!(17 + n),
        ColumnKind::Bytes => json!(n << 20),
        ColumnKind::Bool => json!(n % 2 == 1),
    };
    let row = |n| Value::Object(q.columns.iter().map(|c| (c.id.clone(), cell(c.kind, &c.id, n))).collect());
    (1..=count).map(row).collect()
}

fn checked(m: &Manifest, q: &Query, rows: &Value) -> Result<PluginRows, String> {
    let rows = call::rows(q, &rows.to_string(), call::names(m, &q.id))?;
    serde_json::from_value(rows).map_err(|e| e.to_string())
}

impl Run {
    fn lifecycle(&self) -> bool {
        !matches!(self.task, PluginTask::Action { .. })
    }

    fn push(&self, chunk: PluginChunk) {
        self.chunks.send_modify(|chunks| chunks.push(chunk));
    }

    fn output(&self, ended: bool) -> String {
        let chunks = self.chunks.borrow();
        let last = chunks.iter().rposition(|chunk| matches!(chunk, PluginChunk::Step { .. }));
        let shown = last.filter(|_| ended).unwrap_or(chunks.len());
        let text = |chunk: &PluginChunk| match chunk {
            PluginChunk::Output { text } => Some(text.clone()),
            _ => None,
        };
        chunks[..shown].iter().filter_map(text).collect()
    }
}

impl Plugins {
    pub(super) fn mac() -> Self {
        Self { mac: true, ..Self::default() }
    }

    fn working(&self) -> Option<&Run> {
        self.run.as_ref().filter(|run| run.at.is_some())
    }

    fn free(&self) -> Result<(), ManageError> {
        self.working().map_or(Ok(()), |_| Err(ManageError::Busy))
    }

    fn idle(&self, id: &str) -> Result<(), ManageError> {
        if !plugin_id(id) {
            return Err(ManageError::Invalid);
        }
        self.working().filter(|run| run.id == id).map_or(Ok(()), |_| Err(ManageError::Busy))
    }

    fn hold(&self, id: &str) -> Result<(), ManageError> {
        self.idle(id)?;
        if self.asked.contains(id) { Err(ManageError::Busy) } else { Ok(()) }
    }

    fn find(&mut self, id: &str) -> Result<&mut InstalledPlugin, ManageError> {
        let p = self.list.iter_mut().find(|p| p.id == id).ok_or(ManageError::NotFound)?;
        if p.state == PluginState::Damaged { Err(refused(p.state)) } else { Ok(p) }
    }

    fn put(&mut self, p: InstalledPlugin) {
        self.list.retain(|old| old.id != p.id);
        self.list.push(p);
        self.list.sort_by(|a, b| a.id.cmp(&b.id));
    }

    fn interrupt(&mut self) {
        let working = self.working().filter(|run| run.lifecycle()).map(|run| run.id.clone());
        let running = |p: &InstalledPlugin| matches!(p.state, PluginState::Installing | PluginState::Updating | PluginState::Uninstalling);
        for p in self.list.iter_mut().filter(|p| running(p) && Some(&p.id) != working.as_ref()) {
            if let Some(step) = p.step {
                let output = p.output.take();
                let cause = PluginCause::Interrupted;
                failed(p, PluginFailure { step, cause }, output);
            }
        }
    }

    fn restart(&mut self) {
        if let Some(run) = self.run.take()
            && run.at.is_some()
            && let Some(p) = self.list.iter_mut().find(|p| p.id == run.id && run.lifecycle())
        {
            p.output = Some(run.output(true)).filter(|text| !text.is_empty());
        }
        self.interrupt();
        self.asked.clear();
        self.last = 0;
    }

    fn version(&self, id: &str) -> Option<String> {
        subject(self.list.iter().find(|p| p.id == id)?)?.source_version.clone()
    }

    fn options(&self, m: &Manifest, manager: Option<Installer>) -> Vec<PluginOption> {
        let refusal = |version: Option<&str>| {
            if let Some(reason) = self.unsupported(m, manager) {
                return Some(PluginRefusal::Unsupported { reason });
            }
            if version.is_some() && manager.is_none_or(|manager| m.repository(manager_name(manager)).is_none()) {
                return Some(PluginRefusal::Release);
            }
            self.refuse.as_ref()?(version)
        };
        let option = |source_version: Option<String>| PluginOption {
            refusal: refusal(source_version.as_deref()),
            source_version,
        };
        versions(m).into_iter().map(option).collect()
    }

    fn unsupported(&self, m: &Manifest, manager: Option<Installer>) -> Option<PluginUnsupported> {
        if newer(&m.agent, AGENT_VERSION) {
            return Some(PluginUnsupported::AgentVersion { needs: m.agent.clone() });
        }
        if !manager.is_some_and(|manager| m.managers().contains(&manager_name(manager))) {
            return Some(PluginUnsupported::PackageManager);
        }
        self.no_docker.then_some(PluginUnsupported::Docker)
    }
}

impl Fixture {
    fn plugin(&mut self, request: ManageRequest, upload: Option<Arc<[u8]>>) -> Result<Vec<u8>, ManageError> {
        use ManageRequest as R;
        if changes(&request)
            && let Some(error) = self.plugins.refusal.take()
        {
            return Err(error);
        }
        let started = |run| data(PluginStarted { run });
        match request {
            R::PluginList => data(&self.plugins.list),
            R::PluginCheck { manifest, .. } => {
                let m = Manifest::from_json(manifest.as_bytes()).map_err(|message| fault(PluginFault::Package { message }))?;
                data(PluginOptions {
                    options: self.plugins.options(&m, self.security.installer),
                })
            }
            R::PluginInstall {
                sha256: expected,
                source,
                scripts_ok,
                expected_sha256,
                source_version,
                ..
            } => {
                self.plugins.free()?;
                let bytes = upload.ok_or(ManageError::Invalid)?;
                let invalid = |message| fault(PluginFault::Package { message });
                if sha256(&bytes) != expected {
                    return Err(invalid("the uploaded file does not match its SHA-256".into()));
                }
                let b = Bundle::read(bytes.to_vec(), source).map_err(invalid)?;
                let previous = self.plugins.list.iter().find(|p| p.id == b.package.manifest.id);
                let release = previous.and_then(|p| p.current.as_ref().or(p.target.as_ref()));
                if release.map(|r| &r.sha256) != expected_sha256.as_ref() {
                    return Err(fault(PluginFault::State {
                        state: previous.map(|p| p.state),
                    }));
                }
                let source_version = release.map_or(source_version, |r| r.source_version.clone());
                self.install_plugin(&b, scripts_ok, source_version).and_then(started)
            }
            R::PluginRetry { id } => self.retry_plugin(&id).and_then(started),
            R::PluginUninstall {
                id,
                stop_services,
                remove_packages,
                remove_data,
                force,
            } => {
                let options = UninstallOptions {
                    stop_services,
                    remove_packages,
                    remove_data,
                };
                self.uninstall_plugin(&id, options, force).and_then(started)
            }
            R::PluginQuery { id, query } => {
                let m = self.runnable(&id)?;
                let unknown = || script(ScriptErrorKind::Args, format!("plugin.toml declares no query {query:?}"));
                let q = m.query(&query).ok_or_else(unknown)?;
                if !feeds(&m, &query) {
                    self.awake(&m)?;
                }
                data(self.rows(&m, q)?)
            }
            R::PluginAction { id, action, args } => data(self.act(&id, &action, &args.0)?),
            R::PluginCancel { run } => self.cancel_plugin(run).and_then(data),
            _ => Err(ManageError::Invalid),
        }
    }

    fn install_plugin(&mut self, b: &Bundle, scripts_ok: bool, source_version: Option<String>) -> Result<u64, ManageError> {
        self.plugins.free()?;
        let m = &b.package.manifest;
        self.plugins.hold(&m.id)?;
        if std::mem::take(&mut self.plugins.overtaken) {
            self.fail_uninstall(b);
        }
        let previous = match self.plugins.find(&m.id) {
            Err(ManageError::NotFound) => None,
            found => Some(found?.clone()),
        };
        if let Some(p) = previous.as_ref().filter(|p| p.state == PluginState::UninstallFailed) {
            return Err(refused(p.state));
        }
        if let Some(reason) = self.plugins.unsupported(m, self.security.installer) {
            return Err(fault(PluginFault::Unsupported { reason }));
        }
        if let Some(r) = previous.as_ref().and_then(|p| p.current.as_ref().or(p.target.as_ref())) {
            if newer(&r.version, &m.version) {
                return Err(fault(PluginFault::Older { installed: r.version.clone() }));
            }
            if r.source == PluginSource::Official && b.origin == PluginSource::File {
                return Err(fault(PluginFault::Official));
            }
        }
        if b.scripts() && !scripts_ok {
            return Err(fault(PluginFault::ScriptsNotConfirmed));
        }
        let current = previous.as_ref().and_then(|p| p.current.clone());
        let update = current.as_ref().is_some_and(|r| r.version != m.version);
        let p = InstalledPlugin {
            id: m.id.clone(),
            current,
            target: Some(PluginRelease {
                source_version,
                ..release(b, b.origin, scripts_ok)
            }),
            state: if update { PluginState::Updating } else { PluginState::Installing },
            step: Some(PluginStep::Prepare),
            failure: None,
            adopted: previous.as_ref().is_some_and(|p| p.adopted),
            added: previous.map(|p| p.added).unwrap_or_default(),
            uninstall: None,
            output: None,
        };
        Ok(self.start_task(p, false))
    }

    fn retry_plugin(&mut self, id: &str) -> Result<u64, ManageError> {
        self.plugins.free()?;
        self.plugins.hold(id)?;
        let mut p = self.plugins.find(id)?.clone();
        p.state = match p.state {
            PluginState::InstallFailed => PluginState::Installing,
            PluginState::UpdateFailed => PluginState::Updating,
            PluginState::UninstallFailed => PluginState::Uninstalling,
            other => return Err(refused(other)),
        };
        p.failure = None;
        Ok(self.start_task(p, true))
    }

    fn uninstall_plugin(&mut self, id: &str, options: UninstallOptions, force: bool) -> Result<u64, ManageError> {
        if force && (options.stop_services || options.remove_packages) {
            return Err(ManageError::Invalid);
        }
        self.plugins.free()?;
        self.plugins.hold(id)?;
        let mut p = match self.plugins.find(id) {
            Err(e) if force && e == refused(PluginState::Damaged) => {
                let left = [PluginStep::Remove].into();
                return Ok(self.start_run(id, String::new(), PluginTask::Uninstall, false, left));
            }
            found => found?.clone(),
        };
        if force && p.state == PluginState::Installed {
            return Err(refused(p.state));
        }
        p.state = PluginState::Uninstalling;
        p.uninstall = Some(options);
        p.failure = None;
        p.step = Some(match (force, options.stop_services) {
            (true, _) => PluginStep::Remove,
            (false, true) => PluginStep::StopServices,
            (false, false) => PluginStep::Uninstall,
        });
        Ok(self.start_task(p, false))
    }

    fn cancel_plugin(&mut self, run: u64) -> Result<(), ManageError> {
        let current = self.plugins.run.as_mut().filter(|current| current.number == run);
        let (run, step) = current.and_then(|run| run.at.map(|step| (run, step))).ok_or(ManageError::NotFound)?;
        let closed = matches!(
            step,
            PluginStep::Repository | PluginStep::Packages | PluginStep::RemovePackages | PluginStep::Switch | PluginStep::Remove
        );
        if closed || run.cancelled {
            return Err(ManageError::Busy);
        }
        run.cancelled = true;
        run.next = Some(Instant::now() + STEP);
        run.chunks.send_modify(|_| {});
        Ok(())
    }

    fn start_task(&mut self, mut p: InstalledPlugin, retry: bool) -> u64 {
        p.output = None;
        let task = match p.state {
            PluginState::Installing => PluginTask::Install,
            PluginState::Updating => PluginTask::Update,
            _ => PluginTask::Uninstall,
        };
        let version = subject(&p).map(|r| r.version.clone()).unwrap_or_default();
        let (id, left) = (p.id.clone(), steps(&p));
        self.plugins.put(p);
        self.start_run(&id, version, task, retry, left)
    }

    fn start_run(&mut self, id: &str, version: String, task: PluginTask, retry: bool, left: VecDeque<PluginStep>) -> u64 {
        let p = &mut self.plugins;
        p.last = p.last.max(NOW as u64) + 1;
        let started = PluginChunk::Started {
            run: p.last,
            id: id.into(),
            version,
            task: task.clone(),
            retry,
        };
        p.run = Some(Run {
            number: p.last,
            id: id.into(),
            task,
            at: None,
            left,
            next: None,
            cancelled: false,
            script: std::mem::take(&mut p.script),
            chunks: watch::Sender::new(vec![started]),
        });
        let number = p.last;
        self.begin_step(Instant::now());
        number
    }

    fn begin_step(&mut self, when: Instant) {
        let manager = self.security.installer;
        let next = self.plugins.run.as_mut().and_then(|run| Some((run.left.pop_front()?, run.id.clone())));
        let Some((step, id)) = next else { return };
        let names = self.step_packages(&id, step);
        let p = &mut self.plugins;
        let Some(run) = &mut p.run else { return };
        run.at = Some(step);
        run.next = (p.held_step != Some(step)).then(|| when + STEP);
        let entry = p.list.iter_mut().find(|p| p.id == run.id && p.state != PluginState::Damaged);
        let release = entry.as_deref().and_then(subject);
        let scripts = release.is_some_and(|r| r.files.contains_key("server.js"));
        let own = run.script.output.iter().find(|(at, _)| *at == step).map(|(_, text)| text.clone());
        let version = release.and_then(|r| r.source_version.as_deref());
        let text = own
            .or_else(|| manifest(release).map(|m| output(step, &m, manager, version, scripts, names)))
            .unwrap_or_default();
        if let Some(p) = entry.filter(|_| run.lifecycle()) {
            p.step = Some(step);
        }
        run.push(PluginChunk::Step { step });
        if !text.is_empty() {
            run.push(PluginChunk::Output { text });
        }
    }

    fn has_package(&self, name: &str) -> bool {
        let unit = format!("{name}.service");
        self.plugins.packages.contains(name) || self.services.iter().any(|s| s.scope == Scope::System && s.unit == unit)
    }

    fn step_packages(&mut self, id: &str, step: PluginStep) -> Vec<String> {
        let Some(i) = self.plugins.list.iter().position(|p| p.id == id) else {
            return vec![];
        };
        let p = &self.plugins.list[i];
        match step {
            PluginStep::Packages => {
                let version = self.plugins.version(id);
                let all = manifest(subject(p))
                    .map(|m| packages(&m, self.security.installer, version.as_deref()))
                    .unwrap_or_default();
                let missing: Vec<_> = all.iter().filter(|name| !self.has_package(name)).cloned().collect();
                if self.plugins.judged.insert(id.into()) {
                    self.plugins.list[i].adopted = !all.is_empty() && missing.is_empty();
                }
                missing
            }
            PluginStep::RemovePackages => p.added.clone(),
            _ => vec![],
        }
    }

    fn end_step(&mut self, when: Instant) {
        let Some(run) = &mut self.plugins.run else { return };
        let Some(step) = run.at else { return };
        let scripted = run.script.failure.take_if(|f| f.step == step).map(|f| f.cause);
        let cancelled = run.cancelled.then(|| PluginCause::Script {
            kind: ScriptErrorKind::Cancelled,
            message: "cancelled".into(),
        });
        if let Some(cause) = cancelled.or(scripted) {
            return self.end_run(Some(PluginFailure { step, cause }));
        }
        let id = run.id.clone();
        self.finish_step(&id, step);
        if self.plugins.run.as_ref().is_some_and(|run| run.left.is_empty()) {
            self.end_run(None);
        } else {
            self.begin_step(when);
        }
    }

    fn end_run(&mut self, failure: Option<PluginFailure>) {
        let p = &mut self.plugins;
        let Some(run) = &mut p.run else { return };
        (run.at, run.next) = (None, None);
        let mut entry = p.list.iter_mut().find(|p| p.id == run.id);
        if let (Some(p), Some(failure), true) = (&mut entry, &failure, run.lifecycle()) {
            failed(p, failure.clone(), Some(run.output(false)));
        }
        run.push(PluginChunk::Done {
            run: run.number,
            id: run.id.clone(),
            task: run.task.clone(),
            state: entry.map(|p| p.state),
            failure,
        });
    }

    fn finish_step(&mut self, id: &str, step: PluginStep) {
        let manager = self.security.installer;
        let names = self.step_packages(id, step);
        let version = self.plugins.version(id);
        let version = version.as_deref();
        let Some(p) = self.plugins.list.iter_mut().find(|p| p.id == id) else { return };
        let m = manifest(subject(p));
        match (step, m) {
            (PluginStep::Packages, _) => {
                let new: Vec<_> = names.iter().filter(|name| !p.added.contains(name)).cloned().collect();
                p.added.extend(new);
                self.plugins.packages.extend(names);
            }
            (PluginStep::Services | PluginStep::Switch, m) => {
                p.current = p.target.take();
                (p.state, p.step) = (PluginState::Installed, None);
                if let Some(m) = m.filter(|_| step == PluginStep::Services) {
                    self.serve(&m);
                }
            }
            (PluginStep::StopServices, Some(m)) => {
                let units = units(&m, manager, version);
                for s in self.services.iter_mut().filter(|s| s.scope == Scope::System && units.contains(&s.unit)) {
                    (s.active, s.sub, s.unit_file_state) = ("inactive".into(), "dead".into(), "disabled".into());
                }
            }
            (PluginStep::RemovePackages, Some(m)) => {
                self.plugins.packages.retain(|name| !names.contains(name));
                let all = packages(&m, manager, version).iter().all(|name| names.contains(name));
                let mut gone = self.plugin_units(&m);
                gone.retain(|unit| all || names.iter().any(|name| *unit == format!("{name}.service")));
                self.services.retain(|s| s.scope != Scope::System || !gone.contains(&s.unit));
            }
            (PluginStep::Remove, _) => {
                self.plugins.list.retain(|p| p.id != id);
                self.plugins.judged.remove(id);
            }
            _ => {}
        }
    }

    fn own_units(&self, m: &Manifest) -> Vec<String> {
        units(m, self.security.installer, self.plugins.version(&m.id).as_deref())
    }

    fn plugin_units(&mut self, m: &Manifest) -> Vec<String> {
        let mut all = self.own_units(m);
        for q in m.services.iter().filter_map(|s| m.query(s.from.as_deref()?)) {
            let rows = self.rows(m, q).map(|answer| answer.rows).unwrap_or_default();
            let id = &q.columns[0].id;
            all.extend(rows.iter().filter_map(|row| Some(row.get(id)?.as_str()?.to_owned())));
        }
        all
    }

    fn serve(&mut self, m: &Manifest) {
        let (all, own) = (self.plugin_units(m), self.own_units(m).len());
        for (i, unit) in all.iter().enumerate() {
            let sub = if i < own && all.len() > own { "exited" } else { "running" };
            self.services.retain(|s| s.scope != Scope::System || s.unit != *unit);
            self.services.push(Service {
                scope: Scope::System,
                unit: unit.clone(),
                active: "active".into(),
                sub: sub.into(),
                unit_file_state: "enabled".into(),
                description: m.summary.get("en").cloned().unwrap_or_default(),
            });
        }
        self.plugins.units.extend(all);
    }

    fn runnable(&mut self, id: &str) -> Result<Manifest, ManageError> {
        self.plugins.idle(id)?;
        let p = self.plugins.find(id)?;
        let ready = matches!(p.state, PluginState::Installed | PluginState::UpdateFailed);
        manifest(p.current.as_ref()).filter(|_| ready).ok_or_else(|| refused(p.state))
    }

    fn awake(&self, m: &Manifest) -> Result<(), ManageError> {
        let units = self.own_units(m);
        let stopped = self
            .services
            .iter()
            .find(|s| s.scope == Scope::System && s.active != "active" && units.contains(&s.unit));
        stopped.map_or(Ok(()), |s| {
            let name = m.name.get("en").unwrap_or(&m.id);
            let message = format!("{name} is not running ({} is {}). Start it with the service's Start button.", s.unit, s.active);
            Err(script(ScriptErrorKind::Fail, message))
        })
    }

    fn rows(&mut self, m: &Manifest, q: &Query) -> Result<PluginRows, ManageError> {
        let key = (m.id.clone(), q.id.clone());
        if let Some(answer) = self.plugins.rows.get(&key) {
            return answer.clone();
        }
        let known = fixed(&m.id, &q.id, self.security.installer).and_then(|rows| checked(m, q, &rows).ok());
        known.map_or_else(|| checked(m, q, &sample(m, q)).map_err(|e| script(ScriptErrorKind::Script, e)), Ok)
    }

    fn act(&mut self, id: &str, name: &str, args: &Map<String, Value>) -> Result<PluginActionReply, ManageError> {
        let m = self.runnable(id)?;
        let undeclared = || script(ScriptErrorKind::Args, "the plugin declares no such action".into());
        let action = m.action(name).ok_or_else(undeclared)?;
        let args = Value::Object(args.clone());
        let checked = call::check_call(&m, &Function::Action(name.into()), Some(&args)).map_err(|e| (ScriptErrorKind::Args, e));
        if action.long {
            self.plugins.free()?;
            if let Err((kind, message)) = checked {
                self.plugins.script.failure = Some(PluginFailure {
                    step: PluginStep::Action,
                    cause: PluginCause::Script { kind, message },
                });
            }
            let task = PluginTask::Action { action: name.into() };
            let run = self.start_run(id, m.version.clone(), task, false, [PluginStep::Action].into());
            return Ok(PluginActionReply::Started { run });
        }
        checked.map_err(|(kind, message)| script(kind, message))?;
        self.awake(&m)?;
        self.change_rows(&m, action, &args)?;
        Ok(PluginActionReply::Done)
    }

    fn change_rows(&mut self, m: &Manifest, action: &Action, args: &Value) -> Result<(), ManageError> {
        let Some(q) = action.on.as_deref().and_then(|on| m.query(on)) else {
            return Ok(());
        };
        let Ok(PluginRows { mut rows, .. }) = self.rows(m, q) else { return Ok(()) };
        let shown = action
            .fields
            .iter()
            .filter(|f| f.kind != FieldKind::Secret && q.columns.iter().any(|c| c.id == f.id));
        let values: Map<String, Value> = shown.map(|f| (f.id.clone(), args[&f.id].clone())).collect();
        let id = &q.columns[0].id;
        match (q.kind, action.row) {
            (QueryKind::Status, _) => rows.iter_mut().take(1).for_each(|row| row.extend(values.clone())),
            (QueryKind::Table, true) if action.danger && action.fields.is_empty() => rows.retain(|row| row.get(id) != args.get("row")),
            (QueryKind::Table, false) if values.contains_key(id) => {
                if rows.iter().any(|row| row.get(id) == values.get(id)) {
                    let message = format!("{} {} already exists", q.id.trim_end_matches('s'), values[id]);
                    return Err(script(ScriptErrorKind::Fail, message));
                }
                rows.push(values);
            }
            (QueryKind::Table, _) => {}
        }
        let answer = checked(m, q, &json!(rows)).map_err(|e| script(ScriptErrorKind::Script, e));
        self.plugins.rows.insert((m.id.clone(), q.id.clone()), answer);
        Ok(())
    }

    pub(super) fn advance_plugins(&mut self) {
        let now = Instant::now();
        while let Some(when) = self.plugins.run.as_ref().and_then(|run| run.next).filter(|when| *when <= now) {
            self.end_step(when);
        }
        self.plugins.interrupt();
    }

    pub(super) fn plugin_running(&mut self) -> bool {
        self.advance_plugins();
        self.plugins.working().is_some()
    }

    pub(super) fn agent_replaced(&mut self, removed: bool) {
        self.advance_plugins();
        let p = &mut self.plugins;
        p.restart();
        if removed {
            p.list.clear();
            p.judged.clear();
        }
    }

    fn put_official(&mut self, b: &Bundle, current: PluginRelease) {
        let m = &b.package.manifest;
        let added = packages(m, self.security.installer, current.source_version.as_deref());
        let mut p = installed(&m.id, current);
        p.added = added;
        self.plugins.packages.extend(p.added.iter().cloned());
        self.plugins.put(p);
        self.serve(m);
    }

    fn fail_uninstall(&mut self, b: &Bundle) {
        let m = &b.package.manifest;
        if self.plugins.find(&m.id) == Err(ManageError::NotFound) {
            self.put_official(b, release(b, PluginSource::Official, true));
        }
        let unit = self.own_units(m).into_iter().next().unwrap_or_default();
        let message =
            format!("Job for {unit} failed because a timeout was exceeded.\nSee \"systemctl status {unit}\" and \"journalctl -xeu {unit}\" for details.");
        if let Ok(p) = self.plugins.find(&m.id) {
            p.state = PluginState::Uninstalling;
            p.uninstall = Some(UninstallOptions {
                stop_services: true,
                remove_packages: true,
                remove_data: true,
            });
            let cause = PluginCause::Service {
                unit,
                message: message.clone(),
            };
            let step = PluginStep::StopServices;
            failed(p, PluginFailure { step, cause }, Some(message));
        }
    }

    fn plugin_scene(&mut self, scene: Option<PluginScene>) -> bool {
        use PluginScene as S;
        let Some(manager) = self.security.installer else { return false };
        let id = if manager == Installer::Apt { "postgresql" } else { "redis" };
        let Some(b) = official().iter().find(|b| b.package.manifest.id == id) else {
            return false;
        };
        if scene.is_some() {
            self.plugin_firewall();
        }
        let old = std::mem::take(&mut self.plugins);
        self.services.retain(|s| s.scope != Scope::System || !old.units.contains(&s.unit));
        self.plugins.last = old.last;
        let current = || release(b, PluginSource::Official, true);
        let had = || if manager == Installer::Dnf { older(b) } else { current() };
        match scene {
            None | Some(S::Refused | S::RunningScript) => {
                match manager {
                    Installer::Pacman => self.plugins.put(blocked(installed(id, current()), manager)),
                    _ => self.put_official(b, had()),
                }
                self.plugins.overtaken = scene == Some(S::Refused);
                if scene == Some(S::RunningScript) {
                    let mut p = node_exporter();
                    p.target = p.current.take();
                    (p.state, p.step) = (PluginState::Installing, Some(PluginStep::Prepare));
                    self.plugins.held_step = Some(PluginStep::Install);
                    self.start_task(p, false);
                    while self.plugins.run.as_ref().is_some_and(|run| run.next.is_some()) {
                        self.end_step(Instant::now());
                    }
                }
            }
            Some(S::None) => {}
            Some(S::NoDocker) => self.plugins.no_docker = true,
            Some(S::Stopped) => {
                self.put_official(b, had());
                for s in self
                    .services
                    .iter_mut()
                    .filter(|s| s.scope == Scope::System && self.plugins.units.contains(&s.unit))
                {
                    (s.active, s.sub) = ("inactive".into(), "dead".into());
                }
            }
            Some(S::Many) => {
                for b in official() {
                    self.put_official(b, release(b, PluginSource::Official, true));
                }
                for (id, name, summary) in [
                    ("caddy", "Caddy", "Web server"),
                    ("grafana", "Grafana", "Dashboards"),
                    ("memcached", "Memcached", "In-memory object cache"),
                    ("minio", "MinIO", "Object storage"),
                    ("node-exporter", "Node Exporter", "Host metrics exporter"),
                    ("prometheus", "Prometheus", "Metrics database"),
                    ("rabbitmq", "RabbitMQ", "Message broker"),
                    ("syncthing", "Syncthing", "File synchronization"),
                    ("zabbix-agent", "Zabbix Agent", "Monitoring agent"),
                ] {
                    self.plugins.put(local(id, name, summary));
                }
                if let Some(last) = self.plugins.list.pop() {
                    self.plugins.put(blocked(last, manager));
                }
            }
            Some(S::Running | S::Done) => {
                self.plugins.held_step = (scene == Some(S::Running)).then_some(PluginStep::Packages);
                if self.install_plugin(b, true, None).is_err() {
                    return false;
                }
                while self.plugins.run.as_ref().is_some_and(|run| run.next.is_some()) {
                    self.end_step(Instant::now());
                }
            }
            Some(S::InstallFailed) => self.plugins.put(blocked(installed(id, current()), manager)),
            Some(S::UpdateFailed) => {
                self.put_official(b, older(b));
                if let Ok(p) = self.plugins.find(id) {
                    p.target = Some(current());
                    p.state = PluginState::Updating;
                    let text = output(PluginStep::Update, &b.package.manifest, Some(manager), None, true, vec![]);
                    let failure = PluginFailure {
                        step: PluginStep::Update,
                        cause: PluginCause::Interrupted,
                    };
                    failed(p, failure, Some(text));
                }
            }
            Some(S::UninstallFailed) => self.fail_uninstall(b),
            Some(S::Damaged) => {
                self.put_official(b, current());
                if let Ok(p) = self.plugins.find(id) {
                    p.output = p.current.take().map(|r| format!("{}: plugin.json is damaged", r.version));
                    p.added.clear();
                    p.state = PluginState::Damaged;
                }
            }
        }
        let p = &mut self.plugins;
        p.judged.extend(p.list.iter().map(|p| p.id.clone()));
        true
    }
}

mod page;
pub use page::MockPluginsScene;
#[cfg(feature = "mock")]
pub(crate) use page::next_redis;

impl State {
    pub(super) fn seed_plugins(&mut self) {
        for i in [0, 4, 6] {
            self.management.entry(SHOWCASE_HOSTS[i]).or_default().plugin_scene(None);
        }
    }

    fn plugins(&mut self, host: Uuid) -> &mut Fixture {
        let fixture = self.management.entry(host).or_default();
        fixture.advance_plugins();
        fixture
    }
}

struct Held<'a> {
    mock: &'a MockBackend,
    host: Uuid,
    id: String,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.mock.lock().plugins(self.host).plugins.asked.remove(&self.id);
    }
}

impl MockBackend {
    pub(super) fn plugin_call(&self, host: Uuid, request: ManageRequest, chunks: Option<mpsc::Sender<Vec<u8>>>) -> BoxFuture<'_, Result<Vec<u8>, ManageFault>> {
        use ManageRequest as R;
        let name = request.encode().map(|request| request.name()).unwrap_or_default();
        let mut words = vec![method::MANAGE.to_owned(), host.to_string(), name.into()];
        let mut asked = None;
        match &request {
            R::PluginRetry { id } => words.push(id.clone()),
            R::PluginUninstall {
                id,
                stop_services,
                remove_packages,
                remove_data,
                force,
            } => {
                words.push(id.clone());
                let options = [
                    ("stop_services", stop_services),
                    ("remove_packages", remove_packages),
                    ("remove_data", remove_data),
                    ("force", force),
                ];
                words.extend(options.into_iter().filter(|(_, on)| **on).map(|(name, _)| name.to_owned()));
            }
            R::PluginQuery { id, query } => {
                words.extend([id.clone(), query.clone()]);
                asked = Some(id.clone());
            }
            R::PluginAction { id, action, args } => {
                words.extend([id.clone(), action.clone()]);
                words.extend(args.0.keys().cloned());
                asked = Some(id.clone());
                let mut state = self.lock();
                for (key, value) in &args.0 {
                    state.check_secret(&format!("plugin_action.{key}"), value.as_str());
                }
            }
            _ => {}
        }
        let detail = Some(words.join(" "));
        if matches!(request, R::PluginView) {
            let call = self.run_with(method::MANAGE, detail, move |state| {
                state.unlocked()?;
                let p = &state.plugins(host).plugins;
                Ok(if p.fail_views {
                    Err(ManageFault::Unavailable)
                } else if p.unknown {
                    Err(ManageFault::Invalid)
                } else if p.mac {
                    answer(Err(ManageError::UNAVAILABLE)).map(Err)
                } else {
                    Ok(Ok(p.run.as_ref().map(|run| run.chunks.subscribe())))
                })
            });
            return Box::pin(async move {
                let chunks = chunks.ok_or(ManageFault::Invalid)?;
                match call.await.map_err(|_| ManageFault::Unavailable)?? {
                    Ok(Some(run)) => self.follow_plugin(host, run, chunks).await?,
                    Ok(None) => drop(chunks.send(answer(data(PluginChunk::Idle))?).await),
                    Err(body) => drop(chunks.send(body).await),
                }
                Ok(vec![])
            });
        }
        let held = asked.map(|id| {
            self.lock()
                .plugins(host)
                .plugins
                .asked
                .insert(id.clone())
                .then(|| Held { mock: self, host, id })
        });
        let free = !matches!(held, Some(None));
        let call = self.run_with(method::MANAGE, detail, move |state| {
            state.unlocked()?;
            let upload = match &request {
                R::PluginInstall { path, .. } => state.uploads.iter().find(|(on, upload, _)| *on == host && upload.path == *path),
                _ => None,
            };
            let upload = upload.map(|(.., bytes)| bytes.clone());
            let fixture = state.plugins(host);
            if matches!(request, R::PluginList) && fixture.plugins.fail_lists {
                return Ok(Err(ManageFault::Unavailable));
            }
            if fixture.plugins.unknown || chunks.is_some() {
                return Ok(Err(ManageFault::Invalid));
            }
            #[cfg(test)]
            if matches!(request, R::PluginAction { .. }) && std::mem::take(&mut fixture.plugins.busy_action) {
                return Ok(Err(ManageFault::Busy));
            }
            let lost = changes(&request) && std::mem::take(&mut fixture.plugins.lose_reply);
            let reply = if fixture.plugins.mac {
                Err(ManageError::UNAVAILABLE)
            } else if free {
                fixture.plugin(request, upload)
            } else {
                Err(ManageError::Busy)
            };
            Ok(if lost { Err(ManageFault::Unavailable) } else { answer(reply) })
        });
        Box::pin(async move {
            let _held = held;
            call.await.map_err(|_| ManageFault::Unavailable)?
        })
    }

    async fn follow_plugin(&self, host: Uuid, mut run: watch::Receiver<Vec<PluginChunk>>, chunks: mpsc::Sender<Vec<u8>>) -> Result<(), ManageFault> {
        let mut sent = 0;
        loop {
            let (next, new) = {
                let mut state = self.lock();
                let next = state.plugins(host).plugins.run.as_ref().and_then(|run| run.next);
                (next, run.borrow_and_update()[sent..].to_vec())
            };
            sent += new.len();
            for chunk in new {
                let done = matches!(chunk, PluginChunk::Done { .. });
                if chunks.send(answer(data(chunk))?).await.is_err() || done {
                    return Ok(());
                }
            }
            tokio::select! {
                changed = run.changed() => changed.map_err(|_| ManageFault::Unavailable)?,
                () = tokio::time::sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => {}
                () = chunks.closed() => return Ok(()),
            }
        }
    }

    /// The plugins on the host as its agent would list them now.
    pub fn plugins(&self, host: Uuid) -> Vec<InstalledPlugin> {
        self.lock().plugins(host).plugins.list.clone()
    }

    /// What another client changed.
    pub fn edit_plugins(&self, host: Uuid, edit: impl FnOnce(&mut Vec<InstalledPlugin>)) {
        let mut state = self.lock();
        let list = &mut state.plugins(host).plugins.list;
        edit(list);
        list.sort_by(|a, b| a.id.cmp(&b.id));
    }

    /// How the next run on the host goes; without it every step succeeds.
    pub fn script_plugin_run(&self, host: Uuid, run: MockRun) {
        self.lock().plugins(host).plugins.script = run;
    }

    #[cfg(test)]
    pub fn fail_plugin_views(&self, host: Uuid, fail: bool) {
        self.lock().plugins(host).plugins.fail_views = fail;
    }

    #[cfg(test)]
    pub fn busy_plugin_action(&self, host: Uuid) {
        self.lock().plugins(host).plugins.busy_action = true;
    }

    #[cfg(test)]
    pub fn fail_plugin_lists(&self, host: Uuid, fail: bool) {
        self.lock().plugins(host).plugins.fail_lists = fail;
    }

    /// Keeps the run that is under way, or the next ones, in `step` until `release_plugin_run`.
    pub fn hold_plugin_run(&self, host: Uuid, step: PluginStep) {
        let mut state = self.lock();
        let p = &mut state.plugins(host).plugins;
        p.held_step = Some(step);
        if let Some(run) = p.run.as_mut().filter(|run| run.at == Some(step)) {
            run.next = None;
        }
    }

    /// Whether a run was held.
    pub fn release_plugin_run(&self, host: Uuid) -> bool {
        let mut state = self.lock();
        let p = &mut state.plugins(host).plugins;
        p.held_step = None;
        let Some(run) = p.run.as_mut().filter(|run| run.at.is_some() && run.next.is_none()) else {
            return false;
        };
        run.next = Some(Instant::now());
        run.chunks.send_modify(|_| {});
        true
    }

    /// Starts a run as another client would: of the embedded package, or an uninstall that stops the services.
    pub fn start_foreign_run(&self, host: Uuid, id: &str, task: PluginTask) -> u64 {
        let mut state = self.lock();
        let fixture = state.plugins(host);
        let started = match task {
            PluginTask::Install | PluginTask::Update => {
                let b = official().iter().find(|b| b.package.manifest.id == id).expect("an embedded plugin");
                fixture.install_plugin(b, true, None)
            }
            PluginTask::Uninstall => {
                let options = UninstallOptions {
                    stop_services: true,
                    remove_packages: false,
                    remove_data: false,
                };
                fixture.uninstall_plugin(id, options, false)
            }
            PluginTask::Action { action } => fixture.act(id, &action, &Map::new()).map(|reply| match reply {
                PluginActionReply::Started { run } => run,
                PluginActionReply::Done => panic!("{action} is not a long action"),
            }),
        };
        started.unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }

    /// What the query answers from now on.
    pub fn plugin_rows(&self, host: Uuid, id: &str, query: &str, reply: Result<PluginRows, ManageError>) {
        self.lock().plugins(host).plugins.rows.insert((id.into(), query.into()), reply);
    }

    /// Which versions of the official source, or packages of the system (`None`), the host cannot take, and why.
    pub fn set_plugin_options(&self, host: Uuid, refuse: impl Fn(Option<&str>) -> Option<PluginRefusal> + Send + 'static) {
        self.lock().plugins(host).plugins.refuse = Some(Box::new(refuse));
    }

    /// Answers the next install, retry, uninstall or action with `error` and does nothing.
    pub fn refuse_plugin_request(&self, host: Uuid, error: ManageError) {
        self.lock().plugins(host).plugins.refusal = Some(error);
    }

    /// Carries out the next install, retry, uninstall or action, but its reply is lost.
    pub fn lose_plugin_reply(&self, host: Uuid) {
        self.lock().plugins(host).plugins.lose_reply = true;
    }

    /// Ends every stream of the current run before its `Done`; the run goes on.
    pub fn drop_plugin_views(&self, host: Uuid) {
        if let Some(run) = &mut self.lock().plugins(host).plugins.run {
            let chunks = run.chunks.borrow().clone();
            run.chunks = watch::Sender::new(chunks);
        }
    }

    /// A new agent process: the run is gone and what it worked on was interrupted.
    pub fn restart_agent(&self, host: Uuid) {
        self.lock().plugins(host).agent_replaced(false);
    }

    /// An agent of the right version that does not know the plugin requests.
    pub fn forget_plugin_requests(&self, host: Uuid) {
        self.lock().plugins(host).plugins.unknown = true;
    }

    #[cfg(feature = "mock")]
    pub(super) fn plugin_run(&self, host: Uuid) -> Option<(u64, InstalledPlugin)> {
        let mut state = self.lock();
        let p = &state.plugins(host).plugins;
        let run = p.run.as_ref()?;
        Some((run.number, p.list.iter().find(|p| p.id == run.id)?.clone()))
    }

    /// Replaces the plugins of the host; false when it has no package manager.
    pub fn set_plugin_scene(&self, host: Uuid, scene: PluginScene) -> bool {
        self.lock().plugins(host).plugin_scene(Some(scene))
    }
}

#[cfg(test)]
mod tests;
