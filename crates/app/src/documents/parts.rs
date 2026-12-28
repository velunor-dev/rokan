//! Parts of a file that is too large to load whole. The view keeps a few next to each other, drops
//! those far from the screen, and has no use for `Document::text`.
//!
//! All of these answer from a background task and may be awaited on the UI thread, except for
//! `position_text`, which is quick. Offsets count bytes of the file. A part holds whole lines, from
//! `start` up to but without `end`, unless a line is longer than a part. Its text is what these
//! bytes say, line endings included, so in a UTF-8 file without bad bytes an offset in the text is
//! one in the file less `start`. In other encodings it is not. A byte order mark is left out, so the
//! first part may start behind it. `From` the end of a part gives the one below, `Before` its start
//! the one above, and an empty part means there is no more. `Around` gives the part to show for a
//! position. Parts have no revision: after a reload the view starts over with `From` 0.
//! `find` gives the first match that starts at `from` or later, or the last one that ends at `from`
//! or before. Only one `find` or `locate` runs, and one `line_at`: the next call ends the one before
//! it, whose answer then means nothing. So does a reload or a close, and dropping the call. A part
//! ends only when dropped. A lock withholds what is under way.
//!
//! A log only grows, so a file that is shorter than when it was opened was truncated or rotated, and
//! the document fails with `document-shrunk` until it is loaded again. A read that ends early tells,
//! and so does the size at the path, which `Around`, `line_at`, `locate` and `find` look at while
//! their own request is under way, unless they have none. A replacement at least as long goes
//! unnoticed. What was added since is shown and found by the host, but not read through here.
//!
//! The host counts and searches, so that the file does not cross the network. It gets one line for
//! `follow` in core's exec, which ends the script when the caller is gone. That leaves the pipeline
//! of the current block to run out, which is why a script goes block by block. `dd` finds the block
//! without reading what is before it. `tail` cuts off what is before an uneven start, which takes
//! macOS long, so the first block ends at the next even place. The scripts read the file by
//! redirection, so that no name is taken for an option. A host whose tools answer the probes wrong,
//! such as busybox without `grep -b`, exits with 64, and the file is read and searched here instead.
//! Lines are counted by the byte 0x0A, which is part of other characters in UTF-16, so there the
//! host is not asked either.
//! In encodings like GB18030 a match can start within a character. Those are skipped.
//! shortcut: the encoding is guessed from the first 256 KB, let the user pick another if the rest
//! says otherwise.
//! shortcut: a long line without a byte below 0x30 can be cut within a character in those encodings,
//! which garbles one, decode from the part before if that is seen.
//! shortcut: searching here reads 1 MB at a time, read ahead if that proves too slow.

use super::encoding::Format;
use super::goto::Target;
use super::{Document, Inner, State};
use crate::app::{AppError, app_error, locked};
use crate::backend::{BackendError, FileReader};
use crate::errors::error_text;
use crate::format;
use crate::i18n::{self, Arg, Text};
use memchr::memmem;
use rokan_core::collect::quote;
use rokan_core::ssh::{FileError, Kind, Metadata, SftpError};
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;
use tokio::task::AbortHandle;

const PART: u64 = 1024 * 1024;
const QUERY: usize = 4096;
const LOOK_BACK: u64 = 4096;

