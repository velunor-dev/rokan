//! File offsets are absolute. Keep raw bytes across page boundaries and inspect only new
//! bytes for NUL. Prepended counts journal entries or file bytes for viewport anchoring.
//! Tail eviction also bumps the file revision so clients that only support prefix insertion replace the window.
//! A gap invalidates the identity before another follow can be attached.
use super::*;
use crate::i18n::t;
use rokan_core::zone;

const JOURNAL: usize = 5000;
const CHUNK: usize = 256 << 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum JournalInterval {
    QuarterHour,
    #[default]
    Hour,
    Today,
    Custom,
}

#[derive(Clone, Copy)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum OutputSource {
    File,
    Install,
    Renew,
    Plugin,
}

#[derive(Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OutputBlock {
    pub version: u64,
    pub first: u64,
    pub next: u64,
    pub bytes: Vec<u8>,
    pub truncated: bool,
}

#[derive(Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct JournalBlock {
    pub version: u64,
    pub entries: Vec<JournalEntry>,
}

#[derive(Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MatchBlock {
    pub version: u64,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LogPane {
    pub files_mode: bool,
    pub path: Option<String>,
    pub binary_message: Option<String>,
    pub loaded_bytes: u64,
    pub earlier: bool,
    pub interval: JournalInterval,
    pub filter: JournalFilter,
    pub version: u64,
    pub journal_count: u32,
    pub match_count: Option<u32>,
    pub first: u64,
    pub file_revision: u64,
    pub journal_revision: u64,
    pub journal_first: u64,
    pub prepended: u32,
    pub files_version: u64,
    pub matches_version: u64,
}

impl Default for LogPane {
    fn default() -> Self {
        Logs::default().pane(false)
    }
}

#[derive(Default)]
pub(super) struct Logs {
    pub version: u64,
    files: Vec<LogFile>,
    files_version: u64,
    path: Option<String>,
    explicit: Option<String>,
    identity: Option<String>,
    offset: u64,
    bytes: Vec<u8>,
    binary: bool,
    file_revision: u64,
    journal: Vec<JournalEntry>,
    journal_revision: u64,
    journal_first: u64,
    prepended: u32,
    journal_gap: bool,
    file_gap: bool,
    cursor: Option<String>,
    interval: JournalInterval,
    filter: Option<JournalFilter>,
    matches: Option<Vec<String>>,
    matches_version: u64,
    search: u64,
    #[cfg(any(test, feature = "mock"))]
    pub(super) sample_time: Option<u64>,
}

impl Logs {
    fn filter(&self) -> JournalFilter {
        self.filter.clone().unwrap_or(JournalFilter {
            scope: ManageScope::System,
            unit: None,
            priority: None,
            since: None,
            until: None,
            keyword: None,
        })
    }

    fn pane(&self, files_mode: bool) -> LogPane {
        LogPane {
            files_mode,
            path: self.path.clone(),
            binary_message: self.binary.then(|| t("ui-manage-binary-log")),
            loaded_bytes: self.bytes.len() as u64,
            earlier: if files_mode { self.offset > 0 } else { self.cursor.is_some() },
            interval: self.interval,
            filter: self.filter(),
            version: self.version,
            journal_count: self.journal.len() as u32,
            match_count: self.matches.as_ref().map(|v| v.len() as u32),
            first: self.offset,
            file_revision: self.file_revision,
            journal_revision: self.journal_revision,
            journal_first: self.journal_first,
            prepended: self.prepended,
            files_version: self.files_version,
            matches_version: self.matches_version,
        }
    }

