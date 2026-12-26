//! Only a verified key in a ready engine can start an audited call. A locked manager still
//! admits the audit write through the same vault. No vault guard crosses an await.
//! Successful hosts calls seal the count with the arguments, never the returned host list.
//! The runtime owns the call through recording. Dropping the client cancels execution
//! without dropping the audit write or leaving the command running unattended.
//! Keep secret values zeroizing until the caller receives the audited result.
//! What outlives its call, a reservation or a job, is registered first and taken back if the call was cancelled
//! meanwhile or could not be recorded. In the other order a revocation or a client that left in between would miss it.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rokan_core::access::{AccessError, AccessKey};
use rokan_core::audit::{CallRecord, CallResult, CallRow};
use rokan_core::collect::desktop::Action;
use rokan_core::engine::{Engine, Ready};
use rokan_core::vault::open::{Vault, random_uuid};
use rokan_tools_proto::{
    Entry,
    ErrorCode::{self, *},
    ToolError, ToolInfo, ToolName, tools,
};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, oneshot};
use tokio::time::Instant;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::desktop::{self, Owner, Reservations, Work};
use crate::jobs::{Jobs, Launch};
use crate::limits::Limits;
use crate::resolve::Target;
use crate::stream::{self, Stream};
use crate::{auth, error, run};

pub(crate) enum Caller {
    Mcp(Option<String>),
    Socket,
    Transfer(Arc<Mutex<Stream>>),
}

pub struct Tools {
    engine: Arc<Engine>,
    paused_message: fn() -> String,
    runtime: Handle,
    limits: Arc<Limits>,
    pub(crate) sessions: crate::mcp::Sessions,
    kept: Kept,
}

#[derive(Clone, Default)]
struct Kept {
    reservations: Arc<Reservations>,
    jobs: Arc<Jobs>,
}

pub(crate) struct Undo(Option<Box<dyn FnOnce() + Send>>);

impl Undo {
    pub fn new(undo: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(undo)))
    }

    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Undo {
    fn drop(&mut self) {
        if let Some(undo) = self.0.take() {
            undo();
        }
    }
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

impl Tools {
    pub fn new(engine: Arc<Engine>, runtime: Handle) -> Arc<Self> {
        Self::with_paused_message(engine, runtime, || "This access key is paused.".into())
    }

    pub fn with_paused_message(engine: Arc<Engine>, runtime: Handle, paused_message: fn() -> String) -> Arc<Self> {
        Arc::new(Self {
            engine,
            paused_message,
            runtime,
            limits: Arc::default(),
            sessions: Default::default(),
            kept: Kept::default(),
        })
    }

    fn verifier(&self, key: &str) -> impl FnOnce(&Vault, i64) -> Result<AccessKey, ToolError> + use<> {
        let secret = Zeroizing::new(key.to_owned());
        let paused = self.paused_message;
        move |vault, at| {
            vault.verify_access_key(&secret, at).map_err(|e| match e {
                AccessError::Paused => ToolError {
                    message: paused(),
                    ..error(Denied)
                },
                _ => error(InvalidKey),
            })
        }
    }

    fn ready(&self) -> Result<Ready, ToolError> {
        self.engine.ready().map_err(|e| error(if e.is_locked() { Locked } else { Unavailable }))
    }

    pub fn revoked(&self, key_id: Uuid) {
        self.limits.revoked(key_id);
        self.kept.reservations.revoked(key_id);
        self.kept.jobs.revoked(key_id);
        self.sessions.revoked(key_id);
    }

    pub(crate) fn left(&self, session: &str) {
        self.kept.reservations.left(session);
    }

    pub async fn list(&self, key: &str) -> Result<Vec<&'static ToolInfo>, ToolError> {
        self.with_key(key, |key, locked| {
            Ok(tools()
                .iter()
                .filter(|info| (!locked || info.name == ToolName::Secrets) && auth::allowed(key, info))
                .collect())
        })
        .await
    }

    pub(crate) async fn with_key<T: Send + 'static>(
        &self,
        key: &str,
        use_key: impl FnOnce(&AccessKey, bool) -> Result<T, ToolError> + Send + 'static,
    ) -> Result<T, ToolError> {
        let ready = self.ready()?;
        let verify = self.verifier(key);
        let locked = ready.manager.lock_changes();
        self.runtime
            .spawn_blocking(move || {
                let vault = ready.vault.lock().unwrap();
                let key = verify(&vault, now())?;
                use_key(&key, *locked.borrow())
            })
            .await
            .map_err(|_| error(Internal))?
    }

    pub async fn call(&self, key: &str, tool: ToolName, args: Value) -> Result<Value, ToolError> {
        self.call_from(key, tool, args, Caller::Socket).await
    }

    pub(crate) async fn call_from(&self, key: &str, tool: ToolName, args: Value, caller: Caller) -> Result<Value, ToolError> {
        let ready = self.ready()?;
        let shared = (self.limits.clone(), self.kept.clone());
        let verify = self.verifier(key);
        let (_client, disconnected) = oneshot::channel();
        self.runtime
            .spawn(call(ready, shared, verify, tool, args, disconnected, caller))
            .await
            .map_err(|_| error(Internal))?
            .map(run::Output::into_json)
    }
}

