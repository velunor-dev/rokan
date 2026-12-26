//! Log and image pull streams share a reader. A new watch invalidates queued output from both.
//! Only downloading reports compressed layer bytes. Extraction reports a different total.
//! `failure` belongs to the image name and is shown at its field, `ended` closes the output. An invalid name never
//! starts a pull, so it has a failure and no end.

use super::{Containers, Inner, LogLine, LogsSnapshot, PullLayer, PullState, Said, State, current, stop};
use crate::backend::DockerLink;
use crate::format::{bytes, rate};
use crate::i18n::{Arg, Text, t, tf_in};
use crate::text::text_matches;
use rokan_core::collect::docker::{self, PullLine};
use rokan_core::ssh::{CloseReason, StreamEvent};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LogDelta {
    pub reset: bool,
    pub drop_front: u32,
    pub data: LogsSnapshot,
}

#[derive(Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PullDelta {
    pub version: u64,
    pub next: u64,
    pub reset: bool,
    pub indices: Vec<u32>,
    pub drop_front: u32,
    pub data: PullState,
}

const OUTPUT_LIMIT: usize = 500;

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Containers {
    pub fn pull_delta(&self, version: u64, after: u64) -> PullDelta {
        self.inner.core.snapshot(
            || {
                let state = self.inner.state.lock().unwrap();
                let pull = &state.pull;
                let reset = version < state.pull_start || version > state.view.pull_version || after > state.output_next;
                let mut indices = Vec::new();
                let mut layers = Vec::new();
                for (index, &stamp) in state.layer_versions.iter().enumerate() {
                    if reset || stamp > version {
                        indices.push(index as u32);
                        layers.push(pull.layers[index].clone());
                    }
                }
                let first = state.output_next - pull.other.len() as u64;
                let after = if reset { 0 } else { after };
                let drop_front = first.min(after).saturating_sub(after.saturating_sub(OUTPUT_LIMIT as u64)) as u32;
                PullDelta {
                    version: state.view.pull_version,
                    next: state.output_next,
                    reset,
                    indices,
                    drop_front,
                    data: PullState {
                        summary: pull.summary.clone(),
                        image: pull.image.clone(),
                        running: pull.running,
                        layers,
                        other: pull.other[after.saturating_sub(first) as usize..].to_vec(),
                        ended: pull.ended.clone(),
                        success: pull.success,
                        failure: pull.failure.clone(),
                    },
                }
            },
            |delta| {
                *delta = PullDelta {
                    reset: true,
                    ..Default::default()
                }
            },
        )
    }

    pub fn log_delta(&self, stream: u64, id: String, first: u64, next: u64) -> LogDelta {
        self.inner.core.snapshot(
            || {
                let state = self.inner.state.lock().unwrap();
                let start = state.logs.next - state.lines.len() as u64;
                let reset = stream != state.logs.stream || id != state.logs.id || start < first || state.logs.next < next;
                let drop_front = if reset { 0 } else { start.min(next).saturating_sub(first) as u32 };
                LogDelta {
                    reset,
                    drop_front,
                    data: state.logs_since(if reset { 0 } else { next }),
                }
            },
            |delta| {
                *delta = LogDelta {
                    reset: true,
                    ..Default::default()
                }
            },
        )
    }
    pub fn logs(&self) -> LogsSnapshot {
        self.logs_since(0)
    }
    pub fn logs_since(&self, after: u64) -> LogsSnapshot {
        self.inner
            .core
            .snapshot(|| self.inner.state.lock().unwrap().logs_since(after), |logs| *logs = Default::default())
    }
}

fn invalid(image: &str) -> bool {
    image.trim().is_empty() || image.starts_with('-') || image.contains(char::is_control)
}

impl PullState {
    pub(super) fn explain(&self, lang: &str) -> String {
        if invalid(&self.image) {
            return tf_in(lang, "containers-invalid-image", &[]);
        }
        if self.image.contains('@') || !self.other.iter().any(|line| text_matches(line, "manifest unknown")) {
            return tf_in(lang, "ui-container-pull-failed", &[]);
        }
        let name = self.image.rsplit('/').next().unwrap_or_default();
        let tag = name.split_once(':').map_or("latest", |(_, tag)| tag);
        tf_in(lang, "ui-container-pull-tag", &[("tag", Arg::Str(tag.into()))])
    }

