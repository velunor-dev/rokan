//! Compare checkpoint replay with uninterrupted rokan_term output across split sequences, mode
//! changes and resizes. Align long streams at the bottom and omit the initial screen because
//! checkpoints lack rows and earlier cell contents. See modes.rs for saved-cursor limits.

use std::sync::Arc;

use rokan_agent::session::modes::Screen;
use rokan_term::frame::{SEARCH_FOCUSED, SEARCH_MATCH, SELECTED};
use rokan_term::palette::Palette;
use rokan_term::session::{Outbound, OutboundRx, TermSize, Terminal, TryRecv, outbound_channel};

const COLS: u16 = 80;
const ROWS: u16 = 24;

fn terminal() -> (Arc<Terminal>, OutboundRx) {
    let (tx, rx) = outbound_channel(1024);
    let size = TermSize {
        cols: COLS,
        rows: ROWS,
        cell_width: 8,
        cell_height: 16,
    };
    (Terminal::new(size, Palette::default(), 100_000, tx, Box::new(|_| {})), rx)
}

const QUERIES: &[u8] =
    b"\x1b[?1$p\x1b[?6$p\x1b[?7$p\x1b[?25$p\x1b[?1000$p\x1b[?1002$p\x1b[?1003$p\x1b[?1004$p\x1b[?1005$p\x1b[?1006$p\x1b[?1049$p\x1b[?2004$p\x1b[4$p\x1b[20$p";

type Line = Vec<(u32, u32, u32, u32, u32)>;

#[derive(Debug, PartialEq)]
struct Seen {
    lines: Vec<Line>,
    cursor: (u16, u16, u8),
    mode: u32,
    reports: Vec<u8>,
}

fn seen(terminal: &Terminal, replies: &OutboundRx, scrollback: bool) -> Seen {
    terminal.feed(QUERIES);
    let mut reports = Vec::new();
    while let TryRecv::Msg(Outbound::Bytes(bytes)) = replies.try_recv() {
        reports.extend(bytes);
    }
    assert_eq!(reports.iter().filter(|&&byte| byte == b'y').count(), 14);
    terminal.scroll_to_bottom();
    let frame = terminal.acquire().unwrap();
    let header = frame.header();
    let (cursor, mode) = ((header.cursor.row, header.cursor.col, header.cursor.shape), header.mode);
    let history = if scrollback { header.history_size as usize } else { 0 };
    let mut lines = vec![Line::new(); history + usize::from(ROWS)];
    loop {
        let frame = terminal.acquire().unwrap();
        let offset = frame.header().display_offset as usize;
        let marks = SELECTED | SEARCH_MATCH | SEARCH_FOCUSED;
        for (row, cells) in frame.cells().chunks(usize::from(COLS)).enumerate() {
            lines[history - offset + row] = cells
                .iter()
                .map(|cell| {
                    let underline = cell.extra.checked_sub(1).map_or(0, |index| frame.extras()[index as usize].underline_color);
                    (cell.ch, cell.fg, cell.bg, cell.flags & !marks, underline)
                })
                .collect();
        }
        if offset == history {
            break;
        }
        terminal.scroll_display(i32::from(ROWS));
    }
    terminal.scroll_to_bottom();
    Seen { lines, cursor, mode, reports }
}

fn random(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut state = seed;
    move |below| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % below
    }
}

struct Kept {
    history: Vec<u8>,
    checkpoints: Vec<(u64, Vec<u8>)>,
    queued: Vec<u8>,
}

fn keep(stream: &[u8], spacing: u64) -> Kept {
    let mut screen = Screen::new(spacing);
    screen.resize(COLS, ROWS);
    let mut history = Vec::new();
    let mut random = random(0x2545_f491_4f6c_dd1d);
    let mut rest = stream;
    while !rest.is_empty() {
        let (piece, after) = rest.split_at(rest.len().min(1 + random(40) as usize));
        screen.feed(piece, &mut |main| history.extend_from_slice(main));
        rest = after;
    }
    let tracker = screen.tracker();
    let checkpoints = tracker.checkpoints().map(|(offset, modes)| (offset, modes.preamble())).collect();
    let queued = match screen.entry() {
        Some((entry, modes)) => [tracker.modes().transition(modes), stream[*entry as usize..].to_vec()].concat(),
        None => Vec::new(),
    };
    Kept { history, checkpoints, queued }
}