    pub fn cleared(&self) -> Self {
        Self {
            version: self.version + 1,
            file_revision: self.file_revision + 1,
            journal_revision: self.journal_revision + 1,
            files_version: self.files_version + 1,
            matches_version: self.matches_version + 1,
            #[cfg(any(test, feature = "mock"))]
            sample_time: self.sample_time,
            ..Default::default()
        }
    }
    pub fn clear_matches(&mut self) {
        self.search += 1;
        if self.matches.take().is_some() {
            self.matches_version += 1;
            self.version += 1;
        }
    }
    fn listed(&self, path: &str) -> bool {
        self.files.iter().any(|f| f.path == path && !f.compressed)
    }
    fn reset_file(&mut self, path: Option<String>) {
        self.prepended = 0;
        self.file_gap = false;
        self.clear_matches();
        if self.path != path || self.identity.is_some() || !self.bytes.is_empty() {
            self.path = path;
            self.identity = None;
            self.offset = 0;
            self.binary = false;
            self.bytes.clear();
            self.version += 1;
            self.file_revision += 1;
        }
    }
    fn set_filter(&mut self, interval: JournalInterval, filter: JournalFilter) {
        self.interval = interval;
        self.filter = Some(filter);
        self.journal.clear();
        self.cursor = None;
        self.journal_gap = false;
        self.journal_first = 0;
        self.prepended = 0;
        self.journal_revision += 1;
        self.version += 1;
    }
    fn end(&self) -> u64 {
        self.offset + self.bytes.len() as u64
    }
    pub fn site_log(&self, file: &str) -> Option<String> {
        let path = file.strip_prefix("/var/log/").unwrap_or(file);
        if let Some(f) = self.files.iter().find(|f| f.path == path) {
            return (f.readable && !f.compressed).then(|| path.into());
        }
        log_name(file).map(Into::into)
    }
}

pub(crate) fn log_name(file: &str) -> Option<&str> {
    let path = file.strip_prefix("/var/log/")?;
    (path.split('/').count() <= 2
        && !path.ends_with(".gz")
        && !path.chars().any(char::is_control)
        && path.split('/').all(|s| !matches!(s, "" | "." | "..") && !s.starts_with('-')))
    .then_some(path)
}

impl Page {
    pub(super) fn append_journal(&mut self, page: JournalPage) -> bool {
        if page.entries.is_empty() {
            return false;
        }
        let l = &mut self.logs;
        l.journal.extend(page.entries);
        let n = l.journal.len().saturating_sub(JOURNAL);
        if n > 0 {
            l.journal.drain(..n);
            l.journal_first += n as u64;
            l.cursor = None;
            self.truncated = true;
        }
        l.version += 1;
        true
    }
    pub(super) fn append_file(&mut self, r: LogRange) -> bool {
        let l = &mut self.logs;
        if l.identity.as_ref() != Some(&r.identity) || r.offset != l.end() || r.bytes.is_empty() || r.offset.checked_add(r.bytes.len() as u64).is_none() {
            return false;
        }
        l.binary |= r.bytes.contains(&0);
        l.bytes.extend(r.bytes);
        let n = l.bytes.len().saturating_sub(4 * CHUNK);
        if n > 0 {
            l.bytes.drain(..n);
            l.offset += n as u64;
            self.truncated = true;
        }
        l.version += 1;
        true
    }
}

