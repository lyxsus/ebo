#!/bin/sh
# One prepared operation, one local process. No retry or device fallback.
set -eu
host=$(dirname "$0")/host.ebo
plan=${1:?expected a prepared plan file}
shift
seconds=120
while [ "$#" -gt 0 ]; do
    case "$1" in
        --checkpoint) checkpoint=$2 ;;
        --checkpoint-ref) reference=$2 ;;
        --model) model=$2 ;;
        --ebo) cli=$2 ;;
        --grant-id) grant=$2 ;;
        --device) device=$2 ;;
        --timeout) seconds=$2 ;;
        *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift 2
done
: "${checkpoint:?}" "${reference:?}" "${model:?}" "${cli:?}" "${grant:?}" "${device:?}"
case "$seconds" in *[!0-9]*|'') echo "Expected a positive timeout" >&2; exit 2 ;; esac
test "$seconds" -gt 0
test -f "$checkpoint/config.json" || { echo "Local checkpoint unavailable" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
jq -nc --rawfile plan "$plan" --arg ref "$reference" --arg model "$model" --arg grant "$grant" \
    --arg device "$device" '{plan:$plan,checkpointRef:$ref,model:$model,grantId:$grant,device:$device}' >"$work/request"
"$cli" apply "$host" prepare "@$work/request" >"$work/transport"
jq -r '.user' "$work/transport" >"$work/user"
# A sentinel preserves trailing newlines in the system prompt.
system=$(jq -jr '.system + "."' "$work/transport")
system=${system%.}
set -- "$cli" chat "$checkpoint" --device "$device" --stats --temperature 0 \
    --max-tokens "$(jq -r .maxOutputTokens "$work/transport")" --context "$(jq -r .maxInputTokens "$work/transport")"
if [ -n "$system" ]; then set -- "$@" --system "$system"; fi
code=0
timeout "$seconds" "$@" <"$work/user" >"$work/out" 2>"$work/err" || code=$?
if [ "$code" -eq 124 ]; then code=null; fi
jq -nc --slurpfile request "$work/request" --rawfile out "$work/out" --rawfile err "$work/err" \
    --argjson code "$code" '{request:$request[0],out:$out,err:$err,exitCode:$code}' >"$work/result"
"$cli" apply "$host" receipt "@$work/result"
