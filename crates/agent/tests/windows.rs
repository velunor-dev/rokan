//! The agent's program on Windows, for scripts/win-agent-tests.sh, which runs these one at a time as an administrator.
//! They look for rokan-agent.exe beside themselves and use the agent named rokan-agent-test, never the real one.
//!
//! A program with bytes added at its end is another program of the same version. The last word of an installer on
//! standard error is its result. A removal by the installed program leaves it in C:\Windows\Temp until the next start.
//! A look that failed does not prove that something is gone (`is_gone`), so the look itself is checked too.
//!
//! This program is also uploaded as an agent that does not answer (`a_version_that_is_not_told`), and its tail says what
//! it does instead. Asked for its version, it runs the tests with that word in their names, as the service, so such a
//! test may do no more than ask the installed program.
//!
//! The log of these tests gets no picture, account or monitors (`shape`). `nothing_is_left` is run by the script at the
//! end, when the test agent was uninstalled.
//!
//! The desktop is only operated in a window of this program itself (`a_window_to_operate`), which the agent opens there.
//! It closes after three minutes at the latest, and puts the mouse and the window in front back if it has them.
//! `a_program_that_keeps_the_screen_on` and `a_person_at_the_keyboard` are programs and not tests either. The first
//! moves the mouse nowhere, as games do, which is not a person. The second presses a key that no keyboard has, with the
//! window of these tests in front, since Windows may drop what is sent to another. `desktop_use_of_the_real_mouse`
//! waits until nobody has used the computer for a minute and no program of an administrator is in front.
//! `desktop_use_of_the_clipboard` puts back what was there, and does nothing when it could not.
//!
//! Edge is opened by the name the Run box knows, with a profile of its own. The long lines written into its page keep
//! it busy until after Enter comes.
//!
//! `measure_the_agent` takes about eleven minutes, ten of them with nothing asked of the service. It counts processor
//! cycles, since Windows counts times in ticks of 16 ms and misses most of what takes less.

#![cfg(windows)]

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::ptr::{null, null_mut};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use rokan_collect::agent::{WINDOWS_DATA_SDDL, WINDOWS_PROGRAM_SDDL};
use rokan_collect::desktop::{
    Action, Area, Button, Change, Clip, DesktopRequest, DesktopSettings, DesktopUse, Direction, Elements, Field, Method, Outcome, PictureReply, Rect, Row,
    TEXT_LIMIT, Target, UseReply, Window, WindowState,
};
use rokan_collect::latency::{LatencyHistory, LatencyLayer, LatencyState, LatencyTarget};
use rokan_collect::manage::{ManageError, ManageReply, ManageRequest, Scope, Service};
use rokan_collect::route::{RouteFault, RouteMethod, RouteReport, RouteRequest, RouteUpdate};
use rokan_collect::{Gpu, Head, Request, Status, Upgrade, decode_filesystems, decode_history, decode_info, decode_listing, decode_reading, decode_status};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{ERROR_SERVICE_DOES_NOT_EXIST, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, RECT, WAIT_TIMEOUT, WPARAM};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenElevation,
    TokenIntegrityLevel, TokenSessionId,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_CREATE_PIPE_INSTANCE, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows_sys::Win32::System::Console::FreeConsole;
use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, GetNamedPipeServerProcessId, PIPE_TYPE_BYTE};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTSActive, WTSEnumerateSessionsW, WTSFreeMemory, WTSQuerySessionInformationW, WTSUserName,
};
use windows_sys::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows_sys::Win32::System::WindowsProgramming::QueryProcessCycleTime;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput, VK_F24,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

const NAME: &str = "rokan-agent-test";
const DATA: &str = r"C:\ProgramData\rokan-agent-test";
const PROGRAMS: &str = r"C:\Program Files\rokan-agent-test";
const PROGRAM: &str = r"C:\Program Files\rokan-agent-test\rokan-agent.exe";
const UNINSTALL_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\rokan-agent-test";
const PIPE: &str = r"\\.\pipe\ProtectedPrefix\Administrators\rokan-agent-test";
const WAIT: Duration = Duration::from_secs(10);
const MEDIUM: u32 = 0x2000;
const RESTART_WAIT: Duration = Duration::from_secs(75);

fn agent() -> PathBuf {
    std::env::current_exe().unwrap().with_file_name("rokan-agent.exe")
}

fn command(word: &str) -> Command {
    let mut command = Command::new(agent());
    command.args([word, NAME]);
    command
}

fn until<T>(what: &str, ready: impl FnMut() -> Option<T>) -> T {
    within(WAIT, what, ready)
}

fn within<T>(limit: Duration, what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(Instant::now() < deadline, "{what}");
        sleep(Duration::from_millis(50));
    }
}

fn status() -> Output {
    command("status").output().unwrap()
}

fn answers() {
    until("the agent does not answer", || status().status.success().then_some(()));
}

struct Foreground(Child);

impl Foreground {
    fn start() -> Self {
        let _ = fs::remove_dir_all(DATA);
        let agent = Self(command("run").spawn().unwrap());
        answers();
        agent
    }

    fn again(&mut self) {
        assert!(self.ended().success());
        self.0 = command("run").spawn().unwrap();
        answers();
    }

    fn ended(&mut self) -> ExitStatus {
        until("the agent still runs", || self.0.try_wait().unwrap())
    }
}

impl Drop for Foreground {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = fs::remove_dir_all(DATA);
    }
}

struct Installed;

impl Installed {
    fn new() -> Self {
        uninstall(&[]);
        let installed = Self;
        assert_eq!(install(b""), "");
        installed
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        if thread::panicking() {
            println!("{}", fs::read_to_string(Path::new(DATA).join("agent.log")).unwrap_or_default());
        }
        let _ = Command::new(agent()).args(["uninstall", NAME]).output();
    }
}

fn uninstall(options: &[&str]) {
    let output = Command::new(agent()).arg("uninstall").args(options).arg(NAME).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

fn altered(tail: &[u8]) -> Vec<u8> {
    [&fs::read(agent()).unwrap(), tail].concat()
}

fn installer(name: &str, tail: &[u8]) -> (PathBuf, Command) {
    fs::create_dir_all(PROGRAMS).unwrap();
    let copy = Path::new(PROGRAMS).join(format!("rokan-agent.{name}.exe"));
    fs::write(&copy, altered(tail)).unwrap();
    let mut command = Command::new(&copy);
    command.args(["install", NAME]).stderr(Stdio::piped());
    (copy, command)
}

fn install(tail: &[u8]) -> String {
    let (copy, mut command) = installer("test", tail);
    let word = word(&command.output().unwrap());
    let _ = fs::remove_file(copy);
    word
}

fn word(output: &Output) -> String {
    let errors = String::from_utf8_lossy(&output.stderr);
    let last = errors.lines().last().unwrap_or_default();
    assert_eq!(output.status.success(), last.is_empty(), "{errors}");
    last.strip_prefix("rokan-agent: ").unwrap_or(last).to_owned()
}

fn programs() -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(PROGRAMS)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn succeeds(program: &str, words: &[&str]) -> bool {
    Command::new(program).args(words).output().unwrap().status.success()
}

fn is_gone() {
    let service = Command::new("sc").args(["query", NAME]).output().unwrap();
    assert_eq!(service.status.code(), Some(ERROR_SERVICE_DOES_NOT_EXIST as i32));
    assert!(succeeds("reg", &["query", UNINSTALL_KEY.rsplit_once('\\').unwrap().0]));
    assert!(!succeeds("reg", &["query", UNINSTALL_KEY]));
    for folder in [PROGRAMS, DATA] {
        assert!(!Path::new(folder).try_exists().unwrap(), "{folder}");
    }
    assert_eq!(status().status.code(), Some(1));
}

fn upgrade(path: &Path, sha256: String) -> Request {
    let path = path.to_str().unwrap().to_owned();
    Request::Upgrade(serde_json::to_vec(&Upgrade { sha256, path }).unwrap())
}

fn sum(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn server(pipe: &File) -> u32 {
    let mut process = 0;
    assert_ne!(unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut process) }, 0);
    process
}

