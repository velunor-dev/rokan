# Contributing to Rokan

Report security issues privately as described in [SECURITY.md](SECURITY.md).

## Contributor License Agreement

All contributions, including documentation and tests, require a signed [Individual Contributor License Agreement](CLA.md). The agreement is between you and the Project Owner it names, and extends to the Project Owner’s successors and assigns.

Read the agreement before you open a pull request. The pull request template contains the sentence that signs it, so submitting the pull request from your own GitHub account with that sentence in the description is all it takes. If your description does not have it, for example because you used the command line, add it or post it as a comment:

> I have read the CLA Document and I hereby sign the CLA

## Build from source

Use a Mac with full Xcode selected for command-line builds, Swift 6.2 or later (6.3 or later for tests), XcodeGen, mise, Rust via rustup, zig 0.17.1 or later (the C compiler for the Linux agents), MinGW-w64 (for the Windows agent), Python 3.9 or later and jq with `--raw-output0` support. Make sure `mise exec -- cargo` uses the toolchain in [rust-toolchain.toml](rust-toolchain.toml). It pins Rust 1.100.0, the LLVM tools, rustfmt, Clippy, the macOS and Linux musl targets for both architectures and the Windows target `x86_64-pc-windows-gnu`.

Run these commands from the repository root to generate the Xcode project and build a Debug app.

```sh
apple/scripts/gen.sh
xcodebuild -project apple/Rokan.xcodeproj -scheme Rokan -configuration Debug \
  -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath apple/build/DerivedData build
```

The app is at `apple/build/DerivedData/Build/Products/Debug/Rokan.app`. Generation builds the Rust library and Swift bindings before XcodeGen runs. Rerun it after changing `apple/project.yml` or the app version in `crates/app-swift/Cargo.toml`.

Debug includes mock support and omits the bundled agents and CLI. To build a universal Release app after generation, stage the agent binaries first.

```sh
mise exec -- scripts/build-agent.sh
xcodebuild -project apple/Rokan.xcodeproj -scheme Rokan -configuration Release \
  -destination 'generic/platform=macOS' ARCHS='arm64 x86_64' ONLY_ACTIVE_ARCH=NO \
  -derivedDataPath apple/build/DerivedData build
```

Release builds the CLI and uses ad hoc signing when no release identity is configured. Build one configuration at a time because they share generated bindings and libraries.

The Windows app is the separate Rust workspace in `desktop/`. Build it on Windows with the MSVC toolchain.

```sh
cargo build --release --manifest-path desktop/Cargo.toml
```

`desktop/scripts/package.ps1` packages releases: it needs the agent binaries, the release notes and the public key of the updates.

The same workspace is the Linux app. On Debian and Ubuntu it needs `libfontconfig-dev` and `libxkbcommon-x11-dev` to build. `desktop/scripts/package-linux.sh` packages built binaries, and `desktop/scripts/tests/package-linux.sh` tries the packages in containers. `desktop/scripts/release.sh` signs the update feeds of both systems, which needs the update signing key and Python.

## Before submitting

Use the same pinned Rust toolchain in your shell and under `mise exec`. Install the two additional Cargo tools used by the repository checks.

```sh
cargo install cargo-deny cargo-audit --locked
```

Run the repository checks from the root.

```sh
scripts/check.sh
```

This tests the check scripts themselves, verifies the vendored plugins and generates the third-party notices, which downloads the dependencies of every platform. It checks formatting, runs Clippy and Rust tests across the workspace and selected feature combinations, checks the terminal C interface, builds the agents and runs cargo-deny and cargo-audit.

It also covers the Windows app. `desktop/scripts/check.sh` checks the formatting and source rules of `desktop/` and runs its Clippy and tests on your own system. Clippy then runs again for the Windows target, once for the agent and once for `desktop/`, which needs MinGW-w64 but no Windows computer.

On macOS it also runs `apple/scripts/check.sh`, which checks labels, regenerates the project, builds Debug, tests the release packaging on that app, runs Swift package and app-hosted tests and launches the app for a smoke test.

Hosted tests and smoke launches run on a configured test Mac if `ROKAN_TEST_HOST` is set to that host or supplied by `~/.config/rokan/test-host`. Otherwise they run locally. UI tests take control of the screen and require explicit opt-in with `scripts/check.sh --ui=all` or `scripts/check.sh --ui=testA,testB`.

Keep interface text in the Fluent files under `crates/app/locales/`, in all five languages: English, Simplified Chinese, Japanese, Korean and Russian. The README has the same five: change `README.md` and its translations together. For interface or localization changes, also run the standalone checks.

```sh
scripts/check-labels.sh
apple/scripts/check-ui-literals.sh
```

Use `scripts/e2e.sh --run` for selected SSH integration tests with disposable Docker fixtures. Some fixtures require privileged containers.

