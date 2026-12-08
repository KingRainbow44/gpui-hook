use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicUsize, Ordering};

use gpui::{CursorStyle, PlatformInput, Scene};
use parking_lot::{Condvar, Mutex, RwLock};

use crate::render::SharedFrame;

/// What the overlay takes from the host while it's visible.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Capture {
    /// Mouse over painted pixels, keyboard while a GPUI element has focus.
    #[default]
    Hover = 0,
    /// Every mouse and keyboard message, wherever the cursor is.
    All = 1,
    /// Nothing; the overlay is display only.
    None = 2,
}

impl Capture {
    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::All,
            2 => Self::None,
            _ => Self::Hover,
        }
    }
}

/// An input message translated on the window thread, waiting for the GPUI thread.
pub(crate) enum InputEvent {
    Platform(PlatformInput),
    Char(String),
    Active(bool),
}

/// State the host's window thread, its render thread and the GPUI thread all touch.
pub(crate) struct Shared {
    pub(crate) visible: AtomicBool,
    /// Set for good by `OverlayHandle::shutdown`; every hook passes straight through after.
    pub(crate) stopped: AtomicBool,
    pub(crate) keyboard_wanted: AtomicBool,
    pub(crate) mouse_held: AtomicBool,
    capture: AtomicU8,
    cursor: AtomicU16,
    scale_bits: AtomicU32,
    pub(crate) hwnd: AtomicUsize,
    pub(crate) toggle_key: u16,
    pub(crate) host_cursor: bool,
    pub(crate) hits: RwLock<HitGrid>,
    pub(crate) events: Mutex<VecDeque<InputEvent>>,
    pub(crate) frame: Mutex<Option<SharedFrame>>,
    pub(crate) waker: Waker,
}

impl Shared {
    pub(crate) fn new(toggle_key: u16, visible: bool, host_cursor: bool) -> Self {
        Self {
            visible: AtomicBool::new(visible),
            stopped: AtomicBool::new(false),
            keyboard_wanted: AtomicBool::new(false),
            mouse_held: AtomicBool::new(false),
            capture: AtomicU8::new(Capture::Hover as u8),
            cursor: AtomicU16::new(32512),
            scale_bits: AtomicU32::new(1f32.to_bits()),
            hwnd: AtomicUsize::new(0),
            toggle_key,
            host_cursor,
            hits: RwLock::new(HitGrid::default()),
            events: Mutex::new(VecDeque::new()),
            frame: Mutex::new(None),
            waker: Waker::default(),
        }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }

    pub(crate) fn capture(&self) -> Capture {
        Capture::from_u8(self.capture.load(Ordering::Acquire))
    }

    pub(crate) fn set_capture(&self, capture: Capture) {
        self.capture.store(capture as u8, Ordering::Release);
    }

    pub(crate) fn scale(&self) -> f32 {
        f32::from_bits(self.scale_bits.load(Ordering::Acquire))
    }

    pub(crate) fn set_scale(&self, scale: f32) {
        self.scale_bits.store(scale.to_bits(), Ordering::Release);
    }

    /// Fetches the `IDC_*` id of the cursor GPUI asked for.
    pub(crate) fn cursor_id(&self) -> u16 {
        self.cursor.load(Ordering::Relaxed)
    }

    pub(crate) fn set_cursor(&self, style: CursorStyle) {
        let id = match style {
            CursorStyle::IBeam | CursorStyle::IBeamCursorForVerticalLayout => 32513,
            CursorStyle::Crosshair => 32515,
            CursorStyle::PointingHand | CursorStyle::DragLink => 32649,
            CursorStyle::ResizeLeft | CursorStyle::ResizeRight | CursorStyle::ResizeLeftRight | CursorStyle::ResizeColumn => 32644,
            CursorStyle::ResizeUp | CursorStyle::ResizeDown | CursorStyle::ResizeUpDown | CursorStyle::ResizeRow => 32645,
            CursorStyle::ResizeUpLeftDownRight => 32642,
            CursorStyle::ResizeUpRightDownLeft => 32643,
            CursorStyle::OperationNotAllowed => 32648,
            _ => 32512,
        };
        self.cursor.store(id, Ordering::Relaxed);
    }

