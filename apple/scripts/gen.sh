#!/bin/bash
# Generates Rokan.xcodeproj from a clean checkout: builds the Rust library and Swift bindings first (RokanKit's
# RokanFFI.xcframework and the generated RokanCore sources must exist before the package resolves), then runs xcodegen.
# The version lives only in rokan-app-swift's Cargo.toml; it is exported as ROKAN_VERSION for project.yml, so a
# version change needs this script rerun.
set -euo pipefail
cd "$(dirname "$0")/.."
mise=$(command -v mise || echo /opt/homebrew/bin/mise)
ROKAN_VERSION=$("$mise" exec -- cargo pkgid -p rokan-app-swift | sed 's/.*@//')
export ROKAN_VERSION
scripts/build-rust.sh
xcodegen generate --spec project.yml
