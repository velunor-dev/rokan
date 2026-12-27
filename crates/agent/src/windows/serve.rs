//! Requests to the agent on Windows. The administrators are the only callers: the pipe admits no one else, and the
//! account is checked again once the first request was read. No request runs for more than 10 seconds, but the desktop
//! can take longer (desktop.rs) and an update keeps its connection until the service stops or the installer has ended
//! without stopping it. Connections have numbers, since what is reserved over one ends with it.
//!
//! The thread that samples is the only one that writes the history, so it can end the process between two samples. The
//! stop event ends every transfer and the wait for the next sample. `agent.stop` is answered before that. A request
//! that follows ends its connection with an empty frame, also when it is not available. The route is the only one there
//! is. It ends too when the client leaves, or sends no heartbeat for a minute.
//!
//! Delays are measured by a thread that ends with the process (latency.rs). An agent whose measurement does not start
//! answers everything else.
//!
//! The lock file is open without sharing for as long as the agent runs.

use std::fs::{self, File};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use rokan_collect::desktop::DesktopRequest;
use rokan_collect::manage::{ManageError, ManageReply, ManageRequest, Scope};
use rokan_collect::route::RouteRequest;
use rokan_collect::{Request, Unknown, decode_signal_request, encode_info, encode_listing, encode_reading, encode_signalled};
use rokan_host::Limited;
use rokan_winsec::Sid;
use serde::Serialize;
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

use super::desktop::Desktop;
use super::pipe::{Event, Listener, Stream};
use super::service::Failure;
use super::{LIMITS, Layout, install, release, services};
use crate::latency::{self, Latency};
use crate::wire::{ACCEPT_PAUSE, CONNECTIONS, Place, ROUTES, answer, disks, history, next_request, reject, send, status};
use crate::{Ring, Sampler, log, next_beat, now, remaining, route, source};

struct Server {
    layout: Layout,
    ring: Arc<Ring>,
    disks: Arc<Limited<Vec<u8>>>,
    desktop: Desktop,
    latency: Option<Arc<Latency>>,
    routes: Arc<Mutex<usize>>,
    connections: Arc<Mutex<usize>>,
    accepted: AtomicU64,
    stop: Arc<Event>,
}

pub(super) fn run(layout: &Layout, stop: &Arc<Event>, ready: impl FnOnce()) -> Result<(), Failure> {
    let _lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(layout.data.join("lock"))?;
    let start = now();
    let ring = Arc::new(Ring::open(&layout.data.join("history"), start)?);
    let mut sampler = Sampler::new(PathBuf::new(), ring.clone());
    sampler.record(start);
    let listener = Listener::bind(&layout.pipe(), stop).map_err(Failure::Pipe)?;
    let latency = latency::start(&layout.data)
        .inspect_err(|error| log(format_args!("rokan-agent: latency startup: {error}")))
        .ok();
    let server = Arc::new(Server {
        layout: layout.clone(),
        ring,
        disks: Limited::new(source::disks),
        desktop: Desktop::open(layout, stop),
        latency,
        routes: Arc::default(),
        connections: Arc::default(),
        accepted: AtomicU64::new(0),
        stop: stop.clone(),
    });
    let serving = server.clone();
    thread::Builder::new().spawn(move || serve(&serving, listener))?;
    ready();
    loop {
        release();
        if stop.wait(next_beat()) {
            server.desktop.end();
            server.desktop.save_again();
            return Ok(());
        }
        sampler.record(now());
        server.desktop.save_again();
    }
}

fn serve(server: &Arc<Server>, mut listener: Listener) {
    while !server.stop.is_set() {
        match listener.accept() {
            Ok(stream) => admit(server, stream),
            Err(_) if server.stop.is_set() => return,
            Err(error) => {
                log(format_args!("rokan-agent: accept: {error}"));
                server.stop.wait(ACCEPT_PAUSE);
            }
        }
    }
}

fn admit(server: &Arc<Server>, mut stream: Stream) {
    let Some(place) = Place::take(&server.connections, CONNECTIONS) else {
        reject("busy");
        send(&mut stream, &[b"error busy\n"], ACCEPT_PAUSE);
        return;
    };
    let server = server.clone();
    if let Err(error) = thread::Builder::new().spawn(move || {
        let _place = place;
        let line = server.accepted.fetch_add(1, Ordering::Relaxed);
        server.handle(stream, line);
        server.desktop.closed(line);
    }) {
        log(format_args!("rokan-agent: connection: {error}"));
    }
}

impl Server {
    fn handle(&self, mut stream: Stream, line: u64) {
        let mut pending = Vec::new();
        let mut admitted: Option<Sid> = None;
        while let Some(request) = next_request(&mut stream, &mut pending, &LIMITS, None) {
            if self.stop.is_set() {
                return;
            }
            let caller = match &admitted {
                Some(caller) => caller,
                None => match stream.caller() {
                    Ok(caller) if caller.admin => admitted.insert(caller.user),
                    _ => {
                        reject("peer denied");
                        send(&mut stream, &[b"error denied\n"], LIMITS.reply);
                        return;
                    }
                },
            };
            let keep = match request {
                Ok(request) => self.reply(request, caller, &mut stream, &mut pending, line),
                Err(Unknown) => send(&mut stream, &[b"error unsupported\n"], LIMITS.reply),
            };
            if !keep {
                return;
            }
        }
    }

