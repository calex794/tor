#!/usr/bin/env bash
# One-shot IPinfo Lite refresh. All files and credentials are operator-local.
set -euo pipefail
umask 077
[[ $# == 3 ]] || exit 2
bin=$1
state=$2
credential=$3
fail() { printf '%s\n' "TOR_GEO_REFRESH_FAILED $1" >&2; exit 1; }
[[ -d "$state" && -r "$credential" ]] || fail input
active="$state/ipinfo_lite.mmdb"
previous="$state/ipinfo_lite.previous.mmdb"
exec 9>"$state/.refresh.lock"
flock -n 9 || fail busy
stage=$(mktemp -d "$state/.refresh.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT

token=$(cat -- "$credential") || fail credential
[[ $token =~ ^[A-Za-z0-9_-]{1,128}$ ]] || fail credential
# The URL goes through stdin, not argv, the environment or the journal.
# Disable ~/.curlrc; errors are fixed labels because signed URLs are sensitive.
if ! printf 'url = "https://ipinfo.io/data/ipinfo_lite.mmdb?token=%s"\n' "$token" |
    curl --disable --config - --silent --fail --location --max-redirs 3 \
        --proto '=https' --proto-redir '=https' --connect-timeout 15 \
        --max-time 180 --max-filesize 100663296 --output "$stage/new" 2>/dev/null; then
    unset token
    fail download
fi
unset token

epoch() {
    local value
    value=$("$bin" verify-db --db "$1" 2>/dev/null) || return 1
    [[ $value =~ ^[1-9][0-9]{0,11}$ ]] || return 1
    printf '%s\n' "$value"
}
candidate=$(epoch "$stage/new") || fail verification
if (( candidate > $(date +%s) + 86400 )); then fail future_epoch; fi
# A broken active file must not allow a downgrade past the last known good copy.
saved=0
if [[ -f "$previous" ]] && backup_epoch=$(epoch "$previous"); then
    saved=$backup_epoch
    if (( candidate < saved )); then fail older; fi
    if (( candidate == saved )); then
        cmp -s -- "$stage/new" "$previous" || fail same_epoch_changed
    fi
fi
if [[ -f "$active" ]]; then
    if old=$(epoch "$active"); then
        if (( candidate < old )); then fail older; fi
        if (( candidate == old )); then
            cmp -s -- "$stage/new" "$active" || fail same_epoch_changed
            printf '%s\n' TOR_GEO_REFRESH_UNCHANGED
            exit 0
        fi
        # Both renames stay on the same filesystem. The old active remains
        # readable until the final rename. Never replace a good backup with
        # an invalid active database.
        if (( old > saved )); then
            ln -- "$active" "$stage/backup" || fail backup
            mv -fT -- "$stage/backup" "$previous" || fail backup
        fi
    fi
fi
# A valid newer file can also recover a missing or invalid active database.
mv -fT -- "$stage/new" "$active" || fail replace
printf '%s\n' "TOR_GEO_REFRESH_OK epoch=$candidate"