pub(super) fn rows<T: Clone>(values: &[T], offset: u32, limit: u32) -> Vec<T> {
    let start = (offset as usize).min(values.len());
    values[start..(start + limit.min(200) as usize).min(values.len())].to_vec()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn log_state(&self) -> LogPane {
        self.visible(|s| s.page.logs.pane(s.page.files || !self.linux(s)))
    }
    pub fn log_files(&self) -> Vec<LogFile> {
        self.visible(|s| s.page.logs.files.clone())
    }
    pub fn journal_rows(&self, offset: u32, limit: u32) -> JournalBlock {
        self.visible(|s| JournalBlock {
            version: s.page.logs.version,
            entries: rows(&s.page.logs.journal, offset, limit),
        })
    }
    pub fn match_rows(&self, offset: u32, limit: u32) -> MatchBlock {
        self.visible(|s| MatchBlock {
            version: s.page.logs.version,
            lines: rows(s.page.logs.matches.as_deref().unwrap_or_default(), offset, limit),
        })
    }
    pub fn text_block(&self, source: OutputSource, offset: u64, limit: u32) -> OutputBlock {
        self.visible(|s| {
            let l = &s.page.logs;
            let jobs = &s.jobs;
            let plugin;
            let (version, first, data, truncated) = match source {
                OutputSource::File => (l.version, l.offset, l.bytes.as_slice(), s.page.truncated),
                OutputSource::Install if jobs.packages.job.as_ref().is_some_and(|j| jobs::home(j.package) == s.page.section) => {
                    jobs.install_output.block(jobs.package_version)
                }
                OutputSource::Renew if s.page.section == ManageSection::Certs && jobs.renewal.job.is_some() => jobs.renew_output.block(jobs.renewal_version),
                OutputSource::Plugin if s.page.section == ManageSection::Plugins => {
                    plugin = s.plugin_output();
                    match &plugin {
                        Some((version, first, data, truncated)) => (*version, *first, &**data, *truncated),
                        None => (s.plugin_output_version, 0, &[][..], false),
                    }
                }
                _ => return OutputBlock::default(),
            };
            let start = (offset.saturating_sub(first) as usize).min(data.len());
            let end = (start + (limit as usize).min(CHUNK)).min(data.len());
            OutputBlock {
                version,
                first,
                next: first + end as u64,
                bytes: data[start..end].to_vec(),
                truncated,
            }
        })
    }
    pub fn show_site_log(&self) {
        self.change(|s| {
            let Some(path) = s.site_log().filter(|_| s.page.section == ManageSection::Sites) else {
                return false;
            };
            s.open_log(path);
            true
        });
    }
    pub fn show_service_logs(&self, service: &Service) {
        self.change(|s| {
            if s.page.section != ManageSection::Services || !self.linux(s) {
                return false;
            }
            s.open_journal(service.scope, service.unit.clone());
            true
        });
    }
    pub fn set_journal_filter(&self, interval: JournalInterval, filter: JournalFilter) {
        self.change(|s| {
            if !self.linux(s) {
                return false;
            }
            let l = &s.page.logs;
            if l.interval == interval && l.filter() == filter || s.page.section != ManageSection::Logs || s.page.files {
                return false;
            }
            s.begin_log();
            s.page.begin(Scope::Logs);
            s.page.truncated = false;
            s.page.logs.set_filter(interval, filter);
            true
        });
    }

    pub fn query_journal(&self, older: bool) -> Arc<ManageWork> {
        self.read(
            Scope::Logs,
            |s| {
                if !self.linux(s) || s.page.files || s.page.section != ManageSection::Logs || older && s.page.logs.cursor.is_none() {
                    return None;
                }
                Some(s.begin_log())
            },
            move |m| async move { m.query(older).await },
        )
    }
    pub fn read_file(&self, name: String, older: bool) -> Arc<ManageWork> {
        self.read(
            Scope::Logs,
            |s| {
                let l = &s.page.logs;
                if s.page.section != ManageSection::Logs
                    || !s.page.files && self.linux(s)
                    || !l.listed(&name)
                    || older && (l.path.as_ref() != Some(&name) || l.offset == 0)
                {
                    return None;
                }
                let changed = s.begin_log();
                let l = &mut s.page.logs;
                let version = l.version;
                l.clear_matches();
                if !older {
                    l.reset_file(Some(name.clone()));
                }
                Some(changed || l.version != version)
            },
            |m| {
                let path = name.clone();
                async move {
                    m.load_file(path, older, false).await;
                }
            },
        )
    }
    pub fn invalidate_search(&self) {
        self.change(|s| {
            let l = &mut s.page.logs;
            let changed = l.matches.is_some();
            l.clear_matches();
            changed
        });
    }
    pub fn search_file(&self, keyword: String) -> Arc<ManageWork> {
        let input = std::cell::Cell::new(None);
        self.read(
            Scope::Search,
            |s| {
                let l = &s.page.logs;
                if s.page.section != ManageSection::Logs || !s.page.files && self.linux(s) || !l.listed(l.path.as_ref()?) {
                    return None;
                }
                let changed = s.page.issue.take().is_some();
                let matches = s.page.logs.matches.is_some();
                s.page.logs.clear_matches();
                input.set(Some((s.page.logs.path.clone()?, s.page.logs.search)));
                Some(changed || matches)
            },
            |m| {
                let input = input.take();
                async move {
                    let Some((path, generation)) = input else { return };
                    if keyword.is_empty() {
                        return;
                    }
                    let result = m.log_search(path.clone(), keyword).await;
                    m.change(|s| {
                        if s.page.logs.search != generation || s.page.logs.path.as_ref() != Some(&path) {
                            return false;
                        }
                        match result {
                            Ok(r) => {
                                s.page.logs.matches = Some(r.lines);
                                s.page.logs.matches_version += 1;
                                s.page.logs.version += 1;
                                s.page.truncated = r.truncated;
                            }
                            Err(e) => {
                                s.page.error(e);
                            }
                        }
                        true
                    })
                }
            },
        )
    }
    pub fn set_following(&self, on: bool) {
        if !on {
            self.change(|s| {
                let log = &mut s.streams[Stream::Log as usize];
                let active = log.active();
                log.stop();
                active
            });
            return;
        }
        let Ok(access) = self.access() else { return };
        let mut s = self.inner.state.lock().unwrap();
        if s.epoch != access.epoch || s.page.section != ManageSection::Logs || s.streams[Stream::Log as usize].active() {
            return;
        }
        let file = s.page.files || !self.linux(&s);
        let l = &mut s.page.logs;
        if file && l.identity.is_none() {
            return;
        }
        let reload = if file { l.file_gap } else { l.journal_gap };
        l.clear_matches();
        s.streams[Stream::Log as usize].resuming = true;
        s.page.issue = None;
        let m = Self {
            inner: self.inner.clone(),
            bound: Some((access, s.page.begin(Scope::Logs), Scope::Logs)),
        };
        drop(s);
        self.inner.core.notify(ModelId::Manage);
        if !reload {
            return m.resume(file);
        }
        self.inner.core.spawn(async move {
            if file {
                if let Some(path) = m.inspect(|s| s.page.logs.path.clone()).flatten() {
                    m.load_file(path, false, true).await;
                }
            } else {
                m.query(false).await;
                let mut loaded = false;
                m.change(|s| {
                    if s.page.issue.is_some() {
                        s.streams[Stream::Log as usize].resuming = false;
                    } else {
                        loaded = true;
                        s.page.error(ManageFailure::Failed { message: t("ui-manage-gap") });
                    }
                    true
                });
                if loaded {
                    m.resume(false)
                }
            }
        });
    }
}

