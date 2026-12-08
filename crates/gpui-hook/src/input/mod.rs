mod keys;

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::{Arc, Once, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection, PlatformInput,
    Point, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point, px,
};
use minhook::MinHook;
use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Input::{GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, s, w};

use crate::shared::{Capture, InputEvent, Shared};

use keys::current_modifiers;

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
static ORIGINAL_PROC: AtomicIsize = AtomicIsize::new(0);
static SUBCLASSED: Mutex<Option<isize>> = Mutex::new(None);
static SUBCLASS_FAILED: AtomicBool = AtomicBool::new(false);
static SET_CURSOR: AtomicUsize = AtomicUsize::new(0);
/// The last pointer the host chose outside the overlay, worn over it too.
static HOST_CURSOR: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static WINDOW_THREAD: RefCell<WindowThread> = RefCell::new(WindowThread::default());
}

/// Input state owned by the host's window thread.
#[derive(Default)]
struct WindowThread {
    keys: keys::Keys,
    clicks: ClickTracker,
    held: Vec<MouseButton>,
    swallow_char: bool,
    tracking_leave: bool,
    cursor_forced: Option<ForcedCursor>,
    cursor_stale: bool,
}

/// What we changed to show the cursor, so hiding the overlay can put it back.
struct ForcedCursor {
    shows: i32,
    clip: Option<RECT>,
}

/// Subclasses the host window so its input reaches the overlay first.
pub(crate) fn attach(shared: &Arc<Shared>, hwnd: HWND) {
    let _ = SHARED.set(shared.clone());
    if shared.host_cursor {
        hook_set_cursor();
    }
    let mut subclassed = SUBCLASSED.lock();
    if *subclassed == Some(hwnd.0 as isize) {
        return;
    }
    let ours = wnd_proc as *const () as isize;
    if let Some(previous) = subclassed.take() {
        let previous = HWND(previous as _);
        // Restoring under someone who subclassed on top of us would cut them out.
        if unsafe { GetWindowLongPtrW(previous, GWLP_WNDPROC) } == ours {
            unsafe { SetWindowLongPtrW(previous, GWLP_WNDPROC, ORIGINAL_PROC.load(Ordering::Acquire)) };
        }
    }
    // Stored before the swap, or the first message could call a null original.
    ORIGINAL_PROC.store(unsafe { GetWindowLongPtrW(hwnd, GWLP_WNDPROC) }, Ordering::Release);
    let original = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, ours) };
    if original == 0 {
        if !SUBCLASS_FAILED.swap(true, Ordering::Relaxed) {
            log::error!("couldn't subclass the host window: {}", windows::core::Error::from_thread());
        }
        return;
    }
    ORIGINAL_PROC.store(original, Ordering::Release);
    shared.hwnd.store(hwnd.0 as usize, Ordering::Release);
    *subclassed = Some(hwnd.0 as isize);
    log::info!("subclassed host window {:#x}", hwnd.0 as usize);
}

/// Pokes the window thread so it applies a visibility change made elsewhere.
pub(crate) fn nudge(shared: &Shared) {
    let hwnd = shared.hwnd.load(Ordering::Acquire);
    if hwnd != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(hwnd as _)), WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

