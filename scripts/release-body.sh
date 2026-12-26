#!/bin/bash
# usage: scripts/release-body.sh <version> <English notes> <Chinese notes>
# Prints the text of the GitHub release: links to the installers, the English notes, and the Chinese notes folded below,
# because a GitHub release has one text for everyone.
set -euo pipefail
version=$1
base=https://github.com/velunor-dev/rokan/releases/download/v$version
badge=https://img.shields.io/badge
# The release page already shows the version, so the notes go without their title.
body() { sed '1{/^# /d;}' "$1"; }
cat <<MD
[![Download for macOS]($badge/macOS-Download-0969DA?style=for-the-badge&logo=apple&logoColor=white)]($base/Rokan-$version.pkg) [![Download for Windows]($badge/Windows-Download-0969DA?style=for-the-badge)]($base/Rokan-$version-setup.exe)

macOS 14 or later, Apple silicon and Intel. Windows 10 1809 or later, x64. The \`.zip\` is for updates inside the app.

$(body "$2")

[Open-source components](https://rokan.dev/en/licenses)

<details>
<summary>简体中文</summary>

$(body "$3")

[开源组件](https://rokan.dev/zh/licenses)

</details>
MD
