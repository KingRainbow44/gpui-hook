use gpui_kit::component::{
    ActiveTheme as _, IndexPath, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex,
    list::{List, ListDelegate, ListItem, ListState},
    notification::Notification,
    v_flex,
};
use gpui_kit::*;

use super::{masthead, meta};

const LANGUAGES: [&str; 5] = ["Rust", "Go", "Zig", "C", "Python"];

struct Package {
    name: &'static str,
    language: &'static str,
    license: &'static str,
    version: &'static str,
    stars: u32,
}

const fn p(name: &'static str, language: &'static str, license: &'static str, version: &'static str, stars: u32) -> Package {
    Package { name, language, license, version, stars }
}

const PACKAGES: &[Package] = &[
    p("ashgrove", "Rust", "MIT", "0.9.2", 1840),
    p("birchlog", "Go", "Apache-2.0", "1.4.0", 920),
    p("brightwire", "C", "BSD-3", "2.1.7", 3310),
    p("cinderpath", "Rust", "MIT", "0.3.1", 412),
    p("cobaltq", "Zig", "MIT", "0.12.0", 760),
    p("copperleaf", "Python", "BSD-3", "3.0.4", 5120),
    p("driftwood", "Go", "MIT", "0.8.9", 1205),
    p("emberline", "Rust", "Apache-2.0", "1.0.0", 8740),
    p("fernsync", "Python", "MIT", "0.5.3", 233),
    p("flintstack", "C", "Zlib", "4.2.0", 2980),
    p("foxglove-rt", "Zig", "MIT", "0.4.1", 640),
    p("glasswing", "Rust", "MIT", "2.3.0", 12400),
    p("granite-kv", "Go", "Apache-2.0", "1.9.1", 4410),
    p("hollowbit", "C", "MIT", "0.2.0", 158),
    p("ironbark", "Rust", "MPL-2.0", "0.7.4", 2045),
    p("juniper-ui", "Python", "BSD-3", "1.2.2", 3870),
    p("kestrel", "Go", "MIT", "2.0.3", 6600),
    p("lanternfs", "Rust", "Apache-2.0", "0.11.0", 1530),
    p("larkspur", "Zig", "MIT", "0.1.8", 97),
    p("mossgate", "C", "BSD-2", "1.1.0", 870),
    p("nettlemq", "Go", "Apache-2.0", "0.6.0", 2310),
    p("oakshade", "Python", "MIT", "4.1.0", 9020),
    p("pebblecache", "Rust", "MIT", "1.5.6", 3390),
    p("quartzline", "C", "MIT", "3.3.3", 1440),
    p("ravenhash", "Zig", "Apache-2.0", "0.9.0", 505),
    p("saltmarsh", "Go", "BSD-3", "1.0.2", 780),
    p("sedgewick", "Python", "MIT", "0.9.9", 1610),
    p("slatepipe", "Rust", "Apache-2.0", "0.4.0", 690),
    p("sparrowdb", "C", "Apache-2.0", "5.0.1", 15800),
    p("thistle", "Rust", "MIT", "0.2.5", 344),
    p("tidepool", "Go", "MIT", "3.2.0", 7240),
    p("umberjs-bridge", "Python", "Apache-2.0", "0.3.0", 129),
    p("vervain", "Zig", "MIT", "0.6.2", 1120),
    p("willowrpc", "Rust", "Apache-2.0", "1.8.0", 5480),
    p("yarrow", "C", "MIT", "0.5.0", 266),
    p("zephyrlog", "Go", "MIT", "2.4.1", 3050),
];

pub struct PackageDelegate {
    query: String,
    language: Option<&'static str>,
    rows: Vec<usize>,
}

impl PackageDelegate {
    fn new() -> Self {
        let mut this = Self { query: String::new(), language: None, rows: Vec::new() };
        this.refilter();
        this
    }

    fn refilter(&mut self) {
        let query = self.query.to_lowercase();
        self.rows = (0..PACKAGES.len())
            .filter(|&ix| {
                let pkg = &PACKAGES[ix];
                self.language.is_none_or(|l| pkg.language == l)
                    && (query.is_empty() || pkg.name.contains(&query) || pkg.license.to_lowercase().contains(&query))
            })
            .collect();
    }

    fn package(&self, ix: IndexPath) -> Option<&'static Package> {
        self.rows.get(ix.row).map(|&row| &PACKAGES[row])
    }
}

impl ListDelegate for PackageDelegate {
    type Item = ListItem;

