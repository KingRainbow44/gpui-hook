#!/bin/bash
# Stop the test-host started by run-host.sh, using its pid file.
set -euo pipefail
source "$(dirname "$0")/proton-env.sh" ""
pidfile=$ROOT/target/wine/host.pid
[[ -f $pidfile ]] || { echo "no $pidfile"; exit 1; }
pid=$(<"$pidfile")
# setsid made the runner a group leader, so this takes the wine children down with it.
kill -TERM -- "-$pid" 2>/dev/null || echo "pid $pid already gone"
rm -f "$pidfile"
"$PROTON_DIR/files/bin/wineserver" -k 2>/dev/null || true
echo "stopped $pid"
