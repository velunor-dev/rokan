#!/bin/bash
# usage: scripts/release-body.sh <version> <English notes> <Chinese notes>
# Prints the text of the GitHub release: links to the installers, the Linux command, the Chinese notes folded, the
# English notes, because a GitHub release has one text for everyone, and the commits since the version tag before this one.
set -euo pipefail
version=$1
base=https://github.com/velunor-dev/rokan/releases/download/v$version
badge=https://img.shields.io/badge
# The release page already shows the version, so the notes go without their title.
body() { sed '1{/^# /d;}' "$1"; }
previous=$(git describe --tags --abbrev=0 --match 'v*' "v$version^")
cat <<MD
[![Download for macOS]($badge/macOS-Download-0969DA?style=for-the-badge&logo=apple&logoColor=white)]($base/Rokan-$version.pkg) [![Download for Windows]($badge/Windows-Download-0969DA?style=for-the-badge)]($base/Rokan-$version-setup.exe) [![Download for Linux]($badge/Linux-Download-0969DA?style=for-the-badge&logo=linux&logoColor=white)](https://rokan.dev/download?platform=linux)

macOS 14 or later, Apple silicon and Intel. Windows 10 1809 or later, x64. The \`.zip\` is for updates inside the app.

Linux with glibc 2.35 or later (Ubuntu 22.04, Debian 12, Fedora 40), x64 and ARM64. Install the \`.deb\` or the \`.rpm\`, or run this without root, which uses the \`.tar.gz\`:

\`\`\`sh
curl -fsSL https://rokan.dev/releases/linux/install.sh | sh
\`\`\`

<details>
<summary>简体中文</summary>

$(body "$3")

[开源组件](https://rokan.dev/zh/licenses)

</details>

$(body "$2")

[Open-source components](https://rokan.dev/en/licenses)

## Commits

$(git log --format='- %h %s' "$previous..v$version")
MD
