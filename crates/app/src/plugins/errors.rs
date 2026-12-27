//! What went wrong with a plugin, in words: a sentence of this app, and apart from it what a script, systemd or the
//! system said, as it said it. The matches that word a step, a cause or a fault have no wildcard arm, so a new one
//! cannot go without a text. A failure of an update or an uninstallation says what state the host is left in, whatever
//! the cause; one of an installation says what to do about the cause, or else where a retry continues.
//! `cancelled` is also what the agent reports for a script it ended because it was stopped itself.

use rokan_core::collect::plugins::{
    PluginCause, PluginFailure, PluginFault, PluginRefusal, PluginState, PluginStep, PluginTask, PluginUnsupported, ScriptErrorKind,
};
use rokan_core::collect::sites::InstallFailure;
use rokan_plugin_core::manifest::Manifest;

use super::text::{line, paragraph};
use super::{PluginText, managers, say};

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub(crate) struct PluginReport {
    pub title: String,
    pub detail: Option<String>,
    pub raw: Option<String>,
}

pub(crate) fn step(step: PluginStep, task: &PluginTask, lang: &str) -> String {
    let id = match step {
        PluginStep::Prepare => "plugin-error-step-prepare",
        PluginStep::Repository => "plugin-error-step-repository",
        PluginStep::Packages if *task == PluginTask::Update => "plugin-error-step-packages-check",
        PluginStep::Packages => "plugin-error-step-packages",
        PluginStep::Install => "plugin-error-step-install",
        PluginStep::Services => "plugin-error-step-services",
        PluginStep::Update => "plugin-error-step-update",
        PluginStep::Switch => "plugin-error-step-switch",
        PluginStep::StopServices => "plugin-error-step-stop",
        PluginStep::Uninstall => "plugin-error-step-uninstall",
        PluginStep::RemovePackages => "plugin-error-step-remove-packages",
        PluginStep::Remove => "plugin-error-step-remove",
        PluginStep::Action => "plugin-error-step-action",
    };
    say(id, &[], lang)
}

pub(crate) fn failure(f: &PluginFailure, task: &PluginTask, current: Option<&str>, target: Option<&str>, lang: &str) -> PluginReport {
    let word = match task {
        PluginTask::Install => "install",
        PluginTask::Update => "update",
        PluginTask::Uninstall => "uninstall",
        PluginTask::Action { .. } => "action",
    };
    let version = line(target.unwrap_or_default());
    let ended = |id| say(id, &[("task", word), ("version", &version)], lang);
    let failed = |reason: String| say("plugin-error-failed", &[("task", word), ("version", &version), ("reason", &reason)], lang);
    let at = step(f.step, task, lang);
    let mut advice = None;
    let mut raw = None;
    let title = match &f.cause {
        PluginCause::Script { kind, message } => match kind {
            ScriptErrorKind::Fail => {
                raw = said(message);
                failed(say("plugin-error-script-failed", &[], lang))
            }
            ScriptErrorKind::Args | ScriptErrorKind::Script => {
                raw = said(message);
                advice = Some(say("plugin-error-script-author", &[], lang));
                failed(say("plugin-error-script-faulty", &[], lang))
            }
            ScriptErrorKind::Timeout => failed(say("plugin-error-timeout", &[], lang)),
            ScriptErrorKind::Cancelled => {
                advice = (*task == PluginTask::Install).then(|| say("plugin-error-cancelled-detail", &[("step", &at)], lang));
                ended("plugin-error-cancelled")
            }
        },
        PluginCause::Package { failure } => match failure {
            InstallFailure::Locked => failed(say("manage-install-failed-locked", &[], lang)),
            _ if f.step == PluginStep::Repository => failed(say("plugin-error-source", &[], lang)),
            InstallFailure::StaleMirror => failed(say("manage-install-failed-stale", &[], lang)),
            InstallFailure::UpgradeRequired => {
                advice = Some(say("plugin-error-upgrade-detail", &[], lang));
                failed(say("plugin-error-upgrade", &[], lang))
            }
            InstallFailure::Signature | InstallFailure::UntrustedKey => failed(say("manage-install-failed-signature", &[], lang)),
            InstallFailure::Other => ended("plugin-error-see-output"),
        },
        PluginCause::Service { unit, message } => {
            raw = said(message);
            let id = match task {
                PluginTask::Uninstall => "plugin-error-stop",
                PluginTask::Install | PluginTask::Update | PluginTask::Action { .. } => "plugin-error-start",
            };
            failed(say(id, &[("unit", &line(unit))], lang))
        }
        PluginCause::Interrupted => {
            advice = Some(say("plugin-error-interrupted-detail", &[], lang));
            ended("plugin-error-interrupted")
        }
        PluginCause::System { message } => {
            raw = said(message);
            failed(say("plugin-error-system", &[], lang))
        }
    };
    let detail = match task {
        PluginTask::Install => advice.or_else(|| Some(say("plugin-error-retry-from", &[("step", &at)], lang))),
        PluginTask::Update => {
            let update = say(
                "plugin-error-update-detail",
                &[("step", &at), ("version", &line(current.unwrap_or_default()))],
                lang,
            );
            Some(match (&f.cause, advice) {
                (PluginCause::Package { .. }, Some(upgrade)) => format!("{upgrade}\n{update}"),
                _ => update,
            })
        }
        PluginTask::Uninstall => Some(say("plugin-error-uninstall-detail", &[], lang)),
        PluginTask::Action { .. } => advice,
    };
    PluginReport { title, detail, raw }
}