const TOOLS: &str = r#"export LC_ALL=C; z=1048576; c=67108864; [ -f "$f" ] && : <"$f" || exit 65; piece() { dd bs=$z skip=$(($1/z)) count=$(($2/z+2)) <"$f" 2>/dev/null | { if [ $(($1%z)) -gt 0 ]; then tail -c +$(($1%z+1)); else cat; fi; } | head -c $2; }; step() { n=$((z-s%z)); [ $n -lt $z ] || n=$c; }; case $(printf 'xa\nb' | dd bs=$z 2>/dev/null | tail -c +2 | head -c 1) in a) ;; *) exit 64;; esac; "#;
const COUNT: &str = r#"t=0; while [ $s -lt $e ]; do step; [ $((e-s)) -ge $n ] || n=$((e-s)); t=$((t+$(piece $s $n | wc -l))); s=$((s+n)); done; echo $t"#;
const LINE: &str = r#"while :; do step; m=$(($(piece $s $n | wc -l))); if [ $m -ge $k ]; then echo $((s+$(piece $s $n | head -n $k | wc -c))); exit 0; fi; k=$((k-m)); s=$((s+n)); [ $(piece $s 1 | wc -c) -gt 0 ] || exit 0; done"#;
const GREP: &str = r#"case $(printf 'a\nxbxb\n' | grep -a -b -o -F -m 1 -e b 2>/dev/null | tail -n 1) in 5:b) ;; *) exit 64;; esac; "#;
const NEXT: &str = r#"while :; do step; m=$(piece $s $((n+w-1)) | grep -a -b -o -F -m 1 -e "$q" | head -n 1); m=${m%%:*}; if [ -n "$m" ]; then echo $((s+m)); exit 0; fi; s=$((s+n)); [ $(piece $s 1 | wc -c) -gt 0 ] || exit 0; done"#;
const LAST: &str = r#"e=$s; while [ $e -gt 0 ]; do b=$(((e-1)/c*c)); l=$((e+w-1)); [ $l -le $s ] || l=$s; m=$(piece $b $((l-b)) | grep -a -b -o -F -e "$q" | tail -n 1); m=${m%%:*}; if [ -n "$m" ]; then echo $((b+m)); exit 0; fi; e=$b; done"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PartAt {
    From { offset: u64 },
    Before { offset: u64 },
    Around { offset: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DocumentPart {
    pub start: u64,
    pub end: u64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FoundText {
    pub start: u64,
    pub end: u64,
}

type Slot = fn(&mut State) -> &mut Option<AbortHandle>;

// The file as it was when a call began.
#[derive(Clone, Copy)]
struct Large {
    ticket: u64,
    format: Format,
    size: u64,
    listed: u64,
}

struct Stop(AbortHandle);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Document {
    pub async fn part(&self, at: PartAt) -> Result<DocumentPart, AppError> {
        let part = self.run(None, |inner| async move { inner.part(at).await }).await?;
        part.ok_or_else(|| app_error(&error_text(&BackendError::Unavailable)))
    }

    pub async fn line_at(&self, offset: u64) -> Option<u64> {
        let line = |inner: Arc<Inner>| async move { inner.line_at(offset).await };
        self.run(Some(|state| &mut state.counting), line).await.ok()??
    }

    /// Where a typed target leads: `From` the start of a line or `Around` a percentage.
    pub async fn locate(&self, target: String) -> Result<PartAt, AppError> {
        let locate = |inner: Arc<Inner>| async move { inner.locate(&target).await };
        let at = self.run(Some(|state| &mut state.searching), locate).await?;
        at.ok_or_else(|| app_error(&error_text(&BackendError::Unavailable)))
    }

    pub async fn find(&self, query: String, from: u64, forward: bool) -> Result<Option<FoundText>, AppError> {
        let find = |inner: Arc<Inner>| async move { inner.find(&query, from, forward).await };
        Ok(self.run(Some(|state| &mut state.searching), find).await?.flatten())
    }

    pub fn position_text(&self, offset: u64) -> String {
        let size = self.inner.lock().size;
        let at = offset.min(size);
        let text = Text::new("document-position")
            .arg("percent", Arg::Str((at * 100 / size.max(1)).to_string()))
            .arg("at", Arg::Str(format::bytes(at)))
            .arg("size", Arg::Str(format::bytes(size)));
        self.inner.core.while_unlocked(|| text.render(i18n::current_tag())).unwrap_or_default()
    }
}

impl Document {
    // Ends the call before it in the same slot, which then gives `None`.
    async fn run<T, F>(&self, slot: Option<Slot>, work: impl FnOnce(Arc<Inner>) -> F) -> Result<Option<T>, AppError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, Text>> + Send + 'static,
    {
        let core = &self.inner.core;
        core.admit_unlocked()?;
        let (task, _stop) = {
            let mut state = self.inner.lock();
            let task = core.spawn(work(self.inner.clone()));
            let stop = Stop(task.abort_handle());
            if let Some(before) = slot.and_then(|slot| slot(&mut state).replace(task.abort_handle())) {
                before.abort();
            }
            (task, stop)
        };
        let done = task.await.ok().transpose().map_err(|text| app_error(&text));
        core.while_unlocked(|| done).unwrap_or_else(|| Err(locked()))
    }
}

// Written in octal, as the bytes need not be UTF-8.
fn searched(query: &[u8]) -> String {
    let mut octal = String::new();
    for byte in query {
        let _ = write!(octal, "\\0{byte:03o}");
    }
    format!("w={}; q=$(printf '%b' {})", query.len(), quote(&octal))
}

impl Inner {
    fn large(&self) -> Result<Large, Text> {
        let state = self.lock();
        let format = state.format.filter(|_| state.partial && !state.closed);
        let large = format.map(|format| Large {
            ticket: state.ticket,
            format,
            size: state.size,
            listed: state.base.map_or(0, |(size, _)| size),
        });
        large.ok_or_else(|| error_text(&BackendError::Unavailable))
    }

    fn shrunk(&self, large: Large) -> Text {
        let fault = Text::new("document-shrunk");
        self.update(large.ticket, |state| state.fail(fault.clone()));
        fault
    }

    fn compare(&self, large: Large, now: &Metadata) -> Result<(), Text> {
        match now.size {
            Some(size) if size < large.listed => Err(self.shrunk(large)),
            _ => Ok(()),
        }
    }

    // Looks at the path meanwhile, as an open file stays the old one when another takes its name.
    async fn watched<T>(&self, large: Large, work: impl Future<Output = Result<T, Text>>) -> Result<T, Text> {
        let look = async {
            let Ok(link) = self.link().await else { return Ok(()) };
            link.stat(self.file.path.clone()).await.map_or(Ok(()), |now| self.compare(large, &now))
        };
        Ok(tokio::try_join!(look, work)?.1)
    }

    async fn reader(&self, large: Large) -> Result<Arc<dyn FileReader>, Text> {
        if let Some(reader) = self.lock().reader.clone() {
            return Ok(reader);
        }
        let fault = |error: BackendError| error_text(&error);
        let link = self.link().await.map_err(fault)?;
        let now = link.stat(self.file.path.clone()).await.map_err(fault)?;
        if now.kind != Kind::File {
            return Err(fault(BackendError::File(FileError::NotAFile)));
        }
        self.compare(large, &now)?;
        let reader = link.open(self.file.path.clone()).await.map_err(fault)?;
        self.lock().reader = Some(reader.clone());
        Ok(reader)
    }

    async fn read(&self, large: Large, range: Range<u64>) -> Result<Vec<u8>, Text> {
        let read = self.reader(large).await?.read(range.clone()).await;
        let read = match read {
            Err(BackendError::File(FileError::Remote(SftpError::Closed))) => {
                self.lock().reader = None;
                self.reader(large).await?.read(range.clone()).await
            }
            read => read,
        };
        let bytes = read.map_err(|error| error_text(&error))?;
        if range.start + (bytes.len() as u64) < range.end.min(large.size) {
            return Err(self.shrunk(large));
        }
        Ok(bytes)
    }

    async fn part(&self, at: PartAt) -> Result<DocumentPart, Text> {
        let large = self.large()?;
        let format = large.format;
        let first = format.mark().len() as u64;
        let (offset, above, below) = match at {
            PartAt::From { offset } => (offset, 0, PART),
            PartAt::Before { offset } => (offset, PART, 0),
            PartAt::Around { offset } => (format.floor(offset), PART / 2, PART / 2),
        };
        let offset = offset.max(first);
        let (from, to) = (offset.saturating_sub(above).max(first), offset.saturating_add(below));
        let head = match (offset == first && above == 0, self.lock().head.get(first as usize..)) {
            (true, Some(head)) => head.to_vec(),
            _ => Vec::new(),
        };
        let (bytes, ends) = if head.is_empty() {
            let read = self.read(large, from..to);
            let bytes = match at {
                PartAt::Around { .. } => self.watched(large, read).await?,
                PartAt::From { .. } | PartAt::Before { .. } => read.await?,
            };
            let ends = (bytes.len() as u64) < to - from;
            (bytes, ends)
        } else {
            (head, false)
        };
        let pivot = bytes.len().min((offset - from) as usize);
        let start = match below {
            _ if above == 0 || from == first => 0,
            0 => format.first_line(&bytes, pivot.saturating_sub(1)),
            _ => format.first_line(&bytes, pivot),
        };
        let end = if below == 0 || ends { bytes.len() } else { format.last_line(&bytes, pivot) };
        let cut = if start < end { start..end } else { 0..bytes.len() };
        Ok(DocumentPart {
            start: from + cut.start as u64,
            end: from + cut.end as u64,
            text: format.encoding.decode_without_bom_handling(&bytes[cut]).0.into_owned(),
        })
    }

    async fn on_host(&self, values: &str, script: &str) -> Result<Option<String>, Text> {
        let path = &self.file.path;
        if path.contains('\n') {
            return Ok(None);
        }
        let script = format!("f={}; {values}; {TOOLS}{script}", quote(path));
        let (connection, route) = (self.place.connection, self.place.route.clone());
        let output = self
            .core
            .backend
            .host_output(connection, route, script)
            .await
            .map_err(|error| error_text(&error))?;
        Ok(output.map(|output| String::from_utf8_lossy(&output).trim().to_owned()))
    }

    // An offset and the line it is in, to count from.
    fn known(&self, within: impl Fn((u64, u64)) -> bool) -> (u64, u64) {
        self.lock().known.filter(|known| within(*known)).unwrap_or((0, 1))
    }

    async fn line_at(&self, offset: u64) -> Result<Option<u64>, Text> {
        let large = self.large()?;
        if large.format.wide() {
            return Ok(None);
        }
        let (from, line) = self.known(|(at, _)| at.abs_diff(offset) < offset);
        let (start, end) = (from.min(offset), from.max(offset));
        let values = format!("s={start}; e={end}");
        let Some(count) = self.watched(large, self.on_host(&values, COUNT)).await? else {
            return Ok(None);
        };
        let Ok(count) = count.parse::<u64>() else { return Ok(None) };
        let line = if offset < from { line.saturating_sub(count).max(1) } else { line + count };
        self.lock().known = Some((offset, line));
        Ok(Some(line))
    }

    async fn locate(&self, target: &str) -> Result<PartAt, Text> {
        let large = self.large()?;
        let line = match Target::parse(target)? {
            Target::Line(line) => line,
            Target::Percent(percent) => {
                let offset = (large.size as f64 * percent / 100.0) as u64;
                return Ok(PartAt::Around { offset });
            }
        };
        let (from, at) = self.known(|(_, at)| at < line);
        if line == at {
            return Ok(PartAt::From { offset: from });
        }
        let find = async {
            let values = format!("s={from}; k={}", line - at);
            let found = if large.format.wide() { None } else { self.on_host(&values, LINE).await? };
            match found {
                Some(found) => Ok(found.parse().ok()),
                None => self.read_to_line(large, from, line - at).await,
            }
        };
        let Some(offset) = self.watched(large, find).await? else {
            return Ok(PartAt::From { offset: large.size });
        };
        self.lock().known = Some((offset, line));
        Ok(PartAt::From { offset })
    }

    async fn read_to_line(&self, large: Large, mut from: u64, mut lines: u64) -> Result<Option<u64>, Text> {
        while from < large.size {
            let bytes = self.read(large, from..(from + PART).min(large.size)).await?;
            for end in large.format.line_ends(&bytes) {
                lines -= 1;
                if lines == 0 {
                    return Ok(Some(from + end as u64));
                }
            }
            from += PART;
        }
        Ok(None)
    }

    async fn find(&self, query: &str, from: u64, forward: bool) -> Result<Option<FoundText>, Text> {
        let large = self.large()?;
        if query.contains(['\n', '\r']) {
            return Err(Text::new("document-find-line"));
        }
        let Some(query) = large.format.search(query) else { return Ok(None) };
        let start = self.watched(large, self.find_bytes(large, &query, from, forward)).await?;
        Ok(start.map(|start| FoundText {
            start,
            end: start + query.len() as u64,
        }))
    }

    async fn find_bytes(&self, large: Large, query: &[u8], mut from: u64, forward: bool) -> Result<Option<u64>, Text> {
        let format = large.format;
        let host = !format.wide() && query.len() <= QUERY && !query.contains(&0);
        if host {
            loop {
                let values = format!("s={from}; {}", searched(query));
                let Some(answer) = self.on_host(&values, &format!("{GREP}{}", if forward { NEXT } else { LAST })).await? else {
                    break;
                };
                let Ok(start) = answer.parse::<u64>() else { return Ok(None) };
                if !format.ambiguous() || format.ends_whole(&self.read(large, start.saturating_sub(LOOK_BACK)..start).await?) {
                    return Ok(Some(start));
                }
                from = if forward { start + 1 } else { start + query.len() as u64 - 1 };
            }
        }
        self.read_to_match(large, query, from, forward).await
    }

    async fn read_to_match(&self, large: Large, query: &[u8], from: u64, forward: bool) -> Result<Option<u64>, Text> {
        let Large { format, size, .. } = large;
        let (next, last) = (memmem::Finder::new(query), memmem::FinderRev::new(query));
        let over = query.len() as u64 - 1;
        let back = if format.ambiguous() { LOOK_BACK } else { 0 };
        let from = from.min(size);
        let mut at = from;
        loop {
            let (low, high) = match forward {
                true => (at, (at + PART + over).min(size)),
                false => (at.saturating_sub(PART), (at + over).min(from)),
            };
            if low >= high {
                return Ok(None);
            }
            let start = low.saturating_sub(back);
            let bytes = self.read(large, start..high).await?;
            let mut left = (low - start) as usize..bytes.len();
            while let Some(found) = if forward {
                next.find(&bytes[left.clone()])
            } else {
                last.rfind(&bytes[left.clone()])
            } {
                let found = left.start + found;
                let offset = start + found as u64;
                let whole = match format.ambiguous() {
                    true => format.ends_whole(&bytes[found.saturating_sub(LOOK_BACK as usize)..found]),
                    false => format.floor(offset) == offset,
                };
                if whole {
                    return Ok(Some(offset));
                }
                if forward {
                    left.start = found + 1;
                } else {
                    left.end = found + query.len() - 1;
                }
            }
            if forward && high == size || low == 0 && !forward {
                return Ok(None);
            }
            at = if forward { at + PART } else { low };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::backend::mock::method;
    use crate::documents::tests::{CONF, Test, large, loaded};
    use crate::documents::{DocumentStatus, LIMIT};
    use encoding_rs::GBK;

    const LOG: u64 = 3_900_000_000;

    impl Test {
        async fn raw(&self, range: Range<u64>) -> String {
            let link = self.env.mock.open_files(self.env.connection, false, None).await.unwrap();
            let bytes = link.open(CONF.into()).await.unwrap().read(range).await.unwrap();
            String::from_utf8(bytes).unwrap()
        }
    }

    async fn log() -> (Test, Arc<Document>) {
        large(|remote| remote.put_file(CONF, LOG, 7, 0o644)).await
    }

    async fn content(content: Vec<u8>) -> (Test, Arc<Document>) {
        assert!(content.len() as u64 > LIMIT);
        large(|remote| remote.put_content(CONF, content, 7, 0o644)).await
    }

    fn filled(start: &[u8], fill: &[u8]) -> Vec<u8> {
        let mut content = start.to_vec();
        content.extend(fill.iter().cycle().take(LIMIT as usize + fill.len()));
        content
    }

    #[tokio::test]
    async fn parts_follow_each_other_in_both_directions() {
        let (t, document) = log().await;
        let state = document.state();
        assert_eq!((state.partial, state.editable, state.pieces), (true, false, 0));
        assert_eq!(document.text(0, 0), None);
        let reads = t.env.mock.count(method::FILES_READ);
        let (mut end, mut text) = (0, String::new());
        for _ in 0..40 {
            let part = document.part(PartAt::From { offset: end }).await.unwrap();
            assert_eq!(part.start, end);
            assert_eq!(part.end - part.start, part.text.len() as u64);
            assert!(part.text.ends_with('\n') && part.text.len() as u64 <= PART);
            (end, text) = (part.end, text + &part.text);
        }
        assert_eq!(t.env.mock.count(method::FILES_READ), reads + 39);
        assert!(text == t.raw(0..end).await);

        let (mut start, mut texts) = (LOG, Vec::new());
        for _ in 0..40 {
            let part = document.part(PartAt::Before { offset: start }).await.unwrap();
            assert_eq!((part.end, part.start % 64), (start, 0));
            start = part.start;
            texts.push(part.text);
        }
        texts.reverse();
        assert!(texts.concat() == t.raw(start..LOG).await);

        for at in [PartAt::Before { offset: 0 }, PartAt::From { offset: LOG }] {
            assert_eq!(document.part(at).await.unwrap().text, "");
        }
    }

    #[tokio::test]
    async fn a_position_is_shown_with_whole_lines_around_it() {
        let (t, document) = log().await;
        let (around, from) = (|offset| PartAt::Around { offset }, |offset| PartAt::From { offset });
        for (target, offset, at) in [
            ("50%", LOG / 2, around as fn(u64) -> PartAt),
            ("0%", 0, around),
            ("100 %", LOG, around),
            ("12.5％", LOG / 8, around),
            ("1", 0, from),
            ("300000", 299_999 * 64, from),
        ] {
            assert_eq!(document.locate(target.into()).await, Ok(at(offset)), "{target}");
            let part = document.part(PartAt::Around { offset }).await.unwrap();
            assert!(part.start <= offset && offset <= part.end && part.start % 64 == 0, "{target}");
            assert!(part.end == LOG || part.end % 64 == 0, "{target}");
            assert!(part.text == t.raw(part.start..part.end).await, "{target}");
        }
        let invalid = Err(app_error(&Text::new("document-goto-invalid")));
        for target in ["", "0", "-1", "x", "101%", "NaN%", "%"] {
            assert_eq!(document.locate(target.into()).await, invalid, "{target}");
        }
        assert_eq!(document.position_text(LOG / 2), "50% · 1.8 GB / 3.6 GB");
    }

    #[tokio::test]
    async fn text_is_found_in_both_directions_by_reading() {
        let (_t, document) = log().await;
        let line = |n: u64| format!("/orders/{n:015} ");
        let at = |n: u64| {
            Ok(Some(FoundText {
                start: n * 64 + 13,
                end: n * 64 + 37,
            }))
        };
        for (n, from, forward) in [(50_000, 0, true), (0, 0, true), (0, 14 + 23, false), (30_000, 80_000 * 64, false)] {
            assert_eq!(document.find(line(n), from, forward).await, at(n), "{n} {from} {forward}");
        }
        assert_eq!(document.find(line(0), 36, false).await, Ok(None));
        assert_eq!(document.find("zebra".into(), LOG - 3 * PART, true).await, Ok(None));
        assert_eq!(document.find("zebra".into(), 3 * PART, false).await, Ok(None));
        assert_eq!(document.find(String::new(), 0, true).await, Ok(None));
        assert_eq!(document.line_at(640).await, None);
        let refused = Err(app_error(&Text::new("document-find-line")));
        assert_eq!(document.find("a\nb".into(), 0, true).await, refused);
    }

    #[tokio::test]
    async fn a_line_longer_than_a_part_is_cut_between_characters() {
        let (_t, document) = content("中".repeat(LIMIT as usize / 3 + 10).into_bytes()).await;
        let first = document.part(PartAt::From { offset: 0 }).await.unwrap();
        let next = document.part(PartAt::From { offset: first.end }).await.unwrap();
        let above = document.part(PartAt::Before { offset: next.end }).await.unwrap();
        let around = document.part(PartAt::Around { offset: LIMIT / 2 }).await.unwrap();
        for part in [first, next, above, around] {
            assert!(part.text.len() > 200_000 && part.text.chars().all(|char| char == '中'));
            assert_eq!(part.end - part.start, part.text.len() as u64);
        }
    }

    #[tokio::test]
    async fn a_match_within_a_character_is_skipped() {
        let start = GBK.encode("# 中文\n# 形状\n").0;
        let (t, document) = content(filled(&start, b"plain\n")).await;
        assert_eq!(document.state().encoding, "gb18030");
        let found = Ok(Some(FoundText { start: 9, end: 11 }));
        assert_eq!(document.find("形".into(), 0, true).await, found);
        assert_eq!(document.find("形".into(), 9, false).await, Ok(None));
        assert_eq!(document.find("한😀".into(), 0, true).await, Ok(None));
        t.remote.shell(|script| Some(if script.contains("s=0;") { "3\n" } else { "9\n" }.into()));
        assert_eq!(document.find("形".into(), 0, true).await, found);
    }

    #[tokio::test]
    async fn the_host_counts_from_what_is_known() {
        let (t, document) = log().await;
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let asked = seen.clone();
        t.remote.shell(move |script| {
            let values = script.split("; ").skip(1).take(2).collect::<Vec<_>>().join(" ");
            asked.lock().unwrap().push(values);
            Some("10\n".into())
        });
        assert_eq!(document.line_at(1000).await, Some(11));
        assert_eq!(document.line_at(900).await, Some(1));
        assert_eq!(document.line_at(1100).await, Some(11));
        assert_eq!(document.line_at(300).await, Some(11));
        assert_eq!(document.locate("20".into()).await, Ok(PartAt::From { offset: 10 }));
        assert_eq!(*seen.lock().unwrap(), ["s=0 e=1000", "s=900 e=1000", "s=900 e=1100", "s=0 e=300", "s=300 k=9"]);
    }

    #[tokio::test]
    async fn the_next_search_ends_the_one_before_it() {
        let (t, document) = log().await;
        t.remote.shell(|_| Some("64\n".into()));
        let gate = t.env.mock.gate(method::HOST_OUTPUT, 1);
        let next = async {
            gate.entered().await;
            document.find("b".into(), 0, true).await
        };
        let (first, second) = tokio::join!(document.find("a".into(), 0, true), next);
        assert_eq!((first, second), (Ok(None), Ok(Some(FoundText { start: 64, end: 65 }))));
        assert_eq!(t.env.mock.dropped(method::HOST_OUTPUT), 1);

        let gate = t.env.mock.gate(method::HOST_OUTPUT, 3);
        tokio::select! {
            _ = document.find("c".into(), 0, true) => panic!("the host has not answered"),
            () = gate.entered() => {}
        }
        t.env.settle().await;
        assert_eq!(t.env.mock.dropped(method::HOST_OUTPUT), 2);
    }

    #[tokio::test]
    async fn a_file_that_is_shorter_now_ends_the_document() {
        let shrunk = Text::new("document-shrunk");
        let error = app_error(&shrunk);
        for (case, size, lost) in [
            ("around", 6400, false),
            ("line", 6400, false),
            ("goto", 6400, false),
            ("find", 6400, false),
            ("below", 6400, false),
            ("below", LOG - 64, true),
        ] {
            let (t, document) = log().await;
            t.remote.put_file(CONF, size, 8, 0o644);
            if lost {
                t.remote.kill();
            } else {
                t.remote.shell(|_| Some("10\n".into()));
            }
            let failed = match case {
                "around" => document.part(PartAt::Around { offset: 64 }).await.err(),
                "below" => document.part(PartAt::From { offset: PART }).await.err(),
                "goto" => document.locate("9".into()).await.err(),
                "find" => document.find("a".into(), 0, true).await.err(),
                _ => document.line_at(64).await.is_none().then(|| error.clone()),
            };
            assert_eq!(failed.as_ref(), Some(&error), "{case}");
            let message = shrunk.render(i18n::current_tag());
            assert_eq!(document.state().status, DocumentStatus::Failed { message }, "{case}");
            assert!(document.part(PartAt::From { offset: 0 }).await.is_err(), "{case}");
            document.reload(None);
            loaded(&document).await;
            assert_eq!((document.state().status, document.state().size), (DocumentStatus::Ready, size), "{case}");
        }
    }

    #[tokio::test]
    async fn a_lost_connection_is_made_again() {
        let (t, document) = log().await;
        t.remote.kill();
        assert_eq!(document.part(PartAt::From { offset: 64 }).await.unwrap().start, 64);
    }

    #[tokio::test]
    async fn reading_ends_where_the_file_did_when_it_was_opened() {
        let (t, document) = log().await;
        t.remote.shell(|_| Some("5\n".into()));
        assert_eq!(document.line_at(LOG - 640).await, Some(6));
        t.remote.shell(|_| None);
        t.remote.put_file(CONF, LOG + 9 * PART, 8, 0o644);
        let reads = t.env.mock.count(method::FILES_READ);
        assert_eq!(document.locate("1000".into()).await, Ok(PartAt::From { offset: LOG }));
        assert_eq!(document.find("GET".into(), LOG - 32, true).await, Ok(None));
        assert_eq!(t.env.mock.count(method::FILES_READ), reads + 2);
    }

    #[tokio::test]
    async fn a_lock_withholds_the_answers_under_way() {
        let (t, document) = log().await;
        t.remote.shell(|_| Some("64\n".into()));
        t.env.app.set_password(None, "open sesame".into()).await.unwrap();
        for (case, op) in [
            ("part", method::FILES_READ),
            ("line", method::HOST_OUTPUT),
            ("goto", method::HOST_OUTPUT),
            ("find", method::HOST_OUTPUT),
        ] {
            let gate = t.env.mock.gate_after(op, t.env.mock.count(op) + 1);
            let answered = async {
                match case {
                    "part" => document.part(PartAt::From { offset: PART }).await.is_ok(),
                    "line" => document.line_at(1000).await.is_some(),
                    "goto" => document.locate("99".into()).await.is_ok(),
                    _ => document.find("a".into(), 0, true).await.is_ok(),
                }
            };
            let lock = async {
                gate.entered().await;
                t.env.app.lock().await;
                gate.release();
            };
            assert!(!tokio::join!(answered, lock).0, "{case}");
            t.env.app.unlock("open sesame".into()).await;
        }
    }

    #[tokio::test]
    async fn a_dropped_call_reads_no_further_and_a_closed_document_not_at_all() {
        let (t, document) = log().await;
        let gate = t.env.mock.gate(method::FILES_READ, t.env.mock.count(method::FILES_READ) + 1);
        tokio::select! {
            _ = document.part(PartAt::From { offset: PART }) => panic!("the host has not answered"),
            () = gate.entered() => {}
        }
        t.env.settle().await;
        assert_eq!(t.env.mock.dropped(method::FILES_READ), 1);

        let (above, below) = (document.part(PartAt::Before { offset: PART }), document.part(PartAt::From { offset: PART }));
        let (above, below) = tokio::join!(above, below);
        assert!(above.is_ok() && below.is_ok());

        document.close();
        let reads = t.env.mock.count(method::FILES_READ);
        assert!(document.part(PartAt::From { offset: 0 }).await.is_err());
        assert!(document.find("a".into(), 0, true).await.is_err());
        assert_eq!(t.env.mock.count(method::FILES_READ), reads);
        let state = document.inner.lock();
        assert!(state.reader.is_none() && state.head.is_empty());
    }

    #[tokio::test]
    async fn matches_off_the_characters_cost_no_reads() {
        let mut wide = vec![0xFF, 0xFE];
        wide.extend(b"\x00\x4E".repeat(LIMIT as usize / 2));
        let end = wide.len() as u64;
        wide.extend(b"N\0\x0D\x4E");
        wide.extend(b"\x00\x4E".repeat(1000));
        let lines = filled(b"", &GBK.encode("中文\n").0);
        let size = lines.len() as u64;
        for (bytes, query, from, forward, found) in [
            (wide.clone(), "N", end - 2000, true, Some(end)),
            (wide.clone(), "N", end + 2, true, None),
            (wide, "N", end + 2004, false, Some(end)),
            (lines, "形", size - 3000, true, None),
        ] {
            let (t, document) = content(bytes).await;
            let reads = t.env.mock.count(method::FILES_READ);
            let found = found.map(|start| FoundText { start, end: start + 2 });
            assert_eq!(document.find(query.into(), from, forward).await, Ok(found), "{query} {from}");
            assert_eq!(t.env.mock.count(method::FILES_READ), reads + 1, "{query} {from}");
        }
    }

    #[tokio::test]
    async fn a_part_without_a_safe_cut_is_not_empty() {
        let mut bytes = b"a".to_vec();
        bytes.extend(GBK.encode("中文").0.repeat(PART as usize / 2));
        bytes.push(b'\n');
        let line = bytes.len() as u64;
        let (_t, document) = content(filled(&bytes, b"plain\n")).await;
        assert_eq!(document.state().encoding, "gb18030");
        for at in [
            PartAt::From { offset: 0 },
            PartAt::From { offset: 1 },
            PartAt::Before { offset: line },
            PartAt::Around { offset: line - 1 },
        ] {
            let part = document.part(at).await.unwrap();
            assert!(part.end > part.start && !part.text.is_empty(), "{at:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_scripts_find_what_reading_finds() {
        use std::process::Command;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("-it's a \"file\" $x");
        let run = |values: &str, script: &str| {
            let tools = TOOLS.replace("z=1048576; c=67108864", "z=16; c=32");
            let script = format!("f={}; {values}; {tools}{script}", quote(path.to_str().unwrap()));
            let ran = Command::new("/bin/sh").args(["-c", &script]).output().unwrap();
            assert_eq!(ran.status.code(), Some(0), "{script}");
            String::from_utf8(ran.stdout).unwrap().trim().parse::<usize>().ok()
        };
        let data = b"one 'x' \\y\n\n\xD6\xD0b\xff\0 two 'x'\nthree\nlast 'x' \\y".as_slice();
        std::fs::write(&path, data).unwrap();
        for at in [0, 11, data.len()] {
            let count = data[..at].iter().filter(|&&byte| byte == b'\n').count();
            assert_eq!(run(&format!("s=0; e={at}"), COUNT), Some(count), "{at}");
            let ends: Vec<_> = memchr::memchr_iter(b'\n', data).map(|end| end + 1).filter(|&end| end > at).collect();
            for lines in [1, 3] {
                let found = run(&format!("s={at}; k={lines}"), LINE);
                assert_eq!(found, ends.get(lines - 1).copied(), "{at} {lines}");
            }
            for query in [b"'x' \\y".as_slice(), b"\xD0b", b"none"] {
                let values = format!("s={at}; {}", searched(query));
                let (next, last) = (run(&values, &format!("{GREP}{NEXT}")), run(&values, &format!("{GREP}{LAST}")));
                assert_eq!(next, memmem::find(&data[at..], query).map(|found| at + found), "{at} {query:?}");
                assert_eq!(last, memmem::rfind(&data[..at], query), "{at} {query:?}");
            }
        }
        std::fs::remove_file(&path).unwrap();
        let script = format!("f={}; s=0; e=1; {TOOLS}{COUNT}", quote(path.to_str().unwrap()));
        assert_eq!(Command::new("/bin/sh").args(["-c", &script]).output().unwrap().status.code(), Some(65));
    }

    #[cfg(unix)]
    #[test]
    fn a_grep_without_offsets_is_told_apart() {
        for (grep, code) in [
            ("grep() { echo 'grep: unrecognized option: b' >&2; return 1; }", 64),
            ("grep() { cat >/dev/null; echo 2:b; }", 64),
            (":", 0),
        ] {
            let ran = std::process::Command::new("/bin/sh")
                .args(["-c", &format!("{grep}; {GREP}exit 0")])
                .output()
                .unwrap();
            assert_eq!(ran.status.code(), Some(code), "{grep}");
        }
    }
}
