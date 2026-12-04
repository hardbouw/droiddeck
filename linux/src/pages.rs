//! The window's pages: Devices (Gtk.ColumnView + Adw.Dialog details), Files,
//! Clipboard, Photos, Apps, Transfers, Folder sync, Settings.

use crate::App;
use adw::prelude::*;
use droiddeck_core::device::{DeviceState, Transport};
use droiddeck_core::files::FileEntry;
use droiddeck_core::i18n::tr;
use droiddeck_core::sync::{SyncAction, SyncActionKind, SyncDirection};
use droiddeck_core::tracker::DeviceInfo;
use droiddeck_core::transfers::{TransferInfo, TransferState};
use glib::BoxedAnyObject;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

fn fmt_bytes(n: u64) -> String {
    glib::format_size(n).to_string()
}

fn fmt_time(secs: i64) -> String {
    glib::DateTime::from_unix_local(secs).and_then(|d| d.format("%Y-%m-%d %H:%M")).map(|s| s.to_string()).unwrap_or_default()
}

fn state_label(d: &DeviceInfo) -> String {
    if !d.hint.is_empty() {
        return if d.state == DeviceState::Unauthorized { tr("hint.unauthorized") } else { d.hint.clone() };
    }
    match d.state {
        DeviceState::Device => tr("label.connected"),
        other => other.label().to_string(),
    }
}

fn transport_label(t: Transport) -> &'static str {
    match t {
        Transport::Link => "Link (Wi-Fi)",
        other => other.label(),
    }
}

fn battery_text(d: &DeviceInfo) -> String {
    d.battery_percent.map(|b| format!("{b}%{}", if d.charging { " ⚡" } else { "" })).unwrap_or_else(|| "—".into())
}

fn page_box() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 16);
    b.set_margin_top(24);
    b.set_margin_bottom(24);
    b.set_margin_start(24);
    b.set_margin_end(24);
    b
}

fn toolbar() -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, 6)
}

fn button(label: &str) -> gtk::Button {
    gtk::Button::with_label(label)
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().child(child).vexpand(true).hexpand(true).build()
}

fn clear_listbox(l: &gtk::ListBox) {
    while let Some(c) = l.first_child() {
        l.remove(&c);
    }
}

pub struct Pages {
    stack: adw::ViewStack,
    devices_store: gio::ListStore,
    files: Rc<FilesPage>,
    clip_list: gtk::ListBox,
    clip_search: gtk::SearchEntry,
    transfers_list: gtk::ListBox,
    /// One row per job, updated in place (FT9, old F6).
    transfer_rows: RefCell<BTreeMap<u64, TransferRow>>,
    app: std::rc::Weak<App>,
    pairing_dialog: RefCell<Option<adw::Dialog>>,
}

impl Pages {
    pub fn new(app: &Rc<App>, stack: &adw::ViewStack) -> Self {
        let devices_store = gio::ListStore::new::<BoxedAnyObject>();
        stack.add_titled_with_icon(&devices_page(app, &devices_store), Some("devices"), &tr("tab.devices"), "phone-symbolic");
        let files = FilesPage::new(app);
        stack.add_titled_with_icon(&files.root, Some("files"), &tr("tab.files"), "folder-symbolic");

        // Clipboard
        let clip_list = gtk::ListBox::new();
        clip_list.add_css_class("boxed-list");
        let clip_search = gtk::SearchEntry::new();
        stack.add_titled_with_icon(&clipboard_page(app, &clip_list, &clip_search), Some("clipboard"), &tr("tab.clipboard"), "edit-paste-symbolic");

        stack.add_titled_with_icon(&photos_page(app), Some("photos"), &tr("tab.photos"), "image-x-generic-symbolic");


        stack.add_titled_with_icon(&apps_page(app), Some("apps"), &tr("tab.apps"), "view-app-grid-symbolic");

        let transfers_list = gtk::ListBox::new();
        transfers_list.add_css_class("boxed-list");
        stack.add_titled_with_icon(&transfers_page(app, &transfers_list), Some("transfers"), &tr("tab.transfers"), "folder-download-symbolic");

        stack.add_titled_with_icon(&sync_page(app), Some("sync"), &tr("tab.sync"), "emblem-synchronizing-symbolic");
        stack.add_titled_with_icon(&speed_test_page(app), Some("speed"), &tr("tab.speed_test"), "power-profile-performance-symbolic");
        #[cfg(feature = "mirror")]
        stack.add_titled_with_icon(&crate::mirror::mirror_page(app), Some("mirror"), &tr("action.mirror"), "video-display-symbolic");
        #[cfg(feature = "mirror")]
        stack.add_titled_with_icon(&crate::webcam::webcam_page(app), Some("webcam"), &tr("tab.webcam"), "camera-web-symbolic");
        stack.add_titled_with_icon(&settings_page(app), Some("settings"), &tr("tab.settings"), "emblem-system-symbolic");

        let p = Self {
            stack: stack.clone(),
            devices_store,
            files,
            clip_list,
            clip_search,
            transfers_list,
            transfer_rows: RefCell::new(BTreeMap::new()),
            app: Rc::downgrade(app),
            pairing_dialog: RefCell::new(None),
        };
        p.reload_clips(app);
        p
    }

    pub fn show(&self, name: &str) {
        self.stack.set_visible_child_name(name);
    }

    pub fn devices_changed(&self, app: &Rc<App>) {
        self.devices_store.remove_all();
        for d in app.devices.borrow().iter() {
            self.devices_store.append(&BoxedAnyObject::new(d.clone()));
        }
        self.files.device_changed(app);
    }

    pub fn transfer_updated(&self, t: &TransferInfo) {
        let Some(app) = self.app.upgrade() else { return };
        let mut rows = self.transfer_rows.borrow_mut();
        let was_done = rows.get(&t.id).map(|r| r.state == TransferState::Done).unwrap_or(false);
        let row = rows.entry(t.id).or_insert_with(|| {
            let r = TransferRow::new(&app, t);
            self.transfers_list.prepend(&r.row);
            r
        });
        row.update(t);
        drop(rows);
        // A copy into the folder on screen finished: show it (FM11).
        if t.state == TransferState::Done && !was_done {
            self.files.transfer_done(t);
        }
    }

    /// Forget rows of finished jobs (after Clear).
    pub fn prune_transfers(&self, app: &Rc<App>) {
        let live: std::collections::HashSet<u64> = app.core.transfers().iter().map(|t| t.id).collect();
        self.transfer_rows.borrow_mut().retain(|id, r| {
            let keep = live.contains(id);
            if !keep {
                self.transfers_list.remove(&r.row);
            }
            keep
        });
    }

    pub fn reload_clips(&self, app: &Rc<App>) {
        clear_listbox(&self.clip_list);
        for c in app.core.clipboard_history(self.clip_search.text().to_string(), 300) {
            let title = if c.kind == "image" { "🖼 image".to_string() } else { c.text.chars().take(200).collect::<String>() };
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&title).as_str())
                .subtitle(format!("{}{} · {}", if c.pinned { "📌 " } else { "" }, if c.device.is_empty() { c.source.clone() } else { c.device.clone() }, fmt_time(c.ts)))
                .build();
            row.set_title_lines(3);
            let copy = gtk::Button::from_icon_name("edit-copy-symbolic");
            copy.set_valign(gtk::Align::Center);
            copy.set_tooltip_text(Some(&tr("action.copy")));
            let me = app.clone();
            let c2 = c.clone();
            copy.connect_clicked(move |_| {
                if c2.kind != "text" {
                    me.toast("DroidDeck syncs text only");
                    return;
                }
                // Moves the entry to the top instead of adding it again (CB8).
                let _ = me.core.clip_copied_from_history(c2.id);
                *me.last_clip_seen.borrow_mut() = c2.text.clone();
                if let Some(cb) = me.clipboard() {
                    cb.set_text(&c2.text);
                }
                me.toast(&tr("msg.copied"));
                if let Some(p) = me.pages.borrow().as_ref() {
                    p.reload_clips(&me);
                }
            });
            let send = gtk::Button::from_icon_name("document-send-symbolic");
            send.set_valign(gtk::Align::Center);
            send.set_tooltip_text(Some(&tr("action.resend")));
            let me = app.clone();
            let id = c.id;
            send.connect_clicked(move |_| {
                let s = me.serial().unwrap_or_default();
                me.run("Send", move |core| core.resend_clip(id, s), |me, _| me.toast(&tr("msg.sent")));
            });
            let pin = gtk::Button::from_icon_name(if c.pinned { "view-pin-symbolic" } else { "pin-symbolic" });
            pin.set_valign(gtk::Align::Center);
            pin.set_tooltip_text(Some(&tr(if c.pinned { "action.unpin" } else { "action.pin" })));
            let me = app.clone();
            let pinned = c.pinned;
            pin.connect_clicked(move |_| {
                let _ = me.core.clip_set_pinned(id, !pinned);
                if let Some(p) = me.pages.borrow().as_ref() {
                    p.reload_clips(&me);
                }
            });
            let del = gtk::Button::from_icon_name("user-trash-symbolic");
            del.set_valign(gtk::Align::Center);
            let me = app.clone();
            del.connect_clicked(move |_| {
                let _ = me.core.clip_delete(id);
                if let Some(p) = me.pages.borrow().as_ref() {
                    p.reload_clips(&me);
                }
            });
            for b in [copy, send, pin, del] {
                b.add_css_class("flat");
                row.add_suffix(&b);
            }
            self.clip_list.append(&row);
        }
    }

    pub fn show_pairing(&self, app: &Rc<App>, t: droiddeck_core::ffi::PairingTicket) {
        let content = page_box();
        content.append(&gtk::Label::new(Some(&tr("label.scan_qr"))));
        let pic = gtk::Picture::for_filename(&t.qr_png_path);
        pic.set_size_request(300, 300);
        content.append(&pic);
        let fp = gtk::Label::new(Some(&format!("Desktop certificate {}", t.fingerprint)));
        fp.add_css_class("monospace");
        content.append(&fp);
        let d = adw::Dialog::builder().title(tr("action.pair")).child(&content).content_width(380).build();
        let me = app.clone();
        d.connect_closed(move |_| me.core.stop_pairing());
        if let Some(w) = app.window.borrow().as_ref() {
            d.present(Some(w));
        }
        *self.pairing_dialog.borrow_mut() = Some(d);
    }

    pub fn close_pairing(&self) {
        if let Some(d) = self.pairing_dialog.borrow_mut().take() {
            d.close();
        }
    }
}

// ---------------- Devices ----------------

fn devices_page(app: &Rc<App>, store: &gio::ListStore) -> gtk::Widget {
    let b = page_box();
    let hero = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    hero.add_css_class("deck-hero");
    let icon = gtk::Image::from_icon_name("phone-symbolic");
    icon.set_pixel_size(64);
    icon.add_css_class("accent");
    hero.append(&icon);
    let intro = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let title = gtk::Label::new(Some("Bring your devices together"));
    title.add_css_class("title-1");
    title.set_xalign(0.0);
    intro.append(&title);
    let description = gtk::Label::new(Some("Move files, share your clipboard, and bring your phone screen to your desktop."));
    description.set_xalign(0.0);
    description.set_wrap(true);
    description.add_css_class("dim-label");
    intro.append(&description);
    hero.append(&intro);
    b.append(&hero);
    let heading = gtk::Label::new(Some("Your devices"));
    heading.add_css_class("title-3");
    heading.set_xalign(0.0);
    b.append(&heading);

    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.add_css_class("boxed-list");
    list.add_css_class("deck-devices");
    list.bind_model(Some(store), |obj| {
        let obj = obj.downcast_ref::<BoxedAnyObject>().unwrap();
        let d = obj.borrow::<DeviceInfo>();
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&d.name).as_str())
            .subtitle(glib::markup_escape_text(&format!("{} · {} · {}\n{}", d.model, transport_label(d.transport), battery_text(&d), state_label(&d))).as_str())
            .activatable(true).build();
        let icon = gtk::Image::from_icon_name("phone-symbolic");
        icon.set_pixel_size(32);
        icon.add_css_class(if d.state == DeviceState::Device { "accent" } else { "warning" });
        row.add_prefix(&icon);
        let arrow = gtk::Image::from_icon_name("go-next-symbolic");
        arrow.add_css_class("dim-label");
        row.add_suffix(&arrow);
        row.upcast()
    });
    let me = app.clone();
    let devices = store.clone();
    list.connect_row_activated(move |_, row| {
        if let Some(obj) = devices.item(row.index() as u32).and_downcast::<BoxedAnyObject>() {
            let d = obj.borrow::<DeviceInfo>().clone();
            if d.state == DeviceState::Device {
                *me.selected.borrow_mut() = Some(d.serial.clone());
                me.update_battery_label();
                if let Some(p) = me.pages.borrow().as_ref() { p.files.device_changed(&me); }
            }
            device_dialog(&me, &d);
        }
    });
    let empty = adw::StatusPage::builder().icon_name("cable-connector-symbolic")
        .title("Connect your phone")
        .description("Connect your Android phone with a USB cable, unlock it, and approve the connection prompt. To go wireless, open your device details after connecting over USB and pair the companion app.").build();
    let state = gtk::Stack::new();
    state.set_vexpand(true);
    state.add_named(&list, Some("list"));
    state.add_named(&empty, Some("empty"));
    state.set_visible_child_name("empty");
    let st = state.clone();
    store.connect_items_changed(move |s, _, _, _| st.set_visible_child_name(if s.n_items() == 0 { "empty" } else { "list" }));
    b.append(&state);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    actions.set_homogeneous(true);
    for (label, action) in [(tr("action.send_file"), "app.send-file"), (tr("action.open_files"), "app.open-files"), (tr("action.clip_push"), "app.push-clipboard")] {
        let button = gtk::Button::with_label(&label);
        button.set_action_name(Some(action));
        button.add_css_class("pill");
        actions.append(&button);
    }
    actions.set_sensitive(false);
    let me = app.clone();
    let quick = actions.clone();
    store.connect_items_changed(move |_, _, _, _| quick.set_sensitive(me.selected_device().is_some()));
    b.append(&actions);
    scrolled(&b).upcast()
}

