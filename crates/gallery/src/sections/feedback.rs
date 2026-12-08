use std::time::Duration;

use gpui_kit::component::{
    Disableable as _, Sizable as _, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariant, ButtonVariants as _},
    dialog::DialogFooter,
    h_flex,
    input::{Input, InputState},
    notification::Notification,
    progress::{Progress, ProgressCircle},
    skeleton::Skeleton,
    spinner::Spinner,
    v_flex,
};
use gpui_kit::*;

use super::{group, masthead, meta};

pub struct FeedbackSection {
    progress: f32,
    code: Entity<InputState>,
    _download: Option<Task<()>>,
}

impl FeedbackSection {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let code = cx.new(|cx| InputState::new(window, cx).placeholder("Profile name"));
        Self { progress: 0., code, _download: None }
    }

    fn download(&mut self, cx: &mut Context<Self>) {
        self.progress = 0.;
        self._download = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(60)).await;
                let done = this.update(cx, |this, cx| {
                    this.progress = (this.progress + 1.5).min(100.);
                    cx.notify();
                    this.progress >= 100.
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn open_rename(&self, window: &mut Window, cx: &mut App) {
        let code = self.code.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let code = code.clone();
            dialog
                .title("Rename profile")
                .w(px(420.))
                .child(
                    v_flex()
                        .gap_2()
                        .child(Text::new("rename-help".into(), "Pick a short name for this profile.".into()))
                        .child(Input::new(&code).cleanable(true)),
                )
                .footer(
                    DialogFooter::new()
                        .child(Button::new("rename-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("rename-ok").primary().label("Rename").on_click(move |_, window, cx| {
                            let value = code.read(cx).value();
                            if value.trim().is_empty() {
                                let note = Notification::warning("Type a name first, then press Rename").title("Name is empty");
                                window.push_notification(note, cx);
                                return;
                            }
                            window.close_dialog(cx);
                            window.push_notification(Notification::success(format!("Profile renamed to {value}")).title("Renamed"), cx);
                        })),
                )
        });
    }
}

impl Render for FeedbackSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let downloading = self._download.is_some() && self.progress < 100.;
        div()
            .child(masthead(
                "feedback",
                "09 / display",
                "Feedback",
                "Toasts and dialogs live in Kit's root layers, inside the host window.",
                cx,
            ))
            .child(
                group("progress", "progress", cx).child(
                    h_flex()
                        .gap_4()
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_2()
                                .child(Progress::new("update-progress").value(self.progress).accessibility_label("Update download"))
                                .child(meta(
                                    "update-status",
                                    if self.progress >= 100. {
                                        "update downloaded".to_string()
                                    } else {
                                        format!("update  {:.0}%", self.progress)
                                    },
                                    cx,
                                )),
                        )
                        .child(ProgressCircle::new("update-circle").value(self.progress).accessibility_label("Update progress ring"))
                        .child(
                            Button::new("update-start")
                                .outline()
                                .label(if downloading { "Downloading" } else { "Download update" })
                                .disabled(downloading)
                                .on_click(cx.listener(|this, _, _, cx| this.download(cx))),
                        ),
                ),
            )
            .child(
                group("loading", "loading", cx).child(
                    h_flex()
                        .gap_6()
                        .items_center()
                        .child(Spinner::new())
                        .child(Spinner::new().large())
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_2()
                                .child(Skeleton::new().h(rems(0.75)).w(rems(14.)))
                                .child(Skeleton::new().h(rems(0.75)).w(rems(10.)))
                                .child(Skeleton::new().secondary().h(rems(0.75)).w(rems(12.))),
                        ),
                ),
            )
            .child(
                group("toasts", "notification", cx).child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(toast("toast-info", "Info", || Notification::info("Version 2.4 is ready to install").title("Update available")))
                        .child(toast("toast-ok", "Success", || Notification::success("Export finished, 3 files written").title("Exported")))
                        .child(toast("toast-warn", "Warning", || Notification::warning("Less than 2 GB left on the export drive").title("Low storage")))
                        .child(toast("toast-err", "Error", || {
                            Notification::error("Connection lost, retrying in 5 seconds").title("Disconnected")
                        })),
                ),
            )
            .child(
                group("dialogs", "dialog", cx).child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("open-rename")
                                .label("Rename profile…")
                                .on_click(cx.listener(|this, _, window, cx| this.open_rename(window, cx))),
                        )
                        .child(Button::new("open-reset").danger().label("Reset settings…").on_click(|_, window, cx| {
                            window.open_alert_dialog(cx, |alert, _, _| {
                                alert
                                    .title("Reset all overlay settings?")
                                    .description("Light or dark, accent and text size go back to their defaults.")
                                    .show_cancel(true)
                                    .ok_text("Reset")
                                    .ok_variant(ButtonVariant::Danger)
                                    .on_ok(|_, window, cx| {
                                        crate::theme::reset(cx);
                                        window.push_notification(Notification::info("Overlay settings reset").title("Reset"), cx);
                                        true
                                    })
                            });
                        })),
                ),
            )
            .child(
                group("inline", "inline alert", cx)
                    .child(Alert::warning("alert-maint", "Maintenance starts in 2 hours. Save your work before then.").title("Heads up")),
            )
    }
}

fn toast(id: &'static str, label: &'static str, note: fn() -> Notification) -> Button {
    Button::new(id).outline().label(label).on_click(move |_, window, cx| window.push_notification(note(), cx))
}
