#!/usr/bin/env bash
# Offline daily/weekly summaries. The two log schemas are never combined.
set -euo pipefail
umask 077
[[ $# == 4 ]] || exit 2
bin=$1
logs=$2
output=$3
db=$4
[[ -d "$output" ]] || exit 2
exec 9>"$output/.report.lock"
flock -n 9 || exit 2
stage=$(mktemp -d "$output/.report.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
end=$(date -u +%Y-%m-%dT%H:%M:%SZ)
result=0

produce() {
    local command=$1 stem=$2 period=$3 hours=$4
    local i plain zipped status=0
    local -a args=( "$command" --hours "$hours" --at "$end" --json )
    if [[ $command == report ]]; then
        args+=( --db "$db" )
    fi
    # Explicit, oldest-first rotation order. Refuse ambiguous copies rather
    # than double-counting them. Coverage only refers to supplied logs.
    for ((i=31; i>=1; i--)); do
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
    if (( status <= 1 )); then
        mv -fT -- "$stage/$period-$command.json" "$output/$period-$command.json"
        if (( status == 1 )); then
            printf '%s\n' "TOR_SECURITY_REPORT_WARN $period $command" >&2
        fi
    else
        printf '%s\n' "TOR_SECURITY_REPORT_FAILED $period $command" >&2
        status=2
    fi
    if (( status > result )); then result=$status; fi
}

produce report tor-security.log daily 24
produce edge tor-edge.log daily 24
produce report tor-security.log weekly 168
produce edge tor-edge.log weekly 168
exit "$result"