fn device_dialog(app: &Rc<App>, d: &DeviceInfo) {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder().title(glib::markup_escape_text(&d.name).as_str()).description(glib::markup_escape_text(&format!("{} {}", d.manufacturer, d.model)).as_str()).build();
    let row = |k: &str, v: &str| {
        let r = adw::ActionRow::builder().title(k).subtitle(glib::markup_escape_text(v).as_str()).build();
        r.set_subtitle_selectable(true);
        r
    };
    if !d.hint.is_empty() {
        let r = row("⚠", &state_label(d));
        r.add_css_class("warning");
        group.add(&r);
    }
    group.add(&row("Serial", &d.serial));
    group.add(&row(&tr("col.state"), &state_label(d)));
    group.add(&row(&tr("col.connection"), &format!("{}{}", transport_label(d.transport), d.usb_path.as_ref().map(|u| format!(" ({u})")).unwrap_or_default())));
    group.add(&row("Android", &if d.android_version.is_empty() { "—".into() } else { format!("{} (SDK {})", d.android_version, d.sdk) }));
    group.add(&row(&tr("label.battery"), &format!("{} {} {}", battery_text(d), d.battery_status, d.battery_temp_c.map(|t| format!("{t:.1} °C")).unwrap_or_default())));
    group.add(&row(&tr("label.link"), &tr(if d.link_connected { "label.connected" } else { "label.disconnected" })));
    let clip = app.core.clipboard_status(d.serial.clone());
    if !clip.text.is_empty() {
        group.add(&row(&tr("tab.clipboard"), &clip.text));
    }
    page.add(&group);

    if d.state == DeviceState::Device {
        let vols = adw::PreferencesGroup::builder().title("Storage").build();
        page.add(&vols);
        let serial = d.serial.clone();
        let vg = vols.clone();
        app.run(
            "Storage",
            move |c| Ok(c.volumes(serial)),
            move |_, list| {
                for v in list {
                    let r = adw::ActionRow::builder()
                        .title(glib::markup_escape_text(&v.label).as_str())
                        .subtitle(if v.total_bytes > 0 { format!("{} free of {}", fmt_bytes(v.free_bytes), fmt_bytes(v.total_bytes)) } else { v.path.clone() })
                        .build();
                    vg.add(&r);
                }
            },
        );
        let actions = adw::PreferencesGroup::new();
        let bx = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let open = button(&tr("action.open_files"));
        open.set_action_name(Some("app.open-files"));
        bx.append(&open);
        if d.transport == Transport::Usb {
            let pair = button(&tr("action.pair"));
            let me = app.clone();
            let s = d.serial.clone();
            pair.connect_clicked(move |_| {
                let s = s.clone();
                me.run("Pair", move |c| c.pair_over_usb(s), |me, t| {
                    if let Some(p) = me.pages.borrow().as_ref() {
                        p.show_pairing(me, t)
                    }
                });
            });
            bx.append(&pair);
            let wifi = button("Wireless adb");
            let me = app.clone();
            let s = d.serial.clone();
            wifi.connect_clicked(move |_| {
                let s = s.clone();
                me.run("Wireless", move |c| c.enable_wireless(s), |me, a| me.toast(&format!("Wireless adb on {a}")));
            });
            bx.append(&wifi);
        }
        if matches!(d.transport, Transport::Usb | Transport::Wifi) {
            let shot = button("Screenshot");
            let me = app.clone();
            let s = d.serial.clone();
            shot.connect_clicked(move |_| {
                let s = s.clone();
                let dir = glib::user_special_dir(glib::UserDirectory::Pictures).unwrap_or_else(glib::home_dir).to_string_lossy().into_owned();
                me.run("Screenshot", move |c| c.screenshot(s, dir), |me, p| me.toast(&format!("Saved {p}")));
            });
            bx.append(&shot);
        }
        actions.add(&bx);
        page.add(&actions);
    }
    let dialog = adw::Dialog::builder().title(tr("tab.devices")).child(&page).content_width(480).content_height(560).build();
    if let Some(w) = app.window.borrow().as_ref() {
        dialog.present(Some(w));
    }
}

// ---------------- Files ----------------

pub struct FilesPage {
    root: gtk::Widget,
    list: gtk::ListBox,
    path: RefCell<String>,
    path_label: gtk::Entry,
    volumes: gtk::DropDown,
    volume_paths: RefCell<Vec<String>>,
    volume_labels: RefCell<Vec<String>>,
    /// The phone mounted for the file manager (FUSE folder or WebDAV URL); used for drag-out.
    mount: RefCell<Option<droiddeck_core::ffi::MountInfo>>,
    serial: RefCell<Option<String>>,
    /// The folder as listed by the phone.
    entries: RefCell<Vec<FileEntry>>,
    /// Phone search results; while Some, they are shown instead of the folder.
    results: RefCell<Option<Vec<FileEntry>>>,
    /// Bumped by every search and Cancel so a late answer is ignored.
    search_token: std::cell::Cell<u64>,
    /// The rows on screen, in order, after filter and sort.
    shown: RefCell<Vec<FileEntry>>,
    filter: gtk::SearchEntry,
    sort: gtk::DropDown,
    desc: gtk::ToggleButton,
    hidden: gtk::ToggleButton,
    thorough: gtk::CheckButton,
    select: gtk::ToggleButton,
    selected: RefCell<std::collections::HashSet<String>>,
    checks: RefCell<Vec<(String, gtk::CheckButton)>>,
    sel_bar: gtk::ActionBar,
    sel_label: gtk::Label,
    banner: adw::Banner,
    spinner: gtk::Spinner,
    /// Back / forward history (FM9).
    back: RefCell<Vec<String>>,
    forward: RefCell<Vec<String>>,
    back_btn: gtk::Button,
    fwd_btn: gtk::Button,
    /// Cut or copied phone items (paths, cut) for Paste (FM5).
    clip: RefCell<Option<(Vec<String>, bool)>>,
    paste_btn: gtk::Button,
    /// Open these local copies when their transfer is Done (FM7).
    pending_open: RefCell<BTreeMap<u64, String>>,
    status: gtk::Label,
    volume_free: RefCell<Vec<u64>>,
    scroller: gtk::ScrolledWindow,
    /// After the next load, focus this row (the folder we came up from).
    focus_after_load: RefCell<Option<String>>,
    app: RefCell<Option<Rc<App>>>,
}

/// Sort keys of the Files page, in drop-down order.
const SORT_KEYS: [&str; 4] = ["col.name", "col.size", "col.modified", "col.kind"];

fn file_kind(e: &FileEntry) -> String {
    if e.is_dir {
        return String::new();
    }
    match e.name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_lowercase(),
        _ => String::new(),
    }
}

/// Folders first, then the chosen key; names break ties in natural order.
fn sort_files(v: &mut [FileEntry], key: u32, desc: bool) {
    use droiddeck_core::files::natural_cmp;
    v.sort_by(|a, b| {
        let by_key = match key {
            1 => a.size.cmp(&b.size),
            2 => a.mtime.cmp(&b.mtime),
            3 => file_kind(a).cmp(&file_kind(b)),
            _ => std::cmp::Ordering::Equal,
        }
        .then_with(|| natural_cmp(&a.name, &b.name));
        b.is_dir.cmp(&a.is_dir).then(if desc { by_key.reverse() } else { by_key })
    });
}