Use `ROKAN_WIN_SSH=<target> scripts/win-agent-tests.sh` to run the agent's Windows tests on a Windows computer you can reach over SSH as an administrator. They use a service, folders and pipe of their own and remove them.

`e2e_plugins_real`, which a full `scripts/e2e.sh` also runs, needs two local images, `rokan-plugin-test:13` and `rokan-plugin-test:12`, and never pulls them. Build each from this Dockerfile, the second with `--build-arg debian=12`.

```dockerfile
ARG debian=13
FROM debian:${debian}-slim
ENV container=docker
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends systemd systemd-sysv \
    && rm -rf /var/lib/apt/lists/* /usr/sbin/policy-rc.d
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/lib/systemd/systemd"]
```

```sh
docker build -t rokan-plugin-test:13 .
docker build -t rokan-plugin-test:12 --build-arg debian=12 .
```

The test itself runs without a network. `scripts/plugin-linux-tests.sh`, run by hand, needs a local `debian:13-slim`.

Run `scripts/e2e.sh --run e2e_official_real` separately. It needs distribution mirrors and uses the two local Debian images above plus these two local images, all without pulling. Build Rocky Linux 10 on arm64 with `docker build -t rokan-plugin-test:rocky10 .`.

```dockerfile
FROM rockylinux/rockylinux:10
ENV container=docker
RUN dnf -y install systemd procps-ng
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/usr/lib/systemd/systemd"]
```

Build Arch with `docker build --platform linux/amd64 -t rokan-plugin-test:arch .`. Under emulation the test overrides the entrypoint and substitutes a small service manager for systemctl. It still runs the distribution's servers.

```dockerfile
FROM archlinux:latest
ENV container=docker
STOPSIGNAL SIGRTMIN+3
ENTRYPOINT ["/usr/lib/systemd/systemd"]
```

Run `scripts/e2e.sh --run e2e_tunnels_real` separately as well. It joins three hosts with systemd and a firewall and builds their images from the local `debian:12-slim` and `rockylinux/rockylinux:10`, which it does not pull. Only the first build needs distribution mirrors. `scripts/e2e.sh --run e2e_wireguard_real` uses the same hosts and needs the mirrors each time, because the app installs wireguard-tools on them.

## Pull requests

- Keep changes focused and include tests for the behavior you change.
- Write commit messages in English, with a type and the part of Rokan that changes: `fix(agent): keep sessions when the agent restarts`. Use `feat`, `fix`, `perf`, `refactor`, `docs`, `test`, `ci` or `chore`, and `mac`, `windows`, `core`, `agent`, `terminal`, `cli` or `plugins`. Leave the part out when a commit spans several. After the colon, say what changed in a short imperative.
- Describe the change, list the checks you ran and mention anything you could not verify.
- GitHub runs most of the checks on Linux, macOS and Windows when you open one. A maintainer has to approve the first run for new contributors, and reviews every change before it is merged.

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/agent/` | Remote monitoring and management agent and session keeper |
| `crates/app/` | Application state, workflows, settings and localization |
| `crates/app-swift/` | Static library the Mac app links |
| `crates/bench/` | CPU, memory, disk and network benchmarks |
| `crates/bindgen/` | Swift binding generator |
| `crates/cli/` | The `rokan` command-line client |
| `crates/collect/` | Shared host metrics and agent protocol |
| `crates/core/` | Connections, sessions, transfers, credentials and storage |
| `crates/host/` | In-process host information and resource collection |
| `crates/https/` | HTTP and HTTPS requests |
| `crates/import/` | Connection import formats and validation |
| `crates/mmdb/` | Country and network lookups in MMDB files |
| `crates/probe/` | Ping and route tests |
| `crates/ssh/` | SSH transport, authentication, forwarding and SFTP |
| `crates/ssh-testkit/` | SSH servers, proxies and fixtures for tests |
| `crates/term/` | Terminal emulation, local pseudo-terminals and C interface |
| `crates/tools/` | MCP and CLI authorization, tool execution and audit history |
| `crates/tools-proto/` | Shared tool definitions and CLI protocol |
| `crates/tunnel/` | Direct TLS tunnel between two servers, run by the agent |
| `crates/update/` | Signed update feeds and downloads for the Windows app |
| `crates/vte/` | Terminal escape sequence parser |
| `crates/winsec/` | Windows access control and path helpers |
| `apple/` | SwiftUI app, RokanKit, XcodeGen spec and macOS scripts |
| `desktop/` | Windows app built with GPUI and its installer, in a separate Rust workspace |
| `scripts/` | Agent builds, checks and integration test harnesses |
| `tests/` | Container image and stub commands for the SSH integration tests |
| `vendor/` | Plugin core, contract cases and plugin packages, pinned by checksum |
| `docs/` | Guides to session keeping and shell integration |
