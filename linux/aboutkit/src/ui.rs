//! The page itself: AboutScreen.kt in GTK. Same sections, order, texts and behaviour.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::adw;
use crate::adw::prelude::*;
use crate::color::{Palette, Rgba, TIERS};
use crate::css;
use crate::data::{self, App, LicenceLink};
use crate::gtk::{self, gdk, gio, glib};
use crate::notes;
use crate::Theme;

/// What every part of one page shares.
struct Ctx {
    /// The page's own CSS class, `aboutkit-pN`.
    class: String,
    version: String,
    palette: Rc<Cell<Palette>>,
    /// The page's toasts; also what dialogs are shown over.
    overlay: glib::WeakRef<adw::ToastOverlay>,
    /// Drawn with the palette (the rand notes): redrawn when the theme changes.
    fans: RefCell<Vec<glib::WeakRef<gtk::DrawingArea>>>,
}

type C = Rc<Ctx>;

fn d() -> &'static data::Data {
    data::data()
}

// ─── Small helpers ──────────────────────────────────────────────────────────────────────────

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// One line, cut off with "…" when too long.
fn line_label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    l.set_wrap(false);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_single_line_mode(true);
    l
}

fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

fn margins(w: &impl IsA<gtk::Widget>, top: i32, end: i32, bottom: i32, start: i32) {
    w.set_margin_top(top);
    w.set_margin_end(end);
    w.set_margin_bottom(bottom);
    w.set_margin_start(start);
}

/// The padding the Compose sections give their content: 18 at the sides and bottom.
fn body() -> gtk::Box {
    let b = vbox(0);
    margins(&b, 0, 18, 18, 18);
    b
}

fn texture(bytes: &'static [u8]) -> Option<gdk::Texture> {
    gdk::Texture::from_bytes(&glib::Bytes::from_static(bytes)).ok()
}

fn picture(bytes: Option<&'static [u8]>, size: i32, classes: &[&str]) -> Option<gtk::Image> {
    let tex = texture(bytes?)?;
    let img = gtk::Image::from_paintable(Some(&tex));
    img.set_pixel_size(size);
    img.set_size_request(size, size);
    img.set_overflow(gtk::Overflow::Hidden);
    for c in classes {
        img.add_css_class(c);
    }
    Some(img)
}

fn line() -> gtk::Box {
    let l = hbox(0);
    l.add_css_class("ak-line");
    l.set_size_request(-1, 1);
    l
}

fn toast(overlay: &adw::ToastOverlay, text: &str) {
    let t = adw::Toast::new(text);
    t.set_timeout(2);
    overlay.add_toast(t);
}

fn enc(s: &str) -> String {
    glib::Uri::escape_string(s, None, false).to_string()
}

/// "Contact me about …": WhatsApp when there's a number, else e-mail, else the website.
fn contact_uri(subject: &str) -> String {
    let sh = &d().shared;
    if !sh.whatsapp.is_empty() {
        format!("https://wa.me/{}?text={}", sh.whatsapp, enc(subject))
    } else if !sh.email.is_empty() {
        format!("mailto:{}?subject={}", sh.email, enc(subject))
    } else {
        sh.website.clone()
    }
}

fn window_of(w: &impl IsA<gtk::Widget>) -> Option<gtk::Window> {
    w.as_ref().root().and_then(|r| r.downcast::<gtk::Window>().ok())
}

/// Opens a link in the browser or mail app. Empty opens the website.
fn open_link(ctx: &C, url: &str) {
    let target = if url.is_empty() { d().shared.website.clone() } else { url.to_string() };
    if target.is_empty() {
        return;
    }
    let Some(overlay) = ctx.overlay.upgrade() else { return };
    let shown = target.clone();
    let window = window_of(&overlay);
    let weak = overlay.downgrade();
    gtk::UriLauncher::new(&target).launch(window.as_ref(), None::<&gio::Cancellable>, move |res| {
        if let Err(e) = res {
            if !e.matches(gtk::DialogError::Dismissed) && !e.matches(gtk::DialogError::Cancelled) {
                if let Some(overlay) = weak.upgrade() {
                    toast(&overlay, &format!("No app on this computer can open {shown}"));
                }
            }
        }
    });
}

/// A pill-shaped link button (AboutChip).
fn chip(ctx: &C, text: &str, highlight: bool, url: impl Fn() -> String + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("ak-chip");
    if highlight {
        b.add_css_class("ak-hi");
    }
    b.set_halign(gtk::Align::Start);
    let c = ctx.clone();
    b.connect_clicked(move |_| open_link(&c, &url()));
    b
}

fn chip_row() -> gtk::Box {
    let r = hbox(6);
    r.set_halign(gtk::Align::Start);
    r
}

/// The rand notes in a drawing area of this size.
fn fan(ctx: &C, width: i32, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(width);
    area.set_content_height(height);
    area.set_halign(gtk::Align::Center);
    let palette = ctx.palette.clone();
    area.set_draw_func(move |_, cr, w, h| notes::draw_fan(cr, w as f64, h as f64, palette.get().note_shadow()));
    ctx.fans.borrow_mut().push(area.downgrade());
    area
}

/// An app's icon, or its glyph on a tile of its colour (the app's accent when it has none).
fn app_icon(app: &App, size: i32) -> gtk::Widget {
    let big = size > 44;
    if let Some(img) = picture(data::file(&app.icon), size, &[if big { "ak-icon-big" } else { "ak-icon" }]) {
        img.set_halign(gtk::Align::Center);
        return img.upcast();
    }
    let tile = glyph_tile(&app.glyph, Rgba::parse(&app.color), size);
    if big {
        tile.add_css_class("ak-big");
    }
    tile.upcast()
}

