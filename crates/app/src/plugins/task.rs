//! A long task of a plugin as both clients show it: what runs or how it ended, all of its steps from the start, and
//! the buttons that lead on. It is made from a run that is being followed or from the state the host stores, so a
//! failure looks the same after a restart.
//! The steps of a failed uninstallation are what a retry goes through, with the choices stored on the host.
//! A task whose output can no longer be read has not failed: its steps say neither that it runs nor that it stopped.

use rokan_core::collect::plugins::{InstalledPlugin, PluginFailure, PluginStep, PluginTask, UninstallOptions};

use super::errors::{failure, step};
use super::list::{PluginButton, PluginCommand, button};
use super::say;
use super::text::line;
use crate::i18n::list;
use crate::manage::{OrderStep, StepMark};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginTone {
    Running,
    Done,
    Failed,
}

/// `run` is known once the run is followed. `stream` changes when the output starts over. `raw` is what the host said.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginRunView {
    pub run: Option<u64>,
    pub id: String,
    pub tone: PluginTone,
    pub title: String,
    pub detail: Option<String>,
    pub raw: Option<String>,
    pub steps_title: String,
    pub steps: Vec<OrderStep>,
    pub buttons: Vec<PluginButton>,
    pub has_output: bool,
    pub stream: u64,
    pub dismissable: bool,
}

pub(crate) enum Phase<'a> {
    Running { cancelling: bool },
    Lost,
    Done,
    Failed(&'a PluginFailure),
}

pub(crate) struct Task<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub kind: &'a PluginTask,
    pub version: &'a str,
    pub plugin: Option<&'a InstalledPlugin>,
    pub removal: Option<UninstallOptions>,
    pub services: &'a [String],
    pub run: Option<u64>,
    pub at: PluginStep,
    pub forced: bool,
    pub phase: Phase<'a>,
}

fn word(kind: &PluginTask) -> &'static str {
    match kind {
        PluginTask::Install => "install",
        PluginTask::Update => "update",
        PluginTask::Uninstall => "uninstall",
        PluginTask::Action { .. } => "action",
    }
}

pub(crate) fn closed(at: PluginStep, lang: &str) -> Option<String> {
    let id = match at {
        PluginStep::Repository | PluginStep::Packages | PluginStep::RemovePackages => "plugin-task-closed-packages",
        PluginStep::Switch => "plugin-task-closed-switch",
        PluginStep::Remove => "plugin-task-closed-remove",
        PluginStep::Prepare
        | PluginStep::Install
        | PluginStep::Services
        | PluginStep::Update
        | PluginStep::StopServices
        | PluginStep::Uninstall
        | PluginStep::Action => return None,
    };
    Some(say(id, &[], lang))
}

