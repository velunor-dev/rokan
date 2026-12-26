//! The wire format is a whole table. Validate every editable field before joining lines,
//! since a newline followed by a second valid job would otherwise pass the agent's parser.
//! Different hosts can have identical tables and digests. Bind the edit to its watch.
//! Only replace a job's own line and its immediately preceding display comment.

use super::*;

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CronEdit {
    Upsert {
        line: Option<u32>,
        expression: String,
        command: String,
        comment: String,
        user: Option<String>,
    },
    Pause {
        line: u32,
        paused: bool,
    },
    Delete {
        line: u32,
    },
}

impl From<wire::CronEntry> for CronEntry {
    fn from(e: wire::CronEntry) -> Self {
        let schedule = parse_cron(e.expression.clone());
        Self {
            summary: schedule.summary(&crate::i18n::current()),
            schedule,
            line: e.line as u32,
            expression: e.expression,
            command: e.command,
            comment: e.comment,
            user: e.user,
            next_runs: e.next_runs,
            state: e.state,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronDraftCheck {
    pub newline: bool,
    pub invalid_user: bool,
    pub blank: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::export(name = "check_cron_draft")]
fn check_cron_draft_ffi(command: &str, comment: &str, user: Option<String>) -> CronDraftCheck {
    check_cron_draft(command, comment, user.as_deref())
}

pub fn check_cron_draft(command: &str, comment: &str, user: Option<&str>) -> CronDraftCheck {
    const BREAKS: [char; 7] = ['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];
    CronDraftCheck {
        newline: command.contains(BREAKS) || comment.contains(BREAKS),
        invalid_user: user.is_some_and(|s| s.is_empty() || s.contains(char::is_whitespace)),
        blank: command.trim().is_empty(),
    }
}

fn single(value: &str) -> bool {
    !value.contains(['\n', '\r', '\0'])
}

pub(super) fn edit(table: &CronTable, change: CronEdit) -> Result<String, ManageFailure> {
    let line = match &change {
        CronEdit::Upsert { line, .. } => *line,
        CronEdit::Pause { line, .. } | CronEdit::Delete { line } => Some(*line),
    };
    let mut text = table.content.clone();
    let mut end = text.len();
    let mut start = end;
    let mut paused = false;
    let mut keep_comment = false;
    if let Some(line) = line {
        let row = table.entries.iter().find(|row| row.line == line).ok_or_else(ManageFailure::invalid)?;
        let mut lines = text.split_inclusive('\n');
        start = lines.by_ref().take(line as usize).map(str::len).sum();
        let raw = lines.next().ok_or_else(ManageFailure::invalid)?;
        end = start + raw.len();
        let marker = "#rokan-paused# ";
        if let CronEdit::Pause { paused, .. } = change {
            let original = raw.trim_start_matches([' ', '\t']);
            if paused && !original.starts_with(marker) {
                text.insert_str(start, marker);
            } else if !paused && original.starts_with(marker) {
                let at = end - original.len();
                text.replace_range(at..at + marker.len(), "");
            }
            return Ok(text);
        }
        paused = row.state == ScheduleState::Paused;
        keep_comment = matches!(&change,CronEdit::Upsert{comment,..} if comment==&row.comment);
        if matches!(&change, CronEdit::Upsert { .. })
            && !keep_comment
            && !row.comment.is_empty()
            && let Some(previous) = text[..start].lines().next_back()
            && previous.trim_start().strip_prefix('#').is_some_and(|s| s.trim() == row.comment)
        {
            start -= previous.len() + 1;
        }
    }
    let mut replacement = String::new();
    if let CronEdit::Upsert {
        expression,
        command,
        comment,
        user,
        ..
    } = change
    {
        if !single(&command) || !single(&comment) {
            return Err(ManageFailure::Invalid {
                message: crate::i18n::t("manage-field-newline"),
            });
        }
        if !single(&expression) || command.trim().is_empty() {
            return Err(ManageFailure::invalid());
        }
        let expression = expression.trim();
        let fields = if expression.starts_with('@') { 1 } else { 5 };
        if expression.split_ascii_whitespace().count() != fields || expression.starts_with('#') || expression.contains('=') {
            return Err(ManageFailure::invalid());
        }
        if start == text.len() && start > 0 && !text.ends_with('\n') {
            replacement.push('\n');
        }
        if !keep_comment && !comment.is_empty() {
            replacement.push_str(&format!("# {comment}\n"));
        }
        if paused {
            replacement.push_str("#rokan-paused# ");
        }
        replacement.push_str(expression);
        replacement.push(' ');
        if matches!(table.source, CronSource::File(_)) {
            let user = user
                .filter(|s| !s.is_empty() && single(s) && !s.contains(char::is_whitespace))
                .ok_or_else(ManageFailure::invalid)?;
            replacement.push_str(&user);
            replacement.push(' ');
        }
        replacement.push_str(&command);
        replacement.push('\n');
    }
    text.replace_range(start..end, &replacement);
    Ok(text)
}

impl ManageModel {
    pub(super) async fn cron_list(&self) -> Result<CronList, ManageFailure> {
        let (list, _) = self.request::<wire::CronList>(ManageRequest::CronList).await?;
        let groups = list
            .groups
            .into_iter()
            .map(|g| {
                let error = g.error.map(ManageFailure::agent);
                CronGroup {
                    source_title: cron_source_title(g.source.clone()),
                    source: g.source,
                    entries: g.entries.into_iter().map(Into::into).collect(),
                    error,
                }
            })
            .collect();
        let timers = list
            .timers
            .into_iter()
            .map(|g| TimerGroup {
                scope: g.scope,
                timers: g
                    .timers
                    .into_iter()
                    .map(|t| Timer {
                        command: format!("{} → {}", t.unit, t.service),
                        unit: t.unit,
                        service: t.service,
                        summary: super::schedule::calendar_summary(&t.expression, &crate::i18n::current()),
                        expression: t.expression,
                        next: t.next.as_deref().and_then(systemd_time),
                        last_result: t.last_result,
                        state: t.state,
                    })
                    .collect(),
                error: g.error.map(ManageFailure::agent),
            })
            .collect();
        Ok(CronList { groups, timers })
    }
    pub(super) async fn cron_read(&self, source: CronSource) -> Result<CronTable, ManageFailure> {
        let access = self.access()?;
        let (t, _) = self.request_on::<wire::CronTable>(access, ManageRequest::CronRead { source }).await?;
        Ok(CronTable {
            watch_id: access.epoch,
            source: t.source,
            content: t.content,
            digest: t.digest,
            entries: t.entries.into_iter().map(Into::into).collect(),
        })
    }
    pub(super) async fn cron_save(&self, table: CronTable, change: CronEdit) -> Result<(), ManageFailure> {
        let access = self.access()?;
        if access.epoch != table.watch_id {
            return Err(ManageFailure::unavailable());
        }
        let content = edit(&table, change)?;
        self.request_on(
            access,
            ManageRequest::CronSave {
                source: table.source,
                digest: table.digest,
                content,
            },
        )
        .await
        .map(|v| v.0)
    }
    pub(super) async fn cron_backups(&self, source: CronSource) -> Result<Vec<CronBackup>, ManageFailure> {
        let (rows, _) = self.request::<Vec<wire::CronBackup>>(ManageRequest::CronBackups { source }).await?;
        Ok(rows
            .into_iter()
            .map(|b| CronBackup {
                id: b.id,
                time: b.time,
                added: b.added as u32,
                removed: b.removed as u32,
            })
            .collect())
    }
    pub(super) async fn cron_rollback(&self, source: CronSource, backup: String) -> Result<(), ManageFailure> {
        self.request(ManageRequest::CronRollback { source, backup }).await.map(|v| v.0)
    }

    pub(super) async fn preview_on(&self, access: Access, expression: String) -> Result<Vec<u64>, ManageFailure> {
        let (runs, _) = self
            .request_on(
                access,
                ManageRequest::CronPreview {
                    expression: expression.clone(),
                },
            )
            .await
            .map_err(|error| {
                if matches!(error, ManageFailure::Invalid { .. }) {
                    let range = super::schedule::range_error(&expression, &crate::i18n::current());
                    return ManageFailure::Invalid {
                        message: range.unwrap_or_else(|| crate::i18n::t("ui-manage-expression-error")),
                    };
                }
                error
            })?;
        Ok(runs)
    }
}
