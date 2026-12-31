#!/usr/bin/env bash
# Kernel reduction probes for the first closed rule case.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
awk '/^# ---/ {if (++n==2) exit; next} {print}' lean/cases/answers_rules.ebo > "$work/answers_rules_0.ebo"
unset EBO_LEAN_INPUT_ROOT
target/debug/ebo proof lean "$work/answers_rules_0.ebo" > "$work/source"
awk '
/^#certify files program$/ {certified++; next}
/^#answers program$/ {
    answers++
    while ((getline line < "lean/rule-probes.inc") > 0) print line
    next
}
{print}
END {if (certified!=1 || answers!=1) exit 1}
' "$work/source" > "$work/rule.lean"
cd lean
timeout 90 lake env lean "$work/rule.lean"
