#!/bin/sh
# Compare a native prompt and all three fixed ID traces with one independent
# eager model, loaded only after the native processes exit.
set -eu
if [ "$#" -lt 3 ]; then
    echo "usage: $0 CLI PROGRAM CHECKPOINT [--steps N] [--prompt TEXT] [--strict] [--ids-only|--prompt-only]" >&2
    exit 2
fi
program=$2
checkpoint=$3
. "$(dirname "$0")/common.sh"
shift 3
steps=2
prompt='The capital of France is'
strict=
mode=both
while [ "$#" -gt 0 ]; do
    case "$1" in
        --steps) steps=$2; shift 2 ;;
        --prompt) prompt=$2; shift 2 ;;
        --ids-only|--prompt-only) mode=$1; shift ;;
        --strict) strict=--strict; shift ;;
        *) exit 2 ;;
    esac
done
if [ "$mode" != --ids-only ]; then
    "$cli" model generate "$program" "$checkpoint" --prompt "$prompt" \
       --steps "$steps" --device cpu --trace "$work/prompt.safetensors" >"$work/prompt.json"
fi
if [ "$mode" != --prompt-only ]; then
    for ids in '[42]' '[15496,11,995,0]' '[1,31,31,0,2026,13,8,345,19]'; do
        "$cli" model generate "$program" "$checkpoint" "$ids" \
           --steps 1 --device cpu --trace "$work/ids-$ids.safetensors" >"$work/ids-$ids.json"
    done
fi
"${PYTHON:-python3}" conformance/verify_native_trace.py "$checkpoint" \
    "$work"/*.safetensors --prompt "$prompt" --steps "$steps" $strict