fn unsupported(reason: &PluginUnsupported, m: Option<&Manifest>, lang: &str) -> String {
    match reason {
        PluginUnsupported::AgentVersion { needs } => say("plugin-error-needs-agent", &[("version", &line(needs))], lang),
        PluginUnsupported::Docker => say("plugin-error-needs-docker", &[], lang),
        PluginUnsupported::PackageManager => say("plugin-error-needs-managers", &[("managers", &managers(m, lang))], lang),
        PluginUnsupported::Systemd => say("plugin-error-needs-systemd", &[], lang),
    }
}

pub(crate) fn refusal(r: &PluginRefusal, m: Option<&Manifest>, lang: &str) -> String {
    match r {
        PluginRefusal::Unsupported { reason } => unsupported(reason, m, lang),
        PluginRefusal::Release => say("plugin-error-refused-release", &[], lang),
        PluginRefusal::Installed { name, version } => say("plugin-error-refused-installed", &[("name", &line(name)), ("version", &line(version))], lang),
        PluginRefusal::Repository { path } => say("plugin-error-refused-repository", &[("path", &line(path))], lang),
        PluginRefusal::Kept { path } => say("plugin-error-refused-kept", &[("path", &line(path))], lang),
    }
}

pub(crate) fn fault(f: &PluginFault, id: &str, m: Option<&Manifest>, lang: &str) -> PluginText {
    let name = m.map_or_else(|| line(id), |m| crate::plugins::text::name(m, lang));
    let mut detail = None;
    let message = match f {
        PluginFault::Script { kind, message } => match (kind, said(message)) {
            (ScriptErrorKind::Fail, Some(message)) => message,
            (ScriptErrorKind::Fail, None) => say("plugin-error-script-failed", &[], lang),
            (ScriptErrorKind::Args | ScriptErrorKind::Script, message) => {
                detail = message;
                say("plugin-error-script-faulty", &[], lang)
            }
            (ScriptErrorKind::Timeout, _) => say("plugin-error-timeout-short", &[], lang),
            (ScriptErrorKind::Cancelled, _) => say("plugin-error-stopped", &[], lang),
        },
        PluginFault::Package { message } => {
            detail = said(message);
            say("plugin-error-package", &[], lang)
        }
        PluginFault::Unsupported { reason } => unsupported(reason, m, lang),
        PluginFault::Refused { refusal: r } => refusal(r, m, lang),
        PluginFault::Older { installed } => {
            let version = m.map(|m| line(&m.version)).unwrap_or_default();
            say(
                "plugin-error-older",
                &[("name", &name), ("installed", &line(installed)), ("version", &version)],
                lang,
            )
        }
        PluginFault::Official => say("plugin-error-official", &[("id", &line(id))], lang),
        PluginFault::ScriptsNotConfirmed => say("plugin-error-scripts", &[], lang),
        PluginFault::State { state: None } => say("plugin-dialog-changed", &[], lang),
        PluginFault::State { state: Some(state) } => {
            let state = match state {
                PluginState::Installing => "installing",
                PluginState::Installed => "installed",
                PluginState::InstallFailed => "install_failed",
                PluginState::Updating => "updating",
                PluginState::UpdateFailed => "update_failed",
                PluginState::Uninstalling => "uninstalling",
                PluginState::UninstallFailed => "uninstall_failed",
                PluginState::Damaged => "damaged",
            };
            say("plugin-error-state", &[("name", &name), ("state", state)], lang)
        }
    };
    PluginText { message, detail }
}

