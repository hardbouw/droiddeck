//! Screen mirroring on Fedora: scrcpy-server H.264 → GStreamer
//! (appsrc ! h264parse ! decodebin ! videoconvert ! gtk4paintablesink) in a Gtk.Picture.
//! View only: no taps, keys or scrolling go to the phone (Hardus's decision D4).
//! Needs: gstreamer1-plugins-bad-free (h264parse), an H.264 decoder
//! (gstreamer1-plugin-openh264, or gstreamer1-plugin-libav with H.264), gstreamer1-plugin-gtk4.

use crate::App;
use adw::prelude::*;
use droiddeck_core::i18n::tr;
use droiddeck_core::mirror::{mirror_preset, MirrorQuality, MirrorSession, MirrorSink};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

/// Raw H.264 recording (Annex-B), started on a keyframe.
#[derive(Default)]
pub(crate) struct Recorder {
    pub(crate) file: Option<std::fs::File>,
    pub(crate) started: bool,
    pub(crate) last_config: Vec<u8>,
}

/// What a running session tells the page; tagged with the start it belongs to.
pub(crate) enum SinkEvent {
    Status(String),
    /// The stream ended on its own (phone locked, cable pulled, app stopped) (F7).
    Stopped(String),
}

pub(crate) struct Sink {
    pub(crate) record: Option<Arc<Mutex<Recorder>>>,
    pub(crate) appsrc: gst_app::AppSrc,
    pub(crate) size: Arc<Mutex<(u32, u32)>>,
    pub(crate) events: async_channel::Sender<(u64, SinkEvent)>,
    pub(crate) gen: u64,
}

impl MirrorSink for Sink {
    fn on_started(&self, device_name: String, _codec_id: u32) {
        let _ = self.events.send_blocking((self.gen, SinkEvent::Status(format!("{} {device_name}", tr("mirror.connected_to_text")))));
    }
    fn on_session(&self, width: u32, height: u32) {
        *self.size.lock().unwrap() = (width, height);
        let _ = self.events.send_blocking((self.gen, SinkEvent::Status(format!("{width}×{height}"))));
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
        let _ = self.events.send_blocking((self.gen, SinkEvent::Stopped(reason)));
    }
}

/// One mirror or webcam run. `gen` changes on every Start and Stop, so a start
/// that finishes after Stop (or after the window closed) is undone at once, and
/// a second Start can't leak the first session (F8).
#[derive(Default)]
pub(crate) struct Run {
    pub(crate) session: Option<Arc<MirrorSession>>,
    pub(crate) pipeline: Option<gst::Pipeline>,
    bus: Option<gst::bus::BusWatchGuard>,
    pub(crate) gen: u64,
    pub(crate) starting: bool,
}

impl Run {
    pub(crate) fn active(&self) -> bool {
        self.starting || self.session.is_some()
    }

    /// Stop whatever runs; a start still in flight is stopped when it returns.
    pub(crate) fn stop(&mut self) {
        self.gen += 1;
        self.starting = false;
        if let Some(s) = self.session.take() {
            s.stop();
        }
        if let Some(p) = self.pipeline.take() {
            let _ = p.set_state(gst::State::Null);
        }
        self.bus = None;
    }

    /// Begin a start: remember the pipeline and watch its bus, so a missing
    /// decoder or sink error is shown instead of a black picture (F7).
    /// `on_error` runs on the main loop with the message. Returns the new generation.
    pub(crate) fn begin(&mut self, pipeline: &gst::Pipeline, on_error: impl Fn(u64, String) + 'static) -> u64 {
        self.stop();
        self.gen += 1;
        let gen = self.gen;
        self.starting = true;
        self.pipeline = Some(pipeline.clone());
        self.bus = pipeline.bus().and_then(|b| {
            b.add_watch_local(move |_, msg| {
                if let gst::MessageView::Error(e) = msg.view() {
                    let text = e.error().to_string();
                    let src = msg.src().map(|s| s.name().to_string()).unwrap_or_default();
                    log::warn!("GStreamer error from {src}: {text} ({:?})", e.debug());
                    on_error(gen, text);
                }
                glib::ControlFlow::Continue
            })
            .ok()
        });
        gen
    }

    /// The start in flight finished: keep the session, or undo it when Stop came first.
    pub(crate) fn finish(&mut self, gen: u64, r: Result<Arc<MirrorSession>, droiddeck_core::CoreError>) -> Result<(), droiddeck_core::CoreError> {
        match r {
            Ok(s) if self.gen == gen => {
                self.starting = false;
                self.session = Some(s);
                Ok(())
            }
            Ok(s) => {
                s.stop();
                Ok(())
            }
            Err(e) => {
                if self.gen == gen {
                    self.stop();
                }
                Err(e)
            }
        }
    }
}

/// A page that says why GStreamer can't be used, instead of panicking (F24).
pub(crate) fn gst_unavailable(e: &dyn std::fmt::Display) -> gtk::Widget {
    adw::StatusPage::builder()
        .icon_name("dialog-warning-symbolic")
        .title(tr("mirror.gst_init_failed"))
        .description(glib::markup_escape_text(&format!("{e}\n\n{}", tr("mirror.gst_missing"))).as_str())
        .build()
        .upcast()
}

struct State {
    run: Run,
    size: Arc<Mutex<(u32, u32)>>,
}

fn quality_of(i: u32) -> MirrorQuality {
    match i {
        0 => MirrorQuality::Fast,
        2 => MirrorQuality::Sharp,
        _ => MirrorQuality::Balanced,
    }
}