impl FilesPage {
    fn new(app: &Rc<App>) -> Rc<Self> {
        let b = page_box();
        let bar = toolbar();
        let volumes = gtk::DropDown::from_strings(&[]);
        let back_btn = gtk::Button::from_icon_name("go-previous-symbolic");
        back_btn.set_tooltip_text(Some("Back (Alt+Left)"));
        let fwd_btn = gtk::Button::from_icon_name("go-next-symbolic");
        fwd_btn.set_tooltip_text(Some("Forward (Alt+Right)"));
        let up = gtk::Button::from_icon_name("go-up-symbolic");
        up.set_tooltip_text(Some("Up (Alt+Up)"));
        // The path: type one and press Enter (Ctrl+L), FM9.
        let path_label = gtk::Entry::new();
        path_label.set_hexpand(true);
        let paste_btn = gtk::Button::from_icon_name("edit-paste-symbolic");
        paste_btn.set_visible(false);
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        let newdir = gtk::Button::from_icon_name("folder-new-symbolic");
        newdir.set_tooltip_text(Some(&tr("action.new_folder")));
        let upload = gtk::Button::from_icon_name("document-send-symbolic");
        upload.set_tooltip_text(Some(&tr("action.upload")));
        let mount = gtk::Button::from_icon_name("folder-remote-symbolic");
        mount.set_tooltip_text(Some(&tr("action.open_files")));
        mount.set_action_name(Some("app.open-files"));
        for w in [volumes.upcast_ref::<gtk::Widget>(), back_btn.upcast_ref(), fwd_btn.upcast_ref(), up.upcast_ref(), path_label.upcast_ref(), refresh.upcast_ref(), newdir.upcast_ref(), paste_btn.upcast_ref(), upload.upcast_ref(), mount.upcast_ref()] {
            bar.append(w);
        }
        b.append(&bar);

        // Second row: filter / search, sort, hidden files, select.
        let bar2 = toolbar();
        let filter = gtk::SearchEntry::builder().placeholder_text(tr("label.filter")).hexpand(true).build();
        filter.set_tooltip_text(Some(&format!("{} — Enter: {}", tr("label.filter"), tr("action.search_phone"))));
        let search_btn = gtk::Button::from_icon_name("system-search-symbolic");
        search_btn.set_tooltip_text(Some(&tr("action.search_phone")));
        let thorough = gtk::CheckButton::with_label(&tr("label.thorough"));
        let sort_labels: Vec<String> = SORT_KEYS.iter().map(|k| tr(k)).collect();
        let sort_refs: Vec<&str> = sort_labels.iter().map(|s| s.as_str()).collect();
        let sort = gtk::DropDown::from_strings(&sort_refs);
        sort.set_tooltip_text(Some(&tr("label.sort_by")));
        let desc = gtk::ToggleButton::builder().icon_name("view-sort-ascending-symbolic").tooltip_text(tr("label.descending")).build();
        let hidden = gtk::ToggleButton::builder().icon_name("view-reveal-symbolic").tooltip_text(tr("label.show_hidden")).build();
        let select = gtk::ToggleButton::builder().icon_name("selection-mode-symbolic").tooltip_text(tr("action.select")).build();
        let spinner = gtk::Spinner::new();
        for w in [filter.upcast_ref::<gtk::Widget>(), search_btn.upcast_ref(), thorough.upcast_ref(), spinner.upcast_ref(), sort.upcast_ref(), desc.upcast_ref(), hidden.upcast_ref(), select.upcast_ref()] {
            bar2.append(w);
        }
        b.append(&bar2);

        let banner = adw::Banner::builder().button_label(tr("action.cancel")).revealed(false).build();
        b.append(&banner);

        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        let scroller = scrolled(&list);
        b.append(&scroller);
        // "N items · X selected (size) · Y free" (FM10).
        let status = gtk::Label::new(None);
        status.set_xalign(0.0);
        status.add_css_class("dim-label");
        status.add_css_class("caption");
        b.append(&status);

        let sel_bar = gtk::ActionBar::new();
        let sel_label = gtk::Label::new(None);
        let sel_all = button(&tr("action.select_all"));
        let sel_dl = button(&tr("action.download"));
        let sel_del = button(&tr("action.delete"));
        sel_del.add_css_class("destructive-action");
        let sel_cut = button(&tr("action.cut"));
        let sel_copy = button(&tr("action.copy"));
        sel_bar.pack_start(&sel_label);
        sel_bar.pack_end(&sel_copy);
        sel_bar.pack_end(&sel_cut);
        sel_bar.pack_end(&sel_del);
        sel_bar.pack_end(&sel_dl);
        sel_bar.pack_end(&sel_all);
        sel_bar.set_revealed(false);
        b.append(&sel_bar);

        // Remembered view choices.
        let get = |k: &str| app.core.get_setting(k.into());
        sort.set_selected(get("files_sort").and_then(|v| v.parse().ok()).filter(|v: &u32| *v < SORT_KEYS.len() as u32).unwrap_or(0));
        desc.set_active(get("files_desc").as_deref() == Some("1"));
        hidden.set_active(get("files_hidden").as_deref() == Some("1"));
        thorough.set_active(get("files_thorough").as_deref() == Some("1"));

        let page = Rc::new(Self {
            root: b.clone().upcast(),
            list,
            path: RefCell::new("/storage/emulated/0".into()),
            path_label,
            volumes,
            volume_paths: RefCell::new(vec![]),
            volume_labels: RefCell::new(vec![]),
            mount: RefCell::new(None),
            serial: RefCell::new(None),
            entries: RefCell::new(vec![]),
            results: RefCell::new(None),
            search_token: std::cell::Cell::new(0),
            shown: RefCell::new(vec![]),
            filter,
            sort,
            desc,
            hidden,
            thorough,
            select,
            selected: RefCell::new(Default::default()),
            checks: RefCell::new(vec![]),
            sel_bar,
            sel_label,
            banner,
            spinner,
            back: RefCell::new(vec![]),
            forward: RefCell::new(vec![]),
            back_btn,
            fwd_btn,
            clip: RefCell::new(None),
            paste_btn,
            pending_open: RefCell::new(BTreeMap::new()),
            status,
            volume_free: RefCell::new(vec![]),
            scroller,
            focus_after_load: RefCell::new(None),
            app: RefCell::new(Some(app.clone())),
        });
        page.update_nav();
        page.update_desc_icon();
        let p = page.clone();
        up.connect_clicked(move |_| p.go_up());
        let p = page.clone();
        refresh.connect_clicked(move |_| p.reload());
        let p = page.clone();
        page.volumes.connect_selected_notify(move |dd| {
            let v = p.volume_paths.borrow().get(dd.selected() as usize).cloned();
            if let Some(v) = v {
                if !droiddeck_core::files::is_same_or_ancestor(&v, &p.path.borrow()) {
                    p.go(v);
                }
            }
        });
        // Filter as you type; Enter (or the magnifier) searches the whole phone below this folder.
        let p = page.clone();
        page.filter.connect_search_changed(move |_| p.render());
        let p = page.clone();
        page.filter.connect_activate(move |_| p.search_phone());
        let p = page.clone();
        search_btn.connect_clicked(move |_| p.search_phone());
        let p = page.clone();
        page.filter.connect_stop_search(move |f| {
            f.set_text("");
            p.cancel_search();
        });
        let p = page.clone();
        page.banner.connect_button_clicked(move |_| p.cancel_search());
        let save = |p: &Rc<Self>, k: &'static str, v: String| {
            let _ = p.app().core.set_setting(k.into(), v);
        };
        let p = page.clone();
        page.sort.connect_selected_notify(move |dd| {
            save(&p, "files_sort", dd.selected().to_string());
            p.render();
        });
        let p = page.clone();
        page.desc.connect_toggled(move |t| {
            save(&p, "files_desc", if t.is_active() { "1".into() } else { "0".into() });
            p.update_desc_icon();
            p.render();
        });
        let p = page.clone();
        page.hidden.connect_toggled(move |t| {
            save(&p, "files_hidden", if t.is_active() { "1".into() } else { "0".into() });
            p.render();
        });
        let p = page.clone();
        page.thorough.connect_toggled(move |t| save(&p, "files_thorough", if t.is_active() { "1".into() } else { "0".into() }));
        let p = page.clone();
        page.select.connect_toggled(move |t| {
            if !t.is_active() {
                p.selected.borrow_mut().clear();
            }
            p.render();
        });
        let p = page.clone();
        sel_all.connect_clicked(move |_| p.select_all());
        let p = page.clone();
        sel_dl.connect_clicked(move |_| p.download_selected());
        let p = page.clone();
        sel_del.connect_clicked(move |_| p.delete_selected());
        let p = page.clone();
        sel_cut.connect_clicked(move |_| p.set_clip(p.selected_entries().into_iter().map(|e| e.path).collect(), true));
        let p = page.clone();
        sel_copy.connect_clicked(move |_| p.set_clip(p.selected_entries().into_iter().map(|e| e.path).collect(), false));
        let p = page.clone();
        page.paste_btn.connect_clicked(move |_| {
            let dir = p.path.borrow().clone();
            p.paste_into(dir);
        });
        let p = page.clone();
        page.back_btn.connect_clicked(move |_| p.go_back());
        let p = page.clone();
        page.fwd_btn.connect_clicked(move |_| p.go_forward());
        let p = page.clone();
        page.path_label.connect_activate(move |e| {
            let t = e.text().trim().trim_end_matches('/').to_string();
            if t.starts_with('/') {
                p.go(if t.is_empty() { "/".into() } else { t });
            }
        });
        // Keyboard: Delete, F2, Alt+arrows, Ctrl+L, Ctrl+Shift+N, Ctrl+X/C/V (FM9).
        let keys = gtk::ShortcutController::new();
        let add_key = |trigger: &str, f: Box<dyn Fn()>| {
            keys.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::CallbackAction::new(move |_, _| {
                    f();
                    glib::Propagation::Stop
                })),
            ));
        };
        let p = page.clone();
        add_key("Delete", Box::new(move || {
            if !p.selected.borrow().is_empty() {
                p.delete_selected();
            } else if let Some(e) = p.focused_entry() {
                p.confirm_delete(&e);
            }
        }));
        let p = page.clone();
        add_key("F2", Box::new(move || {
            if let Some(e) = p.focused_entry() {
                p.rename(&e);
            }
        }));
        let p = page.clone();
        add_key("<Alt>Up", Box::new(move || p.go_up()));
        let p = page.clone();
        add_key("<Alt>Left", Box::new(move || p.go_back()));
        let p = page.clone();
        add_key("<Alt>Right", Box::new(move || p.go_forward()));
        let p = page.clone();
        add_key("<Control>l", Box::new(move || {
            p.path_label.grab_focus();
        }));
        let p = page.clone();
        add_key("<Control>x", Box::new(move || p.clip_from_keys(true)));
        let p = page.clone();
        add_key("<Control>c", Box::new(move || p.clip_from_keys(false)));
        let p = page.clone();
        add_key("<Control>v", Box::new(move || {
            let dir = p.path.borrow().clone();
            p.paste_into(dir);
        }));
        page.list.add_controller(keys);
        // Ctrl+A selects every row shown.
        let keys = gtk::ShortcutController::new();
        let p = page.clone();
        keys.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control>a"),
            Some(gtk::CallbackAction::new(move |_, _| {
                p.select_all();
                glib::Propagation::Stop
            })),
        ));
        page.list.add_controller(keys);
        let p = page.clone();
        newdir.set_tooltip_text(Some(&format!("{} (Ctrl+Shift+N)", tr("action.new_folder"))));
        let nd = newdir.clone();
        let keys2 = gtk::ShortcutController::new();
        keys2.set_scope(gtk::ShortcutScope::Managed);
        keys2.add_shortcut(gtk::Shortcut::new(
            gtk::ShortcutTrigger::parse_string("<Control><Shift>n"),
            Some(gtk::CallbackAction::new(move |_, _| {
                nd.emit_clicked();
                glib::Propagation::Stop
            })),
        ));
        page.root.add_controller(keys2);
        newdir.connect_clicked(move |_| {
            let names: Vec<String> = p.entries.borrow().iter().map(|e| e.name.clone()).collect();
            let mut name = tr("action.new_folder");
            let mut i = 2;
            while names.contains(&name) {
                name = format!("{} {i}", tr("action.new_folder"));
                i += 1;
            }
            let path = droiddeck_core::files::join(&p.path.borrow(), &name);
            p.act("mkdir", move |c, s| c.mkdir(s, path));
        });
        let p = page.clone();
        upload.connect_clicked(move |_| {
            let dialog = gtk::FileDialog::new();
            let p2 = p.clone();
            let app = p.app.borrow().clone().unwrap();
            let win = app.window.borrow().clone();
            dialog.open_multiple(win.as_ref(), gio::Cancellable::NONE, move |r| {
                if let Ok(files) = r {
                    let paths: Vec<String> = (0..files.n_items())
                        .filter_map(|i| files.item(i).and_then(|o| o.downcast::<gio::File>().ok()).and_then(|f| f.path()))
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                    p2.push_paths(paths);
                }
            });
        });
        // Drag files from Nautilus into the current folder.
        let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
        let p = page.clone();
        drop.connect_drop(move |_, v, _, _| {
            if let Ok(list) = v.get::<gtk::gdk::FileList>() {
                p.push_paths(list.files().iter().filter_map(|f| f.path()).map(|p| p.to_string_lossy().into_owned()).collect());
            }
            true
        });
        page.list.add_controller(drop);
        page
    }

    fn app(&self) -> Rc<App> {
        self.app.borrow().clone().unwrap()
    }

    /// Copy desktop files here; ask first about names already in this folder (FT1).
    fn push_paths(self: &Rc<Self>, paths: Vec<String>) {
        if paths.is_empty() {
            return;
        }
        let dir = self.path.borrow().clone();
        let here: std::collections::HashSet<String> = self.entries.borrow().iter().map(|e| e.name.to_lowercase()).collect();
        let clashes: Vec<String> = paths
            .iter()
            .filter_map(|p| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|n| here.contains(&n.to_lowercase()))
            .collect();
        let me = self.clone();
        ask_conflict(&self.app(), clashes, move |policy| {
            let (paths, dir) = (paths.clone(), dir.clone());
            me.act_then("copy", move |c, s| c.push_many(s, paths, dir, policy).map(|_| ()), || {});
        });
    }

    /// A transfer finished: reload if it copied into the folder on screen (FM11).
    pub fn transfer_done(self: &Rc<Self>, t: &TransferInfo) {
        if let Some(local) = self.pending_open.borrow_mut().remove(&t.id) {
            let _ = gio::AppInfo::launch_default_for_uri(&gio::File::for_path(&local).uri(), gio::AppLaunchContext::NONE);
            return;
        }
        if t.direction == droiddeck_core::transfers::TransferDirection::Push
            && self.results.borrow().is_none()
            && droiddeck_core::files::parent(&t.remote_path) == droiddeck_core::files::normalize(&self.path.borrow())
        {
            self.reload();
        }
    }

    /// Copy phone items to the download folder (Settings) or a folder picked now,
    /// asking about names already there (FT1, FT9).
    fn download_paths(self: &Rc<Self>, items: Vec<String>) {
        if items.is_empty() {
            return;
        }
        let me = self.clone();
        let app = self.app();
        pick_download_folder(&app.clone(), move |dir| {
            let clashes = app.core.pull_conflicts(items.clone(), dir.clone());
            let (me, items) = (me.clone(), items.clone());
            ask_conflict(&app, clashes, move |policy| {
                let (items, dir) = (items.clone(), dir.clone());
                me.act_then("copy", move |c, s| c.pull_many(s, items, dir, policy).map(|_| ()), || {});
            });
        });
    }

    fn device_changed(self: &Rc<Self>, app: &Rc<App>) {
        let s = app.serial();
        if *self.serial.borrow() == s {
            return;
        }
        *self.serial.borrow_mut() = s.clone();
        let Some(serial) = s else {
            clear_listbox(&self.list);
            return;
        };
        *self.mount.borrow_mut() = None;
        *self.results.borrow_mut() = None;
        self.banner.set_revealed(false);
        // Mount the phone so rows can be dragged straight into Nautilus.
        let me = self.clone();
        let s2 = serial.clone();
        app.run("Mount", move |c| c.mount(s2), move |_, info| *me.mount.borrow_mut() = Some(info));
        let me = self.clone();
        app.run("Volumes", move |c| Ok(c.volumes(serial)), move |_, vols| {
            let labels: Vec<&str> = vols.iter().map(|v| v.label.as_str()).collect();
            me.volumes.set_model(Some(&gtk::StringList::new(&labels)));
            *me.volume_paths.borrow_mut() = vols.iter().map(|v| v.path.clone()).collect();
            *me.volume_labels.borrow_mut() = vols.iter().map(|v| v.label.clone()).collect();
            *me.volume_free.borrow_mut() = vols.iter().map(|v| v.free_bytes).collect();
            me.back.borrow_mut().clear();
            me.forward.borrow_mut().clear();
            me.update_nav();
            if let Some(v) = vols.first() {
                *me.path.borrow_mut() = v.path.clone();
            }
            me.reload();
        });
    }

    fn act(self: &Rc<Self>, what: &str, f: impl FnOnce(&droiddeck_core::DroidDeck, String) -> Result<(), droiddeck_core::CoreError> + Send + 'static) {
        let me = self.clone();
        self.act_then(what, f, move || me.reload());
    }

    fn act_then(self: &Rc<Self>, what: &str, f: impl FnOnce(&droiddeck_core::DroidDeck, String) -> Result<(), droiddeck_core::CoreError> + Send + 'static, then: impl FnOnce() + 'static) {
        let Some(s) = self.serial.borrow().clone() else { return };
        self.app().run(what, move |c| f(c, s), move |_, _| then());
    }

    fn update_nav(&self) {
        self.back_btn.set_sensitive(!self.back.borrow().is_empty());
        self.fwd_btn.set_sensitive(!self.forward.borrow().is_empty());
        let clip = self.clip.borrow();
        self.paste_btn.set_visible(clip.is_some());
        if let Some((paths, cut)) = &*clip {
            self.paste_btn.set_tooltip_text(Some(&format!("{} {} {} (Ctrl+V)", tr("action.paste"), paths.len(), if *cut { "(cut)" } else { "" })));
        }
    }

    /// Go to a folder, remembering where we were (FM9).
    fn go(self: &Rc<Self>, to: String) {
        let cur = self.path.borrow().clone();
        if to == cur {
            return;
        }
        self.back.borrow_mut().push(cur);
        self.forward.borrow_mut().clear();
        self.open_dir(to);
        self.update_nav();
    }

    fn go_up(self: &Rc<Self>) {
        let cur = self.path.borrow().clone();
        if cur == "/" || self.volume_paths.borrow().iter().any(|v| cur == *v) {
            return;
        }
        self.go(droiddeck_core::files::parent(&cur));
        // Show where we came from.
        self.focus_after_load.replace(Some(cur));
    }

    fn go_back(self: &Rc<Self>) {
        let Some(p) = self.back.borrow_mut().pop() else { return };
        let cur = self.path.borrow().clone();
        self.forward.borrow_mut().push(cur);
        self.open_dir(p);
        self.update_nav();
    }

    fn go_forward(self: &Rc<Self>) {
        let Some(p) = self.forward.borrow_mut().pop() else { return };
        let cur = self.path.borrow().clone();
        self.back.borrow_mut().push(cur);
        self.open_dir(p);
        self.update_nav();
    }

    /// The row with keyboard focus.
    fn focused_entry(&self) -> Option<FileEntry> {
        let row = self.list.focus_child()?.downcast::<gtk::ListBoxRow>().ok()?;
        self.shown.borrow().get(row.index().max(0) as usize).cloned()
    }

    fn clip_from_keys(self: &Rc<Self>, cut: bool) {
        let mut paths: Vec<String> = self.selected_entries().into_iter().map(|e| e.path).collect();
        if paths.is_empty() {
            paths = self.focused_entry().map(|e| vec![e.path]).unwrap_or_default();
        }
        if !paths.is_empty() {
            self.set_clip(paths, cut);
        }
    }

    fn set_clip(self: &Rc<Self>, paths: Vec<String>, cut: bool) {
        if paths.is_empty() {
            return;
        }
        let n = paths.len();
        *self.clip.borrow_mut() = Some((paths, cut));
        self.update_nav();
        self.app().toast(&format!("{n} {} — {} (Ctrl+V)", if cut { tr("action.cut") } else { tr("action.copy") }, tr("action.paste")));
    }

    /// Paste cut or copied phone items into `dir` (FM5).
    fn paste_into(self: &Rc<Self>, dir: String) {
        let Some((paths, cut)) = self.clip.borrow().clone() else { return };
        let Some(serial) = self.serial.borrow().clone() else { return };
        let me = self.clone();
        let app = self.app();
        let (p2, d2) = (paths.clone(), dir.clone());
        app.run("Paste", move |c| c.phone_conflicts(serial, p2, d2), move |app, clashes| {
            let (me, paths, dir) = (me.clone(), paths.clone(), dir.clone());
            ask_conflict(app, clashes, move |policy| {
                let (paths, dir, me2) = (paths.clone(), dir.clone(), me.clone());
                me.act_then(
                    if cut { "move" } else { "copy" },
                    move |c, s| if cut { c.move_items(s, paths, dir, policy).map(|_| ()) } else { c.copy_items(s, paths, dir, policy).map(|_| ()) },
                    move || {
                        if cut {
                            *me2.clip.borrow_mut() = None;
                            me2.update_nav();
                        }
                        me2.reload();
                    },
                );
            });
        });
    }

    /// Files dropped on a folder row: from Nautilus they are uploaded into it;
    /// files from the mounted phone are moved there (FM6).
    fn drop_on(self: &Rc<Self>, dir: String, files: Vec<gio::File>) {
        let mut phone = Vec::new();
        let mut local = Vec::new();
        for f in files {
            match self.phone_path_of(&f) {
                Some(p) => phone.push(p),
                None => {
                    if let Some(p) = f.path() {
                        local.push(p.to_string_lossy().into_owned());
                    }
                }
            }
        }
        if !phone.is_empty() {
            *self.clip.borrow_mut() = Some((phone, true));
            self.paste_into(dir.clone());
        }
        if !local.is_empty() {
            let here = self.path.replace(dir);
            self.push_paths(local);
            *self.path.borrow_mut() = here;
        }
    }

    /// The phone path of a file inside the mounted phone, if it is one.
    fn phone_path_of(&self, f: &gio::File) -> Option<String> {
        let mount = self.mount.borrow().clone()?;
        let labels = self.volume_labels.borrow();
        let paths = self.volume_paths.borrow();
        let rel: String = if mount.url.starts_with("file://") {
            let p = f.path()?;
            p.strip_prefix(&mount.mount_point).ok()?.to_string_lossy().into_owned()
        } else {
            let base = mount.url.replacen("http://", "dav://", 1);
            let uri = f.uri().to_string();
            let rest = uri.strip_prefix(base.trim_end_matches('/'))?;
            glib::Uri::unescape_string(rest, None::<&str>)?.to_string()
        };
        let rel = rel.trim_start_matches('/');
        let (label, inner) = rel.split_once('/').unwrap_or((rel, ""));
        let i = labels.iter().position(|l| l == label)?;
        Some(if inner.is_empty() { paths[i].clone() } else { droiddeck_core::files::join(&paths[i], inner) })
    }

    /// Open: fetch a read-only copy through the queue, open it when it arrives (FM7).
    fn open_file(self: &Rc<Self>, e: &FileEntry) {
        let Some(s) = self.serial.borrow().clone() else { return };
        let p = e.path.clone();
        let me = self.clone();
        self.app().run("Open", move |c| c.open_copy(s, p), move |_, oc| {
            me.pending_open.borrow_mut().insert(oc.transfer_id, oc.local_path);
        });
    }

    fn update_status(&self) {
        let shown = self.shown.borrow();
        let sel = self.selected.borrow();
        let mut parts = vec![format!("{} items", shown.len())];
        if !sel.is_empty() {
            let size: u64 = shown.iter().filter(|e| sel.contains(&e.path) && !e.is_dir).map(|e| e.size).sum();
            parts.push(format!("{} {} ({})", sel.len(), tr("label.selected"), fmt_bytes(size)));
        }
        let path = self.path.borrow();
        let vols = self.volume_paths.borrow();
        if let Some((i, _)) = vols.iter().enumerate().filter(|(_, v)| droiddeck_core::files::is_same_or_ancestor(v, &path)).max_by_key(|(_, v)| v.len()) {
            if let Some(free) = self.volume_free.borrow().get(i).filter(|f| **f > 0) {
                parts.push(format!("{} free", fmt_bytes(*free)));
            }
        }
        self.status.set_text(&parts.join(" · "));
    }

    fn update_desc_icon(&self) {
        self.desc.set_icon_name(if self.desc.is_active() { "view-sort-descending-symbolic" } else { "view-sort-ascending-symbolic" });
    }

    /// Go to a folder, leaving search results and the filter behind.
    fn open_dir(self: &Rc<Self>, path: String) {
        *self.path.borrow_mut() = path;
        self.search_token.set(self.search_token.get() + 1);
        *self.results.borrow_mut() = None;
        self.spinner.stop();
        self.banner.set_revealed(false);
        if !self.filter.text().is_empty() {
            self.filter.set_text("");
        }
        self.selected.borrow_mut().clear();
        self.reload();
    }

    fn reload(self: &Rc<Self>) {
        let Some(serial) = self.serial.borrow().clone() else { return };
        let path = self.path.borrow().clone();
        self.path_label.set_text(&path);
        let me = self.clone();
        self.app().run("List", move |c| c.list_dir(serial, path), move |_, entries| {
            *me.entries.borrow_mut() = entries;
            me.render();
        });
    }

    /// Rebuild the rows from the folder (or the search results): hidden files, filter, sort.
    fn render(self: &Rc<Self>) {
        let searching = self.results.borrow().is_some();
        let mut v: Vec<FileEntry> = match &*self.results.borrow() {
            Some(r) => r.clone(),
            None => self.entries.borrow().clone(),
        };
        if !self.hidden.is_active() {
            v.retain(|e| !e.name.starts_with('.'));
        }
        let q = self.filter.text().trim().to_lowercase();
        if !q.is_empty() && !searching {
            v.retain(|e| e.name.to_lowercase().contains(&q));
        }
        sort_files(&mut v, self.sort.selected(), self.desc.is_active());
        {
            let keep: std::collections::HashSet<String> = v.iter().map(|e| e.path.clone()).collect();
            self.selected.borrow_mut().retain(|p| keep.contains(p));
        }
        // Keep the scroll position on a refresh of the same folder (FM9).
        let scroll = self.scroller.vadjustment().value();
        let same = self.shown.borrow().first().map(|e| droiddeck_core::files::parent(&e.path)) == v.first().map(|e| droiddeck_core::files::parent(&e.path));
        clear_listbox(&self.list);
        self.checks.borrow_mut().clear();
        for e in &v {
            self.list.append(&self.row(e.clone(), searching));
        }
        let focus = self.focus_after_load.take().and_then(|p| v.iter().position(|e| e.path == p));
        *self.shown.borrow_mut() = v;
        if same {
            let adj = self.scroller.vadjustment();
            glib::idle_add_local_once(move || adj.set_value(scroll));
        }
        if let Some(i) = focus {
            if let Some(r) = self.list.row_at_index(i as i32) {
                glib::idle_add_local_once(move || {
                    r.grab_focus();
                });
            }
        }
        self.update_sel();
    }

    fn search_phone(self: &Rc<Self>) {
        let q = self.filter.text().trim().to_string();
        let Some(serial) = self.serial.borrow().clone() else { return };
        if q.is_empty() {
            return;
        }
        let token = self.search_token.get() + 1;
        self.search_token.set(token);
        let root = self.path.borrow().clone();
        let deep = self.thorough.is_active();
        self.spinner.start();
        self.banner.set_title(&format!("{} “{q}”…", tr("action.search_phone")));
        self.banner.set_revealed(true);
        let me = self.clone();
        let q2 = q.clone();
        self.app().run("Search", move |c| Ok(c.search_files(serial, root, q2, 2000, deep)), move |app, r| {
            if me.search_token.get() != token {
                return; // a newer search, Cancel or another folder
            }
            me.spinner.stop();
            match r {
                Ok(list) => {
                    me.banner.set_title(&format!("{}: {} “{q}”", tr("label.search_results"), list.len()));
                    *me.results.borrow_mut() = Some(list);
                    me.render();
                }
                Err(e) => {
                    me.banner.set_revealed(false);
                    app.toast(&format!("{}: {e}", tr("action.search_phone")));
                }
            }
        });
    }

    fn cancel_search(self: &Rc<Self>) {
        self.search_token.set(self.search_token.get() + 1);
        self.spinner.stop();
        self.banner.set_revealed(false);
        if self.results.borrow_mut().take().is_some() {
            self.render();
        }
    }

    fn select_all(self: &Rc<Self>) {
        if !self.select.is_active() {
            self.select.set_active(true);
        }
        *self.selected.borrow_mut() = self.shown.borrow().iter().map(|e| e.path.clone()).collect();
        for (_, c) in self.checks.borrow().iter() {
            c.set_active(true);
        }
        self.update_sel();
    }

    fn update_sel(&self) {
        let n = self.selected.borrow().len();
        self.sel_label.set_text(&format!("{n} {}", tr("label.selected")));
        self.sel_bar.set_revealed(self.select.is_active());
        self.update_status();
    }

    fn selected_entries(&self) -> Vec<FileEntry> {
        let sel = self.selected.borrow();
        self.shown.borrow().iter().filter(|e| sel.contains(&e.path)).cloned().collect()
    }

    fn download_selected(self: &Rc<Self>) {
        let items: Vec<String> = self.selected_entries().into_iter().map(|e| e.path).collect();
        self.download_paths(items);
    }

    fn delete_selected(self: &Rc<Self>) {
        let items = self.selected_entries();
        if items.is_empty() {
            return;
        }
        let names: Vec<&str> = items.iter().take(8).map(|e| e.name.as_str()).collect();
        let mut body = names.join("\n");
        if items.len() > names.len() {
            body.push_str(&format!("\n… +{}", items.len() - names.len()));
        }
        let d = adw::AlertDialog::builder().heading(format!("{} ({})", tr("msg.confirm_delete"), items.len())).body(&body).build();
        d.add_responses(&[("cancel", &tr("action.cancel")), ("delete", &tr("action.delete"))]);
        d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let me = self.clone();
        let paths: Vec<String> = items.into_iter().map(|e| e.path).collect();
        d.connect_response(None, move |_, r| {
            if r != "delete" {
                return;
            }
            let paths = paths.clone();
            let me2 = me.clone();
            me.act_then(
                "delete",
                move |c, s| {
                    for p in paths {
                        c.delete(s.clone(), p)?;
                    }
                    Ok(())
                },
                move || {
                    me2.selected.borrow_mut().clear();
                    if me2.results.borrow().is_some() {
                        me2.search_phone();
                    } else {
                        me2.reload();
                    }
                },
            );
        });
        let app = self.app();
        d.present(app.window.borrow().as_ref());
    }

    fn row(self: &Rc<Self>, e: FileEntry, searching: bool) -> adw::ActionRow {
        let mut sub = if e.is_dir { fmt_time(e.mtime) } else { format!("{} · {}", fmt_bytes(e.size), fmt_time(e.mtime)) };
        if searching {
            let folder = droiddeck_core::files::parent(&e.path);
            let root = self.path.borrow().clone();
            let rel = folder.strip_prefix(root.as_str()).map(|r| r.trim_start_matches('/')).unwrap_or(&folder);
            sub = format!("{} · {sub}", if rel.is_empty() { "." } else { rel });
        }
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&e.name).as_str())
            .subtitle(glib::markup_escape_text(&sub).as_str())
            .activatable(true)
            .build();
        let check = if self.select.is_active() {
            let c = gtk::CheckButton::new();
            c.set_active(self.selected.borrow().contains(&e.path));
            c.set_valign(gtk::Align::Center);
            let (me, p) = (self.clone(), e.path.clone());
            c.connect_toggled(move |c| {
                if c.is_active() {
                    me.selected.borrow_mut().insert(p.clone());
                } else {
                    me.selected.borrow_mut().remove(&p);
                }
                me.update_sel();
            });
            row.add_prefix(&c);
            self.checks.borrow_mut().push((e.path.clone(), c.clone()));
            Some(c)
        } else {
            None
        };
        // Type icons (FM10).
        let icon = if e.is_dir {
            gio::ThemedIcon::new("folder-symbolic").upcast::<gio::Icon>()
        } else {
            let (ct, _) = gio::content_type_guess(Some(e.name.as_str()), &[]);
            gio::content_type_get_symbolic_icon(&ct)
        };
        row.add_prefix(&gtk::Image::from_gicon(&icon));
        if e.is_dir {
            // Drops on a folder row go into that folder (FM6).
            let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY | gtk::gdk::DragAction::MOVE);
            let (me, dir) = (self.clone(), e.path.clone());
            drop.connect_drop(move |_, v, _, _| {
                if let Ok(list) = v.get::<gtk::gdk::FileList>() {
                    me.drop_on(dir.clone(), list.files());
                }
                true
            });
            row.add_controller(drop);
        }
        let me = self.clone();
        let e2 = e.clone();
        row.connect_activated(move |_| {
            if let Some(c) = &check {
                c.set_active(!c.is_active());
            } else if e2.is_dir {
                me.go(e2.path.clone());
            } else {
                me.open_file(&e2);
            }
        });
        let menu = gio::Menu::new();
        let group = gio::SimpleActionGroup::new();
        let add = |name: &str, label: &str, f: Box<dyn Fn()>| {
            let a = gio::SimpleAction::new(name, None);
            a.connect_activate(move |_, _| f());
            group.add_action(&a);
            menu.append(Some(label), Some(&format!("row.{name}")));
        };
        if !e.is_dir {
            let (me, e2) = (self.clone(), e.clone());
            add("edit", &tr("action.edit"), Box::new(move || me.edit(&e2)));
        }
        if searching {
            let (me, dir) = (self.clone(), droiddeck_core::files::parent(&e.path));
            add("reveal", &tr("action.show_in_folder"), Box::new(move || me.go(dir.clone())));
        }
        if !e.is_dir {
            let (me, e2) = (self.clone(), e.clone());
            add("open", &tr("action.open"), Box::new(move || me.open_file(&e2)));
        }
        let (me, p) = (self.clone(), e.path.clone());
        add("cut", &tr("action.cut"), Box::new(move || me.set_clip(vec![p.clone()], true)));
        let (me, p) = (self.clone(), e.path.clone());
        add("copy", &tr("action.copy"), Box::new(move || me.set_clip(vec![p.clone()], false)));
        if e.is_dir && self.clip.borrow().is_some() {
            let (me, d) = (self.clone(), e.path.clone());
            add("paste", &tr("action.paste_into"), Box::new(move || me.paste_into(d.clone())));
        }
        let (me, e2) = (self.clone(), e.clone());
        add("download", &tr("action.download"), Box::new(move || me.download(&e2)));
        let (me, e2) = (self.clone(), e.clone());
        add("rename", &tr("action.rename"), Box::new(move || me.rename(&e2)));
        let (me, p) = (self.clone(), e.path.clone());
        add("dup", &tr("action.duplicate"), Box::new(move || {
            let p = p.clone();
            me.act("duplicate", move |c, s| c.duplicate(s, p).map(|_| ()));
        }));
        let (me, e2) = (self.clone(), e.clone());
        add("delete", &tr("action.delete"), Box::new(move || me.confirm_delete(&e2)));
        // Drag out to Nautilus / the desktop: offer the file inside the mounted phone.
        let drag = gtk::DragSource::new();
        drag.set_actions(gtk::gdk::DragAction::COPY);
        let (me, path) = (self.clone(), e.path.clone());
        drag.connect_prepare(move |_, _, _| {
            let file = me.mounted_file(&path)?;
            let list = gtk::gdk::FileList::from_array(&[file]);
            Some(gtk::gdk::ContentProvider::for_value(&list.to_value()))
        });
        row.add_controller(drag);
        let mb = gtk::MenuButton::builder().icon_name("view-more-symbolic").menu_model(&menu).valign(gtk::Align::Center).build();
        mb.add_css_class("flat");
        row.insert_action_group("row", Some(&group));
        row.add_suffix(&mb);
        row
    }

    /// Map a phone path to the same file in the mounted view (None until mounted).
    fn mounted_file(&self, phone_path: &str) -> Option<gio::File> {
        let mount = self.mount.borrow().clone()?;
        let paths = self.volume_paths.borrow();
        let labels = self.volume_labels.borrow();
        let (i, vol) = paths.iter().enumerate().filter(|(_, v)| phone_path.starts_with(v.as_str())).max_by_key(|(_, v)| v.len())?;
        let rel = phone_path[vol.len()..].trim_start_matches('/');
        let label = labels.get(i)?;
        if mount.url.starts_with("file://") {
            let mut p = std::path::PathBuf::from(&mount.mount_point).join(label);
            if !rel.is_empty() {
                p = p.join(rel);
            }
            Some(gio::File::for_path(p))
        } else {
            let base = mount.url.replacen("http://", "dav://", 1);
            let mut uri = format!("{}{}", base.trim_end_matches('/'), "/");
            uri.push_str(&glib::Uri::escape_string(label, None, false));
            for seg in rel.split('/').filter(|s| !s.is_empty()) {
                uri.push('/');
                uri.push_str(&glib::Uri::escape_string(seg, None, false));
            }
            Some(gio::File::for_uri(&uri))
        }
    }

    fn edit(self: &Rc<Self>, e: &FileEntry) {
        let Some(s) = self.serial.borrow().clone() else { return };
        let p = e.path.clone();
        let name = e.name.clone();
        self.app().run("Edit", move |c| c.edit_in_place(s, p), move |me, local| {
            let _ = gio::AppInfo::launch_default_for_uri(&gio::File::for_path(&local).uri(), gio::AppLaunchContext::NONE);
            me.toast(&format!("Editing {name} — saves go back to the phone"));
        });
    }

    fn download(self: &Rc<Self>, e: &FileEntry) {
        self.download_paths(vec![e.path.clone()]);
    }

    fn rename(self: &Rc<Self>, e: &FileEntry) {
        let entry = gtk::Entry::builder().text(&e.name).build();
        let d = adw::AlertDialog::builder().heading(tr("action.rename")).extra_child(&entry).build();
        d.add_responses(&[("cancel", &tr("action.cancel")), ("ok", "OK")]);
        d.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        let me = self.clone();
        let from = e.path.clone();
        d.connect_response(None, move |_, r| {
            if r == "ok" {
                let to = droiddeck_core::files::join(&droiddeck_core::files::parent(&from), &entry.text());
                let from = from.clone();
                me.act("rename", move |c, s| c.rename(s, from, to));
            }
        });
        let app = self.app();
        d.present(app.window.borrow().as_ref());
    }

    fn confirm_delete(self: &Rc<Self>, e: &FileEntry) {
        let d = adw::AlertDialog::builder().heading(tr("msg.confirm_delete")).body(&e.name).build();
        d.add_responses(&[("cancel", &tr("action.cancel")), ("delete", &tr("action.delete"))]);
        d.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let me = self.clone();
        let p = e.path.clone();
        d.connect_response(None, move |_, r| {
            if r == "delete" {
                let p = p.clone();
                me.act("delete", move |c, s| c.delete(s, p));
            }
        });
        let app = self.app();
        d.present(app.window.borrow().as_ref());
    }
}

