//! Send only the key and explicit tool arguments in one bounded JSON line. The server owns
//! command deadlines, so the write timeout must not limit reads. Files follow in chunks (see
//! rokan_tools_proto) without a deadline. When the server stops taking an upload, its reply says why.
//! An upload that ends before the length its file had when opened disconnects instead of finishing,
//! so the remote file stays. One that grew is sent as it is, as scp does.
//! Only the audit request joins local arguments. Pass the original argv to the child
//! and release the environment values immediately after spawning it.
//!
//! shortcut: buffering and process launch can leave unwiped copies of injected values,
//! take control of both if residual process memory needs protection.
//! shortcut: on Windows, writing the request line relies on the server's 10 s read deadline, add a
//! client timeout if a stalled server must be tolerated.

mod output;

use std::collections::BTreeMap;
use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(unix)]
use std::path::PathBuf;
use std::process::{self, Command};
use std::time::Duration;

use rokan_tools_proto::{
    CHUNK, Reply, Request,
    ToolName::{self, *},
    cli_tools, exit_code,
};
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

const MAX_LINE: usize = 16 * 1024 * 1024;
type Failure = (u8, String);
#[cfg(unix)]
type Stream = UnixStream;
#[cfg(windows)]
type Stream = File;

fn main() {
    let code = match run() {
        Ok(status) => status,
        Err((status, message)) => {
            let _ = writeln!(io::stderr(), "rokan: {message}");
            i32::from(status)
        }
    };
    process::exit(code);
}

fn failure(message: impl ToString) -> Failure {
    (71, message.to_string())
}

fn usage() -> Failure {
    (64, "Invalid arguments. Run rokan --help for usage.".into())
}

