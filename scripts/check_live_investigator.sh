#!/usr/bin/env bash
# Keep stdin open across cancellation and bound every read from the owner.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cli=${1:-$root/target/debug/ebo}
export EBO_REGISTRY=${EBO_REGISTRY:-$root/../ebo-registry/registry}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$root/integration/live/investigator.ebo" "$work/"
cat >"$work/package.ebo" <<'PACKAGE'
:: = <ebo:project/>.
project: Package { name "live-investigator"; version "0.1.0"; edition "2027"; entry "investigator.ebo"; dependencies [investigation] }.
investigation: Dependency { source <pkg:ebo-investigation>; version "0.1.0" }.
PACKAGE
echo 'pub { investigate } = packages::investigation.' >"$work/engine.ebo"
"$cli" package fetch --offline "$work/investigator.ebo" >/dev/null
mkfifo "$work/in" "$work/out"
timeout 90 "$cli" live "$work/investigator.ebo" investigator <"$work/in" >"$work/out" &
owner=$!
trap 'kill "$owner" 2>/dev/null || true; wait "$owner" 2>/dev/null || true; rm -rf "$work"' EXIT
exec 3>"$work/in" 4<"$work/out"
for i in {0..13}; do
    IFS= read -r -t 30 reply <&4 || { echo "Missing response $i" >&2; exit 1; }
    result=$("$cli" apply "$root/integration/live/check-investigator.ebo" next "[$i,$reply]")
    if [[ $i != 13 ]]; then printf '%s\n' "$result" >&3; fi
done
[[ $result == true ]]
status=0
IFS= read -r -t 5 extra <&4 || status=$?
[[ $status == 1 && -z $extra ]] || { echo 'Expected EOF after cancellation' >&2; exit 1; }
wait "$owner"
trap 'rm -rf "$work"' EXIT
echo "Verified 8 revisions, 2 findings, 1 outside-model refusal, replay controls and cancellation."
