//! Install, update and uninstall share one job (`Plugins.job`), resumed by `retry`
//! from the failed step. Steps: install `Prepare` → `Repository` → `Packages` → `Install` → `Services`; update
//! `Prepare` → `Repository` → `Packages` → `Update` → `Switch`; `Repository` only for software from an official source
//! (`source.rs`); uninstall `StopServices` (if asked) → `Uninstall` → `RemovePackages` (if asked)
//! → `Remove`, which also takes away the source once its software is gone. A forced uninstall is the `Remove` step alone, and of a damaged registration a removal that reads and
//! saves no state and runs no script or package step. Each step sends its `Step` mark, saves its state, then runs; its
//! output is kept after it ends; a failure saves the «…failed» state at that step and ends the task. Every step writes
//! an audit line, also one that could not begin; a script step of a release without `server.js` runs nothing and writes
//! none.
//! Locks, in order, all taken without waiting (contention is `busy`): the job slot (`Job::claim`, which an agent upgrade
//! takes too), the data-directory flock (`apply::reservation`: site applies, the package-install job and the agent's
//! uninstaller answer busy), then the plugin (`Plugins::hold`), as soon as the id is known (for an install, after the
//! package is read and before anything under `<root>/<id>` changes). The worker owns the flock and the plugin until it
//! returns, just before its job counts as done.
//! `start` is where a request becomes a task: it saves the «…ing» state and publishes the job. Until the job runs any
//! failure, agent stop included, puts back what the request changed (`store::Change`) and is the request's answer, so
//! no «…ing» state is left without a worker and no error leaves a change. The slot knows the plugin from before that
//! save until the task is done, which is how `store::list` tells a state that is being worked on from an orphan. The
//! request keeps the flock and the plugin until then and hands them over after the publication.
//! `Done` says what is stored (`store::on_disk`), not what should be: when a failure cannot be saved, it says so and
//! the state can still be «…ing», which the next request for that plugin treats as interrupted (`store::take`).
//! Only services fixed in a manifest are touched (`Manifest::units`, by package manager and `source_version`); names from a `from`
//! query never reach systemctl here. Uninstall stops those of the current release, or of the target when nothing is
//! installed yet; a service that only a failed update brought is left alone.
//! Cancel, and agent stop, end a running script with `cancelled` within the engine runner's poll; no further step,
//! systemctl command or commit begins, and the one that runs is waited for (agent stop ends systemctl itself, not the
//! job systemd runs). Cancel is refused while a package step, `Repository`, `Switch` or `Remove` runs and from the moment before
//! `Installed`, the end of a long action or a failure is recorded; that and the acceptance are decided under one lock
//! (`job.rs`), so a package manager never sees a cancel and an accepted cancel never ends in success. Agent stop waits
//! for a package step, which runs with its own `stopping` flag so that its queries still work and what it installed is
//! recorded; once the job is cancelled it starts no further command.
//! Queries and actions run the current release of a plugin that is `Installed` or `UpdateFailed`. They hold the plugin
//! first and decide everything (state, release, whether the action is long) from the one registration read then, so
//! an update cannot come between; a plugin that is being worked on is `busy`, and `State` is about one that is not.
//! A query or a short action holds only its plugin and runs within the request, whose deadline is moved past the
//! script's own limit; agent stop cancels it through `stopping`. A long action takes the job slot and the flock after
//! its plugin, against the order above, which is safe because nobody waits for any of them. Such an action is the long
//! task with the one step `Action`; it leaves the plugin's state and kept output as they were. Actions are audited (an
//! undeclared one is refused first, unrecorded); queries are not.
//! The agent gives an action's arguments to the script only: never to the audit log, the output, an error or `Debug`.
//! invoke hides nonempty secret fields echoed in script errors and output. The runner can already have cut a log
//! line at MAX_STRING, leaving only the beginning of a secret before the ellipsis. Matches are merged as
//! the original text is scanned. A script can still expose a secret split across separate log calls.
//! Every script runs through `invoke`, which refuses a release registered without a confirmed `server.js`
//! (`Release::scripts`) whatever its directory holds.
//! A query reply over `REPLY_LIMIT` loses as few rows as possible from the end, with their `invalid` indexes, and says
//! `truncated`.