    fn perform_search(&mut self, query: &str, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Task<()> {
        self.query = query.to_owned();
        self.refilter();
        cx.notify();
        Task::ready(())
    }

    fn items_count(&self, _: usize, _: &App) -> usize {
        self.rows.len()
    }

    fn render_item(&mut self, ix: IndexPath, _: &mut Window, cx: &mut Context<ListState<Self>>) -> Option<ListItem> {
        let pkg = self.package(ix)?;
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        Some(
            ListItem::new(pkg.name)
                .accessibility_label(format!("{}, {}, {} stars", pkg.name, pkg.language, pkg.stars))
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .child(div().flex_1().min_w_0().truncate().text_sm().child(Text::new_inaccessible(pkg.name.into())))
                        .child(
                            div()
                                .w(rems(4.5))
                                .text_xs()
                                .font_family(mono.clone())
                                .text_color(theme.muted_foreground)
                                .child(Text::new_inaccessible(pkg.language.to_lowercase().into())),
                        )
                        .child(
                            div()
                                .w(rems(4.))
                                .flex()
                                .justify_end()
                                .text_xs()
                                .font_family(mono)
                                .child(Text::new_inaccessible(stars(pkg.stars).into())),
                        ),
                ),
        )
    }

    fn render_empty(&mut self, _: &mut Window, cx: &mut Context<ListState<Self>>) -> impl IntoElement {
        v_flex()
            .size_full()
            .justify_center()
            .items_center()
            .gap_1()
            .text_sm()
            .child(Text::new("list-empty".into(), "No packages match".into()))
            .child(meta("list-empty-hint", "try a license, or clear the language filter", cx))
    }

    fn set_selected_index(&mut self, _: Option<IndexPath>, _: &mut Window, cx: &mut Context<ListState<Self>>) {
        cx.notify();
    }
}

fn stars(count: u32) -> String {
    if count >= 1000 { format!("{:.1}k", count as f32 / 1000.) } else { count.to_string() }
}

pub struct ListSection {
    list: Entity<ListState<PackageDelegate>>,
    language: Option<&'static str>,
}

impl ListSection {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| ListState::new(PackageDelegate::new(), window, cx).searchable(true));
        Self { list, language: None }
    }

    fn set_language(&mut self, language: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        self.language = language;
        self.list.update(cx, |list, cx| {
            list.delegate_mut().language = language;
            list.delegate_mut().refilter();
            list.set_selected_index(None, window, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn detail(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let list = self.list.read(cx);
        // Read from the highlight itself, since a search moves it without an event.
        let Some(pkg) = list.selected_index().and_then(|ix| list.delegate().package(ix)) else {
            let rows = &list.delegate().rows;
            let total: u32 = rows.iter().map(|&ix| PACKAGES[ix].stars).sum();
            return v_flex()
                .gap_2()
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::MEDIUM)
                        .child(Text::new("list-summary".into(), format!("{} packages", rows.len()).into())),
                )
                .child(meta("list-stars", format!("{} stars between them", stars(total)), cx))
                .child(
                    div()
                        .pt_2()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(Text::new("list-pick".into(), "Pick a package to see its details.".into())),
                )
                .into_any_element();
        };
        v_flex()
            .id(pkg.name)
            .gap_3()
            .child(meta("detail-kicker", format!("v{}", pkg.version), cx))
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(Text::new("detail-name".into(), pkg.name.into())))
            .child(fact("language", pkg.language.into(), cx))
            .child(fact("license", pkg.license.into(), cx))
            .child(fact("stars", stars(pkg.stars).into(), cx))
            .child(
                div().pt_2().child(Button::new("install").primary().label(format!("Install {}", pkg.name)).on_click(
                    move |_, window, cx| {
                        let note = Notification::success(format!("{} {} installed", pkg.name, pkg.version));
                        window.push_notification(note.title("Installed"), cx);
                    },
                )),
            )
            .into_any_element()
    }
}

fn fact(label: &'static str, value: SharedString, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    h_flex()
        .id(label)
        .h(rems(2.))
        .justify_between()
        .border_b_1()
        .border_color(theme.border)
        .child(meta("label", label, cx))
        .child(div().text_sm().child(Text::new("value".into(), value)))
}

impl Render for ListSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let picked = self.language;
        div()
            .child(masthead(
                "list",
                "07 / display",
                "List",
                "A virtualized, searchable Kit list. Search matches the name or the license.",
                cx,
            ))
            .child(
                ButtonGroup::new("language-filter")
                    .outline()
                    .small()
                    .children([None].into_iter().chain(LANGUAGES.map(Some)).map(|language| {
                        Button::new(language.unwrap_or("lang-all"))
                            .label(language.unwrap_or("All"))
                            .selected(picked == language)
                            .on_click(cx.listener(move |this, _, window, cx| this.set_language(language, window, cx)))
                    })),
            )
            .child(
                h_flex()
                    .pt_4()
                    .gap_6()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(rems(21.))
                            .border_1()
                            .border_color(theme.border)
                            .rounded(theme.radius)
                            .child(List::new(&self.list).search_placeholder("Search packages")),
                    )
                    .child(div().w(rems(14.)).flex_shrink_0().child(self.detail(cx))),
            )
    }
}
