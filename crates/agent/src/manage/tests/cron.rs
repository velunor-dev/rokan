use std::os::unix::fs::MetadataExt;

use super::*;
use crate::manage::cron::{Line, Schedule, parse};

fn ask(f: &Fixture, request: ManageRequest) -> Vec<u8> {
    let request = request.encode().unwrap();
    f.ask(request.name(), std::str::from_utf8(&request.body()).unwrap())
}

fn table(f: &Fixture, source: CronSource) -> CronTable {
    let ManageReply::Data { data, truncated: false } = ManageReply::decode(&ask(f, ManageRequest::CronRead { source })).unwrap() else {
        panic!()
    };
    data
}

fn save(f: &Fixture, old: &CronTable, content: &str) -> Vec<u8> {
    ask(
        f,
        ManageRequest::CronSave {
            source: old.source.clone(),
            digest: old.digest.clone(),
            content: content.into(),
        },
    )
}

fn success(bytes: Vec<u8>) {
    assert_eq!(ManageReply::decode(&bytes), Ok(ManageReply::Data { data: (), truncated: false }));
}

fn fixture(content: &str) -> Fixture {
    let f = Fixture::new();
    fs::write(f.dir.path().join("table"), content).unwrap();
    fake(
        &f.dir,
        "crontab",
        r#"echo "$*" >> "$PATH/args"
case "$*" in
-l) /bin/cat "$PATH/table" ;;
-) /bin/cat > "$PATH/table" ;;
*) exit 2 ;;
esac"#,
    );
    f
}

#[test]
fn parses_entries_env_and_raw_lines() {
    assert!(matches!(parse("MAILTO = a@b", false), Line::Env));
    assert!(matches!(parse("@vendor job", false), Line::Raw));
    let f = fixture("SHELL=/bin/sh\n# export\n0 0 * * *  do job  --full\n\n@reboot run\n");
    let t = table(&f, CronSource::User);
    assert_eq!(t.entries.len(), 2);
    let e = &t.entries[0];
    assert_eq!((e.line, e.comment.as_str(), e.command.as_str()), (2, "export", "do job  --full"));
    assert_eq!(e.next_runs.len(), 3);
    assert!(t.entries[1].next_runs.is_empty());
}

#[test]
fn round_trip_preserves_unknown_lines() {
    let old = "# heading\n\n@vendor  abc \nMAILTO = x\n@daily old\n\t# tail  \n";
    let f = fixture(old);
    let t = table(&f, CronSource::User);
    let new = t.content.replace("old", "new");
    success(save(&f, &t, &new));
    assert_eq!(table(&f, CronSource::User).content, old.replace("old", "new"));
}

#[test]
fn cron_d_lines_have_user_column() {
    let f = Fixture::new();
    fs::write(f.dir.path().join("cron.d/job"), "@daily www-data run arg\n0 2 * * * root backup\n").unwrap();
    let t = table(&f, CronSource::File("job".into()));
    assert_eq!(t.entries[0].user.as_deref(), Some("www-data"));
    assert_eq!(t.entries[0].command, "run arg");
    assert_eq!(t.entries[1].user.as_deref(), Some("root"));
    for name in ["../table", "-a", "a/b", "a;id", ""] {
        assert_eq!(
            error(&ask(
                &f,
                ManageRequest::CronRead {
                    source: CronSource::File(name.into())
                }
            )),
            ManageError::Invalid
        );
    }
    symlink("../table", f.dir.path().join("cron.d/link")).unwrap();
    assert_eq!(
        error(&ask(
            &f,
            ManageRequest::CronRead {
                source: CronSource::File("link".into())
            }
        )),
        ManageError::Invalid
    );
}

#[test]
fn pause_and_resume_use_marker() {
    let f = fixture("  @daily  echo hi\n");
    let t = table(&f, CronSource::User);
    success(save(&f, &t, &format!("#rokan-paused# {}", t.content)));
    let paused = table(&f, CronSource::User);
    assert_eq!(paused.entries[0].state, ScheduleState::Paused);
    assert!(paused.entries[0].next_runs.is_empty());
    success(save(&f, &paused, paused.content.strip_prefix("#rokan-paused# ").unwrap()));
    assert_eq!(table(&f, CronSource::User), t);
}

