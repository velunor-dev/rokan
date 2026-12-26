# Session keeping

Session keeping lets a terminal on an SSH connection outlive the app. Closing the tab, quitting
Rokan or losing the connection does not end the shell on the server: the programs in it keep
running, and the next time you connect to that host Rokan reattaches the session with its recent
output.

## Requirements

- The server runs Linux or macOS.
- The Rokan agent is installed on the server (the same agent that keeps resource history for the
  monitor).
- The host's encoding setting is UTF-8.

When one of these is missing, a new terminal opens as an ordinary terminal and a line at the top of
its pane says why. You can dismiss that line; it comes back the next time the terminal is opened.
Reattaching a session that is already kept is different: if that fails, the tab shows the failure
and Rokan does not open an ordinary shell in its place.

## Turning it on

Session keeping is an option of each host and is off by default. Turn on "Session keeping" in the
window that edits the host, in the Session section. It applies to terminals opened from then
on; a terminal that is already open stays as it is.

A connected terminal that is not kept says "Session keeping: off" next to its title. A connected
terminal of a host without that line is kept.

## Closing, quitting and connecting again

- Closing a tab or a pane, quitting Rokan and losing the connection all leave the session running
  on the server. Rokan does not ask.
- After a lost connection Rokan reconnects the terminal to the same session by itself.
- Connecting to the host (from the host list, the sidebar or search) reattaches the kept sessions
  on that host that are not already open in Rokan, each in its own tab right after the first one.
  When there is none to reattach, Rokan starts a new kept session.
- At most 8 sessions are reattached per connect: the newest 8, opened oldest first.
- Each tab uses a channel of the one connection to the host, and servers limit how many a
  connection may open (sshd allows 10 by default). With 8 tabs on a host already open, connecting
  again usually fails for most of the next batch. To reach more sessions, first close some of the
  reattached tabs (closing only detaches; the sessions keep running), then use Reconnect on the
  tabs that failed to open. Connecting again does not pick up the sessions of those failed tabs
  while the tabs are open; close them first if you would rather connect.
- A session that ended on the server in the meantime shows as exited; Rokan does not start a new
  one in its place.

When a session is reattached, Rokan replays its recent output and restores the screen. Old
notifications, bells and clipboard writes in that output are not repeated, and a command that
finished while you were away is not marked as just finished.

## Ending a session

A session ends when its shell exits (type `exit`), or when you choose End Session in the terminal
toolbar (under More when the toolbar is narrow). End Session asks first, naming the host; it ends
the session and every program in it on the server and closes that terminal: the tab when it has
one pane, only that pane in a split. If the server cannot end it, the toolbar says so while that
terminal is focused, and the terminal stays. One End Session runs at a time.

## Restoring connections at launch

General settings has an "On launch" choice:

- **Connect nothing** (the default): Rokan opens without connecting anywhere.
- **Restore last connections**: Rokan connects to each host that had an open terminal when it last
  quit, in tab order. Hosts with session keeping reattach their sessions as above; the others open a
  new terminal, which runs the host's startup command. Split layouts and local terminals are not
  restored. A host that was deleted since is skipped.

## The same session in several places

Another Rokan (on another computer, for example) can attach to the same session at the same time. Every
client sees the output, and the terminal size is the one last set by any of them. Up to 8 clients
can be attached to one session.

## Installing and uninstalling the agent

When a host has session keeping on but the agent is not installed, the line at the top of the pane
offers Install, using the host's agent status from the monitor. It is also offered when the agent
is installed but not running and the monitor's own attempt to reinstall it failed. Rokan never
installs a missing agent without that click.

An agent that is already installed needs no click. When the monitor connects to the host, it
upgrades an agent from another version of Rokan and reinstalls an agent that is not running, by
itself and without asking. If an installation fails, the line shows why. Once the agent runs, the
line says that terminals opened from now on are kept, with a note beside it when the agent will
not start again by itself after the server restarts; the terminal that shows the line stays an
ordinary terminal.

The Install button needs resource monitoring: with monitoring off, or before the monitor has
checked the host, the line only gives the reason. You can also install the agent from the monitor
panel.

Uninstalling the agent from the monitor panel ends every kept session on that host and the
programs in them, and removes the history the agent kept; Rokan asks first. If a session cannot
be ended, the uninstall stops: the agent may still be installed while some sessions have already
ended.

## How much output is kept

The server keeps about the last 4 MiB of output written to the main screen of each session, plus
what is still on its way to Rokan. A full-screen program (vim, htop) is asked to redraw itself after
a reattach.

## Known limitations

- A client that stops reading can hold up the programs in a session for about 5 seconds; after that
  the session goes on without it and the client catches up through a replay.
- Every reattach replays the kept output in full; Rokan does not resume from where it left off.
- On Linux servers where systemd-logind is set to kill user processes at logout (`KillUserProcesses`),
  sessions do not survive a lost connection.

## Looking at sessions on the server

On Linux and macOS, run these commands on the server as the SSH login user. The agent is
installed system-wide, but each account keeps its own sessions in `~/.local/share/rokan-agent`.

```sh
d="$HOME/.local/share/rokan-agent"
/opt/rokan-agent/bin/rokan-agent session list "$d"
```

Each line is a session: its name (32 hexadecimal digits), when it was created (seconds since 1970)
and how many clients are attached. A session that did not answer in time is listed with both
numbers 0.

To end one session, copy its name from the list into a variable and give that:

```sh
name='paste-a-name-from-the-list-here'
/opt/rokan-agent/bin/rokan-agent session end "$d" "$name"
```

Ending a session this way ends the programs in it, the same as End Session in Rokan.

### Ending every session

Without a name, the command ends **every** kept session on the server for this user, and every
program in them:

```sh
/opt/rokan-agent/bin/rokan-agent session end "$d"
```
