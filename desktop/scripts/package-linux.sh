#!/bin/bash
# Package built Linux binaries: a tar.gz, a deb and an rpm of one architecture in a new output directory.
# Runs on Linux of either architecture; the package architecture is an argument. nfpm is downloaded and must match the
# SHA-256 below.
# The repository key goes into the deb and the rpm, whose repository files name it. The tar.gz is for the installer of the
# website and the updates inside the app; its setup.sh installs it.
# The same input gives the same bytes: every file has the time of SOURCE_DATE_EPOCH, by default that of the commit.
set -euo pipefail
if [ $# != 6 ] || ! [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && "$2" =~ ^(x86_64|aarch64)$ ]]; then
  echo "usage: $0 <x.y.z> <x86_64|aarch64> <directory of rokan-desktop and rokan> <directory of the agents> <repository public key> <new output directory>" >&2
  exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
linux=$root/desktop/linux
export VERSION=$1
arch=$2
bin=$3
agents=$4
key=$5
export NFPM_ARCH=amd64
[ "$arch" = x86_64 ] || NFPM_ARCH=arm64
nfpm_version=2.49.2
case $(uname -m) in
  x86_64) nfpm=x86_64 sha256=494554fc9105c0bcea5c5e8e6cb9b4ac155ff5b22f27501c9e9e8d8803ca1c15 ;;
  *) nfpm=arm64 sha256=c8fbda66464c76d0dff238ac6edbca5d818c14b333a10611f7dd9a492b7cefde ;;
esac
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct)}
IFS= read -r first < "$key"
[ "$first" = '-----BEGIN PGP PUBLIC KEY BLOCK-----' ] || { echo "$key is not an armored public key" >&2; exit 1; }
mkdir "$6"
out=$(cd "$6" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

app=$stage/app
install -d "$app/agents" "$app/share/applications"
install -m 755 "$bin/rokan-desktop" "$bin/rokan" "$app"
install -m 755 "$agents"/rokan-agent-* "$app/agents"
install -m 644 "$root/LICENSE" "$app"
install -m 644 "$linux/dev.rokan.Rokan.desktop" "$app/share/applications"
icon() {
  install -D -m 644 "$2" "$app/share/icons/hicolor/$1x$1/apps/dev.rokan.Rokan.png"
}
icon 48 "$linux/icon_48x48.png"
icon 64 "$root/apple/Rokan/Assets.xcassets/AppIcon.appiconset/icon_32x32@2x.png"
for size in 16 32 128 256 512; do
  icon "$size" "$root/apple/Rokan/Assets.xcassets/AppIcon.appiconset/icon_${size}x$size.png"
done
echo deb > "$stage/deb"
echo rpm > "$stage/rpm"
sed "s/@ARCH@/$NFPM_ARCH/" "$linux/rokan.sources" > "$stage/rokan.sources"
install -m 644 "$linux/rokan.repo" "$stage"
install -m 644 "$key" "$stage/key.asc"
chmod 644 "$stage/deb" "$stage/rpm" "$stage/rokan.sources"
find "$stage" -exec touch -d "@$SOURCE_DATE_EPOCH" {} +

curl -fsSL -o "$stage/nfpm.tar.gz" "https://github.com/goreleaser/nfpm/releases/download/v$nfpm_version/nfpm_${nfpm_version}_Linux_$nfpm.tar.gz"
echo "$sha256  $stage/nfpm.tar.gz" | sha256sum -c --quiet
tar -xzf "$stage/nfpm.tar.gz" -C "$stage" nfpm
(
  cd "$stage"
  ./nfpm package -f "$linux/nfpm.yaml" -p deb -t "$out/rokan_${VERSION}_$NFPM_ARCH.deb"
  ./nfpm package -f "$linux/nfpm.yaml" -p rpm -t "$out/rokan-$VERSION-1.$arch.rpm"
)

sed "s/@VERSION@/$VERSION/" "$linux/setup.sh" > "$app/setup.sh"
chmod 755 "$app/setup.sh"
mv "$app" "$stage/rokan-$VERSION"
tar -C "$stage" --sort=name --format=gnu --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner -c "rokan-$VERSION" |
  gzip -9n > "$out/Rokan-$VERSION-linux-$arch.tar.gz"
cd "$out"
sha256sum -- *