use std::ffi::OsStr;
use std::sync::{Arc, mpsc};
use std::time::Instant;

use rokan_collect::REPLY_LIMIT;
use rokan_collect::manage::{ManageError, ManageReply};
use rokan_collect::plugins::{
    PluginActionReply, PluginArgs, PluginCause, PluginChunk, PluginFailure, PluginFault, PluginRows, PluginSource, PluginStarted, PluginState, PluginStep,
    PluginTask, ScriptErrorKind, UninstallOptions,
};
use rokan_collect::sites::InstallFailure;
use rokan_plugin_core::call::{self, Function, Kind};
use rokan_plugin_core::manifest;
use serde::Serialize;
use serde_json::Value;

use super::store::{self, Change, Release, Stored, StoredRelease};
use super::{Held, audit, packages as plugin_packages, run, source as official};
use crate::access::Caller;
use crate::exec::{self, Program};
use crate::manage::job::{self, Claim, Output, View};
use crate::manage::sites::apply::{self, Reservation};
use crate::manage::{Manager, Reply, packages};
use crate::serve::Operation;

use PluginStep::*;

pub(crate) struct Subject {
    pub id: String,
    pub lifecycle: bool,
    release: Option<StoredRelease>,
    script: String,
}

type Task = job::Task<PluginChunk, Subject>;
type Slot<'a> = Claim<'a, PluginChunk, Subject>;

fn data(data: impl Serialize) -> Reply {
    ManageReply::Data { data, truncated: false }.encode()
}

fn state(state: PluginState) -> ManageError {
    ManageError::Plugin {
        fault: PluginFault::State { state: Some(state) },
    }
}

fn reserve(m: &Manager) -> Result<(Slot<'_>, Reservation), ManageError> {
    m.limits.check()?;
    let slot = m.plugins.job.claim()?;
    Ok((slot, apply::reservation(m)?))
}

fn hold(m: &Manager, id: &str) -> Result<Held, ManageError> {
    if !manifest::plugin_id(id) {
        return Err(ManageError::Invalid);
    }
    m.plugins.hold(id)
}

pub(crate) fn install(
    op: &mut Operation<'_>,
    path: &str,
    sha256: &str,
    source: PluginSource,
    scripts_ok: bool,
    expected_sha256: Option<&str>,
    source_version: Option<&str>,
) -> Reply {
    let m = op.manager;
    let (slot, reservation) = reserve(m)?;
    let package = store::receive(m, op.caller, path, sha256)?;
    let held = m.plugins.hold(&package.manifest.id)?;
    let admitted = store::register(m, package, sha256, source, scripts_ok, expected_sha256, source_version)?;
    let event = if admitted.update { "update" } else { "install" };
    start(m, op.caller, slot, (reservation, held), admitted.stored, admitted.change, event)
}

pub(crate) fn retry(op: &mut Operation<'_>, id: &str) -> Reply {
    let m = op.manager;
    let (slot, reservation) = reserve(m)?;
    let held = hold(m, id)?;
    let mut s = store::take(&m.plugins, id)?.ok_or(ManageError::NotFound)?.stored;
    let change = Change::of(&s);
    s.state = match s.state {
        PluginState::InstallFailed => PluginState::Installing,
        PluginState::UpdateFailed => PluginState::Updating,
        PluginState::UninstallFailed => PluginState::Uninstalling,
        other => return Err(state(other)),
    };
    s.failure = None;
    start(m, op.caller, slot, (reservation, held), s, change, "retry")
}

