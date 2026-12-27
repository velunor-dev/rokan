//! Command bar delivery and encrypted history. Reject control characters before dispatch: without
//! bracketed paste one can act as Return, so a quick command that has them and would only be filled
//! in goes to the command bar, unless no terminal would take it, which keeps the draft there. Without
//! a focused session nothing is sent, even while input is shared. A leading space opts out of
//! history. Keep plaintext out of logs and errors. For recorded lines, register `Busy` before
//! checking shutdown and sending. A failed history write must never cause a resend.
//!
//! Serialize vault operations through publication. Publish reads and recordings only in
//! their original unlocked generation. Clearing must work even if entries cannot decrypt.

use crate::app::{AppError, Core, ModelId, app_error, failed};
use crate::backend::BResult;
use crate::backend::BackendError;
use crate::errors::error_text;
use crate::hosts::{SearchKind, SearchResult};
use crate::i18n::{self, Arg, Text};
use crate::sessions::Sessions;
use crate::settings::{QuickClick, QuickCommand};
use crate::text::TextQuery;
use rokan_core::commands::Command;
use rokan_core::vault::open::VaultError;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

const RECORDED: usize = 4096;
const SEARCH: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CommandEntry {
    pub id: String,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CommandsSnapshot {
    pub entries: Vec<CommandEntry>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BarLine {
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub text: String,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub draft: String,
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub position: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CommandDelivery {
    pub sent: bool,
    pub to_bar: bool,
    pub message: Option<String>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Commands {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    sessions: Arc<Sessions>,
    turn: AsyncMutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    entries: Vec<Command>,
    error: Option<Text>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Commands {
    pub fn state(&self) -> CommandsSnapshot {
        let lang = i18n::current();
        let state = self.inner.lock();
        CommandsSnapshot {
            entries: state
                .entries
                .iter()
                .map(|command| CommandEntry {
                    id: command.id.to_string(),
                    line: command.line.clone(),
                })
                .collect(),
            error: state.error.as_ref().map(|text| text.render(&lang)),
        }
    }

    pub async fn reload(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.reload().await.map_err(|e| failed(&e)) }).await
    }

    pub fn recall(&self, line: BarLine, older: bool) -> Option<BarLine> {
        let state = self.inner.lock();
        let at = line.position.map(|i| i as usize);
        let next = if older {
            state.entries.len().checked_sub(1).map(|last| at.map_or(0, |i| i + 1).min(last))
        } else {
            at.and_then(|i| i.min(state.entries.len()).checked_sub(1))
        };
        if next == at {
            return None;
        }
        let draft = if at.is_none() { line.text } else { line.draft };
        Some(match next {
            Some(i) => BarLine {
                text: state.entries[i].line.clone(),
                draft,
                position: Some(i as u32),
            },
            None => BarLine {
                text: draft,
                ..BarLine::default()
            },
        })
    }

    pub fn send(&self, session: Option<String>, line: String, click: QuickClick) -> CommandDelivery {
        let execute = click == QuickClick::Execute;
        let control = line.contains(char::is_control);
        let recorded = execute && !control && !line.trim().is_empty() && !line.starts_with(' ') && line.len() <= RECORDED;
        let working = recorded.then(|| self.inner.core.busy.start());
        let (sent, targets) = match &session {
            Some(session) if working.is_none() || self.inner.core.admit().is_ok() => self.inner.sessions.send_command(session, |terminal| {
                !control && if execute { terminal.line(&line) } else { terminal.paste(&line) }
            }),
            _ => (0, 0),
        };
        let to_bar = control && !execute && targets > 0;
        let message = if to_bar {
            None
        } else if control && execute && session.is_some() {
            Some(Text::new("command-control-characters"))
        } else if sent == 0 {
            Some(Text::new("ui-command-none-sent"))
        } else {
            (sent < targets).then(|| Text::new("ui-command-sent-partial").arg("n", Arg::Num(sent as i64)))
        };
        if let Some(working) = working.filter(|_| sent > 0) {
            let inner = self.inner.clone();
            drop(self.inner.core.spawn(async move {
                let _working = working;
                inner.record(line).await;
            }));
        }
        CommandDelivery {
            sent: sent > 0,
            to_bar,
            message: message.map(|text| text.render(&i18n::current())),
        }
    }

    pub async fn delete(&self, id: String) -> Result<(), AppError> {
        let id = Uuid::parse_str(&id).map_err(|_| app_error(&Text::new("command-not-found")))?;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.delete(id).await.map_err(|e| failed(&e)) }).await
    }

    pub async fn clear(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.clear().await.map_err(|e| failed(&e)) }).await
    }
}

