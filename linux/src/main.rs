//! DroidDeck for Fedora (GNOME on Wayland): GTK4 + libadwaita over droiddeck-core.
//!
//! Command line (bind these as GNOME custom shortcuts for clipboard hotkeys):
//!   droiddeck                     open the window
//!   droiddeck --push-clipboard    send the desktop clipboard to the phone
//!   droiddeck --pull-clipboard    fetch the phone clipboard
//!   droiddeck --send FILE…        send files to the phone's Download/DroidDeck
//!   droiddeck --install APK       install / update an APK
//!   droiddeck --version           the version and the adb / scrcpy-server it would use (no window)

mod pages;
#[cfg(feature = "mirror")]
mod mirror;
#[cfg(feature = "mirror")]
mod webcam;

use adw::prelude::*;
use droiddeck_core::db::{ClipEntry, Pairing};
use droiddeck_core::i18n::tr;
use droiddeck_core::tracker::DeviceInfo;
use droiddeck_core::transfers::TransferInfo;
use droiddeck_core::{CoreError, DroidDeck, EventListener};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const APP_ID: &str = "za.co.hbit.droiddeck";

/// Core events forwarded to the GTK main loop.
#[derive(Debug)]
pub enum Ev {
    Devices(Vec<DeviceInfo>),
    Transfer(TransferInfo),
    /// A phone clip; `apply` = put it on the desktop clipboard.
    Clip(ClipEntry, bool),
    Link(String, bool, String),
    Paired(Pairing),
    FileReceived(String, String),
    Log(String, String),
    Toast(String),
}

struct Listener(async_channel::Sender<Ev>);
impl EventListener for Listener {
    fn devices_changed(&self, d: Vec<DeviceInfo>) {
        let _ = self.0.send_blocking(Ev::Devices(d));
    }
    fn transfer_updated(&self, t: TransferInfo) {
        let _ = self.0.send_blocking(Ev::Transfer(t));
    }
    fn clipboard_received(&self, e: ClipEntry, apply: bool) {
        let _ = self.0.send_blocking(Ev::Clip(e, apply));
    }
    fn link_changed(&self, d: String, c: bool, detail: String) {
        let _ = self.0.send_blocking(Ev::Link(d, c, detail));
    }
    fn paired(&self, p: Pairing) {
        let _ = self.0.send_blocking(Ev::Paired(p));
    }
    fn file_received(&self, path: String, from: String) {
        let _ = self.0.send_blocking(Ev::FileReceived(path, from));
    }
    fn log(&self, level: String, message: String) {
        let _ = self.0.send_blocking(Ev::Log(level, message));
    }
}

/// Shared UI state. Lives on the GTK main thread.
pub struct App {
    pub core: Arc<DroidDeck>,
    pub tx: async_channel::Sender<Ev>,
    pub devices: RefCell<Vec<DeviceInfo>>,
    pub selected: RefCell<Option<String>>,
    pub window: RefCell<Option<adw::ApplicationWindow>>,
    pub toasts: RefCell<Option<adw::ToastOverlay>>,
    pub gapp: adw::Application,
    pub pages: RefCell<Option<pages::Pages>>,
    /// Desktop clipboard text DroidDeck last saw or set; a focus check only
    /// reports a change from this, so focusing the window doesn't re-send it.
    pub last_clip_seen: RefCell<String>,
    /// A phone clip that couldn't be set while the window was in the background.
    pub pending_clip: RefCell<Option<String>>,
    /// The GNOME Shell clipboard extension said it's on (CB5).
    pub clip_relay: std::cell::Cell<bool>,
    pub battery_label: RefCell<Option<gtk::Label>>,
    /// Called when the selected phone changes (F17): pages clear lists loaded for another phone.
    pub device_hooks: RefCell<Vec<Rc<dyn Fn(&Rc<App>)>>>,
    /// The phone the hooks last saw.
    last_serial: RefCell<Option<String>>,
    /// Device picker in the sidebar (F25): the drop-down and its (serial, name) items.
    picker: RefCell<Option<gtk::DropDown>>,
    picker_items: RefCell<Vec<(String, String)>>,
    picker_busy: std::cell::Cell<bool>,
    /// Last core error shown, and when, so a repeating error isn't a toast storm (F24).
    last_log: RefCell<(String, i64)>,
    /// The "still running in the background" notice was shown this session (F25).
    bg_hint_shown: std::cell::Cell<bool>,
}

impl App {
    pub fn selected_device(&self) -> Option<DeviceInfo> {
        let devs = self.devices.borrow();
        if let Some(s) = self.selected.borrow().as_ref() {
            if let Some(d) = devs.iter().find(|d| &d.serial == s) {
                return Some(d.clone());
            }
        }
        devs.iter().find(|d| d.state == droiddeck_core::device::DeviceState::Device).cloned()
    }

