#!/bin/bash
# Run test-host.exe under Proton in the background: run-host.sh [dx11|dx12] [test-host args...].
set -euo pipefail
source "$(dirname "$0")/proton-env.sh" ""
api=${1:-dx11}
shift $(($# > 0 ? 1 : 0))
exe=$(realpath "${EXE_DIR:-$ROOT/target/x86_64-pc-windows-msvc/debug}/test-host.exe")
[[ -f $exe ]] || { echo "missing $exe, build it first"; exit 1; }
mkdir -p "$ROOT/target/wine"
# runinprefix skips prefix setup (DXVK, vkd3d), so a fresh prefix gets one full run first.
[[ -f $COMPAT/version ]] || "$PROTON" run wineboot >/dev/null 2>&1
# Not waitforexitandrun: its steam.exe stub calls FreeConsole and our stdout never reaches the log.
setsid "$PROTON" runinprefix "$exe" "--$api" "$@" >"$ROOT/target/wine/host.log" 2>&1 </dev/null &
echo $! >"$ROOT/target/wine/host.pid"
echo "test-host started (pid $!, log target/wine/host.log); stop with scripts/stop-host.sh"
