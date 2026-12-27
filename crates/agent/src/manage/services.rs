//! list-units provides live state. list-unit-files also includes installed but unloaded units.
//! list-units --all also names units that others only refer to and that are not installed. One removed while it runs is
//! not found either, but stays. Templates are left out: systemctl refuses to show or start one without an instance.
//! Pass validated names after --. Never interpret an action or a unit as a command line.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;

use rokan_collect::manage::{JournalFilter, ManageError, ManageReply, Scope, Service, ServiceAction, ServiceDetail};
use rokan_collect::{REPLY_LIMIT, systemd};

use super::{Operation, Output, Program, Reply, logs};

pub(super) fn validate(name: &str) -> Result<(), ManageError> {
    systemd::valid_unit(name, ".service").then_some(()).ok_or(ManageError::Invalid)
}

pub(super) fn systemctl(op: &Operation<'_>, scope: Scope, args: &[&str]) -> Result<Output, ManageError> {
    let mut words = vec![OsStr::new("--no-pager")];
    if scope == Scope::User {
        words.push(OsStr::new("--user"));
    }
    words.extend(args.iter().map(OsStr::new));
    op.command(scope, Program::Systemctl, &words, REPLY_LIMIT)
}

pub(super) fn absent(load: &str, active: &str) -> bool {
    load == "not-found" && active == "inactive"
}

pub(super) fn list(op: &Operation<'_>, scope: Scope) -> Reply {
    let units = systemctl(op, scope, &["list-units", "--type=service", "--all", "--no-legend", "--plain", "--full"])?;
    let files = systemctl(op, scope, &["list-unit-files", "--type=service", "--no-legend", "--full"])?;
    let mut rows = BTreeMap::new();
    for row in String::from_utf8_lossy(&units.stdout)
        .lines()
        .filter_map(systemd::service)
        .filter(|row| !absent(&row.load, &row.active))
    {
        rows.insert(
            row.unit.clone(),
            Service {
                scope,
                unit: row.unit,
                active: row.active,
                sub: row.sub,
                description: row.description,
                unit_file_state: String::new(),
            },
        );
    }
    for line in String::from_utf8_lossy(&files.stdout).lines() {
        let mut fields = line.split_ascii_whitespace();
        let (Some(unit), Some(state)) = (fields.next(), fields.next()) else {
            continue;
        };
        if validate(unit).is_err() || state == "alias" || systemd::template(unit) {
            continue;
        }
        rows.entry(unit.to_owned())
            .or_insert_with(|| Service {
                scope,
                unit: unit.to_owned(),
                active: "inactive".into(),
                sub: "dead".into(),
                description: String::new(),
                unit_file_state: String::new(),
            })
            .unit_file_state = state.to_owned();
    }
    ManageReply::Data {
        data: rows.into_values().collect::<Vec<_>>(),
        truncated: units.truncated || files.truncated,
    }
    .encode()
}

pub(super) fn action(op: &Operation<'_>, scope: Scope, unit: &str, action: ServiceAction) -> Reply {
    validate(unit)?;
    if unit == "rokan-agent.service"
        && matches!(action, ServiceAction::Stop | ServiceAction::Restart)
        && (op.manager.install.running() || op.manager.plugins.job.running())
    {
        return Err(ManageError::Busy);
    }
    let verb = match action {
        ServiceAction::Start => "start",
        ServiceAction::Stop => "stop",
        ServiceAction::Restart => "restart",
        ServiceAction::Reload => "reload",
        ServiceAction::Enable => "enable",
        ServiceAction::Disable => "disable",
    };
    let result = systemctl(op, scope, &[verb, "--", unit])?;
    ManageReply::Data {
        data: (),
        truncated: result.truncated,
    }
    .encode()
}

pub(super) fn detail(op: &Operation<'_>, scope: Scope, unit: &str) -> Reply {
    validate(unit)?;
    let output = systemctl(
        op,
        scope,
        &[
            "show",
            "--property=LoadState,ActiveState,SubState,UnitFileState,Description,MainPID,ActiveEnterTimestamp,MemoryCurrent,FragmentPath",
            "--",
            unit,
        ],
    )?;
    let text = String::from_utf8_lossy(&output.stdout);
    let field = |name: &str| {
        text.lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| *key == name)
            .map_or("", |(_, value)| value)
    };
    if absent(field("LoadState"), field("ActiveState")) {
        return Err(ManageError::NotFound);
    }
    let service = Service {
        scope,
        unit: unit.into(),
        active: field("ActiveState").into(),
        sub: field("SubState").into(),
        unit_file_state: field("UnitFileState").into(),
        description: field("Description").into(),
    };
    let main_pid = field("MainPID").parse::<u32>().ok().filter(|pid| *pid != 0);
    let mut command = Vec::new();
    if let Some(pid) = main_pid
        && let Ok(file) = File::open(op.manager.proc.join(pid.to_string()).join("cmdline"))
    {
        let _ = file.take(4096).read_to_end(&mut command);
    }
    let filter = JournalFilter {
        scope,
        unit: Some(unit.into()),
        priority: None,
        since: None,
        until: None,
        keyword: None,
    };
    let (recent, recent_error, truncated) = match logs::page(op, &filter, None, 100) {
        Ok((page, truncated)) => (page.entries, None, truncated),
        Err(error) => (Vec::new(), Some(error), false),
    };
    let data = ServiceDetail {
        service,
        main_pid,
        command: String::from_utf8_lossy(&command).trim_end_matches('\0').replace('\0', " "),
        started: field("ActiveEnterTimestamp").into(),
        memory: field("MemoryCurrent").parse().ok().filter(|n| *n != u64::MAX),
        fragment_path: field("FragmentPath").into(),
        recent,
        recent_error,
    };
    ManageReply::Data {
        data,
        truncated: truncated || output.truncated,
    }
    .encode()
}