// ---------------- Clipboard ----------------

fn clipboard_page(app: &Rc<App>, list: &gtk::ListBox, search: &gtk::SearchEntry) -> gtk::Widget {
    let b = page_box();
    let bar = toolbar();
    search.set_hexpand(true);
    let me = app.clone();
    search.connect_search_changed(move |_| {
        if let Some(p) = me.pages.borrow().as_ref() {
            p.reload_clips(&me);
        }
    });
    bar.append(search);
    let auto = gtk::CheckButton::with_label(&tr("label.clip_auto"));
    auto.set_active(app.core.clip_auto_sync());
    let me = app.clone();
    auto.connect_toggled(move |c| me.core.set_clip_auto_sync(c.is_active()));
    bar.append(&auto);
    let push = button(&tr("action.clip_push"));
    push.set_action_name(Some("app.push-clipboard"));
    let pull = button(&tr("action.clip_pull"));
    pull.set_action_name(Some("app.pull-clipboard"));
    let clear = button(&tr("action.clear"));
    let me = app.clone();
    clear.connect_clicked(move |_| {
        let _ = me.core.clip_clear();
        if let Some(p) = me.pages.borrow().as_ref() {
            p.reload_clips(&me);
        }
    });
    bar.append(&push);
    bar.append(&pull);
    bar.append(&clear);
    b.append(&bar);
    let hint = gtk::Label::new(Some(if app.clip_relay.get() {
        "Background sync is on (DroidDeck GNOME extension)."
    } else {
        "GNOME on Wayland only lets the focused app use the clipboard. Turn on the DroidDeck clipboard extension (Settings › Clipboard) to sync in the background; until then it syncs when DroidDeck's window gets focus."
    }));
    hint.set_wrap(true);
    hint.set_xalign(0.0);
    hint.add_css_class("dim-label");
    b.append(&hint);
    b.append(&scrolled(list));
    b.upcast()
}