/// Gives the cursor back, then leaves every message to the host from here on.
pub(crate) fn detach(shared: &Shared) {
    let hwnd = HWND(shared.hwnd.load(Ordering::Acquire) as _);
    if !hwnd.is_invalid() {
        // Synchronous, so the window thread undoes its ShowCursor and clip before we stop.
        let _ = unsafe { SendMessageTimeoutW(hwnd, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None) };
    }
    shared.stopped.store(true, Ordering::Release);
    let subclassed = SUBCLASSED.lock();
    if let Some(window) = *subclassed
        && unsafe { GetWindowLongPtrW(HWND(window as _), GWLP_WNDPROC) } == wnd_proc as *const () as isize
    {
        unsafe { SetWindowLongPtrW(HWND(window as _), GWLP_WNDPROC, ORIGINAL_PROC.load(Ordering::Acquire)) };
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // Someone may have subclassed on top of us, so we can't always leave the chain.
    if SHARED.get().is_some_and(|shared| shared.is_stopped()) {
        return call_original(hwnd, msg, wparam, lparam);
    }
    if msg == WM_SETCURSOR
        && let Some(shared) = SHARED.get().filter(|shared| shared.host_cursor)
    {
        return host_set_cursor(shared, hwnd, msg, wparam, lparam);
    }
    let handled = std::panic::catch_unwind(|| {
        let shared = SHARED.get()?;
        WINDOW_THREAD.with_borrow_mut(|thread| thread.handle(shared, hwnd, msg, wparam, lparam))
    });
    match handled {
        Ok(Some(result)) => result,
        Ok(None) => call_original(hwnd, msg, wparam, lparam),
        Err(_) => {
            log::error!("input handler panicked on message {msg:#x}");
            call_original(hwnd, msg, wparam, lparam)
        }
    }
}

/// Wears the host's cursor over the overlay; outside it the host handles WM_SETCURSOR itself.
fn host_set_cursor(shared: &Shared, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let in_client = (lparam.0 & 0xFFFF) as u32 == HTCLIENT;
    if !in_client || !over_overlay(shared, hwnd) {
        // Outside any borrow: the host may send itself messages from here.
        let result = call_original(hwnd, msg, wparam, lparam);
        // Border resize arrows aren't the host's pick.
        if in_client {
            record(unsafe { GetCursor() });
        }
        return result;
    }
    // Skipping the host keeps DefWindowProc from flashing the class arrow first.
    let host = HCURSOR(HOST_CURSOR.load(Ordering::Relaxed) as _);
    let worn = !host.is_invalid() && {
        original_set_cursor(host);
        unsafe { GetCursor() == host }
    };
    if !worn {
        HOST_CURSOR.store(0, Ordering::Relaxed);
        load_cursor(shared);
    }
    LRESULT(1)
}

fn over_overlay(shared: &Shared, hwnd: HWND) -> bool {
    // Cheap checks first, SetCursor runs this on every call.
    shared.is_visible()
        && shared.capture() != Capture::None
        && cursor_in_client(hwnd).is_some_and(|(x, y)| shared.wants_mouse_at(x, y))
}

/// Hooks SetCursor, guarding against hosts that call it outside WM_SETCURSOR.
fn hook_set_cursor() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let hooked = unsafe { GetModuleHandleW(w!("user32.dll")) }
            .ok()
            .and_then(|user32| unsafe { GetProcAddress(user32, s!("SetCursor")) })
            .ok_or(None)
            .and_then(|target| {
                let target = target as *mut c_void;
                let original = unsafe { MinHook::create_hook(target, set_cursor as *mut c_void) }.map_err(Some)?;
                SET_CURSOR.store(original as usize, Ordering::Release);
                unsafe { MinHook::enable_hook(target) }.map_err(Some)
            });
        if let Err(status) = hooked {
            log::error!("couldn't hook SetCursor ({status:?}), the overlay falls back to the WM_SETCURSOR seed");
        }
    });
}

/// Swaps whatever cursor the host sets over the overlay for its own.
unsafe extern "system" fn set_cursor(cursor: HCURSOR) -> HCURSOR {
    let window = SHARED.get().map(|shared| (shared, HWND(shared.hwnd.load(Ordering::Acquire) as _)));
    // Other threads (IME, other overlays) don't get to pick the host's cursor.
    let on_host = |hwnd: HWND| unsafe { GetWindowThreadProcessId(hwnd, None) == GetCurrentThreadId() };
    let live = |&(shared, hwnd): &(&Arc<Shared>, HWND)| !shared.is_stopped() && !hwnd.is_invalid() && on_host(hwnd);
    let Some((shared, hwnd)) = window.filter(live) else {
        return original_set_cursor(cursor);
    };
    if !over_overlay(shared, hwnd) {
        record(cursor);
        return original_set_cursor(cursor);
    }
    let host = HOST_CURSOR.load(Ordering::Relaxed);
    if host == 0 {
        // Adopt the first real pick, or it alternates with the arrow.
        record(cursor);
        return original_set_cursor(cursor);
    }
    let previous = original_set_cursor(HCURSOR(host as _));
    // A destroyed handle fails and leaves the old cursor up, so wear the incoming one.
    if unsafe { GetCursor() }.0 as isize != host {
        if !record(cursor) {
            HOST_CURSOR.store(0, Ordering::Relaxed);
        }
        return original_set_cursor(cursor);
    }
    previous
}

