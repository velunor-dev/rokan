#!/bin/bash
# Fetch notes into a temporary checkout and exercise packaging and installer rollback on a Debug copy.
# Give the packager a throwaway token path to catch accidental use of inherited release credentials.
# Use a loopback server and throwaway keys. Explicitly unlock the temporary keychain to avoid GUI prompts
# and delete it on exit. Run the installer under dash with redirected destinations and
# a stand-in pgrep so the tests are independent of installed apps and running instances.
# Keep the release-mode argument check in Actions so local tests invoke only --skip-build.
set -euo pipefail
scripts=$(cd "$(dirname "$0")/.." && pwd)
dd=${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}
sign_update=$dd/SourcePackages/artifacts/sparkle/Sparkle/bin/sign_update
debug=$dd/Build/Products/Debug/Rokan.app
if [ ! -x "$sign_update" ] || [ ! -d "$debug" ]; then
  echo "FAIL: $sign_update or $debug is missing; build Debug into that derived data first" >&2
  exit 1
fi
work=$(mktemp -d)
unset ROKAN_RELEASE_TOKEN_FILE
export NO_PROXY=127.0.0.1 no_proxy=127.0.0.1
keychain=$work/sign.keychain-db
server=
cleanup() {
  set +e
  if [ -n "$server" ]; then
    kill "$server"
    wait "$server" 2> /dev/null
  fi
  if [ -f "$keychain" ]; then security delete-keychain "$keychain"; fi
  chmod -R u+w "$work"
  rm -rf "$work"
}
trap cleanup EXIT
status=0
fail() {
  echo "FAIL: $*" >&2
  status=1
}
name="Rokan Package Test"
version=0.0.7
out=$work/out
app=$work/Rokan.app
plist=$app/Contents/Info.plist
notes=$app/Contents/Resources/release-notes

/usr/bin/openssl genrsa -out "$work/key.pem" 2048 2>/dev/null
/usr/bin/openssl req -new -x509 -key "$work/key.pem" -out "$work/cert.pem" -days 2 -subj "/CN=$name" \
  -addext basicConstraints=critical,CA:false -addext keyUsage=critical,digitalSignature \
  -addext extendedKeyUsage=critical,codeSigning
password=$(/usr/bin/openssl rand -hex 16)
security create-keychain -p "$password" "$keychain"
security set-keychain-settings "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/key.pem" -k "$keychain" -T /usr/bin/codesign >/dev/null
security import "$work/cert.pem" -k "$keychain" >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
sha=$(security find-certificate -c "$name" -Z "$keychain" | awk '/^SHA-1 hash:/ { print tolower($3) }')

edkey() {
  swift -e '
import CryptoKit
import Foundation
let key = Curve25519.Signing.PrivateKey()
try! Data(key.rawRepresentation.base64EncodedString().utf8).write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
print(key.publicKey.rawRepresentation.base64EncodedString())' "$1"
}
public=$(edkey "$work/ed.key")
edkey "$work/other.key" >/dev/null

corrupt() {
  local byte
  byte=$(dd if="$1" bs=1 skip=1000 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
  if [ "$byte" = 78 ]; then printf y; else printf x; fi | dd of="$1" bs=1 seek=1000 conv=notrunc 2>/dev/null
}

sign() {
  security unlock-keychain -p "$password" "$keychain"
  codesign -f -s "$name" --keychain "$keychain" "$app" 2>/dev/null
}

package() {
  ROKAN_ED_KEY_FILE=${key:-$work/ed.key} ROKAN_DERIVED_DATA=$dd "$scripts/package.sh" --skip-build "$app" "$@"
}

mkdir -p "$work/site"
printf 'rkr_%s' "$(openssl rand -base64 32 | tr '+/' '-_' | tr -d '=')" > "$work/token"
python3 -I -u -c '
from http.server import HTTPServer, SimpleHTTPRequestHandler
from pathlib import Path
import sys

work = Path(sys.argv[1])
class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *args):
        super().__init__(*args, directory=str(work / "site"))

    def do_GET(self):
        if self.path.startswith("/api/") and self.headers.get("Authorization") != "Bearer " + (work / "token").read_text():
            self.send_error(404)
            return
        super().do_GET()

    def do_PUT(self):
        self.send_response(204)
        self.end_headers()

