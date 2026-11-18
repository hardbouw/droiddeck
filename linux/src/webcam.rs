//! Phone as webcam on Fedora: scrcpy-server streams a phone camera (H.264),
//! GStreamer decodes it and writes raw frames to a v4l2loopback device that
//! video apps (Meet, Zoom, OBS, Cheese) see as a normal camera.
//!
//! One-time setup (root):
//!   sudo dnf install v4l2loopback
//!   echo 'options v4l2loopback video_nr=10 card_label="DroidDeck" exclusive_caps=1' | sudo tee /etc/modprobe.d/droiddeck.conf
//!   echo v4l2loopback | sudo tee /etc/modules-load.d/droiddeck.conf
//!   sudo modprobe v4l2loopback video_nr=10 card_label="DroidDeck" exclusive_caps=1

use crate::mirror::{Recorder, Sink};
use crate::App;
use adw::prelude::*;
use droiddeck_core::mirror::MirrorSession;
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
    session: Option<Arc<MirrorSession>>,
    pipeline: Option<gst::Pipeline>,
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
    let _ = gst::init();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    root.set_margin_top(12);
    root.set_margin_start(12);
    root.set_margin_end(12);
    root.set_margin_bottom(12);

    let devices = loopback_devices();
    let names: Vec<String> = devices.iter().map(|(p, n)| format!("{n} ({p})")).collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let dev_dd = gtk::DropDown::from_strings(&name_refs);
    let facing = gtk::DropDown::from_strings(&["Back camera", "Front camera"]);
    let start = gtk::Button::with_label("Start webcam");
    start.add_css_class("suggested-action");
    let stop = gtk::Button::with_label("Stop");
    let rotate = gtk::Button::from_icon_name("object-rotate-right-symbolic");
    rotate.set_tooltip_text(Some("Rotate 90° (also rotates the webcam output)"));
    let photo = gtk::Button::from_icon_name("camera-photo-symbolic");
    photo.set_tooltip_text(Some("Take photo (Pictures/DroidDeck)"));
    let record = gtk::ToggleButton::builder().icon_name("media-record-symbolic").tooltip_text("Record video (Videos/DroidDeck)").build();
    let status = gtk::Label::new(None);
    status.set_xalign(0.0);
    status.set_hexpand(true);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    for w in [dev_dd.upcast_ref::<gtk::Widget>(), facing.upcast_ref(), start.upcast_ref(), stop.upcast_ref(), rotate.upcast_ref(), photo.upcast_ref(), record.upcast_ref(), status.upcast_ref()] {
        bar.append(w);
    }
    root.append(&bar);

    if devices.is_empty() {
        let help = gtk::Label::new(Some(
            "No v4l2loopback device found. One-time setup:\n\n\
             sudo dnf install v4l2loopback\n\
             sudo modprobe v4l2loopback video_nr=10 card_label=\"DroidDeck\" exclusive_caps=1\n\n\
             (docs/INSTALL.md shows how to load it at every boot.) Then reopen DroidDeck.",
        ));
        help.set_selectable(true);
        help.set_xalign(0.0);
        help.add_css_class("monospace");
        root.append(&help);
        start.set_sensitive(false);
    }
    let preview_only = gtk::Label::new(Some("Without a loopback device you can still preview, take photos and record."));
    preview_only.set_visible(devices.is_empty());
    preview_only.set_xalign(0.0);
    root.append(&preview_only);
    let note = gtk::Label::new(Some("Video apps see the phone as a camera named after the loopback device. Needs adb (USB or wireless debugging) and Android 12 or newer. Sound stays on the computer's microphone."));
    note.set_wrap(true);
    note.set_xalign(0.0);
    note.add_css_class("dim-label");
    root.append(&note);

    let preview = gtk::Picture::new();
    preview.set_vexpand(true);
    root.append(&preview);

    let (stx, srx) = async_channel::unbounded::<String>();
    let sl = status.clone();
    glib::spawn_future_local(async move {
        while let Ok(s) = srx.recv().await {
            sl.set_text(&s);
        }
    });

    let state = Rc::new(RefCell::new(State { session: None, pipeline: None, recorder: Arc::new(Mutex::new(Recorder::default())), rec_path: None, rotation: 0 }));
    if devices.is_empty() {
        start.set_sensitive(true); // preview-only mode
    }
    let (me, st, pv) = (app.clone(), state.clone(), preview.clone());
    start.connect_clicked(move |_| {
        if st.borrow().session.is_some() {
            return;
        }
        let Some(serial) = me.serial() else {
            me.toast("Connect the phone first");
            return;
        };
        let dir = DIRECTIONS[(st.borrow().rotation / 90) as usize % 4];
        // Rotation (videoflip) sits before the tee, so preview and webcam output match.
        let desc = match devices.get(dev_dd.selected() as usize).cloned() {
            Some((dev, _)) => format!(
                "appsrc name=src is-live=true format=time do-timestamp=true ! h264parse ! decodebin ! videoconvert ! videoflip name=flip video-direction={dir} ! tee name=t \
                 t. ! queue ! videoconvert ! video/x-raw,format=YUY2 ! v4l2sink device={dev} sync=false \
                 t. ! queue leaky=downstream ! videoconvert ! gtk4paintablesink name=sink"
            ),
            None => format!(
                "appsrc name=src is-live=true format=time do-timestamp=true ! h264parse ! decodebin ! videoconvert ! videoflip name=flip video-direction={dir} ! videoconvert ! gtk4paintablesink name=sink"
            ),
        };
        let pipeline = match gst::parse::launch(&desc) {
            Ok(p) => p.downcast::<gst::Pipeline>().unwrap(),
            Err(e) => {
                me.toast(&format!("GStreamer: {e} (install gstreamer1-plugins-good, gstreamer1-plugin-libav, gstreamer1-plugin-gtk4)"));
                return;
            }
        };
        let appsrc = pipeline.by_name("src").unwrap().downcast::<gst_app::AppSrc>().unwrap();
        appsrc.set_caps(Some(&gst::Caps::builder("video/x-h264").field("stream-format", "byte-stream").field("alignment", "au").build()));
        let paintable = pipeline.by_name("sink").unwrap().property::<gtk::gdk::Paintable>("paintable");
        pv.set_paintable(Some(&paintable));
        let _ = pipeline.set_state(gst::State::Playing);
        let sink = Arc::new(Sink { record: Some(st.borrow().recorder.clone()), appsrc, size: Arc::new(Mutex::new((0, 0))), status: stx.clone() });
        let face = if facing.selected() == 1 { "front" } else { "back" }.to_string();
        let core = me.core.clone();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(core.start_camera(serial, face, sink));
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
                    me2.toast(&format!("Webcam: {e}"));
                }
                Err(_) => {}
            }
        });
    });
    // Rotate: change videoflip live.
    let st = state.clone();
    rotate.connect_clicked(move |_| {
        let mut s = st.borrow_mut();
        s.rotation = (s.rotation + 90) % 360;
        if let Some(flip) = s.pipeline.as_ref().and_then(|p| p.by_name("flip")) {
            flip.set_property_from_str("video-direction", DIRECTIONS[(s.rotation / 90) as usize]);
        }
    });
    // Photo: the frame currently shown (already rotated).
    let (pv2, me2) = (preview.clone(), app.clone());
    photo.connect_clicked(move |_| {
        let Some(paintable) = pv2.paintable() else { return };
        let img = paintable.current_image();
        let (w, h) = (img.intrinsic_width(), img.intrinsic_height());
        if w <= 0 || h <= 0 {
            me2.toast("No frame yet");
            return;
        }
        let snap = gtk::Snapshot::new();
        img.snapshot(&snap, w as f64, h as f64);
        let Some(node) = snap.to_node() else { return };
        let Some(renderer) = pv2.native().and_then(|n| n.renderer()) else { return };
        let tex = renderer.render_texture(&node, None);
        let path = out_dir(glib::UserDirectory::Pictures).join(format!("Phone camera {}.png", stamp()));
        match tex.save_to_png(&path) {
            Ok(()) => me2.toast(&format!("Saved {}", path.display())),
            Err(e) => me2.toast(&format!("Photo failed: {e}")),
        }
    });
    // Record: raw H.264 while recording, then remux to MP4.
    let (st, me3) = (state.clone(), app.clone());
    record.connect_toggled(move |b| {
        if b.is_active() {
            let raw = std::env::temp_dir().join(format!("droiddeck-rec-{}.h264", std::process::id()));
            match std::fs::File::create(&raw) {
                Ok(f) => {
                    let s = st.borrow_mut();
                    let mut r = s.recorder.lock().unwrap();
                    r.file = Some(f);
                    r.started = false;
                    drop(r);
                    drop(s);
                    st.borrow_mut().rec_path = Some(raw);
                    me3.toast("Recording…");
                }
                Err(e) => me3.toast(&format!("Recording failed: {e}")),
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
                "Recording",
                move |_| {
                    let r = remux(&raw, &mp4b, rot).map_err(|e| droiddeck_core::CoreError::Io { msg: e });
                    let _ = std::fs::remove_file(&raw);
                    r
                },
                move |me, _| me.toast(&format!("Saved {}", mp4.display())),
            );
        }
    });

    let st = state.clone();
    stop.connect_clicked(move |_| {
        let mut s = st.borrow_mut();
        if let Some(sess) = s.session.take() {
            sess.stop();
        }
        if let Some(p) = s.pipeline.take() {
            let _ = p.set_state(gst::State::Null);
        }
    });
    root.upcast()
}