fn service_process() -> u32 {
    server(&Client::open().0)
}

fn permissions(path: &str) -> String {
    let script = format!("(Get-Acl -LiteralPath '{path}').Sddl");
    let output = Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    String::from_utf8(output.stdout).unwrap().trim().replace("D:PAI", "D:P")
}

fn helpers() -> Vec<u32> {
    let service = service_process();
    let listing = decode_listing(&Client::open().text(Request::Processes)).unwrap();
    listing
        .processes
        .iter()
        .filter(|process| process.parent == service)
        .map(|process| process.pid)
        .collect()
}

fn runs(process: u32) -> bool {
    let opened = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, process) };
    if opened.is_null() {
        return false;
    }
    let opened = unsafe { OwnedHandle::from_raw_handle(opened) };
    unsafe { WaitForSingleObject(opened.as_raw_handle(), 0) == WAIT_TIMEOUT }
}

fn shape(reply: &Result<PictureReply, String>) -> String {
    match reply {
        Ok(PictureReply::Picture { width, height, .. }) => format!("picture {width}x{height}"),
        Ok(PictureReply::Same) => "same".into(),
        Ok(PictureReply::None { reason }) => format!("none {reason:?}"),
        Err(word) => word.clone(),
    }
}

fn first_picture(client: &mut Client) -> String {
    until("no picture", || {
        let reply = client.picture("");
        let shape = shape(&reply);
        match reply {
            Ok(PictureReply::Picture {
                id,
                width,
                jpeg,
                user,
                monitors,
                ..
            }) => {
                let jpeg = BASE64_STANDARD.decode(jpeg).unwrap();
                assert!(jpeg.starts_with(&[0xff, 0xd8, 0xff]) && jpeg.ends_with(&[0xff, 0xd9]));
                assert_eq!(width, monitors[0].width.min(640));
                assert!(monitors[0].primary && monitors[0].scale >= 100);
                assert!(user.eq_ignore_ascii_case(&std::env::var("USERNAME").unwrap()), "another account");
                Some(id)
            }
            Err(word) if word == "busy" => None,
            _ => panic!("{shape}: is the test account signed in, with the screen unlocked?"),
        }
    })
}

fn take_name() -> OwnedHandle {
    let name: Vec<u16> = PIPE.encode_utf16().chain([0]).collect();
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        let flags = PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE;
        let pipe = unsafe { CreateNamedPipeW(name.as_ptr(), flags, PIPE_TYPE_BYTE, 1, 0, 0, 0, null()) };
        if pipe != INVALID_HANDLE_VALUE {
            return unsafe { OwnedHandle::from_raw_handle(pipe) };
        }
    }
    panic!("the service keeps the pipe");
}

struct Client(File);

impl Client {
    fn open() -> Self {
        Self(until("the pipe does not open", || File::options().read(true).write(true).open(PIPE).ok()))
    }

    fn head(&mut self) -> Head {
        read_head(&mut self.0)
    }

    fn ask(&mut self, request: &Request) -> Result<Vec<u8>, String> {
        self.0.write_all(request.line().as_bytes()).unwrap();
        self.0.write_all(&request.body()).unwrap();
        self.reply()
    }

    fn reply(&mut self) -> Result<Vec<u8>, String> {
        match self.head() {
            Head::Ok(length) => {
                let mut body = vec![0; length];
                self.0.read_exact(&mut body).unwrap();
                Ok(body)
            }
            Head::Error(word) => Err(word),
        }
    }

    fn text(&mut self, request: Request) -> String {
        String::from_utf8(self.ask(&request).unwrap()).unwrap()
    }

    fn manage<T: DeserializeOwned>(&mut self, request: ManageRequest) -> T {
        self.0.write_all(&line(&request)).unwrap();
        self.data()
    }

    fn data<T: DeserializeOwned>(&mut self) -> T {
        let body = self.reply().unwrap();
        match ManageReply::decode(&body) {
            Ok(ManageReply::Data { data, .. }) => data,
            _ => panic!("{}", String::from_utf8_lossy(&body)),
        }
    }

    fn measure_loopback(&mut self) -> LatencyState {
        let target = LatencyTarget {
            id: 0,
            address: "127.0.0.1".into(),
            host: None,
            label: None,
            method: RouteMethod::Icmp,
            alert_loss: None,
            alert_delay: None,
        };
        self.manage(ManageRequest::LatencySet {
            revision: 0,
            targets: vec![target],
        })
    }

    fn operate(&mut self, action: Action) -> Result<(Option<Method>, Outcome), String> {
        let request = DesktopRequest::Use(DesktopUse {
            owner: "test".into(),
            name: "rokan-agent-test".into(),
            action,
        });
        match serde_json::from_slice(&self.ask(&request.request())?).unwrap() {
            UseReply::Done { method, result, .. } => Ok((method, result)),
            UseReply::Refused { reason, .. } => Err(format!("{reason:?}")),
            UseReply::Waiting { .. } => Err("waiting".into()),
        }
    }

    fn done(&mut self, action: Action) -> Outcome {
        self.operate(action).unwrap().1
    }

    fn windows(&mut self) -> Vec<Window> {
        match self.done(Action::Windows) {
            Outcome::Windows(windows) => windows.windows,
            _ => panic!("no windows"),
        }
    }

    fn picture(&mut self, known: &str) -> Result<PictureReply, String> {
        let request = DesktopRequest::Picture {
            monitor: 0,
            known: known.into(),
        };
        self.ask(&request.request()).map(|body| serde_json::from_slice(&body).unwrap())
    }

    fn preview(&mut self, preview: bool) -> DesktopSettings {
        serde_json::from_slice(&self.ask(&DesktopRequest::Set { preview }.request()).unwrap()).unwrap()
    }

    fn status(&mut self) -> Status {
        decode_status(&self.text(Request::Status)).unwrap()
    }

    fn at_end(&mut self) -> bool {
        match self.0.read(&mut [0]) {
            Ok(read) => read == 0,
            Err(error) => error.kind() == ErrorKind::BrokenPipe,
        }
    }
}

fn line(request: &ManageRequest) -> Vec<u8> {
    let request = request.encode().unwrap();
    [request.line().into_bytes(), request.body().to_vec()].concat()
}

fn read_head(stream: &mut impl Read) -> Head {
    let mut line = Vec::new();
    let mut byte = [0];
    while byte[0] != b'\n' {
        stream.read_exact(&mut byte).unwrap();
        line.push(byte[0]);
    }
    Head::parse(&line[..line.len() - 1]).unwrap()
}

#[test]
fn the_program_names_its_version() {
    let output = Command::new(agent()).arg("version").output().unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, format!("{}\n", env!("CARGO_PKG_VERSION")).as_bytes());
}

