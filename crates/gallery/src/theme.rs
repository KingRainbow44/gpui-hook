use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry, try_parse_color};
use gpui_kit::*;

const THEME_SET: &str = include_str!("../themes/theme.json");
const LIGHT: &str = "Overlay Gallery Light";
const DARK: &str = "Overlay Gallery Dark";

pub const DISPLAY: &str = "Bricolage Grotesque";
pub const DISPLAY_WEIGHT: FontWeight = FontWeight(700.);

/// Embeds the dealt pairing; Wine prefixes ship almost no fonts of their own.
pub fn install_fonts(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/bricolage-grotesque/BricolageGrotesque-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/bricolage-grotesque/BricolageGrotesque-Medium.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/bricolage-grotesque/BricolageGrotesque-SemiBold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/bricolage-grotesque/BricolageGrotesque-Bold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/hanken-grotesk/HankenGrotesk-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/hanken-grotesk/HankenGrotesk-Medium.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/hanken-grotesk/HankenGrotesk-SemiBold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/hanken-grotesk/HankenGrotesk-Bold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/martian-mono/MartianMono-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/martian-mono/MartianMono-Medium.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/martian-mono/MartianMono-SemiBold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/martian-mono/MartianMono-Bold.ttf")),
        ])
        .expect("bundled fonts load");
}

/// Registers the dealt set and opens in dark, which is where blueprint starts.
pub fn install_theme(cx: &mut App) {
    ThemeRegistry::global_mut(cx)
        .load_themes_from_str(THEME_SET)
        .expect("theme.json is a valid Kit ThemeSet");
    let registry = ThemeRegistry::global(cx);
    let light = registry.themes().get(LIGHT).cloned().expect("light theme is in the set");
    let dark = registry.themes().get(DARK).cloned().expect("dark theme is in the set");
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
    });
    cx.set_global(Prefs::default());
    Theme::change(ThemeMode::Dark, None, cx);
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Accent {
    #[default]
    Dealt,
    Cyan,
    Green,
    Blue,
    Magenta,
}

impl Accent {
    pub const ALL: [Accent; 5] = [Accent::Dealt, Accent::Cyan, Accent::Green, Accent::Blue, Accent::Magenta];

    pub fn name(self) -> &'static str {
        match self {
            Accent::Dealt => "Drafting",
            Accent::Cyan => "Cyan",
            Accent::Green => "Green",
            Accent::Blue => "Blue",
            Accent::Magenta => "Magenta",
        }
    }

    /// Reads the swatch from the loaded palette, so it follows light and dark.
    pub fn color(self, theme: &Theme) -> Hsla {
        let config = if theme.is_dark() { &theme.dark_theme } else { &theme.light_theme };
        match self {
            Accent::Dealt => config
                .colors
                .primary
                .as_ref()
                .and_then(|hex| try_parse_color(hex).ok())
                .unwrap_or(theme.primary),
            Accent::Cyan => theme.cyan,
            Accent::Green => theme.green,
            Accent::Blue => theme.blue,
            Accent::Magenta => theme.magenta,
        }
    }
}

#[derive(Clone, Copy)]
pub struct Prefs {
    pub accent: Accent,
    pub font_size: Pixels,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { accent: Accent::Dealt, font_size: px(16.) }
    }
}

impl Global for Prefs {}

pub fn prefs(cx: &App) -> Prefs {
    *cx.global::<Prefs>()
}

pub fn reset(cx: &mut App) {
    cx.set_global(Prefs::default());
    set_mode(ThemeMode::Dark, cx);
}

pub fn set_mode(mode: ThemeMode, cx: &mut App) {
    Theme::change(mode, None, cx);
    apply_prefs(cx);
}

pub fn set_accent(accent: Accent, cx: &mut App) {
    cx.global_mut::<Prefs>().accent = accent;
    apply_prefs(cx);
}

pub fn set_font_size(size: Pixels, cx: &mut App) {
    cx.global_mut::<Prefs>().font_size = size;
    apply_prefs(cx);
}

// Mode changes reload the palette, so the picked accent and scale go back on top.
fn apply_prefs(cx: &mut App) {
    let prefs = prefs(cx);
    Theme::update(cx, |theme| {
        theme.font_size = prefs.font_size;
        let accent = prefs.accent.color(theme);
        let ink = readable_on(accent, [theme.background, theme.foreground, theme.primary_foreground]);
        let hover = accent.opacity(0.88);
        let pressed = accent.opacity(0.76);
        theme.primary = accent;
        theme.primary_hover = hover;
        theme.primary_active = pressed;
        theme.primary_foreground = ink;
        theme.button_primary = accent;
        theme.button_primary_hover = hover;
        theme.button_primary_active = pressed;
        theme.button_primary_foreground = ink;
        theme.sidebar_primary = accent;
        theme.sidebar_primary_foreground = ink;
        theme.ring = accent;
        theme.slider_bar = accent;
        theme.progress_bar = accent;
        theme.list_active = accent.opacity(0.18);
        theme.list_active_border = accent;
        theme.drag_border = accent;
        theme.chart_1 = accent;
        theme.selection = accent.opacity(0.3);
    });
}

fn readable_on(fill: Hsla, candidates: [Hsla; 3]) -> Hsla {
    candidates
        .into_iter()
        .max_by(|a, b| contrast(fill, *a).total_cmp(&contrast(fill, *b)))
        .unwrap_or(candidates[0])
}

fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

fn luminance(color: Hsla) -> f32 {
    let rgb = color.to_rgb();
    let channel = |c: f32| if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
}
