//! Shared tool definitions and single-message JSON protocol for the CLI and the local tool service.
//! A request contains a bearer key and potentially sensitive arguments, so it has no Debug output.
//! Byte limits apply to file contents after decoding, not to the character count in a JSON string.
//!
//! Upload and Download follow the request line with content in chunks: a 4-byte big-endian length
//! and at most CHUNK bytes. Length 0 ends the content, and only then does an upload replace a file.
//! Upload: the reply line {"ok":{"ready":true}}, chunks from the client, the result line.
//! Download: the reply line {"ok":{"size":n}}, chunks from the service, the result line, which can
//! still be an error. An error line in place of the first one ends the exchange.
//! They exist on the socket only: given a local path over MCP, Rokan would read files for an AI
//! that cannot read them itself.

mod desktop;
pub mod endpoint;
mod skill;

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use skill::skill_markdown;

pub const CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolName {
    Hosts,
    Stats,
    Ls,
    Cat,
    Services,
    ServiceLogs,
    Containers,
    ContainerLogs,
    Secrets,
    SecretEnv,
    Exec,
    Job,
    Put,
    Upload,
    Download,
    Windows,
    Screenshot,
    Elements,
    Wait,
    Click,
    Type,
    Key,
    Scroll,
    Drag,
    Hover,
    Window,
    Clipboard,
    Notify,
    Desktop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    ReadOnly,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Both,
    SocketOnly,
    McpOnly,
}

/// What the key must be allowed to do with the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesktopLevel {
    View,
    Control,
}

pub struct CliSyntax {
    pub usage: &'static str,
    pub description: &'static str,
    pub example: &'static str,
}

