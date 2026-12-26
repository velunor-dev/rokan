//! Transfer row state, conflict decisions and progress. A paused or failed folder can still
//! have outstanding conflicts. Match replies by conflict number and reevaluate the policy
//! on `Exists` because it may have changed in flight. An answer for the rest is kept per file
//! and only while the conflict still offers it. The rest is the files still open without an answer
//! of their own, so an answer given to one file stays and a file that had failed before asks again
//! when retried. Uploads from `edits.rs` have their own overwrite rules. Saturate totals
//! because sizes come from the server. Reset the speed
//! baseline on restart so a resumed offset never counts as new traffic.
//!
//! shortcut: the conflict shows the target path as the user sees it; when its last component is a
//! symbolic link, overwriting replaces the file it points to (core's rule, as `cp` and `scp` do).
//! Upgrade if users expect the link itself replaced.
//!
//! shortcut: once asked, a target that changes again before the answer is not asked about again;
//! the answer applies to whatever is there then. Upgrade if overwriting a changed target loses data
//! users meant to keep.

use super::Transfers;
use super::list::group;
use super::{ConflictChoice, ConflictPolicy, TransferAction, TransferDirection, TransferEnd, TransferGroup, TransferRow, TransferState, tilde};
use crate::backend::LeftPart;
use crate::errors::file_error_text;
use crate::format;
use crate::i18n::{Arg, Text};
use jiff::tz::TimeZone;
use rokan_core::ssh::{Direction, Discarded, FileError, Route, SessionEvent, TransferEvent};
use std::collections::VecDeque;
use std::iter;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(super) struct Row {
    pub(super) image: Option<super::StagedImage>,
    pub(super) recorded: bool,
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) folder: bool,
    pub(super) local: PathBuf,
    pub(super) remote: String,
    pub(super) listing: Listing,
    pub(super) skipped: Vec<String>,
    pub(super) direction: Direction,
    pub(super) connection: Uuid,
    pub(super) host: String,
    pub(super) route: Route,
    pub(super) from: String,
    pub(super) to: String,
    pub(super) files: Vec<File>,
    pub(super) started: Option<i64>,
    pub(super) finished: Option<i64>,
    pub(super) entered: u64,
    pub(super) rates: VecDeque<u64>,
    pub(super) paused: bool,
    pub(super) stopped: Option<Text>,
    pub(super) promised: bool,
    pub(super) edit: Option<u64>,
}

pub(super) struct File {
    pub(super) name: String,
    pub(super) local: PathBuf,
    pub(super) remote: String,
    pub(super) amount: Amount,
    base: u64,
    window: VecDeque<u64>,
    pub(super) fate: Fate,
    note: Option<Text>,
    pub(super) resumed: bool,
    pub(super) left: Option<Box<dyn LeftPart>>,
    pub(super) answer: Option<ConflictChoice>,
}

pub(super) enum Listing {
    Pending,
    Running(u64),
    Failed(Text),
    Listed,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Amount {
    pub(super) size: Option<u64>,
    moved: u64,
}

pub(super) enum Fate {
    Queued,
    Running(u64, TransferState),
    Done,
    Failed(Text),
    Waiting(Conflict),
    Skipped,
}

pub(super) struct Conflict {
    pub(super) id: u64,
    pub(super) target: String,
    pub(super) existing: String,
    pub(super) incoming: String,
}

const WINDOW: usize = 5;
pub(super) const HISTORY: usize = 60;

impl Transfers {
    #[cfg(feature = "mock")]
    pub(crate) fn backfill_rates(&self) {
        let mut state = self.inner.lock();
        for row in &mut state.rows {
            let rate = row.current();
            if rate > 0 {
                row.rates = (0..HISTORY)
                    .map(|i| rate * [74, 78, 83, 81, 89, 95, 92, 84, 86, 94, 98, 100][i % 12] / 100)
                    .collect();
            }
        }
        drop(state);
        self.inner.notify();
    }
}

impl Row {
    pub(super) fn state(&self) -> TransferState {
        use TransferState::{Done, Failed, Queued, Reconnecting, Running, Verifying, Waiting};
        let holds = |state| self.files.iter().any(|file| file.state() == state);
        match self.listing {
            _ if self.paused => TransferState::Paused,
            Listing::Running(_) => TransferState::Preparing,
            _ if holds(Reconnecting) => Reconnecting,
            _ if holds(Verifying) && !self.folder => Verifying,
            _ if holds(Running) || holds(Verifying) => Running,
            Listing::Failed(_) => Failed,
            _ if self.stopped.is_some() => Failed,
            Listing::Pending => Queued,
            _ => [Queued, Waiting, Failed].into_iter().find(|state| holds(*state)).unwrap_or(Done),
        }
    }

