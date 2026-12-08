use std::cell::{Cell, RefCell};
use std::num::NonZeroIsize;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui::{
    AnyWindowHandle, Bounds, Capslock, DevicePixels, DispatchEventResult, GpuSpecs, Modifiers, Pixels,
    PlatformAtlas, PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformWindow, Point, PromptButton,
    PromptLevel, RequestFrameOptions, Scene, Size, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowControlArea, WindowVisibility, px, size,
};
use raw_window_handle as rwh;
use windows::Win32::Foundation::HWND;

use crate::display::HookDisplay;
use crate::render::OverlayRenderer;
use crate::shared::{HitGrid, Shared};

type Callback<T> = Cell<Option<T>>;
type ResizeCallback = Box<dyn FnMut(Size<Pixels>, f32)>;

#[derive(Default)]
struct Callbacks {
    request_frame: Callback<Box<dyn FnMut(RequestFrameOptions)>>,
    input: Callback<Box<dyn FnMut(PlatformInput) -> DispatchEventResult>>,
    active_status_change: Callback<Box<dyn FnMut(bool)>>,
    hover_status_change: Callback<Box<dyn FnMut(bool)>>,
    resize: Callback<ResizeCallback>,
}

struct State {
    device_size: Size<DevicePixels>,
    scale: f32,
    mouse_position: Point<Pixels>,
    modifiers: Modifiers,
    capslock: Capslock,
    active: bool,
    hovered: bool,
    input_handler: Option<PlatformInputHandler>,
}

/// The one GPUI window, covering the host's client area.
pub(crate) struct WindowInner {
    pub(crate) handle: AnyWindowHandle,
    shared: Arc<Shared>,
    renderer: Rc<RefCell<OverlayRenderer>>,
    display: Rc<HookDisplay>,
    state: RefCell<State>,
    callbacks: Callbacks,
}

impl WindowInner {
    pub(crate) fn new(
        handle: AnyWindowHandle,
        shared: Arc<Shared>,
        renderer: Rc<RefCell<OverlayRenderer>>,
        display: Rc<HookDisplay>,
        device_size: Size<DevicePixels>,
        scale: f32,
    ) -> Self {
        Self {
            handle,
            shared,
            renderer,
            display,
            state: RefCell::new(State {
                device_size,
                scale,
                mouse_position: Point::default(),
                modifiers: Modifiers::default(),
                capslock: Capslock::default(),
                active: true,
                hovered: false,
                input_handler: None,
            }),
            callbacks: Callbacks::default(),
        }
    }

    pub(crate) fn device_size(&self) -> Size<DevicePixels> {
        self.state.borrow().device_size
    }

    pub(crate) fn scale(&self) -> f32 {
        self.state.borrow().scale
    }

    /// Asks GPUI for a frame; it only draws when something changed or `force` is set.
    pub(crate) fn request_frame(&self, force: bool) {
        with_callback(&self.callbacks.request_frame, |callback| {
            callback(RequestFrameOptions {
                require_presentation: false,
                force_render: force,
                ..Default::default()
            })
        });
    }

    pub(crate) fn dispatch(&self, input: PlatformInput) -> DispatchEventResult {
        {
            let mut state = self.state.borrow_mut();
            match &input {
                PlatformInput::MouseMove(event) => {
                    state.mouse_position = event.position;
                    state.modifiers = event.modifiers;
                }
                PlatformInput::MouseDown(event) => state.mouse_position = event.position,
                PlatformInput::MouseUp(event) => state.mouse_position = event.position,
                PlatformInput::ModifiersChanged(event) => {
                    state.modifiers = event.modifiers;
                    state.capslock = event.capslock;
                }
                PlatformInput::KeyDown(event) => state.modifiers = event.keystroke.modifiers,
                _ => {}
            }
        }
        match input {
            PlatformInput::MouseMove(_) | PlatformInput::MouseDown(_) | PlatformInput::MouseUp(_) => self.set_hovered(true),
            PlatformInput::MouseExited(_) => self.set_hovered(false),
            _ => {}
        }
        with_callback(&self.callbacks.input, |callback| callback(input)).unwrap_or_default()
    }

    /// Types `text` into the focused text input, if any.
    pub(crate) fn insert_text(&self, text: &str) {
        let handler = self.state.borrow_mut().input_handler.take();
        let Some(mut handler) = handler else { return };
        handler.replace_text_in_range(None, text);
        let mut state = self.state.borrow_mut();
        if state.input_handler.is_none() {
            state.input_handler = Some(handler);
        }
    }

    pub(crate) fn set_active(&self, active: bool) {
        if std::mem::replace(&mut self.state.borrow_mut().active, active) != active {
            with_callback(&self.callbacks.active_status_change, |callback| callback(active));
        }
    }

    fn set_hovered(&self, hovered: bool) {
        if std::mem::replace(&mut self.state.borrow_mut().hovered, hovered) != hovered {
            with_callback(&self.callbacks.hover_status_change, |callback| callback(hovered));
        }
    }

