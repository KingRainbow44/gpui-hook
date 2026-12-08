use std::time::Duration;

use gpui_kit::component::{
    Disableable as _, IconName, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex,
    notification::Notification,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{group, masthead};

pub struct ButtonsSection {
    syncing: bool,
    synced: usize,
    view: [bool; 3],
    _sync: Option<Task<()>>,
}

impl ButtonsSection {
    pub fn new() -> Self {
        Self { syncing: false, synced: 0, view: [true, false, false], _sync: None }
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.syncing = true;
        cx.notify();
        self._sync = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1400)).await;
            this.update_in(cx, |this, window, cx| {
                this.syncing = false;
                this.synced += 1;
                let message = format!("Sync {} finished, 128 files up to date", this.synced);
                window.push_notification(Notification::success(message).title("Synced"), cx);
                cx.notify();
            })
            .ok();
        }));
    }
}

impl Render for ButtonsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(masthead(
                "buttons",
                "01 / input",
                "Buttons",
                "Every variant Kit ships, drawn by GPUI inside the host's swap chain.",
                cx,
            ))
            .child(
                group("variants", "variant", cx).child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(Button::new("v-primary").primary().label("Primary"))
                        .child(Button::new("v-default").label("Default"))
                        .child(Button::new("v-outline").outline().label("Outline"))
                        .child(Button::new("v-ghost").ghost().label("Ghost"))
                        .child(Button::new("v-success").success().label("Success"))
                        .child(Button::new("v-warning").warning().label("Warning"))
                        .child(Button::new("v-danger").danger().label("Danger"))
                        .child(Button::new("v-disabled").label("Disabled").disabled(true)),
                ),
            )
            .child(
                group("sizes", "size", cx).child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(Button::new("s-xs").outline().xsmall().label("Extra small"))
                        .child(Button::new("s-sm").outline().small().label("Small"))
                        .child(Button::new("s-md").outline().label("Medium"))
                        .child(Button::new("s-lg").outline().large().label("Large")),
                ),
            )
            .child(
                group("icons", "icon only", cx).child(
                    h_flex()
                        .gap_2()
                        .child(icon_button("i-search", IconName::Search, "Search"))
                        .child(icon_button("i-copy", IconName::Copy, "Copy ID"))
                        .child(icon_button("i-settings", IconName::Settings, "Settings"))
                        .child(icon_button("i-folder", IconName::Folder, "Open folder"))
                        .child(icon_button("i-bell", IconName::Bell, "Notices"))
                        .child(
                            Button::new("i-add")
                                .outline()
                                .icon(IconName::Plus)
                                .label("Add item"),
                        ),
                ),
            )
            .child(
                group("loading", "loading", cx).child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            Button::new("sync")
                                .primary()
                                .label(if self.syncing { "Syncing" } else { "Sync now" })
                                .loading(self.syncing)
                                .on_click(cx.listener(|this, _, window, cx| this.sync(window, cx))),
                        )
                        .child(super::meta("synced", format!("synced {}", self.synced), cx)),
                ),
            )
            .child(
                group("segmented", "group", cx).child(
                    ButtonGroup::new("view-mode")
                        .outline()
                        .children([("vm-overview", "Overview"), ("vm-details", "Details"), ("vm-logs", "Logs")]
                            .into_iter()
                            .enumerate()
                            .map(|(ix, (id, label))| {
                                Button::new(id).label(label).selected(self.view[ix]).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.view[ix] = !this.view[ix];
                                        cx.notify();
                                    },
                                ))
                            })),
                ),
            )
    }
}

fn icon_button(id: &'static str, icon: IconName, name: &'static str) -> Button {
    Button::new(id).ghost().icon(icon).accessibility_label(name).tooltip(name)
}
