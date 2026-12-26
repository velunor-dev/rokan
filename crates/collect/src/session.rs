//! Kept-session protocol shared by the agent, holder and core client. Treat frames and exec
//! output as untrusted. Never reserve storage from a declared length alone.
//!
//! Frames: `[kind: u8][length: u32 big-endian][payload]`, the payload at most `LIMIT` (64 KiB).
//! Callers must bound payloads since encode truncates. An oversized incoming frame permanently
//! disables the decoder. Fixed fields are big-endian prefixes so HELLO can grow and REPLAY can
//! append its preamble to the size. The holder enforces dimension bounds. HELLO identifies
//! the protocol, creation time in Unix seconds and started client count. REPLAYED separates
//! historical output and resizes from live data. EXIT carries the exit code or 128 plus signal.
//!
//! Run list and attach without a PTY. Keep the single-quoted /bin/sh command on one line for
//! tcsh. Check agent trust and absolute HOME before exec. Only 32 lowercase hex digits may
//! become a session name in a command or path. Keep the umask of mkdir in its subshell, since
//! the kept shell gets the one the agent was started with.
//!
//! Startup output may lack a final newline. Match the exact rokan-session header for this name
//! anywhere within the first LIMIT bytes, then switch to frames. EOF can precede HELLO. For
//! listings accept only complete LF-terminated name, creation time and client count records
//! with single spaces, keeping the first valid occurrence of each name.

use crate::decimal;

pub const PROTOCOL: u16 = 1;
pub const LIMIT: usize = 64 << 10;

pub const HELLO: u8 = 1;
pub const REPLAY: u8 = 2;
pub const DATA: u8 = 3;
pub const RESIZE: u8 = 4;
pub const REPLAYED: u8 = 5;
pub const EXIT: u8 = 6;
pub const RUN: u8 = 16;
pub const SIZE: u8 = 17;
pub const INPUT: u8 = 18;
pub const END: u8 = 19;

const HEADER: usize = 5;
const LISTED: usize = 256;

