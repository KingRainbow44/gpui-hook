use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use gpui::{DevicePixels, Size, size};
use parking_lot::Mutex;
use windows::Win32::Foundation::{HMODULE, HWND, LUID, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Direct3D11on12::{D3D11_RESOURCE_FLAGS, D3D11On12CreateDevice, ID3D11On12Device};
use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATE_PRESENT, ID3D12CommandQueue, ID3D12Device, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory4, IDXGISwapChain, IDXGISwapChain3};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, IsWindow, IsWindowVisible};
use windows::core::{IUnknown, Interface};

use crate::control::Threading;
use crate::host::{Host, Launch};
use crate::render::{Compositor, IsolatedState, SharedTextureCache, TargetMode};
use crate::shared::Shared;

/// Process-wide state set up by `Overlay::install`.
pub(crate) struct Runtime {
    pub(crate) shared: Arc<Shared>,
    pub(crate) threading: Threading,
    pub(crate) scale: Option<f32>,
    pub(crate) backend: Arc<AtomicU8>,
    pub(crate) launch: Mutex<Option<Launch>>,
    render_thread: AtomicU32,
    dedicated_started: AtomicBool,
    frame_due: AtomicBool,
    resized: AtomicBool,
    released: AtomicBool,
    client: Mutex<(Size<DevicePixels>, f32)>,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

impl Runtime {
    pub(crate) fn install(
        shared: Arc<Shared>,
        threading: Threading,
        scale: Option<f32>,
        backend: Arc<AtomicU8>,
        launch: Launch,
    ) -> Result<()> {
        RUNTIME
            .set(Runtime {
                shared,
                threading,
                scale,
                backend,
                launch: Mutex::new(Some(launch)),
                render_thread: AtomicU32::new(0),
                dedicated_started: AtomicBool::new(false),
                frame_due: AtomicBool::new(false),
                resized: AtomicBool::new(false),
                released: AtomicBool::new(false),
                client: Mutex::new((size(DevicePixels(0), DevicePixels(0)), 1.0)),
            })
            .map_err(|_| anyhow!("the overlay is already installed"))
    }
}

thread_local! {
    static RENDER: RefCell<Option<RenderState>> = const { RefCell::new(None) };
}

/// What the render thread keeps between frames.
struct RenderState {
    target: Option<Target>,
    host: Option<Host>,
    shared_frames: SharedTextureCache,
    failed: bool,
    last_error: Option<String>,
}

impl RenderState {
    /// Drops the 11on12 device so ResizeBuffers can free the back buffers it pins.
    fn release_back_buffers(&mut self) {
        let Some(target @ Target::Dx12 { .. }) = &self.target else { return };
        unsafe { target.context().Flush() };
        self.target = None;
        self.shared_frames.clear();
    }
}

/// The D3D11 device and context we composite with, plus whatever the API needs on top.
enum Target {
    Dx11 {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        isolated: IsolatedState,
        compositor: Compositor,
    },
    Dx12 {
        d3d12: ID3D12Device,
        on12: ID3D11On12Device,
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        compositor: Compositor,
    },
}

impl Target {
    fn device(&self) -> &ID3D11Device {
        match self {
            Target::Dx11 { device, .. } | Target::Dx12 { device, .. } => device,
        }
    }

    fn context(&self) -> &ID3D11DeviceContext {
        match self {
            Target::Dx11 { context, .. } | Target::Dx12 { context, .. } => context,
        }
    }

    fn matches(&self, swap_chain: &IDXGISwapChain) -> bool {
        match self {
            Target::Dx11 { device, .. } => unsafe { swap_chain.GetDevice::<ID3D11Device>() }
                .is_ok_and(|current| current.as_raw() == device.as_raw()),
            Target::Dx12 { d3d12, .. } => unsafe { swap_chain.GetDevice::<ID3D12Device>() }
                .is_ok_and(|current| current.as_raw() == d3d12.as_raw()),
        }
    }

    fn for_swap_chain(swap_chain: &IDXGISwapChain) -> Result<Self> {
        if let Ok(device) = unsafe { swap_chain.GetDevice::<ID3D11Device>() } {
            let context = unsafe { device.GetImmediateContext()? };
            return Ok(Target::Dx11 {
                isolated: IsolatedState::new(&device)?,
                compositor: Compositor::new(&device)?,
                device,
                context,
            });
        }
        let d3d12: ID3D12Device = unsafe { swap_chain.GetDevice() }.context("the swap chain is neither D3D11 nor D3D12")?;
        let queue = crate::hooks::queue_for(&d3d12).context("no direct queue seen on the host's D3D12 device yet")?;
        let (device, context) = create_11on12(&d3d12, &queue)?;
        Ok(Target::Dx12 {
            on12: device.cast()?,
            compositor: Compositor::new(&device)?,
            d3d12,
            device,
            context,
        })
    }

