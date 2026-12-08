# Architecture

gpui-hook runs a real GPUI application inside someone else's process. GPUI expects to own a window, an event loop and a GPU surface; a host application owns all three. The library bridges that gap with a custom GPUI `Platform`: GPUI's window becomes an offscreen texture, its event loop becomes the host's `Present`, and its input comes from the host's window procedure.

This page is for people changing the library. The [README](../README.md) covers using it.

## Startup

`entry!` defines `DllMain`, and on `DLL_PROCESS_ATTACH` it spawns a thread that calls `Overlay::install`. Nothing else is safe under the loader lock. `install` sets up logging, creates the shared state and the text system, then calls `hooks::install`.

The hooks module (`hooks.rs`) finds the functions to detour by building throwaway devices on a hidden window. A D3D11 device and swap chain supply `Present`, `Present1`, `ResizeBuffers` and `ResizeBuffers1`. A D3D12 device, queue and swap chain supply the same, plus `ExecuteCommandLists`, but only when `d3d12.dll` is already loaded, so a DX11 host never pays for a D3D12 device. Every detour keeps two trampoline slots: DXVK and vkd3d-proton implement DX11 and DX12 swap chains separately, so the same vtable slot can point at two different functions.

GPUI itself doesn't start until the first `Present` on the host's window. By then the device exists, the window has a size and the thread that presents is known.

## The frame

Every `Present` runs `overlay::on_present` before calling the original. On the first one it picks a target: the host window, the device behind the swap chain, and for DX12 a direct queue on that device recorded by the `ExecuteCommandLists` hook. It also subclasses the window for input. After that, each frame does the same four things:

1. Run GPUI's foreground tasks, with a 4 ms budget.
2. Hand GPUI the input queued since the last frame.
3. Ask GPUI to draw if the overlay is visible. GPUI renders its `Scene` into an offscreen BGRA texture with the ported Zed renderer (`render/renderer.rs`).
4. Composite that texture onto the back buffer with a fullscreen triangle and premultiplied blending (`render/composite.rs`).

In render-thread mode on a DX11 host, steps 1 to 4 run on the host's device between two `SwapDeviceContextState` calls (`render/state.rs`). That keeps every binding we make out of the host's pipeline state. A drop guard swaps the host's state back even if GPUI code panics.

DX12 hosts skip the state swap: the overlay draws on its own D3D11On12 device on the recorded queue. Each frame wraps the current back buffer, acquires it, composites, releases it and flushes. Nothing holds the back buffer between frames, because a lingering reference makes the host's `ResizeBuffers` fail.

## Dedicated mode

`Threading::Dedicated` moves steps 1 to 3 to a thread named `gpui-hook`, with its own D3D11 device created on the host's adapter (found by LUID). The renderer draws into one of two keyed-mutex textures and publishes the finished one. `Present` then opens the published texture on the host's device, through 11on12 for DX12, and only does step 4.

The GPUI thread sleeps on a condition variable. Input, GPUI's own dispatches and each host `Present` wake it, but it asks GPUI for at most one draw per host frame; without that, a 1000 Hz mouse would mean a thousand renders a second on the host's GPU.

## The GPUI platform

`platform.rs`, `window.rs`, `dispatcher.rs` and `display.rs` implement GPUI's platform traits for a world with one window and no event loop of our own.

| Piece | Does |
|---|---|
| Dispatcher | Main-thread runnables go into a queue that the overlay thread drains in step 1; background work and timers go to the Windows thread pool |
| Window | One `PlatformWindow` the size of the host's client area; drawing it renders the scene and rebuilds a hit grid, an 8 px bitmap of the cells the frame painted |
| Display | The one display GPUI knows: the host's client area |
| Text | `gpui_wgpu`'s cosmic-text system, created off the render thread because the system font scan is slow |
| Clipboard | `CF_UNICODETEXT` only; most other platform services (menus, file dialogs, extra windows) are stubs |

## Input

`input/mod.rs` subclasses the host window with `SetWindowLongPtrW`. The window procedure runs on the host's window thread, which may not be the thread that runs GPUI, so it never touches GPUI directly. Instead it translates each message into a GPUI `PlatformInput` (`input/keys.rs` handles keyboard layouts and dead keys) and queues it for step 2.

The same procedure decides, on the spot, whether the host also sees the message. In `Capture::Hover` that means asking the hit grid whether the cursor is over painted pixels, and asking whether a GPUI element has keyboard focus. Raw input (`WM_INPUT`) is filtered the same way. Releases are never swallowed unless we swallowed the matching press.

The trade-off: the hit grid comes from the last frame, so capture decisions trail the UI by one frame. A panel that just appeared under the cursor won't block the click that made it appear.

## Where to start

Start with `overlay.rs`. It owns the per-frame path, and the sharp edges all meet there: device changes, swap chain recreation and the 11on12 back-buffer lifetime. The [limits in the README](../README.md#limits) list the known gaps.