// ---------------- Photos ----------------

fn photos_page(app: &Rc<App>) -> gtk::Widget {
    use droiddeck_core::photos::PhotoItem;
    let b = page_box();
    let bar = toolbar();
    let count = gtk::Label::new(None);
    count.set_hexpand(true);
    count.set_xalign(0.0);
    let load = button(&tr("action.refresh"));
    let import_sel = button(&tr("action.import"));
    let import_new = button(&tr("action.import_new"));
    let import_all = button(&tr("action.import_all"));
    bar.append(&count);
    bar.append(&load);
    bar.append(&import_sel);
    bar.append(&import_new);
    bar.append(&import_all);
    b.append(&bar);
    let info = gtk::Label::new(Some("Import copies to this computer and skips files already there. Nothing is deleted from the phone."));
    info.set_xalign(0.0);
    info.set_wrap(true);
    info.add_css_class("dim-label");
    b.append(&info);

    // Every item, in a grid that only builds the tiles on screen (PH2).
    let store = gio::ListStore::new::<BoxedAnyObject>();
    let sel = gtk::MultiSelection::new(Some(store.clone()));
    let thumbs: Rc<RefCell<BTreeMap<String, Option<String>>>> = Rc::new(RefCell::new(BTreeMap::new()));
    let imported: Rc<RefCell<std::collections::HashSet<String>>> = Rc::new(RefCell::new(Default::default()));
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, li| {
        let li = li.downcast_ref::<gtk::ListItem>().unwrap();
        let v = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let overlay = gtk::Overlay::new();
        let pic = gtk::Picture::new();
        pic.set_size_request(128, 128);
        pic.set_content_fit(gtk::ContentFit::Cover);
        overlay.set_child(Some(&pic));
        let badge = gtk::Image::from_icon_name("emblem-ok-symbolic");
        badge.set_halign(gtk::Align::End);
        badge.set_valign(gtk::Align::End);
        badge.set_margin_end(4);
        badge.set_margin_bottom(4);
        badge.set_tooltip_text(Some("Already on this computer"));
        overlay.add_overlay(&badge);
        let name = gtk::Label::new(None);
        name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        name.set_max_width_chars(14);
        name.add_css_class("caption");
        v.append(&overlay);
        v.append(&name);
        li.set_child(Some(&v));
    });
    let (me, th, imp) = (app.clone(), thumbs.clone(), imported.clone());
    factory.connect_bind(move |_, li| {
        let li = li.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(obj) = li.item().and_downcast::<BoxedAnyObject>() else { return };
        let item: PhotoItem = obj.borrow::<PhotoItem>().clone();
        let v = li.child().and_downcast::<gtk::Box>().unwrap();
        let overlay = v.first_child().and_downcast::<gtk::Overlay>().unwrap();
        let pic = overlay.child().and_downcast::<gtk::Picture>().unwrap();
        let badge = overlay.last_child().and_downcast::<gtk::Image>().unwrap();
        let name = v.last_child().and_downcast::<gtk::Label>().unwrap();
        name.set_text(&item.name);
        badge.set_visible(imp.borrow().contains(&item.path));
        pic.set_paintable(None::<&gtk::gdk::Paintable>);
        if item.is_video {
            pic.set_paintable(gtk::IconTheme::for_display(&pic.display()).lookup_icon("video-x-generic-symbolic", &[], 64, 1, gtk::TextDirection::None, gtk::IconLookupFlags::empty()).upcast_ref::<gtk::gdk::Paintable>().into());
            return;
        }
        let known = th.borrow().get(&item.path).cloned();
        match known {
            Some(Some(p)) => pic.set_filename(Some(&p)),
            Some(None) => {}
            None => {
                let Some(s) = me.serial() else { return };
                th.borrow_mut().insert(item.path.clone(), None);
                let (th2, key, pic) = (th.clone(), item.path.clone(), pic.clone());
                let shown = name.clone();
                me.run("Thumb", move |c| c.photo_thumbnail(s, item), move |_, p| {
                    th2.borrow_mut().insert(key.clone(), p.clone());
                    // The tile may show another item by now.
                    if let Some(p) = p {
                        if shown.text().as_str() == key.rsplit('/').next().unwrap_or("") {
                            pic.set_filename(Some(&p));
                        }
                    }
                });
            }
        }
    });
    let grid = gtk::GridView::builder().model(&sel).factory(&factory).max_columns(12).min_columns(2).enable_rubberband(true).build();
    b.append(&scrolled(&grid));
    let items: Rc<RefCell<Vec<PhotoItem>>> = Rc::new(RefCell::new(vec![]));
    let (me, it) = (app.clone(), items.clone());
    grid.connect_activate(move |_, pos| {
        let list = it.borrow().clone();
        if let Some(serial) = me.serial() {
            gallery_window(&me, serial, list, pos as usize);
        }
    });
    let update_count = {
        let (count, sel, it, imp) = (count.clone(), sel.clone(), items.clone(), imported.clone());
        Rc::new(move || {
            let n = it.borrow().len();
            let s = sel.selection().size();
            let on = it.borrow().iter().filter(|i| imp.borrow().contains(&i.path)).count();
            count.set_text(&format!("{n} items · {s} selected · {on} on this computer"));
        })
    };
    let uc = update_count.clone();
    sel.connect_selection_changed(move |_, _, _| uc());

    let (me, st, it, imp, uc) = (app.clone(), store.clone(), items.clone(), imported.clone(), update_count.clone());
    let reload = Rc::new(move || {
        let Some(s) = me.serial() else { return };
        let (st, it, imp, uc) = (st.clone(), it.clone(), imp.clone(), uc.clone());
        me.run(
            "Photos",
            move |c| {
                let list = c.photos(s.clone())?;
                let flags = c.imported_flags(s, list.clone());
                Ok((list, flags))
            },
            move |_, (list, flags)| {
                *imp.borrow_mut() = list.iter().zip(flags).filter(|(_, f)| *f).map(|(i, _)| i.path.clone()).collect();
                st.remove_all();
                for i in &list {
                    st.append(&BoxedAnyObject::new(i.clone()));
                }
                *it.borrow_mut() = list;
                uc();
            },
        );
    });
    let r = reload.clone();
    load.connect_clicked(move |_| r());
    // ask: always show the folder picker; otherwise use the remembered folder (PH9).
    let import = {
        let reload = reload.clone();
        Rc::new(move |app: &Rc<App>, paths: Vec<String>, ask: bool| {
            let Some(s) = app.serial() else { return };
            if paths.is_empty() {
                app.toast("Everything here is already on this computer");
                return;
            }
            let start = {
                let (me, s, reload) = (app.clone(), s.clone(), reload.clone());
                Rc::new(move |dir: String| {
                    let n = paths.len();
                    let (s, paths, reload) = (s.clone(), paths.clone(), reload.clone());
                    me.run("Import", move |c| c.import_photos(s, paths, dir), move |me, _| {
                        me.toast(&format!("Importing {n} item(s)…"));
                        let r = reload.clone();
                        glib::timeout_add_seconds_local_once(3, move || r());
                    });
                })
            };
            match app.core.import_folder(s).filter(|_| !ask) {
                Some(dir) => start(dir),
                None => {
                    let dialog = gtk::FileDialog::builder().title(tr("action.import")).build();
                    let win = app.window.borrow().clone();
                    dialog.select_folder(win.as_ref(), gio::Cancellable::NONE, move |r| {
                        if let Some(dir) = r.ok().and_then(|f| f.path()) {
                            start(dir.to_string_lossy().into_owned());
                        }
                    });
                }
            }
        })
    };
    let (me, sl, it, imp_fn) = (app.clone(), sel.clone(), items.clone(), import.clone());
    import_sel.connect_clicked(move |_| {
        let set = sl.selection();
        let chosen: Vec<String> = it.borrow().iter().enumerate().filter(|(i, _)| set.contains(*i as u32)).map(|(_, x)| x.path.clone()).collect();
        if !chosen.is_empty() {
            imp_fn(&me, chosen, true);
        }
    });
    let (me, it, imp, imp_fn) = (app.clone(), items.clone(), imported.clone(), import.clone());
    import_new.connect_clicked(move |_| {
        let new: Vec<String> = it.borrow().iter().filter(|i| !imp.borrow().contains(&i.path)).map(|i| i.path.clone()).collect();
        imp_fn(&me, new, false);
    });
    let (me, it, imp_fn) = (app.clone(), items.clone(), import.clone());
    import_all.connect_clicked(move |_| {
        let all: Vec<String> = it.borrow().iter().map(|i| i.path.clone()).collect();
        if !all.is_empty() {
            imp_fn(&me, all, true);
        }
    });
    b.upcast()
}

// ---------------- Gallery viewer ----------------