impl Commands {
    pub(crate) fn search(&self, query: String) -> Vec<SearchResult> {
        let query = query.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let matcher = TextQuery::new(query);
        let detail = Text::new("search-command-detail").render(&i18n::current());
        let core = &self.inner.core;
        let all = || {
            let plugins = core.settings.plugin_groups().into_iter().flat_map(|group| group.items);
            core.settings.quick_commands().into_iter().chain(plugins).collect()
        };
        let quick: Vec<QuickCommand> = core.snapshot(all, Vec::clear);
        let quick = quick
            .into_iter()
            .filter(|item| item.matches(&matcher))
            .take(SEARCH)
            .map(|item| (SearchKind::QuickCommand, item.id, item.command, item.name));
        let state = self.inner.lock();
        let history = state
            .entries
            .iter()
            .filter(|command| matcher.matches(&command.line))
            .take(SEARCH)
            .map(|command| (SearchKind::Command, command.id.to_string(), command.line.clone(), detail.clone()));
        quick
            .chain(history)
            .map(|(kind, id, name, detail)| SearchResult {
                kind,
                id,
                name,
                detail,
                current: false,
                connected: false,
                latency: None,
                last_used: String::new(),
                size: String::new(),
            })
            .collect()
    }

    pub(crate) fn forget(&self) {
        self.inner.edit(|state| *state = State::default());
    }

