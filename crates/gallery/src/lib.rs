pub mod gallery;
mod sections;
pub mod theme;

use gpui_kit::{App, AppContext as _, Entity, Window};
use gpui_kit::component::Root;

/// Registers fonts, Kit and the theme. Called once before the window opens.
pub fn setup(cx: &mut App) {
    gpui_kit::init(cx);
    theme::install_fonts(cx);
    theme::install_theme(cx);
}

/// Builds the root view for a window that covers the whole host client area.
pub fn root(window: &mut Window, cx: &mut App) -> Entity<Root> {
    let gallery = cx.new(|cx| gallery::Gallery::new(window, cx));
    gallery::transparent_root(gallery, window, cx)
}

#[cfg(windows)]
gpui_hook::entry!(gpui_hook::Overlay::new(root).setup(setup).assets(gpui_kit::assets::Assets));