/// Full-size viewer: ← → (or the arrow buttons) to move, Esc to close. The
/// original is copied from the phone on demand; neighbours are prefetched.
fn gallery_window(app: &Rc<App>, serial: String, items: Vec<droiddeck_core::photos::PhotoItem>, start: usize) {
    if items.is_empty() {
        return;
    }
    let items = Rc::new(items);
    let index = Rc::new(std::cell::Cell::new(start.min(items.len() - 1)));
    let paths: Rc<RefCell<std::collections::HashMap<String, String>>> = Rc::new(RefCell::new(Default::default()));

    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("", "");
    header.set_title_widget(Some(&title));
    let prev = gtk::Button::from_icon_name("go-previous-symbolic");
    let next = gtk::Button::from_icon_name("go-next-symbolic");
    header.pack_start(&prev);
    header.pack_start(&next);
    let save = gtk::Button::from_icon_name("document-save-symbolic");
    save.set_tooltip_text(Some("Save a copy…"));
    header.pack_end(&save);

    let stack = gtk::Stack::new();
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    let video = gtk::Video::new();
    video.set_autoplay(true);
    let spinner = adw::Spinner::new();
    let message = gtk::Label::new(None);
    stack.add_named(&picture, Some("picture"));
    stack.add_named(&video, Some("video"));
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(&message, Some("message"));
    stack.add_css_class("view");

    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&stack));
    let win = adw::Window::builder().default_width(1100).default_height(800).content(&tv).build();
    if let Some(w) = app.window.borrow().as_ref() {
        win.set_transient_for(Some(w));
    }

    // show(i): display item i (fetching it if needed) and prefetch neighbours.
    let failed: Rc<RefCell<BTreeMap<String, String>>> = Rc::new(RefCell::new(BTreeMap::new()));
    type ShowFn = Rc<dyn Fn()>;
    let show: Rc<RefCell<Option<ShowFn>>> = Rc::new(RefCell::new(None));
    let fetch = {
        let (app, serial, paths, show) = (app.clone(), serial.clone(), paths.clone(), show.clone());
        let failed_all = failed.clone();
        let items = items.clone();
        let index = index.clone();
        Rc::new(move |i: usize| {
            let Some(item) = items.get(i).cloned() else { return };
            if paths.borrow().contains_key(&item.path) {
                return;
            }
            let (s, p2, sh, idx) = (serial.clone(), paths.clone(), show.clone(), index.clone());
            let key = item.path.clone();
            let failed = failed_all.clone();
            // Errors are shown in the viewer instead of spinning for ever (PH7).
            app.run("Gallery", move |c| Ok(c.photo_original(s, item)), move |_, r| {
                match r {
                    Ok(local) => {
                        p2.borrow_mut().insert(key, local);
                    }
                    Err(e) => {
                        failed.borrow_mut().insert(key, e.to_string());
                    }
                }
                if idx.get() == i {
                    if let Some(f) = sh.borrow().as_ref() {
                        f();
                    }
                }
            });
        })
    };
    {
        let (items, index, paths, fetch, failed) = (items.clone(), index.clone(), paths.clone(), fetch.clone(), failed.clone());
        let (stack, picture, video, message, title, prev, next) = (stack.clone(), picture.clone(), video.clone(), message.clone(), title.clone(), prev.clone(), next.clone());
        *show.borrow_mut() = Some(Rc::new(move || {
            let i = index.get();
            let item = &items[i];
            title.set_title(&item.name);
            title.set_subtitle(&format!("{} · {} · {} · {} of {}", item.album, fmt_time(item.mtime), fmt_bytes(item.size), i + 1, items.len()));
            prev.set_sensitive(i > 0);
            next.set_sensitive(i + 1 < items.len());
            video.set_file(None::<&gio::File>);
            match paths.borrow().get(&item.path) {
                Some(p) if item.is_video => {
                    video.set_filename(Some(p));
                    stack.set_visible_child_name("video");
                }
                Some(p) => match gtk::gdk::Texture::from_filename(p) {
                    Ok(t) => {
                        picture.set_paintable(Some(&t));
                        stack.set_visible_child_name("picture");
                    }
                    Err(_) => {
                        message.set_text("Can't show this format (HEIC needs a gdk-pixbuf loader). Use “Save a copy”.");
                        stack.set_visible_child_name("message");
                    }
                },
                None => match failed.borrow().get(&item.path) {
                    Some(e) => {
                        message.set_text(&format!("Couldn't copy this from the phone: {e}"));
                        stack.set_visible_child_name("message");
                    }
                    None => stack.set_visible_child_name("loading"),
                },
            }
            fetch(i);
            // Prefetch neighbouring photos, never videos (PH1).
            if i + 1 < items.len() && !items[i + 1].is_video {
                fetch(i + 1);
            }
            if i > 0 && !items[i - 1].is_video {
                fetch(i - 1);
            }
        }));
    }
    let go = {
        let (index, items, show, video) = (index.clone(), items.clone(), show.clone(), video.clone());
        Rc::new(move |d: i64| {
            let n = index.get() as i64 + d;
            if n < 0 || n >= items.len() as i64 {
                return;
            }
            if let Some(m) = video.media_stream() {
                m.pause();
            }
            index.set(n as usize);
            if let Some(f) = show.borrow().as_ref() {
                f();
            }
        })
    };
    let g = go.clone();
    prev.connect_clicked(move |_| g(-1));
    let g = go.clone();
    next.connect_clicked(move |_| g(1));
    let keys = gtk::EventControllerKey::new();
    let (g, w) = (go.clone(), win.clone());
    keys.connect_key_pressed(move |_, key, _, _| {
        use gtk::gdk::Key;
        match key {
            Key::Left => g(-1),
            Key::Right | Key::space => g(1),
            Key::Escape => w.close(),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    win.add_controller(keys);
    let (items2, index2, paths2, w2) = (items.clone(), index.clone(), paths.clone(), win.clone());
    save.connect_clicked(move |_| {
        let item = items2[index2.get()].clone();
        let Some(src) = paths2.borrow().get(&item.path).cloned() else { return };
        let dialog = gtk::FileDialog::builder().initial_name(&item.name).build();
        dialog.save(Some(&w2), gio::Cancellable::NONE, move |r| {
            if let Ok(f) = r {
                if let Some(dst) = f.path() {
                    let _ = std::fs::copy(&src, dst);
                }
            }
        });
    });
    let v = video.clone();
    win.connect_close_request(move |_| {
        if let Some(m) = v.media_stream() {
            m.pause();
        }
        glib::Propagation::Proceed
    });
    if let Some(f) = show.borrow().as_ref() {
        f();
    }
    win.present();
}

// ---------------- Apps ----------------

fn apps_page(app: &Rc<App>) -> gtk::Widget {
    let b = page_box();
    let bar = toolbar();
    let hint = gtk::Label::new(Some(&tr("label.drop_apk")));
    hint.set_hexpand(true);
    hint.set_xalign(0.0);
    let install = button(&tr("action.install_apk"));
    let load = button(&tr("action.refresh"));
    bar.append(&hint);
    bar.append(&install);
    // A folder of split APKs (as Backup saves them) installs together (AP4).
    let install_dir = button(&tr("action.install_apk_folder"));
    let me = app.clone();
    install_dir.connect_clicked(move |_| {
        let me2 = me.clone();
        gtk::FileDialog::new().select_folder(me.window.borrow().as_ref(), gio::Cancellable::NONE, move |r| {
            if let Some(p) = r.ok().and_then(|f| f.path()) {
                me2.install_apk(p.to_string_lossy().into_owned());
            }
        });
    });
    bar.append(&install_dir);
    bar.append(&load);
    b.append(&bar);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    b.append(&scrolled(&list));
    let me = app.clone();
    install.connect_clicked(move |_| {
        let f = gtk::FileFilter::new();
        f.add_suffix("apk");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&f);
        let dialog = gtk::FileDialog::builder().filters(&filters).build();
        let me2 = me.clone();
        dialog.open(me.window.borrow().as_ref(), gio::Cancellable::NONE, move |r| {
            if let Ok(f) = r {
                if let Some(p) = f.path() {
                    me2.install_apk(p.to_string_lossy().into_owned());
                }
            }
        });
    });
    let me = app.clone();
    let l = list.clone();
    load.connect_clicked(move |_| {
        let Some(s) = me.serial() else { return };
        let l = l.clone();
        let s2 = s.clone();
        me.run("Apps", move |c| c.list_apps(s2, false), move |me, apps| {
            clear_listbox(&l);
            for a in apps {
                let version = if a.version_name.is_empty() { a.version_code.clone() } else { format!("{} ({})", a.version_name, a.version_code) };
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(a.display_name()).as_str())
                    .subtitle(glib::markup_escape_text(&format!("{} · {}", a.package, version)).as_str())
                    .build();
                let icon = gtk::Image::from_icon_name("application-x-executable-symbolic");
                icon.set_pixel_size(32);
                if !a.icon_png.is_empty() {
                    if let Ok(t) = gtk::gdk::Texture::from_bytes(&glib::Bytes::from(&a.icon_png)) {
                        icon.set_paintable(Some(&t));
                    }
                }
                row.add_prefix(&icon);
                let backup = gtk::Button::with_label(&tr("action.backup"));
                backup.set_valign(gtk::Align::Center);
                let (me2, s3, pkg) = (me.clone(), s.clone(), a.package.clone());
                backup.connect_clicked(move |_| {
                    let dir = glib::user_special_dir(glib::UserDirectory::Downloads).unwrap_or_else(glib::home_dir).to_string_lossy().into_owned();
                    let (s, p) = (s3.clone(), pkg.clone());
                    me2.run("Backup", move |c| c.backup_app(s, p, dir), |me, p| me.toast(&format!("Saved {p}")));
                });
                let un = gtk::Button::with_label(&tr("action.uninstall"));
                un.add_css_class("destructive-action");
                un.set_valign(gtk::Align::Center);
                // DroidDeck itself can't be removed from here: that would wipe every pairing.
                un.set_visible(a.package != droiddeck_core::link::manager::COMPANION_PACKAGE);
                let (me2, s3, pkg, label) = (me.clone(), s.clone(), a.package.clone(), if a.label.is_empty() { a.package.clone() } else { a.label.clone() });
                un.connect_clicked(move |_| {
                    let d = adw::AlertDialog::builder()
                        .heading(format!("{} {label}?", tr("action.uninstall")))
                        .body(format!("{pkg} is removed for the phone's main user only, together with its data."))
                        .build();
                    d.add_responses(&[("cancel", &tr("action.cancel")), ("un", &tr("action.uninstall"))]);
                    d.set_response_appearance("un", adw::ResponseAppearance::Destructive);
                    let (me3, s, p) = (me2.clone(), s3.clone(), pkg.clone());
                    d.connect_response(None, move |_, r| {
                        if r == "un" {
                            let (s, p) = (s.clone(), p.clone());
                            me3.run("Uninstall", move |c| c.uninstall_app(s, p), |me, _| me.toast("Uninstalled"));
                        }
                    });
                    d.present(me2.window.borrow().as_ref());
                });
                row.add_suffix(&backup);
                row.add_suffix(&un);
                l.append(&row);
            }
        });
    });
    b.upcast()
}

// ---------------- Transfers ----------------

fn fmt_duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        _ => format!("{} h {} min", secs / 3600, (secs % 3600) / 60),
    }
}

fn transfer_status(t: &TransferInfo) -> String {
    let files = if t.files_total > 1 { format!(" · {}/{} files", t.files_done, t.files_total) } else { String::new() };
    let skipped = if t.files_skipped > 0 { format!(" · {} {}", t.files_skipped, tr("label.skipped")) } else { String::new() };
    match t.state {
        TransferState::Queued => "Queued".to_string(),
        TransferState::Running => {
            let eta = if t.eta_secs > 0 { format!(" · {} {}", fmt_duration(t.eta_secs), tr("label.left")) } else { String::new() };
            let cur = if t.files_total > 1 && !t.current_file.is_empty() { format!(" · {}", t.current_file) } else { String::new() };
            format!("{} of {} · {}/s{eta}{files}{cur}", fmt_bytes(t.done_bytes), fmt_bytes(t.total_bytes), fmt_bytes(t.bytes_per_sec))
        }
        // PH5: nothing copied because everything was already there.
        TransferState::Done if t.files_done == 0 && t.files_skipped > 0 => format!("Already there · {} {}", t.files_skipped, tr("label.skipped")),
        TransferState::Done => format!("Done · {}{files}{skipped}", fmt_bytes(t.done_bytes)),
        TransferState::Failed => format!("Failed: {}", t.error),
        TransferState::Cancelled => "Cancelled".into(),
    }
}

/// A transfer row with its own Cancel, Retry and Show in folder (FT9).
pub struct TransferRow {
    row: adw::ActionRow,
    bar: gtk::ProgressBar,
    cancel: gtk::Button,
    retry: gtk::Button,
    reveal: gtk::Button,
    state: TransferState,
    local: Rc<RefCell<String>>,
}

impl TransferRow {
    fn new(app: &Rc<App>, t: &TransferInfo) -> Self {
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&t.name).as_str()).build();
        row.add_prefix(&gtk::Image::from_icon_name(if t.direction == droiddeck_core::transfers::TransferDirection::Push { "go-up-symbolic" } else { "go-down-symbolic" }));
        let bar = gtk::ProgressBar::new();
        bar.set_valign(gtk::Align::Center);
        bar.set_width_request(160);
        let icon = |name: &str, tip: &str| {
            let b = gtk::Button::from_icon_name(name);
            b.set_tooltip_text(Some(tip));
            b.set_valign(gtk::Align::Center);
            b.add_css_class("flat");
            b
        };
        let cancel = icon("process-stop-symbolic", &tr("action.cancel"));
        let retry = icon("view-refresh-symbolic", &tr("action.retry"));
        let reveal = icon("folder-open-symbolic", &tr("action.show_in_folder"));
        for w in [bar.upcast_ref::<gtk::Widget>(), cancel.upcast_ref(), retry.upcast_ref(), reveal.upcast_ref()] {
            row.add_suffix(w);
        }
        let id = t.id;
        let a = app.clone();
        cancel.connect_clicked(move |_| a.core.cancel_transfer(id));
        let a = app.clone();
        retry.connect_clicked(move |_| {
            a.core.retry_transfer(id);
        });
        let local = Rc::new(RefCell::new(t.local_path.clone()));
        let l = local.clone();
        reveal.connect_clicked(move |_| show_in_file_manager(&l.borrow()));
        Self { row, bar, cancel, retry, reveal, state: t.state, local }
    }

    fn update(&mut self, t: &TransferInfo) {
        self.state = t.state;
        *self.local.borrow_mut() = t.local_path.clone();
        self.row.set_subtitle(&glib::markup_escape_text(&transfer_status(t)));
        let running = t.state == TransferState::Running;
        self.bar.set_visible(running && t.total_bytes > 0);
        if t.total_bytes > 0 {
            self.bar.set_fraction(t.done_bytes as f64 / t.total_bytes as f64);
        }
        self.cancel.set_visible(matches!(t.state, TransferState::Queued | TransferState::Running));
        self.retry.set_visible(matches!(t.state, TransferState::Failed | TransferState::Cancelled));
        self.reveal.set_visible(t.direction == droiddeck_core::transfers::TransferDirection::Pull && (t.state == TransferState::Done || t.files_done > 0));
    }
}

