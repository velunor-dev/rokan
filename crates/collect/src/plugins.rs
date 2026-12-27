//! Plugin management wire types describe what `manage.plugin_*` requests carry and return. A plugin is
//! installed or updated from an uploaded package, and the agent decides which; its state machine, steps and failures
//! are reported as they are stored. Only `Damaged` is never stored: the agent cannot read or check that plugin's state
//! or one of its releases, and says so in the list, in a refusal and in `Done`. `PluginArgs` are an action's form
//! values, which may hold passwords: `Debug` shows their keys only.
//! A plugin can take its software from an official source instead of the system's packages: `source_version` is the
//! version chosen from it, `None` the system's own. `manage.plugin_check` answers for every choice a manifest has (`keys`
//! has the text of the key files its sources name, by their path in the package, to tell who signed what is here), and
//! an install that names another one than the host allows is `Refused` with the same words. An install leaves
//! `source_version` out when it is `None`, for agents that do not know it. A plugin that is on the host keeps its choice:
//! an update or a reinstallation sends none.
//! Only tasks of a release with a `source_version` have the step `Repository`, which adds that source.
//! `run` names one run of the long task: the replies that start one carry it, as do `Started` and `Done`, and a cancel
//! names the run it is meant for (`NotFound` when that is not the one running).
//! shortcut: `PluginArgs` values are not zeroized in memory; move them into a zeroizing type if anything keeps action
//! arguments beyond the request that carries them.
//! shortcut: the plugin list must fit in one reply after dropping task output, fetch details per id
//! when the encoded list, including current and target manifests, approaches `REPLY_LIMIT`.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::sites::InstallFailure;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PluginArgs(pub Map<String, Value>);