fn glyph_tile(glyph: &str, color: Option<Rgba>, size: i32) -> gtk::Box {
    let tile = vbox(0);
    tile.set_size_request(size, size);
    tile.set_halign(gtk::Align::Center);
    tile.set_valign(gtk::Align::Center);
    tile.add_css_class("ak-glyph-tile");
    tile.add_css_class(&color.map(css::tile_class).unwrap_or_else(|| "ak-tile-accent".into()));
    let one = glyph.chars().count() == 1;
    let class = match (size > 44, one) {
        (true, true) => "ak-s30",
        (true, false) => "ak-s22",
        (false, true) => "ak-s22",
        (false, false) => "ak-s16",
    };
    let l = gtk::Label::new(Some(glyph));
    l.add_css_class(class);
    l.add_css_class("ak-bold");
    l.set_vexpand(true);
    l.set_halign(gtk::Align::Center);
    l.set_valign(gtk::Align::Center);
    tile.append(&l);
    tile
}

// ─── Cards and sections ─────────────────────────────────────────────────────────────────────

/// A full-width panel: 13 px corners, 1 px border. Every section sits in one.
fn card() -> gtk::Box {
    let c = vbox(0);
    c.add_css_class("ak-card");
    c.set_overflow(gtk::Overflow::Hidden);
    c
}

/// A section header picture, 44 px, with an optional word on its lower part.
fn section_icon(name: &str, badge: Option<&str>) -> Option<gtk::Widget> {
    let img = picture(d().image(name), 44, &[])?;
    let Some(badge) = badge else { return Some(img.upcast()) };
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&img));
    let l = gtk::Label::new(Some(badge));
    for c in ["ak-s8", "ak-heavy", "ak-black-text"] {
        l.add_css_class(c);
    }
    l.set_halign(gtk::Align::Center);
    l.set_valign(gtk::Align::Start);
    l.set_margin_top(28);
    overlay.add_overlay(&l);
    overlay.set_valign(gtk::Align::Center);
    Some(overlay.upcast())
}

/// Picture (or glyph tile), title and one-line summary: the header of the bigger sections.
fn header_row(icon: Option<gtk::Widget>, title: &str, summary: &str) -> gtk::Box {
    let row = hbox(14);
    margins(&row, 14, 16, 14, 16);
    row.set_size_request(-1, 72 - 28);
    if let Some(icon) = icon {
        icon.set_valign(gtk::Align::Center);
        row.append(&icon);
    }
    let texts = vbox(2);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    texts.append(&line_label(title, &["ak-text", "ak-s16", "ak-semibold"]));
    if !summary.is_empty() {
        texts.append(&line_label(summary, &["ak-muted", "ak-s12"]));
    }
    row.append(&texts);
    row
}

fn divider() -> gtk::Box {
    let l = line();
    margins(&l, 0, 18, 14, 18);
    l
}

/// An always-open card, for the short sections: a small heading, or with `icon` the same header
/// as the folding sections (picture, title, summary) without the chevron.
fn plain_section(title: &str, icon: Option<&str>, summary: &str, band: bool, content: &impl IsA<gtk::Widget>) -> gtk::Box {
    let c = card();
    if band {
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        strip.set_homogeneous(true);
        for i in 0..notes::RAND_NOTES.len() {
            let b = hbox(0);
            b.add_css_class(&format!("ak-band-{i}"));
            b.set_size_request(-1, 4);
            strip.append(&b);
        }
        c.append(&strip);
    }
    match icon.and_then(|i| section_icon(i, None)) {
        None => {
            let l = label(&title.to_uppercase(), &["ak-eyebrow"]);
            margins(&l, 18, 18, 10, 18);
            c.append(&l);
        }
        Some(pic) => {
            c.append(&header_row(Some(pic), title, summary));
            c.append(&divider());
        }
    }
    c.append(content);
    c
}

struct Fold {
    id: String,
    revealer: gtk::Revealer,
    chevron: gtk::Image,
}

type Folds = Rc<RefCell<Vec<Fold>>>;

/// Accordion: every section starts collapsed, and opening one closes the others.
fn toggle(folds: &Folds, id: &str) {
    for f in folds.borrow().iter() {
        let open = f.id == id && !f.revealer.reveals_child();
        f.revealer.set_reveal_child(open);
        if open {
            f.chevron.add_css_class("ak-open");
        } else {
            f.chevron.remove_css_class("ak-open");
        }
    }
}

/// A card that shows only its header (icon, title, one-line summary, chevron) until clicked.
fn fold_section(
    folds: &Folds,
    id: &str,
    glyph: &str,
    title: &str,
    summary: &str,
    icon: &str,
    badge: Option<&str>,
    content: &impl IsA<gtk::Widget>,
    open: bool,
) -> gtk::Box {
    let c = card();
    let pic = section_icon(icon, badge).unwrap_or_else(|| {
        let t = glyph_tile(glyph, None, 40);
        t.upcast()
    });
    let row = header_row(Some(pic), title, summary);
    // The theme's own expander arrow, turned over when open (as in libadwaita's expander rows).
    let chevron = gtk::Image::from_icon_name("pan-down-symbolic");
    chevron.set_pixel_size(16);
    chevron.set_valign(gtk::Align::Center);
    chevron.add_css_class("ak-chevron");
    if open {
        chevron.add_css_class("ak-open");
    }
    chevron.set_margin_start(0);
    chevron.set_margin_end(3);
    row.append(&chevron);

    let head = gtk::Button::new();
    head.add_css_class("ak-flat");
    head.add_css_class("ak-fold-head");
    head.set_child(Some(&row));
    c.append(&head);

    let inner = vbox(0);
    inner.append(&divider());
    inner.append(content);
    let revealer = gtk::Revealer::new();
    revealer.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    revealer.set_transition_duration(220);
    revealer.set_child(Some(&inner));
    revealer.set_reveal_child(open);
    c.append(&revealer);

    folds.borrow_mut().push(Fold { id: id.to_string(), revealer, chevron });
    let folds = folds.clone();
    let id = id.to_string();
    head.connect_clicked(move |_| toggle(&folds, &id));
    c
}