#[cfg(any(test, feature = "mock"))]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn set_sample_time(&self, seconds: Option<u64>) {
        self.inner.state.lock().unwrap().page.logs.sample_time = seconds;
    }
}

impl State {
    fn begin_log(&mut self) -> bool {
        let log = &mut self.streams[Stream::Log as usize];
        let active = log.active();
        log.stop();
        self.page.issue.take().is_some() || active
    }
}

impl ManageModel {
    fn resume(&self, file: bool) {
        let Some(request) = self
            .inspect(|s| {
                if !s.streams[Stream::Log as usize].resuming {
                    return None;
                }
                let l = &s.page.logs;
                if file {
                    Some(ManageRequest::LogFollow {
                        path: l.path.clone()?,
                        offset: Some(l.end()),
                        identity: Some(l.identity.clone()?),
                    })
                } else {
                    let mut filter = l.filter();
                    filter.since = None;
                    filter.until = None;
                    Some(ManageRequest::JournalFollow { filter })
                }
            })
            .flatten()
        else {
            return;
        };
        if let Err(e) = self.follow(Stream::Log, request) {
            self.change(|s| {
                s.streams[Stream::Log as usize].resuming = false;
                s.page.error(e);
                true
            });
        }
    }
    pub(super) fn reload_gap(&self, id: tokio::task::Id) {
        self.read(
            Scope::Logs,
            |s| {
                if s.streams[Stream::Log as usize].job.as_ref()?.id() != id {
                    return None;
                }
                let path = s.page.logs.path.clone()?;
                s.begin_log();
                s.streams[Stream::Log as usize].resuming = true;
                s.page.logs.reset_file(Some(path));
                Some(true)
            },
            |m| async move {
                if let Some(path) = m.inspect(|s| s.page.logs.path.clone()).flatten() {
                    m.load_file(path, false, true).await;
                }
            },
        );
    }

