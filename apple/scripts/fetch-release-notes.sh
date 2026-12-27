#!/bin/bash
# Fetch both languages before packaging. Read the release token from a local file or from stdin in Actions.
# Validate both files before replacing the build inputs so a bad response cannot mix drafts.
set -euo pipefail
platform=${2-macos}
if (( $# < 1 || $# > 2 )) || ! [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$platform" =~ ^(macos|windows|linux)$ ]]; then
  echo "usage: $0 <x.y.z> [macos|windows|linux]" >&2
  exit 2
fi
version=$1
if [ -n "${ROKAN_RELEASE_TOKEN_FILE:-}" ]; then
  token=$(< "$ROKAN_RELEASE_TOKEN_FILE")
else
  token=$(cat)
fi
if ! [[ "$token" =~ ^rkr_[A-Za-z0-9_-]{43}$ ]]; then
  echo "invalid release token" >&2
  exit 1
fi
api=${ROKAN_RELEASE_API:-https://rokan.dev}
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
status=$(printf 'Authorization: Bearer %s\n' "$token" | curl -q -sS --fail-with-body -H @- \
  -o "$stage/notes" -w '%{http_code}' "${api%/}/api/admin/releases/$platform/$version/notes")
if [ "$status" != 200 ]; then
  echo "unexpected HTTP $status for release notes" >&2
  exit 1
fi
for language in zh en; do
  jq -serj --arg version "$version" --arg key "notes_$language" '
    select(length == 1) | .[0] | select(.version == $version) | .[$key] |
    select(type == "string" and utf8bytelength <= 65536 and test("\\S"))
  ' "$stage/notes" > "$stage/$version.$language.md" || {
    echo "missing or invalid $language release notes for $version" >&2
    exit 1
  }
done
notes=$(cd "$(dirname "$0")/../.." && pwd)/target/release-notes
mkdir -p "$notes"
install -m 644 "$stage/$version.zh.md" "$notes/$version.zh-Hans.md"
install -m 644 "$stage/$version.en.md" "$notes/"
