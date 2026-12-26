#!/bin/bash
# Sparkle signature and relaunch tests for the test Mac only. Use throwaway signing material, a loopback
# server and a dedicated bundle ID so cleanup touches only test defaults, caches and HTTP storage.
# Unlock the temporary keychain explicitly to avoid GUI prompts and restore the user's search list on exit.
# Both Debug copies need RokanUpdateTestRecord for mock startup and the Updates.swift record protocol.
# Re-sign the feed after replacing the enclosure signature to isolate archive verification. The launch check
# observes the installed process and does not assess notarization.
set -euo pipefail
scripts=$(cd "$(dirname "$0")/.." && pwd)
dd=${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}
sign_update=$dd/SourcePackages/artifacts/sparkle/Sparkle/bin/sign_update
debug=$dd/Build/Products/Debug/Rokan.app
marker=RokanUpdateTestRecord
if [ ! -x "$sign_update" ] || [ ! -d "$debug" ]; then
  echo "FAIL: $sign_update or $debug is missing" >&2
  exit 1
fi
if ! grep -rqaF "$marker" "$debug/Contents/MacOS"; then
  echo "FAIL: $debug lacks the update test entry ($marker); its copies would launch the real backend" >&2
  exit 1
fi
root=$HOME/rokan-tests/update-e2e
domain=dev.rokan.Rokan.update-e2e
caches=$HOME/Library/Caches/$domain
storage=$HOME/Library/HTTPStorages/$domain
lsregister=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
installed=$root/Applications/Rokan.app
record=$root/record.log
name="Rokan Update Test"
keychain=$root/sign.keychain-db
searchlist=$(security list-keychains -d user)
status=0
server=

fail() {
  echo "FAIL: $*" >&2
  status=1
}

stop() {
  pkill -f "^$root/" || true
  for _ in $(seq 20); do
    pgrep -f "^$root/" > /dev/null || return 0
    sleep 0.5
  done
  pkill -9 -f "^$root/" || true
}

forget() {
  defaults delete "$domain" > /dev/null 2>&1 || true
  rm -rf "$caches" "$storage" "$HOME/Library/Preferences/$domain.plist"
}

restore() {
  if [ "$(security list-keychains -d user)" != "$searchlist" ]; then
    eval "security list-keychains -d user -s $searchlist"
  fi
}

stop
rm -rf "$root"
forget
cleanup() {
  set +e
  stop
  pkill -f "^$caches/org.sparkle-project.Sparkle/"
  if [ -n "$server" ]; then
    kill "$server"
    wait "$server" 2> /dev/null
  fi
  if [ -d "$installed" ]; then
    "$lsregister" -u "$installed" "$installed/Contents/Frameworks/Sparkle.framework/Versions/B/Updater.app"
  fi
  forget
  restore
  rm -rf "$root"
}
trap cleanup EXIT
mkdir -p "$root/site" "$root/bin" "$root/tmp" "$root/Applications"

/usr/bin/openssl genrsa -out "$root/key.pem" 2048 2> /dev/null
/usr/bin/openssl req -new -x509 -key "$root/key.pem" -out "$root/cert.pem" -days 2 -subj "/CN=$name" \
  -addext basicConstraints=critical,CA:false -addext keyUsage=critical,digitalSignature \
  -addext extendedKeyUsage=critical,codeSigning
password=$(/usr/bin/openssl rand -hex 16)
security create-keychain -p "$password" "$keychain"
restore
security set-keychain-settings "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$root/key.pem" -k "$keychain" -T /usr/bin/codesign > /dev/null
security import "$root/cert.pem" -k "$keychain" > /dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" > /dev/null
sha=$(security find-certificate -c "$name" -Z "$keychain" | awk '/^SHA-1 hash:/ { print tolower($3) }')

edkey() {
  swift -e '
import CryptoKit
import Foundation
let key = Curve25519.Signing.PrivateKey()
try! Data(key.rawRepresentation.base64EncodedString().utf8).write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
print(key.publicKey.rawRepresentation.base64EncodedString())' "$1"
}
public=$(edkey "$root/ed.key")
edkey "$root/other.key" > /dev/null