    pub(super) async fn load_journal(&self) {
        if let Some(m) = self.begin(Scope::Logs) {
            m.query(false).await
        }
    }
    async fn query(&self, older: bool) {
        let Some((mut filter, interval, cursor, now)) = self.inspect(|s| {
            let l = &s.page.logs;
            let now = crate::monitor::now() / 1000;
            #[cfg(any(test, feature = "mock"))]
            let now = l.sample_time.unwrap_or(now);
            (l.filter(), l.interval, l.cursor.clone(), now)
        }) else {
            return;
        };
        if !older && interval != JournalInterval::Custom {
            filter.since = Some(match interval {
                JournalInterval::QuarterHour => now.saturating_sub(900),
                JournalInterval::Today => jiff::Timestamp::from_second(now as i64)
                    .and_then(|v| v.to_zoned_datetime(zone::system()).start_of_day())
                    .map_or(0, |v| v.timestamp().as_second().max(0) as u64),
                _ => now.saturating_sub(3600),
            });
            filter.until = None;
        }
        let result = self.journal_query(filter.clone(), if older { cursor } else { None }).await;
        self.change(|s| {
            let p = &mut s.page;
            let l = &mut p.logs;
            let mut changed = l.filter() != filter;
            l.filter = Some(filter);
            match result {
                Ok(r) => {
                    let mut entries = r.page.entries;
                    let cursor = if entries.is_empty() { None } else { r.page.cursor };
                    let new_entries = if older { !entries.is_empty() } else { l.journal != entries };
                    if !older {
                        l.journal_gap = false;
                    }
                    if new_entries {
                        l.prepended = if older { entries.len().min(JOURNAL) as u32 } else { 0 };
                        if older {
                            let keep = JOURNAL.saturating_sub(entries.len());
                            l.journal_gap |= l.journal.len() > keep;
                            l.journal.truncate(keep);
                            entries.append(&mut l.journal);
                            entries.truncate(JOURNAL);
                        }
                        l.journal = entries;
                        l.journal_revision += 1;
                        l.journal_first = 0;
                        changed = true;
                    }
                    let truncated = r.truncated && cursor.is_none() || l.journal_gap;
                    changed |= l.cursor != cursor || p.truncated != truncated;
                    l.cursor = cursor;
                    p.truncated = truncated;
                }
                Err(e) => {
                    if !older && (!l.journal.is_empty() || l.cursor.is_some()) {
                        l.prepended = 0;
                        l.journal.clear();
                        l.cursor = None;
                        l.journal_first = 0;
                        l.journal_revision += 1;
                        changed = true;
                    }
                    if changed {
                        l.version += 1;
                    }
                    return p.error(e) || changed;
                }
            }
            if changed {
                l.version += 1;
            }
            changed
        });
    }

    async fn load_file(&self, name: String, mut older: bool, resume: bool) {
        let mut gap = resume;
        loop {
            let Some(offset) = self.inspect(|s| s.page.logs.offset) else { return };
            let len = if older { offset.min(CHUNK as u64) } else { CHUNK as u64 };
            let result = self.log_read(name.clone(), older.then(|| offset - len), len as u32).await;
            let mut retry = false;
            let mut loaded = false;
            self.change(|s| {
                let p = &mut s.page;
                let l = &mut p.logs;
                match result {
                    Ok(r) => {
                        let mut range = r.range;
                        let end = range.offset.checked_add(range.bytes.len() as u64);
                        if older && (l.identity.as_ref() != Some(&range.identity) || end != Some(l.offset) || range.bytes.is_empty()) {
                            l.reset_file(Some(name.clone()));
                            retry = true;
                            return true;
                        }
                        if end.is_none() {
                            s.streams[Stream::Log as usize].resuming = false;
                            p.error(ManageFailure::invalid());
                            return true;
                        }
                        if !older {
                            l.prepended = 0;
                            l.file_gap = false;
                            if !resume
                                && l.identity.as_ref() == Some(&range.identity)
                                && l.offset == range.offset
                                && l.bytes == range.bytes
                                && l.binary == range.bytes.contains(&0)
                            {
                                let changed = p.truncated != r.truncated;
                                p.truncated = r.truncated;
                                return changed;
                            }
                            l.binary = false;
                            l.file_revision += 1;
                        }
                        l.binary |= range.bytes.contains(&0);
                        if older {
                            l.prepended = range.bytes.len() as u32;
                            let keep = (4 * CHUNK).saturating_sub(range.bytes.len());
                            if l.bytes.len() > keep {
                                l.file_gap = true;
                                l.file_revision += 1;
                                l.bytes.truncate(keep);
                            }
                            range.bytes.append(&mut l.bytes);
                        }
                        l.identity = Some(range.identity);
                        l.offset = range.offset;
                        l.bytes = range.bytes;
                        l.version += 1;
                        p.truncated = r.truncated || l.file_gap;
                        if gap {
                            p.error(ManageFailure::Failed {
                                message: t("ui-manage-file-gap"),
                            });
                        }
                        loaded = true;
                    }
                    Err(e) => {
                        s.streams[Stream::Log as usize].resuming = false;
                        if !older {
                            l.reset_file(Some(name.clone()));
                        }
                        p.error(e);
                    }
                }
                true
            });
            if !retry {
                if loaded && resume {
                    self.resume(true);
                }
                return;
            }
            older = false;
            gap = true;
        }
    }

