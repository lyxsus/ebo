#!/usr/bin/env bash
# Offline package qualification, without network requests or model execution.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cli=${EBO_BIN:-$root/target/debug/ebo}
if [[ $# == 2 && $1 == --ebo ]]; then cli=$2
elif [[ $# != 0 ]]; then echo "Usage: $0 [--ebo PATH]" >&2; exit 2
fi
case "$cli" in /*) ;; *) cli=$PWD/$cli ;; esac
cd "$root"
export EBO_REGISTRY=${EBO_REGISTRY:-$root/../ebo-registry/registry}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fixture=integration/llm/main.ebo
api=integration/openapi/tests.ebo
host=integration/llm/host.ebo
call() { timeout 60 "$cli" "$@"; }
measure() {
    local TIMEFORMAT='%3R'
    { time call "$@" >"$work/result" 2>"$work/error"; } 2>"$work/elapsed" ||
        { cat "$work/error" >&2; exit 1; }
}
refuse() {
    local reason=$1
    shift
    if call apply "$@" >"$work/out" 2>"$work/err"; then
        echo "Unexpected acceptance by $2" >&2
        exit 1
    fi
    grep -Fq "$reason" "$work/err" || { cat "$work/err" >&2; exit 1; }
}
for entry in packages/json-schema/lib.ebo packages/llm/lib.ebo "$fixture" "$api"; do
    call package fetch --locked --offline "$entry" >/dev/null
    call check --locked --offline "$entry" >/dev/null
done
measure test "$fixture"
grep -qx '21/21 passed' "$work/result"
tests=$(cat "$work/elapsed")
call test "$api" >"$work/result"
grep -qx '16/16 passed' "$work/result"
call check integration/openapi/main.ebo >/dev/null
refuse 'EOF while parsing an object' "$fixture" malformedBody '[0]'
refuse 'JSON object repeats the key' "$fixture" duplicateJson '[0]'
refuse 'JSON object repeats the key' "$fixture" malformedToolArgs '[0]'
refuse 'unmatched or oversized model receipt' "$fixture" wrongReceipt '[0]'
refuse 'unknown request option' "$fixture" unsupportedOption '[0]'
measure apply "$fixture" roundtrips '[64]'
jq -e '.==64' "$work/result" >/dev/null
duration=$(cat "$work/elapsed")

# Exercise the receipt boundary on the real prepared fixture, entirely offline.
call run --offline --json --select localPlan "$fixture" >"$work/plan"
jq -c '.values.localPlan | {plan:tojson,model:.model,checkpointRef:.transport.checkpointRef,
    grantId:"local",device:"cpu"}' "$work/plan" >"$work/request"
call apply "$host" prepare "@$work/request" >/dev/null
jq '.checkpointRef="wrong"' "$work/request" >"$work/tampered"
refuse 'local route, authorization or prepared fingerprint' "$host" prepare "@$work/tampered"
jq '{request:.,exitCode:0,out:"hi é\n",err:"[2 tokens, first after 1ms, then 4ms, context 10/32768, device Cpu]\n"}' \
    "$work/request" >"$work/reply"
call apply "$host" receipt "@$work/reply" >"$work/receipt"
jq -e '.status=="completed" and .text=="hi é" and .outputTokens==2 and
    .responseId=="local-212d003326aaac55fa7f7ad513f0d3de179b7a04700630d7"' "$work/receipt" >/dev/null
jq -n --argjson tests "$tests" --argjson duration "$duration" \
    '{fixtureTests:21,openApiTests:16,hardRefusals:5,offlineRoundtrips:64,
      fixtureWallSeconds:$tests,roundtripWallSeconds:$duration}'