pub(crate) fn uninstall(op: &mut Operation<'_>, id: &str, options: UninstallOptions, force: bool) -> Reply {
    if force && (options.stop_services || options.remove_packages) {
        return Err(ManageError::Invalid);
    }
    let m = op.manager;
    let (slot, reservation) = reserve(m)?;
    let held = hold(m, id)?;
    let mut s = match store::take(&m.plugins, id) {
        Err(e) if force && e == state(PluginState::Damaged) => return remove_damaged(m, op.caller, slot, (reservation, held), id, options.remove_data),
        taken => taken?.ok_or(ManageError::NotFound)?.stored,
    };
    if force && s.state == PluginState::Installed {
        return Err(state(s.state));
    }
    let change = Change::of(&s);
    s.state = PluginState::Uninstalling;
    s.uninstall = Some(options);
    s.failure = None;
    s.step = Some(match (force, options.stop_services) {
        (true, _) => Remove,
        (false, true) => StopServices,
        (false, false) => PluginStep::Uninstall,
    });
    start(m, op.caller, slot, (reservation, held), s, change, if force { "force" } else { "uninstall" })
}

pub(crate) fn cancel(op: &mut Operation<'_>, run: u64) -> Reply {
    let p = &op.manager.plugins;
    p.job.cancel(run, |subject, mark| {
        let name = match mark {
            Some(PluginChunk::Step { step }) if *step != Action => script(*step),
            _ => &subject.script,
        };
        audited(p, op.caller, &subject.id, subject.release.as_ref(), "cancel", name, &Ok(()));
    })?;
    data(())
}

pub(crate) fn view(op: &mut Operation<'_>) -> Reply {
    op.manager.plugins.job.view(op, |view| {
        let (data, truncated) = match view {
            View::Idle => (PluginChunk::Idle, false),
            View::State(chunk) => (chunk.clone(), false),
            View::Output { text, truncated } => (PluginChunk::Output { text }, truncated),
            View::Slow => return Vec::new(),
        };
        ManageReply::Data { data, truncated }.encode().unwrap_or_default()
    })
}

pub(crate) fn steps(state: PluginState) -> &'static [PluginStep] {
    match state {
        PluginState::Installing | PluginState::InstallFailed => &[Prepare, Repository, Packages, Install, Services],
        PluginState::Updating | PluginState::UpdateFailed => &[Prepare, Repository, Packages, Update, Switch],
        PluginState::Uninstalling | PluginState::UninstallFailed => &[StopServices, PluginStep::Uninstall, RemovePackages, Remove],
        PluginState::Installed | PluginState::Damaged => &[],
    }
}

fn task(state: PluginState) -> PluginTask {
    match state {
        PluginState::Updating | PluginState::UpdateFailed => PluginTask::Update,
        PluginState::Uninstalling | PluginState::UninstallFailed => PluginTask::Uninstall,
        _ => PluginTask::Install,
    }
}

fn subject(s: &Stored) -> Option<&StoredRelease> {
    match task(s.state) {
        PluginTask::Uninstall => s.current.as_ref().or(s.target.as_ref()),
        _ => s.target.as_ref(),
    }
}

fn script(step: PluginStep) -> &'static str {
    match step {
        Prepare => "prepare",
        Repository => "repository",
        Install => "install",
        Update => "update",
        PluginStep::Uninstall => "uninstall",
        Packages | RemovePackages => "packages",
        Services | StopServices => "services",
        Switch => "switch",
        Remove => "remove",
        Action => "action",
    }
}

fn word(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(Into::into))
        .unwrap_or_default()
}

fn result(result: &Result<(), PluginCause>) -> String {
    match result {
        Ok(()) => "ok".into(),
        Err(PluginCause::Script { kind, .. }) => word(kind),
        Err(PluginCause::Package { failure }) => word(failure),
        Err(PluginCause::Interrupted) => "interrupted".into(),
        Err(PluginCause::Service { .. } | PluginCause::System { .. }) => "fail".into(),
    }
}

