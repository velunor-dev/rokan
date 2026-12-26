//! Count Unicode characters when aligning columns. Escape control characters in
//! table cells. Command output retains its original line endings. File contents are already written.
//! The service refuses the desktop tools, so none of their results gets here.

use std::io::{self, Write};

use rokan_tools_proto::ToolName::{self, *};
use serde_json::Value;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid tool result from Rokan.")
}

pub fn print(tool: ToolName, value: &Value, json: bool) -> io::Result<u8> {
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    let text = |name: &str| value[name].as_str().ok_or_else(invalid);
    if json {
        writeln!(out, "{value}")?;
    } else {
        match tool {
            SecretEnv | Cat | Put => return Err(invalid()),
            Download => {}
            Secrets => table(&mut out, value.as_array().ok_or_else(invalid)?, &["name", "platform", "vars"])?,
            Hosts => table(
                &mut out,
                value.as_array().ok_or_else(invalid)?,
                &["name", "host", "user", "group", "system", "id"],
            )?,
            Ls => table(&mut out, value.as_array().ok_or_else(invalid)?, &["kind", "size", "mtime", "mode", "name"])?,
            Services => table(
                &mut out,
                value.as_array().ok_or_else(invalid)?,
                &["unit", "load", "active", "sub", "description"],
            )?,
            Containers => table(
                &mut out,
                value.as_array().ok_or_else(invalid)?,
                &["id", "name", "image", "state", "status", "project"],
            )?,
            Stats => {
                table(&mut out, std::slice::from_ref(value), &["cpu", "load", "uptime"])?;
                if value["memory"].is_object() {
                    writeln!(out, "\nMEMORY")?;
                    table(
                        &mut out,
                        std::slice::from_ref(&value["memory"]),
                        &["total", "available", "swap_total", "swap_free"],
                    )?;
                }
                for (key, columns) in [
                    ("disks", &["path", "total", "used", "available"][..]),
                    ("network", &["name", "received", "sent"]),
                    ("io", &["name", "read", "written"]),
                ] {
                    if let Some(rows) = value[key].as_array().filter(|rows| !rows.is_empty()) {
                        writeln!(out, "\n{}", key.to_uppercase())?;
                        table(&mut out, rows, columns)?;
                    }
                }
            }
            ServiceLogs | ContainerLogs => out.write_all(text("text")?.as_bytes())?,
            Upload => writeln!(out, "Uploaded {} bytes.", value["bytes"].as_u64().ok_or_else(invalid)?)?,
            Exec if value["job"].is_string() => writeln!(out, "{}", text("job")?)?,
            Exec => {
                out.write_all(text("stdout")?.as_bytes())?;
                let stderr = text("stderr")?;
                err.write_all(stderr.as_bytes())?;
                let mut needs_break = !stderr.is_empty() && !stderr.ends_with('\n');
                for (field, stream) in [("stdout_truncated", "stdout"), ("stderr_truncated", "stderr")] {
                    if value[field] == true {
                        if needs_break {
                            writeln!(err)?;
                            needs_break = false;
                        }
                        writeln!(err, "rokan: {stream} truncated.")?;
                    }
                }
            }
            Job if value.is_array() => table(&mut out, value.as_array().ok_or_else(invalid)?, &["job", "state", "exit_code", "connection"])?,
            Job => {
                out.write_all(text("output")?.as_bytes())?;
                out.flush()?;
                if let Some(missed) = value["missed"].as_u64().filter(|missed| *missed > 0) {
                    writeln!(err, "rokan: {missed} bytes before this were dropped.")?;
                }
                let more = if value["more"] == true { ", more to read" } else { "" };
                writeln!(err, "rokan: {}, next {}{more}.", text("state")?, value["next"].as_u64().ok_or_else(invalid)?)?;
                if let Some(note) = value["note"].as_str() {
                    writeln!(err, "rokan: {note}.")?;
                }
            }
            Windows | Screenshot | Elements | Wait | Click | Type | Key | Scroll | Drag | Hover | Window | Clipboard | Notify | Desktop => {
                return Err(invalid());
            }
        }
        if value["truncated"] == true {
            writeln!(err, "rokan: Output truncated.")?;
        }
    }
    if value["state"] == "running" && tool == Job {
        return Ok(75);
    }
    if tool == Exec && value["job"].is_null() || tool == Job && value.is_object() {
        return Ok(value["exit_code"].as_u64().and_then(|n| n.try_into().ok()).unwrap_or(71));
    }
    Ok(0)
}

fn cell(value: &Value) -> String {
    match value {
        Value::Null => "-".into(),
        Value::String(text) => text.replace(char::is_control, " "),
        _ => value.to_string(),
    }
}

fn table(out: &mut impl Write, data: &[Value], columns: &[&str]) -> io::Result<()> {
    let mut rows = Vec::with_capacity(data.len() + 1);
    rows.push(columns.iter().map(|s| s.to_uppercase()).collect::<Vec<_>>());
    for row in data {
        rows.push(
            columns
                .iter()
                .map(|&key| {
                    let mut text = match (key, &row[key]) {
                        ("vars", Value::Array(names)) => names.iter().map(cell).collect::<Vec<_>>().join(", "),
                        (_, value) => cell(value),
                    };
                    if key == "name" && row["addressable"] == false {
                        text.push_str(" [not addressable]");
                    }
                    text
                })
                .collect(),
        );
    }
    let mut widths = vec![0; columns.len()];
    for row in &rows {
        for (width, item) in widths.iter_mut().zip(row) {
            *width = (*width).max(item.chars().count());
        }
    }
    for row in rows {
        for (i, item) in row.iter().enumerate() {
            if i + 1 == columns.len() {
                writeln!(out, "{item}")?;
            } else {
                write!(out, "{item:<width$}  ", width = widths[i])?;
            }
        }
    }
    Ok(())
}