#[test]
fn status_and_readings_answer() {
    let _agent = Foreground::start();
    let output = status();
    assert_eq!(
        decode_status(std::str::from_utf8(&output.stdout).unwrap()).unwrap().version,
        env!("CARGO_PKG_VERSION")
    );
    let mut client = Client::open();
    let reading = decode_reading(&client.text(Request::Reading)).unwrap();
    assert!(!reading.cpu.unwrap().cores.is_empty());
    assert!(reading.memory.unwrap().total > 0);
    assert!(decode_info(&client.text(Request::Info)).unwrap().os.starts_with("Windows"));
    let disks = decode_filesystems(&client.text(Request::Disks));
    assert!(disks.iter().any(|disk| disk.path.starts_with("C:")));
    let past = decode_history(&client.text(Request::History(0))).unwrap();
    assert!(!past.points.is_empty());
}

#[test]
fn history_survives_a_restart() {
    let mut agent = Foreground::start();
    let mut client = Client::open();
    let before = decode_history(&client.text(Request::History(0))).unwrap();
    client.ask(&Request::Stop).unwrap();
    agent.again();
    let after = decode_history(&Client::open().text(Request::History(0))).unwrap();
    assert_eq!(after.epoch, before.epoch);
    assert_eq!(after.points[0], before.points[0]);
}

#[test]
fn latency_is_measured_and_survives_a_restart() {
    let mut agent = Foreground::start();
    let mut client = Client::open();
    let set = client.measure_loopback();
    let state = |client: &mut Client| client.manage::<LatencyState>(ManageRequest::LatencyList { after: 0 });
    until("no answer from this computer", || state(&mut client).rows[0].last);
    let points = |client: &mut Client| {
        let layer = LatencyLayer::Fine;
        client.manage::<LatencyHistory>(ManageRequest::LatencyHistory { id: 1, layer, after: 0 }).points
    };
    let before = within(Duration::from_secs(75), "no minute was written", || {
        Some(points(&mut client)).filter(|points| !points.is_empty())
    });
    assert!(before[0].received > 0);
    client.ask(&Request::Stop).unwrap();
    let start = Instant::now();
    agent.again();
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    let mut client = Client::open();
    let after = state(&mut client);
    assert_eq!((after.revision, &after.rows[0].target), (set.revision, &set.rows[0].target));
    assert_eq!(points(&mut client)[0], before[0]);
}

#[test]
fn a_route_is_reported_until_the_client_leaves() {
    let _agent = Foreground::start();
    let route = |target: &str| ManageRequest::RouteTest {
        route: RouteRequest {
            target: target.into(),
            method: RouteMethod::Icmp,
            family: None,
        },
    };
    let mut refused = Client::open();
    assert_eq!(refused.manage::<RouteUpdate>(route("224.0.0.1")), RouteUpdate::Failed(RouteFault::Address));
    assert_eq!(refused.reply(), Ok(Vec::new()));
    assert!(refused.at_end());

    let mut client = Client::open();
    let answered = |update| matches!(update, RouteUpdate::Report(RouteReport { hops, .. }) if hops.iter().any(|hop| hop.received > 0));
    let mut update = client.manage::<RouteUpdate>(route("127.0.0.1"));
    for _ in 0..3 {
        client.0.write_all(&line(&ManageRequest::Heartbeat)).unwrap();
        update = client.data();
    }
    until("this computer does not answer", || {
        let done = answered(update.clone());
        update = client.data();
        done.then_some(())
    });
    client.0.write_all(b"agent.status 0\n").unwrap();
    let mut last = Vec::new();
    until("the route goes on", || {
        let body = client.reply().unwrap();
        if body.is_empty() {
            return Some(());
        }
        last = body;
        None
    });
    assert_eq!(last, ManageReply::<()>::Error(ManageError::Invalid).encode().unwrap());
    assert!(client.at_end());
}

#[test]
fn the_service_sees_the_graphics_cards_of_this_machine() {
    let _installed = Installed::new();
    let mut client = Client::open();
    let names = |cards: Vec<Gpu>| cards.into_iter().map(|card| card.name).collect::<Vec<_>>();
    let cards = names(rokan_host::info().gpus);
    assert_eq!(names(decode_info(&client.text(Request::Info)).unwrap().gpus), cards);
    sleep(Duration::from_secs(1));
    let read = decode_reading(&client.text(Request::Reading)).unwrap().gpu.unwrap_or_default();
    assert!(read.iter().all(|card| card.busy.is_some()), "{read:?}");
    assert_eq!(names(read), cards);
}

#[test]
fn the_thirteenth_connection_is_busy() {
    let _agent = Foreground::start();
    let mut clients: Vec<Client> = (0..12).map(|_| Client::open()).collect();
    until("the connection of the last status is still open", || {
        clients.iter_mut().all(|client| client.ask(&Request::Status).is_ok()).then_some(())
    });
    let mut thirteenth = Client::open();
    assert_eq!(thirteenth.reply(), Err("busy".into()));
    assert!(thirteenth.at_end());
    clients.pop();
    until("the place is not free again", || {
        let mut client = Client::open();
        client.0.write_all(b"agent.status 0\n").ok()?;
        decode_status(std::str::from_utf8(&client.reply().ok()?).unwrap())
    });
}

#[test]
fn processes_and_services_list_this_machine() {
    let _agent = Foreground::start();
    let mut client = Client::open();
    let listing = decode_listing(&client.text(Request::Processes)).unwrap();
    assert!(listing.processes.iter().any(|process| process.pid == std::process::id()));
    let data: Vec<Service> = client.manage(ManageRequest::ServiceList { scope: Scope::System });
    let log = data.iter().find(|service| service.unit.eq_ignore_ascii_case("EventLog")).unwrap();
    assert_eq!(
        (log.active.as_str(), log.sub.as_str(), log.unit_file_state.as_str()),
        ("active", "running", "enabled")
    );
    assert!(!log.description.is_empty());
}

#[test]
fn a_child_is_ended_once() {
    let _agent = Foreground::start();
    let mut child = Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    let mut client = Client::open();
    let listing = decode_listing(&client.text(Request::Processes)).unwrap();
    let process = listing.processes.iter().find(|process| process.pid == child.id()).unwrap();
    let body = format!(
        r#"{{"action":"kill","pid":{},"started_ms":{},"boot":"{}","space":{}}}"#,
        process.pid,
        process.started_ms,
        listing.boot,
        listing.space.unwrap()
    );
    assert_eq!(client.text(Request::Signal(body.clone().into())), "sent\n");
    child.wait().unwrap();
    assert_eq!(client.text(Request::Signal(body.into())), "gone\n");
}

#[test]
fn what_windows_lacks_is_unavailable() {
    let _agent = Foreground::start();
    let mut client = Client::open();
    let unavailable = ManageReply::<()>::Error(ManageError::UNAVAILABLE).encode().unwrap();
    for request in [
        ManageRequest::SiteList,
        ManageRequest::PluginList,
        ManageRequest::TunnelList,
        ManageRequest::ServiceList { scope: Scope::User },
    ] {
        assert_eq!(client.ask(&request.encode().unwrap()).as_ref(), Ok(&unavailable));
    }
    assert_eq!(client.ask(&Request::BenchStatus(1)), Err("unavailable".into()));
    let follow = ManageRequest::LogFollow {
        path: "messages".into(),
        offset: None,
        identity: None,
    };
    assert_eq!(client.ask(&follow.encode().unwrap()).as_ref(), Ok(&unavailable));
    assert_eq!(client.reply(), Ok(Vec::new()));
    assert!(client.at_end());
}

#[test]
fn connect_ends_with_its_input() {
    let _agent = Foreground::start();
    let mut relay = command("connect").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut input = relay.stdin.take().unwrap();
    let output = relay.stdout.as_mut().unwrap();
    input.write_all(b"agent.status 0\n").unwrap();
    let Head::Ok(length) = read_head(output) else { panic!("no status") };
    output.read_exact(&mut vec![0; length]).unwrap();
    drop(input);
    assert!(until("connect still runs", || relay.try_wait().unwrap()).success());
}