fn system(message: impl ToString) -> PluginCause {
    PluginCause::System { message: message.to_string() }
}

fn cancelled() -> PluginCause {
    PluginCause::Script {
        kind: ScriptErrorKind::Cancelled,
        message: "cancelled".into(),
    }
}

fn begin(task: &Task, step: PluginStep) -> Result<(), PluginCause> {
    let open = !matches!(step, Repository | Packages | RemovePackages | Switch | Remove);
    task.enter(PluginChunk::Step { step }, open).then_some(()).ok_or_else(cancelled)
}

fn commit(task: &Task) -> Result<(), PluginCause> {
    task.commit().then_some(()).ok_or_else(cancelled)
}

fn begun(id: &str, version: &str, task: PluginTask, retry: bool) -> impl FnOnce(u64) -> PluginChunk + use<> {
    let (id, version) = (id.to_owned(), version.to_owned());
    move |run| PluginChunk::Started { run, id, version, task, retry }
}

fn start(m: &Manager, caller: &Caller, slot: Slot<'_>, reserved: (Reservation, Held), s: Stored, change: Change, event: &'static str) -> Reply {
    let p = &m.plugins;
    let (hand, over) = mpsc::channel();
    let started = (|| {
        let (Some(release), Some(step)) = (subject(&s).cloned(), s.step) else {
            return Err(ManageError::Invalid);
        };
        let chunk = begun(&s.id, &release.version, task(s.state), event == "retry");
        let info = Subject {
            id: s.id.clone(),
            lifecycle: true,
            release: Some(release.clone()),
            script: script(step).into(),
        };
        let (worker, caller, admitted) = (m.clone(), caller.clone(), s.clone());
        let save = || store::save(p, &admitted);
        let replaced = change.replaced(&s);
        slot.start(&m.limits, info, chunk, save, move |task| {
            let _reserved = over.recv();
            if let Some(replaced) = replaced {
                official::replace(&worker, &s, &replaced, &mut log(&task.output));
            }
            work(&worker, &caller, s, &release, event, task)
        })
    })();
    let run = started.inspect_err(|_| change.undo(p))?;
    let _ = hand.send(reserved);
    data(PluginStarted { run })
}

fn work(m: &Manager, caller: &Caller, mut s: Stored, release: &StoredRelease, event: &str, run: &Task) -> PluginChunk {
    let p = &m.plugins;
    let output = &run.output;
    let task = task(s.state);
    let all = steps(s.state);
    store::settle(p, &s);
    let from = all.iter().position(|step| Some(*step) == s.step).unwrap_or(0);
    for &step in &all[from..] {
        if step == RemovePackages && !s.uninstall.is_some_and(|options| options.remove_packages) || step == Repository && release.source_version.is_none() {
            continue;
        }
        s.step = Some(step);
        let ran = begin(run, step)
            .and_then(|()| store::save(p, &s).map_err(unsaved))
            .and_then(|()| run_step(m, &mut s, step, run));
        if ran.is_err() {
            run.commit();
        }
        let skipped = matches!(step, Prepare | Install | Update | PluginStep::Uninstall) && !release.runs_scripts();
        if ran.is_err() || !skipped {
            audited(p, caller, &s.id, Some(release), event, script(step), &ran);
        }
        if let Err(cause) = ran {
            return fail(p, s, step, cause, run);
        }
        if step != Remove {
            keep(p, &s.id, output);
        }
    }
    PluginChunk::Done {
        run: run.run,
        id: s.id,
        state: (task != PluginTask::Uninstall).then_some(s.state),
        task,
        failure: None,
    }
}

fn keep(p: &super::Plugins, id: &str, output: &Output) {
    if let Err(e) = store::keep_output(p, id, &output.tail()) {
        crate::log(format_args!("rokan-agent: plugin {id}: keeping the output: {e}"));
    }
}