    pub fn serial(&self) -> Option<String> {
        self.selected_device().map(|d| d.serial)
    }

    /// A toast in the window, or a system notification while the window isn't
    /// showing (hotkeys, `droiddeck --send` and the Files "Send to phone"; F2).
    pub fn toast(&self, msg: &str) {
        let visible = self.window.borrow().as_ref().map(|w| w.is_visible()).unwrap_or(false);
        if !visible {
            let n = gio::Notification::new("DroidDeck");
            n.set_body(Some(msg));
            self.gapp.send_notification(Some("droiddeck-message"), &n);
            return;
        }
        if let Some(t) = self.toasts.borrow().as_ref() {
            let toast = adw::Toast::new(msg);
            toast.set_timeout(4);
            t.add_toast(toast);
        }
    }

    /// Run `then` with a phone. Right after DroidDeck starts (`droiddeck --send`,
    /// Nautilus "Send to phone") phones take a moment to appear: wait (DV4).
    pub fn with_phone(self: &Rc<Self>, then: impl FnOnce(&Rc<App>, String) + 'static) {
        if let Some(s) = self.serial() {
            then(self, s);
            return;
        }
        self.run(&tr("tab.devices"), |c| Ok(c.wait_for_phone(8)), move |me, s| match s {
            Some(s) => then(me, s),
            None => me.toast(&tr("hint.no_devices")),
        });
    }