/// Open the file manager with `path` selected (its folder if that fails).
pub fn show_in_file_manager(path: &str) {
    let f = gio::File::for_path(path);
    let uri = f.uri();
    let shown = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok().and_then(|bus| {
        bus.call_sync(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1",
            "ShowItems",
            Some(&(vec![uri.to_string()], "").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            gio::Cancellable::NONE,
        )
        .ok()
    });
    if shown.is_none() {
        let dir = f.parent().unwrap_or(f);
        let _ = gio::AppInfo::launch_default_for_uri(&dir.uri(), gio::AppLaunchContext::NONE);
    }
}

/// Ask Replace / Skip / Keep both for items that are already there (FT1).
/// `then` gets the choice; nothing happens on Cancel. No clash: Replace right away.
pub fn ask_conflict(app: &Rc<App>, names: Vec<String>, then: impl Fn(droiddeck_core::transfers::ConflictPolicy) + 'static) {
    use droiddeck_core::transfers::ConflictPolicy;
    if names.is_empty() {
        return then(ConflictPolicy::Replace);
    }
    let mut body = names.iter().take(8).cloned().collect::<Vec<_>>().join("\n");
    if names.len() > 8 {
        body.push_str(&format!("\n… +{}", names.len() - 8));
    }
    let d = adw::AlertDialog::builder().heading(tr("msg.conflict")).body(&body).build();
    d.add_responses(&[("cancel", &tr("action.cancel")), ("skip", &tr("action.skip")), ("replace", &tr("action.replace")), ("both", &tr("action.keep_both"))]);
    d.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    d.set_response_appearance("both", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("both"));
    d.connect_response(None, move |_, r| match r {
        "both" => then(ConflictPolicy::KeepBoth),
        "replace" => then(ConflictPolicy::Replace),
        "skip" => then(ConflictPolicy::Skip),
        _ => {}
    });
    d.present(app.window.borrow().as_ref());
}

/// The download folder from Settings, or ask (FT9). `then` gets the folder.
pub fn pick_download_folder(app: &Rc<App>, then: impl Fn(String) + 'static) {
    if let Some(d) = app.core.get_setting("download_folder".into()).filter(|d| !d.is_empty() && std::path::Path::new(d).is_dir()) {
        return then(d);
    }
    let dialog = gtk::FileDialog::builder().title(tr("action.download")).build();
    let win = app.window.borrow().clone();
    dialog.select_folder(win.as_ref(), gio::Cancellable::NONE, move |r| {
        if let Some(dir) = r.ok().and_then(|f| f.path()) {
            then(dir.to_string_lossy().into_owned());
        }
    });
}

fn transfers_page(app: &Rc<App>, list: &gtk::ListBox) -> gtk::Widget {
    let b = page_box();
    let bar = toolbar();
    let title = gtk::Label::new(Some("Queue"));
    title.add_css_class("heading");
    title.set_hexpand(true);
    title.set_xalign(0.0);
    let cancel_all = button(&tr("action.cancel"));
    let me = app.clone();
    cancel_all.connect_clicked(move |_| {
        for t in me.core.transfers() {
            if matches!(t.state, TransferState::Queued | TransferState::Running) {
                me.core.cancel_transfer(t.id);
            }
        }
    });
    let retry = button(&tr("action.retry"));
    let me = app.clone();
    retry.connect_clicked(move |_| {
        for t in me.core.transfers() {
            if matches!(t.state, TransferState::Failed | TransferState::Cancelled) {
                me.core.retry_transfer(t.id);
            }
        }
    });
    let clear = button(&tr("action.clear"));
    let me = app.clone();
    clear.connect_clicked(move |_| {
        me.core.clear_finished_transfers();
        if let Some(p) = me.pages.borrow().as_ref() {
            p.prune_transfers(&me);
        }
    });
    let log_btn = button("Activity log…");
    let me = app.clone();
    log_btn.connect_clicked(move |_| {
        let l = gtk::ListBox::new();
        l.add_css_class("boxed-list");
        let search = gtk::SearchEntry::builder().placeholder_text(tr("label.search_log")).hexpand(true).build();
        let clear_log = button(&tr("action.clear_log"));
        clear_log.add_css_class("destructive-action");
        let fill = {
            let (me, l, search) = (me.clone(), l.clone(), search.clone());
            Rc::new(move || {
                clear_listbox(&l);
                let q = search.text().to_lowercase();
                for e in me.core.transfer_log(500) {
                    let title = format!("{} {} → {}", e.direction, e.local_path, e.remote_path);
                    let sub = format!("{} · {} · {} {}", fmt_time(e.ts), fmt_bytes(e.bytes), e.status, e.error);
                    if !q.is_empty() && !format!("{title} {sub} {}", e.device).to_lowercase().contains(&q) {
                        continue;
                    }
                    l.append(&adw::ActionRow::builder().title(glib::markup_escape_text(&title).as_str()).subtitle(glib::markup_escape_text(&sub).as_str()).build());
                }
            })
        };
        fill();
        let f = fill.clone();
        search.connect_search_changed(move |_| f());
        let (f, m) = (fill.clone(), me.clone());
        clear_log.connect_clicked(move |_| {
            m.core.clear_transfer_log();
            f();
        });
        let top = toolbar();
        top.append(&search);
        top.append(&clear_log);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.set_margin_top(12);
        body.set_margin_bottom(12);
        body.set_margin_start(12);
        body.set_margin_end(12);
        body.append(&top);
        body.append(&scrolled(&l));
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&body));
        let d = adw::Dialog::builder().title("Activity log").child(&tv).content_width(760).content_height(600).build();
        d.present(me.window.borrow().as_ref());
    });
    bar.append(&title);
    bar.append(&cancel_all);
    bar.append(&retry);
    bar.append(&clear);
    bar.append(&log_btn);
    b.append(&bar);
    b.append(&scrolled(list));
    b.upcast()
}

// ---------------- Speed test ----------------

struct SpeedListener(async_channel::Sender<(String, u64, u64, f64)>);
impl droiddeck_core::speedtest::SpeedTestListener for SpeedListener {
    fn on_progress(&self, phase: String, done: u64, total: u64, mb_per_s: f64) {
        let _ = self.0.send_blocking((phase, done, total, mb_per_s));
    }
}

/// Compare USB cables and Wi-Fi networks by real transfer speed.
fn speed_test_page(app: &Rc<App>) -> gtk::Widget {
    use droiddeck_core::speedtest::SpeedRoute;
    let b = page_box();
    let routes: Rc<RefCell<Vec<SpeedRoute>>> = Rc::new(RefCell::new(vec![]));
    let route_dd = gtk::DropDown::from_strings(&[]);
    route_dd.set_hexpand(true);
    let size_dd = gtk::DropDown::from_strings(&["10 MB", "50 MB", "200 MB", "500 MB"]);
    size_dd.set_selected(1);
    let note = gtk::Entry::builder().placeholder_text("Label (cable or network name)").hexpand(true).build();
    let run_btn = button("Run speed test");
    run_btn.add_css_class("suggested-action");
    let refresh = button(&tr("action.refresh"));
    let bar1 = toolbar();
    bar1.append(&route_dd);
    bar1.append(&size_dd);
    bar1.append(&refresh);
    let bar2 = toolbar();
    bar2.append(&note);
    bar2.append(&run_btn);
    b.append(&bar1);
    b.append(&bar2);
    let progress = gtk::ProgressBar::new();
    progress.set_show_text(true);
    progress.set_visible(false);
    b.append(&progress);
    let result = gtk::Label::new(Some("Upload then download of random data, plus 7 round trips for latency. 1 MB/s = 8 Mbit/s."));
    result.set_xalign(0.0);
    result.set_wrap(true);
    result.add_css_class("title-3");
    b.append(&result);
    let hist = gtk::ListBox::new();
    hist.add_css_class("boxed-list");
    hist.set_selection_mode(gtk::SelectionMode::None);
    let hl = gtk::Label::new(Some("History"));
    hl.add_css_class("heading");
    hl.set_xalign(0.0);
    b.append(&hl);
    b.append(&scrolled(&hist));

    let load_history: Rc<dyn Fn()> = {
        let (me, hist) = (app.clone(), hist.clone());
        Rc::new(move || {
            clear_listbox(&hist);
            for r in me.core.speed_history(200) {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&format!("↑ {:.1} MB/s   ↓ {:.1} MB/s   {:.0} ms", r.upload_mbps, r.download_mbps, r.latency_ms)).as_str())
                    .subtitle(glib::markup_escape_text(&format!("{} · {} · {} · {}", fmt_time(r.ts), r.route_kind, if r.note.is_empty() { &r.route_detail } else { &r.note }, fmt_bytes(r.size_bytes))).as_str())
                    .build();
                let del = gtk::Button::from_icon_name("user-trash-symbolic");
                del.add_css_class("flat");
                del.set_valign(gtk::Align::Center);
                let (core, id, h) = (me.core.clone(), r.id, hist.clone());
                del.connect_clicked(move |btn| {
                    let _ = core.delete_speed_result(id);
                    if let Some(row) = btn.ancestor(adw::ActionRow::static_type()) {
                        h.remove(&row);
                    }
                });
                row.add_suffix(&del);
                hist.append(&row);
            }
        })
    };
    load_history();

    let load_routes: Rc<dyn Fn()> = {
        let (me, routes, dd) = (app.clone(), routes.clone(), route_dd.clone());
        Rc::new(move || {
            let Some(s) = me.serial() else { return };
            let (routes, dd) = (routes.clone(), dd.clone());
            me.run("Speed test", move |c| Ok(c.speed_routes(s)), move |_, list| {
                let labels: Vec<String> = list.iter().map(|r| format!("{} — {}", r.kind, r.detail)).collect();
                let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                dd.set_model(Some(&gtk::StringList::new(&refs)));
                *routes.borrow_mut() = list;
            });
        })
    };
    load_routes();
    let lr = load_routes.clone();
    refresh.connect_clicked(move |_| lr());
    // ST1: the phone may connect after the window opens; reload whenever the page is shown.
    let lr = load_routes.clone();
    b.connect_map(move |_| lr());

    let (me, routes2) = (app.clone(), routes.clone());
    run_btn.connect_clicked(move |btn| {
        let Some(serial) = me.serial() else {
            me.toast("Connect a phone first");
            return;
        };
        let Some(route) = routes2.borrow().get(route_dd.selected() as usize).cloned() else {
            me.toast("No connection to test yet: press Refresh");
            return;
        };
        let size = [10u32, 50, 200, 500][size_dd.selected() as usize % 4];
        let label = note.text().to_string();
        btn.set_sensitive(false);
        progress.set_visible(true);
        progress.set_fraction(0.0);
        let (ptx, prx) = async_channel::unbounded::<(String, u64, u64, f64)>();
        let pb = progress.clone();
        glib::spawn_future_local(async move {
            while let Ok((phase, done, total, mbps)) = prx.recv().await {
                pb.set_fraction(if total > 0 { done as f64 / total as f64 } else { 0.0 });
                pb.set_text(Some(&format!("{phase} · {mbps:.1} MB/s")));
            }
        });
        let (btn2, pb2, res, lh) = (btn.clone(), progress.clone(), result.clone(), load_history.clone());
        let (btn3, pb3) = (btn.clone(), progress.clone());
        let core = me.core.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = core.run_speed_test(serial, route.id, size, label, Arc::new(SpeedListener(ptx)));
            let _ = tx.send_blocking(r);
        });
        let me2 = me.clone();
        glib::spawn_future_local(async move {
            let r = rx.recv().await;
            btn3.set_sensitive(true);
            pb3.set_visible(false);
            match r {
                Ok(Ok(r)) => {
                    res.set_text(&format!("↑ {:.1} MB/s    ↓ {:.1} MB/s    {:.0} ms   ({}: {})", r.upload_mbps, r.download_mbps, r.latency_ms, r.route_kind, r.route_detail));
                    lh();
                }
                Ok(Err(e)) => me2.toast(&format!("Speed test: {e}")),
                Err(_) => {}
            }
            let _ = (&btn2, &pb2);
        });
    });
    b.upcast()
}

// ---------------- Folder sync ----------------

fn sync_page(app: &Rc<App>) -> gtk::Widget {
    let b = page_box();
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    let render: Rc<dyn Fn()> = {
        let (me, list) = (app.clone(), list.clone());
        Rc::new(move || {
            clear_listbox(&list);
            for p in me.core.sync_pairs() {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&format!("{}  ⇄  {}", p.local_dir, p.remote_dir)).as_str())
                    .subtitle(format!("{:?}{}", p.direction, if p.auto_run { " · auto every 5 min" } else { "" }))
                    .build();
                let plan = gtk::Button::with_label(&tr("action.plan"));
                plan.set_valign(gtk::Align::Center);
                let (me2, id) = (me.clone(), p.id);
                plan.connect_clicked(move |_| {
                    me2.run("Sync", move |c| c.plan_sync(id), move |me, actions| review_dialog(me, id, actions));
                });
                let del = gtk::Button::from_icon_name("user-trash-symbolic");
                del.set_valign(gtk::Align::Center);
                let (me2, id) = (me.clone(), p.id);
                let lb = list.clone();
                del.connect_clicked(move |_| {
                    let _ = me2.core.remove_sync_pair(id);
                    if let Some(r) = lb.first_child() {
                        let _ = r;
                    }
                });
                row.add_suffix(&plan);
                row.add_suffix(&del);
                list.append(&row);
            }
        })
    };
    let bar = toolbar();
    let local = gtk::Entry::builder().placeholder_text("Computer folder").hexpand(true).build();
    let remote = gtk::Entry::builder().text("/storage/emulated/0/DCIM/Camera").hexpand(true).build();
    let dir = gtk::DropDown::from_strings(&["Phone → computer (import)", "Computer → phone", "Two-way"]);
    let auto = gtk::CheckButton::with_label("Auto");
    let add = button("Add");
    let (me, r) = (app.clone(), render.clone());
    let (l2, r2, d2, a2) = (local.clone(), remote.clone(), dir.clone(), auto.clone());
    add.connect_clicked(move |_| {
        let Some(s) = me.serial() else { return };
        let direction = match d2.selected() {
            1 => SyncDirection::DesktopToPhone,
            2 => SyncDirection::TwoWay,
            _ => SyncDirection::PhoneToDesktop,
        };
        if !l2.text().is_empty() {
            let _ = me.core.add_sync_pair(s, l2.text().to_string(), r2.text().to_string(), direction, a2.is_active());
            r();
        }
    });
    for w in [local.upcast_ref::<gtk::Widget>(), remote.upcast_ref(), dir.upcast_ref(), auto.upcast_ref(), add.upcast_ref()] {
        bar.append(w);
    }
    b.append(&bar);
    b.append(&scrolled(&list));
    let refresh = button(&tr("action.refresh"));
    let r = render.clone();
    refresh.connect_clicked(move |_| r());
    b.append(&refresh);
    render();
    b.upcast()
}

