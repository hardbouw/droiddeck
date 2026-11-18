//! End-to-end check against a real Android device or emulator.
//!
//!   cargo run -p droiddeck-core --example e2e -- <serial> [path/to/companion.apk]
//!
//! Uses a throwaway data dir. Exercises: device info, files (push/pull/rename/
//! duplicate/delete), WebDAV, clipboard helper both ways, APK install, the
//! companion app (USB pairing, pinned TLS link, notifications, Wi-Fi file API,
//! contacts) and screen mirroring. Prints PASS/FAIL per step.

use droiddeck_core::db::{ClipEntry, Pairing};
use droiddeck_core::ffi::{CallInfo, MediaInfo, PhoneNotification};
use droiddeck_core::files::PhoneFs;
use droiddeck_core::mirror::{MirrorOptions, MirrorSink};
use droiddeck_core::tracker::DeviceInfo;
use droiddeck_core::transfers::{TransferInfo, TransferState};
use droiddeck_core::{DroidDeck, EventListener};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug)]
enum Ev {
    Devices(Vec<DeviceInfo>),
    Clip(ClipEntry),
    Notif(PhoneNotification),
    Link(String, bool, String),
    Paired(Pairing),
}

struct L(Mutex<Sender<Ev>>);
impl EventListener for L {
    fn devices_changed(&self, d: Vec<DeviceInfo>) {
        let _ = self.0.lock().unwrap().send(Ev::Devices(d));
    }
    fn transfer_updated(&self, _t: TransferInfo) {}
    fn clipboard_received(&self, e: ClipEntry) {
        let _ = self.0.lock().unwrap().send(Ev::Clip(e));
    }
    fn notification_posted(&self, n: PhoneNotification) {
        let _ = self.0.lock().unwrap().send(Ev::Notif(n));
    }
    fn notification_removed(&self, _d: String, _k: String) {}
    fn call_event(&self, _c: CallInfo) {}
    fn media_changed(&self, _m: MediaInfo) {}
    fn link_changed(&self, d: String, c: bool, detail: String) {
        let _ = self.0.lock().unwrap().send(Ev::Link(d, c, detail));
    }
    fn paired(&self, p: Pairing) {
        let _ = self.0.lock().unwrap().send(Ev::Paired(p));
    }
    fn file_received(&self, _p: String, _f: String) {}
    fn log(&self, level: String, message: String) {
        eprintln!("  [{level}] {message}");
    }
}

static FAILS: AtomicUsize = AtomicUsize::new(0);

fn check(name: &str, ok: bool, detail: impl std::fmt::Display) {
    if ok {
        println!("PASS {name} {detail}");
    } else {
        println!("FAIL {name} {detail}");
        FAILS.fetch_add(1, Ordering::SeqCst);
    }
}

fn wait_for<T>(rx: &Receiver<Ev>, secs: u64, mut f: impl FnMut(&Ev) -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) {
            if let Some(v) = f(&ev) {
                return Some(v);
            }
        }
    }
    None
}