    /// Run blocking core work on a thread; deliver the result on the main loop.
    pub fn run<T: Send + 'static>(self: &Rc<Self>, what: &str, work: impl FnOnce(&DroidDeck) -> Result<T, CoreError> + Send + 'static, done: impl FnOnce(&Rc<App>, T) + 'static) {
        let core = self.core.clone();
        let (tx, rx) = async_channel::bounded::<Result<T, CoreError>>(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(work(&core));
        });
        let me = self.clone();
        let what = what.to_string();
        glib::spawn_future_local(async move {
            if let Ok(r) = rx.recv().await {
                match r {
                    Ok(v) => done(&me, v),
                    Err(e) => me.toast(&format!("{what}: {e}")),
                }
            }
        });
    }

    pub fn clipboard(&self) -> Option<gtk::gdk::Clipboard> {
        gtk::gdk::Display::default().map(|d| d.clipboard())
    }

    /// Send the desktop clipboard to the phone.
    pub fn push_clipboard(self: &Rc<Self>) {
        let Some(cb) = self.clipboard() else { return };
        let me = self.clone();
        cb.read_text_async(gio::Cancellable::NONE, move |r| {
            let Ok(Some(text)) = r else {
                me.toast(&tr("msg.clip_no_text"));
                return;
            };
            let serial = me.serial().unwrap_or_default();
            let text = text.to_string();
            me.run(&tr("action.clip_push"), move |c| c.push_clipboard(serial, text), |me, _| me.toast(&tr("msg.sent")));
        });
    }

    pub fn pull_clipboard(self: &Rc<Self>) {
        let serial = self.serial().unwrap_or_default();
        self.run(&tr("action.clip_pull"), move |c| c.pull_clipboard(serial), |_, _| {});
    }

    /// GNOME on Wayland doesn't let background apps watch the clipboard. With
    /// the DroidDeck GNOME extension on, the shell reports each copy
    /// (`desktop-clip` action); without it we check whenever the window gains
    /// focus, and set a phone clip that arrived in the background.
    pub fn sync_clipboard_on_focus(self: &Rc<Self>) {
        let Some(cb) = self.clipboard() else { return };
        if let Some(t) = self.pending_clip.borrow_mut().take() {
            *self.last_clip_seen.borrow_mut() = t.clone();
            cb.set_text(&t);
            return;
        }
        let me = self.clone();
        cb.read_text_async(gio::Cancellable::NONE, move |r| {
            if let Ok(Some(t)) = r {
                me.desktop_clip(t.to_string());
            }
        });
    }

    /// The desktop clipboard holds `t`: sync it if it changed.
    pub fn desktop_clip(self: &Rc<Self>, t: String) {
        if t.is_empty() || *self.last_clip_seen.borrow() == t {
            return;
        }
        *self.last_clip_seen.borrow_mut() = t.clone();
        let core = self.core.clone();
        std::thread::spawn(move || core.desktop_clipboard_changed(t));
    }

    /// Put a phone clip on the desktop clipboard.
    pub fn set_desktop_clip(self: &Rc<Self>, text: &str) {
        *self.last_clip_seen.borrow_mut() = text.to_string();
        // For the GNOME extension, which may set the clipboard in the background.
        if let Some(conn) = self.gapp.dbus_connection() {
            let _ = conn.emit_signal(None, "/za/co/hbit/droiddeck", "za.co.hbit.droiddeck.Clipboard", "PhoneClip", Some(&(text,).to_variant()));
        }
        let active = self.window.borrow().as_ref().map(|w| w.is_active()).unwrap_or(false);
        if let Some(cb) = self.clipboard() {
            cb.set_text(text);
        }
        if !active && !self.clip_relay.get() {
            // Wayland may ignore a set from the background: set it again on focus.
            *self.pending_clip.borrow_mut() = Some(text.to_string());
        }
    }

    pub fn send_files(self: &Rc<Self>, paths: Vec<String>) {
        self.with_phone(move |me, serial| {
            let n = paths.len();
            me.run(&tr("action.send_file"), move |c| c.send_to_phone(serial, paths), move |me, _| me.toast(&format!("{} ({n})", tr("msg.sent"))));
        });
    }

    pub fn pick_and_send(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title(tr("action.send_file")).build();
        let me = self.clone();
        let win = self.window.borrow().clone();
        dialog.open_multiple(win.as_ref(), gio::Cancellable::NONE, move |r| {
            if let Ok(files) = r {
                let paths: Vec<String> = (0..files.n_items())
                    .filter_map(|i| files.item(i).and_then(|o| o.downcast::<gio::File>().ok()).and_then(|f| f.path()))
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                me.send_files(paths);
            }
        });
    }

    pub fn install_apk(self: &Rc<Self>, path: String) {
        self.with_phone(move |me, serial| {
            me.toast(&format!("{} {}…", tr("msg.installing_text"), file_name(&path)));
            me.run(&tr("action.install_apk"), move |c| c.install_apk(serial, path), |me, _| me.toast(&tr("msg.installed")));
        });
    }

    /// Mount the phone over WebDAV with GVfs and open it in Nautilus.
    pub fn open_in_files(self: &Rc<Self>) {
        let Some(serial) = self.serial() else {
            self.toast(&tr("hint.no_devices"));
            return;
        };
        self.run(&tr("action.open_files"), move |c| c.mount(serial), |me, info| {
            // FUSE gives a folder path, GVfs WebDAV a dav:// URI (F3).
            let uri = if info.mount_point.starts_with('/') { gio::File::for_path(&info.mount_point).uri().to_string() } else { info.mount_point.clone() };
            let me = me.clone();
            gio::AppInfo::launch_default_for_uri_async(&uri, gio::AppLaunchContext::NONE, gio::Cancellable::NONE, move |r| match r {
                Ok(()) => me.toast(&format!("{} {}", tr("msg.mounted_at"), info.mount_point)),
                Err(e) => me.toast(&format!("{}: {e}", tr("msg.open_failed"))),
            });
        });
    }

    /// "Open with DroidDeck" and drops with APKs: show the window and ask first (F4).
    pub fn confirm_open(self: &Rc<Self>, files: Vec<String>) {
        if files.is_empty() {
            return;
        }
        self.gapp.activate();
        let (apks, others): (Vec<String>, Vec<String>) = files.into_iter().partition(|f| f.to_lowercase().ends_with(".apk"));
        let mut lines: Vec<String> = apks.iter().map(|a| format!("{}: {}", tr("label.will_install"), file_name(a))).collect();
        lines.extend(others.iter().take(8).map(|o| format!("{}: {}", tr("label.will_send"), file_name(o))));
        if others.len() > 8 {
            lines.push(format!("… +{}", others.len() - 8));
        }
        let d = adw::AlertDialog::builder().heading(tr("msg.confirm_open")).body(lines.join("\n")).build();
        d.add_responses(&[("cancel", &tr("action.cancel")), ("go", &tr("action.continue"))]);
        d.set_response_appearance("go", adw::ResponseAppearance::Suggested);
        d.set_default_response(Some("go"));
        let me = self.clone();
        d.connect_response(None, move |_, r| {
            if r != "go" {
                return;
            }
            apks.iter().for_each(|a| me.install_apk(a.clone()));
            if !others.is_empty() {
                me.send_files(others.clone());
            }
        });
        let win = self.window.borrow().clone();
        d.present(win.as_ref());
    }

    /// Select a phone (device list or the sidebar picker).
    pub fn select_device(self: &Rc<Self>, serial: String) {
        *self.selected.borrow_mut() = Some(serial);
        self.device_changed();
    }

    /// The device list or the selection changed: battery line, picker, header
    /// actions (only enabled with a phone, F17), and the pages' hooks.
    pub fn device_changed(self: &Rc<Self>) {
        self.update_battery_label();
        self.update_picker();
        let ready = self.selected_device().map(|d| d.state == droiddeck_core::device::DeviceState::Device).unwrap_or(false);
        for name in ["push-clipboard", "pull-clipboard", "send-file", "open-files"] {
            if let Some(a) = self.gapp.lookup_action(name).and_downcast::<gio::SimpleAction>() {
                a.set_enabled(ready);
            }
        }
        let s = self.serial();
        if *self.last_serial.borrow() != s {
            *self.last_serial.borrow_mut() = s;
            let hooks = self.device_hooks.borrow().clone();
            for h in hooks {
                h(self);
            }
        }
    }

    fn update_picker(&self) {
        let Some(dd) = self.picker.borrow().clone() else { return };
        let items: Vec<(String, String)> = self.devices.borrow().iter().filter(|d| d.state == droiddeck_core::device::DeviceState::Device).map(|d| (d.serial.clone(), d.name.clone())).collect();
        self.picker_busy.set(true);
        if *self.picker_items.borrow() != items {
            let names: Vec<&str> = items.iter().map(|i| i.1.as_str()).collect();
            dd.set_model(Some(&gtk::StringList::new(&names)));
            *self.picker_items.borrow_mut() = items;
        }
        let cur = self.serial();
        let items = self.picker_items.borrow();
        if let Some(i) = items.iter().position(|i| Some(&i.0) == cur.as_ref()) {
            dd.set_selected(i as u32);
        }
        dd.set_visible(items.len() > 1);
        self.picker_busy.set(false);
    }

    /// Unmount phones that went away, after a grace period for route switches (F21).
    fn unmount_gone(self: &Rc<Self>) {
        let gone: Vec<String> = self.core.mounts().into_iter().map(|m| m.device).filter(|d| !self.phone_present(d)).collect();
        if gone.is_empty() {
            return;
        }
        let me = self.clone();
        glib::timeout_add_seconds_local_once(15, move || {
            for d in gone {
                if me.phone_present(&d) {
                    continue;
                }
                let Some(m) = me.core.mounts().into_iter().find(|m| m.device == d) else { continue };
                log::info!("unmounting {d}: the phone went away");
                let core = me.core.clone();
                std::thread::spawn(move || core.unmount(d));
                remove_bookmarks(|p| p == std::path::Path::new(&m.mount_point));
            }
        });
    }

    fn phone_present(&self, serial: &str) -> bool {
        self.devices.borrow().iter().any(|d| d.serial == serial || d.other_routes.iter().any(|r| r == serial))
    }

    /// Stop everything: core, mounts and their Nautilus bookmarks (F9, F21).
    pub fn shutdown(&self) {
        self.core.shutdown();
        remove_bookmarks(|_| true);
    }

    fn update_battery_label(&self) {
        if let Some(l) = self.battery_label.borrow().as_ref() {
            match self.selected_device() {
                Some(d) => l.set_text(&format!("{} {}", d.name, d.battery_percent.map(|b| format!("· {b}%{}", if d.charging { " ⚡" } else { "" })).unwrap_or_default())),
                None => l.set_text(&tr("hint.no_devices")),
            }
        }
    }

    fn handle(self: &Rc<Self>, ev: Ev) {
        match ev {
            Ev::Devices(d) => {
                *self.devices.borrow_mut() = d;
                self.device_changed();
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.devices_changed(self);
                }
                self.unmount_gone();
            }
            Ev::Transfer(t) => {
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.transfer_updated(&t);
                }
                if t.state == droiddeck_core::transfers::TransferState::Failed {
                    self.toast(&format!("{}: {} — {}", tr("msg.transfer_failed_text"), t.name, t.error));
                }
            }
            Ev::Clip(e, apply) => {
                // Text only (D1): image clips are no longer synced (CB10).
                if apply && e.kind == "text" {
                    self.set_desktop_clip(&e.text);
                }
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.reload_clips(self);
                }
            }
            Ev::Link(d, c, detail) => {
                log::info!("link {d}: {c} {detail}");
                // The companion list in Settings follows link changes (F13).
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.refresh_links();
                }
            }
            Ev::Paired(p) => {
                self.toast(&format!("{}: {}", tr("msg.paired"), p.name));
                if let Some(pg) = self.pages.borrow().as_ref() {
                    pg.close_pairing();
                    pg.refresh_links();
                }
            }
            Ev::FileReceived(path, from) => {
                let gn = gio::Notification::new(&format!("{} {from}", tr("msg.received_from_text")));
                gn.set_body(Some(&path));
                self.gapp.send_notification(None, &gn);
                self.toast(&format!("{} {path}", tr("msg.received")));
            }
            Ev::Log(level, msg) => {
                // Warnings stay in the log; an error is shown once a minute at most (F24).
                if level == "ERROR" {
                    let now = glib::real_time() / 1_000_000;
                    let mut last = self.last_log.borrow_mut();
                    if last.0 != msg || now - last.1 > 60 {
                        *last = (msg.clone(), now);
                        drop(last);
                        self.toast(&msg);
                    }
                }
            }
            Ev::Toast(m) => self.toast(&m),
        }
    }
}