python3 -I -u -m http.server 0 --bind 127.0.0.1 --directory "$root/site" > "$root/server.log" 2>&1 &
server=$!
port=
for _ in $(seq 50); do
  port=$(sed -nE 's/^Serving HTTP on 127\.0\.0\.1 port ([0-9]+).*/\1/p' "$root/server.log")
  [ -z "$port" ] || break
  sleep 0.2
done
if [ -z "$port" ]; then
  cat "$root/server.log" >&2
  echo "FAIL: the loopback server did not start" >&2
  exit 1
fi
prefix=http://127.0.0.1:$port

pack() {
  local version=$1 app=$root/$1/Rokan.app language
  ditto "$debug" "$app"
  /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $domain" \
    -c "Set :CFBundleVersion $version" -c "Set :CFBundleShortVersionString $version" \
    -c "Set :SUFeedURL $prefix/appcast.xml" -c "Set :SUPublicEDKey $public" -c "Set :SUAutomaticallyUpdate true" \
    -c "Add :$marker string $record" "$app/Contents/Info.plist"
  mkdir -p "$app/Contents/Resources/release-notes"
  for language in zh-Hans en; do
    printf '# Rokan %s\n' "$version" > "$app/Contents/Resources/release-notes/$version.$language.md"
  done
  security unlock-keychain -p "$password" "$keychain"
  codesign -f -s "$name" --keychain "$keychain" "$app/Contents/Frameworks/Sparkle.framework" 2> /dev/null
  codesign -f -s "$name" --keychain "$keychain" "$app" 2> /dev/null
  if ! ROKAN_ED_KEY_FILE=$root/ed.key ROKAN_DERIVED_DATA=$dd "$scripts/package.sh" --skip-build "$app" "$root/out-$version" "$prefix" \
    > "$root/package-$version.log" 2>&1; then
    cat "$root/package-$version.log" >&2
    echo "FAIL: package.sh did not pack $version" >&2
    exit 1
  fi
}
pack 0.0.1
pack 0.0.2
cp -R "$root/out-0.0.1/0.0.1" "$root/out-0.0.2/0.0.2" "$root/site/"

printf '#!/bin/sh\nexit 1\n' > "$root/bin/pgrep"
chmod +x "$root/bin/pgrep"
sed "s|^target=/Applications\$|target=$root/Applications|" "$root/out-0.0.1/install.sh" > "$root/install.sh"
if ! grep -qx "target=$root/Applications" "$root/install.sh"; then
  echo "FAIL: install.sh has no line target=/Applications to redirect" >&2
  exit 1
fi
if ! PATH=$root/bin:$PATH TMPDIR=$root/tmp sh "$root/install.sh" > "$root/install.log" 2>&1; then
  cat "$root/install.log" >&2
  echo "FAIL: install.sh did not install 0.0.1" >&2
  exit 1
fi

version() {
  /usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$installed/Contents/Info.plist"
}
running() {
  pgrep -f "^$installed/Contents/MacOS/Rokan" || true
}
await() {
  local limit=$1 what=$2
  shift 2
  for _ in $(seq "$limit"); do
    if "$@"; then return 0; fi
    sleep 1
  done
  fail "$what within $limit s"
  cat "$record" >&2
  return 1
}
one() {
  [ "$(running | wc -l | tr -d ' ')" = 1 ]
}
launch() {
  : > "$record"
  open -n "$installed"
  await 30 "the installed app did not start" one
}
requirement=$(codesign -d -r- "$installed" 2> /dev/null)
if [ "$(version)" != 0.0.1 ]; then
  fail "install.sh installed $(version), not 0.0.1"
fi
case "$requirement" in
  *"certificate leaf = H\"$sha\""*) ;;
  *) fail "0.0.1's designated requirement is not pinned to the certificate: $requirement" ;;
esac

sed 's|<title>Rokan 0.0.2</title>|<title>Rokan 0.0.3</title>|' "$root/out-0.0.2/appcast.xml" > "$root/site/appcast.xml"
if cmp -s "$root/out-0.0.2/appcast.xml" "$root/site/appcast.xml"; then
  echo "FAIL: could not change the signed appcast's text" >&2
  exit 1