#[test]
fn stop_ends_everything() {
    let mut agent = Foreground::start();
    let mut waiting = Client::open();
    waiting.status();
    let mut relay = command("connect").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    assert_eq!(Client::open().ask(&Request::Stop), Ok(Vec::new()));
    assert!(agent.ended().success());
    assert!(waiting.at_end());
    until("connect still runs", || relay.try_wait().unwrap());
    assert_eq!(status().status.code(), Some(1));
}

#[test]
fn install_answers_and_uninstall_leaves_nothing() {
    let _installed = Installed::new();
    assert!(status().status.success());
    assert_eq!(programs(), ["rokan-agent.exe"]);
    assert!(succeeds("sc", &["query", NAME]));
    assert!(succeeds("reg", &["query", UNINSTALL_KEY]));
    let output = Command::new(PROGRAM).args(["uninstall", NAME]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    is_gone();
    uninstall(&[]);
}

#[test]
fn folders_admit_only_administrators() {
    let _installed = Installed::new();
    assert_eq!(permissions(PROGRAMS), WINDOWS_PROGRAM_SDDL.replace("D:PAI", "D:P"));
    assert_eq!(permissions(DATA), WINDOWS_DATA_SDDL.replace("D:PAI", "D:P"));
    Client::open().measure_loopback();
    assert_eq!(permissions(&format!(r"{DATA}\latency")), WINDOWS_DATA_SDDL.replace("D:PAI", "D:P"));
    for file in ["history", r"latency\settings", r"latency\1.fine"] {
        let file = permissions(&format!(r"{DATA}\{file}"));
        assert_eq!(file.matches("(A;").count(), 2, "{file}");
        assert!(file.contains(";;;SY)") && file.contains(";;;BA)"), "{file}");
    }
}

#[test]
fn installing_twice_is_a_repair() {
    let _installed = Installed::new();
    let before = service_process();
    assert_eq!(install(b""), "");
    assert_ne!(service_process(), before);
    assert_eq!(programs(), ["rokan-agent.exe"]);
}

#[test]
fn an_upgrade_keeps_history_and_leaves_one_program() {
    let _installed = Installed::new();
    let before = decode_history(&Client::open().text(Request::History(0))).unwrap();
    let mut relays: Vec<Child> = (0..3)
        .map(|_| {
            let mut relay = Command::new(PROGRAM);
            relay.args(["connect", NAME]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap()
        })
        .collect();
    let next = altered(b"2");
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("next.exe");
    fs::write(&file, &next).unwrap();
    let mut client = Client::open();
    assert_eq!(client.ask(&upgrade(&file, sum(&next))), Ok(Vec::new()));
    assert!(client.at_end());
    for relay in &mut relays {
        until("connect still runs", || relay.try_wait().unwrap());
    }
    answers();
    until("the upgrade leaves files behind", || (programs() == ["rokan-agent.exe"]).then_some(()));
    assert!(fs::read(PROGRAM).unwrap() == next);
    let after = decode_history(&Client::open().text(Request::History(0))).unwrap();
    assert_eq!((after.epoch, &after.points[0]), (before.epoch, &before.points[0]));
}

#[test]
fn the_same_bytes_are_older() {
    let _installed = Installed::new();
    let request = upgrade(&agent(), sum(&altered(b"")));
    assert_eq!(Client::open().ask(&request), Err("older".into()));
    assert_eq!(programs(), ["rokan-agent.exe"]);
}

#[test]
fn a_wrong_sum_changes_nothing() {
    let _installed = Installed::new();
    let before = service_process();
    let mut client = Client::open();
    assert_eq!(client.ask(&upgrade(&agent(), sum(b""))), Err("sum".into()));
    assert_eq!(client.ask(&upgrade(Path::new("rokan-agent.exe"), sum(b""))), Err("file".into()));
    assert_eq!(client.ask(&upgrade(Path::new(r"\\localhost\c$\rokan-agent.exe"), sum(b""))), Err("file".into()));
    assert_eq!(programs(), ["rokan-agent.exe"]);
    assert_eq!(service_process(), before);
}

#[test]
fn a_version_that_is_not_told() {
    let own = std::env::current_exe().unwrap();
    if !own.file_name().unwrap().to_string_lossy().starts_with("rokan-agent.") {
        return;
    }
    let babbles = fs::read(own).unwrap().ends_with(b"babbles");
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end {
        if babbles {
            let _ = std::io::stdout().write_all(&[b'.'; 200]);
        }
        sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_upload_that_does_not_answer_is_ended() {
    let _installed = Installed::new();
    let before = service_process();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("next.exe");
    let own = fs::read(std::env::current_exe().unwrap()).unwrap();
    let refused_after = |tail: &[u8]| {
        let next = [&own, tail].concat();
        fs::write(&file, &next).unwrap();
        let start = Instant::now();
        assert_eq!(Client::open().ask(&upgrade(&file, sum(&next))), Err("exec".into()));
        assert_eq!(programs(), ["rokan-agent.exe"]);
        start.elapsed()
    };
    let (babbles, hangs) = (refused_after(b"babbles"), refused_after(b"hangs"));
    assert!(hangs < Duration::from_secs(30), "{hangs:?}");
    assert!(babbles + Duration::from_secs(2) < hangs, "{babbles:?} {hangs:?}");
    assert_eq!(service_process(), before);
}

#[test]
fn a_taken_pipe_name_restores_the_old_program() {
    let _installed = Installed::new();
    let (copy, mut command) = installer("test", b"2");
    let installer = command.spawn().unwrap();
    let taken = take_name();
    assert_eq!(word(&installer.wait_with_output().unwrap()), "pipe");
    assert!(copy.exists());
    fs::remove_file(copy).unwrap();
    assert!(fs::read(PROGRAM).unwrap() == altered(b""));
    drop(taken);
    within(RESTART_WAIT, "the old service does not come back", || status().status.success().then_some(()));
}

#[test]
fn an_installer_ended_at_any_point_leaves_a_program_that_runs() {
    let _installed = Installed::new();
    for at in 0..20 {
        let (copy, mut command) = installer("test", &[at]);
        let mut installer = command.spawn().unwrap();
        sleep(Duration::from_millis(100) * u32::from(at));
        let _ = installer.kill();
        installer.wait().unwrap();
        let _ = fs::remove_file(copy);
        assert!(succeeds(PROGRAM, &["version"]), "after {at}00 ms");
    }
    assert_eq!(install(b"end"), "");
    assert!(fs::read(PROGRAM).unwrap() == altered(b"end"));
    assert_eq!(programs(), ["rokan-agent.exe"]);
}

#[test]
fn two_installers_one_is_busy() {
    let _installed = Installed::new();
    let started: Vec<(PathBuf, Child)> = ["first", "second"]
        .map(|name| installer(name, name.as_bytes()))
        .into_iter()
        .map(|(copy, mut command)| (copy, command.spawn().unwrap()))
        .collect();
    let mut words: Vec<String> = started
        .into_iter()
        .map(|(copy, installer)| {
            let word = word(&installer.wait_with_output().unwrap());
            let _ = fs::remove_file(copy);
            word
        })
        .collect();
    words.sort();
    assert_eq!(words, ["", "busy"]);
    assert_eq!(programs(), ["rokan-agent.exe"]);
}

#[test]
fn a_crashed_service_comes_back() {
    let _installed = Installed::new();
    let before = service_process();
    assert!(succeeds("taskkill", &["/f", "/pid", &before.to_string()]));
    until("the service does not come back", || {
        (status().status.success() && service_process() != before).then_some(())
    });
}

#[test]
fn a_stop_is_not_undone() {
    let _installed = Installed::new();
    assert_eq!(Client::open().ask(&Request::Stop), Ok(Vec::new()));
    until("the service still answers", || (status().status.code() == Some(1)).then_some(()));
    sleep(Duration::from_secs(4));
    assert_eq!(status().status.code(), Some(1));
}

#[test]
fn a_folder_of_somebody_else_is_not_removed() {
    uninstall(&[]);
    fs::create_dir(DATA).unwrap();
    let file = Path::new(DATA).join("theirs");
    fs::write(&file, b"").unwrap();
    assert!(succeeds("icacls", &[DATA, "/setowner", "*S-1-5-32-545"]));
    let output = command("uninstall").output().unwrap();
    let kept = file.exists();
    assert!(!kept || succeeds("icacls", &[DATA, "/setowner", "*S-1-5-32-544"]));
    uninstall(&[]);
    assert!(kept);
    assert_eq!(word(&output), "foreign");
}

#[test]
fn an_interrupted_undo_is_finished_first() {
    let _installed = Installed::new();
    assert_eq!(Client::open().ask(&Request::Stop), Ok(Vec::new()));
    let old = Path::new(PROGRAMS).join("rokan-agent.old.exe");
    until("the program stays in use", || fs::rename(PROGRAM, &old).ok());
    let taken = take_name();
    assert_eq!(install(b"2"), "pipe");
    drop(taken);
    assert!(fs::read(PROGRAM).unwrap() == altered(b""));
    assert_eq!(programs(), ["rokan-agent.exe"]);
}

#[test]
fn an_agent_in_the_foreground_is_not_the_service() {
    uninstall(&[]);
    let _agent = Foreground::start();
    let word = install(b"");
    let _ = Command::new(agent()).args(["uninstall", "--keep-data", NAME]).output();
    assert_eq!(word, "start");
}

#[test]
fn uninstall_can_keep_the_data() {
    let _installed = Installed::new();
    uninstall(&["--keep-data"]);
    assert!(!Path::new(PROGRAMS).exists());
    assert!(Path::new(DATA).join("history").exists());
    uninstall(&[]);
    assert!(!Path::new(DATA).exists());
}

fn rights(process: u32) -> (bool, u32, u32) {
    let token = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        assert!(!process.is_null());
        let process = OwnedHandle::from_raw_handle(process);
        let mut token = null_mut();
        assert_ne!(OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token), 0);
        OwnedHandle::from_raw_handle(token)
    };
    let ask = |kind: TOKEN_INFORMATION_CLASS, value: *mut c_void, size: usize| {
        let mut length = 0;
        let told = unsafe { GetTokenInformation(token.as_raw_handle(), kind, value, size as u32, &mut length) };
        assert_ne!(told, 0, "{kind}: {}", std::io::Error::last_os_error());
    };
    let (mut elevated, mut session, mut label) = (0u32, 0u32, [0u64; 8]);
    ask(TokenElevation, (&raw mut elevated).cast(), size_of_val(&elevated));
    ask(TokenSessionId, (&raw mut session).cast(), size_of_val(&session));
    ask(TokenIntegrityLevel, label.as_mut_ptr().cast(), size_of_val(&label));
    let integrity = unsafe {
        let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        *GetSidSubAuthority(sid, u32::from(*GetSidSubAuthorityCount(sid)) - 1)
    };
    (elevated != 0, integrity, session)
}

fn own_session() -> u32 {
    let account = std::env::var("USERNAME").unwrap();
    let (mut rows, mut count) = (null_mut(), 0);
    let mut own = Vec::new();
    unsafe {
        assert_ne!(WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut rows, &mut count), 0);
        for row in std::slice::from_raw_parts(rows, count as usize).iter().filter(|row| row.State == WTSActive) {
            let (mut name, mut length) = (null_mut(), 0);
            assert_ne!(
                WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, row.SessionId, WTSUserName, &mut name, &mut length),
                0
            );
            let units = std::slice::from_raw_parts(name, length as usize / 2);
            if String::from_utf16_lossy(units).trim_end_matches('\0').eq_ignore_ascii_case(&account) {
                own.push(row.SessionId);
            }
            WTSFreeMemory(name.cast());
        }
        WTSFreeMemory(rows.cast());
    }
    assert_eq!(own.len(), 1, "the test account is not signed in exactly once");
    own[0]
}

