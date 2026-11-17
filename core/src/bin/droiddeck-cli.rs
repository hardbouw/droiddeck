//! Small CLI over droiddeck-core for testing without a UI.
//!   droiddeck-cli devices            watch the device list (Ctrl-C to stop)
//!   droiddeck-cli ls <serial> <path>
//!   droiddeck-cli pull <serial> <remote> <local-dir>
//!   droiddeck-cli push <serial> <local> <remote-dir>
//!   droiddeck-cli clip <serial> <text>
//!   droiddeck-cli install <serial> <apk>
//!   droiddeck-cli serve <serial>     WebDAV only, prints the URL
//!   droiddeck-cli pair               print a pairing URI and wait
//!   droiddeck-cli diag
//!   droiddeck-cli smoke              start + stop, check port 5038 is released

use droiddeck_core::db::{ClipEntry, Pairing};
use droiddeck_core::ffi::{CallInfo, MediaInfo, PhoneNotification};
use droiddeck_core::tracker::DeviceInfo;
use droiddeck_core::transfers::{TransferInfo, TransferState};
use droiddeck_core::{DroidDeck, EventListener};
use std::sync::Arc;
use std::time::Duration;

struct Printer;
impl EventListener for Printer {
    fn devices_changed(&self, devices: Vec<DeviceInfo>) {
        println!("--- {} device(s)", devices.len());
        for d in devices {
            println!(
                "{:<24} {:<20} {:<10} Android {:<4} battery {:>4} {:<6} {:?} {}",
                d.serial,
                d.name,
                d.model,
                d.android_version,
                d.battery_percent.map(|b| format!("{b}%")).unwrap_or_else(|| "-".into()),
                d.transport.label(),
                d.state,
                d.hint
            );
        }
    }
    fn transfer_updated(&self, t: TransferInfo) {
        if matches!(t.state, TransferState::Done | TransferState::Failed) {
            println!("transfer {} {:?} {} bytes {}", t.id, t.state, t.done_bytes, t.error);
        }
    }
    fn clipboard_received(&self, e: ClipEntry) {
        println!("clipboard from {}: {:?}", e.device, e.text);
    }
    fn notification_posted(&self, n: PhoneNotification) {
        println!("notification [{}] {}: {}", n.app_name, n.title, n.text);
    }
    fn notification_removed(&self, _d: String, _k: String) {}
    fn call_event(&self, c: CallInfo) {
        println!("call {:?} {}", c.state, c.caller);
    }
    fn media_changed(&self, m: MediaInfo) {
        println!("media {} – {} playing={}", m.artist, m.title, m.playing);
    }
    fn link_changed(&self, d: String, c: bool, detail: String) {
        println!("link {d} connected={c} {detail}");
    }
    fn paired(&self, p: Pairing) {
        println!("paired with {} ({})", p.name, p.device_id);
    }
    fn file_received(&self, path: String, from: String) {
        println!("received {path} from {from}");
    }
    fn log(&self, level: String, message: String) {
        eprintln!("[{level}] {message}");
    }
}

fn port_in_use(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("devices");
    let data = std::env::var("DROIDDECK_DATA").ok();
    let dd = DroidDeck::new(data, Arc::new(Printer)).expect("init");
    let a = |i: usize| args.get(i).cloned().unwrap_or_default();
    if cmd == "smoke" {
        let before_5037 = port_in_use(5037);
        dd.start().expect("start");
        assert!(port_in_use(5038), "adb server not listening on 5038");
        println!("adb server up on 5038 ({})", dd.adb_path());
        std::thread::sleep(Duration::from_secs(2));
        println!("{} device(s)", dd.devices().len());
        dd.shutdown();
        std::thread::sleep(Duration::from_millis(500));
        let after = port_in_use(5038);
        println!("5038 after shutdown: {}", if after { "STILL IN USE" } else { "free" });
        println!("5037 before/after: {before_5037}/{}", port_in_use(5037));
        std::process::exit(if after || before_5037 != port_in_use(5037) { 1 } else { 0 });
    }
    dd.start().expect("start");
    std::thread::sleep(Duration::from_millis(1500));
    let wait = |id: u64| loop {
        let t = dd.transfers().into_iter().find(|t| t.id == id);
        if let Some(t) = t {
            if !matches!(t.state, TransferState::Queued | TransferState::Running) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    match cmd {
        "devices" => loop {
            std::thread::sleep(Duration::from_secs(3600));
        },
        "ls" => match dd.list_dir(a(1), a(2)) {
            Ok(list) => list.iter().for_each(|e| println!("{} {:>12} {}", if e.is_dir { "d" } else { "-" }, e.size, e.name)),
            Err(e) => eprintln!("{e}"),
        },
        "pull" => wait(dd.pull(a(1), a(2), a(3)).expect("pull")),
        "push" => wait(dd.push(a(1), a(2), a(3)).expect("push")),
        "clip" => {
            dd.push_clipboard(a(1), a(2)).expect("clip");
            std::thread::sleep(Duration::from_secs(1));
        }
        "install" => println!("{}", dd.install_apk(a(1), a(2)).unwrap_or_else(|e| e.to_string())),
        "serve" => {
            println!("{}", dd.serve_webdav(a(1)).expect("serve"));
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
        "pair" => {
            let t = dd.start_pairing().expect("pair");
            println!("{}\nQR: {}\nDesktop cert {}", t.uri, t.qr_png_path, t.fingerprint);
            std::thread::sleep(Duration::from_secs(600));
        }
        "diag" => println!("{}", dd.diagnostics_report()),
        other => eprintln!("unknown command {other}"),
    }
    dd.shutdown();
}