fn run() -> Result<i32, Failure> {
    let args = env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| usage()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut words: Vec<_> = args.iter().map(String::as_str).collect();
    let json = words.iter().take_while(|&&word| word != "--").position(|&word| word == "--json");
    if let Some(index) = json {
        words.remove(index);
    }
    match words.as_slice() {
        ["--help"] => {
            let mut out = io::stdout().lock();
            writeln!(
                out,
                "Usage: rokan [--json] <command>\n       rokan --help | --version\n\n--json  Print the raw tool result as JSON.\n"
            )
            .map_err(failure)?;
            for (_, cli) in cli_tools() {
                writeln!(out, "  {}\n      {}", cli.usage, cli.description).map_err(failure)?;
            }
            writeln!(
                out,
                "  rokan run <name>[,<name>...] -- <command> [args...]\n      Run a local command with the selected secrets in its environment. Does not accept --json."
            )
            .map_err(failure)?;
            return Ok(0);
        }
        ["--version"] => {
            writeln!(io::stdout(), "rokan {}", option_env!("ROKAN_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))).map_err(failure)?;
            return Ok(0);
        }
        [] => return Err(usage()),
        _ => {}
    }
    let key = env::var("ROKAN_KEY")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (64, "Create a key on Rokan's AI page and set ROKAN_KEY in your environment.".into()))?;
    let mut local = None;
    let (tool, args) = match words.as_slice() {
        ["run", names, "--", argv @ ..] if json.is_none() && argv.first().is_some_and(|program| !program.is_empty()) => {
            local = Some(argv);
            (SecretEnv, json!({"names":secret_names(names)?,"command":argv.join(" ")}))
        }
        ["cat", ..] if json.is_some() => (Cat, parse(&words)?.1),
        _ => parse(&words)?,
    };
    let (source, least): (Box<dyn Read>, _) = match words.as_slice() {
        ["put", source, _] if *source != "-" => {
            let file = File::open(source).map_err(failure)?;
            let meta = file.metadata().map_err(failure)?;
            (Box::new(file), if meta.is_file() { meta.len() } else { 0 })
        }
        _ => (Box::new(io::stdin()), 0),
    };
    match exchange(Request { key, tool, args }, source, least)? {
        Reply::Ok(value) => match local {
            Some(argv) => run_local(argv, value),
            None => output::print(tool, &value, json.is_some()).map(i32::from).map_err(failure),
        },
        Reply::Error(err) if json.is_some() => {
            writeln!(io::stderr(), "{}", json!(err)).map_err(failure)?;
            Ok(i32::from(exit_code(&err.code)))
        }
        Reply::Error(err) => {
            let mut message = err.message;
            for candidate in err.candidates {
                message.push_str(&format!("\n  {}  {}", candidate.id, candidate.name));
            }
            Err((exit_code(&err.code), message))
        }
    }
}

fn run_local(argv: &[&str], mut reply: Value) -> Result<i32, Failure> {
    let invalid = || failure("Invalid environment from Rokan.");
    let vars = reply.get_mut("vars").and_then(Value::as_array_mut).ok_or_else(invalid)?;
    let mut values = Zeroizing::new(Vec::with_capacity(vars.len()));
    for var in vars.iter_mut() {
        if let Some(Value::String(value)) = var.get_mut("value") {
            values.push(std::mem::take(value));
        }
    }
    if values.len() != vars.len() {
        return Err(invalid());
    }
    let mut env = BTreeMap::new();
    for (var, value) in vars.iter().zip(values.iter()) {
        let name = var["name"].as_str().ok_or_else(invalid)?;
        if name.is_empty()
            || name.as_bytes()[0].is_ascii_digit()
            || !name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            || value.contains('\0')
        {
            return Err(invalid());
        }
        if env.insert(name, value).is_some() {
            return Err((64, "Selected secrets contain duplicate variable names.".into()));
        }
    }
    let mut child = Command::new(argv[0])
        .args(&argv[1..])
        .envs(env)
        .env_remove("ROKAN_KEY")
        .spawn()
        .map_err(|err| (127, format!("Could not start command: {err}")))?;
    drop(values);
    let status = child.wait().map_err(failure)?;
    #[cfg(unix)]
    let signal = status.signal();
    #[cfg(windows)]
    let signal = None;
    Ok(child_code(status.code(), signal))
}

fn child_code(code: Option<i32>, signal: Option<i32>) -> i32 {
    code.or_else(|| signal.map(|s| 128 + s)).unwrap_or(71)
}

#[test]
fn child_exit_codes() {
    for code in [0, 1, 256, 3010] {
        assert_eq!(child_code(Some(code), None), code);
    }
    assert_eq!(child_code(None, Some(15)), 143);
}

fn remote(target: &str) -> Result<(&str, &str), Failure> {
    target
        .split_once(':')
        .filter(|(host, path)| !host.is_empty() && !path.is_empty())
        .ok_or_else(usage)
}

fn number(value: &str, range: std::ops::RangeInclusive<u32>) -> Result<u32, Failure> {
    value.parse().ok().filter(|n| range.contains(n)).ok_or_else(usage)
}

fn secret_names(value: &str) -> Result<Value, Failure> {
    let names: Vec<_> = value.split(',').collect();
    if names.iter().any(|name| name.is_empty()) {
        return Err(usage());
    }
    Ok(json!(names))
}

fn parse(words: &[&str]) -> Result<(ToolName, Value), Failure> {
    if words.iter().take_while(|&&word| word != "--").any(|word| word.is_empty()) {
        return Err(usage());
    }
    let request = match words {
        ["hosts"] => (Hosts, json!({})),
        ["secrets"] => (Secrets, json!({})),
        ["stats", host] => (Stats, json!({"connection":host})),
        ["services", host] => (Services, json!({"connection":host})),
        ["docker", "ps", host] => (Containers, json!({"connection":host})),
        [cmd @ ("ls" | "cat"), target] => {
            let (host, path) = remote(target)?;
            (if *cmd == "ls" { Ls } else { Download }, json!({"connection":host,"path":path}))
        }
        ["logs", host, name, tail @ ..] | ["docker", "logs", host, name, tail @ ..] => {
            let (tool, field) = if words[0] == "logs" {
                (ServiceLogs, "unit")
            } else {
                (ContainerLogs, "container")
            };
            let mut args = json!({"connection":host,(field):name});
            match tail {
                [] => {}
                ["-n", n] => args["lines"] = json!(number(n, 1..=5000)?),
                _ => return Err(usage()),
            }
            (tool, args)
        }
        ["exec", host, tail @ ..] => {
            let mut args = json!({"connection":host});
            let mut tail = tail;
            let command = loop {
                match tail {
                    ["--", command @ ..] => break command.join(" "),
                    ["--timeout", seconds, rest @ ..] if args.get("timeout_secs").is_none() => {
                        args["timeout_secs"] = json!(number(seconds, 1..=600)?);
                        tail = rest;
                    }
                    ["--secrets", names, rest @ ..] if args.get("secrets").is_none() => {
                        args["secrets"] = secret_names(names)?;
                        tail = rest;
                    }
                    ["--background", rest @ ..] if args.get("background").is_none() => {
                        args["background"] = json!(true);
                        tail = rest;
                    }
                    _ => return Err(usage()),
                }
            };
            if command.is_empty() {
                return Err(usage());
            }
            args["command"] = Value::String(command);
            (Exec, args)
        }
        ["job", tail @ ..] => {
            let mut args = json!({});
            let mut tail = tail;
            if let [id, rest @ ..] = tail
                && !id.starts_with("--")
            {
                args["job"] = json!(id);
                tail = rest;
            }
            loop {
                tail = match tail {
                    [] => break,
                    _ if args.get("job").is_none() => return Err(usage()),
                    ["--after", offset, rest @ ..] if args.get("after").is_none() => {
                        args["after"] = json!(offset.parse::<u64>().map_err(|_| usage())?);
                        rest
                    }
                    ["--wait", seconds, rest @ ..] if args.get("wait_secs").is_none() => {
                        args["wait_secs"] = json!(number(seconds, 0..=45)?);
                        rest
                    }
                    ["--stop", rest @ ..] if args.get("stop").is_none() => {
                        args["stop"] = json!(true);
                        rest
                    }
                    _ => return Err(usage()),
                }
            }
            (Job, args)
        }
        ["put", _, target] => {
            let (host, path) = remote(target)?;
            (Upload, json!({"connection":host,"path":path}))
        }
        _ => return Err(usage()),
    };
    Ok(request)
}

#[cfg(unix)]
fn connect() -> Result<Stream, Failure> {
    let directory = if cfg!(debug_assertions) { "Rokan Dev" } else { "Rokan" };
    let path = env::var_os("ROKAN_SOCKET")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support").join(directory).join("tools.sock")))
        .ok_or_else(|| (65, "Set HOME or ROKAN_SOCKET to locate Rokan.".into()))?;
    let stream = UnixStream::connect(path).map_err(unavailable)?;
    stream.set_write_timeout(Some(Duration::from_secs(10))).map_err(failure)?;
    Ok(stream)
}

fn unavailable(_: io::Error) -> Failure {
    (65, "Make sure Rokan is running and its command-line service is enabled.".into())
}

#[cfg(windows)]
fn connect() -> Result<Stream, Failure> {
    use std::fs::OpenOptions;
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use std::time::Instant;
    use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;
    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use windows_sys::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};

    let path = rokan_tools_proto::endpoint::pipe_path(cfg!(debug_assertions)).map_err(unavailable)?;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let deadline = Instant::now() + Duration::from_secs(10);
    let pipe = loop {
        match OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(&path)
        {
            Ok(pipe) => break pipe,
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && Instant::now() < deadline => {
                let wait = deadline.saturating_duration_since(Instant::now()).as_millis().clamp(1, 1000);
                unsafe { WaitNamedPipeW(wide.as_ptr(), wait as u32) };
            }
            Err(e) => return Err(unavailable(e)),
        }
    };
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0
        || rokan_winsec::process_user(pid).map_err(unavailable)? != rokan_winsec::current_user().map_err(unavailable)?
    {
        return Err(unavailable(io::ErrorKind::PermissionDenied.into()));
    }
    Ok(pipe)
}