pub fn encode(kind: u8, payload: &[u8], out: &mut Vec<u8>) {
    let payload = &payload[..payload.len().min(LIMIT)];
    out.push(kind);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

#[derive(Debug, Default)]
pub struct Decoder {
    buffer: Vec<u8>,
    read: usize,
    broken: bool,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) {
        if self.broken {
            return;
        }
        self.buffer.drain(..self.read);
        self.read = 0;
        self.buffer.extend_from_slice(bytes);
    }

    pub fn frame(&mut self) -> Result<Option<(u8, Vec<u8>)>, TooLong> {
        let rest = &self.buffer[self.read..];
        let Some(&[kind, a, b, c, d]) = rest.first_chunk::<HEADER>() else {
            return Ok(None);
        };
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        if length > LIMIT {
            *self = Decoder {
                broken: true,
                ..Decoder::default()
            };
            return Err(TooLong);
        }
        let Some(payload) = rest.get(HEADER..HEADER + length) else {
            return Ok(None);
        };
        let frame = (kind, payload.to_vec());
        self.read += HEADER + length;
        Ok(Some(frame))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    pub protocol: u16,
    pub created: u64,
    pub attached: u32,
}

impl Hello {
    pub fn payload(&self) -> [u8; 14] {
        let mut payload = [0; 14];
        payload[..2].copy_from_slice(&self.protocol.to_be_bytes());
        payload[2..10].copy_from_slice(&self.created.to_be_bytes());
        payload[10..].copy_from_slice(&self.attached.to_be_bytes());
        payload
    }

    pub fn parse(payload: &[u8]) -> Option<Hello> {
        let (protocol, rest) = payload.split_first_chunk()?;
        let (created, rest) = rest.split_first_chunk()?;
        Some(Hello {
            protocol: u16::from_be_bytes(*protocol),
            created: u64::from_be_bytes(*created),
            attached: u32::from_be_bytes(*rest.first_chunk()?),
        })
    }
}

pub fn size(cols: u16, rows: u16) -> [u8; 4] {
    let ([a, b], [c, d]) = (cols.to_be_bytes(), rows.to_be_bytes());
    [a, b, c, d]
}

pub fn sized(payload: &[u8]) -> Option<(u16, u16)> {
    let &[a, b, c, d] = payload.first_chunk()?;
    Some((u16::from_be_bytes([a, b]), u16::from_be_bytes([c, d])))
}

pub fn exit(payload: &[u8]) -> Option<i32> {
    payload.first_chunk().map(|code| i32::from_be_bytes(*code))
}

pub fn name(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub created: u64,
    pub attached: u32,
}

pub fn line(listed: &Listed) -> String {
    format!("{} {} {}\n", listed.name, listed.created, listed.attached)
}

pub fn listed(output: &[u8]) -> Vec<Listed> {
    let mut sessions: Vec<Listed> = Vec::new();
    for line in output.split_inclusive(|&b| b == b'\n') {
        if sessions.len() == LISTED {
            break;
        }
        let Some(entry) = line.strip_suffix(b"\n").and_then(entry) else {
            continue;
        };
        if !sessions.iter().any(|session| session.name == entry.name) {
            sessions.push(entry);
        }
    }
    sessions
}

fn entry(line: &[u8]) -> Option<Listed> {
    let words: Vec<&str> = std::str::from_utf8(line).ok()?.splitn(4, ' ').collect();
    let [session, created, attached] = words[..] else {
        return None;
    };
    if !name(session) {
        return None;
    }
    Some(Listed {
        name: session.to_owned(),
        created: decimal(created)?,
        attached: decimal(attached)?,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    New,
    Old,
    Gone,
}

pub fn header(name: &str, opened: Opened) -> String {
    let word = match opened {
        Opened::New => "new",
        Opened::Old => "old",
        Opened::Gone => "gone",
    };
    format!("rokan-session {name} {word}\n")
}

pub fn opened(output: &[u8], name: &str) -> Option<(Opened, usize)> {
    if !self::name(name) {
        return None;
    }
    let window = &output[..output.len().min(LIMIT)];
    [Opened::New, Opened::Old, Opened::Gone]
        .into_iter()
        .filter_map(|opened| {
            let line = header(name, opened);
            let at = window.windows(line.len()).position(|candidate| candidate == line.as_bytes())?;
            Some((opened, at + line.len()))
        })
        .min_by_key(|&(_, through)| through)
}

pub fn attach(name: &str, new: bool) -> Option<String> {
    let new = if new { " new" } else { "" };
    self::name(name).then(|| command(&format!("attach \"$d\" {name}{new}")))
}

pub fn list_command() -> String {
    command("list \"$d\"")
}

pub const AGENT_TRUST: &str = include_str!("agent_trust.sh");

fn command(words: &str) -> String {
    let trust = AGENT_TRUST.replace('\n', " ");
    format!(
        "/bin/sh -c '{trust}trusted_agent || exit 127; case $HOME in /*) d=$HOME/.local/share/rokan-agent; (umask 077; mkdir -p \"$d\") && exec /opt/rokan-agent/bin/rokan-agent session {words};; esac; exit 127'"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    fn frames(decoder: &mut Decoder) -> Vec<(u8, Vec<u8>)> {
        let mut got = Vec::new();
        while let Some(frame) = decoder.frame().unwrap() {
            got.push(frame);
        }
        got
    }

    #[test]
    fn a_frame_split_at_every_offset_decodes_whole() {
        let hello = Hello {
            protocol: PROTOCOL,
            created: 1_700_000_000,
            attached: 2,
        };
        let expected = [
            (HELLO, hello.payload().to_vec()),
            (DATA, b"hello".to_vec()),
            (SIZE, size(80, 24).to_vec()),
            (REPLAYED, Vec::new()),
            (99, vec![0xff; 3]),
        ];
        let mut wire = Vec::new();
        for (kind, payload) in &expected {
            encode(*kind, payload, &mut wire);
        }
        for cut in 0..=wire.len() {
            let mut decoder = Decoder::default();
            let mut got = Vec::new();
            for part in [&wire[..cut], &wire[cut..]] {
                decoder.push(part);
                got.extend(frames(&mut decoder));
            }
            assert_eq!(got, expected, "cut at {cut}");
        }
        let mut decoder = Decoder::default();
        let mut got = Vec::new();
        for byte in &wire {
            decoder.push(&[*byte]);
            got.extend(frames(&mut decoder));
        }
        assert_eq!(got, expected);

        let mut wire = Vec::new();
        encode(INPUT, &vec![7; LIMIT], &mut wire);
        encode(INPUT, &vec![8; LIMIT + 1], &mut wire);
        assert_eq!(wire.len(), 2 * (5 + LIMIT));
        let mut decoder = Decoder::default();
        for part in wire.chunks(4096 + 3) {
            decoder.push(part);
        }
        assert_eq!(frames(&mut decoder), [(INPUT, vec![7; LIMIT]), (INPUT, vec![8; LIMIT])]);
    }

    #[test]
    fn a_payload_over_the_limit_is_an_error_once_and_nothing_after() {
        for length in [LIMIT as u32 + 1, u32::MAX] {
            let mut decoder = Decoder::default();
            let mut wire = Vec::new();
            encode(DATA, b"before", &mut wire);
            wire.push(INPUT);
            wire.extend_from_slice(&length.to_be_bytes());
            wire.extend_from_slice(b"rest");
            decoder.push(&wire);
            assert!(decoder.buffer.capacity() < 1024);
            assert_eq!(decoder.frame(), Ok(Some((DATA, b"before".to_vec()))));
            assert_eq!(decoder.frame(), Err(TooLong));
            assert_eq!(decoder.buffer.capacity(), 0);
            assert_eq!(decoder.frame(), Ok(None));
            let mut valid = Vec::new();
            encode(DATA, b"after", &mut valid);
            decoder.push(&valid);
            assert_eq!(decoder.frame(), Ok(None));
            assert_eq!(decoder.buffer.capacity(), 0);
        }
    }

    #[test]
    fn hello_round_trips_and_a_short_one_is_none() {
        let hello = Hello {
            protocol: PROTOCOL,
            created: u64::MAX - 1,
            attached: 8,
        };
        let payload = hello.payload();
        assert_eq!(payload, [0, 1, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe, 0, 0, 0, 8]);
        assert_eq!(Hello::parse(&payload), Some(hello));
        let mut longer = payload.to_vec();
        longer.push(9);
        assert_eq!(Hello::parse(&longer), Some(hello));
        for cut in 0..payload.len() {
            assert_eq!(Hello::parse(&payload[..cut]), None);
        }

        assert_eq!(size(80, 24), [0, 80, 0, 24]);
        assert_eq!(sized(&size(4096, 1)), Some((4096, 1)));
        assert_eq!(sized(b"\0\x50\0\x18\x1b[?2004h"), Some((80, 24)));
        assert_eq!(sized(&[0, 80, 0]), None);
        assert_eq!(exit(&(-1i32).to_be_bytes()), Some(-1));
        assert_eq!(exit(&[0, 0, 0, 130]), Some(130));
        assert_eq!(exit(&[0, 0, 1]), None);
    }

    #[test]
    fn names_are_thirty_two_lowercase_hex() {
        assert!(name(NAME));
        assert!(name(OTHER));
        for bad in [
            "",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "0123456789ABCDEF0123456789abcdef",
            "0123456789abcdeg0123456789abcdef",
            "01234567-89ab-cdef-0123-456789abcdef",
            "../456789abcdef0123456789abcdef0",
            "0123456789abcdef0123456789abcde ",
            "0123456789abcdef0123456789abcde\n",
            "0123456789abcdef0123456789abcdé",
            "-123456789abcdef0123456789abcdef",
        ] {
            assert!(!name(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_listing_skips_bad_lines_and_stops_at_256() {
        let first = Listed {
            name: NAME.to_owned(),
            created: u64::MAX,
            attached: u32::MAX,
        };
        let second = Listed {
            name: OTHER.to_owned(),
            created: 0,
            attached: 0,
        };
        assert_eq!(line(&first), format!("{NAME} 18446744073709551615 4294967295\n"));
        let mut output = Vec::new();
        output.extend_from_slice(b"motd from a start-up file\n");
        output.extend_from_slice(line(&first).as_bytes());
        output.extend_from_slice(b"\xff\xfe 1 1\n");
        output.extend_from_slice(format!("{OTHER} 1 1 1\n").as_bytes());
        output.extend_from_slice(format!("{OTHER} 18446744073709551616 1\n").as_bytes());
        output.extend_from_slice(format!("{OTHER} 1 4294967296\n").as_bytes());
        output.extend_from_slice(format!("{OTHER} +1 1\n").as_bytes());
        output.extend_from_slice(format!("{OTHER} -1 1\n").as_bytes());
        output.extend_from_slice(format!("{OTHER}  1 1\n").as_bytes());
        output.extend_from_slice(format!("{OTHER} 1 1\r\n").as_bytes());
        output.extend_from_slice(format!("{OTHER} 1 \n").as_bytes());
        output.extend_from_slice(format!("{} 1 1\n", NAME.to_uppercase()).as_bytes());
        output.extend_from_slice(format!("{NAME} 5 5\n").as_bytes());
        output.extend_from_slice(line(&second).as_bytes());
        assert_eq!(listed(&output), [first.clone(), second.clone()]);
        let mut cut = output.clone();
        cut.extend_from_slice(format!("{} 1 1", "1".repeat(32)).as_bytes());
        assert_eq!(listed(&cut), [first.clone(), second.clone()]);

        let mut many = output;
        for index in 0..300u32 {
            many.extend_from_slice(b"not a session\n");
            let entry = Listed {
                name: format!("{index:032x}"),
                created: u64::from(index),
                attached: index,
            };
            many.extend_from_slice(line(&entry).as_bytes());
        }
        let got = listed(&many);
        assert_eq!(got.len(), 256);
        assert_eq!(got[..2], [first, second]);
        assert_eq!(got[255].name, format!("{:032x}", 253));
        assert_eq!(listed(b""), []);
    }

    #[test]
    fn the_header_is_found_after_other_output_and_only_for_its_name() {
        assert_eq!(header(NAME, Opened::New), format!("rokan-session {NAME} new\n"));
        assert_eq!(header(NAME, Opened::Old), format!("rokan-session {NAME} old\n"));
        assert_eq!(header(NAME, Opened::Gone), format!("rokan-session {NAME} gone\n"));
        for opened in [Opened::New, Opened::Old, Opened::Gone] {
            let line = header(NAME, opened);
            assert_eq!(opened_in(line.as_bytes()), Some((opened, line.len())));
        }

        let noise = format!("Last login: today\nrokan-session {OTHER} old\nrokan-session {NAME} maybe\nno newline");
        let mut output = noise.clone().into_bytes();
        output.extend_from_slice(header(NAME, Opened::Old).as_bytes());
        let through = output.len();
        output.extend_from_slice(&[DATA, 0, 0, 0, 1, b'x']);
        assert_eq!(opened_in(&output), Some((Opened::Old, through)));
        let other = header(OTHER, Opened::Old);
        assert_eq!(opened(&output, OTHER), Some((Opened::Old, noise.find(&other).unwrap() + other.len())));
        for cut in 0..through {
            assert_eq!(opened_in(&output[..cut]), None, "cut at {cut}");
        }
        assert_eq!(opened(&output, "not a name"), None);

        let mut late = vec![b'x'; LIMIT - header(NAME, Opened::New).len()];
        late.extend_from_slice(header(NAME, Opened::New).as_bytes());
        assert_eq!(opened_in(&late), Some((Opened::New, LIMIT)));
        let mut too_late = vec![b'x'; LIMIT - header(NAME, Opened::New).len() + 1];
        too_late.extend_from_slice(header(NAME, Opened::New).as_bytes());
        assert_eq!(opened_in(&too_late), None);
    }

    fn opened_in(output: &[u8]) -> Option<(Opened, usize)> {
        opened(output, NAME)
    }

    #[test]
    fn session_commands_check_trust_before_exec() {
        for command in [list_command(), attach(NAME, true).unwrap(), attach(NAME, false).unwrap()] {
            assert!(!command.contains('\n'));
            let check = command.find("trusted_agent || exit 127").unwrap();
            assert!(check < command.find("exec /opt/").unwrap());
            for test in ["-user root", "! -perm -020", "! -perm -002", "! -L"] {
                assert!(command[..check].contains(test));
            }
        }
    }

    #[test]
    fn the_attach_command_refuses_a_bad_name() {
        let trust = AGENT_TRUST.replace('\n', " ");
        assert_eq!(
            attach(NAME, true).unwrap(),
            format!(
                "/bin/sh -c '{trust}trusted_agent || exit 127; case $HOME in /*) d=$HOME/.local/share/rokan-agent; (umask 077; mkdir -p \"$d\") && exec /opt/rokan-agent/bin/rokan-agent session attach \"$d\" {NAME} new;; esac; exit 127'"
            )
        );
        assert_eq!(
            attach(NAME, false).unwrap(),
            format!(
                "/bin/sh -c '{trust}trusted_agent || exit 127; case $HOME in /*) d=$HOME/.local/share/rokan-agent; (umask 077; mkdir -p \"$d\") && exec /opt/rokan-agent/bin/rokan-agent session attach \"$d\" {NAME};; esac; exit 127'"
            )
        );
        for bad in ["", "x';reboot;'", &NAME.to_uppercase(), &format!("{NAME} new")] {
            assert_eq!(attach(bad, true), None);
            assert_eq!(attach(bad, false), None);
        }
    }

    #[test]
    fn the_list_command_runs_the_same_program() {
        assert_eq!(list_command(), command("list \"$d\""));
    }
}
