use gpui_kit::component::{
    h_flex,
    slider::{Slider, SliderEvent, SliderState, SliderValue},
    v_flex,
};
use gpui_kit::*;

use super::{group, masthead, meta};

pub struct SlidersSection {
    opacity: Entity<SliderState>,
    zoom_range: Entity<SliderState>,
    volume: Entity<SliderState>,
    readout: [SharedString; 3],
    _subscriptions: Vec<Subscription>,
}

impl SlidersSection {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let opacity = cx.new(|_| SliderState::new().min(20.).max(100.).step(1.).default_value(85.));
        let zoom_range = cx.new(|_| SliderState::new().min(50.).max(200.).step(5.).default_value((75., 150.)));
        let volume = cx.new(|_| SliderState::new().min(0.).max(10.).step(1.).default_value(7.));
        let mut subscriptions = Vec::new();
        for (slot, slider) in [&opacity, &zoom_range, &volume].into_iter().enumerate() {
            subscriptions.push(cx.subscribe(slider, move |this: &mut Self, _, event: &SliderEvent, cx| {
                let SliderEvent::Change(value) = event else { return };
                this.readout[slot] = readout(slot, *value);
                cx.notify();
            }));
        }
        Self {
            readout: [
                readout(0, opacity.read(cx).value()),
                readout(1, zoom_range.read(cx).value()),
                readout(2, volume.read(cx).value()),
            ],
            opacity,
            zoom_range,
            volume,
            _subscriptions: subscriptions,
        }
    }
}

fn readout(slot: usize, value: SliderValue) -> SharedString {
    match (slot, value) {
        (0, v) => format!("{:.0}%", v.end()).into(),
        (1, v) => format!("{:.0} to {:.0}%", v.start(), v.end()).into(),
        (_, v) => format!("{:.0} / 10", v.end()).into(),
    }
}

impl Render for SlidersSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(masthead(
                "sliders",
                "04 / input",
                "Sliders",
                "Single, range and stepped. Arrow keys move a range's upper thumb.",
                cx,
            ))
            .child(row("opacity", "panel opacity", &self.readout[0], Slider::new(&self.opacity).accessibility_label("Panel opacity"), cx))
            .child(row(
                "zoom-range",
                "zoom range",
                &self.readout[1],
                Slider::new(&self.zoom_range).accessibility_label("Zoom range"),
                cx,
            ))
            .child(row("volume", "volume", &self.readout[2], Slider::new(&self.volume).accessibility_label("Volume"), cx))
    }
}

fn row(key: &'static str, label: &'static str, value: &SharedString, slider: Slider, cx: &App) -> impl IntoElement {
    group(key, label, cx).child(
        h_flex()
            .gap_4()
            .child(v_flex().flex_1().child(slider))
            .child(div().w(rems(7.)).child(meta((key, 1usize), value.clone(), cx))),
    )
}