fn compare(stream: &[u8], kept: &Kept, until: usize) -> (usize, Vec<(u64, usize)>) {
    let (whole, replies) = terminal();
    whole.feed(stream);
    let expected = seen(&whole, &replies, true);
    let mut compared = 0;
    let mut different = Vec::new();
    for (offset, preamble) in kept.checkpoints.iter().filter(|(offset, _)| *offset as usize <= until) {
        let (replayed, replies) = terminal();
        replayed.feed(b"\x1bc");
        replayed.feed(preamble);
        replayed.feed(&kept.history[*offset as usize..]);
        replayed.feed(&kept.queued);
        let got = seen(&replayed, &replies, true);
        compared += 1;
        assert!(got.lines.len() > usize::from(ROWS) + 5, "{offset}");
        let lines = &got.lines[usize::from(ROWS)..];
        let below = &expected.lines[expected.lines.len() - lines.len()..];
        let lines = lines.iter().zip(below).filter(|(a, b)| a != b).count();
        if lines > 0 || (got.cursor, got.mode, &got.reports) != (expected.cursor, expected.mode, &expected.reports) {
            different.push((*offset, lines));
        }
    }
    (compared, different)
}

fn ending(out: &mut Vec<u8>) -> usize {
    let end = out.len();
    for line in 0..30 {
        out.extend_from_slice(format!("end {line:02} lqqk qqq {}\r\n", "z".repeat(line * 3)).as_bytes());
    }
    end
}

fn corpus() -> (Vec<u8>, usize) {
    let mut random = random(0x9e37_79b9_7f4a_7c15);
    let changes: [&[u8]; 28] = [
        b"\x1b[31m",
        b"\x1b[1;44m",
        b"\x1b[38;5;208m",
        b"\x1b[38:2::10:200:30m",
        b"\x1b[4;7m",
        b"\x1b[4:3;58;5;196m",
        b"\x1b[m",
        b"\x1b(0",
        b"\x1b(B",
        b"\x1b)0\x0e",
        b"\x0f",
        b"\x1b[?2004h",
        b"\x1b[?2004l",
        b"\x1b[?1002h\x1b[?1006h",
        b"\x1b[?1002l",
        b"\x1b[?1h",
        b"\x1b[?1l",
        b"\x1b[?25l",
        b"\x1b[?25h",
        b"\x1b[?1004h",
        b"\x1b[?7l",
        b"\x1b[4h",
        b"\x1b[4l",
        b"\x1b[20h",
        b"\x1b[20l",
        b"\x1b[?47h",
        b"\x1b[?1047h\x1b[?1048h",
        b"\x1b[?47l\x1b[?1047l\x1b[?1048l",
    ];
    let mut out = Vec::new();
    let mut alternate = false;
    for block in 0..160 {
        for _ in 0..1 + random(3) {
            out.extend_from_slice(changes[random(changes.len() as u64) as usize]);
        }
        if random(5) == 0 {
            out.extend_from_slice(b"\x1b[?7h");
        }
        if block == 8 {
            out.extend_from_slice(b"\x1bc");
            alternate = false;
        }
        if random(6) == 0 {
            out.extend_from_slice(if alternate { b"\x1b[r\x1b[?1049l" } else { b"\x1b[?1049h\x1b[H\x1b[2J" });
            alternate = !alternate;
        }
        if random(10) == 0 {
            for step in 0..30 {
                out.extend_from_slice(
                    format!(
                        "\r{block:03} [{}{}] \x1b[6D{step:02}%\x1b[Z\x08\x1b[2C!\tq",
                        "#".repeat(step),
                        " ".repeat(30 - step)
                    )
                    .as_bytes(),
                );
            }
            for segment in 0..120 {
                out.extend((0..30 + random(20)).map(|index| b'a' + ((segment + index) % 23) as u8));
                out.extend_from_slice([&b"\x1b[4D"[..], b"\x08\x08", b"\x1b[Z", b"\t", b"\x1b[3C", b"\x1b[2Z\x1b[I"][random(6) as usize]);
            }
            out.extend_from_slice(b"\r\n");
        }
        for line in 0..4 + random(8) {
            match random(if alternate { 6 } else { 4 }) {
                0 => out.extend_from_slice(format!("B{block:03}L{line:02} lqqk xx mqqj {}", "x".repeat(random(150) as usize)).as_bytes()),
                1 => out.extend_from_slice(format!("{}中文{}", "w".repeat(78), "e".repeat(random(5) as usize)).as_bytes()),
                2 => {
                    out.extend_from_slice(format!("B{block:03}L{line:02} abc\x1b[5Dxy\x1b[{}G\tq\x1b[Z\x08r\x1b[3Cs\x1b7tu\x1b8v", 20 + random(60)).as_bytes())
                }
                3 => out.extend_from_slice(format!("B{block:03} \x1b[42mbg{}\x1b[49m tail", " ".repeat(random(90) as usize)).as_bytes()),
                4 => out.extend_from_slice(format!("\x1b[{};{}H at {block}\x1b7\x1b[H\x1b[2L\x1b8", 1 + random(24), 1 + random(80)).as_bytes()),
                _ => out.extend_from_slice(format!("\x1b[{};{}r\x1b[{}B at {block}", 1 + random(8), 12 + random(13), random(20)).as_bytes()),
            }
            out.extend_from_slice(if random(4) == 0 { b"\n" } else { b"\r\n" });
        }
    }
    if alternate {
        out.extend_from_slice(b"\x1b[r\x1b[?1049l");
    }
    let end = ending(&mut out);
    (out, end)
}