// ─── The sections ───────────────────────────────────────────────────────────────────────────

fn loved_file() -> Option<PathBuf> {
    let name = glib::prgname()?;
    Some(glib::user_config_dir().join(name.as_str()).join("aboutkit-loved"))
}

fn welcome(ctx: &C) -> gtk::Box {
    let data = d();
    let page = &data.page;
    let c = card();
    let col = vbox(0);
    margins(&col, 18, 18, 18, 18);

    let top = hbox(10);
    let glyph = gtk::Label::new(Some(&page.glyph));
    for cl in ["ak-accent", "ak-s28"] {
        glyph.add_css_class(cl);
    }
    top.append(&glyph);
    let names = vbox(0);
    names.set_valign(gtk::Align::Center);
    names.append(&label(&page.name, &["ak-text", "ak-s18", "ak-semibold"]));
    let price = if page.business { "" } else { page.price_label.as_str() };
    let version = if price.is_empty() { format!("Version {}", ctx.version) } else { format!("Version {} · {}", ctx.version, price) };
    names.append(&label(&version, &["ak-mono", "ak-s10", "ak-muted"]));
    top.append(&names);
    col.append(&top);

    let text = if page.business { &data.shared.text.welcome_business } else { &data.shared.text.welcome };
    let w = label(text, &["ak-soft", "ak-s14", "ak-lh"]);
    w.set_margin_top(12);
    col.append(&w);

    // Remembered in the app's own config folder, under AboutKit's name so it can't clash.
    let loved = Rc::new(Cell::new(loved_file().map(|f| f.exists()).unwrap_or(false)));
    let love = gtk::Button::new();
    love.add_css_class("ak-love");
    love.set_margin_top(14);
    let inner = hbox(8);
    inner.set_halign(gtk::Align::Center);
    // A star, not a heart: the page has enough hearts.
    let star = gtk::Image::new();
    star.set_pixel_size(18);
    let words = gtk::Label::new(None);
    for cl in ["ak-s14", "ak-semibold"] {
        words.add_css_class(cl);
    }
    inner.append(&star);
    inner.append(&words);
    love.set_child(Some(&inner));
    let show = {
        let (star, words, love) = (star.clone(), words.clone(), love.downgrade());
        move |on: bool| {
            star.set_icon_name(Some(if on { "starred-symbolic" } else { "non-starred-symbolic" }));
            words.set_label(if on { "Thanks, good to know!" } else { "I love this app" });
            if let Some(love) = love.upgrade() {
                if on {
                    love.add_css_class("ak-loved");
                } else {
                    love.remove_css_class("ak-loved");
                }
            }
        }
    };
    show(loved.get());
    let c2 = ctx.clone();
    love.connect_clicked(move |_| {
        loved.set(true);
        show(true);
        if let Some(f) = loved_file() {
            if let Some(dir) = f.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(f, "1\n");
        }
        if let Some(o) = c2.overlay.upgrade() {
            toast(&o, "Thanks, good to know!");
        }
    });
    col.append(&love);
    c.append(&col);
    c
}

fn support(ctx: &C) -> gtk::Box {
    let row = hbox(14);
    margins(&row, 0, 18, 18, 18);
    let l = label(&d().page.support_line, &["ak-muted", "ak-s13", "ak-lh"]);
    l.set_hexpand(true);
    l.set_valign(gtk::Align::Start);
    row.append(&l);

    // The "Donate" logo: a hand of rand notes fanned out.
    let badge = gtk::Button::new();
    badge.add_css_class("ak-flat");
    badge.set_valign(gtk::Align::Start);
    badge.set_tooltip_text(Some("Donate"));
    let col = vbox(6);
    margins(&col, 6, 4, 6, 4);
    col.append(&fan(ctx, 84, 58));
    let word = label("DONATE", &["ak-mono", "ak-s10", "ak-gold", "ak-bold", "ak-spaced"]);
    word.set_wrap(false);
    word.set_halign(gtk::Align::Center);
    word.set_xalign(0.5);
    col.append(&word);
    badge.set_child(Some(&col));
    let c = ctx.clone();
    badge.connect_clicked(move |_| donate_dialog(&c));
    row.append(&badge);
    row
}