    /// Runs `f` with the back buffer as a D3D11 texture, then hands it back to the host.
    fn with_back_buffer(&self, swap_chain: &IDXGISwapChain, f: impl FnOnce(&ID3D11Texture2D)) -> Result<()> {
        match self {
            Target::Dx11 { .. } => {
                let back_buffer: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0)? };
                f(&back_buffer);
            }
            Target::Dx12 { on12, context, .. } => {
                let swap_chain3: IDXGISwapChain3 = swap_chain.cast()?;
                let index = unsafe { swap_chain3.GetCurrentBackBufferIndex() };
                let buffer: ID3D12Resource = unsafe { swap_chain.GetBuffer(index)? };
                let flags = D3D11_RESOURCE_FLAGS {
                    BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                    ..Default::default()
                };
                let mut wrapped: Option<ID3D11Texture2D> = None;
                unsafe {
                    on12.CreateWrappedResource(
                        &buffer,
                        &flags,
                        D3D12_RESOURCE_STATE_PRESENT,
                        D3D12_RESOURCE_STATE_PRESENT,
                        &mut wrapped,
                    )?;
                }
                let wrapped = wrapped.context("11on12 returned no wrapped back buffer")?;
                let resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource = wrapped.cast()?;
                unsafe { on12.AcquireWrappedResources(&[Some(resource.clone())]) };
                // Caught so a panic still hands the back buffer back below.
                let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&wrapped)));
                unsafe { on12.ReleaseWrappedResources(&[Some(resource)]) };
                // Nothing may keep the back buffer past this frame, or ResizeBuffers fails.
                drop(wrapped);
                unsafe { context.Flush() };
                if let Err(panic) = drawn {
                    std::panic::resume_unwind(panic);
                }
            }
        }
        Ok(())
    }
}

fn create_11on12(d3d12: &ID3D12Device, queue: &ID3D12CommandQueue) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    let queues = [Some(queue.cast::<IUnknown>()?)];
    unsafe {
        D3D11On12CreateDevice(
            d3d12,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT.0,
            None,
            Some(&queues),
            0,
            Some(&mut device),
            Some(&mut context),
            None,
        )
        .context("D3D11On12CreateDevice")?;
    }
    Ok((device.context("no 11on12 device")?, context.context("no 11on12 context")?))
}

/// Draws the overlay onto `swap_chain`'s next frame. Runs inside the host's Present.
pub(crate) fn on_present(swap_chain: &IDXGISwapChain) {
    let Some(runtime) = RUNTIME.get() else { return };
    if runtime.shared.is_stopped() {
        drop_render_state(runtime);
        return;
    }
    let thread = unsafe { GetCurrentThreadId() };
    let owner = runtime.render_thread.load(Ordering::Acquire);
    if owner != 0 && owner != thread {
        return;
    }
    let Some(hwnd) = output_window(swap_chain) else { return };
    if !owns_window(&runtime.shared, hwnd) {
        return;
    }
    crate::input::attach(&runtime.shared, hwnd);
    let Some(client) = client_size(hwnd) else { return };
    let scale = runtime.scale.unwrap_or_else(|| dpi_scale(hwnd));

    RENDER.with_borrow_mut(|state| {
        if state.as_ref().is_some_and(|state| state.failed) {
            return;
        }
        if let Err(error) = present(runtime, state, swap_chain, client, scale, thread)
            && let Some(state) = state.as_mut()
        {
            let message = format!("{error:#}");
            if state.failed {
                log::error!("overlay disabled: {message}");
            } else if state.last_error.as_ref() != Some(&message) {
                log::error!("overlay frame failed: {message}");
                state.last_error = Some(message);
            }
        }
    });
}

/// Lets go of the back buffers before the host's ResizeBuffers runs.
pub(crate) fn on_resize_buffers() {
    let Some(runtime) = RUNTIME.get() else { return };
    if runtime.shared.is_stopped() {
        drop_render_state(runtime);
        return;
    }
    let thread = unsafe { GetCurrentThreadId() };
    match runtime.render_thread.load(Ordering::Acquire) {
        0 => {}
        owner if owner == thread => RENDER.with_borrow_mut(|state| {
            if let Some(state) = state.as_mut() {
                state.release_back_buffers();
            }
        }),
        // Our state is the render thread's, so it lets go at its next Present.
        _ => runtime.resized.store(true, Ordering::Release),
    }
}

