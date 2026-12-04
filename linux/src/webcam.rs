//! Phone as webcam on Fedora: scrcpy-server streams a phone camera (H.264),
//! GStreamer decodes it and writes raw frames to a v4l2loopback device that
//! video apps (Meet, Zoom, OBS, Cheese) see as a normal camera.
//!
//! One-time setup (root):
//!   sudo dnf install v4l2loopback
//!   echo 'options v4l2loopback video_nr=10 card_label="DroidDeck" exclusive_caps=1' | sudo tee /etc/modprobe.d/droiddeck.conf
//!   echo v4l2loopback | sudo tee /etc/modules-load.d/droiddeck.conf
//!   sudo modprobe v4l2loopback video_nr=10 card_label="DroidDeck" exclusive_caps=1

use crate::mirror::{gst_unavailable, Recorder, Run, Sink, SinkEvent};
use crate::App;
use adw::prelude::*;
use droiddeck_core::i18n::tr;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// (device path, name) of v4l2loopback devices.
fn loopback_devices() -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/sys/class/video4linux") {
        for e in rd.flatten() {
            let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default().trim().to_string();
            // v4l2loopback devices have no physical "device/driver" link to a USB/PCI driver.
            let driver = std::fs::read_link(e.path().join("device/driver")).ok();
            let is_loop = name.contains("DroidDeck") || name.to_lowercase().contains("loopback") || name.contains("Dummy") || driver.is_none();
            if is_loop {
                out.push((format!("/dev/{}", e.file_name().to_string_lossy()), name));
            }
        }
    }
    out.sort();
    out
}

struct State {
    run: Run,
    recorder: Arc<Mutex<Recorder>>,
    rec_path: Option<std::path::PathBuf>,
    rotation: u32,
}

const DIRECTIONS: [&str; 4] = ["identity", "90r", "180", "90l"];

fn out_dir(kind: glib::UserDirectory) -> std::path::PathBuf {
    let d = glib::user_special_dir(kind).unwrap_or_else(glib::home_dir).join("DroidDeck");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn stamp() -> String {
    glib::DateTime::now_local().and_then(|d| d.format("%Y-%m-%d at %H.%M.%S")).map(|s| s.to_string()).unwrap_or_default()
}

/// The raw recording goes to a new owner-only file in DroidDeck's own cache
/// folder, not a predictable name in /tmp (F19).
fn new_raw_file() -> std::io::Result<(std::fs::File, std::path::PathBuf)> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let dir = glib::user_cache_dir().join("droiddeck");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let path = dir.join(format!("rec-{}-{}.h264", std::process::id(), glib::real_time()));
    let f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    Ok((f, path))
}

/// Wrap a raw H.264 recording in MP4 (no re-encode), tagging the rotation.
fn remux(raw: &std::path::Path, mp4: &std::path::Path, rotation: u32) -> Result<(), String> {
    let tag = match rotation {
        90 => "rotate-90",
        180 => "rotate-180",
        270 => "rotate-270",
        _ => "rotate-0",
    };
    let desc = format!(
        "filesrc location=\"{}\" ! h264parse ! taginject tags=\"image-orientation={tag}\" ! mp4mux ! filesink location=\"{}\"",
        raw.display(),
        mp4.display()
    );
    let p = gst::parse::launch(&desc).map_err(|e| e.to_string())?;
    p.set_state(gst::State::Playing).map_err(|e| e.to_string())?;
    let bus = p.bus().ok_or("no bus")?;
    let r = match bus.timed_pop_filtered(gst::ClockTime::from_seconds(600), &[gst::MessageType::Eos, gst::MessageType::Error]) {
        Some(m) if m.type_() == gst::MessageType::Eos => Ok(()),
        Some(m) => Err(format!("{m:?}")),
        None => Err("timed out".into()),
    };
    let _ = p.set_state(gst::State::Null);
    r
}

