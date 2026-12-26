---
name: rokan
description: Use the Rokan CLI to manage servers or run commands with platform secrets granted by the user.
---

# Rokan CLI 1.2.3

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

### `rokan hosts`

List the connections available to this key, with the system each one ran when last seen.

```sh
rokan --json hosts
```

### `rokan stats <host>`

Show current resource usage on a host.

```sh
rokan stats web
```

### `rokan ls <host>:<path>`

List up to 5,000 entries in a remote directory. On Windows, C:\dir\file and C:/dir/file both work; ls / lists the drives.

```sh
rokan ls web:/var/log
```

### `rokan cat <host>:<path>`

Read a remote file of any size, or up to 8 MiB with --json. On Windows, C:\dir\file and C:/dir/file both work; ls / lists the drives.

```sh
rokan cat web:/etc/os-release
```

### `rokan services <host>`

List systemd services and their states.

```sh
rokan services web
```

### `rokan logs <host> <unit> [-n N]`

Read recent journal entries for a systemd unit.

```sh
rokan logs web nginx.service -n 50
```

### `rokan docker ps <host>`

List Docker containers on a host.

```sh
rokan docker ps web
```

### `rokan docker logs <host> <container> [-n N]`

Read recent log lines from a Docker container.

```sh
rokan docker logs web api -n 100
```

## 平台密钥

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

### `rokan exec <host> [--timeout S] [--secrets <name>[,<name>...]] [--background] -- <command...>`

Run a command as the connection's login user: /bin/sh, or Windows PowerShell 5.1 on Windows. Set background for anything that may outlast the timeout, such as a build: it returns a job id at once. Read it with job. timeout_secs does not apply to it.

```sh
rokan exec web --timeout 30 -- 'df -h /'
```

### `rokan job [<id>] [--after N] [--wait S] [--stop]`

Read the output of a background job, wait for it to end, or stop it. Without job, list your jobs. Output and errors are in one stream; pass next as after to read only what is new. missed counts bytes that were dropped because more than 1 MiB was waiting. Finished jobs are kept for an hour, and only while Rokan runs.

```sh
rokan job k3f9a2 --wait 45
```

### `rokan put <local-file|-> <host>:<path>`

Upload a local file or standard input (-) to a remote path. On Windows, C:\dir\file and C:/dir/file both work; ls / lists the drives. Elsewhere a new file gets mode 0644 less the umask of the server; after uploading keys or other secrets, run chmod 600 on it.

```sh
rokan put ./report.txt web:/tmp/report.txt
```

## Exit codes

`exec`, `run` and `job` for a finished job return the command's exit code, which can overlap with the
codes below. If the local command cannot start, `run` returns 127. If a signal
ends it, `run` returns 128 plus the signal number. Other successful commands return 0.

| Code | Meaning |
| --- | --- |
| 64 | Invalid usage or missing ROKAN_KEY. |
| 65 | Cannot connect to Rokan. Check that the command-line service is enabled. |
| 66 | Rokan is locked. |
| 67 | The key is invalid, expired, or revoked. |
| 68 | The key lacks permission. |
| 69 | The call timed out. |
| 70 | The remote state is unknown, and a command may still be running. Check the host before retrying. |
| 75 | The background job is still running. |
| 71 | The service returned unavailable, another error occurred, or the remote command returned no exit code. |
