//! Screen mirroring on Fedora: scrcpy-server H.264 → GStreamer
//! (appsrc ! h264parse ! avdec_h264 ! videoconvert ! gtk4paintablesink) in a Gtk.Picture.
//! View only: no taps, keys or scrolling go to the phone (Hardus's decision D4).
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

/// Mirror page (view only).
pub fn mirror_page(app: &Rc<App>) -> gtk::Widget {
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
    bar.append(&status);
    root.append(&bar);

    let picture = gtk::Picture::new();
    picture.set_vexpand(true);
    picture.set_hexpand(true);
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
    let quality_dd = quality.clone();
    start.connect_clicked(move |_| {
        let Some(serial) = me.serial() else { return };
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
        let core = me.core.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = core.start_mirror(serial, opts, sink_impl);
            let _ = tx.send_blocking(r);
        });
        let (st2, me2) = (st.clone(), me.clone());
        glib::spawn_future_local(async move {
            match rx.recv().await {
                Ok(Ok(s)) => {
                    st2.borrow_mut().session = Some(s);
                    st2.borrow_mut().pipeline = Some(pipeline);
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
    root.upcast()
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
