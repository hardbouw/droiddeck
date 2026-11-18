//! Screen mirroring on Fedora: scrcpy-server H.264 → GStreamer
//! (appsrc ! h264parse ! avdec_h264 ! videoconvert ! gtk4paintablesink) in a Gtk.Picture,
//! with mouse/keyboard sent back as scrcpy control messages.
//! Needs: gstreamer1-plugins-good, gstreamer1-plugin-libav (or openh264), gstreamer1-plugin-gtk4.

use crate::App;
use adw::prelude::*;
use droiddeck_core::i18n::tr;
use droiddeck_core::mirror::{mirror_preset, MirrorQuality, MirrorSession, MirrorSink};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Raw H.264 recording (Annex-B), started on a keyframe.
#[derive(Default)]
pub(crate) struct Recorder {
    pub(crate) file: Option<std::fs::File>,
    pub(crate) started: bool,
    pub(crate) last_config: Vec<u8>,
}

pub(crate) struct Sink {
    pub(crate) record: Option<Arc<Mutex<Recorder>>>,
    pub(crate) appsrc: gst_app::AppSrc,
    pub(crate) size: Arc<Mutex<(u32, u32)>>,
    pub(crate) status: async_channel::Sender<String>,
}

impl MirrorSink for Sink {
    fn on_started(&self, device_name: String, _codec_id: u32) {
        let _ = self.status.send_blocking(format!("Connected to {device_name}"));
    }
    fn on_session(&self, width: u32, height: u32) {
        *self.size.lock().unwrap() = (width, height);
        let _ = self.status.send_blocking(format!("{width}×{height}"));
    }
    fn on_packet(&self, data: Vec<u8>, pts_us: u64, config: bool, key_frame: bool) {
        if let Some(rec) = &self.record {
            use std::io::Write;
            let mut r = rec.lock().unwrap();
            if config {
                r.last_config = data.clone();
            }
            if r.file.is_some() {
                if !r.started && key_frame && !config {
                    let cfg = r.last_config.clone();
                    if let Some(f) = r.file.as_mut() {
                        let _ = f.write_all(&cfg);
                    }
                    r.started = true;
                }
                if r.started {
                    if let Some(f) = r.file.as_mut() {
                        let _ = f.write_all(&data);
                    }
                }
            }
        }
        let mut buf = gst::Buffer::from_mut_slice(data);
        if !config {
            if let Some(b) = buf.get_mut() {
                b.set_pts(gst::ClockTime::from_useconds(pts_us));
            }
        }
        let _ = self.appsrc.push_buffer(buf);
    }
    fn on_stopped(&self, reason: String) {
        let _ = self.appsrc.end_of_stream();
        let _ = self.status.send_blocking(format!("Stopped: {reason}"));
    }
}

struct State {
    session: Option<Arc<MirrorSession>>,
    pipeline: Option<gst::Pipeline>,
    size: Arc<Mutex<(u32, u32)>>,
}

pub fn mirror_page(app: &Rc<App>) -> gtk::Widget {
    mirror_view(app, None)
}