fn local(month: i32, day: i32, hour: i32, min: i32) -> u64 {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = 124;
    tm.tm_mon = month - 1;
    tm.tm_mday = day;
    tm.tm_hour = hour;
    tm.tm_min = min;
    tm.tm_isdst = -1;
    unsafe { libc::mktime(&mut tm) as u64 }
}

#[test]
fn next_runs_follow_cron_rules() {
    let after = local(1, 5, 3, 0);
    let runs = |expr| Schedule::parse(expr).unwrap().next_runs(after);
    assert_eq!(runs("*/15 * * * *"), [local(1, 5, 3, 15), local(1, 5, 3, 30), local(1, 5, 3, 45)]);
    assert_eq!(runs("0 3 * * 1-5")[0], local(1, 8, 3, 0));
    assert_eq!(runs("0 0 6 * 1"), [local(1, 6, 0, 0), local(1, 8, 0, 0), local(1, 15, 0, 0)]);
    assert_eq!(runs("@daily")[0], local(1, 6, 0, 0));
    assert_eq!(runs("0 0 * * 7")[0], local(1, 7, 0, 0));
    assert_eq!(runs("0 0 29 2 *")[0], local(2, 29, 0, 0));
    assert!(runs("@reboot").is_empty());
}

#[test]
fn rejects_invalid_expressions_and_newlines_in_command() {
    for expr in [
        "*/0 * * * *",
        "@bad",
        "0 24 * * *",
        "0 0 0 * *",
        "60 * * * *",
        "0 0 * 13 *",
        "0 0 * * 8",
        "0 0 * * 5-1",
        "* * * *",
    ] {
        assert!(Schedule::parse(expr).is_none(), "{expr}");
    }
    assert!(matches!(parse("@daily a\n@daily b", false), Line::Raw));
    let f = fixture("");
    let t = table(&f, CronSource::User);
    for content in [
        "@daily echo\ninjected\n",
        "@daily a\rb\n",
        "*/0 * * * * run\n",
        "@daily\n",
        "#rokan-paused# @bad x\n",
    ] {
        assert_eq!(error(&save(&f, &t, content)), ManageError::Invalid);
    }
}

fn backups(f: &Fixture) -> Vec<CronBackup> {
    let ManageReply::Data { data, truncated: false } = ManageReply::decode(&ask(f, ManageRequest::CronBackups { source: CronSource::User })).unwrap() else {
        panic!()
    };
    data
}

#[test]
fn save_backs_up_and_keeps_five() {
    let f = fixture("");
    for n in 1..=6 {
        success(save(&f, &table(&f, CronSource::User), &"@daily run\n".repeat(n)));
    }
    let b = backups(&f);
    assert_eq!(b.len(), 5);
    assert_eq!((b[0].added, b[0].removed), (1, 0));
    assert!(b[0].time > 0);
    let dir = f.dir.path().join("data/cron/12345");
    assert_eq!(fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 5);
    assert_eq!(fs::read_to_string(dir.join(&b[4].id)).unwrap(), "@daily run\n");
    let path = dir.join(&b[0].id);
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    assert_eq!(fs::read_to_string(path).unwrap(), "@daily run\n".repeat(5));
}