fn wait_transfer(dd: &DroidDeck, id: u64) -> TransferInfo {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        let t = dd.transfers().into_iter().find(|t| t.id == id).unwrap();
        if !matches!(t.state, TransferState::Queued | TransferState::Running) || Instant::now() > end {
            return t;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn adb(serial: &str, args: &[&str]) -> String {
    let adb = droiddeck_core::adb::server::find_adb().unwrap();
    let out = std::process::Command::new(adb).env("ANDROID_ADB_SERVER_PORT", "5038").args(["-P", "5038", "-s", serial]).args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// Tap a button by its visible text using uiautomator.
fn tap_text(serial: &str, text: &str) -> bool {
    for _ in 0..30 {
        let xml = adb(serial, &["exec-out", "uiautomator", "dump", "/dev/tty"]);
        let found = [text.to_string(), text.to_uppercase()].iter().find_map(|t| xml.find(&format!("text=\"{t}\"")));
        if let Some(i) = found {
            let rest = &xml[i..];
            if let Some(b) = rest.find("bounds=\"[") {
                let s = &rest[b + 9..];
                let nums: Vec<i32> = s.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).take(4).map(|x| x.parse().unwrap()).collect();
                let (x, y) = ((nums[0] + nums[2]) / 2, (nums[1] + nums[3]) / 2);
                adb(serial, &["shell", "input", "tap", &x.to_string(), &y.to_string()]);
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

struct CountSink {
    keys: AtomicUsize,
    packets: AtomicUsize,
    config: AtomicUsize,
    size: Mutex<(u32, u32)>,
}
impl MirrorSink for CountSink {
    fn on_started(&self, name: String, codec: u32) {
        println!("  mirror started: {name} codec {codec:#x}");
    }
    fn on_session(&self, w: u32, h: u32) {
        *self.size.lock().unwrap() = (w, h);
    }
    fn on_packet(&self, _d: Vec<u8>, _pts: u64, config: bool, key: bool) {
        if key {
            self.keys.fetch_add(1, Ordering::SeqCst);
        }
        if config {
            self.config.fetch_add(1, Ordering::SeqCst);
        } else {
            self.packets.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn on_stopped(&self, reason: String) {
        println!("  mirror stopped: {reason}");
    }
}

fn http(port: u16, method: &str, path: &str, extra: &str) -> (u16, Vec<u8>) {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: 0\r\n{extra}\r\n").unwrap();
    let mut r = Vec::new();
    s.read_to_end(&mut r).unwrap();
    let split = r.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0);
    let code = String::from_utf8_lossy(&r[..split]).split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (code, r[split + 4..].to_vec())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let serial = args.first().cloned().expect("usage: e2e <serial> [companion.apk]");
    let apk = args.get(1).cloned();
    let tmp = std::env::temp_dir().join(format!("droiddeck-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let (tx, rx) = channel();
    let dd = DroidDeck::new(Some(tmp.join("data").to_string_lossy().into_owned()), Arc::new(L(Mutex::new(tx)))).unwrap();
    let t0 = Instant::now();
    dd.start().unwrap();

    // 1. device appears with props
    let dev = wait_for(&rx, 60, |e| match e {
        Ev::Devices(d) => d.iter().find(|d| d.serial == serial && !d.android_version.is_empty()).cloned(),
        _ => None,
    });
    check("device-detected", dev.is_some(), format!("in {:.1}s", t0.elapsed().as_secs_f32()));
    let Some(dev) = dev else {
        dd.shutdown();
        std::process::exit(1)
    };
    check("device-props", !dev.model.is_empty() && dev.battery_percent.is_some(), format!("{} / {} / Android {} / {:?}%", dev.name, dev.model, dev.android_version, dev.battery_percent));

    // 2. files
    let local = tmp.join("upload");
    std::fs::create_dir_all(local.join("sub")).unwrap();
    std::fs::write(local.join("a.txt"), b"hello phone").unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(local.join("sub/big.bin"), &big).unwrap();
    let base = "/sdcard/DroidDeckE2E";
    let _ = dd.delete(serial.clone(), base.into());
    dd.mkdir(serial.clone(), base.into()).unwrap();
    let t = wait_transfer(&dd, dd.push(serial.clone(), local.to_string_lossy().into(), base.into()).unwrap());
    check("push-folder", t.state == TransferState::Done && t.files_total == 2, format!("{} bytes {}", t.done_bytes, t.error));
    let list = dd.list_dir(serial.clone(), format!("{base}/upload")).unwrap();
    check("list-dir", list.iter().any(|e| e.name == "a.txt" && e.size == 11) && list.iter().any(|e| e.name == "sub" && e.is_dir), format!("{} entries", list.len()));
    let back = tmp.join("back");
    std::fs::create_dir_all(&back).unwrap();
    let t = wait_transfer(&dd, dd.pull(serial.clone(), format!("{base}/upload"), back.to_string_lossy().into()).unwrap());
    let same = std::fs::read(back.join("upload/sub/big.bin")).map(|b| b == big).unwrap_or(false);
    check("pull-folder", t.state == TransferState::Done && same, format!("{} bytes", t.done_bytes));
    dd.rename(serial.clone(), format!("{base}/upload/a.txt"), format!("{base}/upload/b.txt")).unwrap();
    let dup = dd.duplicate(serial.clone(), format!("{base}/upload/b.txt")).unwrap();
    check("rename-duplicate", dup.ends_with("b (copy).txt") && dd.stat(serial.clone(), dup.clone()).unwrap().is_some(), &dup);
    let vols = dd.volumes(serial.clone());
    check("volumes", vols.iter().any(|v| v.path == "/storage/emulated/0" && v.total_bytes > 0), format!("{vols:?}"));

    // 3. WebDAV (Finder/Nautilus view) + edit in place
    let url = dd.serve_webdav(serial.clone()).unwrap();
    let port: u16 = url.trim_end_matches('/').rsplit(':').next().unwrap().parse().unwrap();
    let (c, body) = http(port, "PROPFIND", "/Internal%20storage/DroidDeckE2E/upload/", "Depth: 1\r\n");
    check("webdav-propfind", c == 207 && String::from_utf8_lossy(&body).contains("b.txt"), c);
    let (c, body) = http(port, "GET", "/Internal%20storage/DroidDeckE2E/upload/b.txt", "");
    check("webdav-get", c == 200 && body == b"hello phone", c);
    let local_edit = dd.edit_in_place(serial.clone(), format!("{base}/upload/b.txt")).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(&local_edit, b"edited on desktop").unwrap();
    std::thread::sleep(Duration::from_secs(4));
    let mut out = Vec::new();
    droiddeck_core::files::AdbFs::new(droiddeck_core::adb::AdbClient::new(5038), &serial).read_to(&format!("{base}/upload/b.txt"), &mut out, &mut |_, _| true).unwrap();
    check("edit-in-place", out == b"edited on desktop", String::from_utf8_lossy(&out));

    // 4. clipboard via the shell helper
    let text = format!("DroidDeck e2e {}", std::process::id());
    dd.push_clipboard(serial.clone(), text.clone()).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    dd.pull_clipboard(serial.clone()).unwrap();
    let got = wait_for(&rx, 10, |e| match e {
        Ev::Clip(c) => Some(c.text.clone()),
        _ => None,
    });
    check("clipboard-desktop-to-phone", got.as_deref() == Some(text.as_str()), format!("{got:?}"));
    // phone-side change (simulated by running the helper in "set" mode) must reach the desktop
    let phone_text = "copied on the phone ✓";
    let b64 = {
        use std::fmt::Write as _;
        let mut s = String::new();
        let bytes = phone_text.as_bytes();
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for ch in bytes.chunks(3) {
            let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= ch.len() {
                    s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        let _ = write!(s, "");
        s
    };
    adb(&serial, &["shell", &format!("CLASSPATH=/data/local/tmp/droiddeck-helper.jar app_process / za.co.hbit.droiddeck.helper.Main set {b64}")]);
    let got = wait_for(&rx, 10, |e| match e {
        Ev::Clip(c) if c.source == "phone" => Some(c.text.clone()),
        _ => None,
    });
    check("clipboard-phone-to-desktop", got.as_deref() == Some(phone_text), format!("{got:?}"));

    // 5. mirroring
    let sink = Arc::new(CountSink { keys: AtomicUsize::new(0), packets: AtomicUsize::new(0), config: AtomicUsize::new(0), size: Mutex::new((0, 0)) });
    match dd.start_mirror(serial.clone(), MirrorOptions { max_size: 800, ..Default::default() }, sink.clone()) {
        Ok(sess) => {
            adb(&serial, &["shell", "input", "keyevent", "KEYCODE_WAKEUP"]);
            let end = Instant::now() + Duration::from_secs(15);
            while Instant::now() < end && sink.packets.load(Ordering::SeqCst) < 10 {
                std::thread::sleep(Duration::from_millis(200));
            }
            let (w, h) = *sink.size.lock().unwrap();
            check("mirror-video", sink.config.load(Ordering::SeqCst) >= 1 && sink.packets.load(Ordering::SeqCst) >= 1 && w > 0, format!("{w}x{h}, {} frames", sink.packets.load(Ordering::SeqCst)));
            let r = sess.press("home".into()).and_then(|_| sess.touch(0, (w / 2) as i32, (h / 2) as i32, 1)).and_then(|_| sess.touch(1, (w / 2) as i32, (h / 2) as i32, 0));
            check("mirror-control", r.is_ok(), format!("{r:?}"));
            sess.stop();
        }
        Err(e) => check("mirror-video", false, e),
    }

    // 5a. gallery: full-size original of a photo
    let jpg = tmp.join("IMG_E2E.jpg");
    {
        let img = image::RgbImage::from_pixel(640, 480, image::Rgb([10, 120, 200]));
        img.save(&jpg).unwrap();
    }
    adb(&serial, &["shell", "mkdir -p /sdcard/DCIM/Camera"]);
    let t = wait_transfer(&dd, dd.push(serial.clone(), jpg.to_string_lossy().into(), "/sdcard/DCIM/Camera".into()).unwrap());
    let photos = dd.photos(serial.clone()).unwrap_or_default();
    match photos.iter().find(|p| p.name == "IMG_E2E.jpg") {
        Some(item) => {
            let local = dd.photo_original(serial.clone(), item.clone());
            let same = local.as_ref().map(|p| std::fs::read(p).ok() == std::fs::read(&jpg).ok()).unwrap_or(false);
            check("gallery-original", t.state == TransferState::Done && same, format!("{local:?}"));
        }
        None => check("gallery-original", false, "photo not listed"),
    }
    let _ = dd.delete(serial.clone(), "/sdcard/DCIM/Camera/IMG_E2E.jpg".into());

    // 5c. webcam: camera stream with a keyframe every second
    let sink = Arc::new(CountSink { keys: AtomicUsize::new(0), packets: AtomicUsize::new(0), config: AtomicUsize::new(0), size: Mutex::new((0, 0)) });
    match dd.start_camera(serial.clone(), "back".into(), sink.clone()) {
        Ok(sess) => {
            std::thread::sleep(Duration::from_secs(5));
            let (w, h) = *sink.size.lock().unwrap();
            let keys = sink.keys.load(Ordering::SeqCst);
            check("camera-stream", w > 0 && sink.packets.load(Ordering::SeqCst) > 10, format!("{w}x{h}, {} frames", sink.packets.load(Ordering::SeqCst)));
            check("camera-keyframes", keys >= 1, format!("{keys} keyframes in 5 s (phones honour the 1 s interval; the emulator encoder may not)"));
            sess.stop();
        }
        Err(e) => check("camera-stream", false, e),
    }

    // 5b. one app in its own window (virtual display) — Settings
    let sink = Arc::new(CountSink { keys: AtomicUsize::new(0), packets: AtomicUsize::new(0), config: AtomicUsize::new(0), size: Mutex::new((0, 0)) });
    match dd.open_app(serial.clone(), "com.android.settings".into(), droiddeck_core::mirror::MirrorQuality::Fast, sink.clone()) {
        Ok(sess) => {
            let end = Instant::now() + Duration::from_secs(15);
            while Instant::now() < end && sink.packets.load(Ordering::SeqCst) < 5 {
                std::thread::sleep(Duration::from_millis(200));
            }
            let (w, h) = *sink.size.lock().unwrap();
            let displays = adb(&serial, &["shell", "dumpsys display | grep -c 'scrcpy'"]);
            check("app-window-video", w > 0 && sink.packets.load(Ordering::SeqCst) >= 1, format!("{w}x{h}, {} frames, virtual displays: {}", sink.packets.load(Ordering::SeqCst), displays.trim()));
            let focus = adb(&serial, &["shell", "dumpsys activity activities | grep -E 'topResumedActivity|ResumedActivity' | head -3"]);
            check("app-window-started", focus.contains("com.android.settings"), focus.lines().next().unwrap_or("").trim());
            sess.stop();
        }
        Err(e) => check("app-window-video", false, e),
    }
    let launch = dd.launchable_apps(serial.clone());
    check("launchable-apps", launch.as_ref().map(|l| l.iter().any(|a| a.package == "com.android.settings")).unwrap_or(false), format!("{:?}", launch.map(|l| l.len())));

    // 6. companion app
    if let Some(apk) = apk {
        let r = dd.install_apk(serial.clone(), apk.clone());
        check("apk-install", r.is_ok(), format!("{r:?}"));
        let pkg = "za.co.hbit.droiddeck";
        let apps = dd.list_apps(serial.clone(), false).unwrap_or_default();
        check("app-list", apps.iter().any(|a| a.package == pkg), format!("{} apps", apps.len()));
        adb(&serial, &["shell", "cmd", "notification", "allow_listener", &format!("{pkg}/{pkg}.NotificationService")]);
        adb(&serial, &["shell", "appops", "set", "--uid", pkg, "MANAGE_EXTERNAL_STORAGE", "allow"]);
        adb(&serial, &["shell", "pm", "grant", pkg, "android.permission.READ_CONTACTS"]);
        adb(&serial, &["shell", "pm", "grant", pkg, "android.permission.POST_NOTIFICATIONS"]);
        adb(&serial, &["shell", "am", "start", "-n", &format!("{pkg}/.MainActivity")]);
        std::thread::sleep(Duration::from_secs(4));
        let ticket = dd.pair_over_usb(serial.clone());
        check("pair-usb-start", ticket.is_ok(), ticket.as_ref().map(|t| t.fingerprint.clone()).unwrap_or_else(|e| e.to_string()));
        adb(&serial, &["shell", "input", "keyevent", "KEYCODE_WAKEUP"]);
        adb(&serial, &["shell", "wm", "dismiss-keyguard"]);
        let tapped = tap_text(&serial, "Pair");
        check("pair-dialog-tap", tapped, "");
        let paired = wait_for(&rx, 30, |e| match e {
            Ev::Paired(p) => Some(p.clone()),
            _ => None,
        });
        check("paired", paired.is_some(), format!("{paired:?}"));
        let linked = wait_for(&rx, 40, |e| match e {
            Ev::Link(d, true, how) => Some(format!("{d} via {how}")),
            _ => None,
        });
        check("link-up", linked.is_some(), format!("{linked:?}"));
        let status = dd.link_status();
        check("link-status", status.iter().any(|s| s.connected), format!("{status:?}"));

        adb(&serial, &["shell", "cmd notification post -t 'E2E title' e2etag 'Hello from the phone'"]);
        let n = wait_for(&rx, 15, |e| match e {
            Ev::Notif(n) if n.title == "E2E title" => Some(n.clone()),
            _ => None,
        });
        check("notification-forwarded", n.is_some(), n.as_ref().map(|n| format!("{} · {}", n.app_name, n.text)).unwrap_or_default());
        if let Some(n) = n {
            let r = dd.notification_dismiss(n.device.clone(), n.key.clone());
            std::thread::sleep(Duration::from_secs(2));
            let still = adb(&serial, &["shell", "dumpsys notification --noredact | sed -n '/Notification List:/,/Snoozed/p'"]).contains("Hello from the phone");
            check("notification-dismiss", r.is_ok() && !still, format!("{r:?}"));
        }
        while let Ok(ev) = rx.try_recv() {
            if let Ev::Link(d, c, why) = ev {
                println!("  link event: {d} connected={c} {why}");
            }
        }
        let apps = dd.list_apps(serial.clone(), false).unwrap_or_default();
        let me = apps.iter().find(|a| a.package == "za.co.hbit.droiddeck");
        check("app-names-icons", me.map(|a| a.label == "DroidDeck" && !a.icon_png.is_empty()).unwrap_or(false), format!("{:?}", me.map(|a| (&a.label, a.icon_png.len()))));
        // DroidDeck self-update over the link: background download, check, "ready" notification.
        match dd.update_companion(serial.clone(), apk.clone()) {
            Ok(id) if id > 0 => {
                let t = wait_transfer(&dd, id);
                std::thread::sleep(Duration::from_secs(2));
                let notifs = adb(&serial, &["shell", "dumpsys notification --noredact | sed -n '/Notification List:/,/Snoozed/p'"]);
                check("update-sent", t.state == TransferState::Done, format!("{} bytes {}", t.done_bytes, t.error));
                check("update-ready-notification", notifs.contains("DroidDeck update ready"), "");
            }
            other => check("update-sent", false, format!("{other:?}")),
        }
        // Speed test over every route (adb + companion link).
        struct Q;
        impl droiddeck_core::speedtest::SpeedTestListener for Q {
            fn on_progress(&self, _p: String, _d: u64, _t: u64, _m: f64) {}
        }
        let routes = dd.speed_routes(serial.clone());
        check("speed-routes", routes.len() >= 2 && routes.iter().any(|r| r.kind == "Companion link"), format!("{:?}", routes.iter().map(|r| format!("{}: {}", r.kind, r.detail)).collect::<Vec<_>>()));
        for r in &routes {
            let res = dd.run_speed_test(serial.clone(), r.id.clone(), 5, "e2e".into(), Arc::new(Q));
            check(&format!("speed-test {}", r.kind), res.as_ref().map(|x| x.upload_mbps > 0.0 && x.download_mbps > 0.0).unwrap_or(false),
                res.map(|x| format!("up {:.1} MB/s, down {:.1} MB/s, {:.0} ms", x.upload_mbps, x.download_mbps, x.latency_ms)).unwrap_or_else(|e| e.to_string()));
        }
        check("speed-history", dd.speed_history(10).len() >= routes.len(), "");

        let contacts = dd.contacts(serial.clone());
        if contacts.is_err() {
            println!("  link status: {:?}", dd.link_status());
        }
        check("contacts-over-link", contacts.is_ok(), format!("{:?}", contacts.map(|c| c.len())));

        // Wi-Fi file API: open our own link connection like the manager does, then use LinkFs.
        if let Some(p) = dd.pairings().into_iter().next() {
            let ident = droiddeck_core::link::tls::Identity::load_or_create(&tmp.join("data/identity"), "x").unwrap();
            let client = droiddeck_core::adb::AdbClient::new(5038);
            client.forward(&serial, "tcp:47399", "tcp:47100").unwrap();
            let conn = droiddeck_core::link::LinkConn::open(
                "127.0.0.1:47399".parse().unwrap(),
                true,
                &ident,
                vec![p.fingerprint.clone()],
                droiddeck_core::link::pb::Hello { desktop: true, name: "e2e".into(), ..Default::default() },
                Arc::new(|_| {}),
                Arc::new(|_| {}),
            );
            match conn {
                Ok(conn) => {
                    let lfs = droiddeck_core::link::fs::LinkFs { device_id: p.device_id.clone(), conn: conn.clone(), identity: ident.clone() };
                    let l = lfs.list("/storage/emulated/0/DroidDeckE2E/upload");
                    check("wifi-files-list", l.as_ref().map(|l| l.iter().any(|e| e.name == "b.txt")).unwrap_or(false), format!("{:?}", l.map(|l| l.len())));
                    let mut out = Vec::new();
                    let r = lfs.read_to("/storage/emulated/0/DroidDeckE2E/upload/sub/big.bin", &mut out, &mut |_, _| true);
                    check("wifi-files-read", r.is_ok() && out == big, format!("{:?}", r));
                    let r = lfs.write_from("/storage/emulated/0/DroidDeckE2E/viawifi.txt", &mut &b"over the link"[..], Some(13), 0, &mut |_, _| true);
                    let st = lfs.stat("/storage/emulated/0/DroidDeckE2E/viawifi.txt");
                    check("wifi-files-write", r.is_ok() && st.as_ref().map(|s| s.as_ref().map(|s| s.size) == Some(13)).unwrap_or(false), format!("{r:?} {st:?}"));
                    let vols = lfs.volumes();
                    check("wifi-volumes", vols.as_ref().map(|v| !v.is_empty()).unwrap_or(false), format!("{vols:?}"));

                    // Wi-Fi mirroring (screen capture) + accessibility remote control, no adb in the path.
                    let pkg = "za.co.hbit.droiddeck";
                    adb(&serial, &["shell", &format!("settings put secure enabled_accessibility_services {pkg}/{pkg}.ControlService; settings put secure accessibility_enabled 1")]);
                    adb(&serial, &["shell", "appops", "set", pkg, "SYSTEM_ALERT_WINDOW", "allow"]);
                    std::thread::sleep(Duration::from_secs(2));
                    let sink = Arc::new(CountSink { keys: AtomicUsize::new(0), packets: AtomicUsize::new(0), config: AtomicUsize::new(0), size: Mutex::new((0, 0)) });
                    let s2 = serial.clone();
                    let tapper = std::thread::spawn(move || tap_text(&s2, "Start") || tap_text(&s2, "Start now"));
                    let r = droiddeck_core::mirror::MirrorSession::start_link(conn.clone(), &ident, &format!("link:{}", p.device_id), MirrorOptions { max_size: 800, ..Default::default() }, sink.clone());
                    let _ = tapper.join();
                    match r {
                        Ok(sess) => {
                            let end = Instant::now() + Duration::from_secs(15);
                            while Instant::now() < end && sink.packets.load(Ordering::SeqCst) < 5 {
                                std::thread::sleep(Duration::from_millis(200));
                            }
                            let (w, h) = *sink.size.lock().unwrap();
                            check("wifi-mirror-video", w > 0 && sink.config.load(Ordering::SeqCst) >= 1 && sink.packets.load(Ordering::SeqCst) >= 1, format!("{w}x{h}, {} frames", sink.packets.load(Ordering::SeqCst)));
                            // Open the notification shade through the accessibility service and check it took effect.
                            let r = sess.press("notifications".into());
                            std::thread::sleep(Duration::from_secs(2));
                            let shade = adb(&serial, &["shell", "dumpsys window | grep -E 'mCurrentFocus|NotificationShade' | head -3"]);
                            check("wifi-control-global", r.is_ok() && shade.contains("NotificationShade"), shade.lines().next().unwrap_or("").trim());
                            let _ = sess.press("home".into());
                            let r = sess.touch(0, (w / 2) as i32, (h / 2) as i32, 1).and_then(|_| sess.touch(1, (w / 2) as i32, (h / 2) as i32, 0));
                            check("wifi-control-tap", r.is_ok(), format!("{r:?}"));
                            sess.stop();
                        }
                        Err(e) => check("wifi-mirror-video", false, e),
                    }
                    conn.close();
                }
                Err(e) => check("wifi-files-list", false, e),
            }
        }
        // Clipboard desktop → phone over the link (the phone sets its clipboard).
        let r = dd.link_status();
        check("link-permissions", r.iter().any(|s| s.permissions.iter().any(|p| p == "notifications")), format!("{:?}", r.first().map(|s| s.permissions.clone())));
    }

    let _ = dd.delete(serial.clone(), base.into());
    dd.shutdown();
    std::thread::sleep(Duration::from_millis(500));
    let busy = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], 5038).into(), Duration::from_millis(300)).is_ok();
    check("adb-5038-released", !busy, "");
    let _ = std::fs::remove_dir_all(&tmp);
    let fails = FAILS.load(Ordering::SeqCst);
    println!("{}", if fails == 0 { "ALL PASSED".to_string() } else { format!("{fails} FAILED") });
    std::process::exit(if fails == 0 { 0 } else { 1 });
}
