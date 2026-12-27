//! Colours of a document, for both interfaces.
//!
//! `Document::syntax` answers at once and may be called on the UI thread. `start` and `edited` are
//! quick, `spans` parses and belongs on a background thread. A view asks `start` with the first line
//! it shows, passes the text from the line it gets to the last one it shows, and that first line as
//! `first`. It calls `edited` with the first line an edit touched, before it asks again. The
//! generation in a start tells a run that was overtaken by an edit, which must not leave its states.
//! After a new revision of the document, or a new part of a large one, take a new `Syntax`.
//! Lines count from 0. Columns count bytes, or UTF-16 units if asked for, from the start of a line.
//!
//! The grammars are loaded once, while the first file is read. Their expressions are compiled when
//! first needed and shared by all. The parser state is kept every `EVERY` lines, so that an edit
//! costs only what follows it.
//! shortcut: a file over `EXACT` is coloured from `ABOVE` lines further up, so a comment or string
//! longer than that is missed; keep states for it too if that is seen in practice.

use std::sync::{Mutex, OnceLock};

use syntect::parsing::{ParseState, Scope, ScopeStack, ScopeStackOp, SyntaxReference, SyntaxSet};

const EVERY: u32 = 32;
const EXACT: u64 = 1024 * 1024;
const ABOVE: u32 = 300;
const LINE: usize = 4096;

const COLORS: [(&str, Option<u8>); 15] = [
    ("comment", Some(8)),
    ("string", Some(2)),
    ("constant", Some(3)),
    ("support.constant", Some(3)),
    ("keyword.operator", None),
    ("keyword", Some(5)),
    ("storage", Some(5)),
    ("entity.other.attribute-name", Some(6)),
    ("entity", Some(4)),
    ("variable.function", Some(4)),
    ("variable", Some(6)),
    ("support.type.property-name", Some(6)),
    ("support", Some(4)),
    ("meta.annotation", Some(4)),
    ("invalid", Some(1)),
];

pub(super) type Grammar = &'static SyntaxReference;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SyntaxStart {
    pub line: u32,
    pub generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SyntaxSpan {
    pub line: u32,
    pub start: u32,
    pub end: u32,
    pub color: u8,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Syntax {
    grammar: Grammar,
    utf16: bool,
    exact: bool,
    kept: Mutex<Kept>,
}

// The state at the start of line `EVERY`, of line `2 * EVERY` and so on.
#[derive(Default)]
struct Kept {
    generation: u64,
    states: Vec<State>,
}

#[derive(Clone)]
struct State(ParseState, ScopeStack);

// SAFETY: only the regions of onig are not `Send`. Each owns its memory, and a clone copies it.
unsafe impl Send for State {}

pub(super) fn grammars() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

pub(super) fn recognize(path: &str, first_line: &str) -> Option<Grammar> {
    let set = grammars();
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = match name.rsplit_once('.') {
        Some((name, turn)) if turn.parse::<u32>().is_ok() => name,
        _ => name,
    };
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let by_name = set.find_syntax_by_extension(name);
    let by_ending = || set.find_syntax_by_extension(ending).filter(|_| ending != "conf");
    let by_folder = || {
        let folder = |names: &[&str]| !["/log/", "/logs/"].iter().any(|logs| path.contains(logs)) && names.iter().any(|name| path.contains(name));
        match () {
            () if folder(&["/nginx/"]) => set.find_syntax_by_extension("nginx.conf"),
            () if folder(&["/apache2/", "/httpd/"]) => set.find_syntax_by_extension("htaccess"),
            () if matches!(ending, "conf" | "service") => set.find_syntax_by_extension("ini"),
            () => None,
        }
    };
    let found = by_name.or_else(by_ending).or_else(by_folder);
    let found = found.or_else(|| set.find_syntax_by_first_line(first_line));
    found.filter(|grammar| grammar.name != set.find_syntax_plain_text().name)
}

fn color(stack: &ScopeStack) -> Option<u8> {
    static TABLE: OnceLock<Vec<(Scope, Option<u8>)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| COLORS.map(|(scope, color)| (Scope::new(scope).unwrap(), color)).into());
    let of = |scope: &Scope| table.iter().find(|(prefix, _)| prefix.is_prefix_of(*scope))?.1;
    stack.scopes.iter().rev().find_map(of)
}

impl Syntax {
    pub(super) fn new(grammar: Grammar, utf16: bool, size: u64) -> Syntax {
        Syntax {
            grammar,
            utf16,
            exact: size <= EXACT,
            kept: Mutex::default(),
        }
    }

