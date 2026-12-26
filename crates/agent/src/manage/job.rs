//! Viewers hold the job they subscribed to, so replacing a completed job cannot
//! splice two runs together. Only the worker owns the child. For renewals the worker
//! reserves the PID until the output pipe closes or the process group has been killed.
//! Only renewals have a cancellation deadline, and they end with their output.
//! Keep draining package output until the installer exits, even when shutting
//! down, but no longer: a process a package leaves behind may hold the pipe for
//! good. All the installer wrote is in the pipe once it has exited, so the
//! number of bytes there at that moment (FIONREAD) bounds the last read. What
//! such a process writes later is lost and may end it with SIGPIPE.
//! A job starts only through a `Claim` of its slot, taken before the work is
//! prepared: until it is dropped nobody else can start or claim (an agent
//! upgrade claims the plugin slot too). `Claim::start` checks `stopping` under
//! the slot lock that `finish` takes after `stopping` is set, so agent stop
//! either sees a job or keeps it from starting. What a run is about (`I`) is known
//! from before `Claim::start` lets the caller save anything for it until the run is
//! done (or the claim dropped), and `with_subject` answers under the slot lock:
//! without a subject nobody works, or begins to work, meanwhile.
//! Every run has a number, larger than any before it in this process. It starts
//! at the clock, so that a client that kept one over an agent restart cannot
//! name another run with it.
//! A worker can mark stages between its outputs (`Task::enter`); viewers get
//! each mark after the output written before it and before what follows, so one
//! round sends only what was written up to the snapshot that took its marks. A viewer
//! that comes late gets the last 64 KiB of the output, from a whole character on, and
//! so does whoever keeps it (`tail`).
//! `enter`, `commit` and `cancel` decide under one lock: a cancel is refused in
//! a closed stage, after `commit` and after another cancel, and once accepted
//! neither passes again, so a cancelled run cannot succeed. A run calls `commit`
//! before what it does last and once it has failed, and must not go on when that says
//! no. `cancel` does not wait for the end, and records the cancel (`accepted`) before
//! the run can see it.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{Manager, Reply, file_error};
use crate::exec::Limits;
use crate::serve::{Operation, lock};
use rokan_collect::manage::ManageError;

pub(super) const KEEP: usize = 64 * 1024;
const POLL: Duration = Duration::from_millis(25);

pub(crate) struct Job<S, I = ()> {
    slot: Mutex<Slot<S, I>>,
    pub(crate) slow: Option<Duration>,
}

struct Slot<S, I> {
    claimed: bool,
    starting: Option<Arc<I>>,
    last: u64,
    run: Option<Run<S, I>>,
}

struct Run<S, I> {
    task: Arc<Task<S, I>>,
    worker: JoinHandle<()>,
}

impl<S, I> Default for Job<S, I> {
    fn default() -> Self {
        Self {
            slot: Mutex::new(Slot {
                claimed: false,
                starting: None,
                last: 0,
                run: None,
            }),
            slow: None,
        }
    }
}

pub(crate) struct Claim<'a, S, I>(&'a Job<S, I>);

impl<S, I> Drop for Claim<'_, S, I> {
    fn drop(&mut self) {
        let mut slot = lock(&self.0.slot);
        slot.claimed = false;
        slot.starting = None;
    }
}

pub(crate) struct Task<S, I = ()> {
    pub(crate) run: u64,
    info: Arc<I>,
    started: S,
    since: Instant,
    pub(crate) output: Output,
    stage: Mutex<Stage<S>>,
    done: Mutex<Option<S>>,
}

struct Stage<S> {
    marks: Vec<(u64, S)>,
    closed: bool,
}

#[derive(Default)]
struct Seen {
    offset: u64,
    marks: usize,
}

#[derive(Default)]
pub(crate) struct Output {
    cancel: AtomicBool,
    stopping: Arc<AtomicBool>,
    progress: Mutex<Progress>,
}

pub(crate) enum View<'a, S> {
    Idle,
    State(&'a S),
    Output { text: String, truncated: bool },
    Slow,
}