server = HTTPServer(("127.0.0.1", 0), Handler)
print(server.server_port)
server.serve_forever()
' "$work" > "$work/server.log" 2>&1 &
server=$!
port=
for _ in $(seq 50); do
  port=$(sed -nE '/^[0-9]+$/p' "$work/server.log")
  [ -z "$port" ] || break
  sleep 0.2
done
if [ -z "$port" ]; then
  cat "$work/server.log" >&2
  echo "FAIL: the loopback server did not start" >&2
  exit 1
fi
prefix=http://127.0.0.1:$port
export ROKAN_RELEASE_API=$prefix

ditto "$debug" "$app"
/usr/libexec/PlistBuddy -c "Set :SUFeedURL $prefix/appcast.xml" -c "Set :SUPublicEDKey $public" "$plist"
mkdir -p "$notes"
printf '# 测试版\n\n- 中文 & <标记>\n- 第二条\n' > "$notes/0.0.0.zh-Hans.md"
printf '# Test build\n\n- English & <tags>\n- Second\n' > "$notes/0.0.0.en.md"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion 0.0.0" -c "Set :CFBundleShortVersionString 0.0.0" "$plist"
sign
if package "$work/zero" "$prefix" > /dev/null 2>&1 || [ -e "$work/zero/0.0.0" ]; then
  fail "package.sh packaged version 0.0.0"
fi
for language in zh-Hans en; do
  mv "$notes/0.0.0.$language.md" "$notes/$version.$language.md"
done
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $version" -c "Set :CFBundleShortVersionString $version" "$plist"
sign

mv "$notes/$version.en.md" "$work/en.md"
if package "$work/no-notes" "$prefix" > /dev/null 2>&1; then
  fail "package.sh packaged an app without the English release notes"
fi
mv "$work/en.md" "$notes/$version.en.md"
if key=$work/other.key package "$work/other-key" "$prefix" > /dev/null 2>&1; then
  fail "package.sh signed with a key whose public key is not SUPublicEDKey"
fi
if package "$work/other-feed" "http://127.0.0.1:1" > /dev/null 2>&1; then
  fail "package.sh packaged for a prefix whose appcast is not SUFeedURL"
fi
/usr/libexec/PlistBuddy -c "Set :SUFeedURL https://dl.rokan.dev/appcast.xml" "$plist"
if package "$work/https" "https://dl.rokan.dev" > /dev/null 2>&1 || [ -e "$work/https" ]; then
  fail "package.sh --skip-build packaged for an HTTPS prefix"
fi
/usr/libexec/PlistBuddy -c "Set :SUFeedURL $prefix/appcast.xml" -c "Set :CFBundleVersion 0.1.1-beta.1" "$plist"
for language in zh-Hans en; do
  cp "$notes/$version.$language.md" "$notes/0.1.1-beta.1.$language.md"
done
if package "$work/beta" "$prefix" > /dev/null 2>&1 || [ -e "$work/beta" ]; then
  fail "package.sh packaged version 0.1.1-beta.1"
fi
rm "$notes/0.1.1-beta.1.zh-Hans.md" "$notes/0.1.1-beta.1.en.md"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $version" "$plist"
sign
if [ "${GITHUB_ACTIONS:-}" = true ]; then
  if env -u ROKAN_SIGN_IDENTITY -u ROKAN_SIGN_KEYCHAIN ROKAN_ED_KEY_FILE="$work/ed.key" "$scripts/package.sh" "$work/bad" \
    https://dl.rokan.dev > /dev/null 2> "$work/bad.log" || ! grep -qF "usage:" "$work/bad.log"; then
    fail "package.sh did not refuse a release prefix before building"
  fi
