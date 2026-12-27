# Rokan

[![English](https://img.shields.io/badge/English-0969DA?style=flat-square)](README.md)
[![简体中文](https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-6E7781?style=flat-square)](README.zh-Hans.md)
[![日本語](https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-6E7781?style=flat-square)](README.ja.md)
[![한국어](https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-6E7781?style=flat-square)](README.ko.md)
[![Русский](https://img.shields.io/badge/%D0%A0%D1%83%D1%81%D1%81%D0%BA%D0%B8%D0%B9-6E7781?style=flat-square)](README.ru.md)

Rokan is an SSH client that puts terminals, file transfers and server management in one window.

The Mac app is native, built with SwiftUI and AppKit. The Windows and Linux apps draw their interface with [GPUI](https://www.gpui.rs). All of them run on the same Rust core.

Website: [rokan.dev](https://rokan.dev)

<table>
  <tr>
    <td width="33%" align="center"><img src="docs/images/overview.en.webp" alt="Overview"><br>Overview</td>
    <td width="33%" align="center"><img src="docs/images/terminal.en.webp" alt="Terminal and files"><br>Terminal and files</td>
    <td width="33%" align="center"><img src="docs/images/topology.en.webp" alt="Tunnel topology"><br>Tunnel topology</td>
  </tr>
  <tr>
    <td width="33%" align="center"><img src="docs/images/containers.en.webp" alt="Containers"><br>Containers</td>
    <td width="33%" align="center"><img src="docs/images/sites.en.webp" alt="Sites and certificates"><br>Sites and certificates</td>
    <td width="33%" align="center"><img src="docs/images/ai.en.webp" alt="AI access keys"><br>AI access keys</td>
  </tr>
</table>

## Why Rokan

Looking after a few servers usually means keeping a terminal, a file transfer client and a server panel open side by side. Rokan began with the wish for one tool that does all of it and stays:

- **Light.** The core is written in Rust, and none of the apps embeds a browser.
- **Secure.** Passwords and private keys are encrypted on your computer, cloud backups are encrypted before they leave it, and the client is open source.
- **Complete.** Terminals, files, monitoring, sites, firewalls and containers are all in one window.

## Features

- Organize hosts, split terminals and resume SSH sessions after disconnects.
- Transfer files over SFTP, edit remote files in the built-in or an external editor, and forward ports.
- Run saved commands across multiple hosts.
- Monitor resources and the latency between servers, test routes, compare benchmarks and manage Docker containers.
- Manage Linux services, firewalls, nginx sites and certificates, and install plugins such as Redis or PostgreSQL from an online catalog.
- Forward ports from one server to another over TLS or WireGuard.
- Add Windows hosts with one command, preview their desktops in the overview and see their resources, processes and services.
- Keep track of what servers and domains cost and when they expire, with reminders before they run out.
- Save encrypted backups of hosts and settings to a file or a Rokan account.
- Give local AI tools scoped access through MCP or the `rokan` CLI, including the desktop of a Windows host if you allow it.

## Requirements

- macOS 14 or later on Apple silicon or Intel.
- Windows 10 version 1809 or later on x64.
- Linux on x86-64 or ARM64, with GNOME or KDE: Ubuntu 22.04, Debian 12, Fedora 40 or later.

The optional agent runs on these servers.

- Linux with systemd, on x86-64 and ARM64.
- macOS, on Apple silicon and Intel.
- Windows 10 version 1809, Windows Server 2019 or later, on x86-64.

**The agent runs as root**, or as the system account on Windows, so only authorize trusted administrators.

Rokan works without an account. Signing in and cloud backup use the service at rokan.dev, whose code is not in this repository.

## Install

[![Download for macOS](https://img.shields.io/badge/macOS-Download-0969DA?style=for-the-badge&logo=apple&logoColor=white)](https://rokan.dev/releases/macos/latest) [![Download for Windows](https://img.shields.io/badge/Windows-Download-0969DA?style=for-the-badge)](https://rokan.dev/releases/windows/latest) [![Download for Linux](https://img.shields.io/badge/Linux-Download-0969DA?style=for-the-badge&logo=linux&logoColor=white)](https://rokan.dev/releases/linux/latest)

Every version is on [GitHub Releases](https://github.com/velunor-dev/rokan/releases). On a Mac or on Linux, you can also install from the terminal:

```sh
# macOS
curl -fsSL https://rokan.dev/install.sh | sh
# Linux
curl -fsSL https://rokan.dev/releases/linux/install.sh | sh
```

On Linux, the command installs Rokan in your home folder, and the app updates itself. The deb and rpm packages install it for all users and add a software source, so Rokan is updated together with your system.

The macOS app is self-signed and has not been notarized by Apple, and neither the macOS nor the Windows installer is signed, so macOS and Windows warn when you open a downloaded installer. To continue:

- macOS: open System Settings → Privacy & Security and click “Open Anyway”.
- Windows: click “More info”, then “Run anyway”.

## Roadmap

Next version:

- Faster and lighter: quicker startup and response, and less memory in use.

Later:

- More server management tools, including visual configuration for Apache.
- Cloud monitoring and alert notifications.
- A mobile app and sync across devices.

## Contributing

See the [contributing guide](CONTRIBUTING.md) for build instructions and checks. First-time contributors must sign the [Contributor License Agreement](CLA.md).

## Security

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md) and do not post them in public issues.

## License

Rokan is licensed under [GPL-3.0-only](LICENSE).

## Trademarks

Distribution names and logos belong to their respective owners. See the [distribution icon credits](apple/RokanKit/Sources/RokanViews/Resources/Distributions/README.md).

## Contact

hello@rokan.dev
