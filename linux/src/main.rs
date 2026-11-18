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
use droiddeck_core::ffi::{CallInfo, CallState, MediaInfo, PhoneNotification};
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
    Clip(ClipEntry),
    Notification(PhoneNotification),
    NotificationRemoved(String, String),
    Call(CallInfo),
    Media(MediaInfo),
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
    fn clipboard_received(&self, e: ClipEntry) {
        let _ = self.0.send_blocking(Ev::Clip(e));
    }
    fn notification_posted(&self, n: PhoneNotification) {
        let _ = self.0.send_blocking(Ev::Notification(n));
    }
    fn notification_removed(&self, d: String, k: String) {
        let _ = self.0.send_blocking(Ev::NotificationRemoved(d, k));
    }
    fn call_event(&self, c: CallInfo) {
        let _ = self.0.send_blocking(Ev::Call(c));
    }
    fn media_changed(&self, m: MediaInfo) {
        let _ = self.0.send_blocking(Ev::Media(m));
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
    pub last_clip_set: RefCell<String>,
    pub battery_label: RefCell<Option<gtk::Label>>,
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

    pub fn toast(&self, msg: &str) {
        if let Some(t) = self.toasts.borrow().as_ref() {
            let toast = adw::Toast::new(msg);
            toast.set_timeout(4);
            t.add_toast(toast);
        }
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
                me.toast("Clipboard has no text");
                return;
            };
            let serial = me.serial().unwrap_or_default();
            let text = text.to_string();
            me.run("Push clipboard", move |c| c.push_clipboard(serial, text), |me, _| me.toast(&tr("msg.sent")));
        });
    }

    pub fn pull_clipboard(self: &Rc<Self>) {
        let serial = self.serial().unwrap_or_default();
        self.run("Pull clipboard", move |c| c.pull_clipboard(serial), |_, _| {});
    }

    /// GNOME on Wayland doesn't let background apps watch the clipboard, so we
    /// check it whenever the window gains focus (plus the hotkey commands).
    pub fn sync_clipboard_on_focus(self: &Rc<Self>) {
        let Some(cb) = self.clipboard() else { return };
        let me = self.clone();
        cb.read_text_async(gio::Cancellable::NONE, move |r| {
            if let Ok(Some(t)) = r {
                let t = t.to_string();
                if *me.last_clip_set.borrow() != t {
                    let core = me.core.clone();
                    std::thread::spawn(move || core.desktop_clipboard_changed(t));
                }
            }
        });
    }

    pub fn send_files(self: &Rc<Self>, paths: Vec<String>) {
        let Some(serial) = self.serial() else {
            self.toast(&tr("hint.no_devices"));
            return;
        };
        let n = paths.len();
        self.run("Send to phone", move |c| c.send_to_phone(serial, paths), move |me, _| me.toast(&format!("{} ({n})", tr("msg.sent"))));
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
        let Some(serial) = self.serial() else {
            self.toast(&tr("hint.no_devices"));
            return;
        };
        self.toast(&format!("Installing {}…", std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
        self.run("Install", move |c| c.install_apk(serial, path), |me, _| me.toast(&tr("msg.installed")));
    }

    /// Mount the phone over WebDAV with GVfs and open it in Nautilus.
    pub fn open_in_files(self: &Rc<Self>) {
        let Some(serial) = self.serial() else {
            self.toast(&tr("hint.no_devices"));
            return;
        };
        self.run("Mount", move |c| c.mount(serial), |me, info| {
            let _ = gio::AppInfo::launch_default_for_uri(&info.mount_point, gio::AppLaunchContext::NONE);
            me.toast(&format!("Mounted at {}", info.mount_point));
        });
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
                self.update_battery_label();
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.devices_changed(self);
                }
            }
            Ev::Transfer(t) => {
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.transfer_updated(&t);
                }
                if t.state == droiddeck_core::transfers::TransferState::Failed {
                    self.toast(&format!("Transfer failed: {} — {}", t.name, t.error));
                }
            }
            Ev::Clip(e) => {
                if self.core.clip_auto_sync() && e.kind == "text" {
                    *self.last_clip_set.borrow_mut() = e.text.clone();
                    if let Some(cb) = self.clipboard() {
                        cb.set_text(&e.text);
                    }
                } else if e.kind == "image" {
                    if let (Some(cb), Ok(tex)) = (self.clipboard(), gtk::gdk::Texture::from_filename(&e.image_path)) {
                        cb.set_texture(&tex);
                    }
                }
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.reload_clips(self);
                }
            }
            Ev::Notification(n) => {
                if !n.ongoing {
                    let gn = gio::Notification::new(if n.title.is_empty() { &n.app_name } else { &n.title });
                    gn.set_body(Some(&format!("{}{}", n.text, if n.title.is_empty() { String::new() } else { format!("\n— {} · {}", n.app_name, n.device_name) })));
                    let target = format!("{}\u{1f}{}", n.device, n.key).to_variant();
                    gn.set_default_action_and_target_value("app.show-notifications", None);
                    for a in n.actions.iter().filter(|a| !a.is_reply).take(2) {
                        gn.add_button_with_target_value(&a.title, "app.notif-action", Some(&format!("{}\u{1f}{}\u{1f}{}", n.device, n.key, a.index).to_variant()));
                    }
                    if n.actions.iter().any(|a| a.is_reply) {
                        gn.add_button_with_target_value(&tr("action.reply"), "app.show-notifications", None);
                    }
                    gn.add_button_with_target_value(&tr("action.dismiss"), "app.notif-dismiss", Some(&target));
                    self.gapp.send_notification(Some(&format!("n-{}", n.key)), &gn);
                }
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.notification(self, n);
                }
            }
            Ev::NotificationRemoved(d, k) => {
                self.gapp.withdraw_notification(&format!("n-{k}"));
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.notification_removed(&d, &k);
                }
            }
            Ev::Call(c) => {
                if c.state == CallState::Ringing {
                    let gn = gio::Notification::new(if c.caller.is_empty() { "Incoming call" } else { &c.caller });
                    gn.set_body(Some(&c.number));
                    gn.set_priority(gio::NotificationPriority::Urgent);
                    let t = format!("{}\u{1f}{}", c.device, c.key);
                    gn.add_button_with_target_value(&tr("action.answer"), "app.call-answer", Some(&t.to_variant()));
                    gn.add_button_with_target_value(&tr("action.decline"), "app.call-decline", Some(&t.to_variant()));
                    gn.add_button_with_target_value(&tr("action.silence"), "app.call-silence", Some(&t.to_variant()));
                    self.gapp.send_notification(Some("call"), &gn);
                } else if c.state == CallState::Ended {
                    self.gapp.withdraw_notification("call");
                }
            }
            Ev::Media(m) => {
                if let Some(p) = self.pages.borrow().as_ref() {
                    p.media(self, m);
                }
            }
            Ev::Link(d, c, detail) => log::info!("link {d}: {c} {detail}"),
            Ev::Paired(p) => {
                self.toast(&format!("{}: {}", tr("msg.paired"), p.name));
                if let Some(pg) = self.pages.borrow().as_ref() {
                    pg.close_pairing();
                }
            }
            Ev::FileReceived(path, from) => {
                let gn = gio::Notification::new(&format!("Received from {from}"));
                gn.set_body(Some(&path));
                self.gapp.send_notification(None, &gn);
                self.toast(&format!("Received {path}"));
            }
            Ev::Log(level, msg) => {
                if level == "ERROR" || level == "WARN" {
                    self.toast(&msg);
                }
            }
            Ev::Toast(m) => self.toast(&m),
        }
    }
}