fn sponsors(ctx: &C) -> gtk::Box {
    let b = body();
    let sh = &d().shared;
    let tier_of = |t: &str| TIERS.iter().position(|(id, label, _)| id.eq_ignore_ascii_case(t) || label.eq_ignore_ascii_case(t)).unwrap_or(TIERS.len() - 1);
    let mut list: Vec<_> = sh.sponsors.iter().collect();
    list.sort_by_key(|s| tier_of(&s.tier));
    if list.is_empty() {
        b.append(&label(&sh.text.sponsors_empty, &["ak-muted", "ak-s13", "ak-lh"]));
    }
    for s in list {
        let (_, tier_label, hex) = TIERS[tier_of(&s.tier)];
        let tier_class = format!("ak-tier-{hex:06x}");
        let row = hbox(10);
        margins(&row, 6, 0, 6, 0);
        let icon: gtk::Widget = match picture(data::file(&s.icon), 36, &["ak-sponsor-icon", &tier_class]) {
            Some(i) => i.upcast(),
            None => glyph_tile(&s.name.chars().next().map(String::from).unwrap_or_default(), None, 36).upcast(),
        };
        row.append(&icon);
        let texts = vbox(0);
        texts.set_hexpand(true);
        texts.append(&line_label(&s.name, &["ak-text", "ak-s14"]));
        texts.append(&line_label(&s.line, &["ak-muted", "ak-s12"]));
        row.append(&texts);
        let t = label(tier_label, &["ak-mono", "ak-s10", &tier_class]);
        t.set_valign(gtk::Align::Center);
        row.append(&t);
        let btn = gtk::Button::new();
        btn.add_css_class("ak-flat");
        btn.set_child(Some(&row));
        let (c, url) = (ctx.clone(), s.url.clone());
        btn.connect_clicked(move |_| open_link(&c, &url));
        b.append(&btn);
    }
    let become_ = chip(ctx, "Become a sponsor →", false, || {
        let sh = &d().shared;
        if sh.sponsor_url.is_empty() { contact_uri("I'd like to sponsor your apps") } else { sh.sponsor_url.clone() }
    });
    become_.set_margin_top(10);
    b.append(&become_);
    b
}

fn app_tile(name: &str, icon: gtk::Widget, on_click: impl Fn() + 'static) -> gtk::Button {
    let col = vbox(5);
    margins(&col, 4, 0, 4, 0);
    col.append(&icon);
    let l = gtk::Label::new(Some(name));
    for c in ["ak-soft", "ak-s10"] {
        l.add_css_class(c);
    }
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_justify(gtk::Justification::Center);
    l.set_xalign(0.5);
    l.set_lines(2);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_max_width_chars(10);
    col.append(&l);
    let b = gtk::Button::new();
    b.add_css_class("ak-flat");
    b.set_child(Some(&col));
    b.set_valign(gtk::Align::Start);
    b.connect_clicked(move |_| on_click());
    b
}

/// Small icons, four to a row; `ask_tile` adds "I need an app for…" at the end.
fn app_grid(ctx: &C, apps: &[App], ask_tile: bool, paid: bool) -> gtk::Grid {
    let grid = gtk::Grid::new();
    grid.set_column_homogeneous(true);
    grid.set_column_spacing(6);
    grid.set_row_spacing(12);
    let mut tiles: Vec<gtk::Button> = apps
        .iter()
        .map(|app| {
            let (c, a) = (ctx.clone(), app.clone());
            app_tile(&app.name, app_icon(app, 40), move || app_dialog(&c, &a, paid))
        })
        .collect();
    if ask_tile {
        let plus = glyph_tile("+", None, 40);
        plus.add_css_class("ak-ask");
        let c = ctx.clone();
        tiles.push(app_tile("I need an app for…", plus.upcast(), move || open_link(&c, &contact_uri("I need an app for…"))));
    }
    let n = tiles.len();
    for (i, t) in tiles.into_iter().enumerate() {
        grid.attach(&t, (i % 4) as i32, (i / 4) as i32, 1, 1);
    }
    // Keep the tiles the same width as in a full row.
    for i in n..4 {
        let filler = hbox(0);
        filler.set_hexpand(true);
        grid.attach(&filler, i as i32, 0, 1, 1);
    }
    grid
}

fn free_apps(ctx: &C) -> gtk::Box {
    let b = body();
    b.append(&app_grid(ctx, &d().free_apps(), true, false));
    b
}

fn paid_apps(ctx: &C) -> gtk::Box {
    let b = body();
    b.append(&label(&d().shared.text.paid_intro, &["ak-muted", "ak-s12", "ak-lh"]));
    let grid = app_grid(ctx, &d().paid_apps(), false, true);
    grid.set_margin_top(12);
    b.append(&grid);
    b
}

fn contact(ctx: &C) -> gtk::Box {
    let b = body();
    let sh = &d().shared;
    let app = d().page.name.clone();
    b.append(&label(&sh.name, &["ak-text", "ak-s15", "ak-semibold"]));
    if !sh.email.is_empty() {
        b.append(&label(&sh.email, &["ak-mono", "ak-s12", "ak-accent"]));
    }
    let l = label(&sh.text.contact_line, &["ak-muted", "ak-s13", "ak-lh"]);
    l.set_margin_top(8);
    b.append(&l);
    let row = chip_row();
    row.set_margin_top(12);
    if !sh.whatsapp.is_empty() {
        let a = app.clone();
        row.append(&chip(ctx, "WhatsApp", false, move || {
            format!("https://wa.me/{}?text={}", d().shared.whatsapp, enc(&format!("Hi! About {a}: ")))
        }));
    }
    if !sh.email.is_empty() {
        let a = app.clone();
        row.append(&chip(ctx, "E-mail", false, move || format!("mailto:{}?subject={}", d().shared.email, enc(&a))));
    }
    row.append(&chip(ctx, "Website", false, || d().shared.website.clone()));
    b.append(&row);
    b
}