#[derive(Default)]
struct Progress {
    output: VecDeque<u8>,
    total: u64,
}

fn whole(bytes: &[u8]) -> &[u8] {
    let partial = bytes.iter().take_while(|&b| b & 0xc0 == 0x80).count();
    &bytes[partial..]
}

impl Progress {
    fn append(&mut self, data: &[u8]) {
        self.total += data.len() as u64;
        self.output.extend(data);
        self.output.drain(..self.output.len().saturating_sub(KEEP));
    }

    fn next(&mut self, offset: &mut u64, end: u64, done: bool) -> (String, bool) {
        let first = self.total - self.output.len() as u64;
        let truncated = *offset < first;
        let end = end.clamp(first, self.total);
        let from = (*offset).max(first).min(end);
        let mut bytes = &self.output.make_contiguous()[(from - first) as usize..(end - first) as usize];
        if bytes.is_empty() {
            return (String::new(), truncated);
        }
        if truncated {
            bytes = whole(bytes);
        }
        let skipped = (end - from) as usize - bytes.len();
        if !done
            && let Err(e) = std::str::from_utf8(bytes)
            && e.error_len().is_none()
        {
            bytes = &bytes[..e.valid_up_to()];
        }
        *offset = from + (skipped + bytes.len()) as u64;
        (String::from_utf8_lossy(bytes).into_owned(), truncated)
    }
}

impl<S: Clone + Send + Sync + 'static> Job<S> {
    pub(crate) fn start(&self, limits: &Limits<'_>, started: S, run: impl FnOnce(&Output) -> S + Send + 'static) -> Result<(), ManageError> {
        self.claim()?.start(limits, (), |_| started, || Ok(()), |task| run(&task.output)).map(drop)
    }
}

impl<S, I> Slot<S, I> {
    fn taken(&self) -> bool {
        self.claimed || self.run.as_ref().is_some_and(|run| lock(&run.task.done).is_none())
    }
}

impl<S: Clone + Send + Sync + 'static, I: Send + Sync + 'static> Claim<'_, S, I> {
    pub(crate) fn start(
        self,
        limits: &Limits<'_>,
        info: I,
        started: impl FnOnce(u64) -> S,
        save: impl FnOnce() -> Result<(), ManageError>,
        run: impl FnOnce(&Task<S, I>) -> S + Send + 'static,
    ) -> Result<u64, ManageError> {
        let info = Arc::new(info);
        lock(&self.0.slot).starting = Some(info.clone());
        save()?;
        let mut slot = lock(&self.0.slot);
        limits.check()?;
        slot.last = crate::now().max(slot.last + 1);
        let number = slot.last;
        let task = Arc::new(Task {
            run: number,
            info,
            started: started(number),
            since: Instant::now(),
            output: Output {
                stopping: limits.stopping.clone(),
                ..Output::default()
            },
            stage: Mutex::new(Stage {
                marks: Vec::new(),
                closed: false,
            }),
            done: Mutex::new(None),
        });
        let handle = task.clone();
        let worker = thread::Builder::new()
            .spawn(move || {
                let done = run(&handle);
                *lock(&handle.done) = Some(done);
            })
            .map_err(file_error)?;
        slot.run = Some(Run { task, worker });
        Ok(number)
    }
}

impl<S: Clone, I> Job<S, I> {
    pub(super) fn started(&self) -> Option<S> {
        lock(&self.slot).run.as_ref().map(|run| run.task.started.clone())
    }

    pub(crate) fn running(&self) -> bool {
        lock(&self.slot).taken()
    }

    pub(crate) fn with_subject<T>(&self, f: impl FnOnce(Option<&I>) -> T) -> T {
        let slot = lock(&self.slot);
        let running = slot.run.as_ref().filter(|run| lock(&run.task.done).is_none()).map(|run| &run.task.info);
        f(slot.starting.as_ref().or(running).map(Arc::as_ref))
    }

