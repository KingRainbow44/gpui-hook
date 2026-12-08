use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

use crate::{dx11::Dx11, dx12::Dx12};

pub trait Renderer {
    fn resize(&mut self, width: u32, height: u32) -> Result<()>;
    fn frame(&mut self, background: [f32; 4], square: RECT) -> Result<()>;
}

#[derive(Clone, Copy, PartialEq)]
enum Api {
    Dx11,
    Dx12,
}

struct Args {
    api: Api,
    load: Option<String>,
    load_after: u64,
    width: u32,
    height: u32,
    frames: Option<u64>,
    vsync: bool,
}

static PENDING_RESIZE: AtomicBool = AtomicBool::new(false);
static CLIENT_W: AtomicU32 = AtomicU32::new(0);
static CLIENT_H: AtomicU32 = AtomicU32::new(0);

pub const SQUARE: i32 = 120;

pub fn run() -> Result<()> {
    let args = parse_args()?;
    let hwnd = create_window(&args)?;
    CLIENT_W.store(args.width, Ordering::Relaxed);
    CLIENT_H.store(args.height, Ordering::Relaxed);

    let sync = u32::from(args.vsync);
    let mut renderer: Box<dyn Renderer> = match args.api {
        Api::Dx11 => Box::new(Dx11::new(hwnd, args.width, args.height, sync).context("D3D11 init")?),
        Api::Dx12 => Box::new(Dx12::new(hwnd, args.width, args.height, sync).context("D3D12 init")?),
    };
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    let start = Instant::now();
    let mut frame: u64 = 0;
    let mut presented = 0u32;
    let mut since = Instant::now();

    'main: loop {
        if !pump_messages() {
            break 'main;
        }
        let (w, h) = (CLIENT_W.load(Ordering::Relaxed), CLIENT_H.load(Ordering::Relaxed));
        if w == 0 || h == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        if PENDING_RESIZE.swap(false, Ordering::Relaxed) {
            renderer.resize(w, h).context("resize")?;
        }

        let t = start.elapsed().as_secs_f32();
        renderer.frame(background(t), square(t, w as i32, h as i32))?;
        frame += 1;
        presented += 1;

        if frame == args.load_after.max(1)
            && let Some(dll) = &args.load
        {
            load_dll(dll);
        }
        if since.elapsed() >= Duration::from_secs(1) {
            println!("presented {presented} frames in the last second ({w}x{h})");
            let _ = std::io::stdout().flush();
            presented = 0;
            since = Instant::now();
        }
        if args.frames.is_some_and(|n| frame >= n) {
            println!("ran {frame} frames, exiting");
            break;
        }
    }

    drop(renderer);
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        api: Api::Dx11,
        load: None,
        load_after: 60,
        width: 1280,
        height: 720,
        frames: None,
        vsync: true,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--dx11" => args.api = Api::Dx11,
            "--dx12" => args.api = Api::Dx12,
            "--load" => args.load = Some(value()?),
            "--load-after" => args.load_after = value()?.parse().context("--load-after")?,
            "--frames" => args.frames = Some(value()?.parse().context("--frames")?),
            "--no-vsync" => args.vsync = false,
            "--size" => {
                let v = value()?;
                let (w, h) = v.split_once('x').context("--size wants WxH")?;
                args.width = w.parse().context("--size width")?;
                args.height = h.parse().context("--size height")?;
            }
            _ => bail!(
                "unknown argument {arg}\nusage: test-host [--dx11|--dx12] [--load <dll>] \
                 [--load-after <frames>] [--size WxH] [--frames N] [--no-vsync]"
            ),
        }
    }
    Ok(args)
}

fn create_window(args: &Args) -> Result<HWND> {
    let title = match args.api {
        Api::Dx11 => w!("gpui-hook test host (D3D11)"),
        Api::Dx12 => w!("gpui-hook test host (D3D12)"),
    };
    unsafe {
        let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: w!("gpui_hook_test_host"),
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err(windows::core::Error::from_thread()).context("RegisterClassExW");
        }
        let mut rect = RECT { left: 0, top: 0, right: args.width as i32, bottom: args.height as i32 };
        AdjustWindowRect(&mut rect, WS_OVERLAPPEDWINDOW, false).context("AdjustWindowRect")?;
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            title,
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .context("CreateWindowExW")
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SIZE => {
            CLIENT_W.store((lparam.0 & 0xffff) as u32, Ordering::Relaxed);
            CLIENT_H.store(((lparam.0 >> 16) & 0xffff) as u32, Ordering::Relaxed);
            PENDING_RESIZE.store(true, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Drains the queue like a real app does; false once WM_QUIT arrives.
fn pump_messages() -> bool {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

fn load_dll(path: &str) {
    match unsafe { LoadLibraryW(&HSTRING::from(path)) } {
        Ok(module) => println!("LoadLibraryW({path}) -> {:p}", module.0),
        Err(e) => println!("LoadLibraryW({path}) failed: {e} (GetLastError {})", e.code().0 & 0xffff),
    }
    let _ = std::io::stdout().flush();
}

fn background(t: f32) -> [f32; 4] {
    let wave = |phase: f32| 0.08 + 0.07 * (t * 0.5 + phase).sin();
    [wave(0.0), wave(2.1), wave(4.2), 1.0]
}

fn square(t: f32, w: i32, h: i32) -> RECT {
    let bounce = |speed: f32, span: i32| {
        let span = (span - SQUARE).max(1) as f32;
        let p = (t * speed) % (2.0 * span);
        (if p > span { 2.0 * span - p } else { p }) as i32
    };
    let (x, y) = (bounce(310.0, w), bounce(230.0, h));
    RECT { left: x, top: y, right: (x + SQUARE).min(w), bottom: (y + SQUARE).min(h) }
}

pub const SQUARE_COLOR: [f32; 4] = [1.0, 0.85, 0.1, 1.0];