    pub(super) fn totals(&self) -> (u64, u64) {
        self.layers.iter().fold((0, 0), |(downloaded, total), layer| {
            let n = match layer.status.as_str() {
                "Pull complete" | "Download complete" | "Extracting" | "Verifying Checksum" => layer.total,
                _ => layer.current,
            };
            (
                downloaded.saturating_add(n.unwrap_or_default()),
                total.saturating_add(layer.total.unwrap_or_default()),
            )
        })
    }
}

impl State {
    fn logs_since(&self, after: u64) -> LogsSnapshot {
        LogsSnapshot {
            first: self.logs.next - self.lines.len() as u64,
            lines: self
                .lines
                .iter()
                .rev()
                .take(self.logs.next.saturating_sub(after) as usize)
                .rev()
                .cloned()
                .collect(),
            ..self.logs.clone()
        }
    }

    pub(super) fn sample_pull(&mut self, now: Instant) {
        self.view.pull_version += 1;
        let (count, total) = self.pull.totals();
        if self.pull.running {
            let (at, previous) = *self.sample.get_or_insert((now, 0));
            let elapsed = now.duration_since(at);
            if elapsed >= Duration::from_millis(250) {
                self.rate = Some((count.saturating_sub(previous) as f64 / elapsed.as_secs_f64()).round() as u64);
                self.sample = Some((now, count));
            }
        } else {
            self.sample = None;
            self.rate = None;
        }
        self.summarize_pull(count, total);
    }

    pub(super) fn summarize_pull(&mut self, count: u64, total: u64) {
        let mut summary = format!("{} {}", t("ui-container-layer-downloaded"), bytes(count));
        if total > 0 {
            summary.push_str(" / ");
            summary.push_str(&bytes(total));
        }
        if let Some(n) = self.rate {
            summary.push_str(" · ");
            summary.push_str(&rate(n));
        }
        self.pull.summary = summary;
    }
}

impl State {
    pub(super) fn close_logs(&mut self) {
        stop(&mut self.logging);
        self.logs = LogsSnapshot {
            stream: self.logs.stream + 1,
            ..Default::default()
        };
        self.lines.clear();
        self.log_bytes = 0;
    }
    pub(super) fn end_logs(&mut self, reason: &'static str) {
        if self.logging.is_some() {
            stop(&mut self.logging);
            self.close_stream(Said::App(Text::new(reason)));
        }
    }
    fn close_stream(&mut self, said: Said) {
        self.logs.ended = Some(said.render(self.lang));
        self.logs_ended = Some(said);
    }
    pub(super) fn end_pull(&mut self, said: Said) {
        self.pull.ended = Some(said.render(self.lang));
        self.pull_ended = Some(said);
    }
}

impl Inner {
    pub(super) fn logging(self: &Arc<Self>, state: &mut State, on: bool) {
        state.logging_enabled = on;
        if on
            && !state.paused
            && let Some(id) = state.view.selected.clone()
        {
            if state.logs.id != id || state.logs.ended.is_some() {
                self.start_stream(state, id, false);
            }
        } else {
            state.close_logs();
        }
    }

    pub(super) fn start_stream(self: &Arc<Self>, state: &mut State, target: String, pull: bool) {
        let Ok(super::Session { host, link, .. }) = state.session() else { return };
        if pull {
            state.pull_start = state.view.pull_version + 1;
            state.layer_versions.clear();
            state.output_next = 0;
            state.pull = PullState {
                image: target.clone(),
                running: !invalid(&target),
                ..Default::default()
            };
            if !state.pull.running {
                state.pull.failure = Some(state.pull.explain(state.lang));
                state.sample_pull(Instant::now());
                return;
            }
        } else {
            state.close_logs();
            state.logs.id = target.clone();
            state.logs.following = true;
        }
        let inner = self.clone();
        let task = self
            .core
            .runtime
            .spawn(async move {
                let outcome = inner.consume(link, &target, pull).await;
                let mut state = inner.state.lock().unwrap();
                let job = if pull { &mut state.pulling } else { &mut state.logging };
                if !current(job) {
                    return;
                }
                *job = None;
                let success = outcome.is_ok();
                let ended = outcome.err().unwrap_or_else(|| Said::App(Text::new("containers-ended")));
                if pull {
                    state.pull.running = false;
                    state.pull.success = success;
                    state.end_pull(ended);
                    state.pull.failure = (!success).then(|| state.pull.explain(state.lang));
                    state.sample_pull(Instant::now());
                    state.record(host, target, "containers-pull", success);
                    if success {
                        state.refresh.notify_one();
                    }
                } else {
                    state.close_stream(ended);
                }
                drop(state);
                if pull {
                    inner.notify();
                }
            })
            .abort_handle();
        if pull {
            state.sample = None;
            state.rate = None;
            state.sample_pull(Instant::now());
            state.pulling = Some(task);
        } else {
            state.logging = Some(task)
        }
    }