fn failure(step: PluginStep, cause: PluginCause) -> PluginFailure {
    let mut failure = PluginFailure { step, cause };
    store::cut(&mut failure);
    failure
}

fn unsaved(e: ManageError) -> PluginCause {
    system(format!("the plugin state could not be stored: {}", store::reason(e)))
}

fn fail(p: &super::Plugins, mut s: Stored, step: PluginStep, cause: PluginCause, run: &Task) -> PluginChunk {
    let task = task(s.state);
    let mut failed = failure(step, cause);
    store::fail(&mut s, failed.clone());
    if let Err(e) = store::save(p, &s) {
        let why = match failed.cause {
            PluginCause::Script { message, .. } | PluginCause::System { message } => message,
            PluginCause::Service { unit, message } => format!("{unit}: {message}"),
            cause => result(&Err(cause)),
        };
        let e = store::reason(e);
        crate::log(format_args!("rokan-agent: plugin {}: saving the failure: {e}", s.id));
        failed = failure(step, system(format!("the plugin state could not be stored: {e}; the step failed: {why}")));
    }
    keep(p, &s.id, &run.output);
    PluginChunk::Done {
        run: run.run,
        state: store::on_disk(p, &s.id),
        id: s.id,
        task,
        failure: Some(failed),
    }
}

fn switch(p: &super::Plugins, s: &mut Stored, task: &Task) -> Result<(), PluginCause> {
    release_of(p, &s.id, s.target.as_ref())?;
    let mut next = s.clone();
    next.current = next.target.take();
    next.state = PluginState::Installed;
    next.step = None;
    next.failure = None;
    commit(task)?;
    store::save(p, &next).map_err(unsaved)?;
    *s = next;
    if let Err(e) = store::prune_releases(p, s) {
        crate::log(format_args!("rokan-agent: plugin {}: removing the replaced release: {e}", s.id));
    }
    Ok(())
}

fn run_step(m: &Manager, s: &mut Stored, step: PluginStep, task: &Task) -> Result<(), PluginCause> {
    let p = &m.plugins;
    let output = &task.output;
    let target = s.target.clone();
    let lifecycle = |r: Option<&StoredRelease>, function: Function, old: Option<&str>| match r {
        Some(r) => call_script(m, &s.id, r, function, old, output),
        None => Err(system("the state names no release for this step")),
    };
    match step {
        Prepare => lifecycle(target.as_ref(), Function::Prepare, None),
        Install => lifecycle(target.as_ref(), Function::Install, None),
        Update => lifecycle(target.as_ref(), Function::Update, s.current.as_ref().map(|r| r.version.as_str())),
        PluginStep::Uninstall => lifecycle(subject(s), Function::Uninstall, None),
        Repository => changed(official::add(&steady(m), s, &mut |s| store::save(p, s), output)),
        Packages => {
            let release = release_of(p, &s.id, target.as_ref())?;
            let installer = packages::installer(&m.limits).ok_or_else(|| system("this host has no supported package manager"))?;
            let version = release.source_version.as_deref();
            let take = version.map_or(Vec::new(), |version| official::take(m, &release.manifest, version));
            let names = release.manifest.install_packages(run::package_manager(m).unwrap_or_default(), version);
            changed(plugin_packages::install(
                &steady(m),
                installer,
                &names,
                version.map(|version| (version, take.as_slice())),
                s,
                &mut |s| store::save(p, s),
                output,
            ))
        }
        RemovePackages => {
            let installer = packages::installer(&m.limits).ok_or_else(|| system("this host has no supported package manager"))?;
            changed(plugin_packages::remove(&steady(m), installer, s, output))
        }
        Services => {
            for unit in units(m, &release_of(p, &s.id, target.as_ref())?) {
                systemctl(m, &["enable", "--now", &unit], &unit, output)?;
                output.append(format!("Enabled and started {unit}.\n").as_bytes());
            }
            switch(p, s, task)
        }
        StopServices => {
            for unit in units(m, &release_of(p, &s.id, subject(s))?) {
                let shown = systemctl(m, &["show", "-p", "LoadState", "--value", &unit], &unit, output)?;
                if shown.trim_ascii() == b"not-found" {
                    output.append(format!("{unit} is not installed; skipped.\n").as_bytes());
                    continue;
                }
                systemctl(m, &["disable", "--now", &unit], &unit, output)?;
                output.append(format!("Stopped and disabled {unit}.\n").as_bytes());
            }
            Ok(())
        }
        Switch => switch(p, s, task),
        Remove => {
            if let Some(r) = subject(s) {
                official::remove(&steady(m), &s.id, r, output).map_err(system)?;
            }
            store::unregister(p, &s.id, s.uninstall.is_some_and(|options| options.remove_data)).map_err(system)
        }
        Action => Err(system("not a step of this task")),
    }
}

