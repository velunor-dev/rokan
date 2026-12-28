# Sourced by scripts/check.sh, apple/scripts/check.sh and desktop/scripts/check.sh: step names, selection, wall times,
# the closing summary and no_match.
# ROKAN_CHECK_ONLY holds the selected names, space separated. ROKAN_CHECK_TIMES names a file of
# "<name> <seconds> <status>" lines. A gate creates both itself and ignores them in its environment; only the Apple
# gate inherits them, and only when ROKAN_CHECK_PARENT is the pid of the process that started it (scripts/check.sh
# running it as a step).
# The gate that created the file prints the table and a summary when it exits, failures included. The last line is
# FULL when the default selection ran every step, otherwise PARTIAL with what selected the steps, what ran, what
# failed and what was skipped (steps this system cannot run, steps_unavailable, included). A selected step that did
# not run turns a passing exit into a failure.
# Every timed step must be listed here so a selection can reject an unknown name before anything runs.
# build-agent is in both lists: the macOS gate builds the agents again, but alone it does not start that gate, so
# scripts/check.sh passes mac_stages as nested names, which count as selected only when the macOS gate runs.
# In an EXIT trap a bare return gives the status from before the trap since Bash 4.4, so selected names its status.
# Bash 3.2 has no associative arrays, so name lists are space-separated strings.
rust_steps="script-tests vendor engine-isolation code-rules list-separator acknowledgments fmt workspace-clippy windows-agent-clippy workspace-tests plugin-contract app-clippy swift-clippy app-tests app-check ffi-layout build-agent cargo-deny cargo-audit"
mac_stages="check-labels ui-literals motion-policy sf-symbols shared-format focus-ring clipboard-writes generate perf-build build cross-check build-agent packaging package-tests hosted-tests smoke"
desktop_steps="desktop windows-clippy"

has() {
  local item
  for item in $1; do [[ $item == "$2" ]] && return 0; done
  return 1
}

no_match() {
  (( $1 == 1 )) && return 0
  echo "${0##*/}: a search failed (status $1)" >&2
  exit 2
}

# steps_init <default steps> <steps run only when named> <nested steps, all in the default> [inherit]
steps_init() {
  if [[ ${4:-} == inherit && -n ${ROKAN_CHECK_TIMES:-} && ${ROKAN_CHECK_PARENT:-} == "$PPID" ]]; then return 0; fi
  ROKAN_CHECK_ONLY="$1 $3"
  steps_direct="$1 $2"
  steps_nested=$3
  steps_selectable="$1 $2 $3"
  steps_unavailable=
  steps_source=
  ROKAN_CHECK_TIMES=$(mktemp "${TMPDIR:-/tmp}/rokan-check.XXXXXX")
  ROKAN_CHECK_PARENT=$$
  export ROKAN_CHECK_ONLY ROKAN_CHECK_TIMES ROKAN_CHECK_PARENT
  trap steps_summary EXIT
}

steps_select() {
  local name
  if [[ -n $steps_source ]]; then
    echo "pick steps with a single --only or --since, got $steps_source and $1" >&2
    exit 2
  fi
  for name in $2; do
    if has "$mac_stages" "$name" && ! has "$steps_selectable" "$name"; then
      echo "step $name needs macOS ($1)" >&2
      exit 2
    fi
  done
  steps_source=$1
  ROKAN_CHECK_ONLY=$2
}

steps_only() {
  local name names=()
  if ! [[ $1 =~ ^[a-z][a-z-]*(,[a-z][a-z-]*)*$ ]]; then
    printf -- '--only takes step names joined by commas, got "%s"\nvalid steps: %s\n' "$1" "$steps_selectable" >&2
    exit 2
  fi
  IFS=, read -ra names <<<"$1"
  for name in "${names[@]}"; do
    if ! has "$steps_selectable $mac_stages" "$name"; then
      printf 'unknown step: "%s"\nvalid steps: %s\n' "$name" "$steps_selectable" >&2
      exit 2
    fi
  done
  steps_select "--only $1" "${names[*]}"
}

selected() {
  local name
  if [[ $1 != macOS ]]; then has "$ROKAN_CHECK_ONLY" "$1"; return $?; fi
  for name in ${mac_stages/ build-agent/}; do
    if has "$ROKAN_CHECK_ONLY" "$name"; then return 0; fi
  done
  return 1
}

timed() {
  local name=$1 start=$SECONDS status=0 note=
  shift
  has "$rust_steps $mac_stages $desktop_steps macOS" "$name" || { echo "steps.sh: list step $name" >&2; exit 2; }
  selected "$name" || return 0
  "$@" || status=$?
  (( status == 0 )) || note=", failed ($status)"
  echo "== $name: $((SECONDS - start))s$note"
  echo "$name $((SECONDS - start)) $status" >>"$ROKAN_CHECK_TIMES"
  return "$status"
}

steps_expected() {
  local name nested=
  if selected macOS; then nested=$steps_nested; fi
  for name in $steps_direct $nested; do
    if selected "$name"; then echo "$name"; fi
  done
}

steps_summary() {
  local status=$? name seconds result ran= failed= count=0 missing skipped=
  missing=" $(steps_expected | tr '\n' ' ')"
  if [[ -s $ROKAN_CHECK_TIMES ]]; then printf '\nStep times:\n'; fi
  while read -r name seconds result; do
    if (( result )); then result="failed ($result)"; else result=ok; fi
    printf '  %-20s %5ss  %s\n' "$name" "$seconds" "$result"
    [[ $name == macOS ]] && continue
    [[ $result == ok ]] || failed+=" $name"
    ran+=" $name"
    count=$((count + 1))
    missing=${missing/ $name / }
  done <"$ROKAN_CHECK_TIMES"
  rm -f "$ROKAN_CHECK_TIMES"
  printf '  %-20s %5ss\n' total "$SECONDS"
  missing=$(echo $missing)
  for name in $steps_selectable $steps_unavailable; do has "$ran $missing $skipped" "$name" || skipped+=" $name"; done
  if [[ -z $steps_source && -z $missing ]]; then
    echo "FULL: all $count steps ran${failed:+; failed:$failed}"
  else
    echo "PARTIAL (${steps_source:-default selection}): ran${ran:- nothing}${failed:+; failed:$failed}${missing:+; selected but not run: $missing}; skipped${skipped:- nothing}"
  fi
  if [[ -n $missing ]] && (( status == 0 )); then
    echo "Selected steps did not run: $missing" >&2
    exit 1
  fi
}
