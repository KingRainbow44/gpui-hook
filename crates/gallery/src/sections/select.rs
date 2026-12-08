use gpui_kit::component::{
    IndexPath,
    form::{Field, Form},
    select::{Select, SelectEvent, SelectState},
};
use gpui_kit::*;

use super::{group, masthead, meta};

const REGIONS: [&str; 4] = ["North America", "Europe", "Asia Pacific", "South America"];
const CITIES: [&str; 8] = ["Amsterdam", "Berlin", "Lisbon", "Montreal", "Osaka", "Seoul", "Toronto", "Zurich"];
const LANGUAGES: [&str; 4] = ["English", "Japanese", "Chinese", "Korean"];

pub struct SelectSection {
    region: Entity<SelectState<Vec<&'static str>>>,
    city: Entity<SelectState<Vec<&'static str>>>,
    language: Entity<SelectState<Vec<&'static str>>>,
    summary: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl SelectSection {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let region = cx.new(|cx| SelectState::new(REGIONS.to_vec(), Some(IndexPath::new(0)), window, cx));
        let city =
            cx.new(|cx| SelectState::new(CITIES.to_vec(), Some(IndexPath::new(1)), window, cx).searchable(true));
        let language = cx.new(|cx| SelectState::new(LANGUAGES.to_vec(), None, window, cx));
        let mut subscriptions = Vec::new();
        for state in [&region, &city, &language] {
            subscriptions.push(cx.subscribe(state, |this: &mut Self, _, _: &SelectEvent<Vec<&'static str>>, cx| {
                this.summary = this.summarize(cx);
                cx.notify();
            }));
        }
        let mut this = Self { region, city, language, summary: SharedString::default(), _subscriptions: subscriptions };
        this.summary = this.summarize(cx);
        this
    }

    fn summarize(&self, cx: &App) -> SharedString {
        let pick = |state: &Entity<SelectState<Vec<&'static str>>>| {
            state.read(cx).selected_value().copied().unwrap_or("unset")
        };
        format!("region {} / city {} / language {}", pick(&self.region), pick(&self.city), pick(&self.language))
            .to_lowercase()
            .into()
    }
}

impl Render for SelectSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(masthead(
                "select",
                "05 / input",
                "Select",
                "Menus open as in-window popovers, never as a second OS window.",
                cx,
            ))
            .child(
                group("pickers", "select", cx).child(
                    Form::new()
                        .columns(2)
                        .child(Field::new().label("Region").child(Select::new(&self.region).accessibility_label("Region")))
                        .child(
                            Field::new()
                                .label("City")
                                .description("Type to filter")
                                .child(Select::new(&self.city).search_placeholder("Search cities").accessibility_label("City")),
                        )
                        .child(
                            Field::new()
                                .label("Interface language")
                                .child(
                                    Select::new(&self.language)
                                        .placeholder("Pick a language")
                                        .cleanable(true)
                                        .accessibility_label("Interface language"),
                                ),
                        ),
                ),
            )
            .child(meta("select-summary", self.summary.clone(), cx))
    }
}