pub fn webcam_page(app: &Rc<App>) -> gtk::Widget {
    if let Err(e) = gst::init() {
        return gst_unavailable(&e);
    }
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    root.set_margin_top(12);
    root.set_margin_start(12);
    root.set_margin_end(12);
    root.set_margin_bottom(12);

    // Re-read when the page is shown, so a module loaded after start is found (F24).
    let devices: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(vec![]));
    let dev_dd = gtk::DropDown::from_strings(&[]);
    let (back, front) = (tr("webcam.back"), tr("webcam.front"));
    let facing = gtk::DropDown::from_strings(&[back.as_str(), front.as_str()]);
    let start = gtk::Button::with_label(&tr("webcam.start"));
    start.add_css_class("suggested-action");
    let stop = gtk::Button::with_label(&tr("action.stop"));
    let rotate = gtk::Button::from_icon_name("object-rotate-right-symbolic");
    rotate.set_tooltip_text(Some(&tr("webcam.rotate_tip")));
    let photo = gtk::Button::from_icon_name("camera-photo-symbolic");
    photo.set_tooltip_text(Some(&tr("webcam.photo_tip")));
    let record = gtk::ToggleButton::builder().icon_name("media-record-symbolic").tooltip_text(tr("webcam.record_tip")).build();
    let status = gtk::Label::new(None);
    status.set_xalign(0.0);
    status.set_hexpand(true);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for w in [dev_dd.upcast_ref::<gtk::Widget>(), facing.upcast_ref(), start.upcast_ref(), stop.upcast_ref(), rotate.upcast_ref(), photo.upcast_ref(), record.upcast_ref(), status.upcast_ref()] {
        bar.append(w);
    }
    root.append(&bar);

    let help = gtk::Label::new(Some(&format!(
        "{}\n\n\
         sudo dnf install v4l2loopback\n\
         sudo modprobe v4l2loopback video_nr=10 card_label=\"DroidDeck\" exclusive_caps=1\n\n\
         {}",
        tr("webcam.no_loopback"),
        tr("webcam.no_loopback_after")
    )));
    help.set_selectable(true);
    help.set_xalign(0.0);
    help.add_css_class("monospace");
    root.append(&help);
    let preview_only = gtk::Label::new(Some(&tr("webcam.preview_only")));
    preview_only.set_xalign(0.0);
    root.append(&preview_only);
    let note = gtk::Label::new(Some(&tr("webcam.note")));
    note.set_wrap(true);
    note.set_xalign(0.0);
    note.add_css_class("dim-label");
    root.append(&note);

    let preview = gtk::Picture::new();
    preview.set_vexpand(true);
    root.append(&preview);

    let refresh_devices = {
        let (devices, dev_dd, help, preview_only) = (devices.clone(), dev_dd.clone(), help.clone(), preview_only.clone());
        move || {
            let found = loopback_devices();
            if *devices.borrow() != found {
                let names: Vec<String> = found.iter().map(|(p, n)| format!("{n} ({p})")).collect();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                dev_dd.set_model(Some(&gtk::StringList::new(&refs)));
                *devices.borrow_mut() = found;
            }
            let none = devices.borrow().is_empty();
            dev_dd.set_visible(!none);
            help.set_visible(none);
            preview_only.set_visible(none);
        }
    };
    refresh_devices();
    let rd = refresh_devices.clone();
    root.connect_map(move |_| rd());

    let state = Rc::new(RefCell::new(State { run: Run::default(), recorder: Arc::new(Mutex::new(Recorder::default())), rec_path: None, rotation: 0 }));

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

    let (me, st, pv, devs, sl) = (app.clone(), state.clone(), preview.clone(), devices.clone(), status.clone());
    let rd = refresh_devices.clone();
    start.connect_clicked(move |_| {
        if st.borrow().run.active() {
            return;
        }
        let Some(serial) = me.serial() else {
            me.toast(&tr("hint.no_devices"));
            return;
        };
        rd();
        let dir = DIRECTIONS[(st.borrow().rotation / 90) as usize % 4];
        // Rotation (videoflip) sits before the tee, so preview and webcam output match.
        let desc = match devs.borrow().get(dev_dd.selected() as usize).cloned() {
            Some((dev, _)) => format!(
                "appsrc name=src is-live=true format=time do-timestamp=true ! h264parse ! decodebin ! videoconvert ! videoflip name=flip video-direction={dir} ! tee name=t \
                 t. ! queue ! videoconvert ! video/x-raw,format=YUY2 ! v4l2sink name=v4l device={dev} sync=false \
                 t. ! queue leaky=downstream ! videoconvert ! gtk4paintablesink name=sink"
            ),
            None => format!(
                "appsrc name=src is-live=true format=time do-timestamp=true ! h264parse ! decodebin ! videoconvert ! videoflip name=flip video-direction={dir} ! videoconvert ! gtk4paintablesink name=sink"
            ),
        };
        let pipeline = match gst::parse::launch(&desc) {
            Ok(p) => p.downcast::<gst::Pipeline>().unwrap(),
            Err(e) => {
                me.toast(&format!("GStreamer: {e} ({})", tr("mirror.gst_missing")));
                return;
            }
        };
        let appsrc = pipeline.by_name("src").unwrap().downcast::<gst_app::AppSrc>().unwrap();
        appsrc.set_caps(Some(&gst::Caps::builder("video/x-h264").field("stream-format", "byte-stream").field("alignment", "au").build()));
        let paintable = pipeline.by_name("sink").unwrap().property::<gtk::gdk::Paintable>("paintable");
        pv.set_paintable(Some(&paintable));
        let (weak, me_err, sl_err) = (Rc::downgrade(&st), me.clone(), sl.clone());
        let gen = st.borrow_mut().run.begin(&pipeline, move |gen, text| {
            sl_err.set_text(&format!("GStreamer: {text}"));
            me_err.toast(&format!("{}: {text}", tr("tab.webcam")));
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
        let sink = Arc::new(Sink { record: Some(st.borrow().recorder.clone()), appsrc, size: Arc::new(Mutex::new((0, 0))), events: etx.clone(), gen });
        let face = if facing.selected() == 1 { "front" } else { "back" }.to_string();
        let core = me.core.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(core.start_camera(serial, face, sink));
        });
        let (st2, me2) = (st.clone(), me.clone());
        glib::spawn_future_local(async move {
            if let Ok(r) = rx.recv().await {
                if let Err(e) = st2.borrow_mut().run.finish(gen, r) {
                    me2.toast(&format!("{}: {e}", tr("tab.webcam")));
                }
            }
        });
    });
    // Rotate: change videoflip live. A v4l2loopback output can't change its size
    // while apps use it, so a quarter turn restarts the stream there (F24).
    let (st, start_btn) = (state.clone(), start.clone());
    rotate.connect_clicked(move |_| {
        let restart = {
            let mut s = st.borrow_mut();
            let old = s.rotation;
            s.rotation = (s.rotation + 90) % 360;
            let to = DIRECTIONS[(s.rotation / 90) as usize];
            match s.run.pipeline.clone() {
                Some(p) if p.by_name("v4l").is_some() && (old / 90) % 2 != (s.rotation / 90) % 2 => true,
                Some(p) => {
                    if let Some(flip) = p.by_name("flip") {
                        flip.set_property_from_str("video-direction", to);
                    }
                    false
                }
                None => false,
            }
        };
        if restart {
            st.borrow_mut().run.stop();
            start_btn.emit_clicked();
        }
    });
    // Photo: the frame currently shown (already rotated).
    let (pv2, me2) = (preview.clone(), app.clone());
    photo.connect_clicked(move |_| {
        let Some(paintable) = pv2.paintable() else { return };
        let img = paintable.current_image();
        let (w, h) = (img.intrinsic_width(), img.intrinsic_height());
        if w <= 0 || h <= 0 {
            me2.toast(&tr("webcam.no_frame"));
            return;
        }
        let snap = gtk::Snapshot::new();
        img.snapshot(&snap, w as f64, h as f64);
        let Some(node) = snap.to_node() else { return };
        let Some(renderer) = pv2.native().and_then(|n| n.renderer()) else { return };
        let tex = renderer.render_texture(&node, None);
        let path = out_dir(glib::UserDirectory::Pictures).join(format!("Phone camera {}.png", stamp()));
        match tex.save_to_png(&path) {
            Ok(()) => me2.toast(&format!("{} {}", tr("msg.saved"), path.display())),
            Err(e) => me2.toast(&format!("{}: {e}", tr("webcam.photo_failed"))),
        }
    });
    // Record: raw H.264 while recording, then remux to MP4.
    let (st, me3) = (state.clone(), app.clone());
    record.connect_toggled(move |b| {
        if b.is_active() {
            match new_raw_file() {
                Ok((f, raw)) => {
                    let s = st.borrow_mut();
                    let mut r = s.recorder.lock().unwrap();
                    r.file = Some(f);
                    r.started = false;
                    drop(r);
                    drop(s);
                    st.borrow_mut().rec_path = Some(raw);
                    me3.toast(&format!("{}…", tr("webcam.recording")));
                }
                Err(e) => me3.toast(&format!("{}: {e}", tr("webcam.record_failed"))),
            }
        } else {
            let (raw, rot) = {
                let mut s = st.borrow_mut();
                s.recorder.lock().unwrap().file = None;
                (s.rec_path.take(), s.rotation)
            };
            let Some(raw) = raw else { return };
            let mp4 = out_dir(glib::UserDirectory::Videos).join(format!("Phone camera {}.mp4", stamp()));
            let mp4b = mp4.clone();
            me3.run(
                &tr("webcam.record_tip"),
                move |_| {
                    let r = remux(&raw, &mp4b, rot).map_err(|e| droiddeck_core::CoreError::Io { msg: e });
                    let _ = std::fs::remove_file(&raw);
                    r
                },
                move |me, _| me.toast(&format!("{} {}", tr("msg.saved"), mp4.display())),
            );
        }
    });

    let st = state.clone();
    stop.connect_clicked(move |_| st.borrow_mut().run.stop());
    // Stop when the view goes away (window closed).
    let st = state.clone();
    root.connect_unrealize(move |_| st.borrow_mut().run.stop());
    root.upcast()
}