fi
if ROKAN_ED_KEY_FILE=$work/ed.key ROKAN_DERIVED_DATA=$work/none "$scripts/package.sh" --skip-build "$app" "$work/half" "$prefix" \
  > /dev/null 2>&1 || [ ! -s "$work/half/$version/Rokan-$version.pkg" ] || [ ! -s "$work/half/$version/Rokan-$version.zip" ]; then
  fail "a signing failure must preserve the completed pkg and zip"
fi

if ! ROKAN_RELEASE_TOKEN_FILE=$work/token package "$out" "$prefix" > "$work/package.log" 2>&1; then
  cat "$work/package.log" >&2
  echo "FAIL: package.sh did not finish" >&2
  exit 1
fi
zip=$out/$version/Rokan-$version.zip
pkg=$out/$version/Rokan-$version.pkg
appcast=$out/appcast.xml
for file in "$appcast" "$out/install.sh" "$zip" "$pkg"; do
  if [ ! -f "$file" ]; then
    fail "$file is missing"
  elif ! grep -qF "$(shasum -a 256 "$file" | cut -d ' ' -f 1)" "$work/package.log"; then
    fail "package.sh did not print the SHA-256 of $file"
  fi
done

if ! grep -qF "curl -fsSL $prefix/install.sh | sh" "$out/install.sh"; then
  fail "install.sh does not show the loopback install command"
fi
if grep -qF '/api/' "$work/server.log"; then
  fail "packaging used the release API with inherited credentials"
fi
if ! jq -se --arg file "${pkg##*/}" --arg url "$prefix/$version/${pkg##*/}" \
  --argjson size "$(stat -f %z "$pkg")" --arg sha256 "$(shasum -a 256 "$pkg" | cut -d ' ' -f 1)" \
  --rawfile appcast "$appcast" --rawfile notices "$out/notices.txt" \
  '. == [{$file, $url, $size, $sha256, $appcast, $notices}]' "$out/artifact.json" > /dev/null; then
  fail "expected artifact.json to contain only pkg metadata, the signed appcast and the component list"
fi
mkdir -p "$work/apple/scripts"
cp "$scripts/package.sh" "$work/apple/scripts/package.sh"
for list in '' 'russh 1.0' 'Sparkle 1.0'; do
  printf '#!/bin/sh\necho "%s"\n' "$list" > "$work/apple/scripts/acknowledgments.py"
  chmod +x "$work/apple/scripts/acknowledgments.py"
  if scripts=$work/apple/scripts package "$work/list $list" "$prefix" > /dev/null 2> "$work/list.log" ||
    ! grep -qF "notices.txt lacks" "$work/list.log" || [ -e "$work/list $list/artifact.json" ]; then
    fail "package.sh accepted the component list '$list'"
  fi
done

fetch=$work/apple/scripts/fetch-release-notes.sh
response=$work/site/api/admin/releases/macos/$version/notes
fetched=$work/target/release-notes
mkdir -p "$(dirname "$fetch")" "$(dirname "$response")"
cp "$scripts/fetch-release-notes.sh" "$fetch"
if "$fetch" "$version" < "$work/token" > /dev/null 2>&1; then
  fail "fetch accepted a missing draft"
fi
jq -n --arg version "$version" '{$version, notes_zh: "Draft", notes_en: ""}' > "$response"
if "$fetch" "$version" < "$work/token" > /dev/null 2>&1 || [ -e "$fetched/$version.zh-Hans.md" ]; then
  fail "fetch accepted incomplete notes or installed only one language"
fi
jq -n --arg version "$version" --rawfile notes_zh "$notes/$version.zh-Hans.md" --rawfile notes_en "$notes/$version.en.md" \
  '{$version, $notes_zh, $notes_en}' > "$response"
