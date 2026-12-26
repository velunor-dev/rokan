umask 077
fail() {
    echo "$MARK error"
    exit 1
}
stale() {
    s=$(find "$1" -prune -mtime +60s 2>/dev/null) || s=$(find "$1" -prune -mmin +1 2>/dev/null)
    [ -n "$s" ]
}
owned() {
    [ "$(ls -A "$lock")" = "$own" ] && return
    rm "$lock/$own" || fail
    return 1
}
acquire() {
    i=0
    j=0
    while :; do
        r=$(od -An -N8 -tx1 /dev/urandom 2>/dev/null | tr -d ' \n')
        [ ${#r} -eq 16 ] || fail
        case $r in *[!0-9a-f]*) fail ;; esac
        own=$$.$r
        if mkdir "$lock" 2>/dev/null; then
            : > "$lock/$own" || { rmdir "$lock"; fail; }
            owned && break
        elif [ ! -d "$lock" ]; then
            [ ! -e "$lock" ] && [ "$j" -lt 100 ] || fail
            j=$((j + 1))
            continue
        else
            t=$(ls -A "$lock" 2>/dev/null)
            if stale "$lock"; then
                if [ -n "$t" ]; then
                    mv "$lock/$t" "$lock/$own" 2>/dev/null && owned && break
                elif [ -z "$(ls -A "$lock" 2>/dev/null)" ] && stale "$lock"; then
                    rmdir "$lock" 2>/dev/null && continue
                fi
            fi
        fi
        [ "$i" -lt 5 ] || fail
        i=$((i + 1))
        sleep 1
    done
    trap 'rm "$lock/$own" && rmdir "$lock"' EXIT
    trap 'fail' HUP INT TERM
}
release() {
    trap '' HUP INT TERM
    trap - EXIT
    rm "$lock/$own" && rmdir "$lock" || fail
}
d=~/.ssh
f=$d/authorized_keys
lock=$d/.rokan-lock
