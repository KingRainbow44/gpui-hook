#!/bin/bash
# Run a real Windows app under Proton and inject an overlay: app.sh start | inject <dll> | stop.
# Needs APP_EXE and APP_PREFIX (its compatdata dir); APP_ARGS and APP_DLL_OVERRIDES are optional.
# Set them in the environment or in the gitignored scripts/local.env.
set -euo pipefail
here=$(dirname "$0")
[[ -f $here/local.env ]] && source "$here/local.env"
: "${APP_EXE:?set APP_EXE to the app exe}" "${APP_PREFIX:?set APP_PREFIX to its compatdata dir}"
source "$here/proton-env.sh" "$APP_PREFIX"
app_dir=$(dirname "$APP_EXE")
export STEAM_COMPAT_INSTALL_PATH="$app_dir" STEAM_COMPAT_LIBRARY_PATHS="$app_dir:$COMPAT/pfx"
[[ -n ${APP_DLL_OVERRIDES:-} ]] && export WINEDLLOVERRIDES="$WINEDLLOVERRIDES;$APP_DLL_OVERRIDES"
logs=$ROOT/target/wine
mkdir -p "$logs"
exe_dir=${EXE_DIR:-$ROOT/target/x86_64-pc-windows-msvc/debug}

case ${1:-} in
  start)
    # shellcheck disable=SC2086
    setsid "$PROTON" waitforexitandrun "$APP_EXE" ${APP_ARGS:-} >"$logs/app.log" 2>&1 </dev/null &
    echo "started (log target/wine/app.log)" ;;
  inject)
    dll=$(realpath "${2:?usage: app.sh inject <dll>}")
    "$PROTON" runinprefix "$exe_dir/injector.exe" "$(basename "$APP_EXE")" "Z:${dll//\//\\}" --wait 60 \
      2>&1 | tee "$logs/inject.log" ;;
  stop)
    # Kills every process in the app's prefix.
    "$PROTON_DIR/files/bin/wineserver" -k || true ;;
  *) echo "usage: app.sh start | inject <dll> | stop"; exit 1 ;;
esac
