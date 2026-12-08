use std::cell::Cell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use anyhow::{Context as _, Result, anyhow};
use minhook::MinHook;
use parking_lot::Mutex;
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDeviceAndSwapChain};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12CreateDevice, ID3D12CommandQueue,
    ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_DESC, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_PRESENT_TEST,
    DXGI_SWAP_CHAIN_DESC, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_DISCARD, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIFactory2, IDXGISwapChain, IDXGISwapChain1, IDXGISwapChain3,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, WINDOW_EX_STYLE,
    WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HRESULT, Interface, w};

const SLOTS: usize = 2;

/// Trampolines into each distinct implementation we hooked, indexed by detour slot.
static PRESENT: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static PRESENT1: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static EXECUTE: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static RESIZE: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static RESIZE1: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];

/// Direct queues the host submitted to, newest last, AddRef'd as raw pointers.
static QUEUES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

thread_local! {
    static IN_PRESENT: Cell<bool> = const { Cell::new(false) };
}

type PresentFn = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT) -> HRESULT;
type Present1Fn = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT, *const DXGI_PRESENT_PARAMETERS) -> HRESULT;
type ExecuteFn = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void);
type ResizeFn = unsafe extern "system" fn(*mut c_void, u32, u32, u32, DXGI_FORMAT, u32) -> HRESULT;
type Resize1Fn =
    unsafe extern "system" fn(*mut c_void, u32, u32, u32, DXGI_FORMAT, u32, *const u32, *const *mut c_void) -> HRESULT;

#[derive(Default)]
struct Targets {
    present: Vec<usize>,
    present1: Vec<usize>,
    execute: Vec<usize>,
    resize: Vec<usize>,
    resize1: Vec<usize>,
}

impl Targets {
    fn add(list: &mut Vec<usize>, address: usize) {
        if address != 0 && !list.contains(&address) {
            list.push(address);
        }
    }
}

/// Hooks Present on every swap chain implementation in the process, plus D3D12 queue submission.
pub(crate) fn install() -> Result<()> {
    let window = DummyWindow::new()?;
    let mut targets = Targets::default();
    dx11_targets(window.0, &mut targets).context("reading the D3D11 swap chain")?;
    // A DX12 app loads d3d12.dll long before we arrive; a DX11 app never pays for a D3D12 device.
    if unsafe { GetModuleHandleW(w!("d3d12.dll")) }.is_ok()
        && let Err(error) = dx12_targets(window.0, &mut targets)
    {
        log::warn!("no D3D12 hooks: {error:#}");
    }

    hook_all(&targets.present, &PRESENT, [present::<0> as PresentFn as usize, present::<1> as PresentFn as usize])?;
    hook_all(&targets.present1, &PRESENT1, [
        present1::<0> as Present1Fn as usize,
        present1::<1> as Present1Fn as usize,
    ])?;
    hook_all(&targets.execute, &EXECUTE, [execute::<0> as ExecuteFn as usize, execute::<1> as ExecuteFn as usize])?;
    hook_all(&targets.resize, &RESIZE, [
        resize_buffers::<0> as ResizeFn as usize,
        resize_buffers::<1> as ResizeFn as usize,
    ])?;
    hook_all(&targets.resize1, &RESIZE1, [
        resize_buffers1::<0> as Resize1Fn as usize,
        resize_buffers1::<1> as Resize1Fn as usize,
    ])?;
    unsafe { MinHook::enable_all_hooks() }.map_err(|status| anyhow!("enabling hooks: {status:?}"))?;
    log::info!(
        "hooked {} Present, {} Present1, {} ExecuteCommandLists",
        targets.present.len(),
        targets.present1.len(),
        targets.execute.len()
    );
    Ok(())
}

fn hook_all(targets: &[usize], trampolines: &[AtomicUsize; SLOTS], detours: [usize; SLOTS]) -> Result<()> {
    for (slot, &target) in targets.iter().take(SLOTS).enumerate() {
        let original = unsafe { MinHook::create_hook(target as *mut c_void, detours[slot] as *mut c_void) }
            .map_err(|status| anyhow!("hooking {target:#x}: {status:?}"))?;
        trampolines[slot].store(original as usize, Ordering::Release);
    }
    if targets.len() > SLOTS {
        log::warn!("{} implementations of one method, only {SLOTS} hooked", targets.len());
    }
    Ok(())
}

fn dx11_targets(hwnd: HWND, targets: &mut Targets) -> Result<()> {
    let desc = DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: 64,
            Height: 64,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            ..Default::default()
        },
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 1,
        OutputWindow: hwnd,
        Windowed: true.into(),
        SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
        ..Default::default()
    };
    let mut swap_chain = None;
    unsafe {
        D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&desc),
            Some(&mut swap_chain),
            None,
            None,
            None,
        )?;
    }
    let swap_chain = swap_chain.context("no dummy swap chain")?;
    add_swap_chain(&swap_chain, targets);
    Ok(())
}

fn dx12_targets(hwnd: HWND, targets: &mut Targets) -> Result<()> {
    let mut device: Option<ID3D12Device> = None;
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device)? };
    let device = device.context("no dummy D3D12 device")?;
    let queue: ID3D12CommandQueue = unsafe {
        device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            ..Default::default()
        })?
    };
    Targets::add(&mut targets.execute, queue.vtable().ExecuteCommandLists as usize);

    let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: 64,
        Height: 64,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..Default::default()
    };
    let swap_chain = unsafe { factory.CreateSwapChainForHwnd(&queue, hwnd, &desc, None, None)? };
    add_swap_chain(&swap_chain.cast()?, targets);
    Ok(())
}