    pub(super) async fn load_files(&self, open: bool) {
        if let Some(m) = self.begin(Scope::Logs) {
            m.refresh_files(open).await
        }
    }
    async fn refresh_files(&self, open: bool) {
        let result = self.log_list().await;
        let mut candidates = vec![];
        let mut selected = None;
        self.change(|s| {
            let list = match result {
                Ok(v) => v,
                Err(e) => {
                    if open {
                        s.page.error(e);
                        return true;
                    }
                    return false;
                }
            };
            let version = s.page.logs.version;
            let log = s.site_log();
            if s.page.logs.files != list.files {
                let l = &mut s.page.logs;
                l.files = list.files;
                l.files_version += 1;
                l.version += 1;
                s.page.site_version += u64::from(log != s.site_log());
            }
            let p = &mut s.page;
            let l = &mut p.logs;
            if !open {
                return version != l.version;
            }
            let changed = p.truncated != list.truncated && !l.path.as_ref().is_some_and(|path| l.listed(path));
            if changed {
                p.truncated = list.truncated;
            }
            if let Some(path) = &l.path
                && (l.listed(path) || l.explicit.as_ref() == Some(path))
            {
                selected = Some(path.clone());
            }
            if selected.is_none() {
                l.reset_file(None);
            } else {
                l.clear_matches();
            }
            if l.path.is_none() {
                candidates = list.default_paths;
            }
            changed || version != l.version
        });
        if let Some(path) = selected {
            self.load_file(path, false, false).await;
            return;
        }
        for path in candidates {
            let result = self.log_read(path.clone(), None, CHUNK as u32).await;
            if matches!(&result,Ok(r) if r.range.bytes.contains(&0)) {
                continue;
            }
            self.change(|s| {
                match result {
                    Ok(r) if r.range.offset.checked_add(r.range.bytes.len() as u64).is_some() => {
                        let l = &mut s.page.logs;
                        l.path = Some(path);
                        l.identity = Some(r.range.identity);
                        l.offset = r.range.offset;
                        l.bytes = r.range.bytes;
                        l.version += 1;
                        s.page.truncated = r.truncated;
                    }
                    Ok(_) => {
                        s.page.error(ManageFailure::invalid());
                    }
                    Err(e) => {
                        s.page.error(e);
                    }
                }
                true
            });
            break;
        }
    }
}