    fn reply(&self, request: Request, caller: &Sid, stream: &mut Stream, pending: &mut Vec<u8>, line: u64) -> bool {
        let result = match request {
            Request::Status => Ok(status(&self.ring)),
            Request::Reading => Ok(encode_reading(&rokan_host::reading()).into_bytes()),
            Request::Info => Ok(encode_info(&rokan_host::info()).into_bytes()),
            Request::Disks => disks(&self.disks, LIMITS.disks),
            Request::History(after) => history(&self.ring, after),
            Request::Processes => {
                let listing = rokan_host::listing();
                let body = encode_listing(&listing);
                if body.is_empty() || listing.boot.is_empty() {
                    Err("unavailable")
                } else {
                    Ok(body.into_bytes())
                }
            }
            Request::Signal(body) => std::str::from_utf8(&body)
                .ok()
                .and_then(decode_signal_request)
                .map(|(target, signal)| encode_signalled(rokan_host::signal(&target, signal)).into_bytes())
                .ok_or("invalid"),
            Request::Manage(name, body) => return self.manage(ManageRequest::decode(name, &body), stream, pending),
            Request::Stop => {
                if send(stream, &[b"ok 0\n"], LIMITS.line) {
                    self.stop.set();
                }
                return false;
            }
            Request::Upgrade(body) => return self.upgrade(&body, stream),
            Request::Desktop(name, body) => match DesktopRequest::decode(name, &body) {
                Some(DesktopRequest::Picture { monitor, known }) => self.desktop.picture(stream, caller, monitor, &known).map(json),
                Some(DesktopRequest::Settings) => self.desktop.settings().map(json),
                Some(DesktopRequest::Set { preview }) => self.desktop.set(preview).map(json),
                Some(DesktopRequest::Allow { on }) => self.desktop.allow(on).map(json),
                Some(DesktopRequest::Use(request)) => self.desktop.act(stream, line, caller, &request).map(json),
                None => Err("invalid"),
            },
            Request::Bench(_) | Request::BenchStatus(_) | Request::BenchCancel(_) => Err("unavailable"),
        };
        answer(stream, result, LIMITS.reply)
    }

    fn upgrade(&self, body: &[u8], stream: &mut Stream) -> bool {
        let copy = match install::stage(&self.layout, body) {
            Ok(copy) => copy,
            Err(word) => return answer(stream, Err(word), LIMITS.reply),
        };
        match install::hand_over(&self.layout, &copy) {
            Ok(installer) => {
                send(stream, &[b"ok 0\n"], LIMITS.reply);
                if !self.stop.wait_or_end(&installer) {
                    let _ = fs::remove_file(copy);
                }
                false
            }
            Err(error) => {
                log(format_args!("rokan-agent: the installer: {error}"));
                let _ = fs::remove_file(copy);
                answer(stream, Err("exec"), LIMITS.reply)
            }
        }
    }

    fn manage(&self, request: Result<ManageRequest, ManageError>, stream: &mut Stream, pending: &mut Vec<u8>) -> bool {
        let follow = request.as_ref().is_ok_and(ManageRequest::follows);
        let _place = if follow {
            let Some(place) = Place::take(&self.routes, ROUTES) else {
                answer(stream, Err("busy"), LIMITS.reply);
                return false;
            };
            Some(place)
        } else {
            None
        };
        let mut broken = false;
        let reply = request.and_then(|request| match request {
            ManageRequest::ServiceList { scope: Scope::System } => ManageReply::Data {
                data: services::list()?,
                truncated: false,
            }
            .encode(),
            request @ (ManageRequest::LatencyList { .. } | ManageRequest::LatencyHistory { .. } | ManageRequest::LatencySet { .. }) => {
                latency::dispatch(self.latency.as_ref(), request)
            }
            ManageRequest::RouteTest { route } => self.route(&route, stream, pending, &mut broken),
            _ => Err(ManageError::UNAVAILABLE),
        });
        if broken {
            return false;
        }
        let Ok(body) = reply.or_else(|error| ManageReply::<()>::Error(error).encode()) else {
            return false;
        };
        let sent = (follow && body.is_empty()) || answer(stream, Ok(body), LIMITS.reply);
        if follow && sent {
            answer(stream, Ok(Vec::new()), LIMITS.reply);
        }
        sent && !follow
    }

    fn route(&self, request: &RouteRequest, stream: &mut Stream, pending: &mut Vec<u8>, broken: &mut bool) -> Result<Vec<u8>, ManageError> {
        let mut heartbeat = Instant::now() + LIMITS.heartbeat;
        route::run(request, |report| {
            if self.stop.is_set() {
                return Err(ManageError::UNAVAILABLE);
            }
            let left = remaining(heartbeat).ok_or(ManageError::Timeout)?;
            if !pending.is_empty() || stream.waiting() {
                match next_request(stream, pending, &LIMITS, Some(heartbeat)) {
                    Some(Ok(Request::Manage("manage.heartbeat", body))) if body.is_empty() => heartbeat = Instant::now() + LIMITS.heartbeat,
                    _ => return Err(ManageError::Invalid),
                }
            }
            match report {
                Some(report) if !answer(stream, Ok(report.to_vec()), left) => {
                    *broken = true;
                    Err(ManageError::UNAVAILABLE)
                }
                _ => Ok(()),
            }
        })
    }
}

fn json(reply: impl Serialize) -> Vec<u8> {
    serde_json::to_vec(&reply).expect("replies always encode")
}