fn open_as_helper(pipe: &Path) -> std::io::Result<File> {
    File::options()
        .access_mode(FILE_GENERIC_READ | FILE_GENERIC_WRITE & !FILE_CREATE_PIPE_INSTANCE)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(pipe)
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_picture_then_same() {
    let _installed = Installed::new();
    let mut client = Client::open();
    let mut id = first_picture(&mut client);
    until("the screen never rests", || {
        let reply = client.picture(&id);
        let shape = shape(&reply);
        match reply {
            Ok(PictureReply::Same) => Some(()),
            Ok(PictureReply::Picture { id: next, .. }) => {
                id = next;
                None
            }
            _ => panic!("{shape}"),
        }
    });
    let helpers = helpers();
    assert_eq!(helpers.len(), 1);
    assert_eq!(rights(helpers[0]), (false, MEDIUM, own_session()));
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_impostor_is_refused() {
    let _installed = Installed::new();
    let service = service_process();
    let impostor = thread::spawn(move || {
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            for pipe in fs::read_dir(r"\\.\pipe\").unwrap().flatten() {
                if pipe.file_name().to_string_lossy().starts_with(&format!("desktop-{NAME}-"))
                    && let Ok(mut pipe) = open_as_helper(&pipe.path())
                    && server(&pipe) == service
                {
                    let mut asked = Vec::new();
                    let _ = pipe.read_to_end(&mut asked);
                    return Some(asked);
                }
            }
        }
        None
    });
    sleep(Duration::from_millis(200));
    assert_eq!(shape(&Client::open().picture("")), "busy");
    let asked = impostor.join().unwrap().expect("the helper connected before the impostor");
    assert!(asked.is_empty());
    until("the helper still runs", || helpers().is_empty().then_some(()));
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_killed_helper_waits() {
    let _installed = Installed::new();
    let mut client = Client::open();
    first_picture(&mut client);
    let killed = Instant::now();
    assert!(succeeds("taskkill", &["/f", "/pid", &helpers()[0].to_string()]));
    assert_eq!(shape(&client.picture("")), "busy");
    assert!(helpers().is_empty());
    within(WAIT * 2, "no picture after the pause", || match shape(&client.picture("")).as_str() {
        "busy" => None,
        shape => {
            assert!(shape.starts_with("picture"), "{shape}");
            Some(())
        }
    });
    assert!(killed.elapsed() >= WAIT);
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_off_ends_the_helper() {
    let _installed = Installed::new();
    let mut client = Client::open();
    first_picture(&mut client);
    let helper = helpers()[0];
    let off = DesktopSettings {
        preview: false,
        stopped_at: None,
        ai: false,
        ai_stopped_at: None,
    };
    assert_eq!(client.preview(false), off);
    assert!(!runs(helper));
    assert_eq!(shape(&client.picture("")), "none Off");
    assert!(helpers().is_empty());
    assert!(client.preview(true).preview);
    first_picture(&mut client);
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_ends_with_the_service() {
    let _installed = Installed::new();
    first_picture(&mut Client::open());
    let helper = helpers()[0];
    assert_eq!(Client::open().ask(&Request::Stop), Ok(Vec::new()));
    until("the helper still runs", || (!runs(helper)).then_some(()));
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_client_that_left_starts_nothing() {
    let _installed = Installed::new();
    let request = DesktopRequest::Picture {
        monitor: 0,
        known: String::new(),
    }
    .request();
    let mut client = Client::open();
    client.0.write_all(&[request.line().as_bytes(), &request.body()].concat()).unwrap();
    drop(client);
    sleep(Duration::from_secs(1));
    assert!(helpers().is_empty());
}

const TITLE: &str = "rokan-agent-test window";

unsafe extern "system" fn count_clicks(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND if first == 1 => unsafe {
            let count = GetWindowLongPtrW(window, GWLP_USERDATA) + 1;
            SetWindowLongPtrW(window, GWLP_USERDATA, count);
            let text: Vec<u16> = format!("clicked {count}").encode_utf16().chain([0]).collect();
            SetWindowTextW(GetDlgItem(window, 3), text.as_ptr());
        },
        WM_TIMER => {
            unsafe { DestroyWindow(window) };
        }
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    }
    0
}

#[test]
#[ignore = "opens a window until somebody closes it"]
fn a_window_to_operate() {
    unsafe {
        FreeConsole();
        let front = GetForegroundWindow();
        let (mut before, mut after) = (POINT { x: 0, y: 0 }, POINT { x: 0, y: 0 });
        GetCursorPos(&mut before);
        let class = WNDCLASSW {
            lpfnWndProc: Some(count_clicks),
            lpszClassName: w!("RokanAgentTest"),
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);
        let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
        let window = CreateWindowExW(
            0,
            class.lpszClassName,
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            120,
            120,
            420,
            300,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        assert!(!window.is_null());
        let child = |class, text, style: u32, y, height, id: isize| {
            CreateWindowExW(
                0,
                class,
                text,
                WS_CHILD | WS_VISIBLE | style,
                20,
                y,
                360,
                height,
                window,
                id as _,
                null_mut(),
                null(),
            )
        };
        child(w!("BUTTON"), w!("Count"), 0, 20, 40, 1);
        child(w!("EDIT"), w!("old"), WS_BORDER | ES_AUTOHSCROLL as u32, 80, 30, 2);
        child(w!("STATIC"), w!("clicked 0"), 0, 130, 30, 3);
        let list = child(w!("LISTBOX"), null(), WS_BORDER | WS_VSCROLL, 170, 80, 4);
        for number in 1..=40 {
            let line: Vec<u16> = format!("line {number}\0").encode_utf16().collect();
            SendMessageW(list, LB_ADDSTRING, 0, line.as_ptr() as LPARAM);
        }
        SetTimer(window, 1, 180_000, None);
        ShowWindow(window, SW_SHOWNOACTIVATE);
        let (mut message, mut place) = (std::mem::zeroed(), std::mem::zeroed::<RECT>());
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            if message.message == WM_KEYDOWN && message.wParam == 0x1b {
                DestroyWindow(window);
            }
            GetWindowRect(window, &mut place);
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        GetCursorPos(&mut after);
        if (place.left..place.right).contains(&after.x) && (place.top..place.bottom).contains(&after.y) {
            SetCursorPos(before.x, before.y);
        }
        SetForegroundWindow(front);
    }
}

fn send(input: INPUT) {
    assert_eq!(unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) }, 1);
}

#[test]
#[ignore = "runs until a window of these tests is closed"]
fn a_program_that_keeps_the_screen_on() {
    let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
    unsafe { FreeConsole() };
    while !unsafe { FindWindowW(w!("RokanAgentTest"), title.as_ptr()) }.is_null() {
        send(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_MOVE,
                    ..unsafe { std::mem::zeroed() }
                },
            },
        });
        sleep(Duration::from_secs(2));
    }
}