fn install_actions(app: &Rc<App>) {
    let g = &app.gapp;
    let simple = |name: &str, f: Box<dyn Fn(&Rc<App>, Option<&glib::Variant>)>, with_param: bool| {
        let a = gio::SimpleAction::new(name, if with_param { Some(glib::VariantTy::STRING) } else { None });
        let me = app.clone();
        a.connect_activate(move |_, v| f(&me, v));
        g.add_action(&a);
    };
    simple("push-clipboard", Box::new(|a, _| a.push_clipboard()), false);
    // Called by the GNOME Shell extension over D-Bus (org.gtk.Actions).
    simple(
        "desktop-clip",
        Box::new(|a, v| {
            if let Some(t) = v.and_then(|v| v.get::<String>()) {
                a.desktop_clip(t);
            }
        }),
        true,
    );
    simple(
        "clip-relay",
        Box::new(|a, v| {
            let on = v.and_then(|v| v.get::<String>()).as_deref() == Some("on");
            a.clip_relay.set(on);
            log::info!("GNOME clipboard extension {}", if on { "on" } else { "off" });
        }),
        true,
    );
    simple("pull-clipboard", Box::new(|a, _| a.pull_clipboard()), false);
    simple("send-file", Box::new(|a, _| a.pick_and_send()), false);
    simple("open-files", Box::new(|a, _| a.open_in_files()), false);
    // The shared About page (AboutKit, synced into linux/aboutkit): menu › About DroidDeck and
    // Settings › About DroidDeck.
    simple(
        "about",
        Box::new(|a, _| {
            let parent = a.window.borrow().clone();
            aboutkit::show_window(parent.as_ref(), &droiddeck_core::ffi::build_version());
        }),
        false,
    );
    let quit = gio::SimpleAction::new("quit", None);
    let me = app.clone();
    quit.connect_activate(move |_, _| {
        me.shutdown();
        me.gapp.quit();
    });
    g.add_action(&quit);
    g.set_accels_for_action("app.quit", &["<Control>q"]);
    g.set_accels_for_action("app.send-file", &["<Control><Shift>s"]);
    g.set_accels_for_action("app.push-clipboard", &["<Control><Alt>c"]);
    g.set_accels_for_action("app.pull-clipboard", &["<Control><Alt>v"]);
}

