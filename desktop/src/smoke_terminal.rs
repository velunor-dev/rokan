//! A quoted marker in the echoed command is not output. The ping PID may span
//! multiple frames. Wait for the cursor to leave its row or for later text,
//! since a hidden cursor has no usable position and prompts can be empty.
//! PowerShell joins two literals so the command echo cannot contain the
//! 128-column result. At 80 columns the output occupies two adjacent rows.
//! Toolhelp reports the original parent PID even after its owner exits. A process
//! already listed under our recycled PID before opening a terminal cannot be its child.

use rokan_app::settings::LocalShell;
use rokan_term::frame::{Frame, LEADING_WIDE_SPACER, WIDE_SPACER};

pub(crate) fn screen(frame: &Frame, text: &mut String) {
    text.clear();
    for row in frame.cells().chunks(usize::from(frame.header().cols)) {
        for cell in row {
            if cell.flags & (WIDE_SPACER | LEADING_WIDE_SPACER) == 0 {
                text.push(char::from_u32(cell.ch).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
        }
        text.truncate(text.trim_end_matches(' ').len());
        text.push('\n');
    }
}

pub(crate) fn next_prompt(text: &str, previous: usize) -> Option<usize> {
    let text = text.trim_end();
    if !text.ends_with('>') {
        return None;
    }
    let row = text.lines().count();
    (row > previous).then_some(row)
}

pub(crate) fn at_location(text: &str, path: &str) -> bool {
    let mut tail = text.trim_end().bytes().rev().filter(|&b| b != b'\n');
    tail.next() == Some(b'>') && path.bytes().rev().all(|b| tail.next().is_some_and(|c| c.eq_ignore_ascii_case(&b)))
}

pub(crate) fn encoding(text: &str) -> String {
    let page = |prefix: &str| {
        text.lines()
            .find_map(|line| line.trim().strip_prefix(prefix))
            .and_then(|value| value.rsplit(|c: char| !c.is_ascii_digit()).find(|part| !part.is_empty()))
            .unwrap_or("unknown")
    };
    format!("[Console]::OutputEncoding.CodePage={} chcp={}", page("cp="), page("chcp="))
}

pub(crate) fn wrap_command(marker: &str) -> (String, String) {
    let half = marker.repeat(4);
    (format!("Write-Output ('{half}'+'{half}')"), half.repeat(2))
}

pub(crate) fn wrapped_output(text: &str, expected: &str, cols: usize) -> bool {
    let rows = text.lines();
    rows.clone()
        .zip(rows.skip(1))
        .any(|(first, second)| first.len() == cols && expected.strip_prefix(first) == Some(second))
}

pub(crate) fn output(text: &str, marker: &str, choice: LocalShell, cursor_row: usize) -> Option<Vec<u32>> {
    let mut lines = text.lines().map(str::trim).enumerate().filter(|(_, line)| !line.is_empty());
    lines.find(|(_, line)| *line == marker)?;
    if choice == LocalShell::Cmd {
        return Some(Vec::new());
    }
    let (_, shell) = lines.next()?;
    let (row, ping) = lines.next()?;
    if cursor_row <= row && lines.next().is_none() {
        return None;
    }
    Some(vec![shell.parse().ok()?, ping.parse().ok()?])
}

pub(crate) fn new_child(before: &[u32], after: &[u32]) -> Option<u32> {
    after.iter().copied().find(|pid| !before.contains(pid))
}

pub(crate) fn timeout(text: &str, seen: usize, generation: u64, bytes: u64) -> String {
    let mut lines: Vec<_> = text.lines().rev().map(str::trim).filter(|line| !line.is_empty()).take(12).collect();
    lines.reverse();
    format!(
        "terminal output timed out frames_seen={seen} generation={generation} fed_bytes={bytes} screen=[{}]",
        lines.join(" | ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_checks_only_children_created_by_the_probe() {
        for (before, after, expected) in [
            (&[3080][..], &[3080][..], None),
            (&[3080], &[3080, 5104], Some(5104)),
            (&[3080], &[], None),
            (&[], &[3080], Some(3080)),
        ] {
            assert_eq!(new_child(before, after), expected);
        }
    }

    #[test]
    fn wait_for_a_new_prompt_before_each_line() {
        for (text, previous, expected) in [
            ("  \n \n", 0, None),
            ("Windows PowerShell\nPS C:\\张 三>   \n   \n", 0, Some(2)),
            ("PS C:\\>  \n", 1, None),
            ("PS C:\\> cd \\\n", 1, None),
            ("PS C:\\> cd \\\nPS C:\\> \n", 1, Some(2)),
            ("C:\\> \n", 0, Some(1)),
        ] {
            assert_eq!(next_prompt(text, previous), expected, "{text:?}");
        }
    }

    #[test]
    fn wrap_waits_for_the_ascii_location() {
        for (text, expected) in [
            ("PS C:\\张 三> ", false),
            ("PS C:\\> Set-Location -LiteralPath $env:ROKAN_SMOKE_ASCII\nPS C:\\> ", false),
            ("PS C:\\Temp\\rokan-abcd> \n", true),
            ("PS C:\\TEMP\\rokan-\nabcd> \n", true),
        ] {
            assert_eq!(at_location(text, r"C:\Temp\rokan-abcd"), expected, "{text:?}");
        }
    }

    #[test]
    fn encoding_reports_the_child_values_without_parsing_command_echoes() {
        for (text, expected) in [
            (
                "PS> 'cp='+[Console]::OutputEncoding.CodePage\ncp=936\nchcp=活动代码页: 936\n",
                "[Console]::OutputEncoding.CodePage=936 chcp=936",
            ),
            ("cp=65001\nchcp=Active code page: 437\n", "[Console]::OutputEncoding.CodePage=65001 chcp=437"),
            ("PS> 'chcp='+(chcp)\n", "[Console]::OutputEncoding.CodePage=unknown chcp=unknown"),
        ] {
            assert_eq!(encoding(text), expected);
        }
    }

    #[test]
    fn only_complete_output_counts() {
        use LocalShell::{Auto, Cmd};
        for (choice, text, cursor, expected) in [
            (Auto, "PS> \"abc\"; $PID; ...\n123\n456\nPS>", 3, None),
            (Auto, "PS> \"abc\"; $PID; ...\n abc \n123\n45", 3, None),
            (Auto, "PS> \"abc\"; $PID; ...\n abc \n123\n456\n   ", 4, Some(vec![123, 456])),
            (Auto, " abc \n123\n456\nPS>", 0, Some(vec![123, 456])),
            (Auto, "abc\n  \n123\n\n456\nPS>", 5, Some(vec![123, 456])),
            (Cmd, "C:\\>echo abc\n", 1, None),
            (Cmd, "C:\\>echo abc\n abc \n", 2, Some(vec![])),
        ] {
            assert_eq!(output(text, "abc", choice, cursor), expected, "{text:?}");
        }
    }

    #[test]
    fn timeout_keeps_the_last_twelve_nonempty_rows_in_order() {
        let text = "old\n 1 \r\n  \n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n 张 三 \n\n";
        assert_eq!(
            timeout(text, 3, 9, 123),
            "terminal output timed out frames_seen=3 generation=9 fed_bytes=123 screen=[1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 张 三]"
        );
    }
}