/// SetCursor past our detour, so our own picks are never recorded as the host's.
fn original_set_cursor(cursor: HCURSOR) -> HCURSOR {
    match SET_CURSOR.load(Ordering::Acquire) {
        0 => unsafe { SetCursor(Some(cursor)) },
        trampoline => {
            // SAFETY: a nonzero SET_CURSOR is the trampoline MinHook made for SetCursor.
            let original: unsafe extern "system" fn(HCURSOR) -> HCURSOR = unsafe { std::mem::transmute(trampoline) };
            unsafe { original(cursor) }
        }
    }
}

/// Stores the cursor as the host's, unless it's null or the shared arrow.
fn record(cursor: HCURSOR) -> bool {
    let pick = !cursor.is_invalid() && Some(cursor) != system_arrow();
    if pick {
        HOST_CURSOR.store(cursor.0 as isize, Ordering::Relaxed);
    }
    pick
}

/// The shared IDC_ARROW, so an explicit SetCursor(arrow) doesn't replace the host's pick.
fn system_arrow() -> Option<HCURSOR> {
    static ARROW: OnceLock<isize> = OnceLock::new();
    let arrow = *ARROW.get_or_init(|| unsafe { LoadCursorW(None, IDC_ARROW) }.map_or(0, |arrow| arrow.0 as isize));
    (arrow != 0).then_some(HCURSOR(arrow as _))
}

fn call_original(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let original = ORIGINAL_PROC.load(Ordering::Acquire);
    // SAFETY: original is the WNDPROC SetWindowLongPtrW handed back for this window.
    unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(original), hwnd, msg, wparam, lparam) }
}

const SWALLOW: Option<LRESULT> = Some(LRESULT(0));

