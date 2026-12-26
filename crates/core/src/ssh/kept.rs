//! List and end kept rokan-agent sessions. Treat listings as untrusted and keep
//! remote output out of errors. Missing or incompatible agents appear as empty
//! lists so the next terminal open can report the fallback reason. So does Windows, which keeps none.
//!
//! End only on the supplied Line, without redialing or creating a session. A gone
//! header suffices. Otherwise require an existing session and HELLO, then recheck
//! trust and lock before END. An EXIT already queued cannot acknowledge END.
//! Only the subsequent EXIT confirms termination.

use std::sync::Arc;
use std::time::Duration;

use rokan_collect::session;
use rokan_ssh::channel::{ChannelError, ChannelOwner, CloseReason};
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::{Instant, timeout_at};
use uuid::Uuid;

use super::collect::on_runtime;
use super::exec::limited;
use super::manager::{Entry, Route};
use super::terminal::{Hand, greeted, wire};
use super::windows::refuse_sh;
use super::{CommandLimit, ConnectionManager, Line, ManagerError, Mode};
use crate::vault::open::random_uuid;

#[cfg(not(test))]
const LIST_WAIT: Duration = Duration::from_secs(10);
#[cfg(test)]
const LIST_WAIT: Duration = Duration::from_secs(1);
#[cfg(not(test))]
const END_WAIT: Duration = Duration::from_secs(20);
#[cfg(test)]
const END_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub session: Uuid,
    pub created: u64,
    pub attached: u32,
}

impl ConnectionManager {
    pub async fn kept_of(self: &Arc<Self>, connection: Uuid) -> Result<Option<Vec<Kept>>, ManagerError> {
        if !self.route(connection).await?.options.keep {
            return Ok(None);
        }
        let manager = self.clone();
        let listing = async move {
            let (owner, (events, received)) = (owner()?, unbounded_channel());
            let command = Some(session::list_command());
            let opening = move |_: &Route, entry: Arc<Entry>| async move {
                refuse_sh(&entry)?;
                entry.transport.open_session(owner, None, command, limited(events)).await
            };
            let channel = match manager.open_on(connection, None, Mode::Interactive, false, opening).await {
                Err(error) if error.is_unsupported() => return Ok(Some(Vec::new())),
                opened => opened?.0,
            };
            match manager.finish(channel, received, None, LIST_WAIT).await? {
                (stdout, Some(0)) => Ok(Some(session::listed(stdout.as_bytes()).iter().filter_map(kept).collect())),
                (_, Some(126 | 127 | 2)) => Ok(Some(Vec::new())),
                (_, status) => Err(ManagerError::Channel(ChannelError::Rejected(format!("session list exited with {status:?}")))),
            }
        };
        on_runtime(&self.runtime, listing).await
    }

    pub async fn end_kept(self: &Arc<Self>, line: Line, session: Uuid) -> Result<(), ManagerError> {
        let manager = self.clone();
        let ending = async move {
            let entry = manager.held(line).await?;
            let name = session.simple().to_string();
            let command = session::attach(&name, false);
            let (sink, mut ended, mut hosted) = wire(None, name, false);
            let opened = entry.transport.open_session(owner()?, None, command, sink).await;
            let channel = opened.map_err(ManagerError::Channel)?;
            let deadline = Instant::now() + manager.settings.timeouts.handshake;
            if let Err(reason) = greeted(&channel, &mut ended, &mut hosted, deadline).await? {
                return Err(ManagerError::Channel(ChannelError::Rejected(format!("session attach: {reason:?}"))));
            }
            if hosted.gone() {
                return Ok(());
            }
            manager.held(line).await?;
            while let Ok(hand) = hosted.handed.try_recv() {
                if matches!(hand, Hand::Exit(_) | Hand::Broken) {
                    return Err(ManagerError::Channel(ChannelError::Closed));
                }
            }
            let deadline = Instant::now() + END_WAIT;
            let mut end = Vec::new();
            session::encode(session::END, b"", &mut end);
            let exited = async {
                channel.write(&end).await.map_err(ManagerError::Channel)?;
                loop {
                    tokio::select! {
                        biased;
                        Some(hand) = hosted.handed.recv() => match hand {
                            Hand::Exit(_) => return Ok(()),
                            Hand::Broken => return Err(ManagerError::Channel(ChannelError::Closed)),
                            _ => {}
                        },
                        ended = &mut ended => return Err(ManagerError::Channel(match ended {
                            Ok((CloseReason::TransportLost, _)) | Err(_) => ChannelError::TransportLost,
                            Ok(_) => ChannelError::Closed,
                        })),
                    }
                }
            };
            timeout_at(deadline, exited)
                .await
                .unwrap_or(Err(ManagerError::CommandLimit(CommandLimit::Deadline)))
        };
        on_runtime(&self.runtime, ending).await
    }
}

fn owner() -> Result<ChannelOwner, ManagerError> {
    let id = random_uuid().map_err(|error| ManagerError::Profile(error.into()))?;
    Ok(ChannelOwner::Command(id))
}

