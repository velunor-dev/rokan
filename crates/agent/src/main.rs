//! Agent commands default to the system layout. Session commands take the user's directory.
//! `__js` is the entry of the plugin script engine's child process, which the agent's script calls start. It is a
//! helper entry, not a protected one: any local user who can run the binary can invoke it, under their own identity.
//! `tunnel` is the process of the direct tunnel, which its own systemd unit runs without privileges (manage/tunnel.rs).
//! Exit 3 distinguishes an explicit status denial from a connection failure (1). Bad usage exits 2.

use std::process::ExitCode;

#[cfg(windows)]
fn main() -> ExitCode {
    rokan_agent::command()
}

#[cfg(unix)]
fn main() -> ExitCode {
    use std::ffi::OsString;
    use std::io::{self, Write};
    use std::path::Path;

    use rokan_agent::{Layout, session};

    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(|argument| argument.to_str().unwrap_or("")).collect();
    let path = |index: usize| Path::new(&arguments[index]);
    let layout = || arguments.get(1).map_or_else(Layout::system, |root| Layout { root: root.into() });
    let result = match words[..] {
        [rokan_plugin_core::call::ARG] => return rokan_plugin_core::child_main(),
        ["version"] => writeln!(io::stdout(), "{}", rokan_agent::VERSION),
        ["run"] | ["run", _] | ["run", _, _] => {
            let default = if cfg!(target_os = "linux") { "/proc" } else { "" };
            rokan_agent::run(&layout(), arguments.get(2).map_or(Path::new(default), Path::new))
        }
        ["connect"] | ["connect", _] => rokan_agent::connect(&layout()),
        ["status"] | ["status", _] => match rokan_agent::status(&layout()) {
            Ok(Some(body)) => io::stdout().write_all(&body),
            Ok(None) => return ExitCode::from(3),
            Err(error) => Err(error),
        },
        ["stop"] | ["stop", _] => rokan_agent::stop(&layout()),
        #[cfg(target_os = "linux")]
        ["tunnel", _] => {
            let runtime = std::env::var_os("RUNTIME_DIRECTORY").unwrap_or_else(|| arguments[1].clone());
            rokan_tunnel::run(path(1), &Path::new(&runtime).join("control.sock"))
        }
        ["session", "host", _, name] => session::host(path(2), name),
        ["session", "attach", _, name] => session::attach(path(2), name, false),
        ["session", "attach", _, name, "new"] => session::attach(path(2), name, true),
        ["session", "list", _] => session::list(path(2)),
        ["session", "end", _] => session::end(path(2), None),
        ["session", "end", _, name] => session::end(path(2), Some(name)),
        _ => {
            rokan_agent::log(format_args!(
                "usage: rokan-agent version | run [<root> [<proc>]] | connect [<root>] | status [<root>] | stop [<root>] | tunnel <directory> | session attach <directory> <name> [new] | session list <directory> | session end <directory> [<name>]"
            ));
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            rokan_agent::log(format_args!("rokan-agent: {error}"));
            ExitCode::FAILURE
        }
    }
}