fn history_offset(stream: &[u8], kept: &Kept, offset: usize) -> usize {
    kept.history.len() - (stream.len() - offset)
}

#[test]
fn a_replay_from_every_checkpoint_matches_the_whole_stream() {
    let (stream, end) = corpus();
    for mode in [&b"\x1b[?47h"[..], b"\x1b[?1047h", b"\x1b[?1049h", b"\x1b[4h", b"\x1b[20h", b"\x1bc"] {
        assert!(stream.windows(mode.len()).any(|window| window == mode), "{mode:?}");
    }
    let kept = keep(&stream, 512);
    assert!(kept.history.len() < stream.len());
    let (compared, different) = compare(&stream, &kept, history_offset(&stream, &kept, end));
    println!(
        "stream {} bytes, history {}, {} checkpoints, {compared} compared",
        stream.len(),
        kept.history.len(),
        kept.checkpoints.len()
    );
    assert!(compared > 50);
    assert_eq!(different, []);
}

#[test]
fn a_long_line_replays_aligned() {
    let pattern: Vec<char> = "abcdefghij0123456789中".chars().collect();
    let mut stream = b"$ prompt\r\n".to_vec();
    let line: String = (0..30_000).map(|index| pattern[index * 7 % pattern.len()]).collect();
    stream.extend_from_slice(line.as_bytes());
    let kept = keep(&stream, 997);
    let until = stream.len() - 4 * usize::from(ROWS) * usize::from(COLS);
    let (compared, different) = compare(&stream, &kept, until);
    assert!(compared >= 8, "{compared}");
    assert_eq!(different, []);
}

#[test]
fn modes_carried_out_of_the_alternate_screen_survive_a_replay() {
    let mut stream = Vec::new();
    for line in 0..30 {
        stream.extend_from_slice(format!("before {line}\r\n").as_bytes());
    }
    for index in 0..3 {
        stream.extend_from_slice(b"\x1b[?1049h\x1b[H\x1b[2J");
        stream.extend_from_slice(b"\x1b[?2004h\x1b[?1h\x1b[?1000h\x1b[?1006h\x1b[?1004h\x1b[4h\x1b[1;35m\x1b(0\x1b[5;5Halt lqqk");
        stream.extend_from_slice(b"\x1b[?1049l");
        for line in 0..5 {
            stream.extend_from_slice(format!("after {index} {line} lqqk\r\n").as_bytes());
        }
    }
    let end = ending(&mut stream);
    let kept = keep(&stream, 16);
    let (compared, different) = compare(&stream, &kept, history_offset(&stream, &kept, end));
    assert!(compared > 20, "{compared}");
    assert_eq!(different, []);
}