fn said(text: &str) -> Option<String> {
    let text = paragraph(text);
    let text = text.trim();
    (!text.is_empty()).then(|| text.into())
}

#[cfg(test)]
mod tests {
    use super::super::testing::{LANGUAGES, bundle, manifest};
    use super::*;
    use rokan_core::collect::plugins::PluginSource;
    use serde_json::json;

    const STEPS: [PluginStep; 12] = [
        PluginStep::Prepare,
        PluginStep::Repository,
        PluginStep::Packages,
        PluginStep::Install,
        PluginStep::Services,
        PluginStep::Update,
        PluginStep::Switch,
        PluginStep::StopServices,
        PluginStep::Uninstall,
        PluginStep::RemovePackages,
        PluginStep::Remove,
        PluginStep::Action,
    ];

    fn script(kind: ScriptErrorKind) -> PluginCause {
        PluginCause::Script {
            kind,
            message: "\u{1b}raw\u{202e} words\n".into(),
        }
    }

    fn package(failure: InstallFailure) -> PluginCause {
        PluginCause::Package { failure }
    }

    fn causes() -> Vec<PluginCause> {
        use InstallFailure::*;
        use ScriptErrorKind::*;
        let mut causes: Vec<_> = [Args, Fail, Script, Timeout, Cancelled].map(script).into();
        causes.extend([StaleMirror, UpgradeRequired, Locked, Signature, UntrustedKey, Other].map(package));
        causes.extend([
            PluginCause::Service {
                unit: "a.service".into(),
                message: "raw words".into(),
            },
            PluginCause::Interrupted,
            PluginCause::System { message: "raw words".into() },
        ]);
        causes
    }

