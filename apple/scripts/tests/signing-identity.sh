#!/bin/bash
# Tests release identity continuity, backup restoration and Sparkle signatures with throwaway keys.
# Use temporary keychains and restore the search list if changed. Disable interaction in the probe so
# a lost ACL match fails instead of prompting. The ad-hoc control must lose access across distinct builds.
# Resolve Sparkle in derived data first to supply sign_update.
set -euo pipefail
scripts=$(cd "$(dirname "$0")/.." && pwd)
sign_update=${ROKAN_DERIVED_DATA:-$HOME/Library/Developer/Xcode/DerivedData/Rokan}/SourcePackages/artifacts/sparkle/Sparkle/bin/sign_update
if [ ! -x "$sign_update" ]; then
  echo "FAIL: $sign_update is missing; run apple/scripts/gen.sh and resolve packages into that derived data" >&2
  exit 1
fi
work=$(mktemp -d)
searchlist=$(security list-keychains -d user)
cleanup() {
  if [ "$(security list-keychains -d user)" != "$searchlist" ]; then
    eval "security list-keychains -d user -s $searchlist"
  fi
  rm -rf "$work"
}
trap cleanup EXIT
status=0
fail() {
  echo "FAIL: $*" >&2
  status=1
}
name="Rokan Release"
keychain=$work/release.keychain-db
out=$work/out

identity() {
  security find-identity -p codesigning "$1" | awk -v name="\"$name\"" '$0 ~ name { print tolower($2); exit }'
}

if ! ROKAN_SIGN_KEYCHAIN=$keychain expect -f - "$scripts/release-identity.sh" "$out" > "$work/identity.log" <<'EXPECT'; then
  set timeout 120
  spawn {*}$argv
  foreach prompt {"Enter Export Password:" "Verifying - Enter Export Password:" "password for new keychain:"
                  "retype password for new keychain:" "password to unlock"} {
    expect {
      $prompt { send "throwaway\r" }
      timeout { exit 2 }
      eof { exit 3 }
    }
  }
  expect eof
  exit [lindex [wait] 3]
EXPECT
  cat "$work/identity.log" >&2
  echo "FAIL: release-identity.sh did not finish" >&2
  exit 1
fi
sha=$(identity "$keychain")
if [ -z "$sha" ]; then
  fail "$keychain holds no code signing identity \"$name\""
fi
if ! security find-certificate -c "$name" -p "$keychain" | openssl x509 -noout -checkend $((3649 * 86400)) >/dev/null; then
  fail "the certificate expires within ten years"
fi
security create-keychain -p throwaway "$work/restore.keychain-db"
security import "$out/rokan-release.p12" -k "$work/restore.keychain-db" -P throwaway >/dev/null
if [ "$(identity "$work/restore.keychain-db")" != "$sha" ]; then
  fail "the .p12 backup does not restore identity $sha"
fi

public=$(sed -n 's/^SUPublicEDKey: //p' "$work/identity.log" | tr -d '\r')
printf 'update' > "$work/payload"
signature=$("$sign_update" -p --ed-key-file "$out/sparkle-ed25519.key" "$work/payload")
verify='
import CryptoKit
import Foundation
let key = try! Curve25519.Signing.PublicKey(rawRepresentation: Data(base64Encoded: CommandLine.arguments[1])!)
let data = try! Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[3]))
exit(key.isValidSignature(Data(base64Encoded: CommandLine.arguments[2])!, for: data) ? 0 : 1)'
if ! swift -e "$verify" "$public" "$signature" "$work/payload"; then
  fail "the printed public key does not verify sign_update's signature"
fi
printf 'updatE' > "$work/payload"
if swift -e "$verify" "$public" "$signature" "$work/payload"; then
  fail "the public key accepts a changed file, the verification is not working"
fi

if "$scripts/release-identity.sh" "$out" < /dev/null > /dev/null 2>&1 \
  || ROKAN_SIGN_KEYCHAIN=$work/other.keychain-db "$scripts/release-identity.sh" "$out" < /dev/null > /dev/null 2>&1; then
  fail "a second run did not refuse"
fi
if [ "$(identity "$keychain")" != "$sha" ] || [ -e "$work/other.keychain-db" ]; then
  fail "a refused run changed a keychain"
fi

cat > "$work/probe.c" <<'C'
#include <Security/Security.h>
#include <stdio.h>
#include <string.h>
int main(int argc, char **argv) {
  SecKeychainRef keychain;
  OSStatus status = SecKeychainSetUserInteractionAllowed(false);
  if (status == 0) status = SecKeychainOpen(argv[2], &keychain);
  if (status == 0 && strcmp(argv[1], "add") == 0) {
    status = SecKeychainAddGenericPassword(keychain, 5, "rokan", 5, BUILD, 6, "secret", NULL);
  } else if (status == 0) {
    UInt32 length;
    void *data;
    status = SecKeychainFindGenericPassword(keychain, 5, "rokan", 0, NULL, &length, &data, NULL);
    if (status == 0) status = length == 6 && memcmp(data, "secret", 6) == 0 ? 0 : -1;
  }
  printf("%s %s: %d\n", BUILD, argv[1], (int)status);
  return status != 0;
}
C
for build in first second; do
  clang -Wno-deprecated-declarations -DBUILD="\"$build\"" -framework Security -o "$work/$build" "$work/probe.c"
done

probe() {
  local build
  for build in first second; do
    codesign -f -s "$1" --keychain "$keychain" -i dev.rokan.signing-probe "$work/$build" 2>/dev/null
  done
  security create-keychain -p throwaway "$2"
  "$work/first" add "$2" >&2
  "$work/second" read "$2" >&2 && echo second-read || echo second-denied
  "$work/first" read "$2" >&2 && echo first-read || echo first-denied
}

result=$(probe "$name" "$work/identity-items.keychain-db")
first=$(codesign -d -r- "$work/first" 2>/dev/null)
second=$(codesign -d -r- "$work/second" 2>/dev/null)
if cmp -s "$work/first" "$work/second"; then
  fail "the two builds are identical"
fi
if [ "$first" != "$second" ]; then
  fail "the designated requirement changed between builds: $first / $second"
fi
case "$first" in
  *"certificate leaf = H\"$sha\""*) ;;
  *) fail "the designated requirement is not pinned to the certificate: $first" ;;
esac
if [ "$result" != $'second-read\nfirst-read' ]; then
  fail "with the release identity the second build could not read the first build's item: $result"
fi
result=$(probe - "$work/adhoc-items.keychain-db")
if [ "$result" != $'second-denied\nfirst-read' ]; then
  fail "ad-hoc signed, the second build was not refused (or the first could not read): $result"
fi

if [ "$status" = 0 ]; then
  echo "OK: release-identity.sh creates a ten-year identity, a restorable backup and a Sparkle key; builds signed with it keep keychain access, ad-hoc builds lose it"
fi
exit "$status"