fn kept(listed: &session::Listed) -> Option<Kept> {
    Some(Kept {
        session: Uuid::try_parse(&listed.name).ok()?,
        created: listed.created,
        attached: listed.attached,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rokan_collect::session::{self, Opened};
    use rokan_ssh::channel::ChannelError;
    use rokan_ssh_testkit::Output;
    use tokio::task::JoinHandle;
    use tokio::time::timeout;
    use uuid::Uuid;

    use super::Kept;
    use crate::ssh::agent::tests::distrust;
    use crate::ssh::manager_tests::{Prompts, line};
    use crate::ssh::terminal::tests::{KEPT, Session, exit, frames, greeting, holder, released, sent};
    use crate::ssh::{CommandLimit, Line, ManagerError};
    use crate::testing::{Fixture, WAIT, fast, fixture};

    type Listing = JoinHandle<Result<Option<Vec<Kept>>, ManagerError>>;
    type Ending = JoinHandle<Result<(), ManagerError>>;

    async fn keeping() -> Fixture {
        let env = fixture(holder(), false, fast()).await;
        env.set_options(|options| options.keep = true);
        env
    }

    async fn listing(env: &Fixture, channel: usize) -> Listing {
        let (manager, id) = (env.manager.clone(), env.id);
        let listing = tokio::spawn(async move { manager.kept_of(id).await });
        env.shells(channel + 1).await;
        assert_eq!(env.server.commands()[channel], session::list_command().into_bytes());
        assert_eq!(env.server.requests()[channel], ["exec"]);
        listing
    }

    async fn listed(env: &Fixture, channel: usize, stdout: &[u8], status: Option<u32>) -> Result<Option<Vec<Kept>>, ManagerError> {
        let listing = listing(env, channel).await;
        env.play(channel, &[stdout]).await;
        if let Some(status) = status {
            env.server.output(channel, Output::Exit(status)).await;
        }
        env.server.output(channel, Output::End).await;
        timeout(WAIT, listing).await.expect("the listing never returned").unwrap()
    }

    fn row(session: u128, created: u64, attached: u32) -> String {
        format!("{} {created} {attached}\n", Uuid::from_u128(session).simple())
    }

    async fn holding(env: &Fixture) -> (Session, Line) {
        let session = env.open().await;
        (session, line(&env.manager))
    }

    async fn ending(env: &Fixture, line: Line, channel: usize) -> Ending {
        let manager = env.manager.clone();
        let ending = tokio::spawn(async move { manager.end_kept(line, KEPT).await });
        env.shells(channel + 1).await;
        let command = session::attach(&KEPT.simple().to_string(), false).unwrap();
        assert_eq!(env.server.commands().last().unwrap(), command.as_bytes());
        ending
    }

    async fn ended(ending: Ending) -> Result<(), ManagerError> {
        timeout(WAIT, ending).await.expect("the end never returned").unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_connection_that_does_not_keep_is_not_dialled() {
        let env = fixture(holder(), false, fast()).await;
        assert_eq!(env.manager.kept_of(env.id).await.unwrap(), None);
        assert_eq!(env.server.accepted_connections(), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn kept_of_lists_on_the_connections_transport_and_closes_its_channel() {
        let env = keeping().await;
        let stdout = [row(1, 10, 0), "noise\n".to_owned(), row(2, 20, 3)].concat();
        let found = listed(&env, 0, stdout.as_bytes(), Some(0)).await.unwrap();
        let expected = [
            Kept {
                session: Uuid::from_u128(1),
                created: 10,
                attached: 0,
            },
            Kept {
                session: Uuid::from_u128(2),
                created: 20,
                attached: 3,
            },
        ];
        assert_eq!(found.as_deref(), Some(&expected[..]));
        released(&env).await;
        assert_eq!(listed(&env, 1, b"", Some(0)).await.unwrap(), Some(vec![]));
        released(&env).await;
        assert_eq!(env.server.accepted_connections(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn kept_of_prompts_for_a_password_it_does_not_have() {
        let mut env = keeping().await;
        let prompts = Arc::new(Prompts::answering("secret"));
        env.prompting(prompts.clone());
        let found = listed(&env, 0, row(1, 10, 0).as_bytes(), Some(0)).await.unwrap();
        assert_eq!(found.map(|kept| kept.len()), Some(1));
        assert_eq!(prompts.prompted("password"), [env.id]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn listing_distinguishes_missing_agent_from_failure() {
        let env = keeping().await;
        for (channel, status) in [Some(126), Some(127), Some(2), Some(1), Some(128), None].into_iter().enumerate() {
            let result = listed(&env, channel, row(1, 10, 0).as_bytes(), status).await;
            if matches!(status, Some(126 | 127 | 2)) {
                assert_eq!(result.unwrap(), Some(vec![]), "{status:?}");
            } else {
                let error = result.unwrap_err();
                assert!(matches!(error, ManagerError::Channel(ChannelError::Rejected(_))), "{status:?}: {error:?}");
            }
        }
        let listing = listing(&env, 6).await;
        let error = timeout(WAIT, listing).await.expect("the listing outlived its deadline").unwrap().unwrap_err();
        assert!(matches!(error, ManagerError::CommandLimit(CommandLimit::Deadline)), "{error:?}");
        released(&env).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hostile_listing_is_bounded() {
        let env = keeping().await;
        let hostile = [row(1, 2, 2), row(3, 1, 1).replace(' ', "\t"), "x".repeat(70_000), "\n".to_owned()].concat();
        let many: String = (1..=300).map(|session| row(session, 1, 1)).collect();
        let stdout = [hostile, many, row(400, 1, 1).replace('\n', "")].concat();
        let found = listed(&env, 0, stdout.as_bytes(), Some(0)).await.unwrap().unwrap();
        assert_eq!(found.len(), 256);
        assert_eq!((found[0].session, found[0].created), (Uuid::from_u128(1), 2));
        assert_eq!(found[255].session, Uuid::from_u128(256));
        let listing = listing(&env, 1).await;
        for _ in 0..17 {
            env.play(1, &[&[b'a'; 64 * 1024]]).await;
        }
        let error = timeout(WAIT, listing).await.expect("the listing never returned").unwrap().unwrap_err();
        assert!(matches!(error, ManagerError::CommandLimit(CommandLimit::Output)), "{error:?}");
        released(&env).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ending_sends_end_only_after_a_second_lock_and_trust_check() {
        for lock in [true, false] {
            let env = fixture(holder(), false, fast()).await;
            let (_session, line) = holding(&env).await;
            let ending = ending(&env, line, 1).await;
            match lock {
                true => env.manager.set_locked(true),
                false => distrust(&env),
            }
            env.play(1, &[&greeting(Opened::Old)]).await;
            let error = ended(ending).await.unwrap_err();
            let expected = match lock {
                true => matches!(error, ManagerError::Locked),
                false => matches!(error, ManagerError::Channel(ChannelError::TransportLost)),
            };
            assert!(expected, "lock {lock}: {error:?}");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(sent(&env, 1).is_empty(), "lock {lock}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ending_validates_attach_before_sending_end() {
        let env = fixture(holder(), false, fast()).await;
        let (_session, line) = holding(&env).await;
        for (channel, reply) in [(1, greeting(Opened::New)), (2, [greeting(Opened::Old), exit(0)].concat())] {
            let ending = ending(&env, line, channel).await;
            env.play(channel, &[&reply]).await;
            let error = ended(ending).await.unwrap_err();
            assert!(matches!(error, ManagerError::Channel(ChannelError::Closed)), "channel {channel}: {error:?}");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            assert!(sent(&env, channel).is_empty());
        }
        let ending = ending(&env, line, 3).await;
        env.play(3, &[session::header(&KEPT.simple().to_string(), Opened::Gone).as_bytes()]).await;
        env.end(3, 0).await;
        ended(ending).await.unwrap();
        assert!(sent(&env, 3).is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ending_waits_for_the_exit_frame() {
        let env = fixture(holder(), false, fast()).await;
        let (_session, line) = holding(&env).await;
        let ending = ending(&env, line, 1).await;
        env.play(1, &[&greeting(Opened::Old)]).await;
        assert_eq!(frames(&env, 1, 1).await, [(session::END, vec![])]);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(!ending.is_finished());
        env.play(1, &[&exit(0)]).await;
        ended(ending).await.unwrap();

        let ending = self::ending(&env, line, 2).await;
        env.play(2, &[&greeting(Opened::Old)]).await;
        frames(&env, 2, 1).await;
        env.end(2, 0).await;
        let error = ended(ending).await.unwrap_err();
        assert!(matches!(error, ManagerError::Channel(ChannelError::Closed)), "{error:?}");

        let ending = self::ending(&env, line, 3).await;
        env.play(3, &[&greeting(Opened::Old)]).await;
        let error = ended(ending).await.unwrap_err();
        assert!(matches!(error, ManagerError::CommandLimit(CommandLimit::Deadline)), "{error:?}");

        let ending = self::ending(&env, line, 4).await;
        env.end(4, 127).await;
        let error = ended(ending).await.unwrap_err();
        assert!(matches!(error, ManagerError::Channel(ChannelError::Rejected(_))), "{error:?}");
        assert!(sent(&env, 4).is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_locked_manager_and_a_lost_line_are_errors() {
        let env = keeping().await;
        let (_session, line) = holding(&env).await;
        let opens = env.server.session_opens();
        env.manager.set_locked(true);
        assert!(matches!(env.manager.end_kept(line, KEPT).await, Err(ManagerError::Locked)));
        assert!(matches!(env.manager.kept_of(env.id).await, Err(ManagerError::Locked)));
        env.manager.set_locked(false);
        let lost = env.manager.end_kept(Line(line.0 + 1), KEPT).await.unwrap_err();
        assert!(matches!(lost, ManagerError::Channel(ChannelError::TransportLost)), "{lost:?}");
        distrust(&env);
        let distrusted = env.manager.end_kept(line, KEPT).await.unwrap_err();
        assert!(matches!(distrusted, ManagerError::Channel(ChannelError::TransportLost)), "{distrusted:?}");
        assert_eq!(env.server.session_opens(), opens);
    }
}
