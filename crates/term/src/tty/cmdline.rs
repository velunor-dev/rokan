// Modified by the Rokan project; see UPSTREAM.md.
// Modified per stdlib implementation.
// https://github.com/rust-lang/rust/blob/6707bf0f59485cf054ac1095725df43220e4be20/library/std/src/sys/args/windows.rs#L174

pub(super) fn command_line(program: &str, args: &[String]) -> String {
    let mut cmd = String::new();
    if program.contains([' ', '\t']) {
        cmd.push('"');
        cmd.push_str(program);
        cmd.push('"');
    } else {
        cmd.push_str(program);
    }
    for arg in args {
        cmd.push(' ');
        push_escaped_arg(&mut cmd, arg);
    }
    cmd
}

fn push_escaped_arg(cmd: &mut String, arg: &str) {
    let arg_bytes = arg.as_bytes();
    let quote = arg_bytes.iter().any(|c| *c == b' ' || *c == b'\t') || arg_bytes.is_empty();
    if quote {
        cmd.push('"');
    }

    let mut backslashes: usize = 0;
    for x in arg.chars() {
        if x == '\\' {
            backslashes += 1;
        } else {
            if x == '"' {
                // Add n+1 backslashes to total 2n+1 before internal '"'.
                cmd.extend((0..=backslashes).map(|_| '\\'));
            }
            backslashes = 0;
        }
        cmd.push(x);
    }

    if quote {
        // Add n backslashes to total 2n before ending '"'.
        cmd.extend((0..backslashes).map(|_| '\\'));
        cmd.push('"');
    }
}

#[cfg(test)]
mod tests {
    use super::command_line;

    #[test]
    fn command_line_quotes_program_and_args() {
        let test_set = vec![
            ("abc", "abc"),
            ("", "\"\""),
            (" ", "\" \""),
            ("ab c", "\"ab c\""),
            ("ab\tc", "\"ab\tc\""),
            ("ab\\c", "ab\\c"),
            ("ab\"c", "ab\\\"c"),
            ("\"", "\\\""),
            ("a\"b\"c", "a\\\"b\\\"c"),
            ("ab \"c", "\"ab \\\"c\""),
            ("a \"b\" c", "\"a \\\"b\\\" c\""),
            ("C:\\Program Files\\", "\"C:\\Program Files\\\\\""),
            ("C:\\Program Files\\a.txt", "\"C:\\Program Files\\a.txt\""),
            (
                r#"sh -c "cd /home/user; ARG='abc' \""'${SHELL:-sh}" -i -c '"'echo hello'""#,
                r#""sh -c \"cd /home/user; ARG='abc' \\\"\"'${SHELL:-sh}\" -i -c '\"'echo hello'\"""#,
            ),
        ];

        for (input, expected) in test_set {
            assert_eq!(command_line("cmd.exe", &[input.into()]), format!("cmd.exe {expected}"));
        }
        assert_eq!(
            command_line(r"C:\Program Files\PowerShell\7\pwsh.exe", &["-NoLogo".into()]),
            r#""C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo"#
        );
        for (program, expected) in [
            (r"C:\Users\张 三\x.exe", r#""C:\Users\张 三\x.exe""#),
            ("a\tb", "\"a\tb\""),
            ("cmd.exe", "cmd.exe"),
        ] {
            assert_eq!(command_line(program, &[]), expected);
        }
    }
}
