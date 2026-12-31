#!/bin/sh
# These exact answers came from the pinned G30 operation. Never import
# implementation files or install a neighbouring repository here.
. "$(dirname "$0")/common.sh"
baseline=
if [ "$#" -gt 1 ]; then
    [ "$#" -eq 3 ] && [ "$2" = "--baseline" ] || exit 2
    baseline=$(absolute "$3")
fi
pin=$root/examples/compiler/footprint.json
expression=$root/examples/compiler/footprint.ebo
cd "$work"
jq -es --slurpfile contract "$pin" '
  if length == 52 and ($contract[0].sourceRevision == "f36d1d878d68873a6f315d6e13b4d18267003d9e")
    and ($contract[0].eboBaseline == "284f087b4a0715218b7044598f9112690bf5d4bc")
  then {contract: $contract[0], cases: .} else error("unexpected G30 pin or fixture") end
' "$root/conformance/data/footprint.jsonl" >claims
compare() {
    status=0
    timeout 30 "$cli" data exchange compare "$pin" "$1" "$expression" >result || status=$?
    [ "$status" = "$2" ] || exit 1
    digest=$(shasum -a 256 "$1")
    jq -e --arg digest "$(echo "$digest" | cut -d' ' -f1)" --argjson status "$status" '
       .transcriptSha256 == $digest and (.matches == ($status == 0)) and
       (.cases | length == 52 and all(.[]; .steps[-1][0] == "select"))
    ' result >/dev/null
}
compare claims 0
if [ -n "$baseline" ]; then
    # This gitlink was named rdfx in the recorded parent revision.
    "$cli" data exchange emit portable "$expression" >current
    sed 's/<urn:ebo:/<urn:rdfx:/g' current >program.ebo
    sed 's/<urn:rdfx:/<urn:ebo:/g' program.ebo >roundtrip
    cmp current roundtrip
    jq -r '.cases[] | [.inputs[], .output] | @tsv' claims >rows
    while read -r area cap expected; do
        "$baseline" exchange invoke "$area" "$cap" program.ebo >response
        jq -e --arg expected "$expected" '.result == $expected' response >/dev/null
    done <rows
fi
jq '(.cases[] | select(.inputs == [624,250]) | .output) = "250"' claims >changed
compare changed 1
jq -e '[.cases[] | select(.matches == false)] | length == 1 and .[0].inputs == [624,250] and .[0].actual == "1248/5"' result >/dev/null
echo 'G30 matched 52 pinned inputs and rejected one altered claim.'
