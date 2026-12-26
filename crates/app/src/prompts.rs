//! Interactive prompts and server banners. A dial can serve several tabs and ask about a
//! jump host. Tie cancellation to the request future. Keep `Hosts` and `Core` weak to avoid
//! a cycle through the backend. Post tracked notices so core callbacks never call the view.
//!
//! Retire trial aliases under the queue lock to reject late prompts from asynchronous aborts.
//! Check lock and shutdown there too. Match the front ID, kind and keyboard field count before
//! consuming an answer. Core rechecks accepted unknown host keys before storing them.
//! Keep secret replies zeroizing. Sanitize remote labels and banners.
//! A banner belongs to the connection that was dialed and to the server on the way that sent it, so the panes of that
//! connection show the ones of its jump hosts too, under their names.
//! Strip hidden formatting characters. Only banners may retain tabs, newlines and Unicode line and paragraph separators.
//!
//! shortcut: retired alias IDs are kept for the life of the `Prompts` (16 bytes per test
//! connection), forget them once a test can confirm its dial has ended or IDs are reused.

use crate::app::{AppError, Core, Listener, ModelId, Tracked, Tracker, app_error};
use crate::hosts::Hosts;
use crate::i18n::Text;
use rokan_core::ssh::{BoxFuture, Endpoint, HostKeyPrompt, KbdRequest, UserPrompts, hidden};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) const BANNER_LIMIT: usize = 4096;
pub(crate) const TEXT_LIMIT: usize = 256;
const NOT_CURRENT: &str = "prompt-not-current";

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PromptsSnapshot {
    pub pending: Vec<PromptView>,
    pub banners: Vec<BannerView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PromptView {
    pub id: u64,
    pub connection: String,
    pub name: String,
    pub kind: PromptKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SudoAction {
    Install,
    Authorize,
    Uninstall,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PromptKind {
    Sudo {
        user: String,
        action: SudoAction,
        wrong: bool,
    },
    HostKey {
        host: String,
        port: u16,
        algorithm: String,
        fingerprint: String,
    },
    Password {
        user: String,
    },
    Keyboard {
        title: String,
        instructions: String,
        fields: Vec<KbdField>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KbdField {
    pub label: String,
    pub echo: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BannerView {
    pub connection: String,
    pub hop: String,
    pub jump: Option<String>,
    pub text: String,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Prompts {
    state: Mutex<State>,
    tracker: Tracker,
    notices: mpsc::UnboundedSender<Tracked>,
    hosts: Weak<Hosts>,
    core: Weak<Core>,
}

#[derive(Default)]
struct State {
    closed: bool,
    next: u64,
    queue: VecDeque<Pending>,
    banners: Vec<((Uuid, Uuid), String)>,
    aliases: HashMap<Uuid, String>,
    retired: HashSet<Uuid>,
}

struct Pending {
    id: u64,
    connection: Uuid,
    server: Option<Endpoint>,
    kind: PromptKind,
    reply: Reply,
}

enum Reply {
    HostKey(oneshot::Sender<bool>),
    Password(oneshot::Sender<Option<Zeroizing<String>>>),
    Keyboard(oneshot::Sender<Option<Vec<Zeroizing<String>>>>),
}

struct Alias {
    prompts: Arc<Prompts>,
    connection: Uuid,
}

impl Drop for Alias {
    fn drop(&mut self) {
        let cancelled: VecDeque<Pending> = {
            let mut state = self.prompts.lock();
            state.aliases.remove(&self.connection);
            state.retired.insert(self.connection);
            let (cancelled, kept) = std::mem::take(&mut state.queue)
                .into_iter()
                .partition(|pending| pending.connection == self.connection);
            state.queue = kept;
            cancelled
        };
        if !cancelled.is_empty() {
            drop(cancelled);
            self.prompts.notice();
        }
    }
}

struct Waiting<'a> {
    queue: &'a Prompts,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let removed = {
            let mut state = self.queue.lock();
            let before = state.queue.len();
            state.queue.retain(|pending| pending.id != self.id);
            state.queue.len() != before
        };
        if removed {
            self.queue.notice();
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Prompts {
    pub fn state(&self) -> PromptsSnapshot {
        let (pending, banners, aliases) = {
            let state = self.lock();
            let pending: Vec<_> = state.queue.iter().map(|p| (p.id, p.connection, p.server.clone(), p.kind.clone())).collect();
            (pending, state.banners.clone(), state.aliases.clone())
        };
        let name = |connection: Uuid| aliases.get(&connection).cloned().unwrap_or_else(|| self.name(connection));
        PromptsSnapshot {
            pending: pending
                .into_iter()
                .map(|(id, connection, server, kind)| PromptView {
                    id,
                    connection: connection.to_string(),
                    name: server
                        .zip(self.hosts.upgrade())
                        .map_or_else(|| name(connection), |(at, hosts)| hosts.name_at(connection, &at.host, at.port)),
                    kind,
                })
                .collect(),
            banners: banners
                .into_iter()
                .map(|((connection, hop), text)| BannerView {
                    connection: connection.to_string(),
                    hop: hop.to_string(),
                    jump: (hop != connection).then(|| name(hop)),
                    text,
                })
                .collect(),
        }
    }

    pub fn answer_host_key(&self, id: u64, accept: bool) -> Result<(), AppError> {
        self.answer(
            id,
            |pending| (!matches!(pending.reply, Reply::HostKey(_))).then_some(NOT_CURRENT),
            |reply| {
                if let Reply::HostKey(reply) = reply {
                    let _ = reply.send(accept);
                }
            },
        )
    }

    pub fn answer_password(&self, id: u64, password: Option<String>) -> Result<(), AppError> {
        let password = password.map(Zeroizing::new);
        self.answer(
            id,
            |pending| (!matches!(pending.reply, Reply::Password(_))).then_some(NOT_CURRENT),
            |reply| {
                if let Reply::Password(reply) = reply {
                    let _ = reply.send(password);
                }
            },
        )
    }

    pub fn answer_keyboard(&self, id: u64, answers: Option<Vec<String>>) -> Result<(), AppError> {
        let answers: Option<Vec<Zeroizing<String>>> = answers.map(|answers| answers.into_iter().map(Zeroizing::new).collect());
        let count = answers.as_ref().map(Vec::len);
        self.answer(
            id,
            |pending| match (&pending.kind, &pending.reply) {
                (PromptKind::Keyboard { fields, .. }, Reply::Keyboard(_)) => count.is_some_and(|n| n != fields.len()).then_some("prompt-answer-count"),
                _ => Some(NOT_CURRENT),
            },
            |reply| {
                if let Reply::Keyboard(reply) = reply {
                    let _ = reply.send(answers);
                }
            },
        )
    }

    pub fn cancel_all(&self) {
        let cancelled = std::mem::take(&mut self.lock().queue);
        if !cancelled.is_empty() {
            drop(cancelled);
            self.notice();
        }
    }

    pub fn dismiss_banner(&self, connection: String, hop: String) {
        let (Ok(connection), Ok(hop)) = (Uuid::parse_str(&connection), Uuid::parse_str(&hop)) else {
            return;
        };
        let removed = {
            let mut state = self.lock();
            let before = state.banners.len();
            state.banners.retain(|(from, _)| *from != (connection, hop));
            state.banners.len() != before
        };
        if removed {
            self.notice();
        }
    }
}

impl Prompts {
    pub(crate) fn new(listener: Arc<dyn Listener>, tracker: Tracker, runtime: &Handle, hosts: Weak<Hosts>, core: Weak<Core>) -> Prompts {
        let (notices, mut received) = mpsc::unbounded_channel::<Tracked>();
        runtime.spawn(async move {
            while let Some(tracked) = received.recv().await {
                listener.changed(ModelId::Prompts);
                drop(tracked);
            }
        });
        Prompts {
            state: Mutex::default(),
            tracker,
            notices,
            hosts,
            core,
        }
    }

    fn name(&self, connection: Uuid) -> String {
        self.hosts.upgrade().map_or_else(|| connection.to_string(), |hosts| hosts.name(connection))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn notice(&self) {
        if let Some(hosts) = self.hosts.upgrade() {
            let changed = {
                let state = self.lock();
                hosts.authenticating(
                    state
                        .queue
                        .iter()
                        .filter(|p| matches!(p.kind, PromptKind::Password { .. } | PromptKind::Keyboard { .. }))
                        .map(|p| p.connection)
                        .collect(),
                )
            };
            if changed && let Some(core) = self.core.upgrade() {
                core.notify_only(ModelId::Hosts);
            }
        }
        let _ = self.notices.send(self.tracker.track());
    }

    pub(crate) fn alias(self: &Arc<Self>, connection: Uuid, name: String) -> impl Drop + Send + 'static {
        self.lock().aliases.insert(connection, name);
        Alias {
            prompts: self.clone(),
            connection,
        }
    }

    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.cancel_all();
    }

    pub(crate) async fn sudo(&self, connection: Uuid, (user, server): &(String, Endpoint), action: SudoAction, wrong: bool) -> Option<Zeroizing<String>> {
        let (reply, answer) = oneshot::channel();
        let _waiting = self.push(
            connection,
            Some(server.clone()),
            PromptKind::Sudo {
                user: user.clone(),
                action,
                wrong,
            },
            Reply::Password(reply),
        );
        answer.await.ok().flatten()
    }

    fn push(&self, connection: Uuid, server: Option<Endpoint>, kind: PromptKind, reply: Reply) -> Waiting<'_> {
        let id = {
            let mut state = self.lock();
            let locked = self.core.upgrade().is_some_and(|core| core.unlocked().is_none());
            if state.closed || locked || state.retired.contains(&connection) {
                return Waiting { queue: self, id: 0 };
            }
            state.next += 1;
            let id = state.next;
            state.queue.push_back(Pending {
                id,
                connection,
                server,
                kind,
                reply,
            });
            id
        };
        self.notice();
        Waiting { queue: self, id }
    }

    fn answer(&self, id: u64, check: impl FnOnce(&Pending) -> Option<&'static str>, send: impl FnOnce(Reply)) -> Result<(), AppError> {
        let pending = {
            let mut state = self.lock();
            let problem = match state.queue.front() {
                Some(pending) if pending.id == id => check(pending),
                _ => Some(NOT_CURRENT),
            };
            if let Some(problem) = problem {
                return Err(app_error(&Text::new(problem)));
            }
            state.queue.pop_front()
        };
        if let Some(pending) = pending {
            send(pending.reply);
        }
        self.notice();
        Ok(())
    }
}

impl UserPrompts for Prompts {
    fn confirm_new_host_key<'a>(&'a self, prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        let (reply, answer) = oneshot::channel();
        let kind = PromptKind::HostKey {
            host: prompt.endpoint.host.clone(),
            port: prompt.endpoint.port,
            algorithm: prompt.algorithm.clone(),
            fingerprint: prompt.fingerprint.clone(),
        };
        let waiting = self.push(prompt.connection, None, kind, Reply::HostKey(reply));
        Box::pin(async move {
            let _waiting = waiting;
            answer.await.unwrap_or(false)
        })
    }

    fn password<'a>(&'a self, connection: Uuid, user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        let (reply, answer) = oneshot::channel();
        let waiting = self.push(connection, None, PromptKind::Password { user: user.to_owned() }, Reply::Password(reply));
        Box::pin(async move {
            let _waiting = waiting;
            answer.await.ok().flatten()
        })
    }

    fn keyboard_interactive<'a>(&'a self, connection: Uuid, request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        let (reply, answer) = oneshot::channel();
        let kind = PromptKind::Keyboard {
            title: sanitize(&request.name, false, TEXT_LIMIT),
            instructions: sanitize(&request.instructions, false, TEXT_LIMIT),
            fields: request
                .prompts
                .iter()
                .map(|prompt| KbdField {
                    label: sanitize(&prompt.text, false, TEXT_LIMIT),
                    echo: prompt.echo,
                })
                .collect(),
        };
        let waiting = self.push(connection, None, kind, Reply::Keyboard(reply));
        Box::pin(async move {
            let _waiting = waiting;
            answer.await.ok().flatten()
        })
    }

    fn banner(&self, connection: Uuid, hop: Uuid, text: &str) {
        let text = sanitize(text, true, BANNER_LIMIT);
        {
            let mut state = self.lock();
            match state.banners.iter_mut().find(|(from, _)| *from == (connection, hop)) {
                Some(banner) => banner.1 = text,
                None => state.banners.push(((connection, hop), text)),
            }
        }
        self.notice();
    }
}

pub(crate) fn sanitize(text: &str, lines: bool, limit: usize) -> String {
    text.chars()
        .filter(|&c| (!c.is_control() && !hidden(c)) || (lines && matches!(c, '\n' | '\t' | '\u{2028}' | '\u{2029}')))
        .take(limit)
        .collect()
}

pub(crate) fn plain(text: &str, limit: usize) -> String {
    sanitize(text, false, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ModelId;
    use crate::backend::Backend;
    use crate::backend::mock::MockScenario;
    use crate::testing::{make, settle};
    use rokan_core::ssh::{HostKeyPrompt, UserPrompts};
    use rokan_core::ssh::{KbdPrompt, KbdRequest};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::task::JoinHandle;
    use uuid::Uuid;

    const CONNECTION: Uuid = Uuid::from_u128(1);
    const DRAFT: Uuid = Uuid::from_u128(u128::MAX);

    fn host_key_prompt() -> HostKeyPrompt {
        HostKeyPrompt {
            connection: CONNECTION,
            endpoint: Endpoint {
                host: "a.example".into(),
                port: 2222,
            },
            algorithm: "ssh-ed25519".into(),
            fingerprint: "SHA256:abc".into(),
        }
    }

    fn kbd(fields: usize) -> KbdRequest {
        KbdRequest {
            name: "Login\u{1b}[1m".into(),
            instructions: "Answer\u{7}".into(),
            prompts: (0..fields)
                .map(|i| KbdPrompt {
                    text: format!("Q{i}: "),
                    echo: i == 0,
                })
                .collect(),
        }
    }

    type Asked = (JoinHandle<bool>, JoinHandle<Option<String>>, JoinHandle<Option<Vec<String>>>);

    async fn ask_three(prompts: &Arc<Prompts>, rec: &crate::testing::Recorder) -> Asked {
        let queue = prompts.clone();
        let base = prompts.state().pending.len();
        let host = tokio::spawn({
            let queue = queue.clone();
            async move { queue.confirm_new_host_key(&host_key_prompt()).await }
        });
        rec.until(|_| prompts.state().pending.len() == base + 1).await;
        let password = tokio::spawn({
            let queue = queue.clone();
            async move { queue.password(CONNECTION, "root").await.map(|p| p.to_string()) }
        });
        rec.until(|_| prompts.state().pending.len() == base + 2).await;
        let keyboard = tokio::spawn({
            let queue = queue.clone();
            async move {
                queue
                    .keyboard_interactive(CONNECTION, &kbd(2))
                    .await
                    .map(|answers| answers.iter().map(|a| a.to_string()).collect())
            }
        });
        rec.until(|_| prompts.state().pending.len() == base + 3).await;
        (host, password, keyboard)
    }

    #[tokio::test]
    async fn prompt_queue_orders_replies_and_recovers_from_cancel_or_drop() {
        let (app, _mock, rec) = make(MockScenario::FirstRun).await;
        let prompts = app.prompts();
        let (host, password, keyboard) = ask_three(&prompts, &rec).await;
        let pending = prompts.state().pending;
        assert_eq!(
            pending.iter().map(|p| &p.kind).collect::<Vec<_>>(),
            [
                &PromptKind::HostKey {
                    host: "a.example".into(),
                    port: 2222,
                    algorithm: "ssh-ed25519".into(),
                    fingerprint: "SHA256:abc".into(),
                },
                &PromptKind::Password { user: "root".into() },
                &PromptKind::Keyboard {
                    title: "Login[1m".into(),
                    instructions: "Answer".into(),
                    fields: vec![
                        KbdField {
                            label: "Q0: ".into(),
                            echo: true,
                        },
                        KbdField {
                            label: "Q1: ".into(),
                            echo: false,
                        },
                    ],
                },
            ]
        );
        assert!(pending.iter().all(|p| p.connection == CONNECTION.to_string()));
        assert!(pending[0].id < pending[1].id && pending[1].id < pending[2].id);

        assert!(prompts.answer_password(pending[1].id, Some("pw".into())).is_err());
        assert_eq!(prompts.state().pending.len(), 3);
        assert!(prompts.answer_password(pending[0].id, Some("pw".into())).is_err());
        prompts.answer_host_key(pending[0].id, true).unwrap();
        assert!(host.await.unwrap());
        prompts.answer_password(pending[1].id, Some("pw".into())).unwrap();
        assert_eq!(password.await.unwrap().as_deref(), Some("pw"));
        assert!(prompts.answer_keyboard(pending[2].id, Some(vec!["one".into()])).is_err());
        assert_eq!(prompts.state().pending.len(), 1);
        prompts.answer_keyboard(pending[2].id, Some(vec!["one".into(), "two".into()])).unwrap();
        assert_eq!(keyboard.await.unwrap(), Some(vec!["one".to_owned(), "two".to_owned()]));
        assert!(prompts.state().pending.is_empty());

        let (host, password, keyboard) = ask_three(&prompts, &rec).await;
        prompts.cancel_all();
        assert!(prompts.state().pending.is_empty());
        assert!(!host.await.unwrap());
        assert_eq!(password.await.unwrap(), None);
        assert_eq!(keyboard.await.unwrap(), None);

        let queue = prompts.clone();
        let server = ("deploy".to_owned(), host_key_prompt().endpoint);
        let pending = tokio::spawn(async move { queue.sudo(CONNECTION, &server, SudoAction::Install, true).await });
        rec.until(|_| !prompts.state().pending.is_empty()).await;
        let view = prompts.state().pending.remove(0);
        assert_eq!(
            view.kind,
            PromptKind::Sudo {
                user: "deploy".into(),
                action: SudoAction::Install,
                wrong: true
            }
        );
        prompts.answer_password(view.id, None).unwrap();
        assert!(pending.await.unwrap().is_none());

        let queue = prompts.clone();
        let waiting = tokio::spawn(async move { queue.password(CONNECTION, "root").await.is_some() });
        rec.until(|_| prompts.state().pending.len() == 1).await;
        settle(&app).await;
        let before = rec.changed().len();
        waiting.abort();
        rec.until(|_| prompts.state().pending.is_empty()).await;
        settle(&app).await;
        assert!(rec.changed()[before..].contains(&ModelId::Prompts));
    }

    #[tokio::test]
    async fn dropping_an_alias_cancels_and_refuses_only_its_prompts() {
        let (app, mock, rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        app.hosts().reload().await.unwrap();
        let saved = mock.connections().await.unwrap()[0].id;
        assert_ne!(saved, DRAFT);
        let prompts = app.prompts();
        let wait = Duration::from_secs(5);
        let pending = |n: usize| {
            let rec = rec.clone();
            let prompts = prompts.clone();
            async move {
                tokio::time::timeout(wait, rec.until(|_| prompts.state().pending.len() == n))
                    .await
                    .unwrap_or_else(|_| panic!("{n} prompts not queued within {wait:?}"));
            }
        };
        let ask = |connection: Uuid| {
            let queue = prompts.clone();
            tokio::spawn(async move { queue.password(connection, "root").await.is_some() })
        };
        let alias = prompts.alias(DRAFT, "draft".into());
        let aliased = ask(DRAFT);
        pending(1).await;
        let other = ask(saved);
        pending(2).await;
        let names = |prompts: &Prompts| prompts.state().pending.into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names(&prompts), ["draft", "db-1"]);

        drop(alias);
        assert!(!tokio::time::timeout(wait, aliased).await.expect("the aliased prompt cancelled").unwrap());
        let left = prompts.state().pending;
        assert_eq!((left.len(), left[0].connection.as_str()), (1, saved.to_string().as_str()));
        prompts.cancel_all();
        assert!(!tokio::time::timeout(wait, other).await.expect("the other prompt cancelled").unwrap());
        let refused = prompts.password(DRAFT, "root");
        assert!(prompts.state().pending.is_empty());
        let answer = tokio::time::timeout(wait, refused).await.expect("the refused prompt answered");
        assert_eq!(answer, None);

        let other = ask(CONNECTION);
        pending(1).await;
        assert_eq!(prompts.state().pending[0].connection, CONNECTION.to_string());
        prompts.cancel_all();
        assert!(!tokio::time::timeout(wait, other).await.expect("the other prompt cancelled").unwrap());
    }

    #[test]
    fn sanitize_removes_bidi_controls_before_counting_visible_text() {
        let text = "عربي\u{061c}\u{200e}\u{200f}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\n\t\u{2028}\u{2029}שלום!";
        assert_eq!(sanitize(text, false, 8), "عربيשלום");
        assert_eq!(plain(text, 8), "عربيשלום");
        assert_eq!(sanitize(text, true, 12), "عربي\n\t\u{2028}\u{2029}שלום");
    }

    #[tokio::test]
    async fn banners_sanitized_and_dismissed() {
        let (app, _mock, rec) = make(MockScenario::FirstRun).await;
        let prompts = app.prompts();
        let jump = Uuid::from_u128(2);
        let _alias = prompts.alias(jump, "bastion".into());
        prompts.banner(CONNECTION, CONNECTION, "old");
        prompts.banner(CONNECTION, CONNECTION, "Welcome\r\n\tto \u{1b}[1mhost\u{0}");
        prompts.banner(CONNECTION, jump, &"x".repeat(5000));
        settle(&app).await;
        assert!(rec.changed().contains(&ModelId::Prompts));
        let banners = prompts.state().banners;
        assert_eq!(banners.len(), 2);
        assert_eq!(banners[0].connection, CONNECTION.to_string());
        assert_eq!(banners[0].text, "Welcome\n\tto [1mhost");
        assert_eq!(banners[1].text.chars().count(), 4096);
        assert_eq!((&banners[1].connection, &banners[1].hop), (&CONNECTION.to_string(), &jump.to_string()));
        assert_eq!(banners.iter().map(|b| b.jump.as_deref()).collect::<Vec<_>>(), [None, Some("bastion")]);
        prompts.dismiss_banner(CONNECTION.to_string(), CONNECTION.to_string());
        prompts.dismiss_banner(CONNECTION.to_string(), "not-a-uuid".into());
        assert_eq!(prompts.state().banners, banners[1..]);
        assert_eq!(sanitize("a\u{1b}[31mb", false, 256), "a[31mb");
    }
}