impl WindowThread {
    fn handle(&mut self, shared: &Shared, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        self.sync_cursor(shared);
        // Hosts re-hide the cursor in their own handlers, so we redo ours after them.
        if matches!(msg, WM_ACTIVATE | WM_SETFOCUS | WM_SIZE) && self.cursor_forced.is_some() {
            self.cursor_stale = true;
            nudge(shared);
        }
        if msg == WM_NULL && self.cursor_stale && unsafe { GetForegroundWindow() } == hwnd {
            self.cursor_stale = false;
            self.force_cursor();
        }
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => self.key_down(shared, wparam, lparam),
            WM_KEYUP | WM_SYSKEYUP => self.key_up(shared, wparam, lparam),
            WM_CHAR | WM_SYSCHAR => {
                if std::mem::take(&mut self.swallow_char) {
                    return SWALLOW;
                }
                if !shared.wants_keyboard() {
                    return None;
                }
                if let Some(text) = self.keys.char(wparam) {
                    shared.push(InputEvent::Char(text));
                }
                SWALLOW
            }
            WM_MOUSEMOVE => self.mouse_move(shared, hwnd, wparam, lparam),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => self.mouse_down(shared, MouseButton::Left, lparam),
            WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => self.mouse_down(shared, MouseButton::Right, lparam),
            WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => self.mouse_down(shared, MouseButton::Middle, lparam),
            WM_XBUTTONDOWN | WM_XBUTTONDBLCLK => self.mouse_down(shared, xbutton(wparam)?, lparam),
            WM_LBUTTONUP => self.mouse_up(shared, MouseButton::Left, lparam),
            WM_RBUTTONUP => self.mouse_up(shared, MouseButton::Right, lparam),
            WM_MBUTTONUP => self.mouse_up(shared, MouseButton::Middle, lparam),
            WM_XBUTTONUP => self.mouse_up(shared, xbutton(wparam)?, lparam),
            WM_MOUSEWHEEL => self.wheel(shared, hwnd, wparam, lparam, false),
            WM_MOUSEHWHEEL => self.wheel(shared, hwnd, wparam, lparam, true),
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                if shared.is_visible() {
                    shared.push(InputEvent::Platform(PlatformInput::MouseExited(MouseExitEvent {
                        position: Point::default(),
                        pressed_button: None,
                        modifiers: current_modifiers(),
                    })));
                }
                None
            }
            WM_SETCURSOR => {
                let in_client = (lparam.0 & 0xFFFF) as u32 == HTCLIENT;
                let (x, y) = cursor_in_client(hwnd)?;
                if in_client && !shared.host_cursor && shared.wants_mouse_at(x, y) {
                    apply_cursor(shared);
                    return Some(LRESULT(1));
                }
                None
            }
            WM_INPUT => raw_input(shared, hwnd, msg, wparam, lparam),
            WM_SETFOCUS => {
                // GPUI only sees key-ups while it has the keyboard, so resync its modifiers.
                shared.push(InputEvent::Platform(self.keys.resync()));
                shared.push(InputEvent::Active(true));
                None
            }
            WM_KILLFOCUS => {
                self.release_mouse(shared);
                shared.push(InputEvent::Active(false));
                None
            }
            WM_CAPTURECHANGED => {
                self.release_mouse(shared);
                None
            }
            WM_ACTIVATEAPP if wparam.0 == 0 => {
                self.release_mouse(shared);
                None
            }
            WM_SIZE => {
                shared.waker.wake();
                None
            }
            _ => None,
        }
    }

    fn key_down(&mut self, shared: &Shared, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if wparam.0 as u16 == shared.toggle_key {
            // TranslateMessage already queued its WM_CHAR, so that gets swallowed too.
            self.swallow_char = true;
            let repeat = lparam.0 & (1 << 30) != 0;
            if !repeat {
                let visible = !shared.is_visible();
                shared.visible.store(visible, Ordering::Release);
                shared.waker.wake();
                self.sync_cursor(shared);
                log::info!("overlay {}", if visible { "shown" } else { "hidden" });
            }
            return SWALLOW;
        }
        self.swallow_char = false;
        if !shared.wants_keyboard() {
            return None;
        }
        if let Some(input) = self.keys.key_down(wparam, lparam) {
            shared.push(InputEvent::Platform(input));
        }
        SWALLOW
    }

    fn key_up(&mut self, shared: &Shared, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        self.swallow_char = false;
        if wparam.0 as u16 == shared.toggle_key {
            return SWALLOW;
        }
        if shared.wants_keyboard()
            && let Some(input) = self.keys.key_up(wparam, lparam)
        {
            shared.push(InputEvent::Platform(input));
        }
        // Releases always reach the host, so nothing stays held there.
        None
    }

    fn mouse_move(&mut self, shared: &Shared, hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if !shared.is_visible() || shared.capture() == Capture::None {
            return None;
        }
        if !self.tracking_leave {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            self.tracking_leave = unsafe { TrackMouseEvent(&mut track) }.is_ok();
        }
        let (x, y) = client_point(lparam);
        shared.push(InputEvent::Platform(PlatformInput::MouseMove(MouseMoveEvent {
            position: logical(shared, x, y),
            pressed_button: pressed_button(wparam),
            modifiers: current_modifiers(),
        })));
        if shared.wants_mouse_at(x, y) {
            apply_cursor(shared);
            return SWALLOW;
        }
        None
    }

    fn mouse_down(&mut self, shared: &Shared, button: MouseButton, lparam: LPARAM) -> Option<LRESULT> {
        if !shared.is_visible() || shared.capture() == Capture::None {
            return None;
        }
        let (x, y) = client_point(lparam);
        let over = shared.wants_mouse_at(x, y);
        let click_count = self.clicks.press(button, x, y);
        log::debug!("mouse down {button:?} at {x},{y} over={over}");
        shared.push(InputEvent::Platform(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: logical(shared, x, y),
            modifiers: current_modifiers(),
            click_count,
            first_mouse: false,
        })));
        if over {
            if !self.held.contains(&button) {
                self.held.push(button);
            }
            shared.mouse_held.store(true, Ordering::Release);
            return SWALLOW;
        }
        None
    }

    fn mouse_up(&mut self, shared: &Shared, button: MouseButton, lparam: LPARAM) -> Option<LRESULT> {
        let held = self.held.len();
        self.held.retain(|&pressed| pressed != button);
        // Only releases of presses we swallowed get swallowed, the host needs the rest.
        let ours = self.held.len() != held;
        shared.mouse_held.store(!self.held.is_empty(), Ordering::Release);
        if (shared.is_visible() || ours) && shared.capture() != Capture::None {
            let (x, y) = client_point(lparam);
            shared.push(InputEvent::Platform(PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: logical(shared, x, y),
                modifiers: current_modifiers(),
                click_count: self.clicks.count,
            })));
        }
        if ours { SWALLOW } else { None }
    }

    /// Forgets the presses we swallowed, for when their releases may never reach us.
    fn release_mouse(&mut self, shared: &Shared) {
        self.held.clear();
        shared.mouse_held.store(false, Ordering::Release);
    }

    fn wheel(&mut self, shared: &Shared, hwnd: HWND, wparam: WPARAM, lparam: LPARAM, horizontal: bool) -> Option<LRESULT> {
        let mut screen = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        let _ = unsafe { ScreenToClient(hwnd, &mut screen) };
        if !shared.wants_mouse_at(screen.x, screen.y) {
            return None;
        }
        let notches = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32 / WHEEL_DELTA as f32;
        let modifiers = current_modifiers();
        let delta = if horizontal {
            point(-notches * 3.0, 0.0)
        } else if modifiers.shift {
            point(notches * 3.0, 0.0)
        } else {
            point(0.0, notches * 3.0)
        };
        shared.push(InputEvent::Platform(PlatformInput::Scroll(ScrollEvent {
            position: logical(shared, screen.x, screen.y),
            delta: ScrollDelta::Lines(delta),
            modifiers,
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        })));
        SWALLOW
    }

    /// Shows and frees the cursor while the overlay is up and capturing, then puts it back.
    fn sync_cursor(&mut self, shared: &Shared) {
        let wanted = shared.is_visible() && shared.capture() != Capture::None;
        match (wanted, self.cursor_forced.is_some()) {
            (true, false) => {
                let mut clip = RECT::default();
                let clip = unsafe { GetClipCursor(&mut clip) }.ok().map(|()| clip);
                self.cursor_forced = Some(ForcedCursor { shows: 0, clip });
                self.force_cursor();
                // GPUI saw no key-ups while we were hidden, so resync its modifiers.
                shared.push(InputEvent::Platform(self.keys.resync()));
            }
            (false, true) => {
                let Some(forced) = self.cursor_forced.take() else { return };
                for _ in 0..forced.shows {
                    unsafe { ShowCursor(false) };
                }
                if let Some(clip) = forced.clip {
                    let _ = unsafe { ClipCursor(Some(&clip)) };
                }
            }
            _ => {}
        }
    }

    /// Shows and unclips the cursor, counting every show so hiding can undo them.
    fn force_cursor(&mut self) {
        let Some(forced) = self.cursor_forced.as_mut() else { return };
        // ShowCursor returns the new display count, the cursor shows at >= 0.
        for _ in 0..64 {
            forced.shows += 1;
            if unsafe { ShowCursor(true) } >= 0 {
                break;
            }
        }
        let _ = unsafe { ClipCursor(None) };
    }
}

