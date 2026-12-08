# Source with an optional compatdata dir to export a Proton env for it (default: a scratch prefix).
# PROTON_DIR must name a Proton install; set it here or in the gitignored scripts/local.env.
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)
[[ -f $ROOT/scripts/local.env ]] && source "$ROOT/scripts/local.env"
: "${PROTON_DIR:?set PROTON_DIR to a Proton install, e.g. in scripts/local.env}"
PROTON=$PROTON_DIR/proton
COMPAT=${1:-$ROOT/target/wine/test-prefix}
mkdir -p "$COMPAT/shadercache"
# runinprefix skips Proton's own overrides, so name DXVK and vkd3d-proton or Wine uses wined3d.
export WINEARCH=win64 WINEPREFIX=$COMPAT/pfx STEAM_COMPAT_APP_ID=0 \
  STEAM_COMPAT_DATA_PATH=$COMPAT STEAM_COMPAT_INSTALL_PATH=$ROOT STEAM_COMPAT_CLIENT_INSTALL_PATH= \
  STEAM_COMPAT_TOOL_PATHS=$PROTON_DIR STEAM_COMPAT_LIBRARY_PATHS="$ROOT:$COMPAT/pfx" \
  STEAM_COMPAT_SHADER_PATH=$COMPAT/shadercache PROTONFIXES_DISABLE=1 \
  "WINEDLLOVERRIDES=lsteamclient=d;d3d11,d3d10core,dxgi,d3d9,d3d12,d3d12core=n"
