# Testing under Proton

This sets up a Linux machine to run overlays against `test-host` and against real Windows applications, using Proton and the scripts in `scripts/`. On Windows you can skip all of it: run `test-host.exe` and `injector.exe` directly.

## Prerequisites

- [cargo-xwin](https://github.com/rust-cross/cargo-xwin), for the `x86_64-pc-windows-msvc` target.
- A Proton install (upstream Proton, Proton-GE or similar) with DXVK and vkd3d-proton, which every current Proton ships.
- A Vulkan driver that DXVK supports.

The scripts have been tested with a single Proton 11 build and an empty `STEAM_COMPAT_CLIENT_INSTALL_PATH`, so other builds likely work but are unverified.

## Set up

1. Point the scripts at your Proton install. Create `scripts/local.env`, which git ignores:

   ```sh
   PROTON_DIR=/path/to/proton
   ```

   `PROTON_DIR` is the folder that contains the `proton` script. Exporting it in your shell works too.

2. Build the test tools and an overlay:

   ```sh
   cargo xwin build --target x86_64-pc-windows-msvc -p test-host -p injector
   cargo xwin build --target x86_64-pc-windows-msvc -p gpui-hook --example hello
   ```

The scripts look for `test-host.exe` and `injector.exe` in `target/x86_64-pc-windows-msvc/debug`. Set `EXE_DIR` to use another folder.

## Run the test host

`run-host.sh` starts `test-host.exe` in a scratch prefix under `target/wine/test-prefix`, creating it on first use:

```sh
scripts/run-host.sh dx11 --load 'Z:\full\path\to\hello.dll'
```

The first argument picks `dx11` or `dx12`; everything after it goes to `test-host`. The DLL path is a Windows path, and Wine maps your Linux root to `Z:`.

| `test-host` flag | Default | Meaning |
|---|---|---|
| `--dx11`, `--dx12` | `--dx11` | Graphics API to present with |
| `--load PATH` | none | DLL to load once the window is presenting |
| `--load-after N` | 60 | Frames to present before loading it |
| `--size WxH` | 1280x720 | Window size |
| `--frames N` | unlimited | Quit after N frames |
| `--no-vsync` | off | Present without waiting for vblank |

`test-host` draws a bouncing square so you can tell the host is still running under the overlay. Its output goes to `target/wine/host.log`, and the overlay writes its own log beside the DLL (`hello.log` for `hello.dll`).

Stop it with:

```sh
scripts/stop-host.sh
```

## Send input without touching your desktop

`poke.sh` posts window messages straight to a window in a prefix, so you can click and type into an overlay while the window is on another workspace or behind other windows:

```sh
scripts/poke.sh "" "gpui-hook test host (D3D11)" click:120,152 sleep:300 "text:hello" key:0x0D
```

The first argument is the prefix (`""` for the test prefix), the second is the exact window title, and each remaining argument is one step:

| Step | Example | Sends |
|---|---|---|
| `move:X,Y` | `move:400,300` | `WM_MOUSEMOVE` at client coordinates |
| `click:X,Y` | `click:120,152` | A move, then a left button press and release |
| `key:VK` | `key:0x2D` | Key down and up for a virtual-key code (hex or decimal) |
| `text:STRING` | `text:hello` | One `WM_CHAR` per UTF-16 unit |
| `sleep:MS` | `sleep:300` | A pause |

On Windows, run the verb `poke.sh` wraps directly: `test-host.exe poke "gpui-hook test host (D3D11)" click:120,152`, with the same steps and no prefix argument.

Posted messages skip the real cursor. `GetCursorPos` and `GetKeyState` don't change, so they test the overlay's message handling, not the OS's input state.

## Run a real application

`app.sh` starts any Windows executable in its own prefix and injects an overlay into it. Put its settings in `scripts/local.env` beside `PROTON_DIR`:

```sh
APP_EXE=/path/to/App.exe
APP_PREFIX=/path/to/its/compatdata
# Optional:
APP_ARGS="--safe-mode"
APP_DLL_OVERRIDES="SomeHelper.exe=d"
```

`APP_PREFIX` is the compatdata folder (the one that contains `pfx`), so you can reuse a prefix another tool already set up.

```sh
scripts/app.sh start
scripts/app.sh inject target/x86_64-pc-windows-msvc/debug/examples/hello.dll
scripts/app.sh stop
```

`inject` waits up to 60 seconds for the process to appear. `stop` kills every process in that prefix.

## Troubleshooting

### `D3D11On12CreateDevice: Not implemented (0x80004001)`

Cause: Wine is using wined3d instead of DXVK and vkd3d-proton. `runinprefix` skips Proton's own DLL overrides.

Fix: run through the scripts, or set `WINEDLLOVERRIDES` the way `scripts/proton-env.sh` does.

### `GPUI_HOOK_LOG` has no effect

Cause: some applications relaunch themselves and drop the environment on the way.

Fix: set the level in code with `Overlay::log_level`.