    #[test]
    fn failures_read_as_on_the_boards() {
        use PluginStep::*;
        let service = |unit: &str| PluginCause::Service {
            unit: unit.into(),
            message: "Job failed.".into(),
        };
        let action = PluginTask::Action { action: "a".into() };
        for (task, step, cause, title, detail, raw) in [
            (
                &PluginTask::Install,
                Packages,
                package(InstallFailure::Locked),
                "安装失败：另一个软件包管理器正在运行，请稍后重试。",
                Some("重试将从「安装系统包」继续。"),
                None,
            ),
            (
                &PluginTask::Install,
                Repository,
                package(InstallFailure::Locked),
                "安装失败：另一个软件包管理器正在运行，请稍后重试。",
                Some("重试将从「添加软件源」继续。"),
                None,
            ),
            (
                &PluginTask::Install,
                Repository,
                package(InstallFailure::Signature),
                "安装失败：无法使用官方源，请查看输出。",
                Some("重试将从「添加软件源」继续。"),
                None,
            ),
            (
                &PluginTask::Install,
                Packages,
                package(InstallFailure::StaleMirror),
                "安装失败：软件源列表可能已过期，未找到所需软件包。",
                Some("重试将从「安装系统包」继续。"),
                None,
            ),
            (
                &PluginTask::Install,
                Packages,
                package(InstallFailure::UpgradeRequired),
                "安装失败：需先升级整个系统。",
                Some("此主机有待升级的软件包，pacman 不支持只升级一部分。"),
                None,
            ),
            (
                &PluginTask::Install,
                Packages,
                package(InstallFailure::Signature),
                "安装失败：软件包签名校验失败，请检查该主机的软件源配置。",
                Some("重试将从「安装系统包」继续。"),
                None,
            ),
            (
                &PluginTask::Install,
                Packages,
                package(InstallFailure::Other),
                "安装失败，请查看输出。",
                Some("重试将从「安装系统包」继续。"),
                None,
            ),
            (
                &PluginTask::Install,
                Services,
                service("a.service"),
                "安装失败：无法启动 a.service。",
                Some("重试将从「启动服务」继续。"),
                Some("Job failed."),
            ),
            (
                &PluginTask::Install,
                Install,
                script(ScriptErrorKind::Fail),
                "安装失败：脚本报告了错误。",
                Some("重试将从「运行安装脚本」继续。"),
                Some("raw words"),
            ),
            (
                &PluginTask::Install,
                Install,
                script(ScriptErrorKind::Script),
                "安装失败：插件脚本有误。",
                Some("请将输出提供给插件作者。"),
                Some("raw words"),
            ),
            (
                &PluginTask::Install,
                Prepare,
                script(ScriptErrorKind::Timeout),
                "安装失败：脚本运行超过 30 分钟，已终止。",
                Some("重试将从「准备」继续。"),
                None,
            ),
            (
                &PluginTask::Install,
                Install,
                script(ScriptErrorKind::Cancelled),
                "安装已取消。",
                Some("停在「运行安装脚本」。已安装的系统包仍保留在主机上。"),
                None,
            ),
            (
                &PluginTask::Install,
                Install,
                PluginCause::Interrupted,
                "安装被中断。",
                Some("agent 已停止或重新启动。"),
                None,
            ),
            (
                &PluginTask::Install,
                Install,
                PluginCause::System {
                    message: "No space left on device (os error 28)".into(),
                },
                "安装失败：主机上的操作失败。",
                Some("重试将从「运行安装脚本」继续。"),
                Some("No space left on device (os error 28)"),
            ),
            (
                &PluginTask::Update,
                Update,
                PluginCause::Interrupted,
                "更新到 1.1.0 失败：任务被中断。",
                Some("停在「运行更新脚本」。1.0.0 仍可使用，系统可能处于新旧版本之间。"),
                None,
            ),
            (
                &PluginTask::Update,
                Packages,
                package(InstallFailure::UpgradeRequired),
                "更新到 1.1.0 失败：需先升级整个系统。",
                Some("此主机有待升级的软件包，pacman 不支持只升级一部分。\n停在「检查系统包」。1.0.0 仍可使用，系统可能处于新旧版本之间。"),
                None,
            ),
            (
                &PluginTask::Update,
                Packages,
                package(InstallFailure::Locked),
                "更新到 1.1.0 失败：另一个软件包管理器正在运行，请稍后重试。",
                Some("停在「检查系统包」。1.0.0 仍可使用，系统可能处于新旧版本之间。"),
                None,
            ),
            (
                &PluginTask::Uninstall,
                StopServices,
                service("redis-server.service"),
                "卸载失败：无法停止 redis-server.service。",
                Some("插件页的数据和操作已不可用。重试沿用卸载时的选择。"),
                Some("Job failed."),
            ),
            (
                &action,
                Action,
                script(ScriptErrorKind::Fail),
                "操作失败：脚本报告了错误。",
                None,
                Some("raw words"),
            ),
            (&action, Action, script(ScriptErrorKind::Cancelled), "操作已取消。", None, None),
        ] {
            let report = failure(&PluginFailure { step, cause }, task, Some("1.0.0"), Some("1.1.0"), "zh-Hans");
            assert_eq!((report.title.as_str(), report.detail.as_deref(), report.raw.as_deref()), (title, detail, raw));
        }
    }

