use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Selectable as _, Sizable as _, ThemeMode, ThemeStyled as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex,
    progress::Progress,
    switch::Switch,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{group, masthead};
use crate::theme::{self, Accent};

const SCALES: [(&str, f32); 3] = [("Compact", 14.), ("Default", 16.), ("Large", 18.)];

pub struct AppearanceSection {
    swatch_focus: Vec<FocusHandle>,
}

impl AppearanceSection {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self { swatch_focus: Accent::ALL.iter().map(|_| cx.focus_handle().tab_stop(true)).collect() }
    }

    fn swatch(&self, ix: usize, picked: Accent, window: &Window, cx: &App) -> impl IntoElement {
        let accent = Accent::ALL[ix];
        let theme = cx.theme();
        let fill = accent.color(theme);
        let selected = accent == picked;
        let focus = &self.swatch_focus[ix];
        v_flex()
            .gap_1p5()
            .items_center()
            .child(
                div()
                    .id(("swatch", ix))
                    .role(Role::RadioButton)
                    .aria_label(accent.name())
                    .aria_toggled(if selected { Toggled::True } else { Toggled::False })
                    .track_focus(focus)
                    .size(rems(2.5))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(fill)
                    .rounded(theme.radius)
                    .border_2()
                    .border_color(if selected { theme.foreground } else { theme.transparent })
                    .hover(|el| el.border_color(theme.muted_foreground))
                    .when(focus.is_focused(window) && window.last_input_was_keyboard(), |el| {
                        el.focus_ring_style(window, cx)
                    })
                    .when(selected, |el| el.child(Icon::new(IconName::Check).text_color(theme.primary_foreground)))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(move |_, _, cx| theme::set_accent(accent, cx)),
            )
            .child(
                div()
                    .text_xs()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(Text::new_inaccessible(accent.name().to_lowercase().into())),
            )
    }
}

impl Render for AppearanceSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = theme::prefs(cx);
        let dark = cx.theme().is_dark();
        div()
            .child(masthead(
                "appearance",
                "10 / system",
                "Theme",
                "Every colour here is a theme token: mode, accent and size change live.",
                cx,
            ))
            .child(
                group("mode", "mode", cx).child(
                    Switch::new("dark-mode")
                        .label("Dark panel")
                        .checked(dark)
                        .on_change(|on, _, cx| {
                            theme::set_mode(if *on { ThemeMode::Dark } else { ThemeMode::Light }, cx)
                        }),
                ),
            )
            .child(
                group("accent", "accent", cx).child(
                    h_flex()
                        .id("accents")
                        .role(Role::RadioGroup)
                        .aria_label("Accent colour")
                        .gap_4()
                        .children((0..Accent::ALL.len()).map(|ix| self.swatch(ix, prefs.accent, window, cx))),
                ),
            )
            .child(
                group("scale", "text size", cx).child(
                    ButtonGroup::new("font-scale")
                        .outline()
                        .children(SCALES.map(|(label, size)| {
                            Button::new(label)
                                .label(label)
                                .selected(prefs.font_size == px(size))
                                .on_click(move |_, _, cx| theme::set_font_size(px(size), cx))
                        })),
                ),
            )
            .child(
                group("preview", "preview", cx).child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .child(Button::new("preview-primary").primary().label("Save changes"))
                        .child(Button::new("preview-outline").outline().small().label("Later"))
                        .child(div().flex_1().child(Progress::new("preview-progress").value(64.).accessibility_label("Upload progress"))),
                ),
            )
    }
}
