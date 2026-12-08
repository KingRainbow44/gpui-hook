# gpui-hook

gpui-hook draws a [GPUI](https://www.gpui.rs) interface inside another process's DirectX 11 or 12 window, the way [hudhook](https://github.com/veeenu/hudhook) does for Dear ImGui. You write an ordinary GPUI (or [GPUI Kit](https://crates.io/crates/gpui-kit)) view and build it as a DLL. Once that DLL is loaded into the host application, it hooks the swap chain, routes the window's input through GPUI and composites your UI over every frame.

It targets `x86_64-pc-windows-msvc` and pins `gpui-pre` 0.3.15 (and `gpui-kit` 0.12 for the gallery).

## Quick start

An overlay is a `cdylib` with one macro call:

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
gpui = { package = "gpui-pre", version = "=0.3.15" }
gpui-hook = { git = "https://github.com/KingRainbow44/gpui-hook" }
```

To build against a local checkout instead, use `gpui-hook = { path = "../gpui-hook/crates/gpui-hook" }`.

```rust
use gpui::{AppContext as _, Context, IntoElement, ParentElement as _, Render, Window, div};

struct Hello;

impl Render for Hello {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().child("Hello from GPUI")
    }
}

gpui_hook::entry!(gpui_hook::Overlay::new(|_window, cx| cx.new(|_| Hello)));
```

`entry!` exports a `DllMain` that installs the overlay from a new thread, so nothing heavy runs under the loader lock. Build it for the Windows target:

```sh
cargo xwin build --target x86_64-pc-windows-msvc
```

On Windows, `cargo build --target x86_64-pc-windows-msvc` does the same. The DLL lands at `target/x86_64-pc-windows-msvc/debug/<crate_name>.dll`, with each `-` in the crate name replaced by `_`; examples land in `target/x86_64-pc-windows-msvc/debug/examples/`. Load it into a running DX11 or DX12 process with the bundled `injector` (or any loader you like), and press Insert to show or hide it.

The crate is Windows-only. The library is `#![cfg(windows)]`, so a build for any other target compiles it empty and can't find `entry!`. It's built with Rust 1.100 (pinned in `rust-toolchain.toml`) on edition 2024; older toolchains are untested.

## Examples

- [`hello`](crates/gpui-hook/examples/hello.rs) is the smallest useful overlay: one card and a click counter. Set `HELLO_THREADING=dedicated` in the host's environment to run it on the dedicated thread.
- [`controls`](crates/gpui-hook/examples/controls.rs) drives the overlay from GPUI through `OverlayHandle`. It switches capture modes, hides itself, runs on the dedicated thread and uses a custom toggle key.
- [`gallery`](crates/gallery) is a full GPUI Kit tour: inputs, selects, lists, charts, dialogs and toasts, all running inside the host window.

```sh
cargo xwin build --target x86_64-pc-windows-msvc -p gpui-hook --examples
cargo xwin build --target x86_64-pc-windows-msvc -p gallery
```

## The builder

`Overlay::new` takes a closure that builds your root view. That view becomes the window's root, so Kit's `Root` can sit there and its dialogs, sheets and toasts find their layers. The window always covers the host's whole client area with a transparent background: anything you don't paint shows the host.

A Kit overlay needs three things: `gpui_kit::init` in `setup`, `gpui_kit::assets::Assets` passed to `assets`, and a root built with `Root::new(..).bg(transparent_black())`. Kit's `Root` paints the theme background over the whole window by default, which makes the overlay opaque and, under `Capture::Hover`, takes every mouse message from the host. `transparent_root` in [`crates/gallery/src/gallery.rs`](crates/gallery/src/gallery.rs) does the last one.

The builder's other options:

| Option | Default | What it does |
|---|---|---|
| `setup(f)` | none | Runs once before the window opens; register themes, fonts and keymaps here |
| `assets(source)` | none | Installs an `AssetSource`; Kit's icons need `gpui_kit::assets::Assets` |
| `toggle_key(vk)` | `VK_INSERT` | Virtual-key code that shows and hides the overlay; the host never receives it |
| `visible(bool)` | `true` | Whether the overlay is on screen before the first toggle |
| `threading(mode)` | `RenderThread` | Where GPUI runs; see [threading](#threading) |
| `scale_factor(f32)` | window DPI | Pins the UI scale instead of following the window |
| `log_file(path)` | `<dll name>.log` beside the DLL | Takes an `Option<PathBuf>`: `Some(path)` logs there, `None` turns the file off |
| `log_level(level)` | `Info` | How much gets logged, as a `gpui_hook::log::LevelFilter`; `GPUI_HOOK_LOG` overrides it when set |
| `font_fallback(name)` | `Segoe UI` | Font that `.SystemUIFont` resolves to |

Inside GPUI, `cx.global::<gpui_hook::OverlayHandle>()` shows and hides the overlay, changes what it captures and reports which graphics API and threading mode it ended up on.

## Threading

`Threading::RenderThread` is the default and the hudhook model: GPUI runs inside the host's `Present`, on the host's own device. On a DX11 host, our pipeline state is swapped in and out with `ID3DDeviceContextState`, so the host never sees it; a DX12 host needs no swap, because the overlay draws on its own 11on12 device. This works almost anywhere, but your UI's layout and draw time comes out of the host's frame.

`Threading::Dedicated` moves GPUI to its own thread and its own D3D11 device on the same adapter. Frames cross over through two keyed-mutex shared textures, and `Present` only composites the newest one. A heavy UI no longer stalls the host; in exchange, the overlay can show a frame that's one behind.

DX12 hosts go through D3D11On12 in both modes. The library records the host's direct queues from `ExecuteCommandLists` and wraps the current back buffer each frame. As such, a DX12 host needs `d3d12.dll` loaded before the overlay installs; otherwise the log warns once and nothing draws.

## Input

The host window's procedure is subclassed, so GPUI sees real Win32 messages translated into its own events. What the host loses depends on `Capture`:

- `Hover`, the default, takes the mouse only over pixels the last frame painted, and the keyboard only while a GPUI element has focus. Clicking anywhere the overlay didn't paint hands focus back to the host.
- `All` takes everything while the overlay is visible.
- `None` makes the overlay display only.

A mouse release goes to whichever side got its press, and key releases always reach the host, so nothing stays held in the host. The toggle key is the exception: its down and up never reach the host, whether the overlay is shown or hidden.

While the overlay is shown and capture isn't `None`, the cursor is forced visible and unclipped. The host's own cursor state comes back when the overlay hides or switches to `None`.

## Loading

The `injector` crate builds a small `CreateRemoteThread` + `LoadLibraryW` injector:

```sh
injector.exe <pid | process.exe> <dll path> [--wait <seconds>]
```

`--wait` keeps looking for the process by name for that many seconds. Any other loader works too, including a proxy DLL or an existing plugin loader. Loading early is fine for DX11; for DX12, load after the host has created its device.

## Building

Build on Windows, or cross-compile from Linux with [cargo-xwin](https://github.com/rust-cross/cargo-xwin). `rust-toolchain.toml` pins Rust 1.100.0 with both targets. Shaders compile at runtime through `D3DCompile`, so the build machine needs no `fxc`. The cost is a one-time hitch on the first frame.

The `gallery` crate also has a native preview (`cargo run -p gallery --bin preview`) for working on the UI without a DirectX host.

## Testing without Windows

`test-host` is a minimal DX11 or DX12 window that loads an overlay after a set number of frames, so the hooks attach to something that's already presenting. [docs/testing.md](docs/testing.md) covers running it, and real applications, under Proton on Linux. [docs/architecture.md](docs/architecture.md) explains how the hooks, the GPUI platform and the renderer fit together.

## Limits

- HDR10 back buffers get sRGB values, so the overlay looks washed out and too bright on them.
- Hosts that read input only through raw input registered with `RIDEV_NOLEGACY` send no window messages, so the overlay can't be clicked or typed into.
- In a DX12 host with more than one direct queue, the overlay submits on the newest direct queue seen when it attached, which may not be the queue that presents.
- The D3D11.0 runtime without `ID3D11Device1` (Windows 7 without its platform update) gets no overlay, because state isolation needs that interface.
- One overlay window per process. A second `open_window` call fails.

## License

Apache-2.0. Parts are ported and modified from Zed's `gpui_windows` and Windows Terminal; see [NOTICE](NOTICE).
