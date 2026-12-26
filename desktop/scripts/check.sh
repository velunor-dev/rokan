#!/usr/bin/env bash
# Most desktop tests wait on the mock agent's real-time ticks rather than the CPU, so twice the default
# thread count halves the wall time.
# Ratchets count hand-written copies of logic that lives in desktop/src/ui or desktop/src/lock, outside ui/ and
# terminal/ unless a rule names the directories it skips; a limit may only go down, so lower it when a count drops.
# A grep that fails, rather than finding nothing, stops the check (no_match, scripts/steps.sh). Clippy and the tests
# cover the whole workspace, the rokan-setup installer included. ROKAN_CHECK_SKIP_UI=1 leaves the tests out.
# The format guards are tripwires checked against their own samples first.
# shortcut: the format guards read one line at a time, so a value lowercased in one statement and searched in the next,
# or a clock whose hour and minute rustfmt puts on separate lines, passes; move to a lint if such copies come back.
set -euo pipefail
cd "$(dirname "$0")/../.."
. scripts/steps.sh

ratchet() {
    local hits count=0 skip=(ui terminal)
    (($# > 3)) && skip=("${@:4}")
    hits=$(grep -rnE --include='*.rs' "${skip[@]/#/--exclude-dir=}" "$2" desktop/src) || no_match $?
    [[ -z $hits ]] || count=$(wc -l <<<"$hits")
    if ((count > $3)); then
        printf '%s (limit %s):\n%s\n' "$1" "$3" "$hits"
        exit 1
    fi
}

forbid() {
    local hits
    hits=$(grep -rn --include='*.rs' "${@:3}" desktop/src) || no_match $?
    if [[ -n $2 ]]; then hits=$(grep -Ev "$2" <<<"$hits") || no_match $?; fi
    if [[ -n $hits ]]; then
        printf '%s\n' "$hits"
        echo "$1" >&2
        exit 1
    fi
}
ratchet "move list selection with ui::arrows" '"(up|down)"\)? *(=>|\||if )' 9
ratchet "mark selected rows with ui::selectable" 'aria_selected' 1
ratchet "open context menus with ui::context_area" 'MouseButton::Right' 1
ratchet "build disclosure headers with ui::disclosure, which sets the caret and aria_expanded" 'CaretRight' 4 ui
ratchet "fade hover fills in through ui::hover_fill or ui::selectable instead of a .hover style" '\.hover\(' 13 ui
ratchet "take the primary modifier from Modifiers::secondary and copy through the Copy action" '(modifiers|mods)\.control\b' 1
ratchet "render failures and warnings through ui::error_text or ui::warning_text, which expose them as alerts" 'TextAlert' 28
ratchet "render failures through ui::error_text, which exposes them as alerts; StatusAlert elsewhere is a status colour" 'StatusAlert' 16
ratchet "write an awaited result to a page's error line through lock::report, which keeps a newer failure" \
    '\.err\(\)\.map\(\|e\| e\.to_string\(\)\)' 21 ui
ratchet "put a dialog on the window's stack through sheet::ask, present or push, which own its exit and what ends it, instead of drawing it in its page" '\.on_exit\(' 33 ui

cargo fmt --manifest-path desktop/Cargo.toml --check
forbid "Handle Enter in a field through ui::on_enter, which ignores the Enter that ends an IME composition" \
    '^desktop/src/ui/' 'PressEnter'
forbid "Render single-line fields through ui::text_input, which keeps the Enter that ends an IME composition from confirming a dialog" \
    '^desktop/src/ui/text_input.rs:' -E '[^A-Za-z_]Input::new\('
forbid "Selected text takes its colour from the base theme, which ui::style_base sets" '' 'selection_color'
forbid "Inputs in pages take the same selection colour by leaving selection out of their style" '^desktop/src/ui/' \
    -E '[^a-z_]selection: .*(color\(|input_selection|rgba?\(|hsla\()'
forbid "Take weights from ui::SEMIBOLD and ui::MEDIUM, which are bold on Windows, where YaHei has neither" \
    '^desktop/src/(ui/mod|gallery)\.rs:' -E 'FontWeight::(SEMIBOLD|MEDIUM)'
forbid "Controls keep the default arrow, as in the native app" '' 'PointingHand'
lowercase_contains='to_(ascii_)?lowercase\(\)\.contains'
named_clock='\{hour(:[^}]*)?\}[^"]*\{minute|\.hour\(\)[^;]*\.minute\(\)'
samples() {
    local sample
    for sample in "${@:2}"; do
        if grep -qE -- "$1" <<<"${sample:1}"; then [[ $sample == +* ]]; else [[ $sample == -* ]]; fi ||
            { echo "The guard $1 gets this sample wrong: ${sample:1}" >&2; exit 1; }
    done
}
samples "$lowercase_contains" '+name.to_lowercase().contains(&query)' '+name.to_ascii_lowercase().contains(q)' \
    '-TextQuery::new(&query).matches(&name)'
samples "$named_clock" '+format!("{hour:02}:{minute:02}")' '+format!("{hour}:{minute:02}")' \
    '+format!("{:02}:{:02}", at.hour(), at.minute())' '-format!("{hour} hours remaining")' \
    '-format!("{:02}:{:02}", minutes, seconds)' '-let hour = at.hour();'
forbid "Match filters and searches through rokan_app::text::TextQuery or text_matches, which fold case and diacritics as the Mac does" \
    '' -E "$lowercase_contains"
forbid "Write clock times through os::zone::day_time or rokan_app::format::display_date" \
    '^desktop/src/(ui/date_time|os/zone)\.rs:' -E "$named_clock"
manage_texts='(message|title|detail|error) *[!=]= *&?t\("manage-|[^a-z_]t\("manage-[^"]*"\) *[!=]='
samples "$manage_texts" '+if t("manage-site-applied") == result.message {' '-title: t("manage-ssh-overridden"),'
forbid "Decide by the kind the shared manage model reports, not by its translated text" '' -E "$manage_texts"
forbid "Guard async results with lock::Guard, which checks the lock epoch the UI shows" '^desktop/src/lock/' 'lock_generation'
cargo clippy --manifest-path desktop/Cargo.toml --workspace --all-targets -- -D warnings
[[ ${ROKAN_CHECK_SKIP_UI:-} == 1 ]] || cargo test --manifest-path desktop/Cargo.toml --workspace -- --test-threads=20
