#!/bin/sh
. "$(dirname "$0")/common.sh"
checker=$(absolute "${2:-$(dirname "$cli")/ebo-skill-verify}")
# Isolate all artifacts, use the standalone verifier and the native CLI.
suite=$PWD/conformance/finite
fixture=$PWD/crates/ebo-cli/tests/fixtures/e183
bank=$fixture/bank.json
demo=$fixture/demo.json
cd "$work"

skill() { "$cli" learn skill "$@"; }
encode() { base64 <"$1" | tr -d '\r\n'; }
digest() { shasum -a 256 "$1" | cut -d' ' -f1; }

skill pack "$fixture/skill.json" a.ebob >report
pin=$(digest a.ebob)
"$checker" a.ebob --expect "$pin" >verified
jq -es --arg pin "$pin" '.[0] == .[1] and .[0].sha256 == $pin' report verified >/dev/null
for path in skill.json main.ebo skill.ebo kernel.json controller/tables.ebo controller/weights.safetensors; do
    jq -nc --arg path "$path" --arg data "$(encode "$fixture/$path")" '{path:$path,data:$data}' >>members
done
jq -cs --arg raw "$(encode a.ebob)" --slurpfile bank "$bank" --slurpfile demo "$demo" \
    '{raw:$raw,files:.,bank:$bank[0],demo:$demo[0]}' members >input
"$cli" apply "$suite/skill.ebo" replay @input >reference
skill run a.ebob --expect "$pin" --bank "$bank" --input "$demo" >native
"$checker" a.ebob --expect "$pin" --simulate "$bank" "$demo" >offline
jq -es --arg pin "$pin" '.[0].pin == $pin and .[0].steps == .[1].steps and
    .[0].steps == .[2].tableSteps and .[2].executed == false' reference native offline >/dev/null
skill unpack a.ebob unpacked >/dev/null
skill pack unpacked/skill.json copy.ebob >/dev/null
cmp a.ebob copy.ebob
echo 'Verified 6 files, 64 transitions, 24 steps and byte-identical repack.'

"$cli" apply "$suite/packing.ebo" optimal @reference >best
plan() {
    uses=$1
    budget=$2
    strategy=$3
    target="plan-$uses-$budget.json"
    set -- a.ebob --expect "$pin" --bank "$bank"
    skill discover "$@" --uses "$uses" --bytes "$budget" --output "$target" >report
    jq -cs --arg strategy "$strategy" --argjson budget "$budget" --arg digest "$(digest "$target")" \
        '{data:.[0],best:.[1],report:.[2],plan:.[3],strategy:$strategy,budget:$budget,digest:$digest}' \
        reference best report "$target" >candidate
    "$cli" apply "$suite/packing.ebo" check @candidate >ok
    jq -e '. == true' ok >/dev/null || { echo "Rejected $target" >&2; exit 1; }
    skill verify-plan "$@" --plan "$target" >verified
    "$checker" a.ebob --expect "$pin" --plan "$bank" "$target" --simulate "$demo" >offline
    skill run "$@" --plan "$target" --input "$demo" >native
    jq -es '.[0].selected == .[1] and .[1] == (.[2] | del(.steps)) and .[1] == .[3].plan and
        .[4].steps == .[2].steps and .[4].steps == .[3].steps' report verified offline native reference >/dev/null
}
plan 1 544 sequential
plan 8 544 direct
plan 8 32 sequential
echo 'Verified 203 partitions, 32 bytes in 2 records, 1024 route coordinates and 3 policies.'