/// A short point with a small accent glyph: a bold lead-in, then one sentence.
fn point(glyph: &str, title: &str, text: &str) -> gtk::Box {
    let row = hbox(0);
    let g = label(glyph, &["ak-accent", "ak-s13", "ak-bold"]);
    g.set_wrap(false);
    g.set_size_request(26, -1);
    g.set_valign(gtk::Align::Start);
    row.append(&g);
    let col = vbox(0);
    col.set_hexpand(true);
    col.append(&label(title, &["ak-text", "ak-s13", "ak-semibold"]));
    col.append(&label(text, &["ak-muted", "ak-s13", "ak-lh"]));
    row.append(&col);
    row
}

/// How the apps are made: with AI, but always by a person. Also open source and bugs.
fn made_with_ai(ctx: &C) -> gtk::Box {
    let data = d();
    let sh = &data.shared;
    let b = body();
    let top = hbox(14);
    // Claude's terracotta. A neutral spark, not Anthropic's logo.
    let spark = gtk::Label::new(Some("✳"));
    spark.add_css_class("ak-claude");
    spark.set_size_request(46, 46);
    spark.set_valign(gtk::Align::Center);
    top.append(&spark);
    let texts = vbox(0);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    texts.append(&label("Built with Claude, by a person", &["ak-text", "ak-s15", "ak-semibold"]));
    texts.append(&label(&format!("Designed, checked and tested by {}", sh.name), &["ak-muted", "ak-s12"]));
    top.append(&texts);
    b.append(&top);

    let t = label(&sh.text.made_with_ai, &["ak-soft", "ak-s13", "ak-lh"]);
    t.set_margin_top(12);
    b.append(&t);

    let open_source = if data.page.business { &sh.text.open_source_business } else { &sh.text.open_source };
    let mut gap = 14;
    if !open_source.is_empty() {
        let p = point("{ }", "Open source", open_source);
        p.set_margin_top(gap);
        b.append(&p);
        gap = 10;
    }
    let p = point("⚑", "Found a bug?", &sh.text.bug_line);
    p.set_margin_top(gap);
    b.append(&p);

    let row = chip_row();
    row.set_margin_top(12);
    let app = data.page.name.clone();
    row.append(&chip(ctx, "Report a bug →", true, move || contact_uri(&format!("Bug in {app}: "))));
    if !sh.open_source_url.is_empty() {
        row.append(&chip(ctx, "See the code", false, || d().shared.open_source_url.clone()));
    }
    b.append(&row);
    b
}

fn changelog() -> gtk::Box {
    let b = body();
    let list = vbox(0);
    for (i, r) in d().page.changelog.iter().enumerate() {
        if i > 0 {
            let l = line();
            margins(&l, 12, 0, 12, 0);
            list.append(&l);
        }
        let head = hbox(10);
        let pill = gtk::Label::new(Some(&format!("v{}", r.version)));
        pill.add_css_class("ak-pill");
        pill.set_valign(gtk::Align::Center);
        head.append(&pill);
        let texts = vbox(0);
        texts.set_hexpand(true);
        texts.append(&label(&r.credit, &["ak-text", "ak-s15", "ak-semibold"]));
        texts.append(&label(&r.date, &["ak-mono", "ak-s10", "ak-dim"]));
        head.append(&texts);
        list.append(&head);
        let items = vbox(0);
        items.set_margin_top(5);
        for item in &r.items {
            let row = hbox(0);
            margins(&row, 3, 0, 0, 4);
            let bullet = label("•", &["ak-accent", "ak-s13", "ak-lh"]);
            bullet.set_size_request(14, -1);
            bullet.set_valign(gtk::Align::Start);
            row.append(&bullet);
            let t = label(item, &["ak-soft", "ak-s13", "ak-lh"]);
            t.set_hexpand(true);
            row.append(&t);
            items.append(&row);
        }
        list.append(&items);
    }
    // A long list scrolls inside the card (340 px), as on Android. GTK can't size a scrolled
    // window to wrapped text below that, so short lists (up to three releases) are shown whole.
    if d().page.changelog.len() > 3 {
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
        scroll.set_min_content_height(340);
        scroll.set_max_content_height(340);
        scroll.set_child(Some(&list));
        b.append(&scroll);
    } else {
        b.append(&list);
    }
    b
}

fn licences(ctx: &C) -> gtk::Box {
    let data = d();
    let page = &data.page;
    let b = body();
    let free = if page.business { "" } else { " Free to use." };
    let heading = format!("{} {} © {} {}.{free}", page.name, ctx.version, page.copyright_year, data.shared.name);
    if page.licences.is_empty() {
        b.append(&label(&heading, &["ak-muted", "ak-s12", "ak-lh"]));
    }
    for (i, g) in page.licences.iter().enumerate() {
        let intro = if i == 0 { format!("{heading} {}", g.intro) } else { g.intro.clone() };
        let l = label(&intro, &["ak-muted", "ak-s12", "ak-lh"]);
        if i > 0 {
            l.set_margin_top(14);
        }
        b.append(&l);
        let libs = vbox(0);
        libs.set_margin_top(6);
        for lib in &g.libraries {
            let row = hbox(8);
            margins(&row, 4, 0, 4, 0);
            let col = vbox(0);
            col.set_hexpand(true);
            col.append(&label(&lib.name, &["ak-soft", "ak-s13"]));
            if !lib.by.is_empty() {
                col.append(&label(&lib.by, &["ak-dim", "ak-s11"]));
            }
            row.append(&col);
            if !lib.version.is_empty() {
                let v = label(&lib.version, &["ak-mono", "ak-s10", "ak-muted"]);
                v.set_wrap(false);
                v.set_valign(gtk::Align::Start);
                row.append(&v);
            }
            libs.append(&row);
        }
        b.append(&libs);
        for (j, link) in g.links.iter().enumerate() {
            let chip = gtk::Button::with_label(&link.label);
            chip.add_css_class("ak-chip");
            chip.set_halign(gtk::Align::Start);
            chip.set_margin_top(if j == 0 { 10 } else { 6 });
            let (c, link) = (ctx.clone(), link.clone());
            chip.connect_clicked(move |_| {
                if !link.text.is_empty() {
                    licence_dialog(&c, &link);
                } else {
                    open_link(&c, &link.url);
                }
            });
            b.append(&chip);
        }
    }
    let foot = &data.shared.text.licence_footnote;
    if !foot.is_empty() {
        let f = label(foot, &["ak-dim", "ak-s11", "ak-lh"]);
        f.set_margin_top(10);
        b.append(&f);
    }
    b
}