async fn call(
    ready: Ready,
    (limits, Kept { reservations, jobs }): (Arc<Limits>, Kept),
    verify: impl FnOnce(&Vault, i64) -> Result<AccessKey, ToolError> + Send + 'static,
    tool: ToolName,
    mut args: Value,
    disconnected: oneshot::Receiver<()>,
    caller: Caller,
) -> Result<run::Output, ToolError> {
    let start = Instant::now();
    let socket = !matches!(caller, Caller::Mcp(_));
    let session = match &caller {
        Caller::Mcp(session) => session.clone(),
        _ => None,
    };
    let mut locked = ready.manager.lock_changes();
    let vault = ready.vault.clone();
    let initial_lock = locked.clone();
    let known = jobs.clone();
    let (mut row, admission, mut args, upload, work, (name, expires_at)) = tokio::task::spawn_blocking(move || {
        let vault = vault.lock().unwrap();
        let at = now();
        let key = verify(&vault, at)?;
        let info = auth::parameters(tool, &mut args)?;
        let mut connection_id = None;
        let offered = match info.entry {
            Entry::Both => true,
            Entry::SocketOnly => socket,
            Entry::McpOnly => !socket,
        };
        let admission = if !offered {
            Err(error(Denied))
        } else {
            auth::authorize(&vault, &key, info, &args, &mut connection_id, (&known, *initial_lock.borrow())).and_then(|(target, ids)| {
                let permit = limits.enter(&key)?;
                let mut vars = Vec::new();
                for id in &ids {
                    vars.extend(vault.platform_secret_values(*id).map_err(|_| error(Internal))?);
                }
                Ok((target, permit, ids, vars))
            })
        };
        drop(vault);
        let (admission, work) = match info.desktop.map(|_| desktop::prepare(info, &mut args)).transpose() {
            Ok(work) => (admission, work),
            Err(message) => (admission.and(Err(desktop::invalid(message))), None),
        };
        let row = CallRow {
            id: random_uuid().map_err(|_| error(Internal))?,
            at,
            key_id: Some(key.id),
            connection_id,
            tool: json!(tool).as_str().unwrap_or_default().into(),
            result: CallResult::Failed,
            error: None,
            exit_code: None,
            duration_ms: 0,
            out_bytes: 0,
        };
        if tool == ToolName::Exec
            && args["background"] == true
            && let Some(args) = args.as_object_mut()
        {
            args.remove("timeout_secs");
        }
        let upload = if tool == ToolName::Put { run::prepare_put(&mut args) } else { Ok(Vec::new()) };
        if tool == ToolName::Upload {
            args = json!({"path":args["path"].as_str()});
        }
        Ok::<_, ToolError>((row, admission, args, upload, work, (key.name, key.expires_at)))
    })
    .await
    .map_err(|_| error(Internal))??;

    let mut stream = match &caller {
        Caller::Transfer(stream) => Some(stream.lock().await),
        _ => None,
    };
    let owner = Owner {
        key: row.key_id.unwrap_or_default(),
        session,
    };
    let mut permit;
    let mut used = Vec::new();
    let mut kept = None;
    let result = match admission {
        Err(err) => Err(err),
        Ok((target, active, ids, vars)) => {
            permit = active;
            let mut started = false;
            let unlocked = locked.clone();
            let expiry = expires_at.map(|at| Instant::now() + Duration::from_secs(at.saturating_sub(now()).max(0) as u64));
            let cancelled = async {
                tokio::select! {
                    _ = locked.changed() => {},
                    _ = permit.cancelled() => {},
                    _ = disconnected => {},
                }
            };
            let running = async {
                match (target, &mut stream, work) {
                    (Target::Remote(host, route), _, Some(work)) => {
                        if let Work::Do(Action::Release) = work {
                            reservations.release(host, &owner);
                        }
                        let call = desktop::Call {
                            manager: &ready.manager,
                            host,
                            route,
                            owner: owner.to_string(),
                            name,
                            record: &mut args,
                            started: &mut started,
                        };
                        let done = call.execute(work).await?;
                        if let Some((line, end)) = done.reserved {
                            let end = expiry.map_or(end, |expiry| end.min(expiry));
                            reservations.keep(ready.vault.clone(), (host, owner.clone()), line, end, unlocked);
                            kept = Some(Undo::new(move || reservations.release(host, &owner)));
                        }
                        Ok(run::Output::Json(done.value))
                    }
                    (Target::Remote(host, route), ..) if tool == ToolName::Exec && args["background"] == true => {
                        let command = args["command"].as_str().ok_or_else(|| error(InvalidArguments))?;
                        let launch = Launch {
                            manager: &ready.manager,
                            vault: &ready.vault,
                            jobs: &jobs,
                            key: owner.key,
                            expiry,
                            host,
                            route,
                        };
                        let (value, undo) = launch.start(command, &vars, &mut started).await?;
                        kept = Some(undo);
                        Ok(run::Output::Json(value))
                    }
                    (Target::Remote(id, route), Some(stream), _) => {
                        let path = args["path"].as_str().ok_or_else(|| error(InvalidArguments))?;
                        let moved = stream::transfer(&ready.manager, (id, route), tool, path, stream, &mut started).await;
                        moved.map_err(error)
                    }
                    (target, ..) => run::execute(&ready.manager, target, tool, &args, upload, vars, &mut started)
                        .await
                        .map_err(error),
                }
            };
            tokio::pin!(cancelled);
            let mut output = tokio::select! {
                biased;
                _ = &mut cancelled => Err(()),
                result = running => Ok(result),
            };
            if kept.is_some() {
                tokio::select! {
                    biased;
                    _ = &mut cancelled => (output, kept) = (Err(()), None),
                    () = std::future::ready(()) => {}
                }
            }
            let output = output.unwrap_or_else(|()| Err(error(if started { RemoteStateUnknown } else { Cancelled })));
            if started || output.is_ok() {
                used = ids;
            }
            output
        }
    };
    row.duration_ms = start.elapsed().as_millis() as u64;
    match &result {
        Ok(run::Output::SecretEnv(_)) => row.result = CallResult::Completed,
        Ok(run::Output::Json(value)) => {
            row.result = CallResult::Completed;
            row.exit_code = value["exit_code"].as_i64().and_then(|n| n.try_into().ok());
            row.out_bytes = run::output_bytes(tool, value);
            if tool == ToolName::Hosts
                && let Some(hosts) = value.as_array()
            {
                args["host_count"] = json!(hosts.len());
            }
            if tool == ToolName::Job && value["state"].is_string() {
                args["state"] = value["state"].clone();
                if value["note"].is_string() {
                    args["may_run"] = true.into();
                }
            }
        }
        Err(err) => {
            row.result = outcome(err.code);
            row.error = json!(err.code).as_str().map(str::to_owned);
        }
    }
    match (tool, &stream) {
        (ToolName::Upload, Some(stream)) if stream.ended => {
            args["bytes"] = json!(stream.bytes);
            args["sha256"] = json!(stream.sha256());
        }
        (ToolName::Download, Some(stream)) => row.out_bytes = stream.bytes,
        _ => {}
    }
    drop(stream);
    tokio::task::spawn_blocking(move || {
        let args = args.to_string();
        let at = row.at;
        let vault = ready.vault.lock().unwrap();
        vault.record_call(CallRecord { row, args: &args }).map_err(|_| error(Internal))?;
        for id in used {
            vault.touch_platform_secret(id, at).map_err(|_| error(Internal))?;
        }
        if let Some(kept) = kept {
            kept.keep();
        }
        Ok::<_, ToolError>(())
    })
    .await
    .map_err(|_| error(Internal))??;
    result
}

fn outcome(code: ErrorCode) -> CallResult {
    match code {
        Locked | Denied | UnknownConnection | AmbiguousConnection | Busy | DesktopDenied | DesktopOff | DesktopStopped | DesktopBusy => CallResult::Denied,
        Timeout => CallResult::TimedOut,
        Cancelled | PersonActive => CallResult::Cancelled,
        RemoteStateUnknown => CallResult::RemoteStateUnknown,
        _ => CallResult::Failed,
    }
}