fn raw_input(shared: &Shared, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    const RELEASES: u32 = RI_MOUSE_LEFT_BUTTON_UP
        | RI_MOUSE_RIGHT_BUTTON_UP
        | RI_MOUSE_MIDDLE_BUTTON_UP
        | RI_MOUSE_BUTTON_4_UP
        | RI_MOUSE_BUTTON_5_UP;
    // HID reports don't fit, so their read fails and they pass through.
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let read = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as _),
            RID_INPUT,
            Some((&raw mut raw).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX {
        return None;
    }
    // Releases always reach the host, so nothing stays held there.
    let block = match raw.header.dwType {
        t if t == RIM_TYPEMOUSE.0 => {
            let buttons = unsafe { raw.data.mouse.Anonymous.Anonymous.usButtonFlags } as u32;
            buttons & RELEASES == 0 && cursor_in_client(hwnd).is_some_and(|(x, y)| shared.wants_mouse_at(x, y))
        }
        t if t == RIM_TYPEKEYBOARD.0 => {
            let flags = unsafe { raw.data.keyboard.Flags } as u32;
            flags & RI_KEY_BREAK == 0 && shared.wants_keyboard()
        }
        _ => false,
    };
    if !block {
        return None;
    }
    // Raw input needs DefWindowProc to free its buffer even when we eat it.
    Some(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

fn apply_cursor(shared: &Shared) {
    if shared.host_cursor {
        return;
    }
    load_cursor(shared);
}

fn load_cursor(shared: &Shared) -> HCURSOR {
    let id = shared.cursor_id();
    let cursor = unsafe { LoadCursorW(None, PCWSTR(id as usize as *const u16)) }.ok();
    original_set_cursor(cursor.unwrap_or_default())
}

fn cursor_in_client(hwnd: HWND) -> Option<(i32, i32)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    unsafe { ScreenToClient(hwnd, &mut point) }.ok().ok()?;
    Some((point.x, point.y))
}

fn client_point(lparam: LPARAM) -> (i32, i32) {
    ((lparam.0 & 0xFFFF) as i16 as i32, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32)
}

fn logical(shared: &Shared, x: i32, y: i32) -> Point<gpui::Pixels> {
    let scale = shared.scale();
    point(px(x as f32 / scale), px(y as f32 / scale))
}

fn xbutton(wparam: WPARAM) -> Option<MouseButton> {
    match ((wparam.0 >> 16) & 0xFFFF) as u16 {
        XBUTTON1 => Some(MouseButton::Navigate(NavigationDirection::Back)),
        XBUTTON2 => Some(MouseButton::Navigate(NavigationDirection::Forward)),
        _ => None,
    }
}

fn pressed_button(wparam: WPARAM) -> Option<MouseButton> {
    let flags = wparam.0 as u32;
    let held = |flag: windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS| flags & flag.0 != 0;
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, MK_XBUTTON1, MK_XBUTTON2};
    if held(MK_LBUTTON) {
        Some(MouseButton::Left)
    } else if held(MK_RBUTTON) {
        Some(MouseButton::Right)
    } else if held(MK_MBUTTON) {
        Some(MouseButton::Middle)
    } else if held(MK_XBUTTON1) {
        Some(MouseButton::Navigate(NavigationDirection::Back))
    } else if held(MK_XBUTTON2) {
        Some(MouseButton::Navigate(NavigationDirection::Forward))
    } else {
        None
    }
}

/// Counts double and triple clicks the way the system settings define them.
#[derive(Default)]
struct ClickTracker {
    last: Option<(MouseButton, i32, i32, Instant)>,
    count: usize,
}

impl ClickTracker {
    fn press(&mut self, button: MouseButton, x: i32, y: i32) -> usize {
        let interval = Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64);
        let (slop_x, slop_y) = unsafe { (GetSystemMetrics(SM_CXDOUBLECLK) / 2, GetSystemMetrics(SM_CYDOUBLECLK) / 2) };
        let chained = self.last.is_some_and(|(last_button, last_x, last_y, at)| {
            last_button == button && (x - last_x).abs() <= slop_x && (y - last_y).abs() <= slop_y && at.elapsed() <= interval
        });
        self.count = if chained { self.count + 1 } else { 1 };
        self.last = Some((button, x, y, Instant::now()));
        self.count
    }
}