fn kind_label(k: SyncActionKind) -> &'static str {
    match k {
        SyncActionKind::CopyToPhone => "Copy to phone",
        SyncActionKind::CopyToDesktop => "Copy to computer",
        SyncActionKind::DeleteOnPhone => "Delete on phone",
        SyncActionKind::DeleteOnDesktop => "Delete on computer",
        SyncActionKind::Conflict => "Conflict (keep both)",
    }
}

fn review_dialog(app: &Rc<App>, id: i64, actions: Vec<SyncAction>) {
    if actions.is_empty() {
        app.toast("Already in sync");
        return;
    }
    let bx = page_box();
    let warn = gtk::Label::new(Some(&tr("label.review_deletes")));
    warn.add_css_class("warning");
    bx.append(&warn);
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    let checks: Rc<RefCell<Vec<(gtk::CheckButton, SyncAction)>>> = Rc::new(RefCell::new(vec![]));
    for a in actions {
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(&a.rel_path).as_str()).subtitle(format!("{}{}", kind_label(a.kind), if a.size > 0 { format!(" · {}", fmt_bytes(a.size)) } else { String::new() })).build();
        let cb = gtk::CheckButton::new();
        cb.set_active(!a.needs_review);
        row.add_prefix(&cb);
        row.set_activatable_widget(Some(&cb));
        checks.borrow_mut().push((cb, a));
        list.append(&row);
    }
    // SY5: tick or untick everything at once.
    let sel = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    for (label, on) in [(tr("action.select_all"), true), (tr("action.select_none"), false)] {
        let b = button(&label);
        let checks = checks.clone();
        b.connect_clicked(move |_| checks.borrow().iter().for_each(|(c, _)| c.set_active(on)));
        sel.append(&b);
    }
    bx.append(&sel);
    bx.append(&scrolled(&list));
    let apply = button(&tr("action.apply"));
    apply.add_css_class("suggested-action");
    bx.append(&apply);
    let d = adw::Dialog::builder().title(tr("tab.sync")).child(&bx).content_width(640).content_height(600).build();
    let (me, dd) = (app.clone(), d.clone());
    apply.connect_clicked(move |btn| {
        let chosen: Vec<SyncAction> = checks.borrow().iter().filter(|(c, _)| c.is_active()).map(|(_, a)| a.clone()).collect();
        let n = chosen.len();
        // SY1: the dialog stays open, with Apply disabled, until the sync finishes.
        btn.set_sensitive(false);
        btn.set_label("Syncing…");
        let dd = dd.clone();
        me.run("Sync", move |c| Ok(c.apply_sync(id, chosen)), move |me, r| {
            dd.close();
            me.toast(&match r {
                Ok(errs) if errs.is_empty() => format!("Sync done ({n} changes)"),
                Ok(errs) => format!("Sync: {} error(s): {}", errs.len(), errs[0]),
                Err(e) => format!("Sync: {e}"),
            });
        });
    });
    d.present(app.window.borrow().as_ref());
}

// ---------------- Settings ----------------

fn settings_page(app: &Rc<App>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let general = adw::PreferencesGroup::builder().title("General").build();
    let lang = adw::ComboRow::builder().title(tr("label.language")).model(&gtk::StringList::new(&["System", "English", "Afrikaans"])).build();
    lang.set_selected(match app.core.get_setting("language".into()).as_deref() {
        Some("en") => 1,
        Some("af") => 2,
        _ => 0,
    });
    let me = app.clone();
    lang.connect_selected_notify(move |c| {
        let v = ["", "en", "af"][c.selected() as usize];
        let _ = me.core.set_setting("language".into(), v.into());
        me.toast("Restart DroidDeck to apply the language");
    });
    general.add(&lang);
    let clip = adw::SwitchRow::builder().title(tr("label.clip_auto")).active(app.core.clip_auto_sync()).build();
    let me = app.clone();
    clip.connect_active_notify(move |r| me.core.set_clip_auto_sync(r.is_active()));
    general.add(&clip);
    // GNOME on Wayland: background clipboard sync needs the shell extension (CB5).
    let ext = adw::ActionRow::builder()
        .title("Background clipboard sync (GNOME extension)")
        .subtitle(if app.clip_relay.get() { "On" } else { "Off. Turn it on, then log out and back in once if GNOME doesn't see it yet." })
        .build();
    let on = gtk::Button::with_label("Turn on");
    on.set_valign(gtk::Align::Center);
    let me = app.clone();
    on.connect_clicked(move |_| {
        let r = std::process::Command::new("gnome-extensions").args(["enable", "droiddeck-clipboard@hbit.co.za"]).output();
        match r {
            Ok(o) if o.status.success() => me.toast("Clipboard extension turned on"),
            Ok(o) => me.toast(&format!("gnome-extensions: {} (log out and back in once, then try again)", String::from_utf8_lossy(&o.stderr).trim())),
            Err(e) => me.toast(&format!("gnome-extensions: {e}")),
        }
    });
    ext.add_suffix(&on);
    general.add(&ext);
    // DV19: clipboard sync and "Send to phone" need DroidDeck running.
    let autostart = glib::user_config_dir().join("autostart").join("za.co.hbit.droiddeck.desktop");
    let login = adw::SwitchRow::builder().title("Start DroidDeck at login").subtitle("Runs in the background; open the window from Activities").active(autostart.exists()).build();
    let me = app.clone();
    login.connect_active_notify(move |r| {
        let r = if r.is_active() {
            std::fs::create_dir_all(autostart.parent().unwrap()).and_then(|_| {
                std::fs::write(&autostart, "[Desktop Entry]\nType=Application\nName=DroidDeck\nExec=droiddeck --background\nIcon=za.co.hbit.droiddeck\nX-GNOME-Autostart-enabled=true\nNoDisplay=true\n")
            })
        } else {
            std::fs::remove_file(&autostart).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
        };
        if let Err(e) = r {
            me.toast(&format!("Start at login: {e}"));
        }
    });
    general.add(&login);
    page.add(&general);

    let link = adw::PreferencesGroup::builder().title(tr("label.link")).description(format!("This computer: {}", app.core.desktop_fingerprint())).build();
    let pair = adw::ButtonRow::builder().title(tr("action.pair")).build();
    let me = app.clone();
    pair.connect_activated(move |_| {
        me.run("Pairing", |c| c.start_pairing(), |me, t| {
            if let Some(p) = me.pages.borrow().as_ref() {
                p.show_pairing(me, t)
            }
        });
    });
    link.add(&pair);
    for s in app.core.link_status() {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&s.name).as_str())
            .subtitle(glib::markup_escape_text(&format!("{} · cert {}{}", if s.connected { format!("connected via {}", s.route) } else if s.last_error.is_empty() { "not connected".into() } else { format!("not connected: {}", s.last_error) }, s.fingerprint, if s.app_version.is_empty() { String::new() } else { format!(" · app {}", s.app_version) })).as_str())
            .build();
        let un = gtk::Button::with_label("Unpair");
        un.set_valign(gtk::Align::Center);
        let (core, id) = (app.core.clone(), s.device_id.clone());
        un.connect_clicked(move |b| {
            let _ = core.unpair(id.clone());
            b.set_sensitive(false);
        });
        row.add_suffix(&un);
        link.add(&row);
    }
    page.add(&link);

    // FT9: where "Copy to computer" saves; empty = ask every time.
    let files_group = adw::PreferencesGroup::builder().title(tr("tab.files")).build();
    let dl_row = adw::ActionRow::builder().title(tr("label.download_folder")).build();
    let show_dl = {
        let (row, app) = (dl_row.clone(), app.clone());
        Rc::new(move || {
            let d = app.core.get_setting("download_folder".into()).unwrap_or_default();
            row.set_subtitle(&glib::markup_escape_text(if d.is_empty() { tr("label.ask_every_time") } else { d }.as_str()));
        })
    };
    show_dl();
    let choose = button(&tr("action.choose_folder"));
    choose.set_valign(gtk::Align::Center);
    let (me, f) = (app.clone(), show_dl.clone());
    choose.connect_clicked(move |_| {
        let dialog = gtk::FileDialog::builder().title(tr("label.download_folder")).build();
        let (me2, f) = (me.clone(), f.clone());
        dialog.select_folder(me.window.borrow().as_ref(), gio::Cancellable::NONE, move |r| {
            if let Some(dir) = r.ok().and_then(|f| f.path()) {
                let _ = me2.core.set_setting("download_folder".into(), dir.to_string_lossy().into_owned());
                f();
            }
        });
    });
    let ask = button(&tr("label.ask_every_time"));
    ask.set_valign(gtk::Align::Center);
    let (me, f) = (app.clone(), show_dl.clone());
    ask.connect_clicked(move |_| {
        let _ = me.core.set_setting("download_folder".into(), String::new());
        f();
    });
    dl_row.add_suffix(&choose);
    dl_row.add_suffix(&ask);
    files_group.add(&dl_row);
    page.add(&files_group);

    let wifi = adw::PreferencesGroup::builder().title("Wireless adb").description("Phone: Developer options › Wireless debugging › Pair device with pairing code").build();
    let fallback = adw::SwitchRow::builder()
        .title("Switch to Wi-Fi automatically when USB is unplugged")
        .subtitle("While on USB, adb over Wi-Fi (port 5555) is turned on until the phone restarts. Off disconnects those routes; port 5555 stays open until the phone restarts.")
        .active(app.core.get_setting("wifi_fallback".into()).as_deref() != Some("0"))
        .build();
    let me = app.clone();
    fallback.connect_active_notify(move |r| {
        let _ = me.core.set_setting("wifi_fallback".into(), if r.is_active() { "1".into() } else { "0".into() });
    });
    wifi.add(&fallback);
    let host = adw::EntryRow::builder().title("host:port").build();
    let code = adw::EntryRow::builder().title("Pairing code (for Pair)").build();
    wifi.add(&host);
    wifi.add(&code);
    let bx = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let pairb = button("Pair");
    let (me, h, c) = (app.clone(), host.clone(), code.clone());
    pairb.connect_clicked(move |_| {
        let (h, c) = (h.text().to_string(), c.text().to_string());
        me.run("Wireless pair", move |core| core.wireless_pair(h, c), |me, r| me.toast(&r));
    });
    let conn = button("Connect");
    let (me, h) = (app.clone(), host.clone());
    conn.connect_clicked(move |_| {
        let h = h.text().to_string();
        me.run("Wireless connect", move |core| core.wireless_connect(h), |me, r| me.toast(&r));
    });
    let rec = button("Reconnect now");
    let me = app.clone();
    rec.connect_clicked(move |_| me.run("Wireless", |c| Ok(c.wireless_reconnect()), |me, r| me.toast(&if r.is_empty() { "No wireless phones found".into() } else { r.join("\n") })));
    bx.append(&pairb);
    bx.append(&conn);
    bx.append(&rec);
    wifi.add(&bx);
    page.add(&wifi);

    let mtp = adw::PreferencesGroup::builder().title("MTP devices").description(if app.core.mtp_available() { "libmtp found" } else { "libmtp not installed (sudo dnf install libmtp)" }).build();
    let scan = adw::ButtonRow::builder().title("Scan USB for MTP devices").sensitive(app.core.mtp_available()).build();
    let me = app.clone();
    scan.connect_activated(move |_| me.run("MTP", |c| c.mtp_scan(), |me, d| me.toast(&format!("{} MTP device(s)", d.len()))));
    mtp.add(&scan);
    page.add(&mtp);

    let diag = adw::PreferencesGroup::builder().title("Diagnostics").build();
    let export = adw::ButtonRow::builder().title(tr("action.diagnostics")).build();
    let me = app.clone();
    export.connect_activated(move |_| {
        let stamp = glib::DateTime::now_local().ok().and_then(|t| t.format("%Y-%m-%d-%H%M%S").ok()).map(|s| s.to_string()).unwrap_or_default();
        let path = glib::home_dir().join(format!("DroidDeck-diagnostics-{stamp}.txt")).to_string_lossy().into_owned();
        me.run("Diagnostics", move |c| c.export_diagnostics(path), |me, p| me.toast(&format!("Saved {p}")));
    });
    diag.add(&export);
    page.add(&diag);

    // About
    let about = adw::PreferencesGroup::builder().title(tr("label.about")).build();
    let version = droiddeck_core::ffi::build_version();
    about.add(&adw::ActionRow::builder().title(tr("label.version")).subtitle(&version).subtitle_selectable(true).build());
    about.add(&adw::ActionRow::builder().title("adb").subtitle(glib::markup_escape_text(&app.core.adb_path()).as_str()).subtitle_selectable(true).build());
    let more = adw::ButtonRow::builder().title(format!("{}…", tr("label.about_app"))).build();
    let me = app.clone();
    more.connect_activated(move |_| {
        let d = adw::AboutDialog::builder()
            .application_name("DroidDeck")
            .application_icon("za.co.hbit.droiddeck")
            .version(droiddeck_core::ffi::build_version())
            .developer_name("Hardus")
            .comments("Your Android phone on this computer: files, clipboard, photos, apps, mirroring and webcam. Everything stays on your network.")
            .license("Personal use. Bundles Android SDK Platform-Tools and scrcpy-server (Apache 2.0); MTP via libmtp (LGPL 2.1, loaded dynamically).")
            .debug_info(me.core.diagnostics_report())
            .build();
        d.present(me.window.borrow().as_ref());
    });
    about.add(&more);
    page.add(&about);
    page.upcast()
}