#[test]
fn cron_backups_are_per_uid() {
    let mut f = Fixture::new();
    fake(
        &f.dir,
        "crontab",
        r#"case "$*" in
-l) /bin/cat "$HOME/table" ;;
-) /bin/cat > "$HOME/table" ;;
*) exit 2 ;;
esac"#,
    );
    for uid in [12345, 12346] {
        let home = f.dir.path().join(uid.to_string());
        fs::create_dir(&home).unwrap();
        fs::write(home.join("table"), format!("@daily old-{uid}\n")).unwrap();
    }
    success(save(&f, &table(&f, CronSource::User), "@daily one\n"));
    let id = backups(&f)[0].id.clone();
    let restore = || ManageRequest::CronRollback {
        source: CronSource::User,
        backup: id.clone(),
    };
    f.uid = 12346;
    assert!(backups(&f).is_empty());
    assert_eq!(error(&ask(&f, restore())), ManageError::Invalid);
    success(save(&f, &table(&f, CronSource::User), "@daily two\n"));
    f.uid = 12345;
    success(ask(&f, restore()));
    assert_eq!(table(&f, CronSource::User).content, "@daily old-12345\n");
    f.uid = 12346;
    assert_eq!(table(&f, CronSource::User).content, "@daily two\n");
}

#[test]
fn rollback_backs_up_current_first() {
    let f = fixture("@daily old\n");
    success(save(&f, &table(&f, CronSource::User), "@daily new\n"));
    let b = backups(&f);
    assert_eq!((b[0].added, b[0].removed), (1, 1));
    let restore = |backup| {
        ask(
            &f,
            ManageRequest::CronRollback {
                source: CronSource::User,
                backup,
            },
        )
    };
    assert_eq!(error(&restore("../table".into())), ManageError::Invalid);
    success(restore(backups(&f)[0].id.clone()));
    assert_eq!(table(&f, CronSource::User).content, "@daily old\n");
    assert_eq!(backups(&f).len(), 2);
    success(restore(backups(&f)[0].id.clone()));
    assert_eq!(table(&f, CronSource::User).content, "@daily new\n");
}

#[test]
fn save_rejects_when_content_changed() {
    let f = fixture("");
    let t = table(&f, CronSource::User);
    fs::write(f.dir.path().join("table"), "@daily external\n").unwrap();
    assert_eq!(error(&save(&f, &t, "@daily overwrite\n")), ManageError::Conflict);
    assert!(backups(&f).is_empty());
    assert_eq!(table(&f, CronSource::User).content, "@daily external\n");
}

#[test]
fn cron_d_write_keeps_mode_and_owner_via_rename() {
    let f = Fixture::new();
    let path = f.dir.path().join("cron.d/job");
    fs::write(&path, "@daily root old\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let old = fs::metadata(&path).unwrap();
    let t = table(&f, CronSource::File("job".into()));
    success(save(&f, &t, "@daily root updated\n"));
    let new = fs::metadata(&path).unwrap();
    assert_eq!((old.mode(), old.uid(), old.gid()), (new.mode(), new.uid(), new.gid()));
    assert_ne!(old.ino(), new.ino());
    assert_eq!(fs::read_to_string(path).unwrap(), "@daily root updated\n");
}

#[test]
fn user_crontab_via_crontab_stdin() {
    let f = fixture("");
    let content = format!("@daily echo '$(noop)'\n{}", "# data\n".repeat(16000));
    success(save(&f, &table(&f, CronSource::User), &content));
    assert_eq!(f.args(), "-l\n-l\n-\n");
    assert_eq!(fs::read_to_string(f.dir.path().join("table")).unwrap(), content);
    let t = table(&f, CronSource::User);
    fake(
        &f.dir,
        "crontab",
        r#"case "$1" in
-l) /bin/cat "$PATH/table" ;;
-) /bin/cat > "$PATH/table"; echo failed >&2; exit 1 ;;
esac"#,
    );
    assert!(matches!(error(&save(&f, &t, "@daily changed\n")), ManageError::Failed { .. }));
    let b = backups(&f);
    assert_eq!(
        fs::read_to_string(f.dir.path().join("data/cron/12345").join(&b[0].id)).unwrap().len(),
        content.len()
    );
}

