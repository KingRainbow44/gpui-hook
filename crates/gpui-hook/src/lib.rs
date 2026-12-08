//! Draws a GPUI UI inside any DirectX 11 or 12 application by hooking its swap chain.
#![cfg(windows)]

mod control;
mod dispatcher;
mod display;
mod hooks;
mod host;
mod input;
mod logging;
mod overlay;
mod platform;
mod render;
mod shared;
mod window;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU8;

use anyhow::{Context as _, Result};
use gpui::{App, AssetSource, Entity, Render, Window};

pub use control::{Backend, OverlayHandle, Threading};
pub use shared::Capture;
pub use log;

/// Virtual-key code of Insert, the default toggle key.
pub const VK_INSERT: u16 = 0x2D;

/// Describes an overlay and installs it into the current process.
///
/// ```ignore
/// gpui_hook::entry!(gpui_hook::Overlay::new(|window, cx| cx.new(|cx| MyView::new(window, cx))));
/// ```
#[must_use]
pub struct Overlay {
    root: host::RootBuilder,
    setup: Option<host::Setup>,
    assets: Option<Box<dyn AssetSource>>,
    toggle_key: u16,
    threading: Threading,
    scale: Option<f32>,
    visible: bool,
    log_file: Option<PathBuf>,
    log_append: bool,
    log_level: log::LevelFilter,
    font_fallback: String,
    host_cursor: bool,
}

impl Overlay {
    /// Starts an overlay whose window root is the view `root` builds.
    pub fn new<V: Render>(root: impl FnOnce(&mut Window, &mut App) -> Entity<V> + Send + 'static) -> Self {
        Self {
            root: Box::new(move |cx, options| Ok(cx.open_window(options, root)?.into())),
            setup: None,
            assets: None,
            toggle_key: VK_INSERT,
            threading: Threading::default(),
            scale: None,
            visible: true,
            log_file: default_log_file(),
            log_append: false,
            log_level: log::LevelFilter::Info,
            font_fallback: "Segoe UI".into(),
            host_cursor: false,
        }
    }

    /// Runs `setup` before the window opens, for themes, fonts and keymaps.
    pub fn setup(mut self, setup: impl FnOnce(&mut App) + Send + 'static) -> Self {
        self.setup = Some(Box::new(setup));
        self
    }

    /// Serves icons and other assets to GPUI, such as `gpui_kit::assets::Assets`.
    pub fn assets(mut self, assets: impl AssetSource) -> Self {
        self.assets = Some(Box::new(assets));
        self
    }

    /// Sets the virtual-key code that shows and hides the overlay.
    pub fn toggle_key(mut self, virtual_key: u16) -> Self {
        self.toggle_key = virtual_key;
        self
    }

    /// Picks where GPUI runs; defaults to [`Threading::RenderThread`].
    pub fn threading(mut self, threading: Threading) -> Self {
        self.threading = threading;
        self
    }

    /// Pins the UI scale; by default it follows the host window's DPI.
    pub fn scale_factor(mut self, scale: f32) -> Self {
        self.scale = Some(scale);
        self
    }

    /// Should the overlay be on screen before the toggle key is pressed?
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Writes the log to `path`, or nowhere with `None`; defaults to a `.log` beside the DLL.
    pub fn log_file(mut self, path: Option<PathBuf>) -> Self {
        self.log_file = path;
        self
    }

    /// Should the log file be appended to instead of truncated at install?
    pub fn log_append(mut self, append: bool) -> Self {
        self.log_append = append;
        self
    }

    /// Sets how much gets logged; `GPUI_HOOK_LOG` still wins when it's set.
    pub fn log_level(mut self, level: log::LevelFilter) -> Self {
        self.log_level = level;
        self
    }

    /// Names the font `.SystemUIFont` falls back to.
    pub fn font_fallback(mut self, family: impl Into<String>) -> Self {
        self.font_fallback = family.into();
        self
    }

    /// Wears the host's own cursor over the overlay, via a process-wide user32!SetCursor hook.
    pub fn host_cursor(mut self, host_cursor: bool) -> Self {
        self.host_cursor = host_cursor;
        self
    }

    /// Hooks the host's swap chains. GPUI starts on the first Present after this returns.
    pub fn install(self) -> Result<OverlayHandle> {
        logging::init(self.log_file, self.log_append, self.log_level);
        log::info!("gpui-hook {} installing ({:?})", env!("CARGO_PKG_VERSION"), self.threading);

        let shared = Arc::new(shared::Shared::new(self.toggle_key, self.visible, self.host_cursor));
        let backend = Arc::new(AtomicU8::new(0));
        let handle = OverlayHandle {
            shared: shared.clone(),
            threading: self.threading,
            backend: backend.clone(),
        };
        // Scanning system fonts takes a while, so it happens here instead of inside Present.
        let text_system = Arc::new(gpui_wgpu::CosmicTextSystem::new(&self.font_fallback));
        let launch = host::Launch {
            root: self.root,
            setup: self.setup,
            assets: self.assets,
            text_system,
            handle: handle.clone(),
        };
        overlay::Runtime::install(shared, self.threading, self.scale, backend, launch)?;
        hooks::install().context("installing the swap chain hooks")?;
        Ok(handle)
    }
}

fn default_log_file() -> Option<PathBuf> {
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };

    let mut module = HMODULE::default();
    let anchor = default_log_file as *const ();
    unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(anchor.cast()),
            &mut module,
        )
        .ok()?;
    }
    let mut buffer = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(Some(module), &mut buffer) } as usize;
    (len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..len])).with_extension("log"))
}

#[doc(hidden)]
pub fn __spawn(build: impl FnOnce() -> Overlay + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(error) = build().install() {
            log::error!("gpui-hook failed to install: {error:#}");
        }
    });
}

/// Defines `DllMain` so loading the DLL installs `$overlay` on a fresh thread.
#[macro_export]
macro_rules! entry {
    ($overlay:expr) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn DllMain(
            _module: *mut ::core::ffi::c_void,
            reason: u32,
            _reserved: *mut ::core::ffi::c_void,
        ) -> i32 {
            const DLL_PROCESS_ATTACH: u32 = 1;
            if reason == DLL_PROCESS_ATTACH {
                $crate::__spawn(move || $overlay);
            }
            1
        }
    };
}
