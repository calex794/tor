#!/usr/bin/env bash
# Offline summaries. The two log schemas are never combined.
set -euo pipefail
umask 077
[[ $# == 4 || ( $# == 5 && $5 == --scheduled ) ]] || exit 2
bin=$1
logs=$2
output=$3
db=$4
schedule=${5:-}
[[ -d "$output" ]] || exit 2
exec 9>"$output/.report.lock"
flock -n 9 || exit 2
stage=$(mktemp -d "$output/.report.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
now=$(date +%s)
end=$(date -u -d "@$now" +%Y-%m-%dT%H:%M:%SZ)
result=0

produce() {
    local command=$1 stem=$2 period=$3 unit=$4 length=$5 interval=$6 depth=31
    local i plain zipped modified status=0
    local target="$output/$period-$command.json"
    local -a args=( "$command" "$unit" "$length" --at "$end" --json )
    if [[ $schedule == --scheduled ]]; then
        # The supplied logrotate example rotates daily. Manual replay keeps
        # all 31 rotations. Avoid reading a week of archives every 15 min.
        depth=$7
        if [[ $interval != 0 && -s $target ]]; then
            modified=$(stat -c %Y -- "$target")
            if (( modified <= now && modified / interval == now / interval )); then
                return
            fi
        fi
    fi
    if [[ $command == report ]]; then
        args+=( --db "$db" )
    fi
    # Explicit, oldest-first rotation order. Refuse ambiguous copies rather
    # than double-counting them. Coverage only refers to supplied logs.
    for ((i=depth; i>=1; i--)); do
        plain="$logs/$stem.$i"
        zipped="$plain.gz"
        if [[ -f "$plain" && -f "$zipped" ]]; then
            printf '%s\n' "TOR_SECURITY_REPORT_AMBIGUOUS_ROTATION $command" >&2
            result=2
            return
        elif [[ -f "$plain" ]]; then
            args+=( --previous "$plain" )
        elif [[ -f "$zipped" ]]; then
            args+=( --previous "$zipped" )
        fi
    done
    args+=( --file "$logs/$stem" )
    if "$bin" "${args[@]}" >"$stage/$period-$command.json" 2>/dev/null; then
        status=0
    else
        status=$?
    fi
    if (( status <= 1 )) && [[ -s "$stage/$period-$command.json" ]]; then
        mv -fT -- "$stage/$period-$command.json" "$target"
        if (( status == 1 )); then
            printf '%s\n' "TOR_SECURITY_REPORT_WARN $period $command" >&2
        fi
    else
        printf '%s\n' "TOR_SECURITY_REPORT_FAILED $period $command" >&2
        status=2
    fi
    if (( status > result )); then result=$status; fi
}

pair() {
    produce report tor-security.log "$@"
    produce edge tor-edge.log "$@"
}
pair 15min --minutes 15 0 1
pair hourly --hours 1 3600 1
pair daily --hours 24 86400 1
pair weekly --hours 168 86400 7
exit "$result"
