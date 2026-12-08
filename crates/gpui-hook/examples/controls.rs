//! Drives the overlay from GPUI: capture modes, hiding, and the builder options.
#![cfg(windows)]

use std::time::Duration;

use gpui::{
    AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_hook::{Capture, Overlay, OverlayHandle, Threading};

const VK_F8: u16 = 0x77;

struct Controls;

impl Render for Controls {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = cx.global::<OverlayHandle>().clone();
        let current = overlay.capture();
        let modes = [(Capture::Hover, "Hover"), (Capture::All, "All"), (Capture::None, "None for 5 s")];

        let panel = div()
            .absolute()
            .top(px(40.))
            .right(px(40.))
            .w(px(300.))
            .p(px(16.))
            .gap(px(12.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(rgb(0x1b1d24))
            .border_1()
            .border_color(rgb(0x363a48))
            .text_color(rgb(0xe6e7ec))
            .text_size(px(14.))
            .child(div().text_size(px(18.)).child("Overlay controls"))
            .child(row("API", format!("{:?}", overlay.backend())))
            .child(row("Threading", format!("{:?}", overlay.threading())))
            .child(row("Toggle key", format!("{:#04x}", overlay.toggle_key())))
            .child(div().text_color(rgb(0x9a9fb0)).child("Capture"))
            .child(div().flex().gap(px(6.)).children(modes.map(|(mode, label)| {
                let overlay = overlay.clone();
                button(SharedString::new_static(label), mode == current).on_click(cx.listener(move |_, _, _, cx| {
                    let previous = overlay.capture();
                    overlay.set_capture(mode);
                    cx.notify();
                    if mode == Capture::None {
                        // Display-only means this panel can't be clicked, so come back on a timer.
                        let overlay = overlay.clone();
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(5)).await;
                            overlay.set_capture(previous);
                            this.update(cx, |_, cx| cx.notify()).ok();
                        })
                        .detach();
                    }
                }))
            })))
            .child(button("Hide until F8".into(), false).on_click(move |_, _, _| overlay.set_visible(false)));

        div().size_full().child(panel)
    }
}

fn row(label: &'static str, value: String) -> impl IntoElement {
    div()
        .flex()
        .justify_between()
        .child(div().text_color(rgb(0x9a9fb0)).child(label))
        .child(value)
}

fn button(label: SharedString, selected: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(label.clone())
        .px(px(10.))
        .py(px(6.))
        .rounded(px(6.))
        .bg(if selected { rgb(0x5865f2) } else { rgb(0x2a2d38) })
        .hover(|style| style.bg(rgb(0x6d78ff)))
        .cursor_pointer()
        .child(label)
}

fn overlay() -> Overlay {
    Overlay::new(|_window, cx| cx.new(|_| Controls))
        .toggle_key(VK_F8)
        // Dedicated keeps GPUI off the host's render thread; RenderThread is the default.
        .threading(Threading::Dedicated)
        .log_level(gpui_hook::log::LevelFilter::Debug)
}

gpui_hook::entry!(overlay());
