use gpui_kit::component::{
    Icon, IconName, Sizable as _,
    form::{Field, Form},
    input::{Input, InputEvent, InputState, NumberInput, Textarea, TextareaState},
};
use gpui_kit::*;

use super::{group, masthead};

pub struct InputsSection {
    name: Entity<InputState>,
    search: Entity<InputState>,
    font_size: Entity<InputState>,
    password: Entity<InputState>,
    notes: Entity<TextareaState>,
    greeting: SharedString,
    _subscriptions: Vec<Subscription>,
}

impl InputsSection {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Your name").default_value("Ada"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let font_size = cx.new(|cx| InputState::new(window, cx).default_value("14").step(2.).min(10.).max(32.));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).default_value("correct-horse-battery"));
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder("Notes for this session")
        });
        let watch = cx.subscribe(&name, |this: &mut Self, state, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.greeting = greeting(&state.read(cx).value());
                cx.notify();
            }
        });
        Self {
            name,
            search,
            font_size,
            password,
            notes,
            greeting: greeting("Ada"),
            _subscriptions: vec![watch],
        }
    }
}

fn greeting(name: &str) -> SharedString {
    let name = name.trim();
    if name.is_empty() { "Hello, stranger".into() } else { format!("Hello, {name}").into() }
}

impl Render for InputsSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(masthead(
                "inputs",
                "02 / input",
                "Inputs",
                "Kit's own text engine: IME, selection, undo and masking, no OS edit control.",
                cx,
            ))
            .child(
                group("form", "form", cx).child(
                    Form::new()
                        .columns(2)
                        .child(
                            Field::new()
                                .label("Name")
                                .description(self.greeting.clone())
                                .child(Input::new(&self.name).cleanable(true).aria_label("Name")),
                        )
                        .child(
                            Field::new()
                                .label("Font size")
                                .description("The buttons step by 2, from 10 to 32")
                                .child(NumberInput::new(&self.font_size).accessibility_label("Font size")),
                        )
                        .child(
                            Field::new()
                                .label("Password")
                                .child(Input::new(&self.password).mask_toggle().aria_label("Password")),
                        )
                        .child(
                            Field::new().label("Search").child(
                                Input::new(&self.search)
                                    .prefix(Icon::new(IconName::Search).small())
                                    .cleanable(true)
                                    .aria_label("Search"),
                            ),
                        )
                        .child(
                            Field::new()
                                .label("Notes")
                                .col_span(2)
                                .child(Textarea::new(&self.notes).aria_label("Notes")),
                        ),
                ),
            )
    }
}
