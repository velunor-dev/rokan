#!/usr/bin/env bash
# Stage static Linux binaries and, on macOS, ad-hoc signed Mach-O binaries and a Windows program under target/agent.
# Both the Release bundle and e2e fixtures use these exact files.
# ring and QuickJS need a C compiler for musl: scripts/zig-cc (zig cc with its own musl headers) on every host, with
# rustup's llvm-ar because Apple ar drops ELF members, and rust-lld as the linker. The macOS targets use Xcode clang.
# zig is a build prerequisite: the script stops at the start when it is missing or older than zig_version, the version
# the agents were built and measured with (cargo does not rebuild C code when only the zig on PATH changes).
# MinGW builds the Windows agent and its resources (crates/agent/build.rs). Without --no-insert-timestamp every link would
# give other bytes, and the app decides by their hash whether to update. The program may import no DLL of MinGW's own.
# Check each macOS and Windows agent for QuickJS and the tunnel process in its dependency tree and bytes (the agent
# profile strips symbols, so nm would show nothing). The Windows agent also goes without the plugin core and TLS. The byte check looks for a marker of each (any case): "quickjs", which QuickJS and
# rquickjs leave in the binary, and "rokan-tunnel/1", the tunnel's protocol name. Each Linux agent must contain both, so
# a marker that an upgrade removes fails the build instead of blinding the check. A failed search is a failure, never a
# pass.
# e2e.sh sources this script so the benchmark fixture uses the same toolchain; sourced with --env it only sets that
# environment and builds nothing (scripts/plugin-linux-tests.sh).
# The binaries match single-target builds byte for byte.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER-rust-lld}"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER-rust-lld}"
llvm_ar="$(rustc --print sysroot)/lib/rustlib/$(rustc --print host-tuple)/bin/llvm-ar"
zig_cc=$PWD/scripts/zig-cc
export CC_x86_64_unknown_linux_musl="${CC_x86_64_unknown_linux_musl-$zig_cc}"
export CC_aarch64_unknown_linux_musl="${CC_aarch64_unknown_linux_musl-$zig_cc}"
export AR_x86_64_unknown_linux_musl="${AR_x86_64_unknown_linux_musl-$llvm_ar}"
export AR_aarch64_unknown_linux_musl="${AR_aarch64_unknown_linux_musl-$llvm_ar}"
zig_version=0.17.1
if [[ $CC_x86_64_unknown_linux_musl == "$zig_cc" || $CC_aarch64_unknown_linux_musl == "$zig_cc" ]]; then
    zig=$(zig version 2>/dev/null) || zig=
    if [[ -z $zig || $(printf '%s\n' "$zig_version" "$zig" | sort -V | head -n 1) != "$zig_version" ]]; then
        echo "build-agent.sh: the musl agents need zig $zig_version or later as their C compiler, found ${zig:-none}" >&2
        exit 1
    fi
fi
linux=(x86_64-unknown-linux-musl:x86-64 aarch64-unknown-linux-musl:aarch64)
mac=()
windows=()
if [[ "$OSTYPE" == darwin* ]]; then
    mac=(x86_64-apple-darwin:x86_64 aarch64-apple-darwin:arm64)
    clang="$(xcrun --find clang)"
    export CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER="$clang" CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="$clang"
    export CC_x86_64_apple_darwin="$clang" CC_aarch64_apple_darwin="$clang"
    windows=(x86_64-pc-windows-gnu:x86-64)
    export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-Wl,--no-insert-timestamp"
fi
if [[ ${1-} == --env ]]; then
    return 0
fi
if (( ${#windows[@]} )) && ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
    echo "build-agent.sh: the Windows agent needs MinGW (x86_64-w64-mingw32-gcc)" >&2
    exit 1
fi

out="${CARGO_TARGET_DIR:-target}/agent"
mkdir -p "$out"
markers=(quickjs rokan-tunnel/1)
# contains <marker> <binary>: whether the binary contains the marker.
contains() {
    local status=0
    LC_ALL=C grep -qai "$1" "$2" || status=$?
    if (( status > 1 )); then
        echo "searching $2 for $1 failed ($status)" >&2
        exit 1
    fi
    return "$status"
}

# without <system> <target> <binary> <crates>: fails when one of the crates or a marker is in the agent.
without() {
    local tree marker
    tree=$(cargo tree -p rokan-agent --target "$2" -e normal --prefix none)
    if grep -E "^($4) " <<<"$tree"; then
        echo "a dependency it goes without reached the $1 agent ($2)" >&2
        exit 1
    fi
    for marker in "${markers[@]}"; do
        if contains "$marker" "$3"; then
            echo "$marker reached the $1 agent ($2)" >&2
            exit 1
        fi
    done
}

build() {
    local pair target_args=()
    for pair in "$@"; do target_args+=(--target "${pair%%:*}"); done
    cargo build -p rokan-agent --profile agent "${target_args[@]}"
}
build "${linux[@]}"
if (( ${#mac[@]} )); then build "${mac[@]}"; fi
if (( ${#windows[@]} )); then build "${windows[@]}"; fi
for pair in "${linux[@]}" ${mac[@]+"${mac[@]}"} ${windows[@]+"${windows[@]}"}; do
    target=${pair%%:*}
    arch=${pair#*:}
    suffix=
    if [[ $target == *-windows-* ]]; then suffix=.exe; fi
    binary="${CARGO_TARGET_DIR:-target}/$target/agent/rokan-agent$suffix"
    kind=$(file -b "$binary")
    case "$target:$kind" in
        *-linux-musl:ELF*"$arch"*"statically linked"* | *-linux-musl:ELF*"$arch"*"static-pie linked"*)
            system=linux
            for marker in "${markers[@]}"; do
                if ! contains "$marker" "$binary"; then
                    echo "the marker $marker is missing from the Linux agent ($target); update it in build-agent.sh" >&2
                    exit 1
                fi
            done
            ;;
        *-apple-darwin:Mach-O*"executable $arch"*)
            system=darwin
            codesign -s - --force "$binary"
            codesign -v "$binary"
            without macOS "$target" "$binary" 'rquickjs(-sys)?|quinn|rokan-tunnel'
            ;;
        *-windows-gnu:"PE32+"*"$arch"*)
            system=windows
            without Windows "$target" "$binary" 'rquickjs(-sys)?|quinn|rokan-tunnel|rokan-plugin-core|rustls|ring'
            imports=$(x86_64-w64-mingw32-objdump -p "$binary" | sed -n 's/^[[:space:]]*DLL Name: //p')
            if [[ -z $imports ]] || grep -i '^lib' <<<"$imports"; then
                echo "the Windows agent ($target) must import system DLLs only" >&2
                exit 1
            fi
            ;;
        *)
            echo "unexpected binary for $target: $kind" >&2
            exit 1
            ;;
    esac
    agent="$out/rokan-agent-$system-${target%%-*}$suffix"
    install -m 755 "$binary" "$agent"
    echo "$agent: $(wc -c < "$agent" | tr -d ' ') bytes"
done
