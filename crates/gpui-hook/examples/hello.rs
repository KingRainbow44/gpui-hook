//! Smallest overlay: a card with a click counter.
#![cfg(windows)]

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_hook::{Overlay, OverlayHandle, Threading};

struct Hello {
    clicks: u32,
}

impl Render for Hello {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = cx.global::<OverlayHandle>();
        let (backend, threading) = (overlay.backend(), overlay.threading());
        div().size_full().child(
            div()
                .id("card")
                .absolute()
                .top(px(40.))
                .left(px(40.))
                .w(px(320.))
                .p(px(16.))
                .gap(px(10.))
                .flex()
                .flex_col()
                .rounded(px(12.))
                .bg(rgb(0x1d1f27))
                .border_1()
                .border_color(rgb(0x3a3f4f))
                .text_color(rgb(0xe8e9ee))
                .text_size(px(15.))
                .child(div().text_size(px(20.)).child("Hello from GPUI"))
                .child(format!("{backend:?}, {threading:?}. Insert hides me."))
                .child(
                    div()
                        .id("button")
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(rgb(0x5865f2))
                        .hover(|style| style.bg(rgb(0x6d78ff)))
                        .active(|style| style.bg(rgb(0x4752c4)))
                        .cursor_pointer()
                        .child(format!("Clicked {} times", self.clicks))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            this.clicks += 1;
                            cx.notify();
                        })),
                ),
        )
    }
}

fn overlay() -> Overlay {
    // HELLO_THREADING=dedicated tries the own-thread mode without a rebuild.
    let threading = match std::env::var("HELLO_THREADING").as_deref() {
        Ok("dedicated") => Threading::Dedicated,
        _ => Threading::RenderThread,
    };
    Overlay::new(|_window, cx| cx.new(|_| Hello { clicks: 0 })).threading(threading)
}

gpui_hook::entry!(overlay());