#[test]
#[ignore = "presses a key"]
fn a_person_at_the_keyboard() {
    unsafe { FreeConsole() };
    for flags in [0, KEYEVENTF_KEYUP] {
        send(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_F24,
                    dwFlags: flags,
                    ..unsafe { std::mem::zeroed() }
                },
            },
        });
    }
}

struct Operated {
    client: Client,
    window: Window,
    _installed: Installed,
}

fn open(client: &mut Client, name: &str) {
    let program = std::env::current_exe().unwrap().to_str().unwrap().to_owned();
    let arguments = format!("{name} --exact --ignored");
    assert!(matches!(client.done(Action::Open { program, arguments }), Outcome::Opened { .. }));
}

fn open_window(client: &mut Client) -> Window {
    open(client, "a_window_to_operate");
    let window = until("the window does not open", || client.windows().into_iter().find(|window| window.title == TITLE));
    assert!(!window.front && !window.admin);
    window
}

impl Operated {
    fn new() -> Self {
        let installed = Installed::new();
        let mut client = Client::open();
        assert_eq!(client.operate(Action::Windows), Err("DesktopOff".into()));
        client.ask(&DesktopRequest::Allow { on: true }.request()).unwrap();
        let window = open_window(&mut client);
        Self {
            client,
            window,
            _installed: installed,
        }
    }

    fn elements(&mut self) -> Vec<Row> {
        let window = self.window.id.clone();
        match self.client.done(Action::Elements { window, web: false }) {
            Outcome::Elements(Elements { rows, complete: true }) => rows,
            _ => panic!("the elements are not complete"),
        }
    }

    fn row(&mut self, role: &str) -> Row {
        let rows = self.elements();
        let count = rows.len();
        rows.into_iter()
            .find(|row| row.role == role)
            .unwrap_or_else(|| panic!("no {role} in {count} elements"))
    }

    fn find(&mut self, text: &str) -> Outcome {
        self.client.done(Action::Find {
            window: Some(self.window.id.clone()),
            text: Some(text.into()),
            title: None,
        })
    }

    fn has(&mut self, text: &str) {
        until(text, || matches!(self.find(text), Outcome::Found { found: true, .. }).then_some(()));
    }

    fn click(&mut self, target: Target, method: Method) -> Result<Method, String> {
        let action = Action::Click {
            targets: vec![target],
            button: Button::Left,
            count: 1,
            hold: Vec::new(),
            method,
        };
        self.client.operate(action).map(|(method, _)| method.unwrap())
    }

    fn becomes(&mut self, state: WindowState) -> Window {
        until("the window does not change", || {
            let windows = self.client.windows();
            windows.into_iter().find(|window| window.id == self.window.id && window.state == state)
        })
    }

    fn scroll(&mut self, method: Method) {
        let first = |on: &mut Self| on.elements().iter().any(|row| row.name == "line 1");
        assert!(first(self));
        let scroll = |target, direction| Action::Scroll {
            target,
            direction,
            amount: 3,
            method,
        };
        let target = element(self.row("list"));
        self.client.done(scroll(target, Direction::Down));
        until("the list does not scroll", || (!first(self)).then_some(()));
        let target = element(self.row("list"));
        self.client.done(scroll(target, Direction::Up));
        until("the list does not scroll back", || first(self).then_some(()));
    }

    fn front(&mut self) -> Option<String> {
        let front = self.client.windows().into_iter().find(|window| window.front)?;
        assert_ne!(front.id, self.window.id, "the window came to the front");
        Some(front.id)
    }
}

impl Drop for Operated {
    fn drop(&mut self) {
        let action = Action::Window {
            window: self.window.id.clone(),
            change: Change::Close,
        };
        let _ = self.client.operate(action);
    }
}

