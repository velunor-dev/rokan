KEY='@ROKAN_KEY@'
MARK=ROKAN-DEPLOY
mkdir -p "$d" || fail
acquire
if [ -e "$f" ]; then
    grep -qF -- "${KEY% *}" "$f"
    found=$?
    [ "$found" -le 1 ] || fail
else
    found=1
fi
if [ "$found" -eq 0 ]; then
    result=present
else
    if [ -s "$f" ]; then
        last=$(tail -c 1 "$f") || fail
        if [ -n "$last" ]; then
            printf '\n' >> "$f" || fail
        fi
    fi
    printf '%s\n' "$KEY" >> "$f" || fail
    result=written
fi
if command -v restorecon >/dev/null 2>&1; then
    restorecon "$d" "$f" || fail
fi
release
echo "$MARK $result"