/// Drops this thread's D3D objects after a stop; the GPUI host leaks, it can't die mid-Present.
fn drop_render_state(runtime: &Runtime) {
    let thread = unsafe { GetCurrentThreadId() };
    if let Some(mut state) = RENDER.with_borrow_mut(Option::take) {
        state.release_back_buffers();
        std::mem::forget(state.host.take());
    }
    let owner = runtime.render_thread.load(Ordering::Acquire);
    if owner == 0 || owner == thread {
        runtime.released.store(true, Ordering::Release);
    }
}

/// Waits for the render thread to let go of the host's swap chain after a stop.
pub(crate) fn release(timeout: Duration) {
    let Some(runtime) = RUNTIME.get() else { return };
    let deadline = std::time::Instant::now() + timeout;
    while !runtime.released.load(Ordering::Acquire) && runtime.render_thread.load(Ordering::Acquire) != 0 {
        if std::time::Instant::now() > deadline {
            log::warn!("the render thread didn't present while stopping, its D3D objects stay alive");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    runtime.shared.waker.wake();
}

fn present(
    runtime: &Runtime,
    state: &mut Option<RenderState>,
    swap_chain: &IDXGISwapChain,
    client: Size<DevicePixels>,
    scale: f32,
    thread: u32,
) -> Result<()> {
    if let Some(state) = state.as_mut()
        && runtime.resized.swap(false, Ordering::AcqRel)
    {
        state.release_back_buffers();
    }
    ensure_target(runtime, state, swap_chain)?;
    if state.is_none() {
        return Ok(());
    }
    if let Err(owner) = runtime.render_thread.compare_exchange(0, thread, Ordering::AcqRel, Ordering::Acquire)
        && owner != thread
    {
        // Another thread got its target up first and draws from now on.
        *state = None;
        return Ok(());
    }
    let Some(state) = state.as_mut() else { return Ok(()) };

    match runtime.threading {
        Threading::RenderThread => present_on_render_thread(runtime, state, swap_chain, client, scale),
        Threading::Dedicated => present_dedicated(runtime, state, swap_chain, client, scale),
    }
}

fn ensure_target(runtime: &Runtime, state: &mut Option<RenderState>, swap_chain: &IDXGISwapChain) -> Result<()> {
    if state
        .as_ref()
        .is_some_and(|state| state.target.as_ref().is_some_and(|target| target.matches(swap_chain)))
    {
        return Ok(());
    }
    let target = match Target::for_swap_chain(swap_chain) {
        Ok(target) => target,
        // The D3D12 queue shows up a frame or two after the first Present.
        Err(error) if state.is_none() => {
            log::debug!("waiting for the swap chain: {error:#}");
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let api = if matches!(target, Target::Dx12 { .. }) { 12 } else { 11 };
    runtime.backend.store(api, Ordering::Release);
    log::info!("drawing on a D3D{api} swap chain");

    match state {
        Some(existing) => {
            existing.shared_frames.clear();
            if let Some(host) = existing.host.as_mut()
                && let Err(error) = host.device_lost(target.device(), target.context())
            {
                // The old device's SRVs are useless here and we can't relaunch, so we stop.
                existing.host = None;
                existing.failed = true;
                return Err(error.context("couldn't move the overlay to the new device"));
            }
            existing.target = Some(target);
        }
        None => {
            *state = Some(RenderState {
                target: Some(target),
                host: None,
                shared_frames: SharedTextureCache::new(),
                failed: false,
                last_error: None,
            })
        }
    }
    Ok(())
}

fn present_on_render_thread(
    runtime: &Runtime,
    state: &mut RenderState,
    swap_chain: &IDXGISwapChain,
    client: Size<DevicePixels>,
    scale: f32,
) -> Result<()> {
    let RenderState { target, host, failed, .. } = state;
    let Some(target) = target.as_ref() else { return Ok(()) };
    if host.is_none() {
        let launched = runtime
            .launch
            .lock()
            .take()
            .context("the overlay was already launched")
            .and_then(|launch| {
                Host::launch(
                    launch,
                    target.device(),
                    target.context(),
                    TargetMode::Local,
                    runtime.shared.clone(),
                    client,
                    scale,
                )
            });
        // Launch consumes the builder, so a failure here can't be retried.
        *failed = launched.is_err();
        *host = Some(launched?);
    }
    let Some(host) = host.as_mut() else { return Ok(()) };
    let visible = runtime.shared.is_visible();

    let mut draw = || -> Result<()> {
        host.frame(client, scale, true);
        if !visible {
            return Ok(());
        }
        let renderer = host.renderer();
        let Some(view) = renderer.local_view() else { return Ok(()) };
        let mut result = Ok(());
        target.with_back_buffer(swap_chain, |back_buffer| {
            result = compositor(target).draw(target.context(), back_buffer, view);
        })?;
        result
    };
    match target {
        Target::Dx11 { isolated, context, .. } => isolated.run(context, draw),
        Target::Dx12 { context, .. } => {
            let result = draw();
            unsafe { context.Flush() };
            result
        }
    }
}

fn present_dedicated(
    runtime: &Runtime,
    state: &mut RenderState,
    swap_chain: &IDXGISwapChain,
    client: Size<DevicePixels>,
    scale: f32,
) -> Result<()> {
    let RenderState { target, shared_frames, .. } = state;
    let Some(target) = target.as_ref() else { return Ok(()) };
    *runtime.client.lock() = (client, scale);
    if !runtime.dedicated_started.swap(true, Ordering::AcqRel) {
        let luid = adapter_luid(target.device())?;
        std::thread::Builder::new()
            .name("gpui-hook".into())
            .spawn(move || {
                if let Err(error) = run_dedicated(luid) {
                    log::error!("the GPUI thread stopped: {error:#}");
                }
            })
            .context("spawning the GPUI thread")?;
    }
    runtime.frame_due.store(true, Ordering::Release);
    runtime.shared.waker.wake();

    if !runtime.shared.is_visible() {
        // Pre-hide content mustn't flash back up when the overlay shows again.
        *runtime.shared.frame.lock() = None;
        return Ok(());
    }
    let Some(frame) = *runtime.shared.frame.lock() else { return Ok(()) };
    let mut composite = || -> Result<()> {
        target.with_back_buffer(swap_chain, |back_buffer| {
            let drawn = shared_frames.with_frame(target.device(), frame, 1, |view| {
                compositor(target).draw(target.context(), back_buffer, view)
            });
            if let Err(error) = drawn {
                log::warn!("skipped a shared overlay frame: {error:#}");
            }
        })
    };
    match target {
        Target::Dx11 { isolated, context, .. } => isolated.run(context, composite),
        Target::Dx12 { .. } => composite(),
    }
}

fn compositor(target: &Target) -> &Compositor {
    match target {
        Target::Dx11 { compositor, .. } | Target::Dx12 { compositor, .. } => compositor,
    }
}

/// Runs GPUI on its own device until the process exits.
fn run_dedicated(luid: LUID) -> Result<()> {
    let runtime = RUNTIME.get().context("no runtime")?;
    let (device, context) = create_device_on(luid)?;
    let launch = runtime.launch.lock().take().context("the overlay was already launched")?;
    let (client, scale) = *runtime.client.lock();
    let mut host = Host::launch(launch, &device, &context, TargetMode::Shared, runtime.shared.clone(), client, scale)?;
    loop {
        if runtime.shared.is_stopped() {
            std::mem::forget(host);
            return Ok(());
        }
        runtime.shared.waker.wait(Duration::from_millis(16));
        let (client, scale) = *runtime.client.lock();
        // Input wakes us far more often than the host presents, so draws wait for one.
        let draw = runtime.frame_due.swap(false, Ordering::AcqRel);
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| host.frame(client, scale, draw))).is_err() {
            log::error!("overlay panicked on the GPUI thread");
        }
    }
}

fn adapter_luid(device: &ID3D11Device) -> Result<LUID> {
    let dxgi: IDXGIDevice = device.cast()?;
    let adapter = unsafe { dxgi.GetAdapter()? };
    Ok(unsafe { adapter.GetDesc()? }.AdapterLuid)
}

fn create_device_on(luid: LUID) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory1()? };
    let adapter: windows::Win32::Graphics::Dxgi::IDXGIAdapter = unsafe { factory.EnumAdapterByLuid(luid)? };
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .context("creating the GPUI device")?;
    }
    Ok((device.context("no device")?, context.context("no context")?))
}

fn output_window(swap_chain: &IDXGISwapChain) -> Option<HWND> {
    let desc = unsafe { swap_chain.GetDesc() }.ok()?;
    (!desc.OutputWindow.is_invalid()).then_some(desc.OutputWindow)
}

/// Should the overlay follow this window? We stay on the first one while it's alive.
fn owns_window(shared: &Shared, hwnd: HWND) -> bool {
    let bound = shared.hwnd.load(Ordering::Acquire);
    if bound == 0 || bound == hwnd.0 as usize {
        return true;
    }
    let bound = HWND(bound as _);
    unsafe { !IsWindow(Some(bound)).as_bool() || !IsWindowVisible(bound).as_bool() }
}

fn client_size(hwnd: HWND) -> Option<Size<DevicePixels>> {
    let mut rect = RECT::default();
    unsafe { GetClientRect(hwnd, &mut rect) }.ok()?;
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    (width > 0 && height > 0).then(|| size(DevicePixels(width), DevicePixels(height)))
}

fn dpi_scale(hwnd: HWND) -> f32 {
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 1.0,
        dpi => dpi as f32 / 96.0,
    }
}
