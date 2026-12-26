#!/bin/bash
# Creates the release signing identity and Sparkle key. Keep output outside the repository. Automation
# must use throwaway output and a temporary ROKAN_SIGN_KEYCHAIN as in tests/signing-identity.sh.
# Keep both backups offline in two places. Losing either private key jeopardizes updates for installed copies.
# The designated requirement pins the certificate, preserving keychain access across builds. Ad-hoc signatures
# pin a changing code hash. package.sh needs the dedicated keychain unlocked and on the search list for signing.
# Let openssl and security prompt for passwords. Keep the unencrypted certificate key in temporary storage.
# Sparkle's sign_update reads a base64 Ed25519 seed by path and the app pins its public key in SUPublicEDKey.
# Use CryptoKit because generate_keys would put the private key in the login keychain.
set -euo pipefail
if [ $# != 1 ]; then
  echo "usage: $0 <output directory outside the repository>" >&2
  exit 2
fi
root=$(cd "$(dirname "$0")/../.." && pwd -P)
name="Rokan Release"
keychain=${ROKAN_SIGN_KEYCHAIN:-$HOME/Library/Keychains/rokan-release.keychain-db}
umask 077
out=$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")
case "$out/" in
  "$root"/*) echo "$out is inside the repository" >&2; exit 1 ;;
esac
for file in "$keychain" "$out/rokan-release.p12" "$out/sparkle-ed25519.key"; do
  if [ -e "$file" ]; then
    echo "$file already exists, nothing was changed" >&2
    exit 1
  fi
done
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
/usr/bin/openssl genrsa -out "$work/key.pem" 3072 2>/dev/null
/usr/bin/openssl req -new -x509 -key "$work/key.pem" -out "$work/cert.pem" -days 3650 -subj "/CN=$name" \
  -addext basicConstraints=critical,CA:false -addext keyUsage=critical,digitalSignature \
  -addext extendedKeyUsage=critical,codeSigning
echo "Password for the backup $out/rokan-release.p12:"
/usr/bin/openssl pkcs12 -export -inkey "$work/key.pem" -in "$work/cert.pem" -name "$name" -out "$out/rokan-release.p12"
echo "Password for the keychain $keychain:"
security create-keychain "$keychain"
security import "$work/key.pem" -k "$keychain" -T /usr/bin/codesign >/dev/null
security import "$work/cert.pem" -k "$keychain" >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s "$keychain" >/dev/null
public=$(swift -e '
import CryptoKit
import Foundation
let key = Curve25519.Signing.PrivateKey()
try! Data(key.rawRepresentation.base64EncodedString().utf8)
  .write(to: URL(fileURLWithPath: CommandLine.arguments[1]), options: .withoutOverwriting)
print(key.publicKey.rawRepresentation.base64EncodedString())' "$out/sparkle-ed25519.key")
sha=$(security find-certificate -c "$name" -Z "$keychain" | awk '/^SHA-1 hash:/ { print $3 }')
echo "Identity: $name ($sha) in $keychain"
echo "Backups: $out/rokan-release.p12 and $out/sparkle-ed25519.key; keep both offline"
echo "SUPublicEDKey: $public"
echo "For release builds: export ROKAN_SIGN_IDENTITY=\"$name\" ROKAN_SIGN_KEYCHAIN=\"$keychain\" ROKAN_ED_KEY_FILE=\"$out/sparkle-ed25519.key\""