#[test]
fn root_crontab_uses_explicit_user() {
    for message in ["no crontab for root", "crontab: no crontab for root"] {
        println!("{message}");
        let f = fixture("");
        fake(
            &f.dir,
            "crontab",
            &format!(
                r#"echo "$*" >> "$PATH/args"
case "$*" in
"-u root -l") echo "{message}" >&2; exit 1 ;;
"-u root -") /bin/cat > "$PATH/root" ;;
*) exit 2 ;;
esac"#
            ),
        );
        success(save(&f, &table(&f, CronSource::Root), "@hourly task\n"));
        assert_eq!(f.args(), "-u root -l\n-u root -l\n-u root -\n", "{message}");
        assert_eq!(fs::read_to_string(f.dir.path().join("root")).unwrap(), "@hourly task\n", "{message}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn mac_cron_list_has_no_timers() {
    let mut f = fixture("@daily work\n");
    let missing = f.dir.path().join("missing");
    let manager = &mut f.server_mut().manager;
    manager.proc.clear();
    manager.cron_dir = missing;
    fake(&f.dir, "systemctl", r#"echo called >> "$PATH/args""#);
    fake(
        &f.dir,
        "crontab",
        r#"echo "$*" >> "$PATH/args"; if [ "$1" = -u ]; then echo '@hourly root-task'; else echo '@daily work'; fi"#,
    );
    let ManageReply::Data { data, truncated: false } = ManageReply::<CronList>::decode(&ask(&f, ManageRequest::CronList)).unwrap() else {
        panic!()
    };
    assert_eq!(data.groups.len(), 2);
    assert_eq!(data.groups[0].entries[0].command, "work");
    assert_eq!(data.groups[1].entries[0].command, "root-task");
    assert_eq!(f.args(), "-l\n-u root -l\n");
    assert!(data.timers.is_empty());
}

#[test]
fn timer_list_and_actions() {
    let f = fixture("@daily work\n");
    fs::write(f.dir.path().join("cron.d/job"), "@reboot daemon init\n").unwrap();
    fake(
        &f.dir,
        "systemctl",
        r#"echo "$*" >> "$PATH/args"
case "$*" in
*list-unit-files*) echo 'daily.timer enabled enabled'; echo 'off.timer disabled disabled'; echo 'chrony-dnssrv@.timer disabled enabled' ;;
*list-timers*) echo 'Fri 2024-01-05 04:00:00 UTC 1h left - - refresh.timer refresh.service'; echo '- - - - gone.timer gone.service' ;;
*show*@.timer*) echo 'Unit name chrony-dnssrv@.timer is neither a valid invocation ID nor unit name.' >&2; exit 1 ;;
*show*backup.service*) printf 'Id=backup.service\nResult=exit-code\n' ;;
*show*) printf 'Id=daily.timer\nUnit=backup.service\nTimersCalendar={ OnCalendar=daily ; next_elapse=tomorrow }\nNextElapseUSecRealtime=tomorrow\nResult=success\n\nId=off.timer\nUnit=off.service\n\nId=refresh.timer\nActiveState=active\nTriggers=refresh.service\nTimersMonotonic={ OnBootSec=1h ; next_elapse=1h }\n\nId=gone.timer\nLoadState=not-found\nActiveState=inactive\n' ;;
esac"#,
    );
    let ManageReply::Data { data, truncated: false } = ManageReply::<CronList>::decode(&ask(&f, ManageRequest::CronList)).unwrap() else {
        panic!()
    };
    assert_eq!(data.groups[0].entries[0].command, "work");
    assert!(matches!(data.groups[1].error, Some(ManageError::Failed { .. })));
    assert_eq!(data.groups[2].source, CronSource::File("job".into()));
    assert_eq!(data.timers.len(), 2);
    let timers = &data.timers[0].timers;
    assert_eq!(timers.len(), 3, "gone.timer is not installed");
    assert_eq!(timers[0].service, "backup.service");
    assert_eq!(timers[0].expression, "daily");
    assert_eq!(timers[0].next.as_deref(), Some("tomorrow"));
    assert_eq!(timers[0].last_result, "exit-code");
    assert_eq!(timers[2].expression, "OnBootSec=1h");
    assert_eq!(timers[2].next.as_deref(), Some("Fri 2024-01-05 04:00:00 UTC"));
    assert_eq!(timers[1].state, ScheduleState::Disabled);
    for action in [TimerAction::Enable, TimerAction::Disable, TimerAction::Run] {
        success(ask(
            &f,
            ManageRequest::TimerAction {
                scope: Scope::User,
                unit: "daily.timer".into(),
                action,
            },
        ));
    }
    for args in ["enable --now -- daily.timer", "disable --now -- daily.timer", "start -- backup.service"] {
        assert!(f.args().contains(&format!("--user {args}")));
    }
    assert_eq!(
        error(&ask(
            &f,
            ManageRequest::TimerAction {
                scope: Scope::System,
                unit: "bad.service".into(),
                action: TimerAction::Run
            }
        )),
        ManageError::Invalid
    );
}

