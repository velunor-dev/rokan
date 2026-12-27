#!/bin/bash
# Sign the update feed of a Linux release and write artifact.json, which registers its six packages:
#   release-linux.sh <x.y.z> <directory of the packages> <release notes directory> <signing seed> <public key> <new output directory>
# The feed has one entry for each architecture and points at the tar.gz; the deb and the rpm update with the system.
# 2.35 is the glibc of the build system, Ubuntu 22.04.
# A list of open-source components without russh or gpui-kit is incomplete and stops the release.
set -euo pipefail
if [ $# != 6 ]; then
  echo "usage: $0 <x.y.z> <directory of the packages> <release notes directory> <signing seed> <public key> <new output directory>" >&2
  exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
version=$1
packages=$2
notes=$3
seed=$4
download=https://github.com/velunor-dev/rokan/releases/download/v$version
mkdir "$6"
out=$(cd "$6" && pwd)

release() {
  cargo run --quiet --locked --release --manifest-path "$root/Cargo.toml" -p rokan-update --bin rokan-release -- "$@"
}
if [ "$(release public-key "$seed")" != "$5" ]; then
  echo "The signing seed does not match the public key" >&2
  exit 1
fi
python3 "$root/apple/scripts/acknowledgments.py" linux > "$out/notices.txt"
for component in russh gpui-kit; do
  grep -q "^$component " "$out/notices.txt" || { echo "notices.txt lacks $component" >&2; exit 1; }
done

feed=()
files=()
add() { # <kind> <arch> <file>
  local size sha256
  size=$(wc -c < "$packages/$3")
  sha256=$(shasum -a 256 "$packages/$3" | cut -d ' ' -f 1)
  files+=("$(jq -n --arg kind "$1" --arg arch "$2" --arg file "$3" --argjson size "$size" --arg sha256 "$sha256" \
    --arg url "$download/$3" '$ARGS.named')")
}
for arch in x86_64 aarch64; do
  tar=Rokan-$version-linux-$arch.tar.gz
  feed+=(--url "$download/$tar" --file "$packages/$tar" --os "linux-$arch")
  add tar "$arch" "$tar"
  if [ "$arch" = x86_64 ]; then add deb "$arch" "rokan_${version}_amd64.deb"; else add deb "$arch" "rokan_${version}_arm64.deb"; fi
  add rpm "$arch" "rokan-$version-1.$arch.rpm"
done
release appcast --version "$version" --notes-dir "$notes" --minimum-system 2.35 --seed "$seed" "${feed[@]}" > "$out/appcast.xml"
printf '%s\n' "${files[@]}" | jq -s --rawfile appcast "$out/appcast.xml" --rawfile notices "$out/notices.txt" \
  '{files: ., $appcast, $notices}' > "$out/artifact.json"
jq -r '.files[] | "\(.sha256)  \(.size) bytes  \(.file)"' "$out/artifact.json"
