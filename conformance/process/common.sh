# Source this before changing directories. Resolve caller-supplied binary
# paths first, then run each CLI in a fresh directory outside the source tree.
set -eu
absolute() {
    case "$1" in /*) printf '%s\n' "$1" ;; *) printf '%s/%s\n' "$PWD" "$1" ;; esac
}
root=$(cd "$(dirname "$0")/../.." && pwd)
cli=$(absolute "${1:-${EBO_BIN:-$root/target/${profile:-debug}/ebo}}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$root"