/// The last line of the page, pinned to the bottom so it's always in view.
fn custom_app_bar(ctx: &C) -> gtk::Button {
    let bar = gtk::Button::new();
    bar.add_css_class("ak-bar");
    let row = hbox(8);
    let l = label("Need help with a custom app?", &["ak-soft", "ak-s13"]);
    l.set_hexpand(true);
    row.append(&l);
    let tap = label("Tap here →", &["ak-accent", "ak-s13", "ak-semibold"]);
    tap.set_wrap(false);
    row.append(&tap);
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(600);
    clamp.set_child(Some(&row));
    bar.set_child(Some(&clamp));
    let c = ctx.clone();
    bar.connect_clicked(move |_| {
        let sh = &d().shared;
        let url = if sh.custom_app_url.is_empty() { contact_uri("I need a custom app") } else { sh.custom_app_url.clone() };
        open_link(&c, &url);
    });
    bar
}

// ─── Dialogs ────────────────────────────────────────────────────────────────────────────────

/// A libadwaita dialog in the page's colours, with its own toasts.
/// `min_height`: for content GTK can't size by itself (a text view); 0 for the others.
fn dialog(ctx: &C, title: &str, width: i32, min_height: i32, content: &impl IsA<gtk::Widget>) -> (adw::Dialog, adw::ToastOverlay) {
    let dlg = adw::Dialog::new();
    dlg.set_title(title);
    dlg.set_content_width(width);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(620.max(min_height));
    if min_height > 0 {
        scroll.set_min_content_height(min_height);
    }
    scroll.set_child(Some(content));
    let overlay = adw::ToastOverlay::new();
    overlay.set_child(Some(&scroll));
    view.set_content(Some(&overlay));
    for c in ["aboutkit", ctx.class.as_str(), "ak-dialog"] {
        view.add_css_class(c);
    }
    dlg.set_child(Some(&view));
    dlg.present(ctx.overlay.upgrade().as_ref());
    (dlg, overlay)
}

fn dialog_button(text: &str, quiet: bool) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("ak-dialog-button");
    if quiet {
        b.add_css_class("ak-quiet");
    }
    b
}

/// How to donate: PayShap ID (click to copy) and a button to ask for bank details by e-mail.
fn donate_dialog(ctx: &C) {
    let sh = &d().shared;
    let col = vbox(0);
    margins(&col, 4, 24, 24, 24);
    col.append(&fan(ctx, 150, 100));
    let intro = label(&sh.text.donate_intro, &["ak-soft", "ak-s14", "ak-lh"]);
    intro.set_justify(gtk::Justification::Center);
    intro.set_xalign(0.5);
    intro.set_margin_top(14);
    col.append(&intro);

    if let Some(tex) = d().image("payshap_logo").and_then(texture) {
        let pic = gtk::Picture::for_paintable(&tex);
        pic.set_can_shrink(true);
        pic.set_content_fit(gtk::ContentFit::Contain);
        pic.set_overflow(gtk::Overflow::Hidden);
        pic.add_css_class("ak-logo");
        pic.set_alternative_text(Some("PayShap"));
        // 200 px wide, like the Compose page.
        let clamp = adw::Clamp::new();
        clamp.set_maximum_size(200);
        clamp.set_tightening_threshold(200);
        clamp.set_child(Some(&pic));
        clamp.set_margin_top(16);
        col.append(&clamp);
    }

    let copy = gtk::Button::new();
    if !sh.payshap_id.is_empty() {
        let cap = label("ShapID", &["ak-mono", "ak-s10", "ak-muted", "ak-spaced"]);
        cap.set_wrap(false);
        cap.set_halign(gtk::Align::Center);
        cap.set_margin_top(12);
        col.append(&cap);
        copy.add_css_class("ak-copy");
        copy.set_halign(gtk::Align::Center);
        copy.set_margin_top(4);
        let row = hbox(10);
        let id = label(&sh.payshap_id, &["ak-mono", "ak-s16", "ak-semibold", "ak-text"]);
        id.set_wrap(false);
        row.append(&id);
        let c = label("Copy", &["ak-accent", "ak-s12"]);
        c.set_wrap(false);
        c.set_valign(gtk::Align::Center);
        row.append(&c);
        copy.set_child(Some(&row));
        copy.set_tooltip_text(Some("Copy the ShapID"));
        col.append(&copy);
    }

    let request = gtk::Button::new();
    request.add_css_class("ak-action");
    request.set_margin_top(18);
    let row = hbox(8);
    row.set_halign(gtk::Align::Center);
    for (text, classes) in [("✉", &["ak-s12"][..]), ("Request bank details", &["ak-s13", "ak-semibold"][..])] {
        let l = label(text, classes);
        l.set_wrap(false);
        row.append(&l);
    }
    request.set_child(Some(&row));
    col.append(&request);

    let (dlg, overlay) = dialog(ctx, "Donate", 380, 0, &col);
    copy.connect_clicked(move |b| {
        b.clipboard().set_text(&d().shared.payshap_id);
        toast(&overlay, "ShapID copied");
    });
    let c = ctx.clone();
    request.connect_clicked(move |_| {
        dlg.close();
        open_link(&c, &format!("mailto:{}?subject={}", d().shared.email, enc("Bank details for a donation")));
    });
}