fn changed(packages: Result<bool, InstallFailure>) -> Result<(), PluginCause> {
    match packages {
        Ok(true) => Ok(()),
        Ok(false) => Err(cancelled()),
        Err(failure) => Err(PluginCause::Package { failure }),
    }
}

fn steady(m: &Manager) -> Manager {
    let mut m = m.clone();
    m.limits.stopping = Arc::default();
    m
}

fn release_of(p: &super::Plugins, id: &str, r: Option<&StoredRelease>) -> Result<Release, PluginCause> {
    let r = r.ok_or_else(|| system("the state names no release for this step"))?;
    store::release(p, id, r).map_err(system)
}

fn units(m: &Manager, release: &Release) -> Vec<String> {
    let manager = run::package_manager(m).unwrap_or_default();
    release.manifest.units(manager, release.source_version.as_deref())
}

fn systemctl(m: &Manager, args: &[&str], unit: &str, output: &Output) -> Result<Vec<u8>, PluginCause> {
    if output.cancelled() {
        return Err(cancelled());
    }
    let service = |message: String| PluginCause::Service { unit: unit.into(), message };
    let limits = exec::Limits {
        timeout: call::LONG,
        ..m.limits.clone()
    };
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let out = exec::run(Program::Systemctl, &args, limits).map_err(|e| if output.cancelled() { cancelled() } else { service(e.word().into()) })?;
    output.append(&out.stderr);
    if !out.status.success() {
        return Err(service(String::from_utf8_lossy(&out.stderr).trim().into()));
    }
    Ok(out.stdout)
}

fn kind(kind: Kind) -> ScriptErrorKind {
    match kind {
        Kind::Args => ScriptErrorKind::Args,
        Kind::Fail => ScriptErrorKind::Fail,
        Kind::Script => ScriptErrorKind::Script,
        Kind::Timeout => ScriptErrorKind::Timeout,
        Kind::Cancelled => ScriptErrorKind::Cancelled,
    }
}

fn call_script(m: &Manager, id: &str, r: &StoredRelease, function: Function, old: Option<&str>, output: &Output) -> Result<(), PluginCause> {
    if !r.runs_scripts() {
        return Ok(());
    }
    let release = store::release(&m.plugins, id, r).map_err(system)?;
    invoke(m, &release, &function, None, old, &|| output.cancelled(), &mut log(output)).map(drop)
}

fn log(output: &Output) -> impl FnMut(String) + '_ {
    |line| {
        output.append(line.as_bytes());
        output.append(b"\n");
    }
}