    pub(super) fn error(&self) -> Option<&Text> {
        match &self.listing {
            Listing::Failed(text) => Some(text),
            _ => self.files.iter().find_map(File::error),
        }
    }

    pub(super) fn unsettled(&self) -> bool {
        self.files.iter().any(File::unsettled)
    }

    pub(super) fn others(&self) -> bool {
        self.files.iter().filter(|file| file.unanswered()).count() > 1
    }

    pub(super) fn offers_rest(&self) -> bool {
        super::offer_rest(self.others(), self.edit.is_some())
    }

    pub(super) fn transferred(&self) -> bool {
        self.files.iter().any(|file| matches!(file.fate, Fate::Done))
    }

    pub(super) fn completed(&self) -> bool {
        self.transferred() || self.folder && self.files.is_empty() && self.skipped.is_empty()
    }

    pub(super) fn pausable(&self) -> bool {
        !matches!(
            self.state(),
            TransferState::Done | TransferState::Failed | TransferState::Waiting | TransferState::Paused
        )
    }

    fn actions(&self, state: TransferState) -> Vec<TransferAction> {
        use TransferAction::{CopyRemotePath, Pause, Prioritize, Remove, Resume, Retry, Reveal};
        match state {
            TransferState::Queued => vec![Pause, Prioritize, Remove, CopyRemotePath],
            TransferState::Preparing | TransferState::Running | TransferState::Verifying | TransferState::Reconnecting => {
                vec![Pause, Remove, CopyRemotePath]
            }
            TransferState::Paused => vec![Resume, Remove, CopyRemotePath],
            TransferState::Waiting => vec![TransferAction::Resolve, Remove, CopyRemotePath],
            TransferState::Failed => vec![Retry, Remove, CopyRemotePath],
            TransferState::Done if self.direction == Direction::Download && self.transferred() => vec![Reveal, Remove, CopyRemotePath],
            TransferState::Done => vec![Remove, CopyRemotePath],
        }
    }

    pub(super) fn decision(&self, index: usize, policy: ConflictPolicy) -> ConflictPolicy {
        match self.files[index].answer {
            Some(ConflictChoice::Overwrite) => ConflictPolicy::Overwrite,
            Some(ConflictChoice::Skip) => ConflictPolicy::Skip,
            None if self.edit.is_some() => ConflictPolicy::Ask,
            None => policy,
        }
    }

    pub(super) fn met(&self, index: usize, policy: ConflictPolicy, id: u64, home: &Path) -> Fate {
        let file = &self.files[index];
        match self.decision(index, policy) {
            ConflictPolicy::Ask => Fate::Waiting(Conflict {
                id,
                target: match self.direction {
                    Direction::Upload => file.remote.clone(),
                    Direction::Download => tilde(&file.local, home),
                },
                existing: String::new(),
                incoming: String::new(),
            }),
            ConflictPolicy::Overwrite => Fate::Queued,
            ConflictPolicy::Skip => Fate::Skipped,
        }
    }

    fn total(&self) -> Option<u64> {
        match self.listing {
            Listing::Listed => self.counted().try_fold(0, |sum: u64, file| Some(sum.saturating_add(file.amount.size?))),
            _ => None,
        }
    }

    pub(super) fn moved(&self) -> u64 {
        self.counted().map(File::moved).fold(0, u64::saturating_add)
    }

    fn counted(&self) -> impl Iterator<Item = &File> {
        self.files.iter().filter(|file| !matches!(file.fate, Fate::Skipped))
    }

    fn rate(&self) -> u64 {
        self.files.iter().map(File::rate).fold(0, u64::saturating_add)
    }

    fn current(&self) -> u64 {
        match self.state() {
            TransferState::Running => self.rate(),
            _ => 0,
        }
    }

    pub(super) fn record(&mut self, file: usize) -> bool {
        let lead = self.files.iter().position(|file| matches!(file.fate, Fate::Running(..)));
        let state = self.state();
        if group(state) != TransferGroup::Running || state == TransferState::Reconnecting || lead != Some(file) {
            return false;
        }
        let rate = self.current();
        let same = !self.rates.is_empty() && self.rates.iter().all(|held| *held == rate) && (rate == 0 || self.rates.len() == HISTORY);
        if self.rates.len() == HISTORY {
            self.rates.pop_front();
        }
        self.rates.push_back(rate);
        !same
    }

