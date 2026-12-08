// The backdrop stands in for host pixels, it isn't UI.
use std::time::Duration;

use gallery::gallery::{Gallery, transparent_root};
use gpui_kit::component::ThemeMode;
use gpui_kit::prelude::*;
use gpui_kit::*;

struct Scene {
    gallery: Entity<Gallery>,
}

impl Render for Scene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .child(backdrop())
            .child(div().absolute().inset_0().child(self.gallery.clone()))
    }
}

/// A fake host scene: dusk sky, sun, three ridges and drifting cloud bands.
fn backdrop() -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        // taste: allow gradient
        .bg(linear_gradient(
            180.,
            linear_color_stop(rgb(0x1b2a6b), 0.),
            linear_color_stop(rgb(0xf3a98a), 1.),
        ))
        .child(div().absolute().left(px(820.)).top(px(330.)).size(px(170.)).rounded_full().bg(rgb(0xffe3b0)))
        .child(
            div()
                .absolute()
                .inset_0()
                .with_animation(
                    "clouds",
                    Animation::new(Duration::from_secs(60)).repeat(),
                    |el, t| {
                        el.children((0..6).map(move |ix| {
                            let lane = ix as f32;
                            let x = ((t + lane * 0.17) % 1.) * 1700. - 300.;
                            div()
                                .absolute()
                                .left(px(x))
                                .top(px(60. + lane * 52.))
                                .w(px(260. + lane * 30.))
                                .h(px(18. + (ix % 3) as f32 * 8.))
                                .rounded_full()
                                .bg(rgba(0xfff4ea55))
                        }))
                    },
                ),
        )
        .child(canvas(|_, _, _| {}, |bounds, _, window, _| paint_ridges(bounds, window)).absolute().inset_0())
}

fn paint_ridges(bounds: Bounds<Pixels>, window: &mut Window) {
    let layers: [(&[(f32, f32)], u32); 3] = [
        (&[(0., 0.62), (0.12, 0.5), (0.25, 0.58), (0.4, 0.44), (0.55, 0.57), (0.7, 0.47), (0.85, 0.55), (1., 0.5)], 0x6a4f8acc),
        (&[(0., 0.72), (0.18, 0.63), (0.3, 0.7), (0.47, 0.6), (0.62, 0.69), (0.8, 0.62), (1., 0.7)], 0x3a2f63ee),
        (&[(0., 0.86), (0.2, 0.8), (0.42, 0.84), (0.65, 0.78), (0.85, 0.83), (1., 0.8)], 0x1a1838ff),
    ];
    let at = |x: f32, y: f32| {
        point(bounds.origin.x + bounds.size.width * x, bounds.origin.y + bounds.size.height * y)
    };
    for (points, color) in layers {
        let mut path = PathBuilder::fill();
        path.move_to(at(0., 1.));
        for &(x, y) in points {
            path.line_to(at(x, y));
        }
        path.line_to(at(1., 1.));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, rgba(color));
        }
    }
}

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        gallery::setup(cx);
        let bounds = Bounds::centered(None, size(px(1280.), px(720.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("gpui-hook gallery preview".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let gallery = cx.new(|cx| {
                let mut gallery = Gallery::new(window, cx);
                if let Ok(name) = std::env::var("PREVIEW_SECTION") {
                    gallery.open_section(&name, cx);
                }
                gallery
            });
            if std::env::var("PREVIEW_MODE").is_ok_and(|mode| mode == "light") {
                gallery::theme::set_mode(ThemeMode::Light, cx);
            }
            let scene = cx.new(|_| Scene { gallery });
            transparent_root(scene, window, cx)
        })
        .expect("preview window opens");
        cx.activate(true);
    });
}