impl fmt::Debug for PluginArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginSource {
    Official,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginState {
    Installing,
    Installed,
    InstallFailed,
    Updating,
    UpdateFailed,
    Uninstalling,
    UninstallFailed,
    Damaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginStep {
    Prepare,
    Repository,
    Packages,
    Install,
    Services,
    Update,
    Switch,
    StopServices,
    Uninstall,
    RemovePackages,
    Remove,
    Action,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginTask {
    Install,
    Update,
    Uninstall,
    Action { action: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScriptErrorKind {
    Args,
    Fail,
    Script,
    Timeout,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginFailure {
    pub step: PluginStep,
    pub cause: PluginCause,
}

/// Why a step failed. `Script`: a script step, an action, or any step that a cancel or an agent stop kept from beginning
/// or ending (`cancelled`). `Package`: a package step or `Repository`, never with `untrusted_key`, which only the nginx
/// repository has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "snake_case")]
pub enum PluginCause {
    Script { kind: ScriptErrorKind, message: String },
    Package { failure: InstallFailure },
    Service { unit: String, message: String },
    Interrupted,
    System { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRelease {
    pub version: String,
    pub source: PluginSource,
    pub sha256: String,
    /// The package's `plugin.json` text.
    pub manifest: String,
    /// The script files (`server.js`, and `ui.js` when the package has one) and their SHA-256.
    pub files: BTreeMap<String, String>,
    pub scripts_ok: bool,
    pub source_version: Option<String>,
}

/// The reply of `manage.plugin_check`: the system's own packages first, then every version the manifest names, newest
/// first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOptions {
    pub options: Vec<PluginOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOption {
    pub source_version: Option<String>,
    pub refusal: Option<PluginRefusal>,
}

/// Why a choice cannot be installed on this host. `Release`: the source has nothing for this system or not this version.
/// `Installed`: this package is on the host already and is not what the choice would install. `Repository`: this file,
/// which the plugin did not write, names the same source. `Kept`: an earlier installation left this file, and it belongs
/// to another choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "refusal", rename_all = "snake_case")]
pub enum PluginRefusal {
    Unsupported { reason: PluginUnsupported },
    Release,
    Installed { name: String, version: String },
    Repository { path: String },
    Kept { path: String },
}

/// What an uninstall was asked to do besides removing the plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallOptions {
    pub stop_services: bool,
    pub remove_packages: bool,
    pub remove_data: bool,
}

/// One entry of the `manage.plugin_list` reply. `added` is exactly what «remove system packages» would remove (empty:
/// the client hides that choice); `adopted` stays false until the first package step has run; `output` is the kept
/// output of the last long task, in failed states only, and in none of them when the list would exceed `REPLY_LIMIT`.
/// `uninstall` is there while an uninstall runs or has failed: a retry will do what it says.
/// A `damaged` entry has only its id and, as `output`, the one-line reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledPlugin {
    pub id: String,
    pub current: Option<PluginRelease>,
    pub target: Option<PluginRelease>,
    pub state: PluginState,
    pub step: Option<PluginStep>,
    pub failure: Option<PluginFailure>,
    pub adopted: bool,
    pub added: Vec<String>,
    pub uninstall: Option<UninstallOptions>,
    pub output: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRows {
    pub rows: Vec<Map<String, Value>>,
    pub truncated: bool,
    pub invalid: Vec<usize>,
}

/// The reply of an install, a retry and an uninstall.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginStarted {
    pub run: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginActionReply {
    Done,
    Started { run: u64 },
}

/// The output of `manage.plugin_view`. `Done.state` is `None` when the plugin's registration was removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginChunk {
    Idle,
    Started {
        run: u64,
        id: String,
        version: String,
        task: PluginTask,
        retry: bool,
    },
    Step {
        step: PluginStep,
    },
    Output {
        text: String,
    },
    Done {
        run: u64,
        id: String,
        task: PluginTask,
        state: Option<PluginState>,
        failure: Option<PluginFailure>,
    },
}

/// Why a request was refused. `Package`: the uploaded file is not a valid package. `State`: the plugin's state does not
/// allow the request (while a task works on the plugin the answer is `busy` instead).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fault", rename_all = "snake_case")]
pub enum PluginFault {
    Script { kind: ScriptErrorKind, message: String },
    Package { message: String },
    Unsupported { reason: PluginUnsupported },
    Older { installed: String },
    Official,
    ScriptsNotConfirmed,
    State { state: Option<PluginState> },
    Refused { refusal: PluginRefusal },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginUnsupported {
    AgentVersion { needs: String },
    Docker,
    PackageManager,
    Systemd,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manage::{ManageError, ManageReply, ManageRequest};

    fn args(json: &str) -> PluginArgs {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn plugin_requests_round_trip() {
        use ManageRequest::*;
        for (name, json, expected) in [
            ("manage.plugin_list", "", PluginList),
            (
                "manage.plugin_install",
                r#"{"path":"/home/alice/.cache/redis.rokanplugin","sha256":"ab12","source":"file","scripts_ok":true,"expected_sha256":"cd34"}"#,
                PluginInstall {
                    path: "/home/alice/.cache/redis.rokanplugin".into(),
                    sha256: "ab12".into(),
                    source: PluginSource::File,
                    scripts_ok: true,
                    expected_sha256: Some("cd34".into()),
                    source_version: None,
                },
            ),
            (
                "manage.plugin_install",
                r#"{"path":"/a","sha256":"ab12","source":"official","scripts_ok":true,"expected_sha256":null,"source_version":"8.10"}"#,
                PluginInstall {
                    path: "/a".into(),
                    sha256: "ab12".into(),
                    source: PluginSource::Official,
                    scripts_ok: true,
                    expected_sha256: None,
                    source_version: Some("8.10".into()),
                },
            ),
            (
                "manage.plugin_check",
                r#"{"manifest":"{}","keys":{"a.asc":"key"}}"#,
                PluginCheck {
                    manifest: "{}".into(),
                    keys: [("a.asc".into(), "key".into())].into(),
                },
            ),
            ("manage.plugin_retry", r#"{"id":"redis"}"#, PluginRetry { id: "redis".into() }),
            (
                "manage.plugin_uninstall",
                r#"{"id":"redis","stop_services":true,"remove_packages":false,"remove_data":true,"force":false}"#,
                PluginUninstall {
                    id: "redis".into(),
                    stop_services: true,
                    remove_packages: false,
                    remove_data: true,
                    force: false,
                },
            ),
            (
                "manage.plugin_query",
                r#"{"id":"redis","query":"keys"}"#,
                PluginQuery {
                    id: "redis".into(),
                    query: "keys".into(),
                },
            ),
            (
                "manage.plugin_action",
                r#"{"id":"redis","action":"flush","args":{"db":0,"password":"x","row":"a"}}"#,
                PluginAction {
                    id: "redis".into(),
                    action: "flush".into(),
                    args: args(r#"{"db":0,"password":"x","row":"a"}"#),
                },
            ),
            ("manage.plugin_view", "", PluginView),
            ("manage.plugin_cancel", r#"{"run":71}"#, PluginCancel { run: 71 }),
        ] {
            let request = ManageRequest::decode(name, json.as_bytes()).unwrap();
            assert_eq!(request, expected, "{name}");
            let encoded = request.encode().unwrap();
            assert_eq!((encoded.name(), encoded.body()), (name, json.as_bytes().to_vec()));
            assert_eq!(ManageRequest::decode(name, &encoded.body()), Ok(request));
            let extra = match json.strip_suffix('}') {
                Some(open) => format!(r#"{open},"more":1}}"#),
                None => "{}".to_owned(),
            };
            assert_eq!(ManageRequest::decode(name, extra.as_bytes()), Err(ManageError::Invalid), "{name}");
        }
    }

    fn sample<T: Serialize + serde::de::DeserializeOwned + PartialEq + fmt::Debug>(value: T, json: &str) {
        assert_eq!(serde_json::to_string(&value).unwrap(), json);
        assert_eq!(serde_json::from_str::<T>(json).unwrap(), value);
    }

    fn script(kind: ScriptErrorKind) -> PluginCause {
        PluginCause::Script {
            kind,
            message: "Port 6379 is taken".into(),
        }
    }

    #[test]
    fn plugin_reply_samples() {
        for (step, cause, json) in [
            (
                PluginStep::Install,
                script(ScriptErrorKind::Fail),
                r#"{"step":"install","cause":{"cause":"script","kind":"fail","message":"Port 6379 is taken"}}"#,
            ),
            (
                PluginStep::Packages,
                PluginCause::Package {
                    failure: InstallFailure::StaleMirror,
                },
                r#"{"step":"packages","cause":{"cause":"package","failure":"stale_mirror"}}"#,
            ),
            (
                PluginStep::Services,
                PluginCause::Service {
                    unit: "redis-server.service".into(),
                    message: "Job failed".into(),
                },
                r#"{"step":"services","cause":{"cause":"service","unit":"redis-server.service","message":"Job failed"}}"#,
            ),
            (
                PluginStep::Update,
                PluginCause::Interrupted,
                r#"{"step":"update","cause":{"cause":"interrupted"}}"#,
            ),
            (
                PluginStep::Switch,
                PluginCause::System {
                    message: "No space left".into(),
                },
                r#"{"step":"switch","cause":{"cause":"system","message":"No space left"}}"#,
            ),
        ] {
            sample(PluginFailure { step, cause }, json);
        }
        sample(PluginTask::Action { action: "flush".into() }, r#"{"action":{"action":"flush"}}"#);
        sample(PluginTask::Install, r#""install""#);
        for (chunk, json) in [
            (PluginChunk::Idle, r#""idle""#),
            (
                PluginChunk::Started {
                    run: 71,
                    id: "redis".into(),
                    version: "1.2.0".into(),
                    task: PluginTask::Update,
                    retry: true,
                },
                r#"{"started":{"run":71,"id":"redis","version":"1.2.0","task":"update","retry":true}}"#,
            ),
            (
                PluginChunk::Step {
                    step: PluginStep::StopServices,
                },
                r#"{"step":{"step":"stop_services"}}"#,
            ),
            (PluginChunk::Output { text: "Setting up\n".into() }, r#"{"output":{"text":"Setting up\n"}}"#),
            (
                PluginChunk::Done {
                    run: 71,
                    id: "redis".into(),
                    task: PluginTask::Action { action: "backup".into() },
                    state: Some(PluginState::Installed),
                    failure: Some(PluginFailure {
                        step: PluginStep::Action,
                        cause: script(ScriptErrorKind::Timeout),
                    }),
                },
                r#"{"done":{"run":71,"id":"redis","task":{"action":{"action":"backup"}},"state":"installed","failure":{"step":"action","cause":{"cause":"script","kind":"timeout","message":"Port 6379 is taken"}}}}"#,
            ),
            (
                PluginChunk::Done {
                    run: 71,
                    id: "redis".into(),
                    task: PluginTask::Uninstall,
                    state: None,
                    failure: None,
                },
                r#"{"done":{"run":71,"id":"redis","task":"uninstall","state":null,"failure":null}}"#,
            ),
        ] {
            sample(chunk, json);
        }
        let release = |version: &str| PluginRelease {
            version: version.into(),
            source: PluginSource::Official,
            sha256: "aa".into(),
            manifest: r#"{"id":"redis"}"#.into(),
            files: BTreeMap::from([("server.js".into(), "bb".into())]),
            scripts_ok: true,
            source_version: (version == "1.1.0").then(|| "8.10".into()),
        };
        sample(
            InstalledPlugin {
                id: "redis".into(),
                current: Some(release("1.0.0")),
                target: Some(release("1.1.0")),
                state: PluginState::UpdateFailed,
                step: Some(PluginStep::Packages),
                failure: Some(PluginFailure {
                    step: PluginStep::Packages,
                    cause: PluginCause::Package {
                        failure: InstallFailure::Locked,
                    },
                }),
                adopted: false,
                added: vec!["redis-server".into()],
                uninstall: None,
                output: Some("E: Could not get lock".into()),
            },
            concat!(
                r#"{"id":"redis","#,
                r#""current":{"version":"1.0.0","source":"official","sha256":"aa","manifest":"{\"id\":\"redis\"}","files":{"server.js":"bb"},"scripts_ok":true,"source_version":null},"#,
                r#""target":{"version":"1.1.0","source":"official","sha256":"aa","manifest":"{\"id\":\"redis\"}","files":{"server.js":"bb"},"scripts_ok":true,"source_version":"8.10"},"#,
                r#""state":"update_failed","step":"packages","failure":{"step":"packages","cause":{"cause":"package","failure":"locked"}},"#,
                r#""adopted":false,"added":["redis-server"],"uninstall":null,"output":"E: Could not get lock"}"#
            ),
        );
        sample(
            InstalledPlugin {
                id: "redis".into(),
                current: None,
                target: None,
                state: PluginState::Damaged,
                step: None,
                failure: None,
                adopted: false,
                added: Vec::new(),
                uninstall: None,
                output: Some("state.json: unknown format".into()),
            },
            r#"{"id":"redis","current":null,"target":null,"state":"damaged","step":null,"failure":null,"adopted":false,"added":[],"uninstall":null,"output":"state.json: unknown format"}"#,
        );
        sample(
            PluginUnsupported::AgentVersion { needs: "0.1.1".into() },
            r#"{"agent_version":{"needs":"0.1.1"}}"#,
        );
        let unsupported = PluginRefusal::Unsupported {
            reason: PluginUnsupported::Systemd,
        };
        let installed = PluginRefusal::Installed {
            name: "redis-server".into(),
            version: "7.0.15".into(),
        };
        let path = "/etc/apt/sources.list.d/redis.list";
        let refusals = [
            None,
            Some(unsupported),
            Some(PluginRefusal::Release),
            Some(installed),
            Some(PluginRefusal::Repository { path: path.into() }),
            Some(PluginRefusal::Kept { path: path.into() }),
        ];
        sample(
            PluginOptions {
                options: refusals
                    .into_iter()
                    .enumerate()
                    .map(|(i, refusal)| PluginOption {
                        source_version: (i > 0).then(|| format!("8.{i}")),
                        refusal,
                    })
                    .collect(),
            },
            concat!(
                r#"{"options":[{"source_version":null,"refusal":null},"#,
                r#"{"source_version":"8.1","refusal":{"refusal":"unsupported","reason":"systemd"}},"#,
                r#"{"source_version":"8.2","refusal":{"refusal":"release"}},"#,
                r#"{"source_version":"8.3","refusal":{"refusal":"installed","name":"redis-server","version":"7.0.15"}},"#,
                r#"{"source_version":"8.4","refusal":{"refusal":"repository","path":"/etc/apt/sources.list.d/redis.list"}},"#,
                r#"{"source_version":"8.5","refusal":{"refusal":"kept","path":"/etc/apt/sources.list.d/redis.list"}}]}"#
            ),
        );
        sample(
            PluginRows {
                rows: vec![serde_json::from_str(r#"{"name":"cache","size":12}"#).unwrap()],
                truncated: true,
                invalid: vec![0],
            },
            r#"{"rows":[{"name":"cache","size":12}],"truncated":true,"invalid":[0]}"#,
        );
        sample(PluginActionReply::Done, r#""done""#);
        sample(PluginActionReply::Started { run: 71 }, r#"{"started":{"run":71}}"#);
        sample(PluginStarted { run: 71 }, r#"{"run":71}"#);
        sample(
            UninstallOptions {
                stop_services: true,
                remove_packages: false,
                remove_data: true,
            },
            r#"{"stop_services":true,"remove_packages":false,"remove_data":true}"#,
        );
    }

    #[test]
    fn a_release_from_an_agent_that_knows_no_sources_has_none() {
        let release: PluginRelease =
            serde_json::from_str(r#"{"version":"1.0.0","source":"file","sha256":"aa","manifest":"{}","files":{},"scripts_ok":false}"#).unwrap();
        assert_eq!(release.source_version, None);
    }

    #[test]
    fn a_list_of_twenty_real_sized_plugins_fits_once_outputs_are_dropped() {
        let langs = ["en", "de", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "ru", "tr", "zh-CN", "zh-TW"];
        let text = |s: &str| Value::Object(langs.iter().map(|l| (l.to_string(), Value::from(s))).collect());
        let queries: Vec<Value> = (0..4)
            .map(|i| {
                serde_json::json!({
                    "id": format!("q{i}"),
                    "label": text("\"Keys\""),
                    "columns": [{"id": "name", "label": text("\"Name\""), "chars": "a-z0-9_", "max": 64}],
                })
            })
            .collect();
        let manifest = serde_json::json!({
            "api": 1,
            "id": "redis",
            "version": "1.0.0",
            "name": text("Redis"),
            "summary": text(&"\"quoted\" text ".repeat(11)),
            "author": "Rokan",
            "agent": "0.1.0",
            "queries": queries,
        })
        .to_string();
        assert!((5000..=5 * 1024).contains(&manifest.len()), "{}", manifest.len());
        let release = |version: &str| PluginRelease {
            version: version.into(),
            source: PluginSource::Official,
            sha256: "a".repeat(64),
            manifest: manifest.clone(),
            files: BTreeMap::from([("server.js".into(), "b".repeat(64)), ("ui.js".into(), "c".repeat(64))]),
            scripts_ok: true,
            source_version: None,
        };
        let mut list: Vec<InstalledPlugin> = (0..20)
            .map(|i| InstalledPlugin {
                id: format!("plugin-{i:02}"),
                current: Some(release("1.0.0")),
                target: Some(release("1.1.0")),
                state: PluginState::UpdateFailed,
                step: Some(PluginStep::Update),
                failure: Some(PluginFailure {
                    step: PluginStep::Update,
                    cause: script(ScriptErrorKind::Fail),
                }),
                adopted: true,
                added: vec!["redis-server".into(), "redis-tools".into()],
                uninstall: None,
                output: Some("Setting up redis-server (7.0.15) ...\n".repeat(64 * 1024 / 37)),
            })
            .collect();
        let encode = |list: &Vec<InstalledPlugin>| ManageReply::Data { data: list, truncated: false }.encode();
        assert_eq!(encode(&list), Err(ManageError::Invalid));
        for plugin in &mut list {
            plugin.output = None;
        }
        encode(&list).unwrap();
    }

    #[test]
    fn plugin_args_debug_hides_values() {
        let args: PluginArgs = serde_json::from_str(r#"{"password":"hunter2-secret","port":4711}"#).unwrap();
        let shown = format!(
            "{:?}",
            ManageRequest::PluginAction {
                id: "redis".into(),
                action: "set_password".into(),
                args,
            }
        );
        assert!(shown.contains("password") && shown.contains("port"), "{shown}");
        assert!(!shown.contains("hunter2") && !shown.contains("4711"), "{shown}");
    }

    #[test]
    fn plugin_error_shape() {
        let script = ManageError::Plugin {
            fault: PluginFault::Script {
                kind: ScriptErrorKind::Fail,
                message: "Port 6379 is taken".into(),
            },
        };
        assert_eq!(script.word(), "plugin");
        assert_eq!(
            ManageReply::<()>::Error(script.clone()).encode().unwrap(),
            br#"{"error":"plugin","fault":"script","kind":"fail","message":"Port 6379 is taken"}"#
        );
        for fault in [
            PluginFault::Script {
                kind: ScriptErrorKind::Timeout,
                message: "did not finish within 30 s".into(),
            },
            PluginFault::Package {
                message: "the uploaded file does not match its SHA-256".into(),
            },
            PluginFault::Unsupported {
                reason: PluginUnsupported::AgentVersion { needs: "0.1.1".into() },
            },
            PluginFault::Unsupported {
                reason: PluginUnsupported::Systemd,
            },
            PluginFault::Older { installed: "1.2.0".into() },
            PluginFault::Official,
            PluginFault::ScriptsNotConfirmed,
            PluginFault::State {
                state: Some(PluginState::InstallFailed),
            },
            PluginFault::Refused {
                refusal: PluginRefusal::Kept { path: "/a".into() },
            },
        ] {
            let error = ManageReply::<()>::Error(ManageError::Plugin { fault });
            assert_eq!(ManageReply::decode(&error.encode().unwrap()), Ok(error));
        }
    }
}