fn exchange(mut request: Request, source: Box<dyn Read>, least: u64) -> Result<Reply, Failure> {
    let tool = request.tool;
    let mut line = Zeroizing::new(serde_json::to_vec(&request).map_err(failure)?);
    request.key.zeroize();
    drop(request);
    if line.len() > MAX_LINE {
        return Err(failure("Request exceeds 16 MiB."));
    }
    line.push(b'\n');
    let stream = connect()?;
    (&stream).write_all(&line).map_err(failure)?;
    line.zeroize();
    let mut reader = BufReader::new(&stream);
    let reply = read_reply(&mut reader)?;
    match (&reply, tool) {
        (Reply::Ok(_), Upload) => {
            #[cfg(unix)]
            stream.set_write_timeout(None).map_err(failure)?;
            send(source, least, &stream)?;
        }
        (Reply::Ok(_), Download) => receive(&mut reader)?,
        _ => return Ok(reply),
    }
    read_reply(&mut reader)
}

fn read_reply(reader: &mut impl BufRead) -> Result<Reply, Failure> {
    let mut line = Zeroizing::new(Vec::new());
    reader.take((MAX_LINE + 1) as u64).read_until(b'\n', &mut line).map_err(failure)?;
    if line.pop() != Some(b'\n') {
        return Err(failure("Incomplete or oversized reply from Rokan."));
    }
    serde_json::from_slice(&line).map_err(|_| failure("Invalid reply from Rokan."))
}

fn send(mut source: impl Read, least: u64, mut stream: impl Write) -> Result<(), Failure> {
    let mut sent = 0;
    let mut chunk = vec![0; 4 + CHUNK];
    loop {
        let size = match source.read(&mut chunk[4..]) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            read => read.map_err(failure)?,
        };
        if size == 0 && sent < least {
            return Err(failure("The file became shorter while it was being sent."));
        }
        sent += size as u64;
        chunk[..4].copy_from_slice(&(size as u32).to_be_bytes());
        if stream.write_all(&chunk[..4 + size]).is_err() || size == 0 {
            return Ok(());
        }
    }
}

fn receive(reader: &mut impl Read) -> Result<(), Failure> {
    let mut out = io::stdout().lock();
    let mut chunk = vec![0; CHUNK];
    loop {
        let mut size = [0; 4];
        reader.read_exact(&mut size).map_err(failure)?;
        let size = u32::from_be_bytes(size) as usize;
        if size == 0 {
            return out.flush().map_err(failure);
        }
        let content = chunk.get_mut(..size).ok_or_else(|| failure("Invalid reply from Rokan."))?;
        reader.read_exact(content).map_err(failure)?;
        out.write_all(content).map_err(failure)?;
    }
}