/// The small dialog when an app's icon is clicked: what it is, what it does, where it runs.
fn app_dialog(ctx: &C, app: &App, paid: bool) {
    let is_this_app = app.name == d().page.name;
    let col = vbox(0);
    margins(&col, 0, 24, 18, 24);
    col.append(&app_icon(app, 56));
    let name = label(&app.name, &["ak-text", "ak-s20title"]);
    name.set_xalign(0.5);
    name.set_justify(gtk::Justification::Center);
    name.set_margin_top(14);
    col.append(&name);
    let line = label(&app.line, &["ak-accent", "ak-s13"]);
    line.set_xalign(0.5);
    line.set_justify(gtk::Justification::Center);
    col.append(&line);
    let about = label(if app.about.is_empty() { &app.line } else { &app.about }, &["ak-soft", "ak-s14", "ak-lh"]);
    about.set_margin_top(16);
    col.append(&about);
    let mut tag = Vec::new();
    if !app.platforms.is_empty() {
        tag.push(app.platforms.as_str());
    }
    if paid {
        tag.push("Paid, for businesses");
    } else if !is_this_app {
        tag.push("Free");
    }
    if !app.platforms.is_empty() || paid {
        let t = label(&tag.join(" · "), &["ak-mono", "ak-s11", "ak-muted"]);
        t.set_margin_top(12);
        col.append(&t);
    }

    let buttons = hbox(8);
    buttons.set_halign(gtk::Align::End);
    buttons.set_margin_top(20);
    let close = dialog_button("Close", true);
    buttons.append(&close);
    let action: Option<(String, String)> = if is_this_app {
        None
    } else if !app.url.is_empty() {
        Some(("Open".into(), app.url.clone()))
    } else if paid {
        Some(("Ask about it".into(), contact_uri(&format!("I'd like to know more about {}", app.name))))
    } else {
        Some(("Ask for it".into(), contact_uri(&format!("I'd like to try {}", app.name))))
    };
    let action_button = action.as_ref().map(|(text, _)| {
        let b = dialog_button(text, false);
        buttons.append(&b);
        b
    });
    col.append(&buttons);

    let (dlg, _) = dialog(ctx, "", 380, 0, &col);
    let d2 = dlg.clone();
    close.connect_clicked(move |_| {
        d2.close();
    });
    if let (Some(b), Some((_, url))) = (action_button, action) {
        let c = ctx.clone();
        b.connect_clicked(move |_| {
            dlg.close();
            open_link(&c, &url);
        });
    }
}

fn licence_dialog(ctx: &C, link: &LicenceLink) {
    let text = data::text(&link.text).unwrap_or_else(|| {
        if link.url.is_empty() { "https://www.apache.org/licenses/LICENSE-2.0".into() } else { link.url.clone() }
    });
    // A read-only text view: selectable, without a label's select-all when it takes the focus.
    let view = gtk::TextView::new();
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_monospace(true);
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.buffer().set_text(&text);
    view.add_css_class("ak-licence-text");
    margins(&view, 0, 20, 20, 20);
    dialog(ctx, &link.title, 560, 460, &view);
}

// ─── The theme ──────────────────────────────────────────────────────────────────────────────

/// background, text and accent from libadwaita: light or dark, and its accent colour.
fn adwaita_colors(widget: &impl IsA<gtk::Widget>) -> (Rgba, Rgba, Rgba) {
    let sm = adw::StyleManager::default();
    let dark = sm.is_dark();
    #[allow(deprecated)]
    let style = widget.as_ref().style_context();
    #[allow(deprecated)]
    let look = |name: &str| style.lookup_color(name).map(Rgba::from);
    let (def_bg, def_fg, def_accent) = if dark {
        (Rgba::hex(0x222226), Rgba::hex(0xFFFFFF), Rgba::hex(0x78AEED))
    } else {
        (Rgba::hex(0xFAFAFB), Rgba { r: 0.0, g: 0.0, b: 6.0 / 255.0, a: 0.8 }, Rgba::hex(0x1C71D8))
    };
    let bg = look("window_bg_color");
    let fg = look("window_fg_color");
    #[cfg(feature = "adw-1-6")]
    let accent: Option<Rgba> = Some(sm.accent_color().to_standalone_rgba(dark).into());
    #[cfg(not(feature = "adw-1-6"))]
    let accent = look("accent_color");
    if std::env::var_os("ABOUTKIT_DEBUG").is_some() {
        eprintln!("aboutkit: dark={dark} theme bg={bg:?} fg={fg:?} accent={accent:?}");
    }
    // A theme colour that doesn't fit light/dark (e.g. looked up too early) falls back too.
    let bg = bg.filter(|c| (c.luminance() > 0.5) != dark).unwrap_or(def_bg);
    (bg, fg.unwrap_or(def_fg), accent.unwrap_or(def_accent))
}

static NEXT: AtomicUsize = AtomicUsize::new(1);