    fn paint(&self, line: &str, number: u32, ops: &[(usize, ScopeStackOp)], stack: &mut ScopeStack, spans: &mut Vec<SyntaxSpan>) {
        let (mut at, mut column) = (0, 0);
        for (next, op) in ops.iter().map(|(next, op)| (*next, Some(op))).chain([(line.len(), None)]) {
            let next = next.min(line.len());
            if next > at {
                let piece = &line[at..next];
                let width = if self.utf16 { piece.encode_utf16().count() } else { piece.len() } as u32;
                let (start, end) = (column, column + width);
                if let Some(color) = color(stack) {
                    match spans.last_mut() {
                        Some(last) if (last.line, last.end, last.color) == (number, start, color) => last.end = end,
                        _ => spans.push(SyntaxSpan {
                            line: number,
                            start,
                            end,
                            color,
                        }),
                    }
                }
                (at, column) = (next, end);
            }
            if let Some(op) = op {
                let _ = stack.apply(op);
            }
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Syntax {
    pub fn start(&self, line: u32) -> SyntaxStart {
        let kept = self.kept.lock().unwrap();
        SyntaxStart {
            line: match self.exact {
                true => (line / EVERY).min(kept.states.len() as u32) * EVERY,
                false => line.saturating_sub(ABOVE),
            },
            generation: kept.generation,
        }
    }

    pub fn spans(&self, start: SyntaxStart, text: String, first: u32) -> Vec<SyntaxSpan> {
        let known = match (start.line / EVERY).checked_sub(1) {
            Some(index) if self.exact => self.kept.lock().unwrap().states.get(index as usize).cloned(),
            _ => None,
        };
        let keeps = self.exact && (known.is_some() || start.line == 0);
        let State(mut parser, mut stack) = known.unwrap_or_else(|| State(ParseState::new(self.grammar), ScopeStack::new()));
        let (mut spans, mut buffer) = (Vec::new(), String::new());
        for (number, line) in (start.line..).zip(text.split_inclusive('\n')) {
            if keeps && number > start.line && number % EVERY == 0 {
                let mut kept = self.kept.lock().unwrap();
                if kept.generation == start.generation && kept.states.len() as u32 + 1 == number / EVERY {
                    kept.states.push(State(parser.clone(), stack.clone()));
                }
            }
            let line = line.strip_suffix('\n').unwrap_or(line);
            let line = &line[..line.floor_char_boundary(LINE)];
            buffer.clear();
            buffer.extend([line, "\n"]);
            let Ok(ops) = parser.parse_line(&buffer, grammars()) else { continue };
            if number >= first {
                self.paint(line, number, &ops, &mut stack, &mut spans);
            } else {
                ops.iter().for_each(|(_, op)| drop(stack.apply(op)));
            }
        }
        spans
    }

    pub fn edited(&self, line: u32) {
        let mut kept = self.kept.lock().unwrap();
        kept.generation += 1;
        kept.states.truncate((line / EVERY) as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syntax(path: &str, utf16: bool) -> Syntax {
        Syntax::new(recognize(path, "").unwrap(), utf16, 0)
    }

    fn painted(syntax: &Syntax, text: &str) -> Vec<(String, u8)> {
        let lines: Vec<_> = text.lines().collect();
        let spans = syntax.spans(syntax.start(0), text.into(), 0);
        let cut = |span: &SyntaxSpan| lines[span.line as usize][span.start as usize..span.end as usize].to_owned();
        spans.iter().map(|span| (cut(span), span.color)).collect()
    }

    #[test]
    fn the_colors_follow_the_language() {
        for (path, text, expected) in [
            (
                "/etc/nginx/conf.d/a.conf",
                "# note\nserver {\n    listen 80;\n    return 404 \"gone\";\n}\n",
                [("# note", 8), ("server", 5), ("listen", 5), ("80", 2), ("\"gone\"", 2)].as_slice(),
            ),
            (
                "/srv/compose.yml",
                "# note\nname: \"web\"\nports: 80\nup: true\n",
                &[("# note", 8), ("name", 4), ("\"web\"", 2), ("80", 3), ("true", 3)],
            ),
            (
                "/root/run.sh",
                "# note\nfor f in a; do\n  echo \"size $f\"\ndone\nx=1\n",
                &[("# note", 8), ("for", 5), ("echo", 4), ("\"size $", 2), ("f", 6), ("x", 6)],
            ),
            (
                "/srv/Dockerfile",
                "# note\nFROM debian\nCMD \"sh\"\n",
                &[("# note", 8), ("FROM", 5), ("\"sh\"", 2)],
            ),
        ] {
            let found = painted(&syntax(path, false), text);
            for (piece, color) in expected {
                assert!(
                    found.iter().any(|(text, paint)| (text.trim(), paint) == (*piece, color)),
                    "{path} {piece} {found:?}"
                );
            }
        }
    }

    #[test]
    fn a_language_is_known_by_name_ending_folder_or_first_line() {
        for (path, first, name) in [
            ("/etc/nginx/nginx.conf", "", Some("nginx")),
            ("/etc/nginx/sites-available/default", "", Some("nginx")),
            ("/etc/apache2/sites-available/000-default.conf", "", Some("Apache Conf")),
            ("/etc/httpd/conf/httpd.conf", "", Some("Apache Conf")),
            ("/etc/nginx/conf.d/login.conf", "", Some("nginx")),
            ("/etc/nginx/renew.sh", "", Some("Bourne Again Shell (bash)")),
            ("/var/log/nginx/access.log.1", "", Some("log")),
            ("/var/log/nginx/access", "", None),
            ("/srv/logs/nginx/access", "", None),
            ("/etc/redis/redis.conf", "", Some("INI")),
            ("/etc/systemd/system/app.service", "", Some("INI")),
            ("/etc/resolv.conf", "", Some("resolv")),
            ("/etc/ssh/sshd_config", "", Some("SSHD Config")),
            ("/etc/fstab", "", Some("fstab")),
            ("/srv/.env", "", Some("DotENV")),
            ("/usr/local/bin/backup", "#!/bin/bash", Some("Bourne Again Shell (bash)")),
            ("/usr/local/bin/report", "#!/usr/bin/env python3", Some("Python")),
            ("/srv/notes.txt", "", None),
            ("/srv/notes", "just words", None),
        ] {
            assert_eq!(recognize(path, first).map(|grammar| grammar.name.as_str()), name, "{path}");
        }
    }

    fn text() -> String {
        (0..200).map(|n| format!("x{n}=\"a\" # {n}\n")).collect()
    }

    #[test]
    fn an_edit_costs_only_what_follows_it() {
        for (edited, line) in [("x100=\"open\n", 100), ("x40=1\n", 40), ("cat <<EOF\n", 64)] {
            let syntax = syntax("a.sh", false);
            syntax.spans(syntax.start(0), text(), 0);
            assert_eq!(syntax.start(199), SyntaxStart { line: 192, generation: 0 });

            let text = text().replace(&format!("x{line}=\"a\" # {line}\n"), edited);
            syntax.edited(line);
            let start = syntax.start(150);
            assert_eq!(start.line, line / EVERY * EVERY);
            let below = text.split_inclusive('\n').skip(start.line as usize).collect();
            let anew = self::syntax("a.sh", false);
            assert_eq!(syntax.spans(start, below, 150), anew.spans(anew.start(0), text, 150), "{edited}");
            assert_eq!(syntax.start(199).line, 192);
        }
    }

    #[test]
    fn a_run_overtaken_by_an_edit_leaves_no_state() {
        let syntax = syntax("a.sh", false);
        let start = syntax.start(100);
        syntax.edited(0);
        assert!(!syntax.spans(start, text(), 0).is_empty());
        assert_eq!(syntax.start(100), SyntaxStart { line: 0, generation: 1 });
        syntax.spans(syntax.start(100), text(), 0);
        assert_eq!(syntax.start(100).line, 96);
    }

    #[test]
    fn a_large_file_starts_a_little_above() {
        let syntax = Syntax::new(recognize("a.sh", "").unwrap(), false, EXACT + 1);
        assert_eq!((syntax.start(1000).line, syntax.start(100).line), (700, 0));
        assert!(!syntax.spans(syntax.start(1000), text(), 750).is_empty());
        assert_eq!(syntax.start(1000).line, 700);
    }

    #[test]
    fn only_the_start_of_a_long_line_is_colored() {
        let syntax = syntax("a.js", false);
        let line = "f(\"é\", 1);".repeat(100_000);
        let start = std::time::Instant::now();
        let spans = syntax.spans(syntax.start(0), format!("{line}\nlet x = 1;\n"), 0);
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
        assert!(spans.iter().filter(|span| span.line == 0).all(|span| span.end as usize <= LINE));
        assert!(spans.iter().any(|span| span.line == 1 && span.color == 5));
    }

    #[test]
    fn columns_count_bytes_or_utf16_units() {
        let text = "echo \"中文\" \"😀\" # 注释\n";
        let columns = |utf16| {
            let syntax = syntax("a.sh", utf16);
            let spans = syntax.spans(syntax.start(0), text.into(), 0);
            spans.iter().map(|span| (span.start, span.end)).collect::<Vec<_>>()
        };
        assert_eq!(columns(false), [(0, 4), (5, 13), (14, 20), (21, 29)]);
        assert_eq!(columns(true), [(0, 4), (5, 9), (10, 14), (15, 19)]);
    }
}