    pub(crate) fn new(core: Arc<Core>, sessions: Arc<Sessions>) -> Commands {
        Commands {
            inner: Arc::new(Inner {
                core,
                sessions,
                turn: AsyncMutex::new(()),
                state: Mutex::new(State::default()),
            }),
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn edit(&self, edit: impl FnOnce(&mut State)) {
        edit(&mut self.lock());
        self.core.notify(ModelId::Commands);
    }

    fn land(&self, at: Option<u64>, loaded: BResult<Vec<Command>>) -> BResult<()> {
        let landed = {
            let mut state = self.lock();
            if at.is_none() || self.core.unlocked() != at {
                return Err(BackendError::Vault(VaultError::Locked));
            }
            match loaded {
                Ok(entries) => {
                    state.entries = entries;
                    state.error = None;
                    Ok(())
                }
                Err(e) => {
                    state.error = Some(error_text(&e));
                    Err(e)
                }
            }
        };
        self.core.notify(ModelId::Commands);
        landed
    }

    async fn reload(&self) -> BResult<()> {
        let _turn = self.turn.lock().await;
        let at = self.core.unlocked();
        let loaded = self.core.backend.commands().await;
        self.land(at, loaded)
    }

    async fn record(&self, line: String) {
        let _turn = self.turn.lock().await;
        let at = self.core.unlocked();
        let written = self.core.backend.record_command(line).await;
        let _ = self.land(at, written);
    }

    async fn delete(&self, id: Uuid) -> BResult<()> {
        let _turn = self.turn.lock().await;
        self.core.backend.delete_command(id).await?;
        self.edit(|state| state.entries.retain(|command| command.id != id));
        Ok(())
    }

    async fn clear(&self) -> BResult<()> {
        let _turn = self.turn.lock().await;
        self.core.backend.clear_commands().await?;
        self.edit(|state| {
            state.entries.clear();
            state.error = None;
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mock::{MockBackend, MockScenario, method};
    use crate::backend::{Backend, BackendError};
    use crate::testing::start;

    type Env = crate::testing::Env<Fixture>;

    struct Fixture {
        commands: Arc<Commands>,
        a: String,
    }

    async fn env() -> Env {
        let mock = MockBackend::new(MockScenario::Populated { connections: 1, groups: 0 });
        let (app, rec) = start(mock.clone(), "en-US").await;
        app.hosts().reload().await.unwrap();
        let connection = mock.connections().await.unwrap()[0].id;
        let a = app.sessions().connect(connection.to_string());
        let env = Env {
            fixture: Fixture { commands: app.commands(), a },
            app,
            mock,
            rec,
        };
        env.settle().await;
        env.sent();
        env
    }

    impl Env {
        fn sent(&self) -> Vec<u8> {
            let terminal = self.app.sessions().terminal(&self.a).unwrap();
            self.mock.take_outbound(self.a.parse().unwrap(), &terminal)
        }

        fn send(&self, line: &str) -> bool {
            self.commands.send(Some(self.a.clone()), line.into(), QuickClick::Execute).sent
        }

        fn lines(&self) -> Vec<String> {
            self.commands.state().entries.into_iter().map(|entry| entry.line).collect()
        }

        fn records(&self) -> usize {
            self.calls(method::RECORD_COMMAND)
        }

        fn calls(&self, op: &str) -> usize {
            self.mock.calls().iter().filter(|call| *call == op).count()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn history_deduplicates_lines_and_searches_alongside_quick_commands() {
        let env = env().await;
        assert!(env.send("df -h"));
        assert!(env.send("uptime"));
        assert!(env.send("df -h"));
        env.settle().await;
        assert_eq!(env.lines(), ["df -h", "uptime"]);
        assert_eq!(env.commands.state().error, None);
        assert!(env.rec.changed().contains(&ModelId::Commands));
        env.commands.clear().await.unwrap();
        for line in ["Docker ps", "df -h", "docker logs web"] {
            env.send(line);
        }
        for n in 0..12 {
            env.send(&format!("echo {n}"));
        }
        env.settle().await;
        let found = env.commands.search("docker".into());
        assert_eq!(found.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["docker logs web", "Docker ps"]);
        assert!(found.iter().all(|r| r.kind == SearchKind::Command));
        assert!(found.iter().all(|r| r.detail == "Command history"));
        env.app
            .settings()
            .save_quick_command(None, "Running".into(), "docker ps".into(), "tools".into(), QuickClick::Execute)
            .await
            .unwrap();
        let combined = env.commands.search("docker".into());
        assert_eq!(combined[0].kind, SearchKind::QuickCommand);
        assert_eq!(combined[0].name, "docker ps");
        assert_eq!(&combined[1..], &found);
        assert_eq!(env.commands.search("RUNNING".into()), combined[..1]);
        assert_eq!(env.commands.search("echo".into()).len(), 10);
        assert!(env.commands.search("  ".into()).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_delivery_says_what_became_of_the_line() {
        use QuickClick::{Execute, Fill};
        let env = env().await;
        let sessions = env.app.sessions();
        let a = Some(env.a.clone());
        let nobody = Some("No connected terminal to send to");
        let control = Some("A command-bar line cannot contain line breaks or control characters.");
        let check = |session: &Option<String>, line: &str, click, sent, to_bar, message: Option<&str>| {
            let expected = CommandDelivery {
                sent,
                to_bar,
                message: message.map(str::to_owned),
            };
            assert_eq!(env.commands.send(session.clone(), line.into(), click), expected, "{line:?} {click:?}");
        };
        for (session, refusal) in [(None, nobody), (Some("no-such".into()), control)] {
            for (line, click, message) in [
                ("ls", Execute, nobody),
                ("ls", Fill, nobody),
                ("a\nb", Fill, nobody),
                ("a\nb", Execute, refusal),
            ] {
                check(&session, line, click, false, false, message);
            }
        }
        for line in ["a\nb", "x\u{7}", "a\tb"] {
            check(&a, line, Execute, false, false, control);
            check(&a, line, Fill, false, true, None);
        }
        assert!(env.sent().is_empty());
        check(&a, "e\u{ad}\u{200d}", Fill, true, false, None);
        assert_eq!(env.sent(), "e\u{ad}\u{200d}".as_bytes());
        env.settle().await;
        assert_eq!(env.records(), 0);

        let b = sessions.duplicate(env.a.clone()).unwrap();
        env.settle().await;
        let targets = sessions.state().sessions.into_iter().map(|s| (s.id.clone(), s.sync_target()));
        assert!(sessions.set_sync_targets(targets.collect()));
        for (line, click) in [("ls", Execute), ("ls", Fill), ("a\nb", Execute), ("a\nb", Fill)] {
            check(&None, line, click, false, false, nobody);
        }
        check(&a, "all", Execute, true, false, None);
        sessions.terminal(&b).unwrap().close();
        check(&a, "some", Execute, true, false, Some("Only 1 terminal took the line"));
        for session in sessions.state().sessions {
            sessions.set_receiving(session.id.clone(), session.sync_target(), false);
        }
        check(&a, "a\nb", Fill, false, false, nobody);
    }

    #[tokio::test(start_paused = true)]
    async fn walking_the_history_keeps_the_draft_and_edits() {
        let env = env().await;
        let line = |text: &str| BarLine {
            text: text.into(),
            ..BarLine::default()
        };
        assert_eq!(env.commands.recall(line("draft"), true), None);
        for text in ["a", "b", "c"] {
            env.send(text);
        }
        env.settle().await;
        let mut bar = line("draft");
        assert_eq!(env.commands.recall(bar.clone(), false), None);
        for (older, text) in [
            (true, "c"),
            (true, "b"),
            (true, "a"),
            (false, "b"),
            (false, "c"),
            (false, "draft"),
            (true, "c"),
            (true, "b"),
        ] {
            bar = env.commands.recall(bar, older).unwrap();
            assert_eq!(bar.text, text);
        }
        bar.text = "b -l".into();
        bar = env.commands.recall(bar, true).unwrap();
        bar.text = "a -l".into();
        assert_eq!(env.commands.recall(bar.clone(), true), None, "an edited last line stays");
        env.commands.clear().await.unwrap();
        assert_eq!(env.commands.recall(bar, false), Some(line("draft")));
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_history_write_is_reported_and_the_line_is_not_resent() {
        let env = env().await;
        env.mock.fail_next(method::RECORD_COMMAND, BackendError::Unavailable);
        assert!(env.send("ls"));
        env.settle().await;
        assert_eq!(env.sent(), b"ls\r");
        assert!(env.lines().is_empty());
        assert!(env.commands.state().error.is_some());

        assert!(env.send("ls"));
        env.settle().await;
        assert_eq!(env.lines(), ["ls"]);
        assert_eq!(env.commands.state().error, None);
    }

    #[tokio::test(start_paused = true)]
    async fn deleting_and_clearing_then_recording_only_plain_lines() {
        let env = env().await;
        for line in ["one", "two", "three"] {
            env.send(line);
        }
        env.settle().await;
        let second = env.commands.state().entries[1].id.clone();
        env.commands.delete(second).await.unwrap();
        assert_eq!(env.lines(), ["three", "one"]);
        env.commands.clear().await.unwrap();
        assert!(env.lines().is_empty());
        assert!(env.commands.delete("not-a-uuid".into()).await.is_err());

        let (long, limit) = ("a".repeat(4097), "b".repeat(4096));
        for line in ["", "   ", " secret", &long, &limit] {
            assert!(env.send(line), "{line:.8}");
        }
        env.settle().await;
        assert_eq!(env.lines(), [limit], "after clearing history");
    }

    #[tokio::test(start_paused = true)]
    async fn overlapping_history_writes_all_land() {
        let env = env().await;
        let gate = env.mock.gate(method::RECORD_COMMAND, 1);
        assert!(env.send("a"));
        gate.entered().await;
        assert!(env.send("b"));
        let reload = tokio::spawn({
            let commands = env.commands.clone();
            async move { commands.reload().await }
        });
        tokio::task::yield_now().await;
        gate.release();
        reload.await.unwrap().unwrap();
        env.settle().await;
        assert_eq!(env.lines(), ["b", "a"]);
        let held: Vec<String> = env.mock.commands().await.unwrap().into_iter().map(|c| c.line).collect();
        assert_eq!(env.lines(), held);
    }

    #[tokio::test(start_paused = true)]
    async fn clearing_history_does_not_need_a_successful_read() {
        for case in ["read fails", "clear directly"] {
            let env = env().await;
            if case == "clear directly" {
                env.send("uptime");
                env.send("df -h");
                env.settle().await;
                assert_eq!(env.lines(), ["df -h", "uptime"]);
            }
            env.mock.fail_next(method::COMMANDS, BackendError::Unavailable);
            if case == "read fails" {
                assert!(env.commands.reload().await.is_err());
                assert!(env.commands.state().error.is_some());
            }
            let reads = env.calls(method::COMMANDS);
            assert_eq!(env.commands.clear().await, Ok(()));
            assert!(env.lines().is_empty());
            assert_eq!(env.commands.state().error, None);
            assert!(env.commands.search("df".into()).is_empty());
            assert_eq!(env.calls(method::COMMANDS), reads, "{case}");
        }
    }
}