impl Task<'_> {
    fn options(&self) -> Option<UninstallOptions> {
        self.removal.or_else(|| self.plugin.and_then(|p| p.uninstall))
    }

    fn all(&self) -> Vec<PluginStep> {
        use PluginStep::*;
        let release = self.plugin.and_then(|p| p.target.as_ref().or(p.current.as_ref()));
        let source = self.at == Repository || release.is_some_and(|r| r.source_version.is_some());
        let with = |mut all: Vec<_>| {
            all.retain(|step| *step != Repository || source);
            all
        };
        match self.kind {
            PluginTask::Install => with(vec![Prepare, Repository, Packages, Install, Services]),
            PluginTask::Update => with(vec![Prepare, Repository, Packages, Update, Switch]),
            PluginTask::Uninstall if self.forced => vec![Remove],
            PluginTask::Uninstall => {
                let asked = |choice: fn(&UninstallOptions) -> bool| self.options().is_none_or(|options| choice(&options));
                let mut all = vec![StopServices, Uninstall, RemovePackages, Remove];
                all.retain(|step| match step {
                    StopServices => asked(|o| o.stop_services),
                    RemovePackages => asked(|o| o.remove_packages),
                    _ => true,
                });
                all
            }
            PluginTask::Action { .. } => vec![Action],
        }
    }

    fn note(&self, step: PluginStep, lang: &str) -> Option<String> {
        let names = |names: &[String]| (!names.is_empty()).then(|| list(&names.iter().map(|name| line(name)).collect::<Vec<_>>(), lang));
        match step {
            PluginStep::StopServices => names(self.services),
            PluginStep::RemovePackages => names(&self.plugin?.added),
            PluginStep::Remove => self
                .options()
                .filter(|options| options.remove_data)
                .map(|_| say("plugin-task-remove-data", &[], lang)),
            _ => None,
        }
    }

    fn steps(&self, lang: &str) -> Vec<OrderStep> {
        let all = self.all();
        let at = all.iter().position(|step| *step == self.at).unwrap_or(0);
        let mark = |i: usize| match self.phase {
            Phase::Done => StepMark::Complete,
            _ if i < at => StepMark::Complete,
            Phase::Running { .. } if i == at => StepMark::Running,
            Phase::Failed(_) if i == at => StepMark::Failed,
            _ => StepMark::Next,
        };
        let row = |(i, at): (usize, PluginStep)| OrderStep {
            title: step(at, self.kind, lang),
            mark: mark(i),
            detail: self.note(at, lang),
            deadline: None,
        };
        all.into_iter().enumerate().map(row).collect()
    }

    pub(crate) fn view(&self, blocked: &dyn Fn(PluginCommand) -> Option<String>, has_output: bool, stream: u64, lang: &str) -> PluginRunView {
        let version = line(self.version);
        let text = |id| say(id, &[("task", word(self.kind)), ("name", self.name), ("version", &version)], lang);
        let act = |command, dialog| button(command, dialog, blocked(command), lang);
        let (tone, title, detail, raw, buttons) = match self.phase {
            Phase::Running { cancelling } => {
                let leave = text("plugin-task-leave");
                let closed = closed(self.at, lang);
                let detail = match &closed {
                    Some(reason) => say("plugin-task-leave-closed", &[("leave", &leave), ("reason", reason)], lang),
                    None => leave,
                };
                let blocked = if cancelling { Some(text("plugin-task-cancelling")) } else { closed };
                let cancel = self.run.map(|_| button(PluginCommand::Cancel, false, blocked, lang));
                (
                    PluginTone::Running,
                    text("plugin-task-running"),
                    Some(detail),
                    None,
                    cancel.into_iter().collect(),
                )
            }
            Phase::Lost => (
                PluginTone::Failed,
                text("plugin-task-lost"),
                Some(text("plugin-task-lost-detail")),
                None,
                vec![button(PluginCommand::Refresh, false, None, lang)],
            ),
            Phase::Done => (PluginTone::Done, text("plugin-task-done"), None, None, vec![]),
            Phase::Failed(f) => {
                let of = |release: Option<&rokan_core::collect::plugins::PluginRelease>| release.map(|r| r.version.clone());
                let current = of(self.plugin.and_then(|p| p.current.as_ref()));
                let target = of(self.plugin.and_then(|p| p.target.as_ref()));
                let report = failure(f, self.kind, current.as_deref(), target.as_deref(), lang);
                let buttons = match self.kind {
                    PluginTask::Install => vec![act(PluginCommand::Retry, false), act(PluginCommand::Uninstall, true)],
                    PluginTask::Update => vec![act(PluginCommand::Retry, false)],
                    PluginTask::Uninstall => vec![act(PluginCommand::Retry, false), act(PluginCommand::ForceRemove, true)],
                    PluginTask::Action { .. } => vec![],
                };
                (PluginTone::Failed, report.title, report.detail, report.raw, buttons)
            }
        };
        let retried = *self.kind == PluginTask::Uninstall && matches!(self.phase, Phase::Failed(_));
        PluginRunView {
            run: self.run,
            id: self.id.into(),
            tone,
            title,
            detail,
            raw,
            steps_title: text(if retried { "plugin-task-steps-retry" } else { "plugin-task-steps" }),
            steps: self.steps(lang),
            buttons,
            has_output,
            stream,
            dismissable: matches!(self.phase, Phase::Done) || matches!((&self.phase, self.kind), (Phase::Failed(_), PluginTask::Action { .. })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::LANGUAGES;
    use super::*;
    use rokan_core::collect::plugins::{PluginCause, PluginState};

    fn plugin(options: [bool; 3]) -> InstalledPlugin {
        let [stop_services, remove_packages, remove_data] = options;
        InstalledPlugin {
            id: "redis".into(),
            current: None,
            target: None,
            state: PluginState::Uninstalling,
            step: None,
            failure: None,
            adopted: false,
            added: vec!["redis-server".into()],
            uninstall: Some(UninstallOptions {
                stop_services,
                remove_packages,
                remove_data,
            }),
            output: None,
        }
    }

    fn task<'a>(kind: &'a PluginTask, at: PluginStep, phase: Phase<'a>) -> Task<'a> {
        Task {
            id: "redis",
            name: "Redis",
            kind,
            version: "1.1.0",
            plugin: None,
            removal: None,
            services: &[],
            run: Some(7),
            at,
            forced: false,
            phase,
        }
    }

    fn marks(view: &PluginRunView) -> Vec<(&str, StepMark, Option<&str>)> {
        view.steps.iter().map(|s| (s.title.as_str(), s.mark, s.detail.as_deref())).collect()
    }

    fn shown(task: &Task) -> PluginRunView {
        task.view(&|_| None, false, 0, "zh-Hans")
    }

    #[test]
    fn cancel_is_blocked_by_step() {
        use PluginStep::*;
        let running = Phase::Running { cancelling: false };
        let v = shown(&task(&PluginTask::Install, Packages, running));
        assert_eq!((v.tone, v.title.as_str()), (PluginTone::Running, "正在安装 Redis…"));
        assert_eq!(
            v.detail.as_deref(),
            Some("离开此页或断开连接后，安装仍在主机上继续。软件包管理器运行期间不能取消。")
        );
        assert_eq!(
            marks(&v),
            [
                ("准备", StepMark::Complete, None),
                ("安装系统包", StepMark::Running, None),
                ("运行安装脚本", StepMark::Next, None),
                ("启动服务", StepMark::Next, None),
            ]
        );
        let action = PluginTask::Action { action: "a".into() };
        for (kind, at, reason) in [
            (&PluginTask::Install, Prepare, None),
            (&PluginTask::Install, Packages, Some("软件包管理器运行期间不能取消")),
            (&PluginTask::Install, Install, None),
            (&PluginTask::Install, Services, None),
            (&PluginTask::Update, Update, None),
            (&PluginTask::Update, Switch, Some("切换版本时不能取消")),
            (&PluginTask::Uninstall, StopServices, None),
            (&PluginTask::Uninstall, Uninstall, None),
            (&PluginTask::Uninstall, RemovePackages, Some("软件包管理器运行期间不能取消")),
            (&PluginTask::Uninstall, Remove, Some("移除插件时不能取消")),
            (&action, Action, None),
        ] {
            let v = shown(&task(kind, at, Phase::Running { cancelling: false }));
            assert_eq!(v.buttons.len(), 1);
            assert_eq!(
                (v.buttons[0].command, v.buttons[0].blocked.as_deref()),
                (PluginCommand::Cancel, reason),
                "{at:?}"
            );
            assert_eq!(v.steps.iter().filter(|s| s.mark == StepMark::Running).count(), 1, "{at:?}");
            let v = shown(&task(kind, at, Phase::Running { cancelling: true }));
            assert_eq!(v.buttons[0].blocked.as_deref(), Some("正在取消"));
        }
        let unnumbered = Task {
            run: None,
            ..task(&PluginTask::Install, Prepare, Phase::Running { cancelling: false })
        };
        assert!(shown(&unnumbered).buttons.is_empty(), "a cancel needs the number of the run");
    }

    #[test]
    fn an_ended_task_leads_on() {
        let v = shown(&task(&PluginTask::Install, PluginStep::Services, Phase::Done));
        assert_eq!((v.tone, v.title.as_str(), v.dismissable), (PluginTone::Done, "Redis 已安装。", true));
        assert!(v.steps.iter().all(|s| s.mark == StepMark::Complete) && v.buttons.is_empty());

        let failure = |step| PluginFailure {
            step,
            cause: PluginCause::Interrupted,
        };
        let commands = |v: &PluginRunView| v.buttons.iter().map(|b| (b.command, b.title.clone())).collect::<Vec<_>>();
        let f = failure(PluginStep::Packages);
        let v = shown(&task(&PluginTask::Install, f.step, Phase::Failed(&f)));
        assert_eq!((v.tone, v.steps_title.as_str(), v.dismissable), (PluginTone::Failed, "步骤", false));
        assert_eq!(v.steps[1].mark, StepMark::Failed);
        assert_eq!(
            commands(&v),
            [(PluginCommand::Retry, "重试".into()), (PluginCommand::Uninstall, "卸载…".into())]
        );
        let v = shown(&task(&PluginTask::Update, PluginStep::Update, Phase::Failed(&f)));
        assert_eq!(commands(&v), [(PluginCommand::Retry, "重试".into())]);

        let f = failure(PluginStep::StopServices);
        let (all, some) = (plugin([true; 3]), plugin([false, false, false]));
        let services = ["redis-server.service".to_owned()];
        let uninstall = |plugin| Task {
            plugin: Some(plugin),
            services: &services,
            ..task(&PluginTask::Uninstall, f.step, Phase::Failed(&f))
        };
        let v = shown(&uninstall(&all));
        assert_eq!(v.steps_title, "重试将继续执行");
        assert_eq!(
            marks(&v),
            [
                ("停止服务", StepMark::Failed, Some("redis-server.service")),
                ("运行卸载脚本", StepMark::Next, None),
                ("移除系统包", StepMark::Next, Some("redis-server")),
                ("移除插件", StepMark::Next, Some("同时删除插件数据")),
            ]
        );
        assert_eq!(
            commands(&v),
            [(PluginCommand::Retry, "重试".into()), (PluginCommand::ForceRemove, "强制移除…".into())]
        );
        assert_eq!(shown(&uninstall(&some)).steps.len(), 2);
        let forced = Task {
            forced: true,
            at: PluginStep::Remove,
            phase: Phase::Running { cancelling: false },
            ..uninstall(&some)
        };
        assert_eq!(marks(&shown(&forced)), [("移除插件", StepMark::Running, None)]);

        let v = shown(&task(&PluginTask::Install, PluginStep::Install, Phase::Lost));
        assert_eq!(v.tone, PluginTone::Failed);
        assert_eq!(commands(&v), [(PluginCommand::Refresh, "刷新".into())]);
        assert!(v.steps.iter().all(|s| matches!(s.mark, StepMark::Complete | StepMark::Next)));
    }

    #[test]
    fn every_language_has_every_text() {
        for lang in LANGUAGES {
            for kind in [
                PluginTask::Install,
                PluginTask::Update,
                PluginTask::Uninstall,
                PluginTask::Action { action: "a".into() },
            ] {
                for phase in [
                    Phase::Running { cancelling: false },
                    Phase::Running { cancelling: true },
                    Phase::Lost,
                    Phase::Done,
                ] {
                    let v = task(&kind, PluginStep::Packages, phase).view(&|_| None, false, 0, lang);
                    for text in [Some(&v.title), v.detail.as_ref(), Some(&v.steps_title)].into_iter().flatten() {
                        assert!(!text.is_empty() && !text.contains("plugin-") && !text.contains('{'), "{lang}: {text}");
                    }
                    assert!(v.title.contains("Redis") || v.tone == PluginTone::Failed, "{lang}: {}", v.title);
                }
            }
        }
    }
}