    pub(crate) fn claim(&self) -> Result<Claim<'_, S, I>, ManageError> {
        let mut slot = lock(&self.slot);
        if slot.taken() {
            return Err(ManageError::Busy);
        }
        slot.claimed = true;
        Ok(Claim(self))
    }

    pub(crate) fn finish(&self, cancel: bool) {
        let run = lock(&self.slot).run.take();
        if let Some(Run { task, worker }) = run {
            task.output.cancel.store(cancel, Ordering::Release);
            let _ = worker.join();
        }
    }

    pub(crate) fn cancel(&self, run: u64, accepted: impl FnOnce(&I, Option<&S>)) -> Result<(), ManageError> {
        let task = lock(&self.slot)
            .run
            .as_ref()
            .map(|current| current.task.clone())
            .filter(|task| task.run == run)
            .ok_or(ManageError::NotFound)?;
        let mut stage = lock(&task.stage);
        if lock(&task.done).is_some() {
            return Err(ManageError::NotFound);
        }
        if stage.closed {
            return Err(ManageError::Busy);
        }
        stage.closed = true;
        accepted(&task.info, stage.marks.last().map(|(_, mark)| mark));
        task.output.cancel.store(true, Ordering::Release);
        Ok(())
    }

    pub(crate) fn view(&self, op: &mut Operation<'_>, encode: impl Fn(View<'_, S>) -> Vec<u8>) -> Reply {
        let send = |op: &mut Operation<'_>, view: View<'_, S>| {
            let body = encode(view);
            if body.is_empty() {
                return Err(ManageError::Invalid);
            }
            op.chunk(&body)
        };
        let task = lock(&self.slot).run.as_ref().map(|run| run.task.clone());
        let Some(task) = task else {
            send(op, View::Idle)?;
            return Ok(Vec::new());
        };
        send(op, View::State(&task.started))?;
        let mut seen = Seen::default();
        let mut slow = self.slow;
        while !task.send_new(&mut seen, &mut |view| send(op, view))? {
            if slow.is_some_and(|limit| task.since.elapsed() >= limit) {
                send(op, View::Slow)?;
                slow = None;
            }
            thread::sleep(POLL);
            op.check()?;
        }
        Ok(Vec::new())
    }
}

impl<S: Clone, I> Task<S, I> {
    pub(crate) fn enter(&self, mark: S, open: bool) -> bool {
        let mut stage = lock(&self.stage);
        if self.output.cancelled() {
            return false;
        }
        stage.closed = !open;
        stage.marks.push((self.output.offset(), mark));
        true
    }

    pub(crate) fn commit(&self) -> bool {
        let mut stage = lock(&self.stage);
        stage.closed = true;
        !self.output.cancelled()
    }

