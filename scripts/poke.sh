#!/bin/bash
# Post input to a window in the test prefix, no real cursor involved: poke.sh <prefix> <title> <step>...
set -euo pipefail
(($# >= 2)) || { echo "usage: poke.sh <prefix> <window title> <step>..."; exit 1; }
source "$(dirname "$0")/proton-env.sh" "$1"
shift
exe=$(realpath "${EXE_DIR:-$ROOT/target/x86_64-pc-windows-msvc/debug}/test-host.exe")
[[ -f $exe ]] || { echo "missing $exe, build it first"; exit 1; }
"$PROTON" runinprefix "$exe" poke "$@" 2>&1 | grep -v ProtonFixes || true
