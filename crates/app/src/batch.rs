//! Each host owns one exec channel. Dropping a run's stop senders cancels outstanding work.
//! Retain only previews in UI snapshots. Full output is read on expansion or copy and never persisted.
//! A run notifies its model twice a second until its last host ends, for the seconds and first lines that change
//! without an event. A request names the hosts that still exist, and the dialog that asks shows exactly those.

use crate::app::{AppError, Core, ModelId, app_error, locked};
use crate::errors::error_text;
use crate::hosts::Hosts;
use crate::i18n::{self, Arg, Text};
use rokan_core::ssh::{CommandCapture, CommandEnd};
use std::collections::{HashSet, VecDeque};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use uuid::Uuid;

const TICK: Duration = Duration::from_millis(500);
const PREVIEW: usize = 5;

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BatchHop {
    pub id: String,
    pub revision: u64,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BatchTarget {
    pub route: Vec<BatchHop>,
    pub id: String,
    pub name: String,
    pub address: String,
    pub user: String,
    pub group: Option<String>,
    pub connected: bool,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BatchRequest {
    pub targets: Vec<BatchTarget>,
    pub command: String,
    pub timed_out: Vec<String>,
}

impl BatchRequest {
    fn checked(self) -> Result<Self, AppError> {
        if self.targets.is_empty() || self.command.trim().is_empty() || self.command.contains('\0') {
            return Err(invalid());
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BatchStatus {
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Stopped,
}

#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BatchRow {
    pub target: BatchTarget,
    pub status: BatchStatus,
    pub failed: bool,
    pub state: String,
    pub exit_code: Option<u32>,
    pub elapsed: String,
    pub preview: String,
    pub truncated: bool,
}

#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BatchRun {
    pub id: u64,
    pub command: String,
    pub summary: String,
    pub rows: Vec<BatchRow>,
}

#[derive(PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BatchOutput {
    pub text: String,
    pub toggle: Option<String>,
}

struct Job {
    target: BatchTarget,
    capture: CommandCapture,
    stop: watch::Sender<bool>,
    started: Instant,
    elapsed: Option<u64>,
    status: BatchStatus,
    code: Option<u32>,
    error: Option<Text>,
}

struct Run {
    id: u64,
    command: String,
    jobs: Vec<Job>,
}

#[derive(Default)]
struct State {
    next: u64,
    runs: VecDeque<Run>,
}

impl Job {
    fn failed(&self) -> bool {
        matches!(self.status, BatchStatus::Failed | BatchStatus::TimedOut)
    }

    fn state(&self, lang: &str) -> String {
        if let Some(code) = self.code {
            return Text::new("ui-batch-code").arg("code", Arg::Str(code.to_string())).render(lang);
        }
        let state = match self.status {
            BatchStatus::Running => "ui-batch-running",
            BatchStatus::TimedOut => "ui-batch-timeout",
            BatchStatus::Stopped => "ui-batch-stopped",
            BatchStatus::Succeeded | BatchStatus::Failed => "ui-failed",
        };
        Text::new(state).render(lang)
    }

    fn row(&self, lang: &str) -> BatchRow {
        let elapsed = self.elapsed.unwrap_or_else(|| self.started.elapsed().as_millis() as u64);
        let seconds = crate::format::decimal(format!("{:.1}", elapsed as f64 / 1000.), lang);
        BatchRow {
            target: self.target.clone(),
            status: self.status,
            failed: self.failed(),
            state: self.state(lang),
            exit_code: self.code,
            elapsed: Text::new("ui-batch-time").arg("seconds", Arg::Str(seconds)).render(lang),
            preview: self.error.as_ref().map_or_else(|| self.capture.preview(), |error| error.render(lang)),
            truncated: self.capture.truncated(),
        }
    }

    fn output(&self, lang: &str) -> String {
        let truncated = self.capture.truncated().then(|| Text::new("ui-batch-truncated").render(lang));
        [self.error.as_ref().map(|error| error.render(lang)), Some(self.capture.text()), truncated]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Run {
    fn running(&self) -> bool {
        self.jobs.iter().any(|job| job.status == BatchStatus::Running)
    }

    fn summary(&self, lang: &str) -> String {
        let count = |counted: fn(&Job) -> bool| Arg::Str(self.jobs.iter().filter(|job| counted(job)).count().to_string());
        Text::new("ui-batch-summary")
            .arg("count", count(|_| true))
            .arg("ok", count(|job| job.status == BatchStatus::Succeeded))
            .arg("failed", count(Job::failed))
            .arg("active", count(|job| job.status == BatchStatus::Running))
            .render(lang)
    }
}

impl State {
    fn run(&self, id: u64) -> Option<&Run> {
        self.runs.iter().find(|run| run.id == id)
    }

    fn job(&self, run: u64, host: &str) -> Option<&Job> {
        self.run(run)?.jobs.iter().find(|job| job.target.id == host)
    }
}

fn invalid() -> AppError {
    app_error(&Text::new("batch-invalid"))
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Batches {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    state: Arc<Mutex<State>>,
}

impl Batches {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>) -> Self {
        Self {
            core,
            hosts,
            state: Arc::default(),
        }
    }

    pub(crate) fn running(&self) -> u32 {
        self.state.lock().unwrap().runs.iter().filter(|run| run.running()).count() as u32
    }

    pub(crate) fn clear(&self) {
        let mut history = self.state.lock().unwrap();
        if history.runs.is_empty() {
            return;
        }
        history.runs.clear();
        drop(history);
        self.core.notify(ModelId::Batch);
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Batches {
    pub fn ready(&self, hosts: u32, command: String) -> bool {
        hosts > 0 && !command.trim().is_empty() && self.running() == 0
    }

    pub fn request(&self, hosts: Vec<String>, command: String) -> Result<BatchRequest, AppError> {
        BatchRequest {
            targets: self.hosts.batch_targets(Some(&hosts.into_iter().collect())),
            command,
            timed_out: Vec::new(),
        }
        .checked()
    }

    pub fn retry(&self, run: u64) -> Result<BatchRequest, AppError> {
        let (command, failed, timed_out) = {
            let state = self.state.lock().unwrap();
            let run = state.run(run).ok_or_else(invalid)?;
            let ids = |again: fn(&Job) -> bool| run.jobs.iter().filter(|job| again(job)).map(|job| job.target.id.clone()).collect();
            (run.command.clone(), ids(Job::failed), ids(|job| job.status == BatchStatus::TimedOut))
        };
        self.request(failed, command).map(|request| BatchRequest { timed_out, ..request })
    }

    pub fn start(&self, request: BatchRequest) -> Result<u64, AppError> {
        self.core.admit_unlocked()?;
        let BatchRequest { targets, command, .. } = request.checked()?;
        let mut seen = HashSet::new();
        let mut pending = Vec::new();
        let mut jobs = Vec::new();
        for target in targets {
            let id = Uuid::parse_str(&target.id).map_err(|_| invalid())?;
            if !seen.insert(id) {
                return Err(invalid());
            }
            let route = self.hosts.confirmed_route(id, &target).ok_or_else(invalid)?;
            let (stop, stopped) = watch::channel(false);
            let capture = CommandCapture::default();
            pending.push((id, route, capture.clone(), stopped));
            jobs.push(Job {
                target,
                capture,
                stop,
                started: Instant::now(),
                elapsed: None,
                status: BatchStatus::Running,
                code: None,
                error: None,
            });
        }
        let run = self
            .core
            .while_unlocked(|| {
                let mut state = self.state.lock().unwrap();
                if state.runs.len() == 20 {
                    let old = state
                        .runs
                        .iter()
                        .rposition(|run| !run.running())
                        .ok_or_else(|| app_error(&Text::new("batch-busy")))?;
                    state.runs.remove(old);
                }
                state.next += 1;
                let id = state.next;
                state.runs.push_front(Run {
                    id,
                    command: command.clone(),
                    jobs,
                });
                Ok(id)
            })
            .ok_or_else(locked)??;
        let jobs = pending.into_iter().enumerate().map(|(index, (id, route, capture, stopped))| {
            let (core, state, command) = (self.core.clone(), self.state.clone(), command.clone());
            self.core.spawn(async move {
                let result = core.backend.run_command(id, route, command, capture, stopped).await;
                let mut history = state.lock().unwrap();
                let Some(entry) = history.runs.iter_mut().find(|entry| entry.id == run) else {
                    return;
                };
                let job = &mut entry.jobs[index];
                job.elapsed = Some(job.started.elapsed().as_millis() as u64);
                job.status = match result {
                    Ok(CommandEnd::Exited(code)) => {
                        job.code = code;
                        if code.is_none() {
                            job.error = Some(Text::new("batch-no-code"));
                        }
                        if code == Some(0) { BatchStatus::Succeeded } else { BatchStatus::Failed }
                    }
                    Ok(CommandEnd::Stopped) => BatchStatus::Stopped,
                    Ok(CommandEnd::TimedOut) => BatchStatus::TimedOut,
                    Err(error) => {
                        job.error = Some(match error {
                            crate::backend::BackendError::Manager(rokan_core::ssh::ManagerError::Profile(
                                rokan_core::connections::ConnectionError::RouteChanged,
                            )) => Text::new("batch-invalid"),
                            _ => error_text(&error),
                        });
                        BatchStatus::Failed
                    }
                };
                drop(history);
                core.notify(ModelId::Batch);
            })
        });
        let (core, jobs) = (self.core.clone(), jobs.collect::<Vec<_>>());
        self.core.spawn(async move {
            let mut ended = pin!(async {
                for job in jobs {
                    let _ = job.await;
                }
            });
            loop {
                tokio::select! {
                    () = &mut ended => return,
                    () = tokio::time::sleep(TICK) => core.notify_only(ModelId::Batch),
                }
            }
        });
        self.core.notify(ModelId::Batch);
        Ok(run)
    }

    pub fn stop(&self, run: u64, host: String) {
        if let Some(job) = self.state.lock().unwrap().job(run, &host) {
            job.stop.send_replace(true);
        }
    }

    pub fn output(&self, run: u64, host: String, full: bool) -> BatchOutput {
        let lang = i18n::current();
        let read = || self.state.lock().unwrap().job(run, &host).map(|job| job.output(&lang)).unwrap_or_default();
        let text = self.core.snapshot(read, String::clear);
        let lines = text.lines().count();
        let toggle = if full {
            Text::new("ui-batch-collapse")
        } else {
            Text::new("ui-batch-show").arg("count", Arg::Str(lines.to_string()))
        };
        BatchOutput {
            toggle: (lines > PREVIEW).then(|| toggle.render(&lang)),
            text: if full {
                text
            } else {
                text.lines().take(PREVIEW).collect::<Vec<_>>().join("\n")
            },
        }
    }

    pub fn transcript(&self, run: u64) -> String {
        let lang = i18n::current();
        let entry = |job: &Job| format!("{} · {}\n{}", job.target.name, job.state(&lang), job.output(&lang));
        let read = || {
            let state = self.state.lock().unwrap();
            let jobs = state.run(run).into_iter().flat_map(|run| &run.jobs);
            jobs.map(entry).collect::<Vec<_>>().join("\n\n")
        };
        self.core.snapshot(read, String::clear)
    }

    pub fn runs(&self) -> Vec<BatchRun> {
        let lang = i18n::current();
        let view = |run: &Run| BatchRun {
            id: run.id,
            command: run.command.clone(),
            summary: run.summary(&lang),
            rows: run.jobs.iter().map(|job| job.row(&lang)).collect(),
        };
        self.core.snapshot(|| self.state.lock().unwrap().runs.iter().map(view).collect(), Vec::clear)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::backend::Backend as _;
    use crate::backend::mock::{MockBackend, MockScenario, SHOWCASE_HOSTS};
    use crate::testing::{Recorder, make, settle, until};

    async fn showcase() -> (Arc<App>, Arc<MockBackend>, Arc<Recorder>) {
        let made = make(MockScenario::Showcase).await;
        made.0.hosts().reload().await.unwrap();
        made
    }

    fn hosts(picked: &[usize]) -> Vec<String> {
        picked.iter().map(|&n| SHOWCASE_HOSTS[n].to_string()).collect()
    }

    #[tokio::test]
    async fn batch_rejects_changed_jump_and_tracks_busy() {
        let (app, mock, _) = showcase().await;
        let batches = app.batches();
        let stale = batches.request(hosts(&[3]), "example".into()).unwrap();
        mock.set_incomplete_pin_route(SHOWCASE_HOSTS[3], SHOWCASE_HOSTS[1]);
        app.hosts().reload().await.unwrap();
        assert!(batches.start(stale).is_err());
        let run = batches.start(batches.request(hosts(&[4]), "sudo apt update".into()).unwrap()).unwrap();
        assert!(app.tray().state().busy);
        let crate::tray::QuitStep::Ask(text) = app.tray().request_relaunch() else {
            panic!("expected a batch warning")
        };
        assert!(text.message.ends_with("\nRunning batch jobs: 1. Remote commands may keep running."));
        app.tray().answer_quit(false);
        batches.stop(run, SHOWCASE_HOSTS[4].to_string());
        settle(&app).await;
        assert!(!app.tray().state().busy);
    }

    #[tokio::test]
    async fn batch_history_is_bounded_and_rejects_stale_targets() {
        let (app, _, _) = showcase().await;
        let batches = app.batches();
        let mut request = batches.request(hosts(&[0]), "example".into()).unwrap();
        for n in 0..21 {
            request.command = format!("example {n}");
            batches.start(request.clone()).unwrap();
            settle(&app).await;
        }
        let runs = batches.runs();
        assert_eq!(runs.len(), 20);
        assert_eq!(runs[0].command, "example 20");
        assert_eq!(runs[19].command, "example 1");
        assert_eq!(batches.output(runs[0].id, hosts(&[0]).remove(0), false).text, "OK");
        request.targets.push(request.targets[0].clone());
        assert!(batches.start(request.clone()).is_err());
        request.targets.remove(0);
        request.targets[0].address.push('x');
        assert!(batches.start(request).is_err());
        batches.clear();
        assert!(batches.runs().is_empty());
    }

    #[tokio::test]
    async fn only_a_command_for_hosts_that_exist_is_asked_about() {
        let (app, mock, _) = showcase().await;
        let batches = app.batches();
        let mut asked = batches.request(hosts(&[0]), "uptime".into()).unwrap();
        for command in ["", " \n", "a\0b"] {
            assert!(batches.request(hosts(&[0]), command.into()).is_err(), "{command:?}");
            asked.command = command.into();
            assert!(batches.start(asked.clone()).is_err(), "{command:?}");
        }
        assert!(batches.request(Vec::new(), "uptime".into()).is_err());
        (asked.targets, asked.command) = (Vec::new(), "uptime".into());
        assert!(batches.start(asked).is_err());
        assert!(batches.ready(1, "uptime".into()));
        assert!(!batches.ready(0, "uptime".into()) && !batches.ready(1, " \n".into()));
        let run = batches.start(batches.request(hosts(&[2, 4]), "sudo apt update".into()).unwrap()).unwrap();
        assert!(!batches.ready(1, "uptime".into()));
        batches.stop(run, SHOWCASE_HOSTS[4].to_string());
        settle(&app).await;
        assert!(batches.ready(1, "uptime".into()));

        mock.delete_connection(SHOWCASE_HOSTS[2]).await.unwrap();
        app.hosts().reload().await.unwrap();
        assert!(batches.retry(run).is_err() && batches.retry(run + 1).is_err());
        let left = batches.request(hosts(&[0, 2]), "uptime".into()).unwrap().targets;
        assert_eq!(left.into_iter().map(|target| target.id).collect::<Vec<_>>(), hosts(&[0]));
    }

    #[tokio::test]
    async fn batch_reports_each_exit_and_stops_only_the_chosen_host() {
        let (app, _, _) = showcase().await;
        let batches = app.batches();
        let request = batches.request(hosts(&[0, 2, 4]), "sudo apt update".into()).unwrap();
        let run = batches.start(request).unwrap();
        until("partial batch", || batches.runs()[0].rows.iter().any(|row| row.exit_code == Some(100))).await;
        batches.stop(run, SHOWCASE_HOSTS[4].to_string());
        settle(&app).await;
        let shown = batches.runs().remove(0);
        let row = |n: usize| shown.rows.iter().find(|row| row.target.id == SHOWCASE_HOSTS[n].to_string()).unwrap();
        assert_eq!(
            [0, 2, 4].map(|n| row(n).status),
            [BatchStatus::Succeeded, BatchStatus::Failed, BatchStatus::Stopped]
        );
        assert_eq!([0, 2, 4].map(|n| row(n).failed), [false, true, false]);
        let states = ["Exit 0", "Exit 100", "Stopped (may still be running remotely)"];
        assert_eq!([0, 2, 4].map(|n| row(n).state.as_str()), states);
        assert_eq!(shown.summary, "On 3 hosts · 1 succeeded · 1 failed · 0 running");
        assert!(row(0).elapsed.ends_with(" s"));

        let output = |full| batches.output(run, SHOWCASE_HOSTS[2].to_string(), full);
        let (short, full) = (output(false), output(true));
        assert_eq!((short.text.lines().count(), full.text.lines().count()), (5, 8));
        assert!(full.text.starts_with(&short.text) && short.text.starts_with(&row(2).preview));
        assert_eq!(short.toggle.as_deref(), Some("Show all (8 lines)"));
        assert_eq!(full.toggle.as_deref(), Some("Show first five lines"));
        let entry = format!("{} · Exit 100\n{}", row(2).target.name, full.text);
        assert!(batches.transcript(run).split("\n\n").any(|text| text == entry));
        assert_eq!(
            batches.output(run + 1, String::new(), false),
            BatchOutput {
                text: String::new(),
                toggle: None
            }
        );
    }

    #[tokio::test]
    async fn output_joins_the_reason_the_text_and_the_limit() {
        let (app, _, _) = showcase().await;
        let batches = app.batches();
        let run = batches.start(batches.request(hosts(&[0]), "example".into()).unwrap()).unwrap();
        settle(&app).await;
        let change = |change: &dyn Fn(&mut Job)| change(&mut batches.state.lock().unwrap().runs[0].jobs[0]);
        let output = || batches.output(run, SHOWCASE_HOSTS[0].to_string(), false);
        change(&|job| job.capture.append(b"\n2\n3\n4\n5\n"));
        assert_eq!(
            output(),
            BatchOutput {
                text: "OK\n2\n3\n4\n5".into(),
                toggle: None
            }
        );
        change(&|job| {
            job.error = Some(Text::new("batch-no-code"));
            job.capture = CommandCapture::default();
            job.capture.append(&vec![b'x'; 1024 * 1024 + 1]);
        });
        let row = batches.runs().remove(0).rows.remove(0);
        let text = output().text;
        assert!(text.starts_with(&format!("{}\nxxx", row.preview)) && text.ends_with("xxx\nOutput truncated at 1 MB"));
        assert_eq!(row.preview, "The server closed the channel without an exit status.");
        assert!(row.truncated);
    }

    #[tokio::test]
    async fn a_run_notifies_until_it_ends_and_offers_its_failed_hosts_again() {
        let (app, mock, rec) = showcase().await;
        let batches = app.batches();
        tokio::time::pause();
        let run = batches.start(batches.request(hosts(&[0, 2, 4]), "sudo apt update".into()).unwrap()).unwrap();
        tokio::time::sleep(TICK).await;
        let count = || rec.changed().iter().filter(|&&model| model == ModelId::Batch).count();
        let before = count();
        tokio::time::sleep(TICK * 4).await;
        assert!(count() >= before + 3);
        tokio::time::sleep(Duration::from_secs(60)).await;
        let ended = count();
        tokio::time::sleep(TICK * 4).await;
        assert_eq!(count(), ended);

        let again = batches.retry(run).unwrap();
        let mut targets: Vec<_> = again.targets.iter().map(|target| target.id.clone()).collect();
        targets.sort();
        assert_eq!(targets, hosts(&[2, 4]));
        assert_eq!((again.timed_out, again.command.as_str()), (hosts(&[4]), "sudo apt update"));
        let rows = batches.runs().remove(0).rows;
        let late = rows.iter().find(|row| row.status == BatchStatus::TimedOut).unwrap();
        assert_eq!(late.state, "Timed out (may still be running remotely)");

        mock.delete_connection(SHOWCASE_HOSTS[2]).await.unwrap();
        app.hosts().reload().await.unwrap();
        let left = batches.retry(run).unwrap().targets;
        assert_eq!(left.into_iter().map(|target| target.id).collect::<Vec<_>>(), hosts(&[4]));
    }
}