fn split_target(v: Option<&glib::Variant>) -> Vec<String> {
    v.and_then(|v| v.get::<String>()).map(|s| s.split('\u{1f}').map(|x| x.to_string()).collect()).unwrap_or_default()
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
    simple("pull-clipboard", Box::new(|a, _| a.pull_clipboard()), false);
    simple("send-file", Box::new(|a, _| a.pick_and_send()), false);
    simple("open-files", Box::new(|a, _| a.open_in_files()), false);
    simple(
        "show-notifications",
        Box::new(|a, _| {
            if let Some(w) = a.window.borrow().as_ref() {
                w.present();
            }
            if let Some(p) = a.pages.borrow().as_ref() {
                p.show("notifications");
            }
        }),
        false,
    );
    simple(
        "notif-action",
        Box::new(|a, v| {
            let p = split_target(v);
            if p.len() == 3 {
                let (d, k, i) = (p[0].clone(), p[1].clone(), p[2].parse().unwrap_or(0));
                a.run("Action", move |c| c.notification_action(d, k, i), |_, _| {});
            }
        }),
        true,
    );
    simple(
        "notif-dismiss",
        Box::new(|a, v| {
            let p = split_target(v);
            if p.len() == 2 {
                let (d, k) = (p[0].clone(), p[1].clone());
                a.run("Dismiss", move |c| c.notification_dismiss(d, k), |_, _| {});
            }
        }),
        true,
    );
    use droiddeck_core::ffi::CallActionKind;
    for (name, kind) in [("call-answer", CallActionKind::Answer), ("call-decline", CallActionKind::Decline), ("call-silence", CallActionKind::Silence)] {
        simple(
            name,
            Box::new(move |a, v| {
                let p = split_target(v);
                if p.len() == 2 {
                    let (d, k) = (p[0].clone(), p[1].clone());
                    a.run("Call", move |c| c.call_action(d, k, kind), |_, _| {});
                }
            }),
            true,
        );
    }
    let quit = gio::SimpleAction::new("quit", None);
    let me = app.clone();
    quit.connect_activate(move |_, _| {
        me.core.shutdown();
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
    let title = adw::WindowTitle::new(&tr("tab.devices"), "Your phone, connected.");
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
    let brand = adw::WindowTitle::new("DroidDeck", "Your phone, connected.");
    sidebar_header.set_title_widget(Some(&brand));
    sidebar.append(&sidebar_header);
    header.set_show_start_title_buttons(false);
    let navigation = gtk::ListBox::new();
    navigation.add_css_class("navigation-sidebar");
    navigation.set_margin_start(10);
    navigation.set_margin_end(10);
    let groups: &[(&str, &[&str])] = &[
        ("Workspace", &["devices", "files", "photos", "clipboard"]),
        ("Phone", &["notifications", "apps", "phone_apps"]),
        ("Tools", &["mirror", "webcam", "transfers", "sync", "speed"]),
        ("Preferences", &["settings"]),
    ];
    for (group, names) in groups {
        let label = gtk::Label::new(Some(group));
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

    // Drop APKs anywhere to install; other files go to the phone.
    let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
    let me = app.clone();
    drop.connect_drop(move |_, value, _, _| {
        if let Ok(list) = value.get::<gtk::gdk::FileList>() {
            let mut others = Vec::new();
            for f in list.files() {
                if let Some(p) = f.path() {
                    let s = p.to_string_lossy().into_owned();
                    if s.to_lowercase().ends_with(".apk") {
                        me.install_apk(s);
                    } else {
                        others.push(s);
                    }
                }
            }
            if !others.is_empty() {
                me.send_files(others);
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
    // Closing the window keeps DroidDeck running (notifications, clipboard); quit from the menu.
    win.set_hide_on_close(true);
    *app.window.borrow_mut() = Some(win.clone());
    win.present();
}

fn main() -> glib::ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        let found = |r: droiddeck_core::Result<std::path::PathBuf>| match r {
            Ok(p) => p.display().to_string(),
            Err(e) => format!("not found ({e})"),
        };
        println!("droiddeck {}", env!("CARGO_PKG_VERSION"));
        println!("adb: {}", found(droiddeck_core::adb::server::find_adb()));
        println!("scrcpy-server: {}", found(droiddeck_core::mirror::find_server()));
        return glib::ExitCode::SUCCESS;
    }
    droiddeck_core::i18n::set_lang(droiddeck_core::i18n::detect_from_env());
    let gapp = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE | gio::ApplicationFlags::HANDLES_OPEN).build();
    let state: Rc<RefCell<Option<Rc<App>>>> = Rc::new(RefCell::new(None));

    let st = state.clone();
    gapp.connect_startup(move |gapp| {
        let (tx, rx) = async_channel::unbounded::<Ev>();
        let core = match DroidDeck::new(None, Arc::new(Listener(tx.clone()))) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("DroidDeck failed to start: {e}");
                std::process::exit(1);
            }
        };
        let app = Rc::new(App {
            core: core.clone(),
            tx: tx.clone(),
            devices: RefCell::new(vec![]),
            selected: RefCell::new(None),
            window: RefCell::new(None),
            toasts: RefCell::new(None),
            gapp: gapp.clone(),
            pages: RefCell::new(None),
            last_clip_set: RefCell::new(String::new()),
            battery_label: RefCell::new(None),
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
        // Keep running without a window (notifications, clipboard).
        let hold = gapp.hold();
        std::mem::forget(hold);
        *st.borrow_mut() = Some(app);
    });

    let st = state.clone();
    gapp.connect_activate(move |_| {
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

    let st = state.clone();
    gapp.connect_command_line(move |gapp, cmd| {
        let args: Vec<String> = cmd.arguments().iter().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
        let Some(app) = st.borrow().clone() else { return 1.into() };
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
            Some(other) if !other.starts_with("--") => {
                // Files passed by the file manager ("Open with DroidDeck").
                let files: Vec<String> = args.iter().map(|f| cmd.create_file_for_arg(f).path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| f.clone())).collect();
                let (apks, others): (Vec<String>, Vec<String>) = files.into_iter().partition(|f| f.to_lowercase().ends_with(".apk"));
                apks.into_iter().for_each(|a| app.install_apk(a));
                if !others.is_empty() {
                    app.send_files(others);
                }
            }
            _ => gapp.activate(),
        }
        0.into()
    });

    let st = state.clone();
    gapp.connect_shutdown(move |_| {
        if let Some(app) = st.borrow().as_ref() {
            app.core.shutdown();
        }
    });
    gapp.run()
}