fi
if launch; then
  old=$(running)
  if await 120 "0.0.1 did not finish a check against the changed appcast" grep -q '^cycle ' "$record"; then
    code=$(sed -n 's/^cycle \([-0-9]*\) .*/\1/p' "$record" | head -1)
    if [ "$code" = 0 ] || [ "$code" = 1001 ]; then
      fail "the changed appcast's cycle ended without an error: $(grep '^cycle ' "$record")"
    fi
    if grep -q 'GET /0.0.2/' "$root/server.log"; then
      fail "0.0.1 downloaded the update of a changed appcast"
    fi
    sleep 2
    if [ "$(version)" != 0.0.1 ] || [ "$(running)" != "$old" ]; then
      fail "the changed appcast changed the app: version $(version), process $(running) (was $old)"
    fi
    echo "changed appcast: $(grep '^cycle ' "$record")"
  fi
fi
stop

other=$("$sign_update" -p --ed-key-file "$root/other.key" "$root/site/0.0.2/Rokan-0.0.2.zip")
sed -E "s|sparkle:edSignature=\"[^\"]*\"|sparkle:edSignature=\"$other\"|" "$root/out-0.0.2/appcast.xml" > "$root/site/appcast.xml"
if ! grep -qF "sparkle:edSignature=\"$other\"" "$root/site/appcast.xml" \
  || ! "$sign_update" --ed-key-file "$root/ed.key" "$root/site/appcast.xml" > /dev/null; then
  echo "FAIL: could not replace the appcast's signature" >&2
  exit 1
fi
if launch; then
  old=$(running)
  if await 120 "0.0.1 did not finish a check against the tampered appcast" grep -q '^cycle ' "$record"; then
    code=$(sed -n 's/^cycle \([-0-9]*\) .*/\1/p' "$record" | head -1)
    if [ "$code" = 0 ] || [ "$code" = 1001 ]; then
      fail "the tampered update's cycle ended without an error: $(grep '^cycle ' "$record")"
    fi
    if grep -q '^ready ' "$record"; then
      fail "0.0.1 prepared the tampered update"
    fi
    if ! grep -q 'GET /0.0.2/Rokan-0.0.2.zip' "$root/server.log"; then
      fail "0.0.1 never downloaded the tampered update, so its refusal proves nothing"
    fi
    sleep 2
    if [ "$(version)" != 0.0.1 ] || [ "$(running)" != "$old" ]; then
      fail "the tampered update changed the app: version $(version), process $(running) (was $old)"
    fi
    echo "tampered appcast: $(grep '^cycle ' "$record")"
  fi
fi
stop

cp "$root/out-0.0.2/appcast.xml" "$root/site/appcast.xml"
if launch; then
  old=$(running)
  if await 180 "the updated app did not relaunch" grep -q '^launched 0.0.2 ' "$record"; then
    new=$(running)
    if ! grep -q '^ready 0.0.2$' "$record"; then
      fail "0.0.1 did not record the ready update"
    fi
    if [ -z "$new" ] || [ "$new" = "$old" ] || kill -0 "$old" 2> /dev/null; then
      fail "no new process replaced $old: $new"
    fi
    if [ "$(version)" != 0.0.2 ]; then
      fail "the installed app is $(version), not 0.0.2"
    fi
    if [ "$(codesign -d -r- "$installed" 2> /dev/null)" != "$requirement" ]; then
      fail "the designated requirement changed: $(codesign -d -r- "$installed" 2> /dev/null)"
    fi
    if ! codesign --verify --strict "$installed"; then
      fail "the updated app does not pass codesign --verify --strict"
    fi
    if xattr -rl "$installed" | grep -qF com.apple.quarantine; then
      fail "the updated app carries com.apple.quarantine"
    fi
    sleep 3
    if [ "$(running)" != "$new" ] || [ "$(ps -o command= -p "$new")" != "$installed/Contents/MacOS/Rokan" ]; then
      fail "the relaunched process $new is not running from $installed: $(ps -o command= -p "$new" || true)"
    fi
    echo "genuine appcast: $(paste -sd ';' "$record")"
  fi
fi

if [ "$status" = 0 ]; then
  echo "OK: 0.0.1 refuses a changed appcast and a wrongly signed update and installs 0.0.2, which relaunches with the same designated requirement and no quarantine"
fi
exit "$status"