fn build_window(app: &Rc<App>) {
    let win = adw::ApplicationWindow::builder().application(&app.gapp).title("DroidDeck").default_width(1180).default_height(800).build();
    let toasts = adw::ToastOverlay::new();
    *app.toasts.borrow_mut() = Some(toasts.clone());

    let header = adw::HeaderBar::new();
    let stack = adw::ViewStack::new();
    let title = adw::WindowTitle::new(&tr("tab.devices"), &tr("app.tagline"));
    header.set_title_widget(Some(&title));
    let page_title = title.clone();
    stack.connect_visible_child_notify(move |s| {
        if let Some(child) = s.visible_child() {
            page_title.set_title(s.page(&child).title().as_deref().unwrap_or("DroidDeck"));
        }
    });

    let battery = gtk::Label::new(Some(&tr("hint.no_devices")));
    battery.add_css_class("dim-label");
    *app.battery_label.borrow_mut() = Some(battery.clone());
    battery.set_ellipsize(gtk::pango::EllipsizeMode::End);
    battery.set_max_width_chars(22);

    let menu = gio::Menu::new();
    menu.append(Some(&tr("action.send_file")), Some("app.send-file"));
    menu.append(Some(&tr("action.clip_push")), Some("app.push-clipboard"));
    menu.append(Some(&tr("action.clip_pull")), Some("app.pull-clipboard"));
    menu.append(Some(&tr("action.open_files")), Some("app.open-files"));
    menu.append(Some(&tr("label.about_app")), Some("app.about"));
    menu.append(Some(&tr("action.quit")), Some("app.quit"));
    let menu_btn = gtk::MenuButton::builder().icon_name("open-menu-symbolic").menu_model(&menu).build();
    header.pack_end(&menu_btn);
    for (icon, action, tip) in [
        ("folder-remote-symbolic", "app.open-files", "action.open_files"),
        ("edit-paste-symbolic", "app.pull-clipboard", "action.clip_pull"),
        ("edit-copy-symbolic", "app.push-clipboard", "action.clip_push"),
        ("document-send-symbolic", "app.send-file", "action.send_file"),
    ] {
        let b = gtk::Button::builder().icon_name(icon).action_name(action).tooltip_text(tr(tip)).build();
        header.pack_end(&b);
    }

    let pages = pages::Pages::new(app, &stack);
    *app.pages.borrow_mut() = Some(pages);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    toasts.set_child(Some(&stack));
    view.set_content(Some(&toasts));

    // Persistent, grouped navigation leaves the header free for the current page.
    let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    sidebar.add_css_class("deck-sidebar");
    sidebar.set_size_request(220, -1);
    let sidebar_header = adw::HeaderBar::new();
    sidebar_header.set_show_end_title_buttons(false);
    let brand = adw::WindowTitle::new("DroidDeck", &tr("app.tagline"));
    sidebar_header.set_title_widget(Some(&brand));
    sidebar.append(&sidebar_header);
    header.set_show_start_title_buttons(false);
    let navigation = gtk::ListBox::new();
    navigation.add_css_class("navigation-sidebar");
    navigation.set_margin_start(10);
    navigation.set_margin_end(10);
    let groups: &[(&str, &[&str])] = &[
        ("nav.workspace", &["devices", "files", "photos", "clipboard"]),
        ("nav.phone", &["apps", "contacts"]),
        ("nav.tools", &["mirror", "webcam", "transfers", "sync", "speed"]),
        ("nav.preferences", &["settings"]),
    ];
    for (group, names) in groups {
        let label = gtk::Label::new(Some(&tr(group)));
        label.set_xalign(0.0);
        label.add_css_class("deck-group");
        let heading = gtk::ListBoxRow::new();
        heading.set_selectable(false);
        heading.set_activatable(false);
        heading.set_child(Some(&label));
        navigation.append(&heading);
        for name in *names {
            let Some(child) = stack.child_by_name(name) else { continue };
            let page = stack.page(&child);
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(name);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            content.set_margin_top(9);
            content.set_margin_bottom(9);
            content.set_margin_start(10);
            content.set_margin_end(10);
            let icon = gtk::Image::from_icon_name(page.icon_name().as_deref().unwrap_or("phone-symbolic"));
            content.append(&icon);
            let label = gtk::Label::new(page.title().as_deref());
            label.set_xalign(0.0);
            content.append(&label);
            row.set_child(Some(&content));
            navigation.append(&row);
            if *name == "devices" { navigation.select_row(Some(&row)); }
        }
    }
    let page_stack = stack.clone();
    navigation.connect_row_selected(move |_, row| {
        if let Some(row) = row { page_stack.set_visible_child_name(row.widget_name().as_str()); }
    });
    let nav = navigation.clone();
    stack.connect_visible_child_notify(move |s| {
        let Some(name) = s.visible_child_name() else { return };
        let mut child = nav.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if widget.widget_name() == name {
                if let Ok(row) = widget.downcast::<gtk::ListBoxRow>() {
                    if !row.is_selected() { nav.select_row(Some(&row)); }
                }
                break;
            }
        }
    });
    let nav_scroll = gtk::ScrolledWindow::builder().child(&navigation).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    sidebar.append(&nav_scroll);
    sidebar.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    // Device picker, shown when more than one phone is ready (F25).
    let picker = gtk::DropDown::from_strings(&[]);
    picker.set_tooltip_text(Some(&tr("label.phone_picker")));
    picker.set_margin_top(12);
    picker.set_margin_start(18);
    picker.set_margin_end(18);
    picker.set_visible(false);
    let me = app.clone();
    picker.connect_selected_notify(move |dd| {
        if me.picker_busy.get() {
            return;
        }
        let s = me.picker_items.borrow().get(dd.selected() as usize).map(|i| i.0.clone());
        if let Some(s) = s {
            me.select_device(s);
        }
    });
    sidebar.append(&picker);
    *app.picker.borrow_mut() = Some(picker);
    battery.set_margin_top(18);
    battery.set_margin_bottom(18);
    battery.set_margin_start(18);
    battery.set_margin_end(18);
    sidebar.append(&battery);
    let split = gtk::Paned::new(gtk::Orientation::Horizontal);
    split.set_start_child(Some(&sidebar));
    split.set_end_child(Some(&view));
    split.set_resize_start_child(false);
    split.set_shrink_start_child(false);
    split.set_shrink_end_child(false);
    split.set_position(240);
    win.add_css_class("droiddeck");
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(&gtk::prelude::WidgetExt::display(&win), &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);

    // Drop files anywhere to send them to the phone; APKs are installed after a confirmation (F4).
    let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
    let me = app.clone();
    drop.connect_drop(move |_, value, _, _| {
        if let Ok(list) = value.get::<gtk::gdk::FileList>() {
            let files: Vec<String> = list.files().iter().filter_map(|f| f.path()).map(|p| p.to_string_lossy().into_owned()).collect();
            if files.iter().any(|f| f.to_lowercase().ends_with(".apk")) {
                me.confirm_open(files);
            } else if !files.is_empty() {
                me.send_files(files);
            }
        }
        true
    });
    view.add_controller(drop);

    win.set_content(Some(&split));
    let me = app.clone();
    win.connect_is_active_notify(move |w| {
        if w.is_active() {
            me.sync_clipboard_on_focus();
        }
    });
    // Closing the window keeps DroidDeck running (clipboard, link); quit from the menu.
    // Say so once per session: GNOME has no tray to show it (F25).
    win.set_hide_on_close(true);
    let me = app.clone();
    win.connect_close_request(move |_| {
        if !me.bg_hint_shown.replace(true) {
            let n = gio::Notification::new(&tr("msg.bg_title"));
            n.set_body(Some(&tr("msg.bg_body")));
            n.add_button(&tr("action.quit"), "app.quit");
            me.gapp.send_notification(Some("droiddeck-background"), &n);
        }
        glib::Propagation::Proceed
    });
    *app.window.borrow_mut() = Some(win.clone());
    // The pages' hooks are new: run them for the phone seen so far (e.g. after --background).
    *app.last_serial.borrow_mut() = None;
    app.device_changed();
    win.present();
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