fn invoke(
    m: &Manager,
    release: &Release,
    function: &Function,
    args: Option<Value>,
    old: Option<&str>,
    cancel: &dyn Fn() -> bool,
    log: &mut dyn FnMut(String),
) -> Result<Value, PluginCause> {
    if !release.scripts {
        return Err(PluginCause::Script {
            kind: ScriptErrorKind::Script,
            message: format!("server.js does not export {}", function.name()),
        });
    }
    let data = store::data_dir(&m.plugins, &release.manifest.id).map_err(system)?;
    let ctx = run::host_ctx(m, &release.manifest, &release.dir, &data, old, release.source_version.as_deref());
    let mut secrets = Vec::new();
    if let (Function::Action(name), Some(args)) = (function, &args)
        && let Some(action) = release.manifest.action(name)
    {
        for field in &action.fields {
            if field.kind == manifest::FieldKind::Secret
                && let Some(value) = args.get(&field.id).and_then(Value::as_str).filter(|s| !s.is_empty())
            {
                secrets.push(value.to_owned());
            }
        }
    }
    let redact = |text: String| {
        if secrets.is_empty() {
            return text;
        }
        let cut = text.strip_suffix('…').filter(|_| text.len() >= call::MAX_STRING);
        let mut output = String::new();
        let mut covered = 0;
        for (start, _) in text.char_indices() {
            for secret in &secrets {
                let end = if text[start..].starts_with(secret) {
                    start + secret.len()
                } else if let Some(line) = cut
                    && start < line.len()
                    && secret.starts_with(&line[start..])
                {
                    line.len()
                } else {
                    continue;
                };
                if start >= covered {
                    output.push_str(&text[covered..start]);
                    output.push_str("•••");
                }
                covered = covered.max(end);
            }
        }
        if covered == 0 {
            return text;
        }
        output.push_str(&text[covered..]);
        output
    };
    run::call(&m.plugins.engine, &release.manifest, ctx, function, args, cancel, &mut |line| log(redact(line))).map_err(|e| PluginCause::Script {
        kind: kind(e.kind),
        message: redact(e.message),
    })
}

fn remove_damaged(m: &Manager, caller: &Caller, slot: Slot<'_>, reserved: (Reservation, Held), id: &str, remove_data: bool) -> Reply {
    let info = Subject {
        id: id.into(),
        lifecycle: true,
        release: None,
        script: script(Remove).into(),
    };
    let started = begun(id, "", PluginTask::Uninstall, false);
    let (worker, caller, id) = (m.clone(), caller.clone(), id.to_owned());
    let save = || Ok(());
    let run = slot.start(&m.limits, info, started, save, move |task| {
        let _reserved = reserved;
        let p = &worker.plugins;
        let removed = begin(task, Remove).and_then(|()| store::unregister(p, &id, remove_data).map_err(system));
        audited(p, &caller, &id, None, "force", script(Remove), &removed);
        PluginChunk::Done {
            run: task.run,
            state: store::on_disk(p, &id),
            id,
            task: PluginTask::Uninstall,
            failure: removed.err().map(|cause| failure(Remove, cause)),
        }
    })?;
    data(PluginStarted { run })
}

fn runnable(m: &Manager, id: &str) -> Result<(PluginState, StoredRelease, Release), ManageError> {
    let r = store::take(&m.plugins, id)?.ok_or(ManageError::NotFound)?;
    match (r.stored.state, r.stored.current, r.current) {
        (s @ (PluginState::Installed | PluginState::UpdateFailed), Some(current), Some(release)) => Ok((s, current, release)),
        (s, ..) => Err(state(s)),
    }
}

fn refused(cause: PluginCause) -> ManageError {
    match failure(Action, cause).cause {
        PluginCause::Script { kind, message } => ManageError::Plugin {
            fault: PluginFault::Script { kind, message },
        },
        PluginCause::System { message } => ManageError::Failed { message },
        _ => ManageError::Invalid,
    }
}

fn short(op: &mut Operation<'_>, release: &Release, function: &Function, args: Option<Value>) -> Result<Value, PluginCause> {
    op.deadline = Instant::now() + call::SHORT + 2 * call::GRACE;
    let m = op.manager;
    invoke(m, release, function, args, None, &|| m.limits.check().is_err(), &mut drop)
}