pub struct ToolInfo {
    pub name: ToolName,
    pub tier: Tier,
    pub entry: Entry,
    pub desktop: Option<DesktopLevel>,
    pub summary_en: &'static str,
    pub params_schema: Value,
    pub cli: Option<CliSyntax>,
}

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub key: String,
    pub tool: ToolName,
    pub args: Value,
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok(Value),
    Error(ToolError),
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ok(_) => f.write_str("Ok(..)"),
            Self::Error(error) => f.debug_tuple("Error").field(error).finish(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolError {
    pub code: ErrorCode,
    pub message: String,
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Locked,
    Unavailable,
    InvalidKey,
    Denied,
    UnknownConnection,
    AmbiguousConnection,
    NeedsInteractiveLogin,
    HostKeyUntrusted,
    Timeout,
    Cancelled,
    RemoteStateUnknown,
    TooLarge,
    InvalidArguments,
    Busy,
    RemoteError,
    Unsupported,
    NeedsAgent,
    Internal,
    DesktopDenied,
    DesktopOff,
    DesktopStopped,
    DesktopBusy,
    NoUser,
    OtherUser,
    ScreenLocked,
    AdminPrompt,
    DesktopUnreachable,
    AdminWindow,
    PersonActive,
    StaleElement,
    WindowGone,
    WindowMoved,
    WindowMinimized,
    NotInFront,
    InputIgnored,
    NotResponding,
    NotFound,
    ClipboardPrivate,
    HelperFailed,
}

pub fn exit_code(code: &ErrorCode) -> u8 {
    use ErrorCode::*;
    match code {
        InvalidArguments => 64,
        Locked => 66,
        InvalidKey => 67,
        Denied => 68,
        Timeout => 69,
        RemoteStateUnknown => 70,
        Unavailable
        | UnknownConnection
        | AmbiguousConnection
        | NeedsInteractiveLogin
        | HostKeyUntrusted
        | Cancelled
        | TooLarge
        | Busy
        | RemoteError
        | Unsupported
        | NeedsAgent
        | Internal
        | DesktopDenied
        | DesktopOff
        | DesktopStopped
        | DesktopBusy
        | NoUser
        | OtherUser
        | ScreenLocked
        | AdminPrompt
        | DesktopUnreachable
        | AdminWindow
        | PersonActive
        | StaleElement
        | WindowGone
        | WindowMoved
        | WindowMinimized
        | NotInFront
        | InputIgnored
        | NotResponding
        | NotFound
        | ClipboardPrivate
        | HelperFailed => 71,
    }
}

fn schema(required: &[&str], properties: Value) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

fn tool(name: ToolName, tier: Tier, summary_en: &'static str, params_schema: Value, usage: &'static str, example: &'static str) -> ToolInfo {
    ToolInfo {
        name,
        tier,
        entry: if name == ToolName::SecretEnv { Entry::SocketOnly } else { Entry::Both },
        desktop: None,
        summary_en,
        params_schema,
        cli: Some(CliSyntax {
            usage,
            description: summary_en,
            example,
        }),
    }
}

fn file_tool(name: ToolName, tier: Tier, summary_en: &'static str, params_schema: Value) -> ToolInfo {
    ToolInfo {
        name,
        tier,
        entry: Entry::SocketOnly,
        desktop: None,
        summary_en,
        params_schema,
        cli: None,
    }
}

pub fn cli_tools() -> impl Iterator<Item = (&'static ToolInfo, &'static CliSyntax)> {
    tools()
        .iter()
        .filter(|tool| tool.entry == Entry::Both)
        .filter_map(|tool| Some((tool, tool.cli.as_ref()?)))
}

pub fn tools() -> &'static [ToolInfo] {
    use Tier::{Full, ReadOnly};
    use ToolName::*;

    static TOOLS: LazyLock<Vec<ToolInfo>> = LazyLock::new(|| {
        let connection = json!({"type": "string", "description": "Connection ID or exact, case-sensitive connection name."});
        let text = json!({"type": "string"});
        let lines = json!({"type": "integer", "minimum": 1, "maximum": 5000, "default": 200});
        let names = json!({
            "type": "array",
            "items": {"type": "string", "pattern": "^[a-z0-9][a-z0-9-]{0,62}$"},
            "minItems": 1,
            "maxItems": 16
        });
        let host = || schema(&["connection"], json!({"connection": connection}));
        let path = || schema(&["connection", "path"], json!({"connection": connection, "path": text}));
        let mut tools = vec![
            tool(
                Hosts,
                ReadOnly,
                "List the connections available to this key, with the system each one ran when last seen.",
                schema(&[], json!({})),
                "rokan hosts",
                "rokan --json hosts",
            ),
            tool(
                Stats,
                ReadOnly,
                "Show current resource usage on a host.",
                host(),
                "rokan stats <host>",
                "rokan stats web",
            ),
            tool(
                Ls,
                ReadOnly,
                "List up to 5,000 entries in a remote directory. On Windows, C:\\dir\\file and C:/dir/file both work; ls / lists the drives.",
                path(),
                "rokan ls <host>:<path>",
                "rokan ls web:/var/log",
            ),
            ToolInfo {
                name: Cat,
                tier: ReadOnly,
                entry: Entry::Both,
                desktop: None,
                summary_en: "Read a remote file up to 8 MiB. On Windows, C:\\dir\\file and C:/dir/file both work; ls / lists the drives.",
                params_schema: path(),
                cli: Some(CliSyntax {
                    usage: "rokan cat <host>:<path>",
                    description: "Read a remote file of any size, or up to 8 MiB with --json. On Windows, C:\\dir\\file and C:/dir/file both work; ls / lists the drives.",
                    example: "rokan cat web:/etc/os-release",
                }),
            },
            tool(
                Services,
                ReadOnly,
                "List systemd services and their states.",
                host(),
                "rokan services <host>",
                "rokan services web",
            ),
            tool(
                ServiceLogs,
                ReadOnly,
                "Read recent journal entries for a systemd unit.",
                schema(&["connection", "unit"], json!({"connection": connection, "unit": text, "lines": lines})),
                "rokan logs <host> <unit> [-n N]",
                "rokan logs web nginx.service -n 50",
            ),
            tool(
                Containers,
                ReadOnly,
                "List Docker containers on a host.",
                host(),
                "rokan docker ps <host>",
                "rokan docker ps web",
            ),
            tool(
                ContainerLogs,
                ReadOnly,
                "Read recent log lines from a Docker container.",
                schema(
                    &["connection", "container"],
                    json!({"connection": connection, "container": text, "lines": lines}),
                ),
                "rokan docker logs <host> <container> [-n N]",
                "rokan docker logs web api -n 100",
            ),
            tool(
                Secrets,
                ReadOnly,
                "List available platform secrets and their variable names without showing values.",
                schema(&[], json!({})),
                "rokan secrets",
                "rokan --json secrets",
            ),
            tool(
                SecretEnv,
                ReadOnly,
                "Supply environment variables to rokan run over the local socket.",
                schema(&["names", "command"], json!({"names": names, "command": text})),
                "rokan run <name>[,<name>...] -- <command...>",
                "rokan run aws -- aws s3 ls",
            ),
            tool(
                Exec,
                Full,
                "Run a command as the connection's login user: /bin/sh, or Windows PowerShell 5.1 on Windows. Set background for anything that may outlast the timeout, such as a build: it returns a job id at once. Read it with job. timeout_secs does not apply to it.",
                schema(
                    &["connection", "command"],
                    json!({
                        "connection": connection,
                        "command": text,
                        "secrets": names,
                        "timeout_secs": {"type": "integer", "minimum": 1, "maximum": 600, "default": 45, "description": "It does not end the command, which may still be running afterwards. Check the host before running it again. Some clients give up on any call after 60 seconds. Use background for commands that take longer."},
                        "background": {"type": "boolean"}
                    }),
                ),
                "rokan exec <host> [--timeout S] [--secrets <name>[,<name>...]] [--background] -- <command...>",
                "rokan exec web --timeout 30 -- 'df -h /'",
            ),
            tool(
                Job,
                Full,
                "Read the output of a background job, wait for it to end, or stop it. Without job, list your jobs. Output and errors are in one stream; pass next as after to read only what is new. missed counts bytes that were dropped because more than 1 MiB was waiting. Finished jobs are kept for an hour, and only while Rokan runs.",
                schema(
                    &[],
                    json!({
                        "job": text,
                        "after": {"type": "integer", "minimum": 0, "default": 0, "description": "Offset returned as next by the last call."},
                        "wait_secs": {"type": "integer", "minimum": 0, "maximum": 45, "default": 0, "description": "Wait up to this long for the job to end."},
                        "stop": {"type": "boolean", "default": false}
                    }),
                ),
                "rokan job [<id>] [--after N] [--wait S] [--stop]",
                "rokan job k3f9a2 --wait 45",
            ),
            tool(
                Put,
                Full,
                "Upload a local file or standard input (-) to a remote path. On Windows, C:\\dir\\file and C:/dir/file both work; ls / lists the drives. Elsewhere a new file gets mode 0644 less the umask of the server; after uploading keys or other secrets, run chmod 600 on it.",
                schema(
                    &["connection", "path", "content", "encoding"],
                    json!({
                        "connection": connection,
                        "path": text,
                        "content": {"type": "string", "description": "Text or base64 data, up to 8 MiB after decoding."},
                        "encoding": {"type": "string", "enum": ["text", "base64"]}
                    }),
                ),
                "rokan put <local-file|-> <host>:<path>",
                "rokan put ./report.txt web:/tmp/report.txt",
            ),
            file_tool(Upload, Full, "Receive a file of any size from rokan put.", path()),
            file_tool(Download, ReadOnly, "Send a file of any size to rokan cat.", path()),
        ];
        tools.extend(desktop::tools(&connection));
        tools
    });
    &TOOLS
}