    fn send_new(&self, seen: &mut Seen, send: &mut dyn FnMut(View<'_, S>) -> Result<(), ManageError>) -> Result<bool, ManageError> {
        let done = lock(&self.done).clone();
        let (marks, end) = {
            let stage = lock(&self.stage);
            (stage.marks[seen.marks..].to_vec(), self.output.offset())
        };
        for (at, mark) in marks {
            self.send_output(seen, at, true, send)?;
            send(View::State(&mark))?;
            seen.marks += 1;
        }
        self.send_output(seen, end, done.is_some(), send)?;
        if let Some(done) = &done {
            send(View::State(done))?;
        }
        Ok(done.is_some())
    }

    fn send_output(&self, seen: &mut Seen, end: u64, whole: bool, send: &mut dyn FnMut(View<'_, S>) -> Result<(), ManageError>) -> Result<(), ManageError> {
        let (text, truncated) = lock(&self.output.progress).next(&mut seen.offset, end, whole);
        if text.is_empty() {
            return Ok(());
        }
        send(View::Output { text, truncated })
    }
}

impl Output {
    pub(super) fn offset(&self) -> u64 {
        lock(&self.progress).total
    }
    pub(super) fn since(&self, mut offset: u64) -> String {
        lock(&self.progress).next(&mut offset, u64::MAX, true).0
    }

    pub(crate) fn tail(&self) -> Vec<u8> {
        let mut progress = lock(&self.progress);
        let truncated = progress.total > progress.output.len() as u64;
        let bytes = progress.output.make_contiguous();
        if truncated { whole(bytes) } else { bytes }.to_vec()
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || self.stopping.load(Ordering::Acquire)
    }

    pub(crate) fn append(&self, data: &[u8]) {
        lock(&self.progress).append(data);
    }

    pub(crate) fn execute(&self, mut command: Command, renew: Option<(&Manager, Duration, Duration)>) -> io::Result<(ExitStatus, bool)> {
        let (mut reader, writer) = io::pipe()?;
        let cancelled = || self.cancel.load(Ordering::Acquire) || renew.is_some_and(|(manager, _, _)| manager.limits.check().is_err());
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut child = command
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(writer.try_clone()?)
            .stderr(writer)
            .spawn()?;
        drop(command);
        let Some((_, timeout, grace)) = renew else {
            let read = self.read_until(&mut reader, || Ok(child.try_wait()?.is_some()));
            let status = child.wait()?;
            read?;
            return Ok((status, false));
        };
        let group = child.id() as libc::pid_t;
        let mut deadline = Instant::now() + timeout;
        let mut timed_out = false;
        let mut eof = false;
        let mut buffer = [0; 8192];
        let result = loop {
            if eof && !timed_out {
                match child.try_wait() {
                    Ok(Some(status)) => return Ok((status, timed_out)),
                    Err(e) => break Err(e),
                    Ok(None) => {}
                }
            }
            if cancelled() {
                break Ok(());
            }
            if Instant::now() >= deadline {
                if timed_out {
                    break Ok(());
                }
                unsafe {
                    libc::killpg(group, libc::SIGTERM);
                }
                timed_out = true;
                deadline = Instant::now() + grace;
            }
            if eof {
                thread::sleep(POLL);
                continue;
            }
            match readable(&reader) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) => break Err(e),
            }
            match reader.read(&mut buffer) {
                Ok(0) => eof = true,
                Ok(n) => self.append(&buffer[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => break Err(e),
            }
        };
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
        let status = child.wait()?;
        result?;
        Ok((status, timed_out))
    }

    fn read_until(&self, reader: &mut io::PipeReader, mut ended: impl FnMut() -> io::Result<bool>) -> io::Result<()> {
        let mut buffer = [0; 8192];
        while !ended()? {
            if readable(reader)? {
                match reader.read(&mut buffer) {
                    Ok(0) => return Ok(()),
                    Ok(n) => self.append(&buffer[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
        let mut left: libc::c_int = 0;
        if unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONREAD as _, &mut left) } == -1 {
            return Err(io::Error::last_os_error());
        }
        let mut rest = Vec::new();
        reader.take(left as u64).read_to_end(&mut rest)?;
        self.append(&rest);
        Ok(())
    }
}

fn readable(reader: &io::PipeReader) -> io::Result<bool> {
    let mut fd = libc::pollfd {
        fd: reader.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    match unsafe { libc::poll(&mut fd, 1, POLL.as_millis() as i32) } {
        -1 => match io::Error::last_os_error() {
            e if e.kind() == io::ErrorKind::Interrupted => Ok(false),
            e => Err(e),
        },
        ready => Ok(ready > 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::mpsc;

    fn task(output: Output) -> Task<&'static str> {
        Task {
            run: 1,
            info: Arc::default(),
            started: "started",
            since: Instant::now(),
            output,
            stage: Mutex::new(Stage {
                marks: Vec::new(),
                closed: false,
            }),
            done: Mutex::default(),
        }
    }

    #[test]
    fn output_after_a_new_mark_waits_for_that_mark() {
        let task = task(Output::default());
        task.output.append(b"a");
        assert!(task.enter("one", true));
        task.output.append(b"b");
        let (mut seen, mut sent) = (Seen::default(), Vec::new());
        let round = |sent: &mut Vec<String>, seen: &mut Seen| {
            task.send_new(seen, &mut |view| {
                match view {
                    View::Output { text, .. } => sent.push(text),
                    View::State(&"one") => {
                        sent.push("one".into());
                        assert!(task.enter("two", true));
                        task.output.append(b"c");
                    }
                    View::State(state) => sent.push(state.to_string()),
                    _ => panic!(),
                }
                Ok(())
            })
            .unwrap()
        };
        assert!(!round(&mut sent, &mut seen));
        assert_eq!(sent, ["a", "one", "b"]);
        *lock(&task.done) = Some("done");
        assert!(round(&mut sent, &mut seen));
        assert_eq!(sent, ["a", "one", "b", "two", "c", "done"]);
    }

    #[test]
    fn kept_and_live_output_are_cut_alike() {
        let output = Output::default();
        output.append(b"x");
        output.append("é".repeat(KEEP / 2).as_bytes());
        assert_eq!(output.tail(), "é".repeat(KEEP / 2).as_bytes(), "a cut between characters");
        output.append(b"y");
        let tail = String::from_utf8(output.tail()).unwrap();
        assert_eq!(tail, "é".repeat(KEEP / 2 - 1) + "y");
        assert_eq!(lock(&output.progress).next(&mut 0, u64::MAX, true), (tail, true));
    }

    #[test]
    fn a_claim_excludes_and_a_stop_refuses_publication() {
        let (job, limits) = (Job::<u8>::default(), Limits::default());
        let claim = job.claim().unwrap();
        assert!(job.running() && job.claim().is_err());
        limits.stopping.store(true, Ordering::Release);
        assert_eq!(claim.start(&limits, (), |_| 0, || Ok(()), |_| panic!()), Err(ManageError::UNAVAILABLE));
        assert!(!job.running() && job.started().is_none());
    }

    #[test]
    fn runs_within_one_second_have_different_numbers() {
        let (job, limits) = (Job::<u64>::default(), Limits::default());
        let mut last = 0;
        for _ in 0..5 {
            let run = job.claim().unwrap().start(&limits, (), |run| run, || Ok(()), |task| task.run).unwrap();
            assert!(run > last);
            assert_eq!(job.started(), Some(run));
            last = run;
            job.finish(false);
        }
    }

    #[test]
    fn a_run_is_cancelled_once() {
        let (job, limits) = (Job::<u8>::default(), Limits::default());
        let ((entered, stage), (go, wait)) = (mpsc::channel(), mpsc::channel::<()>());
        let body = move |task: &Task<u8>| {
            entered.send(task.enter(1, true)).unwrap();
            wait.recv().unwrap();
            entered.send(task.commit()).unwrap();
            wait.recv().unwrap();
            2
        };
        let run = job.claim().unwrap().start(&limits, (), |_| 0, || Ok(()), body).unwrap();
        assert!(stage.recv().unwrap());
        job.cancel(run, |_, _| {}).unwrap();
        let again = || job.cancel(run, |_, _| panic!("accepted again"));
        assert_eq!(again(), Err(ManageError::Busy));
        go.send(()).unwrap();
        assert!(!stage.recv().unwrap(), "a cancelled run does not commit");
        assert_eq!(again(), Err(ManageError::Busy), "while its end is recorded");
        go.send(()).unwrap();
        job.finish(false);
    }

    #[test]
    fn what_a_program_wrote_just_before_its_end_is_read() {
        let output = Output::default();
        let (mut reader, mut writer) = io::pipe().unwrap();
        writer.write_all(&[b'x'; 512]).unwrap();
        output.read_until(&mut reader, || Ok(true)).unwrap();
        assert_eq!(output.tail().len(), 512, "as much as any pipe takes without a reader");
    }

    #[test]
    fn a_program_that_ended_is_done_whoever_holds_its_output() {
        let run = |left: &str| {
            let output = Output::default();
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &format!("({left}) & printf '%050000d' 7; exit 3")]);
            let asked = Instant::now();
            let (status, _) = output.execute(command, None).unwrap();
            assert!(asked.elapsed() < Duration::from_secs(4), "{left}");
            assert_eq!(status.code(), Some(3), "{left}");
            output.tail()
        };
        let written = run("/bin/sleep 5");
        assert_eq!((written.len(), written.last()), (50_000, Some(&b'7')), "nothing it wrote is lost");
        run("while echo noise; do :; done");
    }
}
