use gpui_kit::component::{
    ActiveTheme as _, IconName, Root, ThemeStyled as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::sections::{
    self, appearance::AppearanceSection, buttons::ButtonsSection, charts::ChartsSection,
    feedback::FeedbackSection, inputs::InputsSection, list::ListSection, select::SelectSection,
    sliders::SlidersSection, tabs::TabsSection, toggles::TogglesSection,
};

const PANEL_W: f32 = 56.25;
const PANEL_H: f32 = 37.5;
const SIDEBAR_W: f32 = 12.;
const HEADER_H: f32 = 2.75;
const NAV_ROW: f32 = 2.;
const NAV_GROUP: f32 = 2.25;
const NUDGE: f32 = 24.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Buttons,
    Inputs,
    Toggles,
    Sliders,
    Select,
    Tabs,
    List,
    Charts,
    Feedback,
    Theme,
}

const NAV: [(&str, &[Section]); 3] = [
    ("input", &[Section::Buttons, Section::Inputs, Section::Toggles, Section::Sliders, Section::Select]),
    ("display", &[Section::Tabs, Section::List, Section::Charts, Section::Feedback]),
    ("system", &[Section::Theme]),
];

impl Section {
    fn name(self) -> &'static str {
        match self {
            Section::Buttons => "Buttons",
            Section::Inputs => "Inputs",
            Section::Toggles => "Toggles",
            Section::Sliders => "Sliders",
            Section::Select => "Select",
            Section::Tabs => "Tabs",
            Section::List => "List",
            Section::Charts => "Charts",
            Section::Feedback => "Feedback",
            Section::Theme => "Theme",
        }
    }

    /// Offset of this row inside the nav, in rem, for the sliding highlight.
    fn nav_offset(self) -> f32 {
        let mut y = 0.;
        for (_, items) in NAV {
            y += NAV_GROUP;
            for item in items.iter() {
                if *item == self {
                    return y;
                }
                y += NAV_ROW;
            }
        }
        y
    }
}

/// Wraps a view in Kit's Root without the theme fill, so the host shows through.
pub fn transparent_root(view: impl Into<AnyView>, window: &mut Window, cx: &mut App) -> Entity<Root> {
    cx.new(|cx| Root::new(view, window, cx).bg(transparent_black()))
}

pub struct Gallery {
    origin: Option<Point<Pixels>>,
    grab: Option<Point<Pixels>>,
    collapsed: bool,
    opened: usize,
    section: Section,
    header_focus: FocusHandle,
    nav_focus: Vec<(Section, FocusHandle)>,
    scroll: ScrollHandle,
    buttons: Entity<ButtonsSection>,
    inputs: Entity<InputsSection>,
    toggles: Entity<TogglesSection>,
    sliders: Entity<SlidersSection>,
    select: Entity<SelectSection>,
    tabs: Entity<TabsSection>,
    list: Entity<ListSection>,
    charts: Entity<ChartsSection>,
    feedback: Entity<FeedbackSection>,
    theme: Entity<AppearanceSection>,
}

