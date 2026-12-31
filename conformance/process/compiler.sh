#!/bin/sh
. "$(dirname "$0")/common.sh"
checker=$(absolute "${2:-$(dirname "$cli")/ebo-verify}")
# Exercise the CLI and standalone verifier as separate processes.
suite=$PWD/conformance/process/compiler.ebo
cd "$work"
issue() { timeout 15 "$cli" proof compile case.ebo; }
verify() { timeout 15 "$checker" case.ebo - --run; }
reject() {
    status=0
    "$@" >out 2>err || status=$?
    if [ "$status" != 2 ] || [ -s out ] || [ ! -s err ]; then
        cat case.ebo err >&2
        exit 1
    fi
}
"$cli" test "$suite"
"$cli" apply "$suite" cases '[]' >cases
jq -c '.[]' cases >rows
while IFS= read -r row; do
    printf '%s' "$row" | jq -jr '.[0]' >case.ebo
    issue >wire
    verify <wire >checked
    timeout 15 "$cli" run --json case.ebo >actual
    jq -es --argjson row "$row" '
        .[0].verified == true and .[0].resultType == $row[2] and
        .[0].value == $row[1] and .[1].observations == [$row[1]]
    ' checked actual >/dev/null || { cat case.ebo checked actual >&2; exit 1; }
done <rows
timeout 15 "$cli" proof verify-code case.ebo - <wire >receipt
jq -e '.verified == true and (has("value") | not)' receipt >/dev/null
for edit in '.policy="forged"' '.source="stale"' '.format="future"' '.rules=[]' \
    '.proof=[]' '.result=0' '.instructions=[]'; do
    jq "$edit" wire >bad
    reject verify <bad
done
for source in 'true + 1.' 'a = x. x = a. a.' 'x = true * false. 1.' '1 / 2.' \
    'missing.' '9223372036854775808.' 'x = import("./private.ebo"). 0.' 'load("./private.ttl").'; do
    printf '%s' "$source" >case.ebo
    reject issue
done
echo 'Matched 104 scalar programs. Rejected 8 sources and 7 artifacts.'
