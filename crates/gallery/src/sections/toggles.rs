use gpui_kit::component::{checkbox::Checkbox, h_flex, radio::RadioGroup, switch::Switch, v_flex};
use gpui_kit::*;

use super::{group, masthead};

const CAPTURES: [(&str, &str); 3] = [("cap-exports", "Exports"), ("cap-recordings", "Recordings"), ("cap-logs", "Logs")];

pub struct TogglesSection {
    line_numbers: bool,
    pause_unfocused: bool,
    capture: [bool; 3],
    preset: Option<usize>,
}

impl TogglesSection {
    pub fn new() -> Self {
        Self { line_numbers: true, pause_unfocused: false, capture: [true, true, false], preset: Some(1) }
    }
}

impl Render for TogglesSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picked = self.capture.iter().filter(|on| **on).count();
        div()
            .child(masthead(
                "toggles",
                "03 / input",
                "Toggles",
                "Switches, checkboxes and radios, all reachable with Tab and Space.",
                cx,
            ))
            .child(
                group("switches", "switch", cx).child(
                    v_flex()
                        .gap_3()
                        .child(
                            Switch::new("line-numbers")
                                .label("Show line numbers")
                                .checked(self.line_numbers)
                                .on_change(cx.listener(|this, on, _, cx| {
                                    this.line_numbers = *on;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Switch::new("pause-unfocused")
                                .label("Pause in background")
                                .checked(self.pause_unfocused)
                                .on_change(cx.listener(|this, on, _, cx| {
                                    this.pause_unfocused = *on;
                                    cx.notify();
                                })),
                        ),
                ),
            )
            .child(
                group("checkboxes", "checkbox", cx).child(
                    v_flex()
                        .gap_3()
                        .child(
                            Checkbox::new("capture-all")
                                .label("Capture everything")
                                .checked(picked == CAPTURES.len())
                                .indeterminate(picked > 0 && picked < CAPTURES.len())
                                .on_change(cx.listener(|this, on, _, cx| {
                                    this.capture = [*on; 3];
                                    cx.notify();
                                })),
                        )
                        .child(h_flex().pl_6().gap_4().children(CAPTURES.iter().enumerate().map(
                            |(ix, (id, label))| {
                                Checkbox::new(*id)
                                    .label(*label)
                                    .checked(self.capture[ix])
                                    .on_change(cx.listener(move |this, on, _, cx| {
                                        this.capture[ix] = *on;
                                        cx.notify();
                                    }))
                            },
                        ))),
                ),
            )
            .child(
                group("radios", "radio group", cx).child(
                    RadioGroup::horizontal("preset")
                        .children(["Hourly", "Daily", "Weekly", "Never"])
                        .selected_index(self.preset)
                        .on_change(cx.listener(|this, ix, _, cx| {
                            this.preset = Some(*ix);
                            cx.notify();
                        })),
                ),
            )
    }
}