#[test]
fn cron_preview_uses_the_server_schedule_without_a_table() {
    let f = Fixture::new();
    let preview = |expression: &str| ask(&f, ManageRequest::CronPreview { expression: expression.into() });
    let before = crate::now();
    let ManageReply::Data { data, truncated: false } = ManageReply::<Vec<u64>>::decode(&preview("*/15 * * * *")).unwrap() else {
        panic!()
    };
    let schedule = Schedule::parse("*/15 * * * *").unwrap();
    assert_eq!(data.len(), 3);
    assert!(data == schedule.next_runs(before) || data == schedule.next_runs(crate::now()));
    assert_eq!(
        ManageReply::<Vec<u64>>::decode(&preview("@reboot")),
        Ok(ManageReply::Data {
            data: vec![],
            truncated: false
        })
    );
    for invalid in ["*/0 * * * *", "0 0 * 13 *", "* *\n* * *", "@daily echo job"] {
        assert_eq!(error(&preview(invalid)), ManageError::Invalid);
    }
}

#[test]
fn root_caller_sees_no_separate_root_crontab() {
    let mut f = fixture("@daily old\n");
    f.uid = 0;
    let ManageReply::Data { data, .. } = ManageReply::<CronList>::decode(&ask(&f, ManageRequest::CronList)).unwrap() else {
        panic!()
    };
    assert_eq!(data.groups.len(), 1);
    let old = table(&f, CronSource::Root);
    assert_eq!(old.source, CronSource::User);
    success(save(&f, &old, "@daily new\n"));
    let backups = ask(&f, ManageRequest::CronBackups { source: CronSource::Root });
    assert_eq!(backups, ask(&f, ManageRequest::CronBackups { source: CronSource::User }));
    let ManageReply::Data { data, .. } = ManageReply::<Vec<CronBackup>>::decode(&backups).unwrap() else {
        panic!()
    };
    success(ask(
        &f,
        ManageRequest::CronRollback {
            source: CronSource::Root,
            backup: data[0].id.clone(),
        },
    ));
    assert_eq!(table(&f, CronSource::User).content, old.content);
}

#[test]
fn failed_directory_sync_keeps_original_cron() {
    let f = Fixture::new();
    let path = f.dir.path().join("cron.d/job");
    fs::write(&path, "@daily root old\n").unwrap();
    fs::write(path.with_extension("fail-sync"), "").unwrap();
    let t = table(&f, CronSource::File("job".into()));
    assert!(matches!(error(&save(&f, &t, "@daily root updated\n")), ManageError::Failed { .. }));
    assert_eq!(fs::read_to_string(path).unwrap(), "@daily root updated\n");
    let old = fs::read_dir(f.dir.path().join("data/cron/file-job")).unwrap().next().unwrap().unwrap();
    assert_eq!(fs::read_to_string(old.path()).unwrap(), "@daily root old\n");
}

#[test]
fn a_write_during_another_write_is_busy() {
    let f = fixture("@daily echo hi\n");
    let t = table(&f, CronSource::User);
    let guard = f.server.manager.cron_write.lock().unwrap();
    assert_eq!(error(&save(&f, &t, "@daily echo bye\n")), ManageError::Busy);
    drop(guard);
    success(save(&f, &t, "@daily echo bye\n"));
}
