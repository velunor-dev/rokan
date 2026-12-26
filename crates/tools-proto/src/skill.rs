use std::fmt::Write;

use crate::{ErrorCode, Tier, ToolName, cli_tools, exit_code};

pub fn skill_markdown(version: &str) -> String {
    let mut doc = format!(
        r#"---
name: rokan
description: Use the Rokan CLI to manage servers or run commands with platform secrets granted by the user.
---

# Rokan CLI {version}

## Set up access

Rokan must be running with the command-line service enabled.
Unlock Rokan for all commands except `rokan secrets`, `--help` and `--version`.
The CLI does not start Rokan. Use `rokan --help` to check command syntax and
`rokan --version` to check the installed version.

The user sets `ROKAN_KEY` in the AI tool's environment, for example under
`env` in Claude Code's `settings.json` or in the shell environment for Codex.
When the user creates a key on Rokan's AI page, Rokan provides the line to
add to that configuration.

If `ROKAN_KEY` is missing, the CLI exits with code 64. Tell the user to create
a key on Rokan's AI page and configure it in the AI tool's environment.
Never ask for the key in chat or print it.

## Choose a connection

Start with `rokan hosts`. Use a connection ID or an exact, case-sensitive
name for `<host>`. If a name matches multiple connections, use the intended
ID from the returned candidates. Ask the user if the target is unclear.

Use `--json` for structured results. By default, the CLI prints tables and
`exec` writes the remote standard output and standard error directly.
In `<host>:<path>`, the first colon separates the host from the remote path.
Each key allows up to four concurrent calls.

## Read-only commands

Both permission tiers can inspect connections within the key's scope.
For either log command, `-n N` requests 1 to 5,000 lines (default 200).
In `ls` results, entries with `addressable: false` are for display only. Never use those names as paths.
Logs are snapshots. Check `truncated` before treating the output as complete.
The tools for the desktop of a Windows host are only offered over MCP, not by this CLI.

"#
    );
    commands(&mut doc, Tier::ReadOnly);
    doc.push_str(
        r#"## 平台密钥

用 `rokan secrets` 查看当前访问密钥获准使用的名字、平台和变量名。两档访问密钥都可以单独获得授权。

- 本机用 `rokan run <名字> -- <命令>`，变量只注入这次启动的子进程。子进程不会继承 `ROKAN_KEY`。`run` 不接受 `--json`。
- 远端用 `rokan exec <主机> --secrets <名字> -- <命令>`，需要完全权限。

多个名字用逗号分隔，每次最多 16 个。不要读 `.env`，不要打印注入的变量。
本机输出直接显示。远端标准输出和标准错误中，长度至少为 4 的注入值会被替换成 `***`，但跨越分块边界的值可能漏掉。

## Full access only

A full key also allows arbitrary commands and file uploads as the remote
login user. Check the target host and path before writing files.

`exec` joins the arguments after `--` with single spaces and runs the result
under `/bin/sh`. Quote the script locally to keep variables and pipes for the
remote shell. Local environment variables, including `ROKAN_KEY`, stay local.
On Windows the script runs in Windows PowerShell 5.1 instead. `rokan hosts`
shows which system each host runs.
The timeout is 1 to 600 seconds (default 45). It does not end the command: after exit code 70
the command may still be running, so check the host before running it again. Standard output and standard
error each have a 1 MiB limit. Check `stdout_truncated` and `stderr_truncated` for partial results.
With `--background`, `exec` prints the id of a job at once and has no timeout. `rokan job <id>` prints its
output to standard output, and its state and the offset for the next `--after` to standard error.
Up to 8 jobs run at once for each key. They go on while Rokan is locked, but cannot be read then.

`put` accepts files of any size. Use `-` as the source to read standard input.
The remote file changes only after the whole upload has arrived.

"#,
    );
    commands(&mut doc, Tier::Full);
    doc.push_str(
        r#"## Exit codes

`exec`, `run` and `job` for a finished job return the command's exit code, which can overlap with the
codes below. If the local command cannot start, `run` returns 127. If a signal
ends it, `run` returns 128 plus the signal number. Other successful commands return 0.

| Code | Meaning |
| --- | --- |
"#,
    );
    use ErrorCode::*;
    for (code, meaning) in [
        (exit_code(&InvalidArguments), "Invalid usage or missing ROKAN_KEY."),
        (65, "Cannot connect to Rokan. Check that the command-line service is enabled."),
        (exit_code(&Locked), "Rokan is locked."),
        (exit_code(&InvalidKey), "The key is invalid, expired, or revoked."),
        (exit_code(&Denied), "The key lacks permission."),
        (exit_code(&Timeout), "The call timed out."),
        (
            exit_code(&RemoteStateUnknown),
            "The remote state is unknown, and a command may still be running. Check the host before retrying.",
        ),
        (75, "The background job is still running."),
        (
            exit_code(&Internal),
            "The service returned unavailable, another error occurred, or the remote command returned no exit code.",
        ),
    ] {
        writeln!(doc, "| {code} | {meaning} |").unwrap();
    }
    doc
}

fn commands(doc: &mut String, tier: Tier) {
    for (_, cli) in cli_tools().filter(|(tool, _)| tool.tier == tier && tool.name != ToolName::Secrets) {
        writeln!(doc, "### `{}`\n\n{}\n\n```sh\n{}\n```\n", cli.usage, cli.description, cli.example).unwrap();
    }
}