/// Mirror view. With `only_app` = (package, name) it opens that app on its own
/// virtual display (separate window, only that app is shown and controlled)
/// and starts immediately.
pub fn mirror_view(app: &Rc<App>, only_app: Option<(String, String)>) -> gtk::Widget {
    let _ = gst::init();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar.set_margin_start(8);
    bar.set_margin_top(8);
    let start = gtk::Button::with_label(&tr("action.mirror"));
    start.add_css_class("suggested-action");
    let stop = gtk::Button::with_label("Stop");
    let status = gtk::Label::new(Some("adb: scrcpy-server · Wi-Fi only: approve screen capture on the phone"));
    status.set_hexpand(true);
    status.set_xalign(0.0);
    bar.append(&start);
    let quality = gtk::DropDown::from_strings(&["Fast", "Balanced", "Sharp"]);
    quality.set_tooltip_text(Some("Fast suits Wi-Fi and Tailscale; Sharp suits USB"));
    // Slow links start on Fast.
    let usb = app.selected_device().map(|d| d.transport == droiddeck_core::device::Transport::Usb).unwrap_or(false);
    quality.set_selected(if usb { 1 } else { 0 });
    bar.append(&quality);
    bar.append(&stop);
    let state = Rc::new(RefCell::new(State { session: None, pipeline: None, size: Arc::new(Mutex::new((0, 0))) }));
    for (label, key) in [("◀", "back"), ("●", "home"), ("▢", "app_switch"), ("🔉", "volume_down"), ("🔊", "volume_up"), ("⏻", "power")] {
        let b = gtk::Button::with_label(label);
        let st = state.clone();
        b.connect_clicked(move |_| {
            if let Some(s) = st.borrow().session.clone() {
                let _ = s.press(key.to_string());
            }
        });
        bar.append(&b);
    }
    bar.append(&status);
    root.append(&bar);

    let picture = gtk::Picture::new();
    picture.set_vexpand(true);
    picture.set_hexpand(true);
    picture.set_can_focus(true);
    picture.set_focusable(true);
    root.append(&picture);

    let (stx, srx) = async_channel::unbounded::<String>();
    let sl = status.clone();
    glib::spawn_future_local(async move {
        while let Ok(s) = srx.recv().await {
            sl.set_text(&s);
        }
    });

    // Start
    let (me, st, pic) = (app.clone(), state.clone(), picture.clone());
    let fixed_serial = if only_app.is_some() { app.serial() } else { None };
    let only = only_app.clone();
    let quality_dd = quality.clone();
    start.connect_clicked(move |_| {
        let Some(serial) = fixed_serial.clone().or_else(|| me.serial()) else { return };
        if st.borrow().session.is_some() {
            return;
        }
        let pipeline = match gst::parse::launch("appsrc name=src is-live=true format=time do-timestamp=false ! h264parse ! decodebin ! videoconvert ! gtk4paintablesink name=sink") {
            Ok(p) => p.downcast::<gst::Pipeline>().unwrap(),
            Err(e) => {
                me.toast(&format!("GStreamer: {e} (install gstreamer1-plugin-gtk4 and gstreamer1-plugin-libav)"));
                return;
            }
        };
        let appsrc = pipeline.by_name("src").unwrap().downcast::<gst_app::AppSrc>().unwrap();
        appsrc.set_caps(Some(&gst::Caps::builder("video/x-h264").field("stream-format", "byte-stream").field("alignment", "au").build()));
        let sink = pipeline.by_name("sink").unwrap();
        let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
        pic.set_paintable(Some(&paintable));
        let _ = pipeline.set_state(gst::State::Playing);
        let size = st.borrow().size.clone();
        let sink_impl = Arc::new(Sink { record: None, appsrc, size, status: stx.clone() });
        let q = match quality_dd.selected() {
            0 => MirrorQuality::Fast,
            2 => MirrorQuality::Sharp,
            _ => MirrorQuality::Balanced,
        };
        let opts = mirror_preset(q);
        let only = only.clone();
        let core = me.core.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = match only {
                Some((pkg, _)) => core.open_app(serial, pkg, q, sink_impl),
                None => core.start_mirror(serial, opts, sink_impl),
            };
            let _ = tx.send_blocking(r);
        });
        let (st2, me2, pic2) = (st.clone(), me.clone(), pic.clone());
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(s)) => {
                    st2.borrow_mut().session = Some(s);
                    st2.borrow_mut().pipeline = Some(pipeline);
                    pic2.grab_focus();
                }
                Ok(Err(e)) => {
                    let _ = pipeline.set_state(gst::State::Null);
                    me2.toast(&format!("Mirror: {e}"));
                }
                Err(_) => {}
            }
        });
    });

    let st = state.clone();
    stop.connect_clicked(move |_| stop_mirror(&st));

    // Map widget coordinates to video pixels (Gtk.Picture letterboxes with contain).
    let map = {
        let st = state.clone();
        let pic = picture.clone();
        move |x: f64, y: f64| -> Option<(i32, i32)> {
            let (vw, vh) = *st.borrow().size.lock().unwrap();
            if vw == 0 || vh == 0 {
                return None;
            }
            let (w, h) = (pic.width() as f64, pic.height() as f64);
            let scale = (w / vw as f64).min(h / vh as f64);
            let (ox, oy) = ((w - vw as f64 * scale) / 2.0, (h - vh as f64 * scale) / 2.0);
            let (px, py) = ((x - ox) / scale, (y - oy) / scale);
            if px < 0.0 || py < 0.0 || px > vw as f64 || py > vh as f64 {
                return None;
            }
            Some((px as i32, py as i32))
        }
    };

    let drag = gtk::GestureDrag::new();
    let (st, m) = (state.clone(), map.clone());
    let start_pt = Rc::new(RefCell::new((0.0, 0.0)));
    let sp = start_pt.clone();
    drag.connect_drag_begin(move |_, x, y| {
        *sp.borrow_mut() = (x, y);
        if let (Some(s), Some((vx, vy))) = (st.borrow().session.clone(), m(x, y)) {
            let _ = s.touch(0, vx, vy, 1);
        }
    });
    let (st, m, sp) = (state.clone(), map.clone(), start_pt.clone());
    drag.connect_drag_update(move |_, dx, dy| {
        let (x0, y0) = *sp.borrow();
        if let (Some(s), Some((vx, vy))) = (st.borrow().session.clone(), m(x0 + dx, y0 + dy)) {
            let _ = s.touch(2, vx, vy, 1);
        }
    });
    let (st, m, sp) = (state.clone(), map.clone(), start_pt.clone());
    drag.connect_drag_end(move |_, dx, dy| {
        let (x0, y0) = *sp.borrow();
        if let (Some(s), Some((vx, vy))) = (st.borrow().session.clone(), m(x0 + dx, y0 + dy)) {
            let _ = s.touch(1, vx, vy, 0);
        }
    });
    picture.add_controller(drag);

    let right = gtk::GestureClick::builder().button(3).build();
    let st = state.clone();
    right.connect_pressed(move |_, _, _, _| {
        if let Some(s) = st.borrow().session.clone() {
            let _ = s.press("back".into());
        }
    });
    picture.add_controller(right);

    let motion_pos = Rc::new(RefCell::new((0.0, 0.0)));
    let motion = gtk::EventControllerMotion::new();
    let mp = motion_pos.clone();
    motion.connect_motion(move |_, x, y| *mp.borrow_mut() = (x, y));
    picture.add_controller(motion);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let (st, m, mp) = (state.clone(), map.clone(), motion_pos.clone());
    scroll.connect_scroll(move |_, dx, dy| {
        let (x, y) = *mp.borrow();
        if let (Some(s), Some((vx, vy))) = (st.borrow().session.clone(), m(x, y)) {
            let _ = s.scroll(vx, vy, -dx as f32, -dy as f32);
        }
        glib::Propagation::Stop
    });
    picture.add_controller(scroll);

    let keys = gtk::EventControllerKey::new();
    let st = state.clone();
    keys.connect_key_pressed(move |_, key, _, mods| {
        let Some(s) = st.borrow().session.clone() else { return glib::Propagation::Proceed };
        use gtk::gdk::Key;
        let named = match key {
            Key::Return | Key::KP_Enter => Some("enter"),
            Key::BackSpace => Some("backspace"),
            Key::Delete => Some("delete"),
            Key::Escape => Some("escape"),
            Key::Tab => Some("tab"),
            Key::Left => Some("left"),
            Key::Right => Some("right"),
            Key::Up => Some("up"),
            Key::Down => Some("down"),
            Key::Home => Some("move_home"),
            Key::End => Some("move_end"),
            Key::Page_Up => Some("page_up"),
            Key::Page_Down => Some("page_down"),
            _ => None,
        };
        if let Some(n) = named {
            let _ = s.press(n.into());
            return glib::Propagation::Stop;
        }
        if mods.contains(gtk::gdk::ModifierType::CONTROL_MASK) {
            if key == Key::v {
                if let Some(cb) = gtk::gdk::Display::default().map(|d| d.clipboard()) {
                    let s2 = s.clone();
                    cb.read_text_async(gio::Cancellable::NONE, move |r| {
                        if let Ok(Some(t)) = r {
                            let _ = s2.paste(t.to_string(), true);
                        }
                    });
                }
                return glib::Propagation::Stop;
            }
            return glib::Propagation::Proceed;
        }
        if let Some(c) = key.to_unicode() {
            if !c.is_control() {
                let _ = s.text(c.to_string());
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    picture.add_controller(keys);
    // Restart with the new preset when quality changes during a session.
    let (st, st_btn) = (state.clone(), start.clone());
    quality.connect_selected_notify(move |_| {
        if st.borrow().session.is_some() {
            stop_mirror(&st);
            st_btn.emit_clicked();
        }
    });
    // Stop when the view goes away (window closed).
    let st = state.clone();
    root.connect_unrealize(move |_| stop_mirror(&st));
    if only_app.is_some() {
        start.set_visible(false);
        let b = start.clone();
        glib::idle_add_local_once(move || b.emit_clicked());
    }
    root.upcast()
}

/// Open one phone app in its own window.
pub fn open_app_window(app: &Rc<App>, package: &str, name: &str) {
    let view = mirror_view(app, Some((package.to_string(), name.to_string())));
    let header = adw::HeaderBar::new();
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&view));
    let win = adw::Window::builder().title(name).default_width(440).default_height(860).content(&tv).build();
    if let Some(w) = app.window.borrow().as_ref() {
        win.set_transient_for(Some(w));
    }
    win.present();
}

fn stop_mirror(st: &Rc<RefCell<State>>) {
    let mut s = st.borrow_mut();
    if let Some(sess) = s.session.take() {
        sess.stop();
    }
    if let Some(p) = s.pipeline.take() {
        let _ = p.set_state(gst::State::Null);
    }
}