    pub(crate) fn resize(&self, device_size: Size<DevicePixels>, scale: f32) {
        {
            let mut state = self.state.borrow_mut();
            if state.device_size == device_size && state.scale == scale {
                return;
            }
            state.device_size = device_size;
            state.scale = scale;
        }
        self.display.set_size(logical_size(device_size, scale));
        // Present mustn't open a handle the resize is about to free.
        *self.shared.frame.lock() = None;
        if let Err(error) = self.renderer.borrow_mut().resize(device_size) {
            log::error!("couldn't resize the overlay target: {error:#}");
        }
        let logical = logical_size(device_size, scale);
        with_callback(&self.callbacks.resize, |callback| callback(logical, scale));
    }
}

/// Takes the callback out while it runs, since GPUI may call back into the window.
fn with_callback<T, R>(slot: &Callback<T>, f: impl FnOnce(&mut T) -> R) -> Option<R> {
    let mut callback = slot.take()?;
    let result = f(&mut callback);
    let replaced = slot.take();
    slot.set(replaced.or(Some(callback)));
    Some(result)
}

fn logical_size(device_size: Size<DevicePixels>, scale: f32) -> Size<Pixels> {
    size(px(device_size.width.0 as f32 / scale), px(device_size.height.0 as f32 / scale))
}

pub(crate) struct HookWindow(pub(crate) Rc<WindowInner>);

impl rwh::HasWindowHandle for HookWindow {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        let hwnd = NonZeroIsize::new(self.0.shared.hwnd.load(Ordering::Acquire) as isize)
            .ok_or(rwh::HandleError::Unavailable)?;
        let raw = rwh::RawWindowHandle::Win32(rwh::Win32WindowHandle::new(hwnd));
        // SAFETY: the host owns the window and it outlives the overlay.
        Ok(unsafe { rwh::WindowHandle::borrow_raw(raw) })
    }
}

impl rwh::HasDisplayHandle for HookWindow {
    fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
        Ok(rwh::DisplayHandle::windows())
    }
}

impl PlatformWindow for HookWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        let state = self.0.state.borrow();
        Bounds::new(Point::default(), logical_size(state.device_size, state.scale))
    }

    fn is_maximized(&self) -> bool {
        false
    }

    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds())
    }

    fn content_size(&self) -> Size<Pixels> {
        self.bounds().size
    }

    fn resize(&mut self, _size: Size<Pixels>) {}

    fn scale_factor(&self) -> f32 {
        self.0.state.borrow().scale
    }

    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Dark
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(self.0.display.clone())
    }

    fn mouse_position(&self) -> Point<Pixels> {
        self.0.state.borrow().mouse_position
    }

    fn modifiers(&self) -> Modifiers {
        self.0.state.borrow().modifiers
    }

    fn capslock(&self) -> Capslock {
        self.0.state.borrow().capslock
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.0.state.borrow_mut().input_handler = Some(input_handler);
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.state.borrow_mut().input_handler.take()
    }

    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<futures::channel::oneshot::Receiver<usize>> {
        None
    }

    fn activate(&self) {}

    fn is_active(&self) -> bool {
        self.0.state.borrow().active
    }

    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
    }

    fn is_hovered(&self) -> bool {
        self.0.state.borrow().hovered
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Transparent
    }

    fn set_title(&mut self, _title: &str) {}

    fn set_background_appearance(&self, _background_appearance: WindowBackgroundAppearance) {}

    fn minimize(&self) {}

    fn zoom(&self) {}

    fn toggle_fullscreen(&self) {}

    fn is_fullscreen(&self) -> bool {
        false
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.callbacks.request_frame.set(Some(callback));
    }

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.0.callbacks.input.set(Some(callback));
    }

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.callbacks.active_status_change.set(Some(callback));
    }

    fn on_visibility_change(&self, _callback: Box<dyn FnMut(WindowVisibility)>) {}

    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.callbacks.hover_status_change.set(Some(callback));
    }

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.callbacks.resize.set(Some(callback));
    }

    fn on_moved(&self, _callback: Box<dyn FnMut()>) {}

    fn on_display_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn on_should_close(&self, _callback: Box<dyn FnMut() -> bool>) {}

    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {}

    fn on_close(&self, _callback: Box<dyn FnOnce()>) {}

    fn on_appearance_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn draw(&self, scene: &Scene) {
        let mut renderer = self.0.renderer.borrow_mut();
        if let Err(error) = renderer.draw(scene) {
            log::error!("overlay draw failed: {error:#}");
            *self.0.shared.hits.write() = HitGrid::default();
            return;
        }
        let device_size = renderer.size();
        *self.0.shared.hits.write() =
            HitGrid::from_scene(scene, device_size.width.0 as u32, device_size.height.0 as u32);
        if let Some(frame) = renderer.shared_frame() {
            *self.0.shared.frame.lock() = Some(frame);
        }
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.renderer.borrow().sprite_atlas()
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }

    fn get_raw_handle(&self) -> HWND {
        HWND(self.0.shared.hwnd.load(Ordering::Acquire) as _)
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.0.renderer.borrow().gpu_specs()
    }

    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}
}
