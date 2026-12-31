#!/bin/sh
. "$(dirname "$0")/common.sh"
suite=$PWD/conformance/finite/modules.ebo
queries=$PWD/examples/queries
cd "$work"

request() {
    expected=$1
    shift
    status=0
    "$cli" "$@" --json main.ebo >actual 2>err || status=$?
    if [ "$status" != "$expected" ]; then cat err >&2; exit 1; fi
    if [ "$expected" = 1 ]; then
        grep -q 'P004' err || { cat err >&2; exit 1; }
    elif [ -s err ]; then
        cat err >&2
        exit 1
    fi
}
generate() {
    "$cli" apply "$suite" "$1" "$2" >cases
    jq -ce '.[]' cases >rows
}
"$cli" test "$suite"
generate namespaces '[]'
echo 'm0 = import("./m0.ebo"). m1 = import("./m1.ebo"). m2 = import("./m2.ebo").' >main.ebo
while IFS= read -r row; do
    printf '%s' "$row" >case.json
    for i in 0 1 2; do jq -r ".sources[$i]" case.json >"m$i.ebo"; done
    request 0 package link
    jq -es '.[0].expected as $want | .[1].modules as $modules |
        all(range(3); . as $i |
            [$modules[] | select(.location | endswith("/m\($i).ebo")) | .exports] as $exports |
            ($exports | length) == 1 and all(range(27); . as $j |
                ([$exports[0]["x\($j)"].candidates[]?.iri] | sort) == $want[$j][$i]))' case.json actual >/dev/null
done <rows
echo "ok 1728 namespace assignments in three modules"

generate witnesses '[]'
echo ':: = <urn:t:>. onTopic(t) = pattern(?r, ?w) { ?w { author ?r; topic $t }. }.' >lib.ebo
while IFS= read -r row; do
    printf '%s' "$row" >case.json
    jq -r '.source' case.json >main.ebo
    request 0 run
    jq -es '.[0].expected as $want | .[1] as $got |
        ($got.observations | length) == ($want | length) and
        all($want | keys[]; . as $i |
            $want[$i].rows as $proofs |
            $got.values[$want[$i].name] as $rows |
            ($got.observations[$i].witnesses | map(map(.bindings["?w"])) | sort) == ($proofs | sort)
            and $rows.witness_count == ($proofs | length)
            and $rows.keys == (if $proofs == [] then [] else [["urn:t:bo"]] end))' case.json actual >/dev/null
done <rows
echo "ok 512 shared-variable graphs and witness pairs"

cp "$queries/library.ebo" .
jq -Rs . "$queries/shortlist.ebo" >source
generate shortlist @source
while IFS= read -r row; do
    printf '%s' "$row" >case.json
    jq -r '.source' case.json >main.ebo
    status=$(jq 'if .expected | index("incomplete") then 1 else 0 end' case.json)
    request "$status" run
    jq -es '.[0].expected as $want | .[1] as $got |
        ($got.observations | map(if .present then "present" else .reason.kind end)) == $want and
        all($want | keys[]; . as $i | $got.values["r\($i)"].keys ==
            (if $want[$i] == "present" then [["https://example.org/review/bo"]] else [] end))' case.json actual >/dev/null
done <rows
echo "ok 1024 shortlist variants and first refusal reasons"
