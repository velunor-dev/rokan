#!/usr/bin/env bash
# Check native Swift labels and Rust UI and plugin IDs (crates/app and the desktop/ GPUI app) against both locales. Plain matching assumes
# whole-line // comments and rejects block comments, raw strings and multiline literals. Use
# system Perl for Unicode properties unavailable in macOS grep without requiring ripgrep; a newer one counts "·" (U+00B7)
# as \p{Han}. Messages named ui-shot-* are sample text, so only the component galleries and screenshot files may use them.
# An explanation (ui-tip-* or ui-*-help) belongs on both the Mac and the Windows app; crates/app counts for both and
# screenshot code (*shot.rs) for neither. An ID only one of them shows goes in one_sided with the reason beside it, as in
# "ui-tip-example: the control exists on the Mac only".
set -euo pipefail
export LC_ALL=C
root="$(cd "$(dirname "$0")/.." && pwd)"
locales="${1:-${root}/crates/app/locales}"

sources() {
    find "${root}/apple/Rokan" "${root}/apple/RokanKit/Sources/RokanKit" "${root}/apple/RokanKit/Sources/RokanViews" \
        "${root}/apple/RokanKit/Sources/RokanTerminal" -name '*.swift' -exec perl "$@" {} +
}
defined() { perl -nle 'print $1 if /^([A-Za-z][A-Za-z0-9_-]*) *=/' "$1" | sort -u; }

rust() {
    find "$@" -name '*.rs' ! -name '*tests.rs' ! -path '*/tests/*' -exec perl -0777 -ne '
        s{^#\[cfg\(test\)\]\s*(?:pub\(\w+\)\s+)?mod tests\s*\{.*}{}ms;
        s{^\s*//.*$}{}mg;
        print "$1\n" while /"((?:ui|plugin)-[A-Za-z0-9_-]+)"/g;
    ' {} +
}
swift() {
    sources -0777 -ne '
    s{^\s*//.*$}{}mg;
    print "$1\n" while /\bL\(\s*"([^"]*)"/g;
    print "$1\n" while /"(ui-[^"]*)"/g;
'
}
one_sided=(
    "ui-session-kept-help: part of the session summary over the Mac pane header, which Windows does not have"
    "ui-keep-off-help: part of the same summary"
)
shared="$(rust "${root}/crates/app/src")"
windows="$(rust "${root}/desktop/src")"
shown="$(rust "${root}/desktop/src" ! -name '*shot.rs')"
mac="$(swift)"
used="$(printf '%s\n' "${shared}" "${windows}" "${mac}" | sort -u)"
tips() { printf '%s\n' "${shared}" "$@" ${one_sided[@]+"${one_sided[@]%%:*}"} | sed -nE '/^ui-(tip-.*|.*-help)$/p' | sort -u; }
en="$(defined "${locales}/en.ftl")"
zh="$(defined "${locales}/zh-Hans.ftl")"
shots="$({
    find "${root}/crates/app/src" "${root}/desktop/src" -name '*.rs' ! -name 'gallery.rs' ! -name 'shot.rs'
    find "${root}/apple/Rokan" "${root}/apple/RokanKit/Sources" -name '*.swift' ! -name 'ComponentsGallery.swift' ! -name 'ProbeShots.swift'
} | tr '\n' '\0' | xargs -0 perl -nle 'print "$ARGV:$.: $1" while /"(ui-shot-[^"]*)"/g; close ARGV if eof')"
unsupported="$(sources -nle 'print "$ARGV:$.: $_" if m{/\*|#"|"""}; close ARGV if eof')"
cjk="$(sources -CSD -nle 'print "$ARGV:$.: $_" if /(?!\x{B7})[\p{Han}\p{Hiragana}\p{Katakana}\p{Hangul}]/; close ARGV if eof')"

problems="$(
    comm -23 <(printf '%s\n' "${used}") <(printf '%s\n' "${en}") | sed 's/^/not in en.ftl: /'
    comm -23 <(printf '%s\n' "${used}") <(printf '%s\n' "${zh}") | sed 's/^/not in zh-Hans.ftl: /'
    comm -23 <(printf '%s\n' "${en}" | sed -n '/^ui-/p') <(printf '%s\n' "${used}") | sed 's/^/unused ui- message: /'
    comm -23 <(tips "${mac}") <(tips "${shown}") | sed 's/^/tip only on the Mac: /'
    comm -13 <(tips "${mac}") <(tips "${shown}") | sed 's/^/tip only on Windows: /'
    if [ -n "${shots}" ]; then printf '%s\n' "${shots}" | sed 's/^/sample message outside the gallery and screenshots: /'; fi
    if [ -n "${unsupported}" ]; then printf '%s\n' "${unsupported}" | sed 's/^/unsupported syntax: /'; fi
    if [ -n "${cjk}" ]; then printf '%s\n' "${cjk}" | sed 's/^/CJK text: /'; fi
)"
if [ -n "${problems}" ]; then
    printf '%s\n' "${problems}"
    exit 1
fi
