//! All default discovery runs under the temporary profile. The development pipe
//! is fixed even in a release smoke. Explicit --cli uses a debug build so that
//! its default endpoint is exercised without ROKAN_SOCKET.

use super::{App, Error, block_on};
use rokan_app::ai::{DesktopTier, Scope, Tier, UserPath, add_to_user_path, path_with, remove_from_user_path};
use rokan_app::ai::{
    Reply, Request, ToolName,
    endpoint::{pipe_name, pipe_path},
};
use rokan_app::backend::SourceKind;
use rokan_app::import::ImportTarget;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::Command;
use std::{env, fs, io};
use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;

const HOST: &str = "smoke-import";

pub(super) fn finalshell(app: &App, home: &Path) -> Result<String, Error> {
    let local = home.join("AppData/Local");
    if env::var_os("LOCALAPPDATA").as_deref() != Some(local.as_os_str()) {
        return Err("missing isolated LOCALAPPDATA".into());
    }
    let conn = local.join("finalshell/conn");
    fs::create_dir_all(&conn)?;
    let record = json!({"name": HOST, "host": "192.0.2.1", "port": 22, "user_name": "tester", "conection_type": 100, "parent_id": "root"});
    fs::write(conn.join("smoke_connect_config.json"), record.to_string())?;
    let import = app.import();
    block_on(import.begin())?;
    block_on(import.read(SourceKind::FinalShell, None))?;
    if !matches!(import.state().rows.as_slice(), [row] if row.name == HOST && row.host == "192.0.2.1") {
        return Err("unexpected FinalShell preview".into());
    }
    block_on(import.commit(ImportTarget::Keep, None))?;
    let hosts = app.hosts();
    block_on(hosts.reload())?;
    let page = hosts.group_hosts(None, 0, 2);
    match page.hosts.as_slice() {
        [host] if host.name == HOST => Ok(host.id.clone()),
        _ => Err("imported host missing".into()),
    }
}

fn open(name: &str) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(name)
}

fn pipe() -> Result<fs::File, Error> {
    let name = pipe_name(true, &rokan_winsec::current_user()?.to_string_sid()?);
    let file = open(&name)?;
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(file.as_raw_handle(), &mut pid) } == 0 || pid != std::process::id() {
        return Err("unexpected pipe server".into());
    }
    Ok(file)
}

pub(super) fn pipe_acl() -> Result<(), Error> {
    if !rokan_winsec::owner_only_pipe(&pipe()?)? {
        return Err("expected one allow ACE for the current user".into());
    }
    Ok(())
}

pub(super) fn other_pipe() -> Result<String, Error> {
    match open(&pipe_name(true, "S-1-5-21-0-0-0-1001")) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied) => Ok(format!("{:?}", e.kind())),
        Err(e) => Err(e.into()),
        Ok(_) => Err("foreign SID pipe reachable".into()),
    }
}

pub(super) fn cli(app: &App, host: String, explicit: Option<&Path>) -> Result<String, Error> {
    let ai = app.ai();
    block_on(ai.set_cli(true))?;
    if !ai.servers().socket_listening {
        return Err("CLI listener did not start".into());
    }
    let key = block_on(ai.create_key(
        "smoke".into(),
        Tier::ReadOnly,
        DesktopTier::None,
        Scope::Connections { ids: vec![host.clone()] },
        None,
        vec![],
    ))?;
    let sibling = env::current_exe()?.with_file_name("rokan.exe");
    let (mode, hosts) = if let Some(exe) = explicit.or_else(|| sibling.is_file().then_some(&sibling)) {
        let mut command = Command::new(exe);
        command.args(["hosts", "--json"]).env("ROKAN_KEY", key.secret).env_remove("ROKAN_SOCKET");
        if explicit.is_none() && !cfg!(debug_assertions) {
            command.env("ROKAN_SOCKET", pipe_path(true)?);
        }
        let output = command.output()?;
        if !output.status.success() {
            return Err(format!("CLI exited with {}", output.status).into());
        }
        ("binary", serde_json::from_slice::<Value>(&output.stdout)?)
    } else {
        let mut stream = pipe()?;
        serde_json::to_writer(
            &mut stream,
            &Request {
                key: key.secret,
                tool: ToolName::Hosts,
                args: json!({}),
            },
        )?;
        stream.write_all(b"\n")?;
        let mut line = Vec::new();
        BufReader::new(stream.take(65536)).read_until(b'\n', &mut line)?;
        let Reply::Ok(hosts) = serde_json::from_slice(&line)? else {
            return Err("hosts request rejected".into());
        };
        ("in-process", hosts)
    };
    block_on(ai.revoke_key(key.row.id))?;
    if !matches!(hosts.as_array().map(Vec::as_slice), Some([row]) if row["id"] == host && row["name"] == HOST) {
        return Err("CLI did not return the imported host".into());
    }
    Ok(mode.into())
}

pub(super) fn install(home: &Path) -> Result<(), Error> {
    let bin = home.join("bin");
    fs::create_dir(&bin)?;
    let dir = bin.to_str().ok_or("invalid bin path")?;
    let original = UserPath::read()?;
    let text = original.text()?;
    let expected = path_with(&text, dir).ok_or("temporary bin already on PATH")?;
    let result = (|| -> Result<(), Error> {
        for _ in 0..2 {
            add_to_user_path(&bin)?;
            if UserPath::read()?.text()? != expected {
                return Err("unexpected PATH after install".into());
            }
        }
        remove_from_user_path(&bin)?;
        if UserPath::read()?.text()? != text {
            return Err("unexpected PATH after uninstall".into());
        }
        Ok(())
    })();
    if UserPath::read().as_ref().ok() != Some(&original) {
        original.write()?;
    }
    if UserPath::read()? != original {
        return Err("PATH bytes or type not restored".into());
    }
    result
}

pub(super) fn trash(app: &App, home: &Path) -> Result<(), Error> {
    let path = home.join("smoke.env");
    fs::write(&path, "A=1\n")?;
    let ai = app.ai();
    let preview = block_on(ai.parse_env_file(path.display().to_string())).map_err(|e| format!("parse_env_file {e}"))?;
    let recycled = block_on(ai.trash_file(preview.source)).map_err(|e| {
        let present = match path.try_exists() {
            Ok(true) => "yes",
            Ok(false) => "no",
            Err(_) => "unknown",
        };
        format!("trash_file {e} original_present={present}")
    })?;
    if recycled.as_deref().map(Path::new) != Some(&path) || path.try_exists()? {
        return Err("imported file was not recycled".into());
    }
    Ok(())
}
