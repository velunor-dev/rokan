#!/bin/bash
# Signs made-up packages with a throwaway key and compares what release.sh writes with the files themselves. The release
# server trusts the sizes and digests in artifact.json, and the apps update from the feed.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
version=1.2.3
url=https://github.com/velunor-dev/rokan/releases/download/v$version
tool() {
  cargo run --quiet --locked --release --manifest-path "$root/Cargo.toml" -p rokan-update --bin rokan-release -- "$@"
}
openssl rand -base64 32 > "$work/seed"
key=$(tool public-key "$work/seed")
mkdir "$work/packages" "$work/notes"
echo "Note en" > "$work/notes/$version.en.md"
echo "Note zh-Hans" > "$work/notes/$version.zh-Hans.md"

check() { # <platform> <minimum system> <jq filter for the files> <file with an update entry>... -- <other file>...
  local platform=$1 minimum=$2 files=$3 out=$work/$1 feed=1 file expected=''
  shift 3
  for file in "$@"; do [ "$file" = -- ] || head -c $((RANDOM + 1)) /dev/urandom > "$work/packages/$file"; done
  "$root/desktop/scripts/release.sh" "$platform" "$version" "$work/packages" "$work/notes" "$work/seed" "$key" "$out" > /dev/null
  for file in "$@"; do
    if [ "$file" = -- ]; then feed=; continue; fi
    expected+="$file $(($(wc -c < "$work/packages/$file"))) $(openssl dgst -sha256 -r "$work/packages/$file" | cut -d ' ' -f 1) $url/$file"$'\n'
    if [ -n "$feed" ]; then
      grep -F "url=\"$url/$file\"" "$out/appcast.xml" | grep -F "length=\"$(($(wc -c < "$work/packages/$file")))\"" |
        grep -qF "$(tool sign-file "$work/seed" "$work/packages/$file")" || { echo "FAIL: the feed does not offer $file" >&2; exit 1; }
    fi
  done
  diff <(printf %s "$expected" | sort) <(jq -r "$files | \"\(.file) \(.size) \(.sha256) \(.url)\"" "$out/artifact.json" | sort)
  jq -e --rawfile appcast "$out/appcast.xml" --rawfile notices "$out/notices.txt" \
    '.appcast == $appcast and .notices == $notices' "$out/artifact.json" > /dev/null
  grep -qF ">$minimum<" "$out/appcast.xml"
  grep -qF "Note en" "$out/appcast.xml"
  grep -qF "Note zh-Hans" "$out/appcast.xml"
}
check windows 10.0.17763 . "Rokan-$version-setup.exe"
check linux 2.35 '.files[]' "Rokan-$version-linux-x86_64.tar.gz" "Rokan-$version-linux-aarch64.tar.gz" -- \
  "rokan_${version}_amd64.deb" "rokan_${version}_arm64.deb" "rokan-$version-1.x86_64.rpm" "rokan-$version-1.aarch64.rpm"
jq -e '[.files[] | "\(.kind) \(.arch) \(.file)"] | sort == [
  "deb aarch64 rokan_1.2.3_arm64.deb", "deb x86_64 rokan_1.2.3_amd64.deb",
  "rpm aarch64 rokan-1.2.3-1.aarch64.rpm", "rpm x86_64 rokan-1.2.3-1.x86_64.rpm",
  "tar aarch64 Rokan-1.2.3-linux-aarch64.tar.gz", "tar x86_64 Rokan-1.2.3-linux-x86_64.tar.gz"]' "$work/linux/artifact.json" > /dev/null
if "$root/desktop/scripts/release.sh" windows "$version" "$work/packages" "$work/notes" "$work/seed" "$(openssl rand -base64 32)" "$work/wrong" > /dev/null 2>&1; then
  echo "FAIL: release.sh signed with a seed that does not match the public key" >&2
  exit 1
fi
echo "OK: release.sh registers and signs the packages of both platforms"
