#!/bin/sh
# Frame JSONL without re-encoding timing counters or other numeric values.
set -eu
test "$#" -eq 1 || { echo "usage: $0 TRACE.jsonl" >&2; exit 2; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
jq -Rnr '
    [inputs | if (fromjson | type) == "object" then . else error("expected an event object") end]
    | "[" + join(",") + "]"
' <"$1" >"$work/events"
exec_path=$(dirname "$0")/../integration/live/replay.ebo
"${EBO_BIN:-ebo}" apply "$exec_path" replay "@$work/events"
