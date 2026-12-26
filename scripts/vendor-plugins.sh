#!/usr/bin/env bash
# Vendor rokan-plugin-core, the plugin contract cases and the official plugin packages from the plugin repository at one
# commit.
# scripts/vendor-plugins.sh <commit> builds a new tree from core/, tests/api/, LICENSE and rustfmt.toml of that commit
# of $ROKAN_PLUGINS_REPO (default ../plugins from this repository) with its LOCK (the line "commit <hash>", then
# "<sha256>  <path>" for every other file, sorted by path) in a temporary directory under vendor/, and swaps it in for
# vendor/plugins/ only when it is complete; the old tree is removed last.
# packages/<id>-<version>.tar.gz is every plugins/*/ of that commit, packed by that commit's own rokan-plugin with its
# own Cargo.lock from a separate copy of the whole commit, outside this repository so that no .cargo/config.toml of it
# applies. The bytes depend on the commit alone: git archive runs without line ending conversion, and pack writes no
# times or owners. rokan-app embeds these files, and LOCK holds their hashes like any other file's. A package that is
# already vendored under the same name with other bytes is refused: hosts compare versions, so a change that keeps the
# version would never reach them.
# scripts/vendor-plugins.sh --check compares the files under vendor/plugins/ with LOCK and names the first difference.
# Only regular files and directories are vendored: anything else, symlinks included, is refused when vendoring and
# when checking, LOCK must be a regular file, and vendor/ and vendor/plugins/ must not be symlinks. File modes are not
# tracked: LOCK holds contents only, and nothing vendored needs the executable bit.
# Vendored files take the time of vendoring, not the commit's (tar -m): cargo rebuilds by file time, and a commit older
# than the last build would leave the previous core compiled against the new contract cases.
# Code under vendor/plugins/ is changed only by vendoring another commit, never by hand.
set -euo pipefail
cd "$(dirname "$0")/.."
vendor=vendor/plugins

refuse() {
    echo "$*" >&2
    exit 1
}

# hashes <directory>: the LOCK lines for every file in it but LOCK.
hashes() {
    local odd
    odd=$(cd "$1" && find . ! -type f ! -type d)
    odd=${odd%%$'\n'*}
    [[ -z $odd ]] || refuse "$1/${odd#./} is neither a regular file nor a directory"
    (cd "$1" && find . -type f ! -path ./LOCK -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256 | sed 's|  \./|  |')
}

if [[ -L vendor || -L $vendor ]]; then refuse "vendor/ and $vendor/ must not be symlinks"; fi
case ${1-} in
    --check)
        if [[ ! -f $vendor/LOCK || -L $vendor/LOCK ]] || ! head -n 1 "$vendor/LOCK" | grep -qE '^commit [0-9a-f]{40}$'; then
            refuse "$vendor/LOCK is missing, not a regular file or does not start with the vendored commit"
        fi
        actual=$(hashes "$vendor")
        if [[ $actual != "$(tail -n +2 "$vendor/LOCK")" ]]; then
            first=$(diff <(tail -n +2 "$vendor/LOCK") <(printf '%s\n' "$actual") | grep -m 1 '^[<>]' || true)
            refuse "$vendor/${first#*  } does not match $vendor/LOCK; vendor a commit again instead of editing it"
        fi
        ;;
    -* | '')
        echo "usage: $0 <commit> | --check" >&2
        exit 2
        ;;
    *)
        repo=${ROKAN_PLUGINS_REPO:-../plugins}
        commit=$(git -C "$repo" rev-parse --verify "$1^{commit}")
        mkdir -p vendor
        tmp=$(mktemp -d vendor/.plugins.XXXXXX)
        tree=$(mktemp -d "${TMPDIR:-/tmp}/rokan-plugins.XXXXXX")
        trap 'rm -rf "$tmp" "$tree"' EXIT
        git -C "$repo" -c core.autocrlf=false -c core.eol=lf archive "$commit" | tar -x -m -C "$tree"
        cp -R "$tree/core" "$tree/LICENSE" "$tree/rustfmt.toml" "$tmp/"
        mkdir "$tmp/tests" "$tmp/packages" "$tree/packages"
        cp -R "$tree/tests/api" "$tmp/tests/"
        target=$PWD/target/vendor-plugins
        for plugin in "$tree"/plugins/*/; do
            (cd "$tree/packages" && CARGO_TARGET_DIR=$target cargo run --quiet --locked --manifest-path "$tree/Cargo.toml" \
                -p rokan-plugin -- pack "${plugin%/}")
        done
        for package in "$tree"/packages/*; do
            name=${package##*/}
            if [[ -e $vendor/packages/$name ]] && ! cmp -s "$package" "$vendor/packages/$name"; then
                refuse "$name is already vendored with other contents; raise the version of the plugin"
            fi
            mv "$package" "$tmp/packages/"
        done
        chmod 755 "$tmp"
        lock=$(hashes "$tmp")
        printf 'commit %s\n%s\n' "$commit" "$lock" >"$tmp/LOCK"
        if [[ -e $vendor ]]; then mv "$vendor" "$tmp.old"; fi
        mv "$tmp" "$vendor"
        rm -rf "$tmp.old"
        echo "Vendored $commit into $vendor"
        ;;
esac