/// Mirror page (view only).
pub fn mirror_page(app: &Rc<App>) -> gtk::Widget {
    if let Err(e) = gst::init() {
        return gst_unavailable(&e);
    }
    let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    bar.set_margin_start(8);
    bar.set_margin_top(8);
    let start = gtk::Button::with_label(&tr("action.mirror"));
    start.add_css_class("suggested-action");
    let stop = gtk::Button::with_label(&tr("action.stop"));
    let status = gtk::Label::new(Some(&tr("mirror.hint")));
    status.set_hexpand(true);
    status.set_xalign(0.0);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    bar.append(&start);
    let (fast, balanced, sharp) = (tr("mirror.fast"), tr("mirror.balanced"), tr("mirror.sharp"));
    let quality = gtk::DropDown::from_strings(&[fast.as_str(), balanced.as_str(), sharp.as_str()]);
    quality.set_tooltip_text(Some(&tr("mirror.quality_tip")));
    // Chosen at Start from the phone's connection, unless picked by hand (F18).
    let user_chose = Rc::new(Cell::new(false));
    let setting = Rc::new(Cell::new(false));
    bar.append(&quality);
    bar.append(&stop);
    let state = Rc::new(RefCell::new(State { run: Run::default(), size: Arc::new(Mutex::new((0, 0))) }));
    bar.append(&status);
    root.append(&bar);

    let picture = gtk::Picture::new();
    picture.set_vexpand(true);
    picture.set_hexpand(true);
    root.append(&picture);

    let (etx, erx) = async_channel::unbounded::<(u64, SinkEvent)>();
    let (sl, st) = (status.clone(), Rc::downgrade(&state));
    glib::spawn_future_local(async move {
        while let Ok((gen, ev)) = erx.recv().await {
            match ev {
                SinkEvent::Status(s) => sl.set_text(&s),
                SinkEvent::Stopped(reason) => {
                    sl.set_text(&format!("{}: {reason}", tr("mirror.stopped_text")));
                    // Ended by itself: clear the session so Start works again (F7).
                    if let Some(st) = st.upgrade() {
                        let mut s = st.borrow_mut();
                        if s.run.gen == gen {
                            s.run.stop();
                        }
                    }
                }
            }
        }
    });

    // Start
    let (me, st, pic) = (app.clone(), state.clone(), picture.clone());
    let (quality_dd, uc, setting2, sl) = (quality.clone(), user_chose.clone(), setting.clone(), status.clone());
    start.connect_clicked(move |_| {
        let Some(serial) = me.serial() else {
            me.toast(&tr("hint.no_devices"));
            return;
        };
        if st.borrow().run.active() {
            return;
        }
        if !uc.get() {
            let usb = me.selected_device().map(|d| d.transport == droiddeck_core::device::Transport::Usb).unwrap_or(false);
            setting2.set(true);
            quality_dd.set_selected(if usb { 1 } else { 0 });
            setting2.set(false);
        }
        let pipeline = match gst::parse::launch("appsrc name=src is-live=true format=time do-timestamp=false ! h264parse ! decodebin ! videoconvert ! gtk4paintablesink name=sink") {
            Ok(p) => p.downcast::<gst::Pipeline>().unwrap(),
            Err(e) => {
                me.toast(&format!("GStreamer: {e} ({})", tr("mirror.gst_missing")));
                return;
            }
        };
        let appsrc = pipeline.by_name("src").unwrap().downcast::<gst_app::AppSrc>().unwrap();
        appsrc.set_caps(Some(&gst::Caps::builder("video/x-h264").field("stream-format", "byte-stream").field("alignment", "au").build()));
        let sink = pipeline.by_name("sink").unwrap();
        let paintable = sink.property::<gtk::gdk::Paintable>("paintable");
        pic.set_paintable(Some(&paintable));
        let (weak, me_err, sl_err): (Weak<RefCell<State>>, Rc<App>, gtk::Label) = (Rc::downgrade(&st), me.clone(), sl.clone());
        let gen = st.borrow_mut().run.begin(&pipeline, move |gen, text| {
            sl_err.set_text(&format!("GStreamer: {text}"));
            me_err.toast(&format!("{}: {text} ({})", tr("action.mirror"), tr("mirror.gst_missing")));
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(st) = weak.upgrade() {
                    let mut s = st.borrow_mut();
                    if s.run.gen == gen {
                        s.run.stop();
                    }
                }
            });
        });
        let _ = pipeline.set_state(gst::State::Playing);
        let size = st.borrow().size.clone();
        let sink_impl = Arc::new(Sink { record: None, appsrc, size, events: etx.clone(), gen });
        let opts = mirror_preset(quality_of(quality_dd.selected()));
        let core = me.core.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = core.start_mirror(serial, opts, sink_impl);
            let _ = tx.send_blocking(r);
        });
        let (st2, me2) = (st.clone(), me.clone());
        glib::spawn_future_local(async move {
            if let Ok(r) = rx.recv().await {
                if let Err(e) = st2.borrow_mut().run.finish(gen, r) {
                    me2.toast(&format!("{}: {e}", tr("action.mirror")));
                }
            }
        });
    });

    let st = state.clone();
    stop.connect_clicked(move |_| st.borrow_mut().run.stop());

    // Restart with the new preset when quality changes during a session.
    let (st, st_btn) = (state.clone(), start.clone());
    quality.connect_selected_notify(move |_| {
        if setting.get() {
            return;
        }
        user_chose.set(true);
        let running = st.borrow().run.active();
        if running {
            st.borrow_mut().run.stop();
            st_btn.emit_clicked();
        }
    });
    // Stop when the view goes away (window closed).
    let st = state.clone();
    root.connect_unrealize(move |_| st.borrow_mut().run.stop());
    root.upcast()
}
