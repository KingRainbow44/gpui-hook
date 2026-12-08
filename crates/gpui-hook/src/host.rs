use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use gpui::{
    AnyWindowHandle, App, Application, ApplicationHandle, AssetSource, Bounds, DevicePixels, FocusHandle,
    PlatformInput, PlatformTextSystem, Point, SharedString, Size, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, px, size,
};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};

use crate::control::OverlayHandle;
use crate::dispatcher::HookDispatcher;
use crate::platform::HookPlatform;
use crate::render::{OverlayRenderer, TargetMode};
use crate::shared::{Capture, InputEvent, Shared};
use crate::window::WindowInner;

pub(crate) type RootBuilder = Box<dyn FnOnce(&mut App, WindowOptions) -> Result<AnyWindowHandle> + Send>;
pub(crate) type Setup = Box<dyn FnOnce(&mut App) + Send>;

/// Everything the user handed the builder, consumed when the GPUI app launches.
pub(crate) struct Launch {
    pub(crate) root: RootBuilder,
    pub(crate) setup: Option<Setup>,
    pub(crate) assets: Option<Box<dyn AssetSource>>,
    pub(crate) text_system: Arc<dyn PlatformTextSystem>,
    pub(crate) handle: OverlayHandle,
}

/// The running GPUI app, driven one frame at a time by whoever owns its thread.
pub(crate) struct Host {
    app: ApplicationHandle,
    dispatcher: Arc<HookDispatcher>,
    shared: Arc<Shared>,
    renderer: Rc<RefCell<OverlayRenderer>>,
    window: Rc<WindowInner>,
    was_visible: bool,
    swallow_char: bool,
}

impl Host {
    /// Starts GPUI on the calling thread, rendering with `device`.
    pub(crate) fn launch(
        launch: Launch,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        mode: TargetMode,
        shared: Arc<Shared>,
        client: Size<DevicePixels>,
        scale: f32,
    ) -> Result<Self> {
        let dispatcher = Arc::new(HookDispatcher::new(shared.clone()));
        let mut renderer = OverlayRenderer::new(device, context, mode).context("creating the overlay renderer")?;
        renderer.resize(client)?;
        let renderer = Rc::new(RefCell::new(renderer));
        shared.set_scale(scale);

        let platform = Rc::new(HookPlatform::new(
            dispatcher.clone(),
            launch.text_system,
            shared.clone(),
            renderer.clone(),
            client,
            scale,
        ));
        let mut application = Application::with_platform(platform.clone());
        if let Some(assets) = launch.assets {
            application = application.with_assets(BoxedAssets(assets));
        }

        let logical = size(px(client.width.0 as f32 / scale), px(client.height.0 as f32 / scale));
        let opened: Rc<RefCell<Option<Result<AnyWindowHandle>>>> = Rc::default();
        let app = application.run_embedded({
            let opened = opened.clone();
            let Launch { root, setup, handle, .. } = launch;
            move |cx| {
                cx.set_global(handle);
                if let Some(setup) = setup {
                    setup(cx);
                }
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(Point::default(), logical))),
                    titlebar: None,
                    focus: true,
                    show: true,
                    kind: WindowKind::Normal,
                    is_movable: false,
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                };
                *opened.borrow_mut() = Some(root(cx, options));
            }
        });
        opened
            .borrow_mut()
            .take()
            .ok_or_else(|| anyhow!("the app never finished launching"))?
            .context("opening the overlay window")?;
        let window = platform.window().ok_or_else(|| anyhow!("GPUI opened no window"))?;
        log::info!("GPUI launched at {}x{} (scale {scale})", client.width.0, client.height.0);

        Ok(Self {
            app,
            dispatcher,
            shared,
            renderer,
            window,
            was_visible: false,
            swallow_char: false,
        })
    }

    pub(crate) fn renderer(&self) -> std::cell::Ref<'_, OverlayRenderer> {
        self.renderer.borrow()
    }

    /// Runs tasks, delivers input, follows the client size and, if `draw`, draws what changed.
    pub(crate) fn frame(&mut self, client: Size<DevicePixels>, scale: f32, draw: bool) {
        self.dispatcher.run_foreground(Duration::from_millis(4));
        if client != self.window.device_size() || scale != self.window.scale() {
            self.shared.set_scale(scale);
            self.window.resize(client, scale);
        }
        self.deliver_input();

        if draw {
            let visible = self.shared.is_visible();
            if visible {
                self.window.request_frame(!self.was_visible);
            }
            self.was_visible = visible;
        }
        self.track_focus();
    }

    /// Rebuilds GPU objects after the host app swapped devices.
    pub(crate) fn device_lost(&mut self, device: &ID3D11Device, context: &ID3D11DeviceContext) -> Result<()> {
        self.renderer.borrow_mut().handle_device_lost(device, context)?;
        self.was_visible = false;
        Ok(())
    }

    fn deliver_input(&mut self) {
        let events = std::mem::take(&mut *self.shared.events.lock());
        for event in events {
            let swallow_char = std::mem::take(&mut self.swallow_char);
            match event {
                InputEvent::Platform(input) => self.deliver(input),
                InputEvent::Char(text) => {
                    if !swallow_char {
                        self.window.insert_text(&text);
                    }
                }
                InputEvent::Active(active) => self.window.set_active(active),
            }
        }
    }

    fn deliver(&mut self, input: PlatformInput) {
        log::trace!("deliver {input:?}");
        let missed_overlay = match &input {
            PlatformInput::MouseDown(event) => !self.hits_overlay(event.position),
            _ => false,
        };
        let key_down = matches!(input, PlatformInput::KeyDown(_));
        let focused = if missed_overlay { self.focused() } else { None };
        let result = self.window.dispatch(input);
        if key_down {
            // The host app already translated a key we handled, so drop the WM_CHAR it produced.
            self.swallow_char = !result.propagate;
        }
        // A click GPUI used to focus something the hit grid missed isn't a click outside.
        if missed_overlay && self.focused() == focused {
            let handle = self.window.handle;
            self.app.update(|cx| {
                let _ = handle.update(cx, |_, window, cx| window.blur(cx));
            });
        }
    }

    fn hits_overlay(&self, position: Point<gpui::Pixels>) -> bool {
        if self.shared.capture() == Capture::All {
            return true;
        }
        let scale = self.window.scale();
        let x = (position.x.as_f32() * scale) as i32;
        let y = (position.y.as_f32() * scale) as i32;
        self.shared.hits.read().contains(x, y)
    }

    fn focused(&self) -> Option<FocusHandle> {
        let handle = self.window.handle;
        self.app
            .update(|cx| handle.update(cx, |_, window, cx| window.focused(cx)).ok().flatten())
    }

    fn track_focus(&self) {
        let focused = self.focused().is_some();
        self.shared.keyboard_wanted.store(focused, std::sync::atomic::Ordering::Release);
    }
}

/// Hosts the user's root view and stretches it over the whole client area.
struct BoxedAssets(Box<dyn AssetSource>);

impl AssetSource for BoxedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        self.0.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        self.0.list(path)
    }
}