impl State {
    pub(super) fn open_log(&mut self, path: String) {
        self.leave_section();
        self.page.section = ManageSection::Logs;
        self.page.files = true;
        self.page.logs.explicit = Some(path.clone());
        self.page.logs.reset_file(Some(path));
    }
    pub(super) fn open_journal(&mut self, scope: ManageScope, unit: String) {
        self.leave_section();
        self.page.section = ManageSection::Logs;
        self.page.files = false;
        let filter = JournalFilter {
            scope,
            unit: Some(unit),
            priority: None,
            since: None,
            until: None,
            keyword: None,
        };
        self.page.logs.set_filter(JournalInterval::Hour, filter);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn journal_with_an_earlier_page_is_not_partial() {
        crate::testing::set_clock(1_795_932_120_000);
        let (_app, mock, m) = super::super::tests::available(0).await;
        mock.earlier_journal(crate::backend::mock::SHOWCASE_HOSTS[0]);
        m.select_section(ManageSection::Logs);
        m.refresh(false).wait().await;
        assert!(m.log_state().earlier);
        assert!(!m.state().truncated);
    }

    #[tokio::test(start_paused = true)]
    async fn older_windows_evict_newest_and_resume_at_tail() {
        use crate::testing::until;
        crate::testing::set_clock(1_795_932_120_000);
        let (_app, _, m) = super::super::tests::available(0).await;
        m.select_section(ManageSection::Logs);
        m.refresh(false).wait().await;
        let rows = m.journal_rows(0, 200).entries;
        let mut marker = rows[0].clone();
        marker.message = "old window".into();
        m.inner.state.lock().unwrap().page.logs.journal = vec![marker; 5000];
        for _ in 0..3 {
            m.inner.state.lock().unwrap().page.logs.cursor = Some("earlier".into());
            m.query_journal(true).wait().await;
            assert_eq!(m.log_state().journal_count, 5000);
            assert_eq!(m.log_state().prepended as usize, rows.len());
            assert_eq!(m.journal_rows(0, rows.len() as u32).entries, rows);
            assert!(m.state().truncated && !m.log_state().earlier);
        }
        m.set_following(true);
        until("journal resumed", || m.log_state().journal_count as usize == rows.len() + 1).await;
        assert_eq!(m.state().issue.unwrap().message, t("ui-manage-gap"));
        m.set_following(false);
        m.set_files_mode(true);
        m.refresh(false).wait().await;
        let name = m.log_state().path.unwrap();
        let tail = m.text_block(OutputSource::File, 0, CHUNK as u32).bytes;
        for _ in 0..3 {
            let revision = m.log_state().file_revision;
            {
                let mut s = m.inner.state.lock().unwrap();
                let l = &mut s.page.logs;
                l.offset = tail.len() as u64;
                l.bytes.resize(4 * CHUNK, b'x');
            }
            m.read_file(name.clone(), true).wait().await;
            let p = m.log_state();
            assert!(p.file_revision > revision);
            assert_eq!((p.first, p.loaded_bytes), (0, (4 * CHUNK) as u64));
            assert!(m.state().truncated && !p.earlier);
            assert_eq!(p.prepended as usize, tail.len());
            assert_eq!(m.text_block(OutputSource::File, 0, tail.len() as u32).bytes, tail);
        }
        m.set_following(true);
        until("file resumed", || {
            m.log_state().loaded_bytes < CHUNK as u64 && m.log_state().loaded_bytes > tail.len() as u64
        })
        .await;
        assert_eq!(m.state().issue.unwrap().message, t("ui-manage-file-gap"));
        m.set_following(false);
    }

    #[tokio::test(start_paused = true)]
    async fn output_blocks_preserve_utf8_and_eviction_keeps_binary_detection() {
        let (_app, _, model) = super::super::tests::available(0).await;
        let text = "e\u{301}👩‍💻".repeat(400);
        {
            let mut s = model.inner.state.lock().unwrap();
            let l = &mut s.page.logs;
            l.offset = 42;
            l.identity = Some("id".into());
            l.bytes = text.as_bytes().to_vec();
        }
        let mut data = vec![];
        let mut offset = 42;
        while data.len() < text.len() {
            let block = model.text_block(OutputSource::File, offset, 5);
            assert_eq!(block.first, 42);
            data.extend(block.bytes);
            offset = block.next;
        }
        assert_eq!(String::from_utf8(data).unwrap(), text);
        let mut s = model.inner.state.lock().unwrap();
        for bytes in [vec![0], vec![1; 4 * CHUNK]] {
            assert!(s.page.append_file(LogRange {
                identity: "id".into(),
                offset,
                bytes
            }));
            offset = s.page.logs.end();
        }
        assert!(s.page.truncated && s.page.logs.binary && !s.page.logs.bytes.contains(&0));
        assert_eq!(s.page.logs.bytes.len(), 4 * CHUNK);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_file_list_reaches_the_site_when_its_log_changes() {
        let (_app, _, m) = super::super::tests::available(0).await;
        m.select_section(ManageSection::Sites);
        m.refresh(false).wait().await;
        m.select_site(&m.sites_pane(0).list.unwrap().sites[1]).wait().await;
        let log = m.sites_pane(0).log.unwrap();
        for unreadable in [false, true] {
            let before = {
                let mut s = m.inner.state.lock().unwrap();
                let mut file = s.page.logs.files[0].clone();
                if unreadable {
                    file.path = log.clone();
                    file.readable = false;
                    s.page.logs.files.push(file);
                    assert_eq!(s.site_log(), None);
                } else {
                    s.page.logs.files[0].size += 1;
                }
                s.page.site_version
            };
            m.load_files(false).await;
            assert_eq!(m.state().site_version - before, u64::from(unreadable));
            assert_eq!(m.sites_pane(0).log.as_ref(), Some(&log));
        }
    }
}