    pub(super) fn failure(&self, lang: &str) -> Option<Text> {
        match (&self.listing, &self.stopped) {
            (Listing::Failed(reason), _) | (_, Some(reason)) => Some(reason.clone()),
            _ if self.folder => {
                let failed: Vec<&Text> = self.files.iter().filter_map(File::error).collect();
                failed.first().map(|reason| {
                    Text::new("transfer-files-failed")
                        .arg("n", Arg::Num(failed.len() as i64))
                        .arg("reason", Arg::Str(reason.render(lang)))
                })
            }
            _ => self.error().map(|reason| match self.moved() {
                0 => reason.clone(),
                moved => Text::new("transfer-status-failed-part")
                    .arg("reason", Arg::Str(reason.render(lang)))
                    .arg("size", Arg::Str(format::bytes(moved))),
            }),
        }
    }

    pub(super) fn outcome(&self, lang: &str) -> Option<TransferEnd> {
        match self.state() {
            TransferState::Done if self.completed() => Some(TransferEnd::Done),
            TransferState::Done => Some(TransferEnd::Skipped),
            TransferState::Failed => Some(TransferEnd::Failed {
                reason: self.failure(lang).map(|text| text.render(lang)).unwrap_or_default(),
            }),
            _ => None,
        }
    }

    pub(super) fn view(&self, lang: &str, tz: &TimeZone, now: i64, position: Option<u32>) -> TransferRow {
        let state = self.state();
        let actions = self.actions(state);
        let skipped_all = state == TransferState::Done && !self.completed();
        let done_at = match (state, self.finished) {
            (TransferState::Done, Some(time)) if !skipped_all => format::display_date_in(time, now, tz, lang, format::DateStyle::LogFile),
            _ => String::new(),
        };
        let (total, moved, rate) = (self.total(), self.moved(), self.current());
        let status = match state {
            TransferState::Queued => position.map(|n| Text::new("transfer-status-queued").arg("n", Arg::Num(n.into()))),
            TransferState::Running => None,
            TransferState::Verifying => Some(Text::new("transfer-status-verifying")),
            TransferState::Reconnecting => Some(Text::new("transfer-status-reconnecting")),
            TransferState::Paused => Some(Text::new("transfer-status-paused")),
            TransferState::Waiting => Some(Text::new("transfer-status-waiting")),
            TransferState::Preparing => Some(Text::new("transfer-status-preparing")),
            TransferState::Failed => self.failure(lang),
            TransferState::Done if skipped_all => Some(Text::new("ui-transfers-skipped")),
            TransferState::Done => None,
        };
        let percent = match total {
            _ if state == TransferState::Done => (!skipped_all).then_some(100),
            Some(total) if total > 0 => Some((moved as u128 * 100 / total as u128).min(100) as u32),
            _ => None,
        };
        let eta = match super::eta_seconds(total, moved, rate) {
            Some(seconds) => Text::new("transfer-eta")
                .arg("time", Arg::Str(format::remaining_in(seconds, lang)))
                .render(lang),
            _ => String::new(),
        };
        let mut notes: Vec<String> = self.files.iter().filter_map(|file| file.note.as_ref()).map(|note| note.render(lang)).collect();
        let skipped = (self.skipped.len() + self.files.iter().filter(|file| matches!(file.fate, Fate::Skipped)).count()) as u32;
        if skipped > 0 {
            notes.push(Text::new("transfer-note-skipped").arg("n", Arg::Num(skipped.into())).render(lang));
        }
        let name = match (self.folder, &self.listing) {
            (false, _) => self.name.clone(),
            (true, Listing::Listed) => Text::new("transfer-folder-name")
                .arg("name", Arg::Str(self.name.clone()))
                .arg("n", Arg::Num(self.files.len() as i64))
                .render(lang),
            (true, _) => format!("{}/", self.name),
        };
        TransferRow {
            id: self.id.to_string(),
            name,
            folder: self.folder,
            direction: match self.direction {
                Direction::Upload => TransferDirection::Upload,
                Direction::Download => TransferDirection::Download,
            },
            connection: self.connection.to_string(),
            host: self.host.clone(),
            from: self.from.clone(),
            to: self.to.clone(),
            state,
            tone: super::transfer_tone(state),
            status: status.map_or_else(|| done_at.clone(), |text| text.render(lang)),
            note: notes.join(" · "),
            total,
            moved,
            rate,
            started: self.started,
            finished: self.finished,
            done_at,
            size: total.map(format::bytes).unwrap_or_default(),
            percent,
            speed: speed(rate),
            eta,
            rates: match self.rates.len() {
                0 => Vec::new(),
                n => iter::repeat_n(None, HISTORY - n).chain(self.rates.iter().copied().map(Some)).collect(),
            },
            average: speed(
                self.rates
                    .iter()
                    .fold(0, |sum: u64, rate| sum.saturating_add(*rate))
                    .checked_div(self.rates.len() as u64)
                    .unwrap_or(0),
            ),
            transferred: format::bytes(moved),
            primary: actions.first().copied().filter(|&action| action != TransferAction::Remove),
            actions,
        }
    }
}

impl File {
    pub(super) fn new(name: String, local: PathBuf, remote: String, size: Option<u64>) -> File {
        File {
            name,
            local,
            remote,
            amount: Amount { size, moved: 0 },
            base: 0,
            window: VecDeque::new(),
            fate: Fate::Queued,
            note: None,
            resumed: false,
            left: None,
            answer: None,
        }
    }