fn check(stream: &[u8], tail: &[u8]) -> Vec<u64> {
    let kept = keep(stream, 1);
    let (whole, replies) = terminal();
    whole.feed(stream);
    whole.feed(tail);
    let expected = seen(&whole, &replies, false);
    let mut different = Vec::new();
    for (offset, preamble) in &kept.checkpoints {
        let (replayed, replies) = terminal();
        replayed.feed(b"\x1bc");
        replayed.feed(preamble);
        replayed.feed(&kept.history[*offset as usize..]);
        replayed.feed(&kept.queued);
        replayed.feed(tail);
        if seen(&replayed, &replies, false) != expected {
            different.push(*offset);
        }
    }
    different
}

#[test]
fn only_the_screen_the_terminal_switches_is_left_out_of_the_history() {
    for (stream, tail) in [
        (&b"\x1b[?1049h\x1b[31mabc\x1b[?47lXYZ"[..], &b"\x1b[2JQ"[..]),
        (b"\x1b[?1049h\x1b[32mabc\x1b[?1047l\x1b[?1048lXYZ\x1b[?1049lQ", b"\x1b[2JQ"),
        (b"ab\x1b[?47h\x1b[31mcd\x1b[?1047h\x1b[?1048hef\x1b[?47l\x1b[?1048lgh", b"\x1b[2JQ"),
        (b"\x1b[?1049h\x1b[?1049h\x1b[33mab\x1b[?1049lcd\x1b[?1049lef", b"\x1b[2JQ"),
        (b"\x1b[?1049h\x1b[31m\x1b[?2004hab\x1bccd", b"\x1b[2JQ"),
    ] {
        assert_eq!(check(stream, tail), [0u64; 0], "{stream:?}");
    }
}

#[test]
fn a_saved_cursor_is_kept_per_screen() {
    for (stream, tail) in [
        (&b"\x1b[31m\x1b[?1049h\x1b[32m\x1b7\x1b[?1049l\x1b[?1049h"[..], &b"\x1b[2JX\x1b8Y"[..]),
        (b"\x1b[10G\x1b7\rabc", b"\x1b[2J\x1b8X"),
        (
            b"\x1b[34m\x1b[20G\x1b7\x1b[?1049h\x1b[35m\x1b[5G\x1b7\x1b[?1049l\x1b[m\r",
            b"\x1b[2JX\x1b8Y\x1b[?1049h\x1b8Z",
        ),
    ] {
        assert_eq!(check(stream, tail), [0u64; 0], "{stream:?}");
    }
}

#[test]
fn saving_and_restoring_the_cursor_matches_the_terminal() {
    let stream = b"\x1b[31m\x1b(0\x1b)0\x0e\x1b[12G\x1b7\x1b[1;32m\x1b(B\x1b)B\x0f\rlq\x1b[?1049h\x1b[33m\x1b)0\x0e\x1b[5G\x1b[s\x1b[4m\x1b(0\x1b[?1049lqk\x1b8lq\x1b[?1049hqk";
    assert_eq!(check(stream, b"\x1b[2Jlqk\x1b[ulqk\x1b8lqk\x0flqk"), [0u64; 0]);
    assert_eq!(check(stream, b"\x1b[?1049l\x1b[2J\x1b8lqk\x1b[ulqk\x0elqk\x1b[?1049h\x1b8lqk"), [0u64; 0]);
    assert_eq!(
        check(b"\x1b[7m\x1b[30G\x1b[s\x1b[m\x1b7\x1b[?1049h\x1b[u", b"\x1b[2JX\x1b8Y\x1b[?1049lZ\x1b8W"),
        [0u64; 0]
    );
}

