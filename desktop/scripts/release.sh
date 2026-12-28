#!/bin/bash
# Sign the update feed of a Windows or Linux release and write artifact.json, which registers its packages:
#   release.sh <windows|linux> <x.y.z> <directory of the packages> <release notes directory> <signing seed> <public key> <new output directory>
# The Linux feed has one entry for each architecture and points at the tar.gz; the deb and the rpm update with the system.
# 2.35 is the glibc of the build system, Ubuntu 22.04.
# artifact.json carries the list of open-source components (notices.txt), which the website shows and the packages lack.
# A list without russh or gpui-kit is incomplete and stops the release.
set -euo pipefail
if [ $# != 7 ] || ! [[ "$1" =~ ^(windows|linux)$ ]]; then
  echo "usage: $0 <windows|linux> <x.y.z> <directory of the packages> <release notes directory> <signing seed> <public key> <new output directory>" >&2
  exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
platform=$1
version=$2
packages=$3
notes=$4
seed=$5
download=https://github.com/velunor-dev/rokan/releases/download/v$version
mkdir "$7"
out=$(cd "$7" && pwd)

release() {
  cargo run --quiet --locked --release --manifest-path "$root/Cargo.toml" -p rokan-update --bin rokan-release -- "$@"
}
if [ "$(release public-key "$seed")" != "$6" ]; then
  echo "The signing seed does not match the public key" >&2
  exit 1
fi
python3 "$root/apple/scripts/acknowledgments.py" "$platform" > "$out/notices.txt"
for component in russh gpui-kit; do
  grep -q "^$component " "$out/notices.txt" || { echo "notices.txt lacks $component" >&2; exit 1; }
done

feed=()
files=()
add() { # <file> [<jq argument>...]
  local file=$1 size sha256
  shift
  size=$(wc -c < "$packages/$file")
  sha256=$(shasum -a 256 "$packages/$file" | cut -d ' ' -f 1)
  files+=("$(jq -n "$@" --arg file "$file" --argjson size "$size" --arg sha256 "$sha256" \
    --arg url "$download/$file" '$ARGS.named')")
}
if [ "$platform" = windows ]; then
  minimum=10.0.17763
  artifact='.[0] + {$appcast, $notices}'
  setup=Rokan-$version-setup.exe
  feed+=(--url "$download/$setup" --file "$packages/$setup")
  add "$setup"
else
  minimum=2.35
  artifact='{files: ., $appcast, $notices}'
  for arch in x86_64 aarch64; do
    tar=Rokan-$version-linux-$arch.tar.gz
    deb=rokan_${version}_amd64.deb
    [ "$arch" = x86_64 ] || deb=rokan_${version}_arm64.deb
    feed+=(--url "$download/$tar" --file "$packages/$tar" --os "linux-$arch")
    add "$tar" --arg kind tar --arg arch "$arch"
    add "$deb" --arg kind deb --arg arch "$arch"
    add "rokan-$version-1.$arch.rpm" --arg kind rpm --arg arch "$arch"
  done
fi
release appcast --version "$version" --notes-dir "$notes" --minimum-system "$minimum" --seed "$seed" "${feed[@]}" > "$out/appcast.xml"
printf '%s\n' "${files[@]}" | jq -s --rawfile appcast "$out/appcast.xml" --rawfile notices "$out/notices.txt" \
  "$artifact" > "$out/artifact.json"
printf '%s\n' "${files[@]}" | jq -r '"\(.sha256)  \(.size) bytes  \(.file)"'