ROKAN_RELEASE_TOKEN_FILE=$work/token "$fetch" "$version"
for language in zh-Hans en; do
  cmp "$notes/$version.$language.md" "$fetched/$version.$language.md"
done
"$fetch" "$version" < "$work/token"

xpath() {
  xmllint --xpath "$1" "$appcast"
}
if ! xmllint --noout "$appcast"; then
  fail "appcast.xml is not well-formed XML"
fi
if ! "$sign_update" --verify --ed-key-file "$work/ed.key" "$appcast" > /dev/null 2>&1; then
  fail "sign_update does not verify the appcast's own signature"
fi
sed 's|<title>Rokan |<title>Rokan! |' "$appcast" > "$work/changed.xml"
if cmp -s "$appcast" "$work/changed.xml" || "$sign_update" --verify --ed-key-file "$work/ed.key" "$work/changed.xml" > /dev/null 2>&1; then
  fail "sign_update verifies a changed appcast, the check is not working"
fi
item='/rss/channel/item'
signature=$(xpath "string($item/enclosure/@*[local-name()='edSignature'])")
if ! "$sign_update" --verify --ed-key-file "$work/ed.key" "$zip" "$signature" > /dev/null 2>&1; then
  fail "sign_update does not verify the zip against the appcast's signature"
fi
cp "$zip" "$work/changed.zip"
corrupt "$work/changed.zip"
if "$sign_update" --verify --ed-key-file "$work/ed.key" "$work/changed.zip" "$signature" > /dev/null 2>&1; then
  fail "sign_update verifies a changed zip, the check is not working"
fi
expect() {
  local actual
  actual=$(xpath "$1")
  if [ "$actual" != "$2" ]; then
    fail "appcast $1 is '$actual', expected '$2'"
  fi
}
expect "count($item)" 1
expect "string($item/*[local-name()='version'])" "$version"
expect "string($item/*[local-name()='minimumSystemVersion'])" 14.0
expect "string($item/enclosure/@url)" "$prefix/$version/Rokan-$version.zip"
expect "string($item/enclosure/@length)" "$(stat -f %z "$zip")"
expect "count($item/description)" 2
for language in zh-Hans en; do
  description="$item/description[@xml:lang='$language']"
  expect "string($description/@*[local-name()='format'])" markdown
  expect "string($description)" "$(cat "$notes/$version.$language.md")"
done
pkgutil --expand-full "$pkg" "$work/pkg"
if ! codesign --verify --deep --strict "$work/pkg/Payload/Applications/Rokan.app" 2> /dev/null; then
  fail "the pkg does not install a validly signed Rokan.app into /Applications"
fi
if ! grep -q 'relocatable="false"' "$work/pkg/PackageInfo"; then
  fail "the pkg is relocatable"
fi

cp -R "$out/." "$work/site/"
mkdir -p "$work/bin" "$work/failmv" "$work/tmp" "$work/home" "$work/Applications"
cat > "$work/bin/pgrep" <<'SH'
#!/bin/sh
if [ -n "${LATE:-}" ] && ls -d "$LATE"/.Rokan.* > /dev/null 2>&1; then exit 0; fi
exit "${PGREP_STATUS:-1}"
SH
cat > "$work/failmv/mv" <<'SH'
#!/bin/sh
case "$1" in */.Rokan.*/Rokan.app) exit 1 ;; esac
exec /bin/mv "$@"
SH
chmod +x "$work/bin/pgrep" "$work/failmv/mv"
sed "s|^target=/Applications\$|target=$work/Applications|" "$out/install.sh" > "$work/install.sh"
if ! grep -qx "target=$work/Applications" "$work/install.sh"; then
  echo "FAIL: install.sh has no line target=/Applications to redirect; running it would replace the installed app" >&2
  exit 1
