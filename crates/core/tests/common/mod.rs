//! Shared OpenSSH container fixtures and terminal comparisons for local and remote
//! tests. Use the agent build selected by scripts/e2e.sh for the container target.
//! Ignore transient selection and search marks when comparing grids.

#![allow(dead_code)]

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_core::ssh::{
    AgentArch, AgentSystem, AgentTarget, ConnectionManager, HostKeyPrompt, Line, ReconnectPolicy, SessionEvent, Settings, SshTerminal, UserPrompts,
};
use rokan_ssh::BoxFuture;
use rokan_ssh::auth::KbdRequest;
use rokan_term::frame::{SEARCH_FOCUSED, SEARCH_MATCH, SELECTED, WIDE_SPACER};
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use sha2::{Digest as _, Sha256};
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

pub struct NoPrompts;

impl UserPrompts for NoPrompts {
    fn confirm_new_host_key<'a>(&'a self, _prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        panic!("unexpected host key prompt")
    }

    fn password<'a>(&'a self, _connection: Uuid, _user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        panic!("unexpected password prompt")
    }

    fn keyboard_interactive<'a>(&'a self, _connection: Uuid, _request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        panic!("unexpected keyboard-interactive prompt")
    }

    fn banner(&self, _connection: Uuid, _hop: Uuid, _text: &str) {}
}

pub fn docker(container: &str, user: &str, script: &str, stdin: &[u8]) -> String {
    let mut child = Command::new("docker")
        .args(["exec", "-i", "-u", user, container, "sh", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), stdin).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "docker exec as {user} failed: {script}");
    String::from_utf8(output.stdout).unwrap()
}

pub fn container_target(container: &str) -> AgentTarget {
    let arch = match docker(container, "root", "uname -m", b"").trim() {
        "x86_64" => AgentArch::X86_64,
        "aarch64" => AgentArch::Aarch64,
        other => panic!("container architecture {other}"),
    };
    AgentTarget {
        system: AgentSystem::Linux,
        arch,
    }
}

pub fn artefact(target: AgentTarget) -> Vec<u8> {
    assert_eq!(target.system, AgentSystem::Linux);
    let name = match target.arch {
        AgentArch::X86_64 => "ROKAN_E2E_AGENT_X86_64",
        AgentArch::Aarch64 => "ROKAN_E2E_AGENT_AARCH64",
    };
    std::fs::read(std::env::var(name).expect("the agent artefacts are not named; run scripts/e2e.sh")).unwrap()
}

pub fn sum(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub async fn open_for_line(
    manager: &Arc<ConnectionManager>,
    connection: Uuid,
    session: Uuid,
    (size, scrollback): (TermSize, usize),
    line: &Arc<Mutex<Option<Line>>>,
    wait: Duration,
) -> SshTerminal {
    let (tx, outbound) = outbound_channel(1024);
    let terminal = Terminal::new(size, Palette::default(), scrollback, tx, Box::new(|_| {}));
    let line = line.clone();
    let events = Box::new(move |event| {
        if let SessionEvent::Bound(bound) = event {
            *line.lock().unwrap() = Some(bound);
        }
    });
    let opening = manager.open_terminal(connection, session, terminal, outbound, events);
    timeout(wait, opening).await.unwrap().unwrap()
}

pub fn fast_reconnect() -> Settings {
    Settings {
        reconnect: ReconnectPolicy {
            initial: Duration::from_millis(50),
            ..ReconnectPolicy::default()
        },
        ..Settings::default()
    }
}

pub fn rows(terminal: &Terminal) -> Vec<String> {
    let frame = terminal.acquire().unwrap();
    let cols = usize::from(frame.header().cols);
    frame
        .cells()
        .chunks(cols)
        .map(|row| {
            row.iter()
                .filter(|cell| cell.flags & WIDE_SPACER == 0)
                .map(|cell| char::from_u32(cell.ch).unwrap_or(' '))
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

pub type Cell = (u32, u32, u32, u32, u32);

pub struct Grid {
    pub lines: Vec<Vec<Cell>>,
    pub rows: usize,
    pub cursor: (u16, u16, u8),
    pub mode: u32,
}

pub fn grid(terminal: &Terminal) -> Grid {
    terminal.scroll_to_bottom();
    let frame = terminal.acquire().unwrap();
    let header = frame.header();
    let (history, rows, cols) = (header.history_size as usize, usize::from(header.rows), usize::from(header.cols));
    let (cursor, mode) = ((header.cursor.row, header.cursor.col, header.cursor.shape), header.mode);
    drop(frame);
    let marks = SELECTED | SEARCH_MATCH | SEARCH_FOCUSED;
    let mut lines = vec![Vec::new(); history + rows];
    loop {
        let frame = terminal.acquire().unwrap();
        let offset = frame.header().display_offset as usize;
        for (row, cells) in frame.cells().chunks(cols).enumerate() {
            let Some(line) = (history + row).checked_sub(offset).and_then(|at| lines.get_mut(at)) else {
                continue;
            };
            *line = cells
                .iter()
                .map(|cell| {
                    let underline = cell.extra.checked_sub(1).map_or(0, |index| frame.extras()[index as usize].underline_color);
                    (cell.ch, cell.fg, cell.bg, cell.flags & !marks, underline)
                })
                .collect();
        }
        if offset >= history {
            break;
        }
        terminal.scroll_display(rows as i32);
    }
    terminal.scroll_to_bottom();
    Grid { lines, rows, cursor, mode }
}
