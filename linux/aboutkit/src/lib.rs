//! AboutKit for GTK 4 / libadwaita: the About page shared by all of Hardus's apps, the same page
//! as the Android (Jetpack Compose) version in AboutKit/about.
//!
//! The content (texts, apps list, this app's changelog and licences, pictures) comes from the
//! data bundle that `AboutKit/tools/aboutkit.py sync` writes to `bundle/` beside this crate; the
//! build script embeds it in the binary, so nothing is read from disk at run time.
//!
//! ```ignore
//! // Cargo.toml: aboutkit = { path = "aboutkit", features = ["gtk-0-11"] }  (gtk4 0.11)
//! //        or: aboutkit = { path = "aboutkit/gtk-0-9" }                   (gtk4 0.9)
//! let about = aboutkit::page(env!("CARGO_PKG_VERSION"), None); // a widget to put anywhere
//! aboutkit::show_window(Some(&window), env!("CARGO_PKG_VERSION")); // or its own window
//! ```

// Which gtk4/libadwaita: set by the manifest (Cargo.toml for 0.11, gtk-0-9/Cargo.toml for 0.9).
#[cfg(feature = "gtk-0-9")]
pub use adw_07 as adw;
#[cfg(feature = "gtk-0-9")]
pub use gtk4_09 as gtk;
#[cfg(feature = "gtk-0-11")]
pub use adw_09 as adw;
#[cfg(feature = "gtk-0-11")]
pub use gtk4_011 as gtk;

mod color;
mod css;
mod data;
mod notes;
mod ui;

pub use color::Rgba;

use adw::prelude::*;

/// The colours to build the page from. The panels, lines and greys are mixed from these three,
/// like `AboutColors.fromTheme()` on Android. Leave it out (`None`) to follow libadwaita: light
/// or dark, and its accent colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub background: Rgba,
    pub text: Rgba,
    /// Chips, links, version pill, bullets: the app's brand colour.
    pub accent: Rgba,
}

impl Theme {
    pub fn new(background: Rgba, text: Rgba, accent: Rgba) -> Self {
        Theme { background, text, accent }
    }

    /// From colours like "#101311" (also "#RGB" and "#AARRGGBB"); None if one doesn't parse.
    pub fn from_hex(background: &str, text: &str, accent: &str) -> Option<Self> {
        Some(Theme { background: Rgba::parse(background)?, text: Rgba::parse(text)?, accent: Rgba::parse(accent)? })
    }

    pub fn from_gdk(background: &gtk::gdk::RGBA, text: &gtk::gdk::RGBA, accent: &gtk::gdk::RGBA) -> Self {
        Theme { background: (*background).into(), text: (*text).into(), accent: (*accent).into() }
    }
}

impl From<gtk::gdk::RGBA> for Rgba {
    fn from(c: gtk::gdk::RGBA) -> Self {
        Rgba { r: c.red(), g: c.green(), b: c.blue(), a: c.alpha() }
    }
}

/// The About page as a widget: a scrolling page with the "Need help with a custom app?" bar
/// pinned at its bottom, and its own toasts. Put it in a window, a dialog or a navigation page.
/// `version` is the app's version (e.g. `env!("CARGO_PKG_VERSION")`).
pub fn page(version: &str, theme: Option<Theme>) -> gtk::Widget {
    ui::build(version, theme, None).0
}

/// [`page`] with one folding section open at the start: "free", "changelog" or "licences".
pub fn page_with_section(version: &str, theme: Option<Theme>, section: Option<&str>) -> gtk::Widget {
    ui::build(version, theme, section).0
}

/// Opens the About page in its own window (titled "About"), over `parent` when given.
pub fn show_window(parent: Option<&impl IsA<gtk::Window>>, version: &str) -> adw::Window {
    show_window_with(parent, version, None)
}

/// [`show_window`] with the page's colours set by the app instead of libadwaita.
pub fn show_window_with(parent: Option<&impl IsA<gtk::Window>>, version: &str, theme: Option<Theme>) -> adw::Window {
    let (page, class) = ui::build(version, theme, None);
    let header = adw::HeaderBar::new();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&page));
    view.add_css_class("aboutkit");
    view.add_css_class(&class);
    view.add_css_class("ak-window");

    let window = adw::Window::new();
    window.set_title(Some("About"));
    window.set_default_size(460, 860);
    window.set_content(Some(&view));
    if let Some(parent) = parent {
        window.set_transient_for(Some(parent));
        window.set_modal(true);
    }
    window.present();
    window
}
