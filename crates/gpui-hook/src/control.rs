use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use crate::shared::{Capture, Shared};

/// Where GPUI runs relative to the host's renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Threading {
    /// GPUI runs inside the host's Present on its device, the way hudhook does it.
    #[default]
    RenderThread,
    /// GPUI runs on its own thread and device, handing frames over through a shared texture.
    Dedicated,
}

/// The graphics API of the swap chain the overlay draws on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Dx11,
    Dx12,
}

/// Controls the overlay from GPUI code; read it with `cx.global::<OverlayHandle>()`.
#[derive(Clone)]
pub struct OverlayHandle {
    pub(crate) shared: Arc<Shared>,
    pub(crate) threading: Threading,
    pub(crate) backend: Arc<AtomicU8>,
}

impl gpui::Global for OverlayHandle {}

impl OverlayHandle {
    pub fn is_visible(&self) -> bool {
        self.shared.is_visible()
    }

    /// Shows or hides the overlay.
    pub fn set_visible(&self, visible: bool) {
        self.shared.visible.store(visible, Ordering::Release);
        self.shared.waker.wake();
        crate::input::nudge(&self.shared);
    }

    pub fn toggle(&self) {
        self.set_visible(!self.is_visible());
    }

    /// Stops the overlay for good so another copy can take over; the module must stay loaded.
    pub fn shutdown(&self) {
        self.set_visible(false);
        crate::input::detach(&self.shared);
        crate::overlay::release(Duration::from_secs(2));
    }

    pub fn capture(&self) -> Capture {
        self.shared.capture()
    }

    pub fn set_capture(&self, capture: Capture) {
        self.shared.set_capture(capture);
        crate::input::nudge(&self.shared);
    }

    pub fn threading(&self) -> Threading {
        self.threading
    }

    /// Fetches the API of the swap chain being drawn on.
    pub fn backend(&self) -> Backend {
        match self.backend.load(Ordering::Acquire) {
            12 => Backend::Dx12,
            _ => Backend::Dx11,
        }
    }

    /// Fetches the virtual-key code that shows and hides the overlay.
    pub fn toggle_key(&self) -> u16 {
        self.shared.toggle_key
    }
}