fn add_swap_chain(swap_chain: &IDXGISwapChain, targets: &mut Targets) {
    Targets::add(&mut targets.present, swap_chain.vtable().Present as usize);
    if let Ok(swap_chain1) = swap_chain.cast::<IDXGISwapChain1>() {
        Targets::add(&mut targets.present1, swap_chain1.vtable().Present1 as usize);
    }
    Targets::add(&mut targets.resize, swap_chain.vtable().ResizeBuffers as usize);
    if let Ok(swap_chain3) = swap_chain.cast::<IDXGISwapChain3>() {
        Targets::add(&mut targets.resize1, swap_chain3.vtable().ResizeBuffers1 as usize);
    }
}

/// A hidden window the dummy swap chains present to, destroyed once we've read their vtables.
struct DummyWindow(HWND);

impl DummyWindow {
    fn new() -> Result<Self> {
        unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        let instance = unsafe { GetModuleHandleW(None)? };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: w!("gpui-hook-dummy"),
            ..Default::default()
        };
        unsafe { RegisterClassExW(&class) };
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("gpui-hook-dummy"),
                w!("gpui-hook"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                64,
                64,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        Ok(Self(hwnd))
    }
}

impl Drop for DummyWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Fetches the newest direct queue submitted on `device`, AddRef'd.
pub(crate) fn queue_for(device: &ID3D12Device) -> Option<ID3D12CommandQueue> {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if EXECUTE[0].load(Ordering::Acquire) == 0 {
        if !WARNED.swap(true, Ordering::Relaxed) {
            log::warn!("d3d12.dll loaded after install, so no queue is hooked and the D3D12 overlay can't draw");
        }
        return None;
    }
    let queues = QUEUES.lock();
    queues.iter().rev().find_map(|&raw| {
        let raw = raw as *mut c_void;
        // SAFETY: every entry holds its own reference, taken in `execute`.
        let queue = unsafe { ID3D12CommandQueue::from_raw_borrowed(&raw)? };
        let mut owner: Option<ID3D12Device> = None;
        unsafe { queue.GetDevice(&mut owner) }.ok()?;
        (owner?.as_raw() == device.as_raw()).then(|| queue.clone())
    })
}

fn on_present(this: *mut c_void, flags: DXGI_PRESENT) {
    if flags.contains(DXGI_PRESENT_TEST) || IN_PRESENT.get() {
        return;
    }
    IN_PRESENT.set(true);
    // SAFETY: `this` is the swap chain the host is presenting, alive for the call.
    if let Some(swap_chain) = unsafe { IDXGISwapChain::from_raw_borrowed(&this) }
        && std::panic::catch_unwind(|| crate::overlay::on_present(swap_chain)).is_err()
    {
        log::error!("overlay panicked in Present");
    }
    IN_PRESENT.set(false);
}

unsafe extern "system" fn present<const N: usize>(this: *mut c_void, sync: u32, flags: DXGI_PRESENT) -> HRESULT {
    on_present(this, flags);
    let original: PresentFn = unsafe { std::mem::transmute(PRESENT[N].load(Ordering::Acquire)) };
    let nested = IN_PRESENT.replace(true);
    let result = unsafe { original(this, sync, flags) };
    IN_PRESENT.set(nested);
    result
}

unsafe extern "system" fn present1<const N: usize>(
    this: *mut c_void,
    sync: u32,
    flags: DXGI_PRESENT,
    parameters: *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT {
    on_present(this, flags);
    let original: Present1Fn = unsafe { std::mem::transmute(PRESENT1[N].load(Ordering::Acquire)) };
    let nested = IN_PRESENT.replace(true);
    let result = unsafe { original(this, sync, flags, parameters) };
    IN_PRESENT.set(nested);
    result
}

fn on_resize_buffers() {
    if std::panic::catch_unwind(crate::overlay::on_resize_buffers).is_err() {
        log::error!("overlay panicked in ResizeBuffers");
    }
}

unsafe extern "system" fn resize_buffers<const N: usize>(
    this: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
) -> HRESULT {
    on_resize_buffers();
    let original: ResizeFn = unsafe { std::mem::transmute(RESIZE[N].load(Ordering::Acquire)) };
    unsafe { original(this, count, width, height, format, flags) }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn resize_buffers1<const N: usize>(
    this: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: u32,
    node_masks: *const u32,
    queues: *const *mut c_void,
) -> HRESULT {
    on_resize_buffers();
    let original: Resize1Fn = unsafe { std::mem::transmute(RESIZE1[N].load(Ordering::Acquire)) };
    unsafe { original(this, count, width, height, format, flags, node_masks, queues) }
}

unsafe extern "system" fn execute<const N: usize>(this: *mut c_void, count: u32, lists: *const *mut c_void) {
    remember_queue(this);
    let original: ExecuteFn = unsafe { std::mem::transmute(EXECUTE[N].load(Ordering::Acquire)) };
    unsafe { original(this, count, lists) };
}

fn remember_queue(this: *mut c_void) {
    let raw = this as usize;
    let mut queues = QUEUES.lock();
    if queues.last() == Some(&raw) {
        return;
    }
    // SAFETY: `this` is a live queue for the duration of the call.
    let Some(queue) = (unsafe { ID3D12CommandQueue::from_raw_borrowed(&this) }) else { return };
    if unsafe { queue.GetDesc() }.Type != D3D12_COMMAND_LIST_TYPE_DIRECT {
        return;
    }
    if let Some(index) = queues.iter().position(|&known| known == raw) {
        queues.remove(index);
        queues.push(raw);
        return;
    }
    queues.push(queue.clone().into_raw() as usize);
    if queues.len() > 8 {
        let oldest = queues.remove(0);
        drop(unsafe { ID3D12CommandQueue::from_raw(oldest as *mut c_void) });
    }
}