impl Gallery {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let nav_focus = NAV
            .iter()
            .flat_map(|(_, items)| items.iter())
            .map(|section| (*section, cx.focus_handle().tab_stop(true)))
            .collect();
        Self {
            origin: None,
            grab: None,
            collapsed: false,
            opened: 0,
            section: Section::Buttons,
            header_focus: cx.focus_handle().tab_stop(true),
            nav_focus,
            scroll: ScrollHandle::new(),
            buttons: cx.new(|_| ButtonsSection::new()),
            inputs: cx.new(|cx| InputsSection::new(window, cx)),
            toggles: cx.new(|_| TogglesSection::new()),
            sliders: cx.new(SlidersSection::new),
            select: cx.new(|cx| SelectSection::new(window, cx)),
            tabs: cx.new(|_| TabsSection::new()),
            list: cx.new(|cx| ListSection::new(window, cx)),
            charts: cx.new(|_| ChartsSection::new()),
            feedback: cx.new(|cx| FeedbackSection::new(window, cx)),
            theme: cx.new(AppearanceSection::new),
        }
    }

    /// Jumps to a section by its sidebar name, for the preview's screenshot runs.
    pub fn open_section(&mut self, name: &str, cx: &mut Context<Self>) {
        let found = NAV.iter().flat_map(|(_, items)| items.iter()).find(|s| s.name().eq_ignore_ascii_case(name));
        if let Some(section) = found {
            self.show(*section, cx);
        }
    }

    fn show(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section != section {
            self.section = section;
            self.scroll.set_offset(Point::default());
        }
        self.sync_live(cx);
        cx.notify();
    }

    fn set_collapsed(&mut self, collapsed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.collapsed = collapsed;
        if collapsed {
            // Any GPUI focus keeps the host's keyboard swallowed.
            window.blur(cx);
        } else {
            self.opened += 1;
        }
        self.sync_live(cx);
        cx.notify();
    }

    fn sync_live(&mut self, cx: &mut Context<Self>) {
        let live = self.section == Section::Charts && !self.collapsed;
        self.charts.update(cx, |charts, cx| charts.set_visible(live, cx));
    }

    fn panel_size(window: &Window) -> Size<Pixels> {
        let rem = window.rem_size();
        size(rems(PANEL_W).to_pixels(rem), rems(PANEL_H).to_pixels(rem))
    }

    /// Keeps the whole panel on screen; a lost panel over a fullscreen app is unrecoverable.
    fn clamp(origin: Point<Pixels>, window: &Window) -> Point<Pixels> {
        let view = window.viewport_size();
        let panel = Self::panel_size(window);
        point(
            origin.x.min(view.width - panel.width).max(px(0.)),
            origin.y.min(view.height - panel.height).max(px(0.)),
        )
    }

    fn origin(&self, window: &Window) -> Point<Pixels> {
        let origin = self.origin.unwrap_or_else(|| {
            let view = window.viewport_size();
            let panel = Self::panel_size(window);
            point((view.width - panel.width) / 2., (view.height - panel.height) / 2.)
        });
        Self::clamp(origin, window)
    }

    fn start_drag(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keeps the click from focusing the header, which would take the host's keys.
        window.prevent_default();
        let origin = self.origin(window);
        self.grab = Some(event.position - origin);
        cx.notify();
    }

    fn drag_to(&mut self, position: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if let Some(grab) = self.grab {
            let origin = Some(Self::clamp(position - grab, window));
            if origin != self.origin {
                self.origin = origin;
                cx.notify();
            }
        }
    }

    fn nudge(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.header_focus.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        let step = px(NUDGE);
        let delta = match event.keystroke.key.as_str() {
            "left" => point(-step, px(0.)),
            "right" => point(step, px(0.)),
            "up" => point(px(0.), -step),
            "down" => point(px(0.), step),
            _ => return,
        };
        self.origin = Some(Self::clamp(self.origin(window) + delta, window));
        cx.stop_propagation();
        cx.notify();
    }

    /// Follows the pointer window-wide while dragging, even off the header.
    fn drag_tracker(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moved = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    moved
                        .update(cx, |this, cx| {
                            if this.grab.is_none() {
                                return;
                            }
                            if event.pressed_button == Some(MouseButton::Left) {
                                this.drag_to(event.position, window, cx);
                            } else {
                                this.grab = None;
                                cx.notify();
                            }
                        })
                        .ok();
                });
                let released = this.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        released
                            .update(cx, |this, cx| {
                                if this.grab.take().is_some() {
                                    cx.notify();
                                }
                            })
                            .ok();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let focused = self.header_focus.is_focused(window) && window.last_input_was_keyboard();
        h_flex()
            .id("gallery-header")
            .role(Role::Toolbar)
            .aria_label("Kit gallery")
            .aria_description("Drag, or focus and use the arrow keys, to move the panel")
            .track_focus(&self.header_focus)
            .when(focused, |el| el.focus_ring_style(window, cx))
            .h(rems(HEADER_H))
            .flex_shrink_0()
            .pl_4()
            .pr_2()
            .gap_3()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::start_drag))
            .on_key_down(cx.listener(Self::nudge))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Text::new("header-title".into(), "Kit gallery".into())),
            )
            .child(sections::meta("header-meta", "gpui-hook overlay", cx))
            .child(div().flex_1())
            .child(sections::meta(
                "header-hint",
                if self.grab.is_some() { "moving" } else { "drag to move" },
                cx,
            ))
            .child(
                // Kit's Button doesn't stop the press, so the header would start a drag.
                div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                    Button::new("collapse")
                        .ghost()
                        .icon(IconName::Minimize)
                        .accessibility_label("Collapse panel")
                        .tooltip("Collapse panel")
                        .on_click(cx.listener(|this, _, window, cx| this.set_collapsed(true, window, cx))),
                ),
            )
    }

    fn nav(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let motion = theme.motion_tokens().clone();
        let rem = window.rem_size();
        let indicator_y: Pixels = gpui_kit::base::spring(
            ("nav-indicator", "y"),
            rems(self.section.nav_offset()).to_pixels(rem),
            motion.spring_move,
            window,
            cx,
        );
        let theme = cx.theme();
        let mut column = v_flex()
            .id("gallery-nav")
            .role(Role::TabList)
            .aria_label("Sections")
            .relative()
            .px_2()
            .child(
                div()
                    .absolute()
                    .left_2()
                    .right_2()
                    .top(indicator_y)
                    .h(rems(NAV_ROW))
                    .bg(theme.list_active)
                    .border_1()
                    .border_color(theme.list_active_border)
                    .rounded(theme.radius),
            );
        for (label, items) in NAV {
            column = column.child(
                div()
                    .h(rems(NAV_GROUP))
                    .flex()
                    .items_end()
                    .px_2()
                    .pb_1()
                    .child(sections::meta(label, label, cx)),
            );
            for section in items.iter().copied() {
                column = column.child(self.nav_row(section, window, cx));
            }
        }
        column
    }

    fn nav_row(&self, section: Section, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let selected = section == self.section;
        let focus = self
            .nav_focus
            .iter()
            .find(|(s, _)| *s == section)
            .map(|(_, f)| f.clone())
            .expect("every section has a focus handle");
        h_flex()
            .id(("nav", section as usize))
            .role(Role::Tab)
            .aria_label(section.name())
            .aria_selected(selected)
            .track_focus(&focus)
            .when(focus.is_focused(window) && window.last_input_was_keyboard(), |el| {
                el.focus_ring_style(window, cx)
            })
            .relative()
            .h(rems(NAV_ROW))
            .px_2()
            .rounded(theme.radius)
            .text_sm()
            .when(selected, |el| el.font_weight(FontWeight::SEMIBOLD))
            .when(!selected, |el| el.hover(|el| el.bg(theme.sidebar_accent)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |this, _, _, cx| this.show(section, cx)))
            .child(Text::new_inaccessible(section.name().into()))
    }

    fn content(&self) -> AnyView {
        match self.section {
            Section::Buttons => self.buttons.clone().into(),
            Section::Inputs => self.inputs.clone().into(),
            Section::Toggles => self.toggles.clone().into(),
            Section::Sliders => self.sliders.clone().into(),
            Section::Select => self.select.clone().into(),
            Section::Tabs => self.tabs.clone().into(),
            Section::List => self.list.clone().into(),
            Section::Charts => self.charts.clone().into(),
            Section::Feedback => self.feedback.clone().into(),
            Section::Theme => self.theme.clone().into(),
        }
    }

    fn panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let origin = self.origin(window);
        let header = self.header(window, cx);
        let nav = self.nav(window, cx);
        let theme = cx.theme();
        let panel = v_flex()
            .id("gallery-panel")
            .role(Role::Group)
            .aria_label("Kit gallery")
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(rems(PANEL_W))
            .h(rems(PANEL_H))
            .bg(theme.background)
            .text_color(theme.foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .overflow_hidden()
            .child(header)
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        v_flex()
                            .w(rems(SIDEBAR_W))
                            .flex_shrink_0()
                            .bg(theme.sidebar)
                            .border_r_1()
                            .border_color(theme.sidebar_border)
                            .pb_4()
                            .child(nav)
                            .child(div().flex_1())
                            .child(div().px_4().child(sections::meta("build", "gpui-kit 0.12", cx))),
                    )
                    .child(
                        div()
                            .id("gallery-content")
                            .role(Role::TabPanel)
                            .aria_label(self.section.name())
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .px_8()
                            .py_6()
                            .child(self.content()),
                    ),
            );

        if self.opened == 0 || cx.reduce_motion() {
            return panel.into_any_element();
        }
        let motion = theme.motion_tokens().clone();
        let lift = motion.distance_medium.to_pixels(window.rem_size());
        let easing = motion.easing_enter.clone();
        panel
            .with_animation(
                ("panel-open", self.opened),
                Animation::new(motion.duration_normal).with_easing(move |t| easing.sample(t)),
                move |el, t| el.opacity(t).top(origin.y + lift * (1. - t)),
            )
            .into_any_element()
    }

    fn pill(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let origin = self.origin(window);
        div().absolute().left(origin.x).top(origin.y).child(
            Button::new("expand")
                .icon(IconName::Maximize)
                .label("Kit gallery")
                .accessibility_label("Expand Kit gallery")
                .on_click(cx.listener(|this, _, window, cx| this.set_collapsed(false, window, cx))),
        )
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .child(self.drag_tracker(cx))
            .map(|el| {
                if self.collapsed {
                    el.child(self.pill(window, cx))
                } else {
                    el.child(self.panel(window, cx))
                }
            })
    }
}
