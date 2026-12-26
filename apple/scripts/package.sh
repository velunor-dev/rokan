#!/bin/bash
# For a local release, run fetch-release-notes.sh first, then package.sh with a new output directory.
# Upload the pkg and zip to GitHub and verify both downloads before manually submitting artifact.json. If that request
# fails, retry it with the same file. Keep outputs even on failure.
# Only loopback tests need a local install.sh. The server generates the public installer.
# Package test apps with --skip-build and a loopback prefix. This skips code signing but still requires
# a throwaway Sparkle key for the zip and feed.
# check-release.sh needs a Debug app to prove that its searches work. ROKAN_DEBUG_APP names an existing one, for test
# packages: that saves the Debug build, about half of the time, and leaves the Rust library in Release mode. A public
# release builds its own, because an old one cannot show that a searched string was renamed.
# Pass the EdDSA key by path only. The feed URL and public key must match the app or installed copies cannot update.
# The prefix is interpolated verbatim into XML and single-quoted shell text. Keep its allowlist restrictive.
# Use numeric x.y.z because Sparkle can ignore suffixes. Match xml:lang to the bundled release note filenames.
# artifact.json carries the list of open-source components (notices.txt), which the website shows and the app does not
# ship. A list without russh or Sparkle is incomplete and stops packaging.
# The appcast itself needs a signature for SURequireSignedFeed. The manual pkg is unsigned and nonrelocatable
# so Installer cannot update an unrelated copy with the same bundle identifier.
# Xcode needs the identity on the user search list. Unlock interactively before inspection to avoid GUI prompts.
# A build can outlast the keychain timeout. Restore lock settings before relocking, restore even an empty search
# list and surface restoration failures. After the EXIT trap, Bash 3.2 can report success for a failed ${var:?}.
# Stage installs beside the destination for same-volume moves. Recheck for a running app before swapping
# and keep the previous app until replacement succeeds so a failed move can be rolled back.
set -euo pipefail
apple=$(cd "$(dirname "$0")/.." && pwd)
usage() {
  echo "usage: $0 <new output directory> | $0 --skip-build <Rokan.app> <new output directory> <http://127.0.0.1:PORT>" >&2
  exit 2
}
plist() {
  /usr/libexec/PlistBuddy -c "Print :$1" "$app/Contents/Info.plist"
}
app=
install_url=
if [ "${1:-}" = --skip-build ]; then
  [ $# = 4 ] && [ -n "$2" ] && [[ "$4" =~ ^http://127\.0\.0\.1:[0-9]+$ ]] || usage
  app=$2
  out=$3
  version=$(plist CFBundleVersion)
  feed=$4/appcast.xml
  download=$4/$version
  install_url=$4/install.sh
else
  [ $# = 1 ] || usage
  out=$1
  version=$(cd "$apple/.." && cargo pkgid --locked -p rokan-app-swift)
  version=${version##*@}
  feed=https://rokan.dev/releases/macos/appcast.xml
  download=https://github.com/velunor-dev/rokan/releases/download/v$version
fi
if [ "$version" = 0.0.0 ] || ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "version $version is the placeholder or not numeric x.y.z; set the release version in crates/app-swift/Cargo.toml" >&2
  exit 1
fi
key=${ROKAN_ED_KEY_FILE:?set ROKAN_ED_KEY_FILE to the Sparkle EdDSA key file}
DD="${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}"
sign_update=$DD/SourcePackages/artifacts/sparkle/Sparkle/bin/sign_update
if [ -e "$out" ]; then
  echo "$out already exists; give a new output directory" >&2
  exit 1
fi
out=$(cd "$(dirname "$out")" && pwd)/$(basename "$out")
stage=$(mktemp -d)
listed=
saved=()
unlocked=
settings=()
cleanup() {
  local failed=
  set +e
  if [ -n "$unlocked" ]; then
    security set-keychain-settings ${settings[@]+"${settings[@]}"} "$ROKAN_SIGN_KEYCHAIN" || failed=1
    security lock-keychain "$ROKAN_SIGN_KEYCHAIN" || failed=1
  fi
  if [ -n "$listed" ]; then
    security list-keychains -d user -s ${saved[@]+"${saved[@]}"} || failed=1
  fi
  rm -rf "$stage"
  if [ -n "$failed" ]; then
    echo "FAIL: could not restore $ROKAN_SIGN_KEYCHAIN's lock settings or the keychain search list; check them with security show-keychain-info and security list-keychains -d user" >&2
    exit 1
  fi
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

check_notes() {
  local language
  for language in zh-Hans en; do
    if [ ! -s "$1/$version.$language.md" ]; then
      echo "missing release notes: $1/$version.$language.md" >&2
      exit 1
    fi
  done
}

check_cli() {
  local cli="$1/Contents/Helpers/rokan" archs arch
  if [ ! -f "$cli" ] || [ ! -x "$cli" ]; then
    echo "expected an executable at $cli" >&2
    return 1
  fi
  archs=$(lipo -archs "$cli")
  for arch in arm64 x86_64; do
    case " $archs " in
      *" $arch "*) ;;
      *) echo "$cli lacks architecture $arch" >&2; return 1 ;;
    esac
  done
  codesign --verify --strict --all-architectures -R='identifier "dev.rokan.cli"' "$cli"
}

if [ -z "$app" ]; then
  check_notes "$apple/../target/release-notes"
  if [ -z "${ROKAN_SIGN_IDENTITY:-}" ] || [ -z "${ROKAN_SIGN_KEYCHAIN:-}" ]; then
    echo "set ROKAN_SIGN_IDENTITY and ROKAN_SIGN_KEYCHAIN" >&2
    exit 1
  fi
  list=$(security list-keychains -d user)
  while read -r entry; do
    entry=${entry#\"}
    entry=${entry%\"}
    [ -z "$entry" ] || saved+=("$entry")
  done <<< "$list"
  listed=1
  security list-keychains -d user -s ${saved[@]+"${saved[@]}"} "$ROKAN_SIGN_KEYCHAIN"
  if [ "${ROKAN_SIGN_KEYCHAIN_UNLOCKED:-}" != 1 ]; then
    security unlock-keychain "$ROKAN_SIGN_KEYCHAIN"
    info=$(security show-keychain-info "$ROKAN_SIGN_KEYCHAIN" 2>&1)
    case "$info" in *lock-on-sleep*) settings+=(-l) ;; esac
    if [[ "$info" =~ timeout=([0-9]+)s ]]; then settings+=(-u -t "${BASH_REMATCH[1]}"); fi
    unlocked=1
    security set-keychain-settings "$ROKAN_SIGN_KEYCHAIN"
  fi
  (
    cd "$apple"
    debug=${ROKAN_DEBUG_APP:-}
    if [ -n "$debug" ]; then
      CONFIGURATION=Release scripts/gen.sh
    else
      debug=$DD/Build/Products/Debug/Rokan.app
      scripts/gen.sh
      xcodebuild -project Rokan.xcodeproj -scheme Rokan -configuration Debug -destination "platform=macOS,arch=$(uname -m)" -derivedDataPath "$DD" build
    fi
    ../scripts/build-agent.sh
    xcodebuild -project Rokan.xcodeproj -scheme Rokan -configuration Release -destination 'generic/platform=macOS' \
      ARCHS='arm64 x86_64' ONLY_ACTIVE_ARCH=NO ROKAN_FEED_URL="$feed" -derivedDataPath "$DD" build
    check_cli "$DD/Build/Products/Release/Rokan.app"
    ../scripts/check-release.sh "$DD/Build/Products/Release/Rokan.app" "$debug"
    [ -n "${ROKAN_DEBUG_APP:-}" ] || CONFIGURATION=Debug scripts/build-rust.sh
  )
  app=$DD/Build/Products/Release/Rokan.app
  if [ "$(plist CFBundleVersion)" != "$version" ]; then
    echo "$app's CFBundleVersion does not match $version from Cargo.toml" >&2
    exit 1
  fi
fi

notes=$app/Contents/Resources/release-notes
check_notes "$notes"
if [ "$(plist SUFeedURL)" != "$feed" ]; then
  echo "$app's SUFeedURL is '$(plist SUFeedURL)', not $feed" >&2
  exit 1
fi
public=$(swift -e '
import CryptoKit
import Foundation
let seed = try! String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)
print(try! Curve25519.Signing.PrivateKey(rawRepresentation: Data(base64Encoded: seed)!).publicKey.rawRepresentation.base64EncodedString())' "$key")
if [ "$(plist SUPublicEDKey)" != "$public" ]; then
  echo "$app's SUPublicEDKey is not the public key of $key" >&2
  exit 1
fi

mkdir -p "$out/$version"
notices=$out/notices.txt
"$apple/scripts/acknowledgments.py" > "$notices"
for component in russh Sparkle; do
  if ! grep -q "^$component " "$notices"; then
    echo "$notices lacks $component" >&2
    exit 1
  fi
done
zip=$version/Rokan-$version.zip
pkg=$version/Rokan-$version.pkg
url=$download/Rokan-$version.zip
ditto -c -k --keepParent "$app" "$out/$zip"
ditto "$app" "$stage/root/Applications/Rokan.app"
pkgbuild --quiet --analyze --root "$stage/root" "$stage/component.plist"
plutil -replace 0.BundleIsRelocatable -bool NO "$stage/component.plist"
pkgbuild --quiet --root "$stage/root" --install-location / --component-plist "$stage/component.plist" \
  --compression latest --min-os-version "$(plist LSMinimumSystemVersion)" \
  --identifier dev.rokan.Rokan.pkg --version "$version" "$out/$pkg"
signature=$("$sign_update" --ed-key-file "$key" "$out/$zip")
escape() {
  sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g' "$notes/$version.$1.md"
}
cat > "$out/appcast.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Rokan</title>
    <item>
      <title>Rokan $version</title>
      <pubDate>$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S +0000')</pubDate>
      <sparkle:version>$version</sparkle:version>
      <sparkle:minimumSystemVersion>$(plist LSMinimumSystemVersion)</sparkle:minimumSystemVersion>
      <description sparkle:format="markdown" xml:lang="zh-Hans">$(escape zh-Hans)</description>
      <description sparkle:format="markdown" xml:lang="en">$(escape en)</description>
      <enclosure url="$url" type="application/octet-stream" $signature/>
    </item>
  </channel>
</rss>
XML
"$sign_update" --ed-key-file "$key" "$out/appcast.xml" > /dev/null

files=(appcast.xml "$zip" "$pkg")
if [ -n "$install_url" ]; then
  files+=(install.sh)
  cat > "$out/install.sh" <<SH
#!/bin/sh
# Installs Rokan $version: curl -fsSL $install_url | sh
# Downloads $url, checks its size and SHA-256, and puts Rokan.app into /Applications, or into ~/Applications when no
# temporary folder can be made in /Applications, replacing an earlier copy there. The new app is unpacked into a hidden
# temporary folder next to it (same volume); right before the swap Rokan must still not be running, the old app is
# moved aside, the new one moved in, and the old one removed only then; a failure or an interrupt moves the old app
# back, and the temporary files are removed on any exit. No sudo. curl sets no quarantine flag, so Gatekeeper does not
# stop the first launch. Everything runs from main at the end, so a partly downloaded script runs nothing.
version='$version'
url='$url'
size='$(stat -f %z "$out/$zip")'
sha256='$(shasum -a 256 "$out/$zip" | cut -d ' ' -f 1)'
target=/Applications
SH
  cat >> "$out/install.sh" <<'SH'
refuse_running() {
  if pgrep -x Rokan > /dev/null; then
    echo "Rokan is running. Quit it, then run this again." >&2
    exit 1
  fi
}
cleanup() {
  if [ -n "$stage" ] && [ -e "$stage.old" ]; then
    if [ -e "$target/Rokan.app" ]; then rm -rf "$stage.old"; else mv "$stage.old" "$target/Rokan.app"; fi
  fi
  rm -rf "$work" ${stage:+"$stage"}
}
main() {
  set -eu
  refuse_running
  stage=
  work=$(mktemp -d)
  trap cleanup EXIT
  trap 'exit 1' HUP INT TERM
  echo "Downloading Rokan $version"
  curl -fsSL -o "$work/Rokan.zip" "$url"
  if [ "$(stat -f %z "$work/Rokan.zip")" != "$size" ] || [ "$(shasum -a 256 "$work/Rokan.zip" | cut -d ' ' -f 1)" != "$sha256" ]; then
    echo "The download does not match Rokan $version (size or SHA-256). Nothing was installed." >&2
    exit 1
  fi
  if ! stage=$(mktemp -d "$target/.Rokan.XXXXXX" 2> /dev/null); then
    target=$HOME/Applications
    mkdir -p "$target"
    stage=$(mktemp -d "$target/.Rokan.XXXXXX")
  fi
  ditto -x -k "$work/Rokan.zip" "$stage"
  refuse_running
  if [ -e "$target/Rokan.app" ]; then mv "$target/Rokan.app" "$stage.old"; fi
  mv "$stage/Rokan.app" "$target/Rokan.app"
  echo "Rokan $version is installed in $target/Rokan.app"
}
main
SH
fi

size=$(stat -f %z "$out/$pkg")
sha256=$(shasum -a 256 "$out/$pkg" | cut -d ' ' -f 1)
jq -n --arg file "${pkg##*/}" --argjson size "$size" --arg sha256 "$sha256" --arg url "$download/${pkg##*/}" \
  --rawfile appcast "$out/appcast.xml" --rawfile notices "$notices" '{$file, $size, $sha256, $url, $appcast, $notices}' > "$out/artifact.json"

cd "$out"
for file in "${files[@]}"; do
  echo "$(shasum -a 256 "$file" | cut -d ' ' -f 1)  $(stat -f %z "$file") bytes  $file"
done