/// Builds the page. Returns it and its CSS class.
pub(crate) fn build(version: &str, theme: Option<Theme>, open: Option<&str>) -> (gtk::Widget, String) {
    let _ = adw::init();
    let class = format!("aboutkit-p{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let overlay = adw::ToastOverlay::new();
    overlay.add_css_class("aboutkit");
    overlay.add_css_class(&class);

    let palette_of = {
        let weak = overlay.downgrade();
        move || match theme {
            Some(t) => Palette::from_theme(t.background, t.text, t.accent),
            None => {
                let (bg, fg, accent) = match weak.upgrade() {
                    Some(o) => adwaita_colors(&o),
                    None => adwaita_colors(&gtk::Label::new(None)),
                };
                Palette::from_theme(bg, fg, accent)
            }
        }
    };
    let ctx: C = Rc::new(Ctx {
        class: class.clone(),
        version: version.to_string(),
        palette: Rc::new(Cell::new(palette_of())),
        overlay: overlay.downgrade(),
        fans: RefCell::new(Vec::new()),
    });

    // The stylesheet, scoped to this page's class.
    let tile_colors: Vec<Rgba> = d().apps.iter().filter_map(|a| Rgba::parse(&a.color)).collect();
    let provider = gtk::CssProvider::new();
    let load = {
        let (provider, class, palette) = (provider.clone(), class.clone(), ctx.palette.clone());
        move || {
            #[allow(deprecated)]
            provider.load_from_data(&css::stylesheet(&class, &palette.get(), &tile_colors));
        }
    };
    load();
    let display = overlay.display();
    #[allow(deprecated)]
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);

    // Follow libadwaita when it changes (light/dark, accent colour).
    if theme.is_none() {
        let sm = adw::StyleManager::default();
        let refresh = {
            let ctx = Rc::downgrade(&ctx);
            let load = load.clone();
            let palette_of = palette_of.clone();
            move || {
                let (ctx, load, palette_of) = (ctx.clone(), load.clone(), palette_of.clone());
                // After libadwaita has swapped its own stylesheet.
                glib::idle_add_local_once(move || {
                    let Some(ctx) = ctx.upgrade() else { return };
                    ctx.palette.set(palette_of());
                    load();
                    for f in ctx.fans.borrow().iter() {
                        if let Some(f) = f.upgrade() {
                            f.queue_draw();
                        }
                    }
                });
            }
        };
        let r1 = refresh.clone();
        let r2 = refresh.clone();
        let ids = RefCell::new(vec![
            sm.connect_notify_local(Some("dark"), move |_, _| r1()),
            sm.connect_notify_local(Some("accent-color"), move |_, _| r2()),
            sm.connect_notify_local(Some("high-contrast"), move |_, _| refresh()),
        ]);
        overlay.connect_destroy(move |_| {
            let sm = adw::StyleManager::default();
            for id in ids.borrow_mut().drain(..) {
                sm.disconnect(id);
            }
        });
    }
    {
        let (display, provider) = (display.clone(), provider.clone());
        overlay.connect_destroy(move |_| {
            #[allow(deprecated)]
            gtk::style_context_remove_provider_for_display(&display, &provider);
        });
    }

    let data = d();
    let column = vbox(12);
    margins(&column, 12, 12, 20, 12);
    let folds: Folds = Rc::new(RefCell::new(Vec::new()));

    if !data.present {
        let c = card();
        let l = label("AboutKit: no data bundle was built in. Run AboutKit/tools/aboutkit.py sync.", &["ak-muted", "ak-s13"]);
        margins(&l, 18, 18, 18, 18);
        c.append(&l);
        column.append(&c);
    } else {
        let business = data.page.business;
        column.append(&welcome(&ctx));
        // Short sections stay open; only the long ones fold up.
        if !business {
            column.append(&plain_section("Support my work", None, "", true, &support(&ctx)));
            column.append(&plain_section("Sponsors", None, "", false, &sponsors(&ctx)));
            let free = data.free_apps();
            let summary = format!("{} apps · tap one to read more", free.len());
            column.append(&fold_section(
                &folds,
                "free",
                "▦",
                "My free apps",
                &summary,
                "section_free",
                Some("FREE"),
                &free_apps(&ctx),
                open == Some("free"),
            ));
        }
        if !data.paid_apps().is_empty() {
            column.append(&plain_section("Apps for your business", Some("section_paid"), "Paid apps for companies", false, &paid_apps(&ctx)));
        }
        column.append(&plain_section("Get in touch", None, "", false, &contact(&ctx)));
        column.append(&plain_section("How these apps are made", None, "", false, &made_with_ai(&ctx)));
        if let Some(first) = data.page.changelog.first() {
            let summary = format!("Version {} · what's new", first.version);
            column.append(&fold_section(
                &folds,
                "changelog",
                "↻",
                "Changelog",
                &summary,
                "section_changelog",
                None,
                &changelog(),
                open == Some("changelog"),
            ));
        }
        column.append(&fold_section(
            &folds,
            "licences",
            "§",
            "Licences",
            &data.page.licences_summary,
            "section_licences",
            None,
            &licences(&ctx),
            open == Some("licences"),
        ));
    }

    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(600);
    clamp.set_tightening_threshold(520);
    clamp.set_child(Some(&column));
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_hscrollbar_policy(gtk::PolicyType::Never);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&clamp));

    let page = vbox(0);
    page.append(&scroll);
    if data.present {
        page.append(&custom_app_bar(&ctx));
    }
    overlay.set_child(Some(&page));
    (overlay.upcast(), class)
}
