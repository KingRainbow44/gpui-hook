pub mod appearance;
pub mod buttons;
pub mod charts;
pub mod feedback;
pub mod inputs;
pub mod list;
pub mod select;
pub mod sliders;
pub mod tabs;
pub mod toggles;

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;

use crate::theme::{DISPLAY, DISPLAY_WEIGHT};

/// Mono caption in muted ink, the dealt signature for labels and metadata.
pub fn meta(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .text_xs()
        .font_family(theme.mono_font_family.clone())
        .text_color(theme.muted_foreground)
        .child(Text::new(id.into(), text.into()))
}

/// Section masthead: mono kicker, the view's one display line, a short blurb.
pub fn masthead(
    key: &'static str,
    kicker: &'static str,
    title: &'static str,
    blurb: &'static str,
    cx: &App,
) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .gap_2()
        .pb_6()
        .child(meta((key, 0usize), kicker, cx))
        .child(
            div()
                // taste: allow display-type
                .text_3xl()
                .line_height(relative(1.1))
                .font_family(DISPLAY)
                .font_weight(DISPLAY_WEIGHT)
                .text_color(theme.foreground)
                .id((key, 1usize))
                .role(Role::Heading)
                .aria_label(title)
                .child(Text::new_inaccessible(title.into())),
        )
        .child(
            div()
                .max_w(rems(30.))
                .text_sm()
                .line_height(relative(1.45))
                .text_color(theme.muted_foreground)
                .child(Text::new((key, 2usize).into(), blurb.into())),
        )
}

/// A labelled demo group; groups are separated by space, not boxes.
pub fn group(key: &'static str, label: &'static str, cx: &App) -> Div {
    v_flex().gap_3().pb_6().child(meta((key, 0usize), label, cx))
}