#[test]
fn sgr_matches_the_terminal() {
    for case in [
        &b"\x1b[31m\x1b[38;5;256m"[..],
        b"\x1b[38;1m",
        b"\x1b[1m\x1b[21m",
        b"\x1b[1;2m\x1b[21m",
        b"\x1b[1;2m\x1b[22m",
        b"\x1b[38;2;300;1;2m",
        b"\x1b[38;2;1;2m",
        b"\x1b[38;5m",
        b"\x1b[38;7m",
        b"\x1b[38:2::1:2:3m",
        b"\x1b[38:2:1:2:3m",
        b"\x1b[38:2:1:2:3:4:5m",
        b"\x1b[48:5:208m",
        b"\x1b[48:5:300m\x1b[44m\x1b[48:5:300m",
        b"\x1b[38:5m",
        b"\x1b[4:3m",
        b"\x1b[4:1m",
        b"\x1b[4:7m",
        b"\x1b[4:2m\x1b[4m",
        b"\x1b[4:4m\x1b[4:0m",
        b"\x1b[4:5m\x1b[24m",
        b"\x1b[58;5;9m\x1b[4m",
        b"\x1b[58:2::1:2:3m\x1b[4m\x1b[59m",
        b"\x1b[5;6;53m",
        b"\x1b[7;8;9m\x1b[27m",
        b"\x1b[7;8;9;3m\x1b[28;29;23m",
        b"\x1b[93;104m",
        b"\x1b[31;42m\x1b[m",
        b"\x1b[31;42m\x1b[0m",
        b"\x1b[31;42m\x1b[39;49m",
        b"\x1b[1:2m\x1b[31:1m",
        b"\x1b[38;5;196;1;48;2;1;2;3;4m",
        b"\x1b[38;2;10;20;30;48;5;17;58;5;3;1;2;3;4:3;7;8;9m",
    ] {
        assert_eq!(check(case, b"\x1b[2JX"), [0u64; 0], "{case:?}");
    }
}

#[test]
fn margins_and_tabs_match_the_terminal() {
    let lines = b"\x1b[2J\x1b[H\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\nZ";
    for (stream, tail) in [
        (&b"\x1b[3;12r\x1b[20G\x1b[10;5r"[..], &b"\x1b[2JX"[..]),
        (b"\x1b[3;12r\x1b[10;5rab", &lines[..]),
        (b"\x1b[3;12r\x1b[30rab", lines),
        (b"\x1b[5rab", lines),
        (b"\x1b[0;0rab\x1b[2;30r", lines),
        (b"\x1b[?1049h\x1b[3;12r\x1b[?1049lab", lines),
        (b"\x1b[12G\x1b[Z", b"\x1b[2JX"),
        (b"\x1b[40G\x1b[3Z\x1b[2I", b"\x1b[2JX"),
        (b"\x1b[3G\x1b[Z\x1b[Z", b"\x1b[2JX"),
        (b"\x1b[79G\t\t", b"\x1b[2JX"),
        (b"\x1b[40G\x1b[?6h", b"\x1b[2JX"),
        (b"\x1b[?6h\x1b[40G\x1b[?6l", b"\x1b[2JX"),
    ] {
        assert_eq!(check(stream, tail), [0u64; 0], "{stream:?}");
    }
}

#[test]
fn modes_match_the_terminal() {
    let set = b"\x1b[4h\x1b[20h\x1b[?6h\x1b[?7l\x1b[?25l\x1b[?1003h\x1b[?1005h\x1b[?1004h\x1b[?2004h\x1b[?1h";
    for stream in [
        &set[..],
        &[
            &set[..],
            b"\x1b[4l\x1b[20l\x1b[?6l\x1b[?7h\x1b[?25h\x1b[?1003l\x1b[?1005l\x1b[?1004l\x1b[?2004l\x1b[?1l",
        ]
        .concat(),
        &[&b"\x1b[?1049h"[..], set, b"\x1b[?1049l"].concat(),
        &[&b"\x1b[?1000h\x1b[?1006h"[..], set, b"\x1b[?1002h\x1b[?1005l"].concat(),
    ] {
        assert_eq!(check(stream, b"X"), [0u64; 0], "{stream:?}");
    }
}