/// Remove DroidDeck's Nautilus bookmarks (folders under ~/DroidDeck) that match (F21).
fn remove_bookmarks(matches: impl Fn(&std::path::Path) -> bool) {
    let file = glib::user_config_dir().join("gtk-3.0").join("bookmarks");
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let base = glib::home_dir().join("DroidDeck");
    let mut changed = false;
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| {
            let uri = l.split(' ').next().unwrap_or("");
            let ours = uri.starts_with("file://") && gio::File::for_uri(uri).path().map(|p| p.starts_with(&base) && p != base && matches(&p)).unwrap_or(false);
            changed |= ours;
            !ours
        })
        .collect();
    if changed {
        let mut out = kept.join("\n");
        out.push('\n');
        if let Err(e) = std::fs::write(&file, out) {
            log::warn!("bookmarks: {e}");
        }
    }
}

/// FUSE mounts left by a DroidDeck that was killed: unmount them before we start (F9).
/// Only the primary instance runs this, so any droiddeck mount is stale.
fn sweep_stale_mounts() {
    let Ok(text) = std::fs::read_to_string("/proc/self/mounts") else { return };
    for line in text.lines() {
        let mut f = line.split(' ');
        let (Some(src), Some(mp), Some(fstype)) = (f.next(), f.next(), f.next()) else { continue };
        if src != "droiddeck" || !fstype.starts_with("fuse") {
            continue;
        }
        let mp = unescape_mount_path(mp);
        log::info!("unmounting a stale DroidDeck mount at {mp}");
        let _ = std::process::Command::new("fusermount3").args(["-u", "-z", &mp]).output();
    }
}