    async fn consume(&self, link: Arc<dyn DockerLink>, target: &str, pull: bool) -> Result<(), Said> {
        let mut stream = link.stream(target, pull).await?;
        let mut buffers = [Vec::new(), Vec::new()];
        let mut exit = None;
        loop {
            let event = stream.recv().await;
            let mut state = self.state.lock().unwrap();
            if !current(if pull { &state.pulling } else { &state.logging }) {
                return Err(Said::App(Text::new("containers-cancelled")));
            }
            let stderr = matches!(event, Some(StreamEvent::Stderr(_)));
            match event {
                Some(StreamEvent::Stdout(bytes) | StreamEvent::Stderr(bytes)) => {
                    let buf = &mut buffers[usize::from(stderr)];
                    let mut changed = false;
                    for &byte in &bytes {
                        if byte == b'\n' || (pull && byte == b'\r') {
                            if !pull || !buf.is_empty() {
                                changed |= state.line(pull, buf);
                            }
                            buf.clear();
                        } else if buf.len() < 16384 {
                            buf.push(byte)
                        }
                    }
                    if changed && pull {
                        state.sample_pull(Instant::now());
                        drop(state);
                        self.core.notify_only(super::ModelId::Containers)
                    }
                }
                Some(StreamEvent::Exit(code)) => exit = code,
                other => {
                    for buf in &buffers {
                        if !buf.is_empty() {
                            state.line(pull, buf);
                        }
                    }
                    return Err(Said::App(match other {
                        Some(StreamEvent::Closed(CloseReason::Remote)) => match exit {
                            Some(0) => return Ok(()),
                            Some(n) => Text::new("containers-exit").arg("code", Arg::Num(n.into())),
                            None => Text::new("containers-closed"),
                        },
                        Some(StreamEvent::Closed(CloseReason::Local)) => Text::new("containers-route-changed"),
                        Some(StreamEvent::Closed(CloseReason::ConsumerTooSlow)) => Text::new("containers-too-slow"),
                        _ => Text::new("containers-disconnected"),
                    }));
                }
            }
        }
    }
}

impl State {
    pub(super) fn line(&mut self, pull: bool, bytes: &[u8]) -> bool {
        let line = String::from_utf8_lossy(bytes);
        let line = line.trim_end_matches('\r');
        if !pull {
            self.logs.next += 1;
            self.log_bytes += line.len();
            while self.lines.len() >= 5000 || self.log_bytes > 2 * 1024 * 1024 {
                let Some(old) = self.lines.pop_front() else {
                    break;
                };
                self.log_bytes -= old.text.len();
            }
            let (level, word) = docker::log_level(line);
            let offset = word.as_ptr() as usize - line.as_ptr() as usize;
            self.lines.push_back(LogLine {
                tone: super::log_tone(level),
                level,
                level_start: line[..offset].encode_utf16().count() as u32,
                level_length: word.len() as u32,
                text: line.into(),
            });
            return true;
        }
        match docker::pull_line(line) {
            PullLine::Layer { id, status, current, total } => {
                let (current, total) = if status == "Downloading" { (current, total) } else { (None, None) };
                let layers = &mut self.pull.layers;
                let version = self.view.pull_version + 1;
                if let Some((index, layer)) = layers.iter_mut().enumerate().find(|(_, l)| l.id == id) {
                    if layer.status == status && current.or(layer.current) == layer.current && total.or(layer.total) == layer.total {
                        return false;
                    }
                    self.layer_versions[index] = version;
                    layer.status = status;
                    layer.current = current.or(layer.current);
                    layer.total = total.or(layer.total);
                } else if layers.len() < 1024 {
                    self.layer_versions.push(version);
                    layers.push(PullLayer { id, status, current, total })
                } else {
                    return false;
                }
            }
            PullLine::Other(line) => {
                let lines = &mut self.pull.other;
                self.output_next += 1;
                if lines.len() == OUTPUT_LIMIT {
                    lines.remove(0);
                }
                lines.push(line);
            }
        }
        true
    }
}