fn at_every_boundary(parts: &[&[u8]], tail: &[u8]) -> Vec<(usize, Vec<u64>)> {
    (0..=parts.len())
        .map(|split| (split, check(&parts[..split].concat(), &[&parts[split..].concat(), tail].concat())))
        .filter(|(_, different)| !different.is_empty())
        .collect()
}

#[test]
fn saved_cursor_after_region_change() {
    for (case, initial, column, tail) in [
        ("absolute", &b"\x1b[10G"[..], &b"\x1b[10G"[..], &b"Y"[..]),
        ("return to main", b"\x1b[10G", b"\x1b[10G", b"Y\x1b[?1049lZ"),
        ("origin mode", b"\x1b[5;20r\x1b[?6h\r\x1b[9C", b"\r\x1b[9C", b"Y"),
    ] {
        let parts = [
            initial,
            b"\x1b[?1049h",
            b"\x1b[3;12r",
            column,
            b"\x1b7",
            b"\x1b[?1049l",
            b"\x1b[?1049h",
            b"\x1b8",
            b"X",
        ];
        assert_eq!(at_every_boundary(&parts, tail), [], "{case}");
    }
}

#[test]
fn a_pending_wrap_on_either_side_of_the_hand_over_lands_where_the_terminal_puts_it() {
    let parts: [&[u8]; 7] = [b"\x1b[80G", b"a", b"\x1b[?1049h", b"\x1b[80G", b"b", b"\x1b[?1049l", b"c"];
    let tail = [&b"\n".repeat(30)[..], b"d\x1b[?1049he"].concat();
    assert_eq!(at_every_boundary(&parts, &tail), []);
}

fn resize(terminal: &Terminal, replies: &OutboundRx, (cols, rows): (u16, u16)) {
    terminal.resize(TermSize { cols, rows, ..terminal.size() });
    while let TryRecv::Msg(_) = replies.try_recv() {}
}

#[test]
fn a_region_restored_after_a_resize_on_the_alternate_screen_reaches_the_main_screen() {
    let lines = b"\x1b[2J\x1b[H\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\n\nZ";
    let first = (90, 30);
    for (before, after) in [
        (&b"main\r\n\x1b[?1049h"[..], &b"\x1b[3;12r\x1b[r\x1b[?1049lab\r\n"[..]),
        (b"main\r\n\x1b[5;20r\x1b[?1049h", b"\x1b[3;12r\x1b[r\x1b[?1049lab\r\n"),
        (b"main\r\n\x1b[5;20r\x1b[?1049h", b"\x1b[3;12r\x1b[5;20r\x1b[?1049lab\r\n"),
    ] {
        let mut screen = Screen::new(1);
        screen.resize(first.0, first.1);
        let mut history = Vec::new();
        screen.feed(before, &mut |main| history.extend_from_slice(main));
        let resized = history.len();
        screen.resize(COLS, ROWS);
        screen.feed(after, &mut |main| history.extend_from_slice(main));
        assert!(screen.entry().is_none());
        let (whole, replies) = terminal();
        resize(&whole, &replies, first);
        whole.feed(before);
        resize(&whole, &replies, (COLS, ROWS));
        whole.feed(after);
        whole.feed(lines);
        let expected = seen(&whole, &replies, false);
        let mut different = Vec::new();
        for (offset, modes) in screen.tracker().checkpoints() {
            let (replayed, replies) = terminal();
            resize(&replayed, &replies, modes.size());
            replayed.feed(b"\x1bc");
            replayed.feed(&modes.preamble());
            let offset = offset as usize;
            if offset <= resized && modes.size() != (COLS, ROWS) {
                replayed.feed(&history[offset..resized]);
                resize(&replayed, &replies, (COLS, ROWS));
                replayed.feed(&history[resized..]);
            } else {
                replayed.feed(&history[offset..]);
            }
            replayed.feed(lines);
            if seen(&replayed, &replies, false) != expected {
                different.push(offset);
            }
        }
        assert_eq!(different, [0usize; 0], "{after:?}");
    }
}
