KEY='@ROKAN_KEY@'
MARK=ROKAN-REVOKE
scan() {
    LC_ALL=C awk -v k="$KEY" '{ l = $0; sub(/\r$/, "", l); if (l == k) { n++; o = p } p += length($0) + 1 } END { print n + 0, o + 0 }' "$f"
}
[ -d "$d" ] || { echo "$MARK absent"; exit 0; }
acquire
if [ ! -e "$f" ]; then
    result=absent
elif [ ! -w "$f" ]; then
    result=denied
else
    at=$(scan) || fail
    n=${at% *}
    o=${at#* }
    c=$(printf "%-${#KEY}s" '#')
    if [ "$n" -eq 0 ]; then
        result=none
    elif [ "$n" -gt 1 ]; then
        result=ambiguous
    elif [ "$(scan)" != "1 $o" ] || [ "$(dd if="$f" bs=1 skip="$o" count=${#KEY} 2>/dev/null)" != "$KEY" ]; then
        result=changed
    elif printf '%s' "$c" | dd of="$f" bs=1 seek="$o" conv=notrunc 2>/dev/null &&
        [ "$(dd if="$f" bs=1 skip="$o" count=${#KEY} 2>/dev/null)" = "$c" ]; then
        result=removed
    else
        result=error
    fi
fi
if [ "$result" = removed ] && command -v restorecon >/dev/null 2>&1; then
    restorecon "$f" || :
fi
release
echo "$MARK $result"