fi
installer() {
  PATH=$work/bin:$PATH HOME=$work/home TMPDIR=$work/tmp /bin/dash "$work/install.sh" "$@"
}
leftovers() {
  local left
  left=$(find "$work/tmp" "$work/Applications" "$work/home" -mindepth 1 -maxdepth 1)
  if [ -n "$left" ]; then
    fail "$1 left files behind: $left"
  fi
}
if PGREP_STATUS=0 installer > /dev/null 2>&1; then
  fail "install.sh installed while Rokan was running"
fi
leftovers "the refused install"
served=$work/site/$version/Rokan-$version.zip
cp "$served" "$work/original.zip"
corrupt "$served"
if installer > /dev/null 2>&1; then
  fail "install.sh installed a corrupted download"
fi
leftovers "the corrupted download"
cp "$work/original.zip" "$served"

installed() {
  local requirement
  if [ ! -d "$1" ]; then
    fail "$1 was not installed"
    return
  fi
  if ! codesign --verify --strict "$1"; then
    fail "$1 does not pass codesign --verify --strict"
  fi
  requirement=$(codesign -d -r- "$1" 2>/dev/null)
  case "$requirement" in
    *"certificate leaf = H\"$sha\""*) ;;
    *) fail "$1 lost the designated requirement pinned to the certificate: $requirement" ;;
  esac
  if xattr -rl "$1" | grep -qF com.apple.quarantine; then
    fail "$1 carries com.apple.quarantine"
  fi
  if [ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$1/Contents/Info.plist")" != "$version" ]; then
    fail "$1 is not version $version"
  fi
}
only_old() {
  if [ ! -f "$work/Applications/Rokan.app/old-marker" ]; then
    fail "$1 did not keep the old app"
  fi
  if [ -n "$(find "$work/Applications" "$work/tmp" -mindepth 1 -maxdepth 1 ! -path "$work/Applications/Rokan.app")" ]; then
    fail "$1 left files behind: $(find "$work/Applications" "$work/tmp" -mindepth 1 -maxdepth 1)"
  fi
}
mkdir -p "$work/Applications/Rokan.app/Contents"
echo old > "$work/Applications/Rokan.app/old-marker"
if LATE=$work/Applications installer > /dev/null 2>&1; then
  fail "install.sh replaced the app while Rokan was running by the time of the swap"
fi
only_old "the install refused at the swap"
if PATH=$work/failmv:$PATH installer > /dev/null 2>&1; then
  fail "install.sh reported success although the new app could not be moved in"
fi
only_old "the failed swap"
if ! installer > "$work/install.log" 2>&1; then
  cat "$work/install.log" >&2
  fail "the install over the old app failed"
fi
installed "$work/Applications/Rokan.app"
if [ -e "$work/Applications/Rokan.app/old-marker" ]; then
  fail "the install kept the old app's content"
fi
if [ -n "$(find "$work/Applications" "$work/tmp" -mindepth 1 -maxdepth 1 ! -path "$work/Applications/Rokan.app")" ]; then
  fail "the install left files behind: $(find "$work/Applications" "$work/tmp" -mindepth 1 -maxdepth 1)"
fi
if ! grep -qF "$work/Applications/Rokan.app" "$work/install.log"; then
  fail "install.sh did not say where it installed"
fi
rm -rf "$work/Applications/Rokan.app"
chmod 555 "$work/Applications"
if ! installer > "$work/install.log" 2>&1; then
  cat "$work/install.log" >&2
  fail "the install with a read-only Applications folder failed"
fi
installed "$work/home/Applications/Rokan.app"
if [ -n "$(find "$work/Applications" "$work/tmp" -mindepth 1 -maxdepth 1)" ]; then
  fail "the fallback install wrote into the read-only folder or left temporary files"
fi

if [ "$status" = 0 ]; then
  echo "OK: notes fetched separately; package.sh validates, signs and packs without API requests; install.sh verifies, swaps safely and falls back to ~/Applications"
fi
exit "$status"
