#!/bin/sh
. "$(dirname "$0")/common.sh"
suite=$PWD/conformance/finite/planning.ebo
fixture=$PWD/conformance/data/planning.json
cd "$work"

batch() {
    name=$1
    "$cli" apply "$suite" "$name" "$2" >cases
    jq -ce '.[]' cases >rows
    while IFS= read -r row; do
        printf '%s' "$row" >case.json
        jq -r '.source' case.json >plan.ebo
        if [ "$name" = paths ]; then jq -r '.ttl' case.json >graph.ttl; fi
        timeout 40 "$cli" run --checked --json plan.ebo >actual 2>err || { cat err >&2; exit 1; }
        if [ -s err ]; then cat err >&2; exit 1; fi
        jq -es ".[0].expected as \$want | .[1].values as \$v | $3" case.json actual >/dev/null ||
            { echo "Planning mismatch in $name" >&2; exit 1; }
    done <rows
    echo "ok $name"
}

batch incidence '[]' '
    all($want[]; . as $x | all("support","count","works"; . as $key |
        $v[$key + ($x.id|tostring)] as $value |
        $value.entries == $x[$key] and
        ($value.missing|type) == (if $key=="support" then "boolean" else "number" end) and
        ($value.plans|length) == 5 and ([$value.plans[]|select(.selected)]|length) == 1 and
        all($value.plans[]; .legal and (.measuredNs|length)==1)))'

batch paths "@$fixture" '
    all(range(4); . as $i |
        ([$v["r\($i)"].paths[] | . as $path | .witnesses[] | [$path.row,$path.column,.via]] | sort)
            == ($want.paths|sort) and
        all(range(3); . as $r | all(range(2); . as $c | $want.pairs[$r][$c] as $p |
            $v["b\($i)"].entries[$r][$c] == $p.present and
            (($v["q\($i)"].keys | index([[$p.person,$p.topic]])) != null) == $p.present)))'

batch weighted "@$fixture" '
    all($want[]; . as $x |
        $v["v\($x.id)"].entries == $x.matrix and
        all("d","e"; . as $mode | $v[$mode+($x.id|tostring)] as $plan |
            $plan.cached == ($mode == "d" and $x.cache) and
            ($plan.outputs | map(.entries)) == $x.results))'

batch gaussian "@$fixture" '
    all($want[]; . as $x |
        $v["l\($x.id)"] == $x.lhs and $v["r\($x.id)"] == $x.lhs and
        $v["g\($x.id)"] == $x.back and $v["s\($x.id)"].answers == [{"?w":$x.x}] and
        $v["inv\($x.id)"] == $x.x)'
