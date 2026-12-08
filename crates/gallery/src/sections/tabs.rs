use gpui_kit::component::{ActiveTheme as _, h_flex, tab::TabBar, v_flex};
use gpui_kit::*;

use super::{group, masthead};

const PANELS: [(&str, [(&str, &str); 4]); 3] = [
    ("Overview", [("CPU", "12.4%"), ("GPU", "38.0%"), ("Threads", "24"), ("Handles", "1,204")]),
    ("Memory", [("Resident", "412 MB"), ("Shared", "64 MB"), ("Heap", "1.2 GB"), ("Peak", "1.6 GB")]),
    ("Network", [("Latency", "24 ms"), ("Jitter", "3 ms"), ("Loss", "0.0%"), ("Down", "1.4 Mbps")]),
];

pub struct TabsSection {
    panel: usize,
    range: usize,
    filter: usize,
}

impl TabsSection {
    pub fn new() -> Self {
        Self { panel: 0, range: 0, filter: 1 }
    }
}

impl Render for TabsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (_, rows) = PANELS[self.panel];
        div()
            .child(masthead(
                "tabs",
                "06 / display",
                "Tabs",
                "Underline, segmented and pill bars. Selection is plain state the view owns.",
                cx,
            ))
            .child(
                group("underline", "underline", cx).child(
                    v_flex()
                        .child(
                            TabBar::new("panels")
                                .underline()
                                .selected_index(self.panel)
                                .children(PANELS.map(|(label, _)| label))
                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                    this.panel = *ix;
                                    cx.notify();
                                })),
                        )
                        .child(
                            v_flex()
                                .id(("panel", self.panel))
                                .role(Role::TabPanel)
                                .aria_label(PANELS[self.panel].0)
                                .pt_3()
                                .children(rows.iter().map(|(key, value)| {
                                    h_flex()
                                        .id(*key)
                                        .h(rems(2.))
                                        .justify_between()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .text_sm()
                                        .child(Text::new("key".into(), (*key).into()))
                                        .child(
                                            div()
                                                .font_family(theme.mono_font_family.clone())
                                                .text_xs()
                                                .child(Text::new("value".into(), (*value).into())),
                                        )
                                })),
                        ),
                ),
            )
            .child(
                group("segmented", "segmented", cx).child(
                    h_flex().child(
                        TabBar::new("range")
                            .segmented()
                            .selected_index(self.range)
                            .children(["Day", "Week", "Month"])
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.range = *ix;
                                cx.notify();
                            })),
                    ),
                ),
            )
            .child(
                group("pill", "pill", cx).child(
                    TabBar::new("filter")
                        .pill()
                        .selected_index(self.filter)
                        .children(["All", "Running", "Paused", "Stopped"])
                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                            this.filter = *ix;
                            cx.notify();
                        })),
                ),
            )
    }
}