fn encoded(value: &impl Serialize) -> usize {
    serde_json::to_vec(value).map_or(0, |bytes| bytes.len())
}

pub(crate) fn cut(rows: &mut PluginRows, limit: usize) {
    let mut size = encoded(&ManageReply::Data {
        data: &*rows,
        truncated: false,
    });
    if size <= limit {
        return;
    }
    if !rows.truncated {
        rows.truncated = true;
        size -= "false".len() - "true".len();
    }
    while let Some(row) = rows.rows.pop() {
        size -= encoded(&row) + usize::from(!rows.rows.is_empty());
        if let Some(i) = rows.invalid.pop_if(|i| *i == rows.rows.len()) {
            size -= encoded(&i) + usize::from(!rows.invalid.is_empty());
        }
        if size <= limit {
            break;
        }
    }
}

pub(crate) fn query(op: &mut Operation<'_>, id: &str, query: &str) -> Reply {
    let m = op.manager;
    let _held = hold(m, id)?;
    let (_, _, release) = runnable(m, id)?;
    let rows = short(op, &release, &Function::Query(query.into()), None).map_err(refused)?;
    let mut rows: PluginRows = serde_json::from_value(rows).map_err(|e| ManageError::Failed { message: e.to_string() })?;
    cut(&mut rows, REPLY_LIMIT);
    data(rows)
}

pub(crate) fn action(op: &mut Operation<'_>, id: &str, name: &str, args: PluginArgs) -> Reply {
    let m = op.manager;
    let held = hold(m, id)?;
    let (state, current, release) = runnable(m, id)?;
    let long = release.manifest.action(name).map(|a| a.long).ok_or_else(|| ManageError::Plugin {
        fault: PluginFault::Script {
            kind: ScriptErrorKind::Args,
            message: "the plugin declares no such action".into(),
        },
    })?;
    let function = Function::Action(name.into());
    let args = Some(Value::Object(args.0));
    if !long {
        let ran = short(op, &release, &function, args).map(drop);
        audited(&m.plugins, op.caller, id, Some(&current), "action", name, &ran);
        ran.map_err(refused)?;
        return data(PluginActionReply::Done);
    }
    let (slot, reservation) = reserve(m)?;
    let task = PluginTask::Action { action: name.into() };
    let started = begun(id, &current.version, task.clone(), false);
    let info = Subject {
        id: id.into(),
        lifecycle: false,
        release: Some(current.clone()),
        script: name.into(),
    };
    let (worker, caller, id, name) = (m.clone(), op.caller.clone(), id.to_owned(), name.to_owned());
    let save = || Ok(());
    let run = slot.start(&m.limits, info, started, save, move |run| {
        let _reserved = (reservation, held);
        let p = &worker.plugins;
        let output = &run.output;
        let ran = begin(run, Action)
            .and_then(|()| invoke(&worker, &release, &function, args, None, &|| output.cancelled(), &mut log(output)))
            .and_then(|_| {
                #[cfg(test)]
                crate::manage::files::hold(&p.data.join("commit"));
                commit(run)
            });
        if ran.is_err() {
            run.commit();
        }
        audited(p, &caller, &id, Some(&current), "action", &name, &ran);
        PluginChunk::Done {
            run: run.run,
            id,
            task,
            state: Some(state),
            failure: ran.err().map(|cause| failure(Action, cause)),
        }
    })?;
    data(PluginActionReply::Started { run })
}

fn audited(p: &super::Plugins, caller: &Caller, id: &str, release: Option<&StoredRelease>, event: &str, script: &str, ran: &Result<(), PluginCause>) {
    audit::append(
        p,
        &audit::Entry {
            caller,
            id,
            version: release.map_or("", |r| r.version.as_str()),
            sha256: release.map_or("", |r| r.sha256.as_str()),
            event,
            script,
            result: &result(ran),
        },
    );
}