    fn state(&self) -> TransferState {
        match self.fate {
            Fate::Queued => TransferState::Queued,
            Fate::Running(_, stage) => stage,
            Fate::Done | Fate::Skipped => TransferState::Done,
            Fate::Failed(_) => TransferState::Failed,
            Fate::Waiting(_) => TransferState::Waiting,
        }
    }

    fn moved(&self) -> u64 {
        match self.fate {
            Fate::Done => self.amount.size.unwrap_or(self.amount.moved),
            _ => self.amount.moved,
        }
    }

    pub(super) fn rate(&self) -> u64 {
        self.window
            .iter()
            .fold(0, |sum: u64, delta| sum.saturating_add(*delta))
            .checked_div(self.window.len() as u64)
            .unwrap_or(0)
    }

    pub(super) fn sample(&mut self, moved: u64) {
        if self.window.len() == WINDOW {
            self.window.pop_front();
        }
        self.window.push_back(moved.saturating_sub(self.base));
        (self.base, self.amount.moved) = (moved, moved);
    }

    pub(super) fn error(&self) -> Option<&Text> {
        match &self.fate {
            Fate::Failed(text) => Some(text),
            _ => None,
        }
    }

    pub(super) fn conflict(&self) -> Option<&Conflict> {
        match &self.fate {
            Fate::Waiting(conflict) => Some(conflict),
            _ => None,
        }
    }

    fn unsettled(&self) -> bool {
        matches!(self.fate, Fate::Queued | Fate::Running(..) | Fate::Waiting(_))
    }

    pub(super) fn unanswered(&self) -> bool {
        self.unsettled() && self.answer.is_none()
    }

    pub(super) fn answer(&mut self, choice: ConflictChoice) {
        self.answer = Some(choice);
        if self.conflict().is_some() {
            self.fate = match choice {
                ConflictChoice::Overwrite => Fate::Queued,
                ConflictChoice::Skip => Fate::Skipped,
            };
        }
    }

    pub(super) fn apply(&mut self, event: TransferEvent) {
        let stage = match event {
            TransferEvent::Started { total, offset, discarded } => {
                self.amount = Amount {
                    size: Some(total),
                    moved: offset,
                };
                self.base = offset;
                self.window.clear();
                self.resumed = offset > 0;
                self.note = match discarded {
                    Some(Discarded::Unverifiable) => Some(Text::new("transfer-note-restarted-unverifiable")),
                    Some(Discarded::Mismatch) => Some(Text::new("transfer-note-restarted-mismatch")),
                    None => (offset > 0).then(|| Text::new("transfer-note-resumed").arg("size", Arg::Str(format::bytes(offset)))),
                };
                return;
            }
            TransferEvent::Verifying => TransferState::Verifying,
            TransferEvent::Session(event @ (SessionEvent::Disconnected(_) | SessionEvent::Reconnecting { .. } | SessionEvent::Reconnected)) => {
                self.window.clear();
                match event {
                    SessionEvent::Reconnected => TransferState::Running,
                    _ => TransferState::Reconnecting,
                }
            }
            TransferEvent::Session(_) | TransferEvent::Finished(_) => return,
        };
        if let Fate::Running(_, now) = &mut self.fate {
            *now = stage;
        }
    }

    pub(super) fn end(&mut self, moved: u64, result: Option<Result<(), FileError>>, left: Option<Box<dyn LeftPart>>, met: Fate) {
        self.window.clear();
        self.amount.moved = moved;
        match result {
            Some(Ok(())) => (self.fate, self.left) = (Fate::Done, None),
            Some(Err(FileError::Exists)) => (self.fate, self.left) = (met, left.or(self.left.take())),
            Some(Err(e)) => (self.fate, self.left) = (Fate::Failed(file_error_text(&e)), left.or(self.left.take())),
            None => (self.fate, self.left) = (Fate::Queued, left.or(self.left.take())),
        }
    }
}

pub(super) fn speed(rate: u64) -> String {
    match rate {
        0 => String::new(),
        _ => format!("{}/s", format::bytes(rate)),
    }
}