    #[test]
    fn refusals_read_as_on_the_boards() {
        let b = bundle(manifest(json!({"packages": {"apt": ["a"], "dnf": ["a"]}})), &[], PluginSource::File);
        let m = &b.package.manifest;
        let of = |f: PluginFault| fault(&f, "demo", Some(m), "zh-Hans");
        let script = |kind| PluginFault::Script {
            kind,
            message: "Redis\u{202e} is not running.".into(),
        };
        let needs = |reason| PluginFault::Unsupported { reason };
        for (f, message, detail) in [
            (PluginFault::Official, "插件标识「demo」属于官方插件，本地文件不能替换官方插件。", None),
            (
                PluginFault::Older { installed: "1.2.0".into() },
                "Demo 已安装 1.2.0，此文件的版本为 1.0.0。不能安装更低的版本。",
                None,
            ),
            (
                PluginFault::Package {
                    message: "plugin.json must be the first entry".into(),
                },
                "此文件不是有效的插件包。",
                Some("plugin.json must be the first entry"),
            ),
            (needs(PluginUnsupported::PackageManager), "此插件需要 apt 或 dnf。", None),
            (needs(PluginUnsupported::Docker), "需要安装 Docker 和 Docker Compose。", None),
            (
                needs(PluginUnsupported::AgentVersion { needs: "0.1.1".into() }),
                "此插件需要 agent 0.1.1 或更高版本。请更新 Rokan，主机上的 agent 将随之更新。",
                None,
            ),
            (
                PluginFault::State {
                    state: Some(PluginState::Uninstalling),
                },
                "Demo 正在被其他设备卸载。请刷新后重试。",
                None,
            ),
            (script(ScriptErrorKind::Fail), "Redis is not running.", None),
            (script(ScriptErrorKind::Script), "插件脚本有误。", Some("Redis is not running.")),
            (script(ScriptErrorKind::Timeout), "脚本运行超过 30 秒，已终止。", None),
        ] {
            let text = of(f);
            assert_eq!((text.message.as_str(), text.detail.as_deref()), (message, detail));
        }
        let three = fault(&needs(PluginUnsupported::PackageManager), "x", None, "zh-Hans");
        assert_eq!(three.message, "此插件需要 apt、dnf 或 pacman。");
    }

    #[test]
    fn failure_texts_are_complete() {
        let tasks = [
            PluginTask::Install,
            PluginTask::Update,
            PluginTask::Uninstall,
            PluginTask::Action { action: "a".into() },
        ];
        let states = [
            PluginState::Installing,
            PluginState::Installed,
            PluginState::InstallFailed,
            PluginState::Updating,
            PluginState::UpdateFailed,
            PluginState::Uninstalling,
            PluginState::UninstallFailed,
            PluginState::Damaged,
        ];
        let mut faults: Vec<_> = states.map(|state| PluginFault::State { state: Some(state) }).into();
        faults.extend([PluginFault::Official, PluginFault::ScriptsNotConfirmed]);
        faults.extend([PluginFault::Older { installed: "2".into() }, PluginFault::Package { message: "x".into() }]);
        faults.extend(
            [
                PluginUnsupported::AgentVersion { needs: "2".into() },
                PluginUnsupported::Docker,
                PluginUnsupported::PackageManager,
                PluginUnsupported::Systemd,
            ]
            .map(|reason| PluginFault::Unsupported { reason }),
        );
        faults.extend(
            [
                PluginRefusal::Unsupported {
                    reason: PluginUnsupported::Docker,
                },
                PluginRefusal::Release,
                PluginRefusal::Installed {
                    name: "x".into(),
                    version: "1".into(),
                },
                PluginRefusal::Repository { path: "/x".into() },
                PluginRefusal::Kept { path: "/x".into() },
            ]
            .map(|refusal| PluginFault::Refused { refusal }),
        );
        for kind in [
            ScriptErrorKind::Args,
            ScriptErrorKind::Fail,
            ScriptErrorKind::Script,
            ScriptErrorKind::Timeout,
            ScriptErrorKind::Cancelled,
        ] {
            faults.push(PluginFault::Script { kind, message: String::new() });
        }
        for lang in LANGUAGES {
            let shown = |text: &str| {
                assert!(
                    !text.is_empty() && !["plugin-error", "manage-install", "{", "$"].iter().any(|bad| text.contains(bad)),
                    "{lang}: {text}"
                );
            };
            for task in &tasks {
                for at in STEPS {
                    shown(&step(at, task, lang));
                }
                for cause in causes() {
                    let report = failure(
                        &PluginFailure {
                            step: PluginStep::Prepare,
                            cause,
                        },
                        task,
                        Some("1"),
                        Some("2"),
                        lang,
                    );
                    shown(&report.title);
                    report.detail.iter().for_each(|detail| shown(detail));
                }
            }
            for f in &faults {
                shown(&fault(f, "demo", None, lang).message);
            }
            let states: std::collections::BTreeSet<_> = faults[..8].iter().map(|f| fault(f, "demo", None, lang).message).collect();
            assert_eq!(states.len(), 8, "{lang}");
        }
    }
}