/// /proc/self/mounts writes space, tab, newline and backslash as \ooo.
fn unescape_mount_path(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            let v = (b[i + 1] - b'0') as u32 * 64 + (b[i + 2] - b'0') as u32 * 8 + (b[i + 3] - b'0') as u32;
            out.push(v as u8);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// DroidDeck couldn't start (data folder, adb): say so in a window, not only on stderr (F24).
fn show_start_error(gapp: &adw::Application, err: &str) {
    let page = adw::StatusPage::builder().icon_name("dialog-error-symbolic").title(tr("msg.start_failed")).description(glib::markup_escape_text(err).as_str()).build();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&page));
    let win = adw::ApplicationWindow::builder().application(gapp).title("DroidDeck").default_width(520).default_height(360).content(&tv).build();
    win.present();
}

/// The data folder holds clipboard history and pairings: owner only (F20, the
/// folder part of C18; the core still creates new files with the default mode).
fn restrict_data_dir() {
    use std::os::unix::fs::PermissionsExt;
    let dir = droiddeck_core::db::default_data_dir();
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                let _ = std::fs::set_permissions(e.path(), std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

fn main() -> glib::ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        let found = |r: droiddeck_core::Result<std::path::PathBuf>| match r {
            Ok(p) => p.display().to_string(),
            Err(e) => format!("not found ({e})"),
        };
        println!("droiddeck {}", droiddeck_core::ffi::build_version());
        println!("adb: {}", found(droiddeck_core::adb::server::find_adb()));
        println!("scrcpy-server: {}", found(droiddeck_core::mirror::find_server()));
        return glib::ExitCode::SUCCESS;
    }
    droiddeck_core::i18n::set_lang(droiddeck_core::i18n::detect_from_env());
    let gapp = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE | gio::ApplicationFlags::HANDLES_OPEN).build();
    let state: Rc<RefCell<Option<Rc<App>>>> = Rc::new(RefCell::new(None));

    let start_error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));

    let (st, se) = (state.clone(), start_error.clone());
    gapp.connect_startup(move |gapp| {
        sweep_stale_mounts();
        let (tx, rx) = async_channel::unbounded::<Ev>();
        let core = match DroidDeck::new(None, Arc::new(Listener(tx.clone()))) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("DroidDeck failed to start: {e}");
                *se.borrow_mut() = Some(e.to_string());
                return;
            }
        };
        // Language "System" is stored empty, which the core reads as English (F14).
        if core.get_setting("language".into()).map(|l| l.is_empty()).unwrap_or(true) {
            droiddeck_core::i18n::set_lang(droiddeck_core::i18n::detect_from_env());
        }
        restrict_data_dir();
        let app = Rc::new(App {
            core: core.clone(),
            tx: tx.clone(),
            devices: RefCell::new(vec![]),
            selected: RefCell::new(None),
            window: RefCell::new(None),
            toasts: RefCell::new(None),
            gapp: gapp.clone(),
            pages: RefCell::new(None),
            last_clip_seen: RefCell::new(String::new()),
            pending_clip: RefCell::new(None),
            clip_relay: std::cell::Cell::new(false),
            battery_label: RefCell::new(None),
            device_hooks: RefCell::new(vec![]),
            last_serial: RefCell::new(None),
            picker: RefCell::new(None),
            picker_items: RefCell::new(vec![]),
            picker_busy: std::cell::Cell::new(false),
            last_log: RefCell::new((String::new(), 0)),
            bg_hint_shown: std::cell::Cell::new(false),
        });
        install_actions(&app);
        let me = app.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                me.handle(ev);
            }
        });
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            if let Err(e) = core.start() {
                let _ = tx2.send_blocking(Ev::Toast(format!("adb: {e}")));
            }
        });
        // Logout, kill or Ctrl+C: unmount and stop adb like Quit does (F9).
        for sig in [1, 2, 15] {
            let (me, g) = (app.clone(), gapp.clone());
            glib::unix_signal_add_local(sig, move || {
                log::info!("signal {sig}: quitting");
                me.shutdown();
                g.quit();
                glib::ControlFlow::Break
            });
        }
        // Keep running without a window (clipboard, link).
        let hold = gapp.hold();
        std::mem::forget(hold);
        *st.borrow_mut() = Some(app);
    });

    let (st, se) = (state.clone(), start_error.clone());
    gapp.connect_activate(move |gapp| {
        if let Some(e) = se.borrow().as_ref() {
            show_start_error(gapp, e);
            return;
        }
        if let Some(app) = st.borrow().as_ref() {
            match app.window.borrow().as_ref() {
                Some(w) => {
                    w.present();
                    return;
                }
                None => {}
            }
            build_window(app);
        }
    });

    let (st, se) = (state.clone(), start_error.clone());
    gapp.connect_command_line(move |gapp, cmd| {
        let args: Vec<String> = cmd.arguments().iter().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
        let Some(app) = st.borrow().clone() else {
            if let Some(e) = se.borrow().as_ref() {
                show_start_error(gapp, e);
            }
            return 1.into();
        };
        match args.first().map(String::as_str) {
            Some("--push-clipboard") => app.push_clipboard(),
            Some("--pull-clipboard") => app.pull_clipboard(),
            Some("--send") => {
                let files: Vec<String> = args[1..].iter().map(|f| cmd.create_file_for_arg(f).path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone())).collect();
                app.send_files(files);
            }
            Some("--install") => {
                if let Some(f) = args.get(1) {
                    let p = cmd.create_file_for_arg(f).path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone());
                    app.install_apk(p);
                }
            }
            Some("--quit") => gapp.activate_action("quit", None),
            // Start at login: run in the background without opening the window (DV19).
            Some("--background") => {}
            Some(other) if !other.starts_with("--") => {
                // Files passed by the file manager ("Open with DroidDeck"): show the window and ask (F4).
                let files: Vec<String> = args.iter().map(|f| cmd.create_file_for_arg(f).path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone())).collect();
                app.confirm_open(files);
            }
            _ => gapp.activate(),
        }
        0.into()
    });

    let st = state.clone();
    gapp.connect_shutdown(move |_| {
        if let Some(app) = st.borrow().as_ref() {
            app.shutdown();
        }
    });

    gapp.run()
}