fn element(row: Row) -> Target {
    Target::Element { id: row.id }
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_use_works_behind_the_window_in_front() {
    let mut on = Operated::new();
    let front = on.front();

    let button = on.row("button");
    assert_eq!(on.click(element(button), Method::Auto), Ok(Method::Accessibility));
    on.has("clicked 1");
    let gone = Outcome::Found { found: false, complete: true };
    assert!(on.find("no such text") == gone);
    let button = on.row("button");
    assert_eq!(on.click(element(button), Method::Message), Ok(Method::Message));
    on.has("clicked 2");

    let field = on.row("edit");
    assert_eq!(field.value.as_deref(), Some("old"));
    let old = element(field);
    for (clear, text, expected) in [(true, "typed 中文😀", "typed 中文😀"), (false, " more", "typed 中文😀 more"), (true, "", "")] {
        let target = element(on.row("edit"));
        let action = Action::Type {
            fields: vec![Field { target, text: text.into() }],
            clear,
            enter: false,
            method: Method::Auto,
        };
        on.client.done(action);
        until("the text does not arrive", || {
            (on.row("edit").value.unwrap_or_default() == expected).then_some(())
        });
    }
    assert_eq!(on.click(old, Method::Auto), Err("StaleElement".into()));
    on.scroll(Method::Accessibility);
    on.scroll(Method::Message);

    let area = Area::Window { id: on.window.id.clone() };
    let screenshot = Action::Screenshot {
        area,
        max_side: 1920,
        elements: true,
    };
    let Outcome::Picture(picture) = on.client.done(screenshot) else {
        panic!("no picture")
    };
    assert!(BASE64_STANDARD.decode(picture.data).unwrap().starts_with(b"\x89PNG"));
    assert!(picture.elements.unwrap().rows.iter().any(|row| row.role == "button"));

    let place = on.row("button").place;
    let point = Target::Point {
        window: on.window.id.clone(),
        x: place.x + place.width as i32 / 2,
        y: place.y + place.height as i32 / 2,
    };
    assert_eq!(on.click(point.clone(), Method::Message), Ok(Method::Message));
    on.has("clicked 3");
    let Rect { x, y, .. } = on.window.place;
    let change = Change::Move {
        x: x + 40,
        y: y + 30,
        size: None,
    };
    let window = on.window.id.clone();
    on.client.done(Action::Window { window, change });
    let moved = until("the window does not move", || {
        let windows = on.client.windows();
        windows.into_iter().find(|window| window.id == on.window.id && window.place.x != x)
    });
    assert!(moved.place.x.abs_diff(x + 40) <= 2 && moved.place.y.abs_diff(y + 30) <= 2);
    let window = on.window.id.clone();
    let change = Change::Move { x, y, size: None };
    on.client.done(Action::Window { window, change });
    assert_eq!(on.click(point, Method::Auto), Err("WindowMoved".into()));
    if front.is_some() {
        assert_eq!(on.front(), front, "another window is in front, or somebody changed it");
    }

    let window = on.window.id.clone();
    let close = Action::Window {
        window: window.clone(),
        change: Change::Close,
    };
    on.client.done(close);
    until("the window stays", || {
        (on.client.operate(Action::Elements {
            window: window.clone(),
            web: false,
        }) == Err("WindowGone".into()))
        .then_some(())
    });
}

const PAGE: &str = r#"<!doctype html><meta charset=utf-8><title>rokan-agent-test page</title>
<style>div { border: 1px solid; width: 30em; height: 5em; overflow: auto }</style>
<textarea aria-label=plain rows=5 cols=60 oninput="show(value.split('\n'))"></textarea>
<div contenteditable role=textbox aria-label=rich oninput="paragraphs(this)"></div>
<div contenteditable role=textbox aria-label=long oninput="paragraphs(this)"></div>
<input aria-label=single oninput="show([value])">
<button id=lengths>none</button>
<script>
function show(lines) { lengths.textContent = lines.map(line => line.length) }
function paragraphs(field) {
    let copy = field.cloneNode(true);
    copy.normalize();
    show([...copy.childNodes].map(node => node.textContent));
}
</script>"#;

struct Page {
    client: Client,
    window: String,
    folder: tempfile::TempDir,
    _installed: Installed,
}

impl Page {
    fn new() -> Self {
        let installed = Installed::new();
        let mut client = Client::open();
        client.ask(&DesktopRequest::Allow { on: true }.request()).unwrap();
        let folder = tempfile::tempdir().unwrap();
        let page = folder.path().join("page.html");
        fs::write(&page, PAGE).unwrap();
        let page = page.to_str().unwrap().replace('\\', "/");
        let profile = folder.path().join("profile");
        let arguments = format!(
            "\"--user-data-dir={}\" --no-first-run --no-default-browser-check \"--app=file:///{page}\"",
            profile.display()
        );
        let program = "msedge".into();
        assert!(matches!(client.done(Action::Open { program, arguments }), Outcome::Opened { .. }));
        let window = until("the page does not open", || {
            let windows = client.windows();
            windows
                .into_iter()
                .find(|window| window.title.starts_with("rokan-agent-test page"))
                .map(|window| window.id)
        });
        Self {
            client,
            window,
            folder,
            _installed: installed,
        }
    }

    fn field(&mut self, name: &str) -> Row {
        self.row("the page has no such field", |row| row.role == "edit" && row.name == name)
    }

    fn row(&mut self, what: &str, wanted: impl Fn(&Row) -> bool) -> Row {
        let action = Action::Elements {
            window: self.window.clone(),
            web: true,
        };
        until(what, || match self.client.done(action.clone()) {
            Outcome::Elements(Elements { rows, .. }) => rows.into_iter().find(&wanted),
            _ => None,
        })
    }

    fn write(&mut self, name: &str, text: &str, clear: bool) -> Result<Method, String> {
        let field = Field {
            target: element(self.field(name)),
            text: text.into(),
        };
        let action = Action::Type {
            fields: vec![field],
            clear,
            enter: false,
            method: Method::Auto,
        };
        self.client.operate(action).map(|(method, _)| method.unwrap())
    }

    fn has_lines(&mut self, lengths: &str) {
        self.row("the lines are not where they belong", |row| row.name == lengths);
    }

    fn holds(&mut self, text: &str) {
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            let value = self.field("plain").value.unwrap_or_default().replace("\r\n", "\n");
            if value == text {
                return;
            }
            assert!(Instant::now() < end, "{value:?} instead of {text:?}");
            sleep(Duration::from_millis(50));
        }
    }

    fn empty(&mut self) {
        assert_eq!(self.write("plain", "", true), Ok(Method::Accessibility));
        self.holds("");
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let action = Action::Window {
            window: self.window.clone(),
            change: Change::Close,
        };
        let _ = self.client.operate(action);
        let end = Instant::now() + Duration::from_secs(10);
        while fs::remove_dir_all(self.folder.path()).is_err() && Instant::now() < end {
            sleep(Duration::from_millis(200));
        }
    }
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked, and Edge"]
fn desktop_use_types_lines_into_a_web_page() {
    let mut page = Page::new();
    for number in 0..20 {
        let text = format!("first line {number}\n第二行 😀\n\nlast line");
        assert_eq!(page.write("plain", &text, false), Ok(Method::Message));
        page.holds(&text);
        page.empty();
    }
    let long = format!("{}\nsecond\n\n{}\nlast", "a".repeat(4000), "b".repeat(1500));
    for _ in 0..5 {
        assert_eq!(page.write("plain", &long, false), Ok(Method::Message));
        page.has_lines("4000,6,0,1500,4");
        page.empty();
    }
    assert_eq!(page.write("rich", "one\nsecond\n\n\nlast", false), Ok(Method::Message));
    page.has_lines("3,6,0,0,4");
    assert_eq!(page.write("long", &long, false), Ok(Method::Message));
    page.has_lines("4000,6,0,1500,4");
    assert_eq!(page.write("single", "one\ntwo", false), Err("NotResponding".into()));
    page.has_lines("3");
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked, and nobody at the computer"]
fn desktop_use_of_the_real_mouse() {
    let mut on = Operated::new();
    open(&mut on.client, "a_program_that_keeps_the_screen_on");
    let window = on.window.id.clone();
    let change = |change| Action::Window {
        window: window.clone(),
        change,
    };
    on.client.done(change(Change::Maximize));
    on.becomes(WindowState::Maximized);
    within(
        Duration::from_secs(150),
        "somebody uses the computer, or a program of an administrator is in front",
        || match on.client.operate(change(Change::Front)) {
            Ok(_) => Some(()),
            Err(word) => {
                assert!(["PersonActive", "AdminWindow"].contains(&word.as_str()), "{word}");
                println!("{word}");
                sleep(Duration::from_secs(2));
                None
            }
        },
    );
    assert!(on.becomes(WindowState::Maximized).front);
    on.client.done(change(Change::Restore));
    on.becomes(WindowState::Normal);
    let button = on.row("button");
    let button = element(button);
    for _ in 0..5 {
        assert_eq!(on.click(button.clone(), Method::Real), Ok(Method::Real));
        sleep(Duration::from_secs(1));
    }
    on.has("clicked 5");
    let text = "real 中文,".repeat(20);
    let field = on.row("edit");
    let action = Action::Type {
        fields: vec![Field {
            target: element(field),
            text: text.clone(),
        }],
        clear: true,
        enter: false,
        method: Method::Real,
    };
    on.client.done(action);
    assert_eq!(on.row("edit").value.as_deref(), Some(text.as_str()));
    on.scroll(Method::Real);
    let window = on.window.id.clone();
    let key = Action::Key {
        window: Some(window.clone()),
        keys: "esc".into(),
        times: 1,
    };
    on.client.done(key);
    until("Escape does not arrive", || {
        on.client.windows().iter().all(|other| other.id != window).then_some(())
    });

    on.window = open_window(&mut on.client);
    let button = element(on.row("button"));
    assert_eq!(on.click(button.clone(), Method::Real), Ok(Method::Real));
    open(&mut on.client, "a_person_at_the_keyboard");
    assert_eq!(on.click(button, Method::Real), Err("PersonActive".into()));
}

#[test]
#[ignore = "needs the test account signed in with the screen unlocked"]
fn desktop_use_of_the_clipboard() {
    let mut on = Operated::new();
    let before = match on.client.operate(Action::ReadClipboard) {
        Ok((_, Outcome::Text { text, truncated: false })) if text.chars().count() <= TEXT_LIMIT => text,
        _ => {
            println!("the clipboard holds something that cannot be put back, so it was left alone");
            return;
        }
    };
    let write = |text: &str| Action::WriteClipboard {
        content: Clip::Text { text: text.into() },
    };
    let written = on.client.operate(write("one\ntwo 中文"));
    let read = on.client.operate(Action::ReadClipboard);
    let restored = on.client.operate(write(&before));
    assert!(written.is_ok() && restored.is_ok());
    let expected = Outcome::Text {
        text: "one\r\ntwo 中文".into(),
        truncated: false,
    };
    assert!(read == Ok((None, expected)), "another text came back");
}

fn usage(process: u32) -> (f64, f64, f64, u64) {
    let mut memory: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    let mut cycles = 0;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        assert!(!process.is_null());
        let process = OwnedHandle::from_raw_handle(process);
        let handle = process.as_raw_handle();
        assert_ne!(GetProcessMemoryInfo(handle, (&raw mut memory).cast(), size_of_val(&memory) as u32), 0);
        assert_ne!(QueryProcessCycleTime(handle, &mut cycles), 0);
    }
    let megabytes = |bytes: usize| bytes as f64 / f64::from(1 << 20);
    (
        megabytes(memory.PrivateUsage),
        megabytes(memory.WorkingSetSize),
        megabytes(memory.PeakWorkingSetSize),
        cycles,
    )
}

fn millions(cycles: u64) -> String {
    format!("{:.1} million", cycles as f64 / 1e6)
}

fn row(what: &str, value: &str) {
    println!("| {what} | {value} |");
}

fn spread(mut times: Vec<Duration>) -> String {
    times.sort();
    format!("median {:.1?}, longest {:.1?}", times[times.len() / 2], times[times.len() - 1])
}

fn memory(process: u32) -> String {
    let (private, working, peak, _) = usage(process);
    format!("private {private:.1} MB, working set {working:.1} MB, peak {peak:.1} MB")
}

#[test]
#[ignore = "takes minutes and needs the test account signed in with the screen unlocked"]
fn measure_the_agent() {
    let _installed = Installed::new();
    println!("\n| What | Measured |\n|---|---|");
    row("Program", &format!("{} bytes", fs::metadata(PROGRAM).unwrap().len()));

    let replies = (0..20).map(|_| {
        let asked = Instant::now();
        let mut relay = command("connect").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        relay.stdin.as_mut().unwrap().write_all(b"agent.status 0\n").unwrap();
        assert!(matches!(read_head(relay.stdout.as_mut().unwrap()), Head::Ok(_)));
        let took = asked.elapsed();
        drop(relay.stdin.take());
        relay.wait().unwrap();
        took
    });
    row("connect until the first reply", &spread(replies.collect()));

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("next.exe");
    let upgrades = (0..5).map(|number| {
        let next = altered(&[number]);
        fs::write(&file, &next).unwrap();
        let mut client = Client::open();
        assert_eq!(client.ask(&upgrade(&file, sum(&next))), Ok(Vec::new()));
        let accepted = Instant::now();
        assert!(client.at_end());
        answers();
        let took = accepted.elapsed();
        until("the installer still runs", || (programs() == ["rokan-agent.exe"]).then_some(()));
        assert!(fs::read(PROGRAM).unwrap() == next);
        took
    });
    row("Upgrade, from ok until the new version answers", &spread(upgrades.collect()));

    let service = service_process();
    let before = usage(service).3;
    sleep(Duration::from_secs(600));
    row("Service after 10 idle minutes", &memory(service));
    row("Processor cycles of the service in them", &millions(usage(service).3 - before));

    let mut client = Client::open();
    first_picture(&mut client);
    let helper = helpers()[0];
    sleep(Duration::from_secs(2));
    row("Helper between pictures", &memory(helper));
    let before = usage(helper).3;
    let mut sizes = Vec::new();
    let pictures = (0..20).map(|_| {
        let asked = Instant::now();
        let reply = client.picture("");
        let took = asked.elapsed();
        let Ok(PictureReply::Picture { jpeg, .. }) = reply else {
            panic!("{}", shape(&reply))
        };
        sizes.push(BASE64_STANDARD.decode(jpeg).unwrap().len());
        took
    });
    row("Picture, asked of the service", &spread(pictures.collect()));
    row("Helper right after a picture", &memory(helper));
    sizes.sort();
    row("Size of a picture", &format!("median {} bytes, largest {} bytes", sizes[10], sizes[19]));
    row("Processor cycles of the helper for each", &millions((usage(helper).3 - before) / 20));
    row("Service after the pictures", &memory(service));
}

#[test]
#[ignore = "other tests leave an agent while they run"]
fn nothing_is_left() {
    is_gone();
}