    pub(crate) fn push(&self, event: InputEvent) {
        self.events.lock().push_back(event);
        self.waker.wake();
    }

    /// Should this client pixel go to the overlay instead of the host?
    pub(crate) fn wants_mouse_at(&self, x: i32, y: i32) -> bool {
        if !self.is_visible() {
            return false;
        }
        match self.capture() {
            Capture::All => true,
            Capture::None => false,
            Capture::Hover => self.mouse_held.load(Ordering::Acquire) || self.hits.read().contains(x, y),
        }
    }

    pub(crate) fn wants_keyboard(&self) -> bool {
        if !self.is_visible() {
            return false;
        }
        match self.capture() {
            Capture::All => true,
            Capture::None => false,
            Capture::Hover => self.keyboard_wanted.load(Ordering::Acquire),
        }
    }
}

/// Wakes a dedicated GPUI thread early when input or a task arrives.
#[derive(Default)]
pub(crate) struct Waker {
    pending: Mutex<bool>,
    condvar: Condvar,
}

impl Waker {
    pub(crate) fn wake(&self) {
        *self.pending.lock() = true;
        self.condvar.notify_one();
    }

    pub(crate) fn wait(&self, timeout: std::time::Duration) {
        let mut pending = self.pending.lock();
        if !*pending {
            self.condvar.wait_for(&mut pending, timeout);
        }
        *pending = false;
    }
}

const CELL: i32 = 8;

/// Coarse bitmap of the client pixels the last overlay frame painted.
#[derive(Default)]
pub(crate) struct HitGrid {
    columns: i32,
    rows: i32,
    cells: Vec<bool>,
}

impl HitGrid {
    pub(crate) fn from_scene(scene: &Scene, width: u32, height: u32) -> Self {
        let columns = (width as i32 + CELL - 1) / CELL;
        let rows = (height as i32 + CELL - 1) / CELL;
        let mut grid = Self {
            columns,
            rows,
            cells: vec![false; (columns * rows).max(0) as usize],
        };

        for quad in &scene.quads {
            let has_border = quad.border_widths.top.0 > 0.0
                || quad.border_widths.right.0 > 0.0
                || quad.border_widths.bottom.0 > 0.0
                || quad.border_widths.left.0 > 0.0;
            let border_visible = has_border && quad.border_color.a > 0.0;
            if quad.background.is_transparent() && !border_visible {
                continue;
            }
            grid.fill(quad.bounds.intersect(&quad.content_mask.bounds));
        }
        for sprite in &scene.monochrome_sprites {
            grid.fill(sprite.bounds.intersect(&sprite.content_mask.bounds));
        }
        for sprite in &scene.polychrome_sprites {
            grid.fill(sprite.bounds.intersect(&sprite.content_mask.bounds));
        }
        for underline in &scene.underlines {
            grid.fill(underline.bounds.intersect(&underline.content_mask.bounds));
        }
        grid
    }

    fn fill(&mut self, bounds: gpui::Bounds<gpui::ScaledPixels>) {
        let left = (bounds.origin.x.0 as i32 / CELL).max(0);
        let top = (bounds.origin.y.0 as i32 / CELL).max(0);
        let right = ((bounds.origin.x.0 + bounds.size.width.0).ceil() as i32 / CELL).min(self.columns - 1);
        let bottom = ((bounds.origin.y.0 + bounds.size.height.0).ceil() as i32 / CELL).min(self.rows - 1);
        if bounds.size.width.0 <= 0.0 || bounds.size.height.0 <= 0.0 {
            return;
        }
        for row in top..=bottom {
            let start = (row * self.columns + left) as usize;
            let end = (row * self.columns + right) as usize;
            if start <= end {
                self.cells[start..=end].fill(true);
            }
        }
    }

    pub(crate) fn contains(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 {
            return false;
        }
        let (column, row) = (x / CELL, y / CELL);
        if column >= self.columns || row >= self.rows {
            return false;
        }
        self.cells[(row * self.columns + column) as usize]
    }
}
