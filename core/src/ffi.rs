//! `DroidDeck`: the one object both desktop UIs talk to. Exported to Swift via
//! UniFFI; the GTK app uses it directly. All methods are blocking — call them
//! off the UI thread. Events arrive on background threads via `EventListener`.

use crate::adb::{AdbClient, AdbServer, DROIDDECK_ADB_PORT};
use crate::apps::{self, AppInfo};
use crate::clipboard::{ClipboardService, EchoGuard};
use crate::db::{self, ClipEntry, Db, Pairing, TransferLogEntry};
use crate::device::{self, DeviceState, StorageVolume, Transport};
use crate::error::{CoreError, Result};
use crate::files::{basename, AdbFs, FileEntry, PhoneFs};
use crate::link::fs::LinkFs;
use crate::link::manager::{LinkEvent, LinkManager};
use crate::link::pairing::{qr_png, PairingServer};
use crate::link::{pb, tls, Body};
use crate::mirror::{MirrorOptions, MirrorSession, MirrorSink};
use crate::mtp::{self, MtpFs};
use crate::phone::{self, MediaKey};
use crate::photos::{self, PhotoItem};
use crate::sync::{self, SyncAction, SyncDirection};
use crate::tracker::{DeviceInfo, DeviceTracker};
use crate::transfers::{ConflictPolicy, TransferInfo, TransferManager, TransferState};
use crate::webdav::{self, FsProvider, WebDavServer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};

// ---------------- exported records ----------------

#[derive(Debug, Clone, uniffi::Record)]
pub struct ContactInfo {
    pub name: String,
    pub phones: Vec<String>,
    pub emails: Vec<String>,
    pub organization: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PairingTicket {
    pub uri: String,
    pub qr_png_path: String,
    pub fingerprint: String,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct LinkStatus {
    pub device_id: String,
    pub name: String,
    pub fingerprint: String,
    pub connected: bool,
    pub via_usb: bool,
    /// How the link runs, e.g. "USB", "Wi-Fi adb 192.168.0.27", "Tailscale adb 100.x",
    /// "Wi-Fi 192.168.0.27" (direct), "Tailscale 100.x" (direct). Empty when down.
    pub route: String,
    pub address: String,
    pub adb_serial: String,
    pub last_error: String,
    /// `link::manager::error_kind` of `last_error` (WP2): reinstalled, pin_mismatch,
    /// refused, unreachable, timeout, other or empty.
    pub error_kind: String,
    pub permissions: Vec<String>,
    /// DroidDeck version on the phone (empty when not connected).
    pub app_version: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SyncPairInfo {
    pub id: i64,
    pub device: String,
    pub local_dir: String,
    pub remote_dir: String,
    pub direction: SyncDirection,
    pub auto_run: bool,
    /// SY3: when the pair last ran (unix seconds, 0 = never) and what happened, e.g.
    /// "auto: 3 copied" or "12 copied, 1 error: …".
    pub last_run: i64,
    pub last_result: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct EditSession {
    pub device: String,
    pub remote_path: String,
    pub local_path: String,
    pub uploads: u32,
    pub last_error: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MountInfo {
    pub device: String,
    pub url: String,
    pub mount_point: String,
}

/// Events from the core. Called on background threads.
/// Clipboard sync state of one phone, for its device card.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ClipSyncStatus {
    pub syncing: bool,
    pub text: String,
}

#[uniffi::export(with_foreign)]
pub trait EventListener: Send + Sync {
    fn devices_changed(&self, devices: Vec<DeviceInfo>);
    fn transfer_updated(&self, transfer: TransferInfo);
    /// A clip arrived from a phone. When `apply` is true the UI puts it on the
    /// desktop clipboard (auto-sync is on, or the user pulled or sent it).
    fn clipboard_received(&self, entry: ClipEntry, apply: bool);
    fn link_changed(&self, device: String, connected: bool, detail: String);
    fn paired(&self, pairing: Pairing);
    fn file_received(&self, path: String, from_device: String);
    fn log(&self, level: String, message: String);
}

// ---------------- logging ----------------

struct RingLogger {
    buf: Mutex<VecDeque<String>>,
    sink: Mutex<Option<Weak<dyn EventListener>>>,
    /// L10: `<data dir>/droiddeck.log`, about 2 MB plus one rotated copy.
    file: Mutex<Option<(PathBuf, Option<std::fs::File>)>>,
}

const LOG_FILE_MAX: u64 = 2 * 1024 * 1024;

impl RingLogger {
    fn set_file(&self, path: PathBuf) {
        *self.file.lock().unwrap() = Some((path, None));
    }

    fn write_file(&self, line: &str) {
        use std::io::Write;
        let mut g = self.file.lock().unwrap();
        let Some((path, f)) = g.as_mut() else { return };
        if f.is_none() {
            let mut o = std::fs::OpenOptions::new();
            o.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            *f = o.open(&*path).ok();
        }
        let Some(file) = f.as_mut() else { return };
        let _ = writeln!(file, "{line}");
        if file.metadata().map(|m| m.len() > LOG_FILE_MAX).unwrap_or(false) {
            *f = None;
            let _ = std::fs::rename(&*path, path.with_extension("log.1"));
        }
    }
}

static LOGGER: std::sync::OnceLock<&'static RingLogger> = std::sync::OnceLock::new();

impl log::Log for RingLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info || m.target().starts_with("droiddeck")
    }
    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!("{} {:5} {}", db::now(), r.level(), r.args());
        if std::env::var("DROIDDECK_LOG").is_ok() {
            eprintln!("{line}");
        }
        self.write_file(&line);
        {
            let mut b = self.buf.lock().unwrap();
            b.push_back(line);
            while b.len() > 500 {
                b.pop_front();
            }
        }
        if r.level() <= log::Level::Warn {
            if let Some(l) = self.sink.lock().unwrap().as_ref().and_then(|w| w.upgrade()) {
                l.log(r.level().to_string(), r.args().to_string());
            }
        }
    }
    fn flush(&self) {}
}

fn logger() -> &'static RingLogger {
    LOGGER.get_or_init(|| {
        let l: &'static RingLogger = Box::leak(Box::new(RingLogger { buf: Mutex::new(VecDeque::new()), sink: Mutex::new(None), file: Mutex::new(None) }));
        let _ = log::set_logger(l);
        log::set_max_level(log::LevelFilter::Info);
        l
    })
}

// ---------------- core ----------------

struct EditWatch {
    info: EditSession,
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<EditState>>,
}

/// What an edit session last agreed on with the phone (FM8).
#[derive(Default)]
struct EditState {
    /// The phone file's (size, mtime) after the last pull or save.
    phone: (u64, i64),
    /// The local copy's (size, mtime) at that moment.
    local: Option<(u64, i64)>,
}

/// A read-only copy being fetched for opening (FM7).
#[derive(Debug, Clone, uniffi::Record)]
pub struct OpenCopy {
    pub transfer_id: u64,
    pub local_path: String,
}

struct Mount {
    server: Option<WebDavServer>,
    mount_point: String,
    /// Held only to keep the FUSE session alive; dropping it unmounts.
    #[cfg(all(target_os = "linux", feature = "fuse"))]
    #[allow(dead_code)]
    fuse: Option<crate::fusefs::FuseMount>,
}

impl Mount {
    fn dav(server: WebDavServer, mount_point: String) -> Self {
        Mount {
            server: Some(server),
            mount_point,
            #[cfg(all(target_os = "linux", feature = "fuse"))]
            fuse: None,
        }
    }
    fn url(&self) -> String {
        self.server.as_ref().map(|s| s.url()).unwrap_or_else(|| format!("file://{}", self.mount_point))
    }
    fn stop(&self) {
        if let Some(s) = &self.server {
            s.stop();
        }
    }
}

pub(crate) struct Inner {
    data_dir: PathBuf,
    db: Arc<Db>,
    server: Mutex<AdbServer>,
    adb: AdbClient,
    listener: Arc<dyn EventListener>,
    tracker: Mutex<Option<Arc<DeviceTracker>>>,
    transfers: Arc<TransferManager>,
    clipboard: Mutex<Option<Arc<ClipboardService>>>,
    link: Mutex<Option<Arc<LinkManager>>>,
    pairing: Mutex<Option<PairingServer>>,
    mounts: Mutex<HashMap<String, Mount>>,
    edits: Mutex<HashMap<String, EditWatch>>,
    mtp: Mutex<HashMap<String, Arc<MtpFs>>>,
    /// Text we just wrote to a phone (its echo from the helper is dropped once).
    phone_echo: Mutex<EchoGuard>,
    /// Text we just handed to the desktop UI (its pasteboard report is dropped once).
    desktop_echo: Mutex<EchoGuard>,
    /// Until when a phone report counts as the answer to a manual pull.
    manual_pull: Mutex<Option<Instant>>,
    known_devices: Mutex<HashMap<String, DeviceState>>,
    /// hidden route serial → preferred serial of the same phone
    best_route: Mutex<HashMap<String, String>>,
    /// Sync pairs being planned or applied right now (SY1).
    sync_busy: Mutex<HashSet<i64>>,
    /// device id → the serial its link Connected event used (DV10).
    link_serials: Mutex<HashMap<String, String>>,
    /// Every serial seen → its phone id, so a vanished route can find the phone again.
    serial_phone: Mutex<HashMap<String, String>>,
    started: AtomicBool,
    stopping: Arc<AtomicBool>,
    identity: tls::Identity,
    desktop_id: String,
}

const NO_CONTACTS: &str = "DroidDeck on the phone may not read contacts. Allow Contacts in its permissions.";

struct SyncGuard<'a>(&'a Inner, i64);

impl Drop for SyncGuard<'_> {
    fn drop(&mut self) {
        self.0.sync_busy.lock().unwrap().remove(&self.1);
    }
}

#[derive(uniffi::Object)]
pub struct DroidDeck {
    inner: Arc<Inner>,
}

fn host_name() -> String {
    if cfg!(windows) {
        return std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "Desktop".into());
    }
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(".local").to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Desktop".into())
}

impl Inner {
    /// A temporary handle to the private adb server (never stops it on drop).
    fn srv(&self) -> AdbServer {
        let g = self.server.lock().unwrap();
        AdbServer::new(g.adb_path.clone(), g.port)
    }

    fn tracker(&self) -> Option<Arc<DeviceTracker>> {
        self.tracker.lock().unwrap().clone()
    }

    fn link(&self) -> Option<Arc<LinkManager>> {
        self.link.lock().unwrap().clone()
    }

    fn clip(&self) -> Option<Arc<ClipboardService>> {
        self.clipboard.lock().unwrap().clone()
    }

    fn setting_bool(&self, key: &str, default: bool) -> bool {
        self.db.get_setting(key).map(|v| v == "1" || v == "true").unwrap_or(default)
    }

    fn device_name(&self, serial: &str) -> String {
        self.tracker().and_then(|t| t.get(serial)).map(|d| d.name).unwrap_or_else(|| serial.to_string())
    }

    fn adb_ready(&self, serial: &str) -> bool {
        !serial.starts_with("link:") && !serial.starts_with("mtp:") && self.tracker().and_then(|t| t.get(serial)).map(|d| d.state == DeviceState::Device).unwrap_or(false)
    }

    /// Pick the filesystem for a device: MTP, adb, or the companion link.
    fn fs(&self, serial: &str) -> Result<Arc<dyn PhoneFs>> {
        let best = self.best(serial);
        let serial = best.as_str();
        if serial.starts_with("mtp:") {
            return self.mtp.lock().unwrap().get(serial).cloned().map(|f| f as Arc<dyn PhoneFs>).ok_or_else(|| CoreError::device("MTP device not open"));
        }
        if self.adb_ready(serial) {
            return Ok(Arc::new(AdbFs::new(self.adb.clone(), serial)));
        }
        if let Some(l) = self.link() {
            if let Some(conn) = l.conn_for_serial(serial) {
                let id = l.device_id_for_serial(serial).unwrap_or_else(|| conn.hello.device_id.clone());
                return Ok(Arc::new(LinkFs { device_id: id, conn, identity: self.identity.clone() }));
            }
        }
        Err(CoreError::device(format!("{serial} is not connected")))
    }

    /// A stable key for per-phone settings: the phone id, else its name.
    fn phone_key(&self, serial: &str) -> String {
        self.tracker()
            .and_then(|t| t.get(serial))
            .map(|d| if d.phone_id.is_empty() { d.name } else { d.phone_id })
            .unwrap_or_else(|| serial.to_string())
    }

    /// Copy or move phone items into `dest` on the phone, with a conflict policy (FM5).
    fn phone_copy_move(&self, serial: &str, paths: &[String], dest: &str, policy: ConflictPolicy, is_move: bool) -> Result<u32> {
        use crate::files::{check_move, copy_name, join, normalize, parent, part_name};
        let fs = self.fs(serial)?;
        let mut names: std::collections::HashSet<String> = fs.list(dest)?.into_iter().map(|e| e.name.to_lowercase()).collect();
        let mut n = 0;
        for p in paths {
            let name = basename(p);
            let same_dir = normalize(&parent(p)) == normalize(dest);
            if is_move && same_dir {
                continue;
            }
            let mut to = join(dest, &name);
            let exists = names.contains(&name.to_lowercase());
            let mut replace = false;
            if exists {
                match policy {
                    // A copy into its own folder is a duplicate.
                    _ if same_dir => to = join(dest, &copy_name(&name, &|c| names.contains(&c.to_lowercase()))),
                    ConflictPolicy::Skip => continue,
                    ConflictPolicy::KeepBoth | ConflictPolicy::SkipIdentical => to = join(dest, &copy_name(&name, &|c| names.contains(&c.to_lowercase()))),
                    ConflictPolicy::Replace => replace = true,
                }
            }
            check_move(p, &to)?;
            if is_move {
                if replace {
                    fs.move_replace(p, &to)?;
                } else {
                    fs.rename(p, &to)?;
                }
                let _ = fs.media_scan(p);
            } else if replace {
                // Copy next to it first; the old item goes only once the copy is complete.
                let tmp = part_name(&to);
                fs.copy(p, &tmp)?;
                if let Err(e) = fs.move_replace(&tmp, &to) {
                    let _ = fs.delete(&tmp);
                    return Err(e);
                }
            } else {
                fs.copy(p, &to)?;
            }
            let _ = fs.media_scan(&to);
            names.insert(basename(&to).to_lowercase());
            n += 1;
        }
        Ok(n)
    }

    /// Finds the phone's filesystem over its best route each time it is called,
    /// so transfer jobs follow the phone from USB to Wi-Fi and back (FT2).
    fn resolver(self: &Arc<Self>, serial: &str) -> crate::transfers::FsResolver {
        let w = Arc::downgrade(self);
        let serial = serial.to_string();
        Arc::new(move || w.upgrade().ok_or(CoreError::Cancelled)?.fs(&serial))
    }

    fn volumes(&self, serial: &str) -> Vec<StorageVolume> {
        if serial.starts_with("mtp:") {
            if let Ok(fs) = self.fs(serial) {
                return fs
                    .list("/")
                    .unwrap_or_default()
                    .into_iter()
                    .map(|e| StorageVolume { id: e.name.clone(), label: e.name.clone(), path: e.path, removable: false, total_bytes: 0, free_bytes: 0 })
                    .collect();
            }
        }
        if self.adb_ready(serial) {
            return device::list_volumes(&self.adb, serial).unwrap_or_default();
        }
        if let Some(l) = self.link() {
            if let Some(conn) = l.conn_for_serial(serial) {
                let lfs = LinkFs { device_id: String::new(), conn, identity: self.identity.clone() };
                if let Ok(v) = lfs.volumes() {
                    return v
                        .into_iter()
                        .map(|e| StorageVolume {
                            id: e.name.clone(),
                            label: if e.path == "/storage/emulated/0" { "Internal storage".into() } else { format!("SD card ({})", e.name) },
                            removable: e.path != "/storage/emulated/0",
                            path: e.path,
                            total_bytes: e.size,
                            free_bytes: e.mtime.max(0) as u64,
                        })
                        .collect();
                }
            }
        }
        vec![]
    }

    /// The fastest live connection to the same phone as `serial` (USB beats
    /// Wi-Fi adb beats the companion link). Unknown serials are returned as-is.
    fn best(&self, serial: &str) -> String {
        if let Some(b) = self.best_route.lock().unwrap().get(serial) {
            return b.clone();
        }
        // C10: a route that is gone (USB unplugged) follows the same phone to its
        // current route, so sync pairs and jobs keyed by the old serial keep working.
        let gone = self.tracker().map(|t| t.get(serial).map(|d| d.state != DeviceState::Device).unwrap_or(true)).unwrap_or(false);
        if gone {
            let id = self.serial_phone.lock().unwrap().get(serial).cloned();
            if let Some(id) = id {
                if let Some(d) = self.tracker().and_then(|t| t.snapshot().into_iter().find(|d| d.phone_id == id && d.state == DeviceState::Device)) {
                    return self.best_route.lock().unwrap().get(&d.serial).cloned().unwrap_or(d.serial);
                }
            }
        }
        serial.to_string()
    }

    fn on_devices(self: &Arc<Self>, raw: Vec<DeviceInfo>) {
        {
            let mut m = self.serial_phone.lock().unwrap();
            for d in raw.iter().filter(|d| !d.phone_id.is_empty()) {
                m.insert(d.serial.clone(), d.phone_id.clone());
            }
        }
        let list = crate::tracker::merge_routes(raw);
        {
            let mut map = self.best_route.lock().unwrap();
            map.clear();
            for d in &list {
                for r in &d.other_routes {
                    map.insert(r.clone(), d.serial.clone());
                }
            }
        }
        // Start/stop per-device services on state changes (only on the preferred route).
        let mut newly_ready = Vec::new();
        {
            let mut known = self.known_devices.lock().unwrap();
            let current: HashMap<String, DeviceState> = list.iter().map(|d| (d.serial.clone(), d.state)).collect();
            for (s, st) in &current {
                if *st == DeviceState::Device && known.get(s) != Some(&DeviceState::Device) && !s.starts_with("link:") && !s.starts_with("mtp:") {
                    newly_ready.push(s.clone());
                }
            }
            let gone: Vec<String> = known.keys().filter(|k| !current.contains_key(*k)).cloned().collect();
            for g in gone {
                if let Some(c) = self.clip() {
                    c.stop(&g);
                }
            }
            *known = current;
        }
        // Helpers on routes that are now hidden (Wi-Fi while USB is plugged in) stop.
        if let Some(c) = self.clip() {
            for d in &list {
                for r in &d.other_routes {
                    c.stop(r);
                }
            }
        }
        // While a phone is on USB, get Wi-Fi adb ready so unplugging switches over.
        for d in &list {
            if d.transport == Transport::Usb && newly_ready.contains(&d.serial) && self.setting_bool("wifi_fallback", true) {
                let me = Arc::clone(self);
                let serial = d.serial.clone();
                std::thread::spawn(move || me.prepare_wifi(&serial));
            }
        }
        self.listener.devices_changed(list);
        if !newly_ready.is_empty() && self.setting_bool("clip_auto", true) {
            let me = Arc::clone(self);
            std::thread::spawn(move || {
                for s in newly_ready {
                    if let Some(c) = me.clip() {
                        if let Err(e) = c.start(&s) {
                            log::warn!("clipboard helper on {s}: {e}");
                        }
                    }
                }
            });
        }
        if let Some(l) = self.link() {
            l.kick_if_needed();
        }
    }

    /// On USB: switch the phone's adbd to also listen on TCP 5555 and remember
    /// its Wi-Fi / Tailscale addresses, so it can be reached after unplugging.
    fn prepare_wifi(self: &Arc<Self>, serial: &str) {
        // Props (hardware serial) arrive shortly after the device appears.
        let mut phone_id = String::new();
        for _ in 0..30 {
            if let Some(d) = self.tracker().and_then(|t| t.get(serial)) {
                if !d.phone_id.is_empty() {
                    phone_id = d.phone_id;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        if phone_id.is_empty() {
            return;
        }
        let ips = self.adb.shell_ok(serial, "ip -4 -o addr show").map(|o| device::parse_reachable_ips(&o)).unwrap_or_default();
        if ips.is_empty() {
            return; // not on Wi-Fi
        }
        // Merge with what we knew, so an office plug-in (or Tailscale switched off)
        // doesn't forget the home or 100.x address (DV5).
        let key = format!("wifi_addrs.{phone_id}");
        let old = self.db.get_setting(&key).unwrap_or_default();
        let _ = self.db.set_setting(&key, &merge_addrs(&ips, &old));
        let port = self.adb.shell_ok(serial, "getprop service.adb.tcp.port").unwrap_or_default();
        if port.trim() != "5555" {
            // Restarts adbd once: USB drops for a second and comes straight back.
            match self.srv().run(&["-s", serial, "tcpip", "5555"]) {
                Ok(_) => log::info!("Wi-Fi adb ready on {} (port 5555)", ips.join(", ")),
                Err(e) => log::warn!("could not enable Wi-Fi adb: {e}"),
            }
        }
    }

    /// Reconnect Wi-Fi adb to phones that were prepared over USB and are now
    /// unplugged. Runs every 10 s; probes the port first so it never blocks long.
    fn wifi_reconnect_loop(self: Arc<Self>) {
        let mut next: HashMap<String, Instant> = HashMap::new();
        while !self.stopping.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(2));
            if !self.setting_bool("wifi_fallback", true) {
                continue;
            }
            let present: Vec<String> = self
                .tracker()
                .map(|t| t.snapshot().into_iter().filter(|d| d.state == DeviceState::Device && d.transport != Transport::Link).map(|d| d.phone_id).collect())
                .unwrap_or_default();
            for (key, addrs) in self.db.settings_with_prefix("wifi_addrs.") {
                let phone_id = key.trim_start_matches("wifi_addrs.").to_string();
                if present.contains(&phone_id) {
                    next.remove(&phone_id);
                    continue;
                }
                if next.get(&phone_id).map(|t| Instant::now() < *t).unwrap_or(false) {
                    continue;
                }
                next.insert(phone_id.clone(), Instant::now() + Duration::from_secs(10));
                if let Some(addr) = self.probe_wifi(&addrs, &phone_id) {
                    log::info!("switched {phone_id} to Wi-Fi ({addr})");
                }
            }
        }
    }

    /// Connects Wi-Fi adb to the first known address that answers: LAN addresses
    /// first, then Tailscale (100.64.0.0/10). Returns adb's answer.
    fn probe_wifi(&self, addrs: &str, phone_id: &str) -> Option<String> {
        let mut ips: Vec<&str> = addrs.split(',').filter(|s| !s.is_empty()).collect();
        ips.sort_by_key(|ip| is_tailscale(ip));
        for ip in ips {
            let Ok(addr) = format!("{ip}:5555").parse::<std::net::SocketAddr>() else { continue };
            if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).is_ok() {
                if let Ok(r) = phone::connect_wireless(&self.srv(), &addr.to_string()) {
                    // C6: legacy TCP adb can't prove which phone answered; check its serial
                    // and drop the connection when it's another device on this network.
                    let serial = addr.to_string();
                    let got = self.adb.shell_ok(&serial, "getprop ro.serialno").map(|s| s.trim().to_string()).unwrap_or_default();
                    if !phone_id.is_empty() && !got.is_empty() && got != phone_id {
                        log::warn!("{serial} is another phone ({got}, expected {phone_id}); disconnecting");
                        let _ = self.srv().run(&["disconnect", &serial]);
                        continue;
                    }
                    return Some(r);
                }
            }
        }
        None
    }

    /// A copy on a phone. `manual` (the phone's Send button, or the answer to a
    /// Pull) skips the echo guard and always reaches the desktop clipboard.
    fn on_phone_clip(self: &Arc<Self>, serial: &str, text: String, manual: bool) {
        if text.is_empty() {
            return;
        }
        let manual = manual || {
            let mut m = self.manual_pull.lock().unwrap();
            let pulled = m.map(|t| Instant::now() < t).unwrap_or(false);
            if pulled {
                *m = None;
            }
            pulled
        };
        if !manual && self.phone_echo.lock().unwrap().is_echo(&text) {
            return; // our own push coming back
        }
        let apply = manual || self.setting_bool("clip_auto", true);
        if apply {
            self.desktop_echo.lock().unwrap().wrote(&text);
        }
        // A repeat of the newest row isn't stored twice, but still goes to the desktop.
        let entry = match self.db.add_clip("phone", &self.device_name(serial), "text", &text, "") {
            Ok(Some(e)) => Some(e),
            _ => self.db.last_clip().ok().flatten().filter(|e| e.text == text),
        };
        if let Some(entry) = entry {
            self.listener.clipboard_received(entry, apply);
        }
    }

    /// Keeps one clipboard helper running on each ready phone's best adb route
    /// while auto-sync is on, and restarts it when it stops (CB3).
    fn clip_supervisor_loop(self: Arc<Self>) {
        let mut retry: HashMap<String, Instant> = HashMap::new();
        while !self.stopping.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(3));
            let Some(c) = self.clip() else { continue };
            if !self.setting_bool("clip_auto", true) {
                c.stop_all();
                continue;
            }
            let wanted: Vec<String> = self.phone_targets().into_iter().filter(|s| self.adb_ready(s)).collect();
            for s in c.running() {
                if !wanted.contains(&s) {
                    c.stop(&s);
                }
            }
            for s in wanted {
                if c.is_running(&s) || retry.get(&s).map(|t| Instant::now() < *t).unwrap_or(false) {
                    continue;
                }
                match c.start(&s) {
                    Ok(()) => {
                        retry.remove(&s);
                        log::info!("clipboard helper started on {s}");
                    }
                    Err(e) => {
                        retry.insert(s.clone(), Instant::now() + Duration::from_secs(15));
                        log::warn!("clipboard helper on {s}: {e}");
                    }
                }
            }
        }
    }

    /// Right after DroidDeck starts (Open With, Services, `droiddeck --send`),
    /// phones take a moment to appear: wait for one instead of failing (DV4).
    fn wait_for_phone(&self, max: Duration) -> Option<String> {
        let end = Instant::now() + max;
        loop {
            if let Some(s) = self.phone_targets().into_iter().next() {
                return Some(s);
            }
            if Instant::now() >= end || self.stopping.load(Ordering::SeqCst) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The best route of each connected phone, once per phone (CB2).
    fn phone_targets(&self) -> Vec<String> {
        let raw = self.tracker().map(|t| t.snapshot()).unwrap_or_default();
        crate::tracker::merge_routes(raw)
            .into_iter()
            .filter(|d| d.state == DeviceState::Device && !d.serial.starts_with("mtp:"))
            .map(|d| d.serial)
            .collect()
    }

    fn serial_for_link(&self, device_id: &str) -> String {
        // Prefer the adb serial if this phone is also on adb.
        if let Some(t) = self.tracker() {
            for d in t.snapshot() {
                if d.serial == format!("link:{device_id}") {
                    return d.serial;
                }
            }
        }
        if let Ok(p) = self.db.pairings() {
            if let Some(p) = p.into_iter().find(|p| p.device_id == device_id) {
                if !p.adb_serial.is_empty() && self.adb_ready(&p.adb_serial) {
                    return p.adb_serial;
                }
            }
        }
        format!("link:{device_id}")
    }

    fn on_link(self: &Arc<Self>, ev: LinkEvent) {
        match ev {
            LinkEvent::Connected { device_id, hello, via_usb, adb_serial } => {
                let serial = if !adb_serial.is_empty() { adb_serial } else { self.serial_for_link(&device_id) };
                if let Some(t) = self.tracker() {
                    if serial.starts_with("link:") {
                        let mut d = DeviceInfo::from_entry(&device::DeviceEntry {
                            serial: serial.clone(),
                            state: DeviceState::Device,
                            transport: Transport::Link,
                            model: Some(hello.model.clone()),
                            product: None,
                            device: None,
                            usb: None,
                            transport_id: None,
                        });
                        d.name = if hello.name.is_empty() { hello.model.clone() } else { hello.name.clone() };
                        d.manufacturer = hello.manufacturer.clone();
                        d.android_version = hello.android_version.clone();
                        d.link_connected = true;
                        t.upsert_synthetic(d);
                    } else {
                        t.update(&serial, |d| d.link_connected = true);
                    }
                }
                self.link_serials.lock().unwrap().insert(device_id.clone(), serial.clone());
                let route = if via_usb { link_route(true, "", Some(serial.clone())) } else { "Wi-Fi".into() };
                self.listener.link_changed(serial, true, route);
            }
            LinkEvent::Disconnected { device_id, reason } => {
                let synthetic = format!("link:{device_id}");
                if let Some(t) = self.tracker() {
                    t.remove_synthetic(&synthetic);
                    for d in t.snapshot() {
                        if d.link_connected && self.link().and_then(|l| l.device_id_for_serial(&d.serial)).as_deref() == Some(device_id.as_str()) {
                            t.update(&d.serial, |d| d.link_connected = false);
                        }
                    }
                }
                let serial = self.link_serials.lock().unwrap().remove(&device_id).unwrap_or(synthetic);
                self.listener.link_changed(serial, false, reason);
            }
            LinkEvent::Message { device_id, env } => self.on_link_message(&device_id, env),
        }
    }

    fn on_link_message(self: &Arc<Self>, device_id: &str, env: pb::Envelope) {
        let serial = self.serial_for_link(device_id);
        let Some(body) = env.body else { return };
        match body {
            // Sent with the phone's Send button or tile: always applied. Text only (D1).
            Body::Clipboard(c) => self.on_phone_clip(&serial, c.text, true),
            Body::Battery(b) => {
                if let Some(t) = self.tracker() {
                    t.update(&serial, |d| {
                        d.battery_percent = Some(b.level);
                        d.charging = b.charging;
                        d.battery_temp_c = Some(b.temperature_c);
                    });
                }
            }
            Body::FileOffer(f) => {
                let me = Arc::clone(self);
                std::thread::spawn(move || {
                    if let Err(e) = me.receive_offer(&serial, &f) {
                        log::warn!("receiving {} failed: {e}", f.name);
                    }
                });
            }
            _ => {}
        }
    }

    /// A file shared from the phone: copied through the transfer queue so it has
    /// progress, Cancel, Retry and a visible error (FT7). The phone's outbox copy
    /// is deleted once it has arrived.
    fn receive_offer(self: &Arc<Self>, serial: &str, f: &pb::FileOffer) -> Result<()> {
        let fs = self.fs(serial)?;
        let dir = dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_default()).join("DroidDeck");
        std::fs::create_dir_all(&dir)?;
        let id = self.transfers.pull_with(fs, Some(self.resolver(serial)), &f.path, &dir.to_string_lossy(), crate::transfers::ConflictPolicy::KeepBoth);
        // The outbox file has a time prefix ("1733300000000-name"); name the copy as the phone did.
        let wanted = if f.name.is_empty() { basename(&f.path) } else { f.name.replace('/', "_") };
        let wanted = crate::files::local_name(&wanted);
        let info = self.transfers.wait(id, Duration::from_secs(24 * 3600)).ok_or_else(|| CoreError::device("transfer vanished"))?;
        if info.state != TransferState::Done {
            return Err(CoreError::device(if info.error.is_empty() { format!("{:?}", info.state) } else { info.error }));
        }
        let mut target = PathBuf::from(&info.local_path);
        if target.file_name().map(|n| n.to_string_lossy() != wanted).unwrap_or(false) {
            let name = crate::files::copy_name_or_same(&wanted, &|n| dir.join(n).exists());
            let to = dir.join(name);
            if std::fs::rename(&target, &to).is_ok() {
                target = to;
            }
        }
        if f.path.contains("/outbox/") {
            if let Ok(fs) = self.fs(serial) {
                let _ = fs.delete(&f.path);
            }
        }
        self.listener.file_received(target.to_string_lossy().into_owned(), self.device_name(serial));
        Ok(())
    }

    fn link_send(&self, serial: &str, body: Body) -> Result<()> {
        let l = self.link().ok_or_else(|| CoreError::link("link not started"))?;
        let c = l.conn_for_serial(serial).ok_or_else(|| CoreError::link("companion app not connected for this device"))?;
        c.send(body)
    }

    fn link_request(&self, serial: &str, body: Body, timeout: Duration) -> Result<pb::Envelope> {
        let l = self.link().ok_or_else(|| CoreError::link("link not started"))?;
        let c = l.conn_for_serial(serial).ok_or_else(|| CoreError::link("companion app not connected for this device"))?;
        c.request(body, timeout)
    }

    fn push_clip_to(self: &Arc<Self>, serial: &str, text: &str) -> Result<()> {
        let serial = &self.best(serial);
        self.phone_echo.lock().unwrap().wrote(text);
        if self.adb_ready(serial) {
            if let Some(c) = self.clip() {
                return c.set_text(serial, text);
            }
        }
        self.link_send(serial, Body::Clipboard(pb::ClipboardUpdate { text: text.to_string(), image_png: vec![], ts: db::now_ms() }))
    }

    /// The phone's best adb route, or a clear error when only the companion link
    /// is up (AP3: install, uninstall, backup and open need adb).
    fn adb_serial_for_apps(&self, serial: &str) -> std::result::Result<String, CoreError> {
        let s = self.best(serial);
        if self.adb_ready(&s) {
            Ok(s)
        } else {
            Err(CoreError::unsupported("This needs USB or wireless debugging (adb); the Wi-Fi link alone can't install, uninstall, back up or open apps"))
        }
    }

    /// Remember a sync run's outcome for the pair list (SY3).
    fn record_sync(&self, id: i64, auto: bool, done: usize, errors: &[String], err: Option<&str>) {
        let what = match err {
            Some(e) => format!("failed: {e}"),
            None if errors.is_empty() => format!("{done} change(s)"),
            None => format!("{} change(s), {} error(s): {}", done.saturating_sub(errors.len()), errors.len(), errors[0]),
        };
        let text = format!("{}{what}", if auto { "auto: " } else { "" });
        let _ = self.db.set_setting(&format!("sync_last.{id}"), &format!("{}|{text}", db::now()));
    }

    fn sync_last(&self, id: i64) -> (i64, String) {
        self.db
            .get_setting(&format!("sync_last.{id}"))
            .and_then(|v| v.split_once('|').map(|(t, r)| (t.parse().unwrap_or(0), r.to_string())))
            .unwrap_or((0, String::new()))
    }

    /// Marks a sync pair busy until the guard is dropped; `None` if it already is.
    fn sync_lock(&self, id: i64) -> Option<SyncGuard<'_>> {
        self.sync_busy.lock().unwrap().insert(id).then_some(SyncGuard(self, id))
    }

    fn auto_import_loop(self: Arc<Self>) {
        let mut last = Instant::now() - Duration::from_secs(3600);
        while !self.stopping.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(2));
            if last.elapsed() < Duration::from_secs(300) {
                continue;
            }
            last = Instant::now();
            let Ok(pairs) = self.db.sync_pairs() else { continue };
            for (id, device, local, remote, dir, auto) in pairs {
                if !auto {
                    continue;
                }
                let Some(_busy) = self.sync_lock(id) else { continue };
                let Ok(fs) = self.fs(&device) else { continue };
                let snap = sync::snapshot_path(&self.data_dir, id);
                let dir = SyncDirection::parse(&dir);
                match sync::plan(&*fs, Path::new(&local), &remote, dir, &snap) {
                    Ok(actions) => {
                        let safe: Vec<SyncAction> = actions.into_iter().filter(|a| !a.needs_review).collect();
                        if !safe.is_empty() {
                            log::info!("auto-sync pair {id}: {} actions", safe.len());
                            match sync::apply(&*fs, Path::new(&local), &remote, &safe, &snap) {
                                Ok(errs) => {
                                    errs.iter().for_each(|e| log::warn!("auto-sync pair {id}: {e}"));
                                    self.record_sync(id, true, safe.len(), &errs, None);
                                }
                                Err(e) => {
                                    log::warn!("auto-sync pair {id}: {e}");
                                    self.record_sync(id, true, 0, &[], Some(&e.to_string()));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        log::warn!("auto-sync pair {id}: {e}");
                        self.record_sync(id, true, 0, &[], Some(&e.to_string()));
                    }
                }
            }
        }
    }
}

impl LinkManager {
    /// Cheap hook used on device-list changes: a cable appearing should upgrade the link promptly.
    pub fn kick_if_needed(&self) {
        self.kick();
    }
}

struct DeviceFsProvider {
    inner: Weak<Inner>,
    serial: String,
}

impl FsProvider for DeviceFsProvider {
    fn fs(&self) -> Option<Arc<dyn PhoneFs>> {
        self.inner.upgrade()?.fs(&self.serial).ok()
    }
    fn volumes(&self) -> Vec<StorageVolume> {
        self.inner.upgrade().map(|i| i.volumes(&self.serial)).unwrap_or_default()
    }
}

fn unix(t: SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[uniffi::export]
impl DroidDeck {
    /// Create the core. `data_dir` defaults to the OS data dir
    /// (~/Library/Application Support/DroidDeck or ~/.local/share/droiddeck).
    #[uniffi::constructor]
    pub fn new(data_dir: Option<String>, listener: Arc<dyn EventListener>) -> std::result::Result<Arc<Self>, CoreError> {
        let lg = logger();
        let data_dir = data_dir.map(PathBuf::from).unwrap_or_else(db::default_data_dir);
        std::fs::create_dir_all(&data_dir)?;
        tidy_data_dir(&data_dir);
        lg.set_file(data_dir.join("droiddeck.log"));
        let db = Arc::new(Db::open(&data_dir)?);
        let server = AdbServer::locate(DROIDDECK_ADB_PORT)?;
        let identity = tls::Identity::load_or_create(&data_dir.join("identity"), &format!("DroidDeck {}", host_name()))?;
        let desktop_id = match db.get_setting("desktop_id") {
            Some(id) => id,
            None => {
                let id = format!("desk-{}", hex::encode(rand::random::<[u8; 6]>()));
                db.set_setting("desktop_id", &id)?;
                id
            }
        };
        if let Some(l) = db.get_setting("language") {
            crate::i18n::set_lang(if l == "af" { crate::i18n::Lang::Af } else { crate::i18n::Lang::En });
        } else {
            crate::i18n::set_lang(crate::i18n::detect_from_env());
        }
        let l2 = Arc::clone(&listener);
        let transfers = TransferManager::new(Arc::clone(&db), Arc::new(move |t| l2.transfer_updated(t)));
        let inner = Arc::new(Inner {
            data_dir,
            db,
            adb: AdbClient::new(server.port),
            server: Mutex::new(server),
            listener,
            tracker: Mutex::new(None),
            transfers,
            clipboard: Mutex::new(None),
            link: Mutex::new(None),
            pairing: Mutex::new(None),
            mounts: Mutex::new(HashMap::new()),
            edits: Mutex::new(HashMap::new()),
            mtp: Mutex::new(HashMap::new()),
            phone_echo: Mutex::new(EchoGuard::default()),
            desktop_echo: Mutex::new(EchoGuard::default()),
            manual_pull: Mutex::new(None),
            known_devices: Mutex::new(HashMap::new()),
            best_route: Mutex::new(HashMap::new()),
            sync_busy: Mutex::new(HashSet::new()),
            link_serials: Mutex::new(HashMap::new()),
            serial_phone: Mutex::new(HashMap::new()),
            started: AtomicBool::new(false),
            stopping: Arc::new(AtomicBool::new(false)),
            identity,
            desktop_id,
        });
        let weak_listener: Weak<dyn EventListener> = Arc::downgrade(&inner.listener);
        *lg.sink.lock().unwrap() = Some(weak_listener);
        Ok(Arc::new(Self { inner }))
    }

    /// Start the private adb server (port 5038), device tracking, transfers,
    /// clipboard helper management and the companion link manager.
    pub fn start(&self) -> std::result::Result<(), CoreError> {
        let inner = &self.inner;
        if inner.started.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        {
            let mut tmp = inner.srv();
            let r = tmp.start();
            tmp.detach(); // the running server is owned by `inner.server`
            if let Err(e) = r {
                // Keep going: the tracker retries, e.g. after the user allows USB access.
                log::warn!("{e}");
                inner.listener.log("WARN".into(), e.to_string());
            }
            inner.server.lock().unwrap().mark_started();
        }
        let weak = Arc::downgrade(inner);
        let tracker = DeviceTracker::new(
            inner.adb.clone(),
            Arc::new(move |list| {
                if let Some(i) = weak.upgrade() {
                    i.on_devices(list);
                }
            }),
        );
        let weak = Arc::downgrade(inner);
        tracker.start(Arc::new(move || {
            weak.upgrade()
                .map(|i| {
                    let mut tmp = i.srv();
                    let ok = tmp.start().is_ok();
                    tmp.detach();
                    ok
                })
                .unwrap_or(false)
        }));
        *inner.tracker.lock().unwrap() = Some(tracker);

        let weak = Arc::downgrade(inner);
        let clip = ClipboardService::new(
            inner.adb.clone(),
            Arc::new(move |serial, text| {
                if let Some(i) = weak.upgrade() {
                    i.on_phone_clip(serial, text, false);
                }
            }),
        );
        *inner.clipboard.lock().unwrap() = Some(clip);

        let weak = Arc::downgrade(inner);
        let weak2 = Arc::downgrade(inner);
        let link = LinkManager::new(
            inner.identity.clone(),
            inner.desktop_id.clone(),
            host_name(),
            Arc::clone(&inner.db),
            inner.adb.clone(),
            Arc::new(move |ev| {
                if let Some(i) = weak.upgrade() {
                    i.on_link(ev);
                }
            }),
            Arc::new(move || {
                // Only each phone's fastest adb route, so the link follows USB/Wi-Fi switches.
                weak2
                    .upgrade()
                    .and_then(|i| i.tracker())
                    .map(|t| {
                        crate::tracker::merge_routes(t.snapshot())
                            .into_iter()
                            .filter(|d| !d.serial.starts_with("link:") && !d.serial.starts_with("mtp:"))
                            .map(|d| (d.serial, d.state))
                            .collect()
                    })
                    .unwrap_or_default()
            }),
        );
        link.start();
        *inner.link.lock().unwrap() = Some(link);

        let me = Arc::clone(inner);
        std::thread::Builder::new().name("dd-autosync".into()).spawn(move || me.auto_import_loop())?;
        let me = Arc::clone(inner);
        std::thread::Builder::new().name("dd-wifi-fallback".into()).spawn(move || me.wifi_reconnect_loop())?;
        let me = Arc::clone(inner);
        std::thread::Builder::new().name("dd-clip-supervisor".into()).spawn(move || me.clip_supervisor_loop())?;
        log::info!("DroidDeck core started (adb {} on port {})", inner.server.lock().unwrap().adb_path.display(), DROIDDECK_ADB_PORT);
        Ok(())
    }

    /// Stop everything and kill DroidDeck's adb server on 5038 (5037 is never touched).
    pub fn shutdown(&self) {
        let inner = &self.inner;
        inner.stopping.store(true, Ordering::SeqCst);
        for (_, w) in inner.edits.lock().unwrap().drain() {
            w.stop.store(true, Ordering::SeqCst);
        }
        for (_, m) in inner.mounts.lock().unwrap().drain() {
            if m.server.is_some() {
                let _ = webdav::unmount(&m.mount_point, &m.url());
            }
            m.stop();
        }
        if let Some(p) = inner.pairing.lock().unwrap().take() {
            p.stop();
        }
        if let Some(l) = inner.link.lock().unwrap().take() {
            l.stop();
        }
        if let Some(c) = inner.clipboard.lock().unwrap().take() {
            c.stop_all();
        }
        // C16: stop the adb server before joining threads that may sit in adb reads,
        // so quitting can't hang on them.
        inner.server.lock().unwrap().stop();
        inner.transfers.stop();
        if let Some(t) = inner.tracker.lock().unwrap().take() {
            t.stop();
        }
        inner.mtp.lock().unwrap().clear();
        inner.started.store(false, Ordering::SeqCst);
    }

    pub fn version(&self) -> String {
        build_version()
    }

    pub fn data_dir(&self) -> String {
        self.inner.data_dir.to_string_lossy().into_owned()
    }

    pub fn adb_path(&self) -> String {
        self.inner.server.lock().unwrap().adb_path.to_string_lossy().into_owned()
    }

    // ---------- devices ----------

    /// Devices, one row per phone (its fastest connection; see `other_routes`).
    pub fn devices(&self) -> Vec<DeviceInfo> {
        crate::tracker::merge_routes(self.inner.tracker().map(|t| t.snapshot()).unwrap_or_default())
    }

    /// The connection currently used for this phone (the fastest one).
    pub fn best_route(&self, serial: String) -> String {
        self.inner.best(&serial)
    }

    pub fn refresh_battery(&self, serial: String) {
        if let Some(t) = self.inner.tracker() {
            t.refresh_battery(&serial);
        }
    }

    pub fn volumes(&self, serial: String) -> Vec<StorageVolume> {
        let serial = self.inner.best(&serial);
        self.inner.volumes(&serial)
    }

    // ---------- files ----------

    pub fn list_dir(&self, serial: String, path: String) -> std::result::Result<Vec<FileEntry>, CoreError> {
        self.inner.fs(&serial)?.list(&path)
    }

    /// Files and folders under `root` whose name contains `query` (FM2). Over
    /// adb this asks Android's media index (seconds); `thorough` walks every
    /// folder instead (finds files in `.nomedia` folders too, about a minute on
    /// a full phone). Over the DroidDeck app the phone searches itself.
    pub fn search_files(&self, serial: String, root: String, query: String, limit: u32, thorough: bool) -> std::result::Result<Vec<FileEntry>, CoreError> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(vec![]);
        }
        let fs = self.inner.fs(&serial)?;
        let limit = limit.clamp(1, 5000) as usize;
        let mut v = if thorough { fs.search_thorough(&root, q, limit)? } else { fs.search(&root, q, limit, &|| false)? };
        crate::files::sort_entries(&mut v);
        Ok(v)
    }

    pub fn stat(&self, serial: String, path: String) -> std::result::Result<Option<FileEntry>, CoreError> {
        self.inner.fs(&serial)?.stat(&path)
    }

    pub fn mkdir(&self, serial: String, path: String) -> std::result::Result<(), CoreError> {
        self.inner.fs(&serial)?.mkdir(&path)
    }

    pub fn rename(&self, serial: String, from: String, to: String) -> std::result::Result<(), CoreError> {
        self.inner.fs(&serial)?.rename(&from, &to)
    }

    pub fn duplicate(&self, serial: String, path: String) -> std::result::Result<String, CoreError> {
        self.inner.fs(&serial)?.duplicate(&path)
    }

    /// Copy phone items into another phone folder (FM5). Returns how many were copied.
    pub fn copy_items(&self, serial: String, paths: Vec<String>, dest_dir: String, policy: ConflictPolicy) -> std::result::Result<u32, CoreError> {
        self.inner.phone_copy_move(&serial, &paths, &dest_dir, policy, false)
    }

    /// Move phone items into another phone folder (FM5). Returns how many were moved.
    pub fn move_items(&self, serial: String, paths: Vec<String>, dest_dir: String, policy: ConflictPolicy) -> std::result::Result<u32, CoreError> {
        self.inner.phone_copy_move(&serial, &paths, &dest_dir, policy, true)
    }

    /// The names among `paths` that already exist in phone folder `dest_dir`.
    pub fn phone_conflicts(&self, serial: String, paths: Vec<String>, dest_dir: String) -> std::result::Result<Vec<String>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let here: std::collections::HashSet<String> = fs.list(&dest_dir)?.into_iter().map(|e| e.name.to_lowercase()).collect();
        Ok(paths
            .iter()
            .filter(|p| crate::files::normalize(&crate::files::parent(p)) != crate::files::normalize(&dest_dir))
            .map(|p| basename(p))
            .filter(|n| here.contains(&n.to_lowercase()))
            .collect())
    }

    /// Fetch a read-only copy for opening, through the transfer queue (progress,
    /// Cancel). Open `local_path` when the transfer is Done (FM7).
    pub fn open_copy(&self, serial: String, remote_path: String) -> std::result::Result<OpenCopy, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let key = format!("{serial}|{remote_path}");
        let dir = self.inner.data_dir.join("open").join(hex::encode(sha2_short(&key)));
        std::fs::create_dir_all(&dir)?;
        let local = dir.join(crate::files::local_name(&basename(&remote_path)));
        let id = self.inner.transfers.pull_with(fs, Some(self.inner.resolver(&serial)), &remote_path, &dir.to_string_lossy(), ConflictPolicy::Replace);
        Ok(OpenCopy { transfer_id: id, local_path: local.to_string_lossy().into_owned() })
    }

    pub fn delete(&self, serial: String, path: String) -> std::result::Result<(), CoreError> {
        self.inner.fs(&serial)?.delete(&path)
    }

    /// Copy a local file/folder into a phone folder, replacing same-named
    /// files. Returns the transfer id. UIs ask first with `push_conflicts` and
    /// use `push_many`.
    pub fn push(&self, serial: String, local_path: String, remote_dir: String) -> std::result::Result<u64, CoreError> {
        Ok(self.push_many(serial, vec![local_path], remote_dir, ConflictPolicy::Replace)?[0])
    }

    /// Copy a phone file/folder into a local folder; a same-named item there is
    /// kept and the copy gets a new name (C13). Returns the transfer id.
    pub fn pull(&self, serial: String, remote_path: String, local_dir: String) -> std::result::Result<u64, CoreError> {
        Ok(self.pull_many(serial, vec![remote_path], local_dir, ConflictPolicy::KeepBoth)?[0])
    }

    /// The names among `local_paths` that already exist in phone folder `remote_dir` (FT1).
    pub fn push_conflicts(&self, serial: String, local_paths: Vec<String>, remote_dir: String) -> std::result::Result<Vec<String>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let names: std::collections::HashSet<String> = fs.list(&remote_dir).map(|v| v.into_iter().map(|e| e.name.to_lowercase()).collect()).unwrap_or_default();
        Ok(local_paths
            .iter()
            .filter_map(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|n| names.contains(&n.to_lowercase()))
            .collect())
    }

    /// The names among `remote_paths` that already exist in local folder `local_dir` (FT1).
    pub fn pull_conflicts(&self, remote_paths: Vec<String>, local_dir: String) -> Vec<String> {
        remote_paths.iter().map(|p| basename(p)).filter(|n| Path::new(&local_dir).join(crate::files::local_name(n)).exists()).collect()
    }

    /// Copy local files/folders into a phone folder with a conflict policy.
    /// Jobs follow the phone to its best route (FT2). Returns the transfer ids.
    pub fn push_many(&self, serial: String, local_paths: Vec<String>, remote_dir: String, policy: ConflictPolicy) -> std::result::Result<Vec<u64>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let resolve = self.inner.resolver(&serial);
        Ok(local_paths.iter().map(|p| self.inner.transfers.push_with(Arc::clone(&fs), Some(resolve.clone()), p, &remote_dir, policy)).collect())
    }

    /// Copy phone files/folders into a local folder with a conflict policy.
    pub fn pull_many(&self, serial: String, remote_paths: Vec<String>, local_dir: String, policy: ConflictPolicy) -> std::result::Result<Vec<u64>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let resolve = self.inner.resolver(&serial);
        Ok(remote_paths.iter().map(|p| self.inner.transfers.pull_with(Arc::clone(&fs), Some(resolve.clone()), p, &local_dir, policy)).collect())
    }

    pub fn transfers(&self) -> Vec<TransferInfo> {
        self.inner.transfers.list()
    }

    pub fn cancel_transfer(&self, id: u64) {
        self.inner.transfers.cancel(id)
    }

    pub fn retry_transfer(&self, id: u64) -> Option<u64> {
        self.inner.transfers.retry(id)
    }

    pub fn clear_finished_transfers(&self) {
        self.inner.transfers.clear_finished()
    }

    pub fn transfer_log(&self, limit: u32) -> Vec<TransferLogEntry> {
        self.inner.db.transfer_log(limit).unwrap_or_default()
    }

    pub fn clear_transfer_log(&self) {
        let _ = self.inner.db.clear_transfer_log();
    }

    /// Send files to the phone's send folder (setting `send_folder`, default
    /// Download/DroidDeck; share sheet / "Send to phone"). Same names are kept
    /// side by side. The phone is told how many arrived and how many failed (FT8).
    pub fn send_to_phone(&self, serial: String, paths: Vec<String>) -> std::result::Result<Vec<u64>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let dir = self.inner.db.get_setting("send_folder").filter(|d| d.starts_with('/')).unwrap_or_else(|| "/storage/emulated/0/Download/DroidDeck".into());
        fs.mkdir(&dir)?;
        let ids = self.push_many(serial.clone(), paths.clone(), dir.clone(), ConflictPolicy::KeepBoth)?;
        let inner = Arc::clone(&self.inner);
        let ids2 = ids.clone();
        let n = paths.len();
        std::thread::spawn(move || {
            let done = ids2
                .iter()
                .filter(|id| inner.transfers.wait(**id, Duration::from_secs(24 * 3600)).map(|i| i.state == TransferState::Done).unwrap_or(false))
                .count();
            let shown = dir.trim_start_matches("/storage/emulated/0/");
            let text = if done == n { format!("{n} file(s) saved to {shown}") } else { format!("{done} of {n} file(s) saved to {shown}; {} failed", n - done) };
            if done < n {
                log::warn!("send to phone: {text}");
            }
            if inner.adb_ready(&serial) {
                let _ = phone::post_notification(&inner.adb, &serial, "Received from desktop", &text);
            } else {
                let _ = inner.link_send(&serial, Body::PhoneCommand(pb::PhoneCommand { kind: pb::phone_command::Kind::ShowText as i32, arg: text }));
            }
        });
        Ok(ids)
    }

    /// Pull a phone file to a temp folder and push it back whenever it changes
    /// locally. Returns the local path for the UI to open.
    pub fn edit_in_place(&self, serial: String, remote_path: String) -> std::result::Result<String, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let st = fs.stat(&remote_path)?.ok_or_else(|| CoreError::device("file not found"))?;
        if st.is_dir {
            return Err(CoreError::device("can't edit a folder"));
        }
        let key = format!("{serial}|{remote_path}");
        let md = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok().map(unix).unwrap_or(0)));
        let existing = self.inner.edits.lock().unwrap().get(&key).map(|w| (w.info.local_path.clone(), w.state.clone(), w.stop.clone()));
        if let Some((local, state, stop)) = existing {
            let st_now = (st.size, st.mtime);
            let (phone, synced_local) = {
                let g = state.lock().unwrap();
                (g.phone, g.local)
            };
            if st_now == phone {
                return Ok(local);
            }
            // The phone's file changed since we fetched it (FM8): start again
            // from the phone's version; unsaved local changes are kept aside.
            stop.store(true, Ordering::SeqCst);
            self.inner.edits.lock().unwrap().remove(&key);
            let local = PathBuf::from(local);
            if md(&local) != synced_local && local.exists() {
                let dir = local.parent().map(Path::to_path_buf).unwrap_or_default();
                let name = crate::files::local_name(&basename(&remote_path));
                let (stem, ext) = match name.rfind('.') {
                    Some(i) if i > 0 => (name[..i].to_string(), name[i..].to_string()),
                    _ => (name.clone(), String::new()),
                };
                let kept = dir.join(format!("{stem} (my changes){ext}"));
                let _ = std::fs::rename(&local, &kept);
                log::warn!("{remote_path} changed on the phone; your unsaved copy is at {}", kept.display());
            }
        }
        let dir = self.inner.data_dir.join("edit").join(hex::encode(sha2_short(&key)));
        std::fs::create_dir_all(&dir)?;
        let local = dir.join(crate::files::local_name(&basename(&remote_path)));
        let mut f = std::fs::File::create(&local)?;
        fs.read_to(&remote_path, &mut f, &mut |_, _| true)?;
        drop(f);
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(EditState { phone: (st.size, st.mtime), local: md(&local) }));
        let info = EditSession { device: serial.clone(), remote_path: remote_path.clone(), local_path: local.to_string_lossy().into_owned(), uploads: 0, last_error: String::new() };
        self.inner.edits.lock().unwrap().insert(key.clone(), EditWatch { info: info.clone(), stop: stop.clone(), state: state.clone() });
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new().name("dd-edit".into()).spawn(move || {
            let md = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.len(), m.modified().ok().map(unix).unwrap_or(0)));
            let mut last = md(&local);
            let started = Instant::now();
            // After a failed save: try again with growing pauses (C14).
            let mut backoff = Duration::ZERO;
            let mut next_try = Instant::now();
            while !stop.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(12 * 3600) {
                std::thread::sleep(Duration::from_millis(800));
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let now = md(&local);
                if now.is_none() || now == last || Instant::now() < next_try {
                    continue;
                }
                // Wait for the editor to finish writing.
                std::thread::sleep(Duration::from_millis(700));
                let settled = md(&local);
                if settled != now {
                    continue;
                }
                let r = inner.fs(&serial).and_then(|fs| {
                    let mut f = std::fs::File::open(&local)?;
                    let size = f.metadata()?.len();
                    // Never replace a phone file that changed since we fetched it (FM8):
                    // the save goes next to it instead.
                    let phone_now = fs.stat(&remote_path)?.map(|e| (e.size, e.mtime));
                    let expected = state.lock().unwrap().phone;
                    let target = if phone_now.is_some() && phone_now != Some(expected) {
                        let dir = crate::files::parent(&remote_path);
                        let names: std::collections::HashSet<String> = fs.list(&dir).map(|v| v.into_iter().map(|e| e.name).collect()).unwrap_or_default();
                        let t = crate::files::join(&dir, &crate::files::copy_name(&basename(&remote_path), &|n| names.contains(n)));
                        log::warn!("{remote_path} changed on the phone; saved your version as {t}");
                        t
                    } else {
                        remote_path.clone()
                    };
                    fs.write_from(&target, &mut f, Some(size), db::now(), &mut |_, _| true)?;
                    let _ = fs.media_scan(&target);
                    if target == remote_path {
                        if let Ok(Some(e)) = fs.stat(&remote_path) {
                            let mut g = state.lock().unwrap();
                            g.phone = (e.size, e.mtime);
                            g.local = settled;
                        }
                        Ok(())
                    } else {
                        Err(CoreError::device(format!("the phone's copy changed; your version was saved as {}", basename(&target))))
                    }
                });
                // Only a save that reached the phone counts as saved (C14).
                let saved_aside = matches!(&r, Err(e) if e.to_string().contains("was saved as"));
                match &r {
                    _ if saved_aside => {
                        last = settled;
                        backoff = Duration::ZERO;
                    }
                    Ok(()) => {
                        last = settled;
                        backoff = Duration::ZERO;
                    }
                    Err(_) => {
                        backoff = (backoff * 2).clamp(Duration::from_secs(2), Duration::from_secs(60));
                        next_try = Instant::now() + backoff;
                    }
                }
                if let Some(w) = inner.edits.lock().unwrap().get_mut(&key) {
                    match r {
                        Ok(()) => {
                            w.info.uploads += 1;
                            w.info.last_error.clear();
                            log::info!("saved {} back to the phone", remote_path);
                        }
                        Err(e) => {
                            w.info.last_error = e.to_string();
                            log::warn!("edit-in-place upload of {remote_path} failed: {e}");
                        }
                    }
                }
            }
            // Remove our own entry only, not a newer session for the same file.
            let mut edits = inner.edits.lock().unwrap();
            if edits.get(&key).map(|w| Arc::ptr_eq(&w.stop, &stop)).unwrap_or(false) {
                edits.remove(&key);
            }
        })?;
        Ok(info.local_path)
    }

    pub fn edit_sessions(&self) -> Vec<EditSession> {
        self.inner.edits.lock().unwrap().values().map(|w| w.info.clone()).collect()
    }

    pub fn stop_edit(&self, local_path: String) {
        for w in self.inner.edits.lock().unwrap().values() {
            if w.info.local_path == local_path {
                w.stop.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Mount the phone in Finder / Nautilus. Fedora: native FUSE mount at
    /// ~/DroidDeck/<name> (setting `mount_mode` = "webdav" forces GVfs WebDAV);
    /// macOS: WebDAV via mount_webdav; Windows: WebDAV as a network drive.
    pub fn mount(&self, serial: String) -> std::result::Result<MountInfo, CoreError> {
        if let Some(m) = self.inner.mounts.lock().unwrap().get(&serial) {
            return Ok(MountInfo { device: serial.clone(), url: m.url(), mount_point: m.mount_point.clone() });
        }
        let name = self.inner.device_name(&serial);
        let provider = Arc::new(DeviceFsProvider { inner: Arc::downgrade(&self.inner), serial: serial.clone() });
        #[cfg(all(target_os = "linux", feature = "fuse"))]
        {
            if self.inner.db.get_setting("mount_mode").as_deref() != Some("webdav") {
                match crate::fusefs::mount(provider.clone(), &name, self.inner.data_dir.join("fuse-cache")) {
                    Ok(fm) => {
                        let mp = fm.mount_point.to_string_lossy().into_owned();
                        let m = Mount { server: None, mount_point: mp.clone(), fuse: Some(fm) };
                        let url = m.url();
                        self.inner.mounts.lock().unwrap().insert(serial.clone(), m);
                        return Ok(MountInfo { device: serial, url, mount_point: mp });
                    }
                    Err(e) => log::warn!("FUSE mount failed, using WebDAV: {e}"),
                }
            }
        }
        let server = WebDavServer::start(provider, 0, &name)?;
        let url = server.url();
        let mp = webdav::mount(&url, &name)?;
        self.inner.mounts.lock().unwrap().insert(serial.clone(), Mount::dav(server, mp.clone()));
        Ok(MountInfo { device: serial, url, mount_point: mp })
    }

    /// Start only the WebDAV server (no OS mount) — for manual mounting or tests.
    pub fn serve_webdav(&self, serial: String) -> std::result::Result<String, CoreError> {
        let name = self.inner.device_name(&serial);
        let provider = Arc::new(DeviceFsProvider { inner: Arc::downgrade(&self.inner), serial: serial.clone() });
        let server = WebDavServer::start(provider, 0, &name)?;
        let url = server.url();
        self.inner.mounts.lock().unwrap().insert(serial, Mount::dav(server, String::new()));
        Ok(url)
    }

    pub fn unmount(&self, serial: String) {
        if let Some(m) = self.inner.mounts.lock().unwrap().remove(&serial) {
            if m.server.is_some() && !m.mount_point.is_empty() {
                let _ = webdav::unmount(&m.mount_point, &m.url());
            }
            m.stop();
        }
    }

    pub fn mounts(&self) -> Vec<MountInfo> {
        self.inner.mounts.lock().unwrap().iter().map(|(k, m)| MountInfo { device: k.clone(), url: m.url(), mount_point: m.mount_point.clone() }).collect()
    }

    // ---------- clipboard ----------

    pub fn clipboard_history(&self, query: String, limit: u32) -> Vec<ClipEntry> {
        self.inner.db.clips(&query, limit).unwrap_or_default()
    }

    pub fn clip_set_pinned(&self, id: i64, pinned: bool) -> std::result::Result<(), CoreError> {
        self.inner.db.set_clip_pinned(id, pinned)
    }

    pub fn clip_delete(&self, id: i64) -> std::result::Result<(), CoreError> {
        self.inner.db.delete_clip(id)
    }

    pub fn clip_clear(&self) -> std::result::Result<(), CoreError> {
        self.inner.db.clear_clips()
    }

    /// Push text to one phone ("" = every connected phone).
    pub fn push_clipboard(&self, serial: String, text: String) -> std::result::Result<(), CoreError> {
        let mut targets = if serial.is_empty() { self.inner.phone_targets() } else { vec![self.inner.best(&serial)] };
        if targets.is_empty() {
            targets.extend(self.inner.wait_for_phone(Duration::from_secs(8)));
        }
        if targets.is_empty() {
            return Err(CoreError::device("no phone connected"));
        }
        if text.is_empty() {
            return Err(CoreError::device("the clipboard holds no text"));
        }
        let _ = self.inner.db.add_clip("desktop", "", "text", &text, "");
        let mut last_err = None;
        let mut ok = false;
        for s in targets {
            match self.inner.push_clip_to(&s, &text) {
                Ok(()) => ok = true,
                Err(e) => last_err = Some(e),
            }
        }
        if ok {
            Ok(())
        } else {
            Err(last_err.unwrap_or_else(|| CoreError::device("no phone connected")))
        }
    }

    /// Ask the phone for its current clipboard; it arrives via
    /// `clipboard_received` with `apply` set. Over adb the helper answers; over
    /// the link only, the phone shows a notification to tap (Android lets apps
    /// read the clipboard only while they are in front).
    pub fn pull_clipboard(&self, serial: String) -> std::result::Result<(), CoreError> {
        let serial = if serial.is_empty() { self.inner.wait_for_phone(Duration::from_secs(8)).ok_or_else(|| CoreError::device("no phone connected"))? } else { self.inner.best(&serial) };
        *self.inner.manual_pull.lock().unwrap() = Some(Instant::now() + Duration::from_secs(10));
        if self.inner.adb_ready(&serial) {
            let clip = self.inner.clip().ok_or_else(|| CoreError::device("not started"))?;
            return clip.request_current(&serial);
        }
        let l = self.inner.link().ok_or_else(|| CoreError::link("link not started"))?;
        let c = l.conn_for_serial(&serial).ok_or_else(|| CoreError::device("the phone isn't connected over adb or the DroidDeck app"))?;
        if c.hello.protocol < 2 {
            return Err(CoreError::unsupported("Update DroidDeck on the phone to pull its clipboard over Wi-Fi"));
        }
        c.request(Body::ClipboardRequest(pb::ClipboardRequest {}), Duration::from_secs(10))?;
        Ok(())
    }

    /// Called by the UI when the desktop clipboard changes (Mac: pasteboard
    /// polling; Fedora: on focus / hotkey). Syncs to phones when auto-sync is on.
    pub fn desktop_clipboard_changed(&self, text: String) {
        if text.is_empty() || self.inner.desktop_echo.lock().unwrap().is_echo(&text) {
            return;
        }
        if !self.inner.setting_bool("clip_auto", true) {
            return;
        }
        let _ = self.inner.db.add_clip("desktop", "", "text", &text, "");
        for s in self.inner.phone_targets() {
            if let Err(e) = self.inner.push_clip_to(&s, &text) {
                log::warn!("clipboard push to {s}: {e}");
            }
        }
    }

    /// The desktop UI is about to put a history entry on the desktop clipboard:
    /// move it to the top instead of adding a duplicate, and don't sync the
    /// pasteboard change it causes (CB8). Returns the moved entry.
    pub fn clip_copied_from_history(&self, id: i64) -> Option<ClipEntry> {
        let e = self.inner.db.bump_clip(id).ok().flatten()?;
        self.inner.desktop_echo.lock().unwrap().wrote(&e.text);
        Some(e)
    }

    /// Wait up to `seconds` for a connected phone (for actions that start
    /// DroidDeck, DV4). Returns its best route.
    pub fn wait_for_phone(&self, seconds: u32) -> Option<String> {
        self.inner.wait_for_phone(Duration::from_secs(seconds as u64))
    }

    /// Clipboard sync state of a phone for its device card (CB3).
    pub fn clipboard_status(&self, serial: String) -> ClipSyncStatus {
        let serial = self.inner.best(&serial);
        if !self.inner.setting_bool("clip_auto", true) {
            return ClipSyncStatus { syncing: false, text: "Clipboard sync is off".into() };
        }
        if serial.starts_with("mtp:") {
            return ClipSyncStatus { syncing: false, text: String::new() };
        }
        if !self.inner.adb_ready(&serial) {
            let linked = self.inner.link().and_then(|l| l.conn_for_serial(&serial)).is_some();
            return ClipSyncStatus {
                syncing: false,
                text: if linked {
                    "Desktop → phone only. Phone → desktop needs adb: plug in once, or turn on wireless debugging".into()
                } else {
                    "Clipboard sync needs adb or the DroidDeck app".into()
                },
            };
        }
        match self.inner.clip() {
            Some(c) if c.is_running(&serial) => ClipSyncStatus { syncing: true, text: "Clipboard syncing both ways".into() },
            Some(c) => ClipSyncStatus { syncing: false, text: format!("Clipboard not syncing: {}", c.last_error(&serial).unwrap_or_else(|| "starting…".into())) },
            None => ClipSyncStatus { syncing: false, text: "Clipboard not syncing".into() },
        }
    }

    pub fn resend_clip(&self, id: i64, serial: String) -> std::result::Result<(), CoreError> {
        let c = self.inner.db.clip(id)?.ok_or_else(|| CoreError::device("clip not found"))?;
        if c.kind != "text" {
            return Err(CoreError::unsupported("only text clips can be sent to the phone"));
        }
        self.push_clipboard(serial, c.text)
    }

    pub fn clip_auto_sync(&self) -> bool {
        self.inner.setting_bool("clip_auto", true)
    }

    /// The supervisor starts or stops the helpers within a few seconds.
    pub fn set_clip_auto_sync(&self, on: bool) {
        let _ = self.inner.db.set_setting("clip_auto", if on { "1" } else { "0" });
        if !on {
            if let Some(c) = self.inner.clip() {
                c.stop_all();
            }
        }
    }

    // ---------- photos ----------

    pub fn photos(&self, serial: String) -> std::result::Result<Vec<PhotoItem>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        let extra: Vec<(String, String)> = self
            .inner
            .volumes(&serial)
            .into_iter()
            .filter(|v| v.removable)
            .map(|v| ("SD card camera".to_string(), format!("{}/DCIM/Camera", v.path)))
            .collect();
        photos::list_photos(&*fs, &extra)
    }

    pub fn photo_thumbnail(&self, serial: String, item: PhotoItem) -> std::result::Result<Option<String>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        Ok(photos::thumbnail(&*fs, &self.inner.data_dir.join("thumbs"), &item)?.map(|p| p.to_string_lossy().into_owned()))
    }

    /// Full-size photo or video for the gallery viewer: copied from the phone
    /// into a cache (max 2 GB) and returned as a local path.
    pub fn photo_original(&self, serial: String, item: PhotoItem) -> std::result::Result<String, CoreError> {
        let fs = self.inner.fs(&serial)?;
        Ok(photos::cached_original(&*fs, &self.inner.data_dir.join("photo-cache"), &item)?.to_string_lossy().into_owned())
    }

    /// Copy photos into `dest_dir` (files already there with the same size are skipped). Never deletes from the phone.
    /// Import into `dest_dir`; files already there (same name and size) are
    /// skipped, same names with other content are kept side by side. The folder
    /// is remembered for this phone (PH9).
    pub fn import_photos(&self, serial: String, remote_paths: Vec<String>, dest_dir: String) -> std::result::Result<Vec<u64>, CoreError> {
        let fs = self.inner.fs(&serial)?;
        std::fs::create_dir_all(&dest_dir)?;
        let _ = self.inner.db.set_setting(&format!("import_folder.{}", self.inner.phone_key(&serial)), &dest_dir);
        let resolve = self.inner.resolver(&serial);
        Ok(remote_paths
            .iter()
            .map(|p| self.inner.transfers.pull_with(Arc::clone(&fs), Some(resolve.clone()), p, &dest_dir, ConflictPolicy::SkipIdentical))
            .collect())
    }

    /// The folder photos from this phone were last imported into (PH9).
    pub fn import_folder(&self, serial: String) -> Option<String> {
        self.inner.db.get_setting(&format!("import_folder.{}", self.inner.phone_key(&serial))).filter(|d| !d.is_empty() && Path::new(d).is_dir())
    }

    /// For each item: is it already in this phone's import folder (same name
    /// and size)? All false when no folder is known (PH9).
    pub fn imported_flags(&self, serial: String, items: Vec<PhotoItem>) -> Vec<bool> {
        let Some(dir) = self.import_folder(serial) else { return vec![false; items.len()] };
        let dir = PathBuf::from(dir);
        items.iter().map(|i| std::fs::metadata(dir.join(crate::files::local_name(&i.name))).map(|m| m.len() == i.size).unwrap_or(false)).collect()
    }

    // ---------- apps ----------

    pub fn install_apk(&self, serial: String, apk_path: String) -> std::result::Result<String, CoreError> {
        let serial = self.inner.adb_serial_for_apps(&serial)?;
        let server = self.inner.srv();
        let r = apps::install(&server, &serial, Path::new(&apk_path));
        let _ = self.inner.db.log_transfer(&TransferLogEntry {
            id: 0,
            ts: db::now(),
            device: serial.clone(),
            direction: "install".into(),
            local_path: apk_path.clone(),
            remote_path: String::new(),
            bytes: std::fs::metadata(&apk_path).map(|m| m.len()).unwrap_or(0),
            status: if r.is_ok() { "done".into() } else { "failed".into() },
            error: r.as_ref().err().map(|e| e.to_string()).unwrap_or_default(),
            duration_ms: 0,
        });
        r
    }

    /// Installed apps. Names and icons come from the companion app when it is
    /// connected; without adb (Wi-Fi only) the companion's list is used.
    pub fn list_apps(&self, serial: String, include_system: bool) -> std::result::Result<Vec<AppInfo>, CoreError> {
        let serial = self.inner.best(&serial);
        let companion: Vec<AppInfo> = match self.inner.link_request(&serial, Body::AppsRequest(pb::AppsRequest { include_system, icons: true }), Duration::from_secs(60)) {
            Ok(env) => match env.body {
                Some(Body::AppsReply(r)) => r
                    .apps
                    .into_iter()
                    .map(|a| AppInfo {
                        package: a.package,
                        label: a.label,
                        apk_path: String::new(),
                        version_code: if a.version_code > 0 { a.version_code.to_string() } else { String::new() },
                        version_name: a.version_name,
                        system: a.system,
                        icon_png: a.icon_png,
                    })
                    .collect(),
                _ => vec![],
            },
            Err(_) => vec![],
        };
        if self.inner.adb_ready(&serial) {
            Ok(apps::merge_labels(apps::list_apps(&self.inner.adb, &serial, include_system)?, companion))
        } else if !companion.is_empty() {
            Ok(apps::merge_labels(vec![], companion))
        } else {
            Err(CoreError::device(format!("{serial} is not connected")))
        }
    }

    pub fn uninstall_app(&self, serial: String, package: String) -> std::result::Result<(), CoreError> {
        if package == crate::link::manager::COMPANION_PACKAGE {
            return Err(CoreError::unsupported("DroidDeck can't uninstall its own phone app: that would delete the phone's key and every pairing"));
        }
        let serial = self.inner.adb_serial_for_apps(&serial)?;
        apps::uninstall(&self.inner.adb, &serial, &package)
    }

    pub fn backup_app(&self, serial: String, package: String, dest_dir: String) -> std::result::Result<String, CoreError> {
        let serial = self.inner.adb_serial_for_apps(&serial)?;
        Ok(apps::backup(&self.inner.adb, &serial, &package, Path::new(&dest_dir))?.to_string_lossy().into_owned())
    }

    /// Send a newer DroidDeck APK to the phone. Over the companion link the phone
    /// downloads it in the background and then notifies "Update ready — tap to
    /// install"; the transfer shows in the queue (returns its id). Without the
    /// link but with adb, it installs straight away with `adb install -r` (returns 0).
    pub fn update_companion(&self, serial: String, apk_path: String) -> std::result::Result<u64, CoreError> {
        if !Path::new(&apk_path).is_file() {
            return Err(CoreError::device(format!("{apk_path} not found")));
        }
        if let Some(l) = self.inner.link() {
            if let Some(conn) = l.conn_for_serial(&serial) {
                let id = l.device_id_for_serial(&serial).unwrap_or_else(|| conn.hello.device_id.clone());
                let fs: Arc<dyn PhoneFs> = Arc::new(crate::link::fs::UpdateFs(LinkFs { device_id: id, conn, identity: self.inner.identity.clone() }));
                let name = Path::new(&apk_path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "DroidDeck.apk".into());
                return Ok(self.inner.transfers.push_to(fs, &apk_path, &name));
            }
        }
        if self.inner.adb_ready(&serial) {
            self.install_apk(serial, apk_path)?;
            return Ok(0);
        }
        Err(CoreError::device("the phone is not connected"))
    }

    /// Version of the DroidDeck app on the phone (from the link), if connected.
    pub fn companion_version(&self, serial: String) -> Option<String> {
        self.inner.link().and_then(|l| l.conn_for_serial(&serial)).map(|c| c.hello.app_version.clone())
    }

    pub fn launch_app(&self, serial: String, package: String) -> std::result::Result<(), CoreError> {
        let serial = self.inner.adb_serial_for_apps(&serial)?;
        apps::launch(&self.inner.adb, &serial, &package)
    }

    // ---------- quick controls ----------

    /// Media and volume keys: volume via the companion when linked, otherwise adb key events.
    pub fn media_key(&self, serial: String, key: MediaKey) -> std::result::Result<(), CoreError> {
        let serial = self.inner.best(&serial);
        if matches!(key, MediaKey::VolumeUp | MediaKey::VolumeDown | MediaKey::Mute) {
            let (delta, mute) = match key {
                MediaKey::VolumeUp => (1, false),
                MediaKey::VolumeDown => (-1, false),
                _ => (0, true),
            };
            if self.inner.link_send(&serial, Body::Volume(pb::VolumeCommand { stream: 0, level: -1, delta, mute })).is_ok() {
                return Ok(());
            }
        }
        phone::send_media_key(&self.inner.adb, &serial, key)
    }

    /// Music volume (current, max).
    pub fn volume(&self, serial: String) -> std::result::Result<Vec<i32>, CoreError> {
        let (c, m) = phone::get_volume(&self.inner.adb, &serial)?;
        Ok(vec![c, m])
    }

    pub fn set_volume(&self, serial: String, level: i32) -> std::result::Result<(), CoreError> {
        if self.inner.link_send(&serial, Body::Volume(pb::VolumeCommand { stream: 0, level, delta: 0, mute: false })).is_ok() {
            return Ok(());
        }
        phone::set_volume(&self.inner.adb, &serial, level)
    }

    /// Save a screenshot PNG into `dest_dir`; returns its path.
    pub fn screenshot(&self, serial: String, dest_dir: String) -> std::result::Result<String, CoreError> {
        let serial = self.inner.best(&serial);
        let png = phone::screenshot_png(&self.inner.adb, &serial)?;
        std::fs::create_dir_all(&dest_dir)?;
        let p = Path::new(&dest_dir).join(format!("Phone screenshot {}.png", db::now()));
        std::fs::write(&p, png)?;
        Ok(p.to_string_lossy().into_owned())
    }

    pub fn open_url_on_phone(&self, serial: String, url: String) -> std::result::Result<(), CoreError> {
        if self.inner.adb_ready(&serial) {
            return phone::open_url(&self.inner.adb, &serial, &url);
        }
        self.inner.link_send(&serial, Body::PhoneCommand(pb::PhoneCommand { kind: pb::phone_command::Kind::OpenUrl as i32, arg: url }))
    }

    pub fn find_phone(&self, serial: String) -> std::result::Result<(), CoreError> {
        self.inner.link_send(&serial, Body::PhoneCommand(pb::PhoneCommand { kind: pb::phone_command::Kind::FindPhone as i32, arg: String::new() }))
    }

    // ---------- wireless adb ----------

    pub fn wireless_pair(&self, host_port: String, code: String) -> std::result::Result<String, CoreError> {
        phone::pair_wireless(&self.inner.srv(), &host_port, &code)
    }

    pub fn wireless_connect(&self, host_port: String) -> std::result::Result<String, CoreError> {
        let r = phone::connect_wireless(&self.inner.srv(), &host_port)?;
        let _ = self.inner.db.set_setting("last_wireless", &host_port);
        Ok(r)
    }

    /// Turn on adb-over-Wi-Fi for a USB phone and connect to it. Returns host:port.
    pub fn enable_wireless(&self, serial: String) -> std::result::Result<String, CoreError> {
        let serial = self.inner.best(&serial);
        let addr = {
            let server = self.inner.srv();
            phone::enable_tcpip(&server, &self.inner.adb, &serial)?
        };
        std::thread::sleep(Duration::from_millis(1500));
        self.wireless_connect(addr.clone())?;
        Ok(addr)
    }

    pub fn wireless_services(&self) -> Vec<String> {
        phone::mdns_services(&self.inner.srv())
    }

    /// Reconnect wireless adb to the last address and any mDNS-advertised phones.
    pub fn wireless_reconnect(&self) -> Vec<String> {
        let mut out = Vec::new();
        let server = self.inner.srv();
        if let Some(a) = self.inner.db.get_setting("last_wireless") {
            if let Ok(r) = phone::connect_wireless(&server, &a) {
                out.push(r);
            }
        }
        for s in phone::mdns_services(&server) {
            if let Ok(r) = phone::connect_wireless(&server, &s) {
                out.push(r);
            }
        }
        // DV6: the addresses learnt over USB, as the background loop uses them.
        let present: Vec<String> = self.devices().into_iter().filter(|d| d.state == DeviceState::Device && d.transport != Transport::Link).map(|d| d.phone_id).collect();
        for (key, addrs) in self.inner.db.settings_with_prefix("wifi_addrs.") {
            if present.iter().any(|p| key.ends_with(p.as_str()) && !p.is_empty()) {
                continue;
            }
            if let Some(r) = self.inner.probe_wifi(&addrs, key.trim_start_matches("wifi_addrs.")) {
                out.push(r);
            }
        }
        out.dedup();
        out
    }

    // ---------- companion link ----------

    /// Start a QR pairing session (valid 10 minutes).
    pub fn start_pairing(&self) -> std::result::Result<PairingTicket, CoreError> {
        let inner = Arc::clone(&self.inner);
        let srv = PairingServer::start(
            &self.inner.identity,
            Arc::clone(&self.inner.db),
            &self.inner.desktop_id,
            &host_name(),
            vec![],
            Arc::new(move |p| {
                log::info!("paired with {}", p.name);
                // L11: the QR holds the one-time token.
                let _ = std::fs::remove_file(inner.data_dir.join("pair-qr.png"));
                inner.listener.paired(p);
                // The phone stores our certificate only after reading PairAccept;
                // give it a moment before the first link attempt.
                let inner2 = Arc::clone(&inner);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(1500));
                    if let Some(l) = inner2.link() {
                        l.kick();
                    }
                });
            }),
        )?;
        let uri = srv.uri();
        let png = self.inner.data_dir.join("pair-qr.png");
        qr_png(&uri, &png)?;
        let ticket = PairingTicket { uri, qr_png_path: png.to_string_lossy().into_owned(), fingerprint: tls::short_fingerprint(&self.inner.identity.fingerprint()), expires_in_secs: 600 };
        *self.inner.pairing.lock().unwrap() = Some(srv);
        Ok(ticket)
    }

    /// Pair over USB without scanning: reverse-tunnel the pairing port and open
    /// the companion's pairing screen with the URI. Needs the companion installed.
    pub fn pair_over_usb(&self, serial: String) -> std::result::Result<PairingTicket, CoreError> {
        let ticket = self.start_pairing()?;
        let port = self.inner.pairing.lock().unwrap().as_ref().map(|p| p.payload.port).unwrap_or(crate::link::DESKTOP_PAIR_PORT);
        self.inner.adb.reverse(&serial, &format!("tcp:{port}"), &format!("tcp:{port}"))?;
        let mut payload = self.inner.pairing.lock().unwrap().as_ref().map(|p| p.payload.clone()).ok_or_else(|| CoreError::link("pairing not running"))?;
        payload.hosts = vec!["127.0.0.1".into()];
        let uri = payload.to_uri();
        self.inner.adb.shell_ok(
            &serial,
            &format!("am start -a android.intent.action.VIEW -d {} -n {}/.PairActivity", crate::adb::proto::shell_quote(&uri), crate::link::manager::COMPANION_PACKAGE),
        )?;
        // Older builds granted "Display over other apps" here; take it back (D4: no
        // overlays, no remote control). Mirroring and links then use a notification.
        let pkg = crate::link::manager::COMPANION_PACKAGE;
        let _ = self.inner.adb.shell(&serial, &format!("appops set {pkg} SYSTEM_ALERT_WINDOW default"));
        Ok(PairingTicket { uri, ..ticket })
    }

    pub fn stop_pairing(&self) {
        if let Some(p) = self.inner.pairing.lock().unwrap().take() {
            p.stop();
        }
        let _ = std::fs::remove_file(self.inner.data_dir.join("pair-qr.png"));
    }

    pub fn pairings(&self) -> Vec<Pairing> {
        self.inner.db.pairings().unwrap_or_default()
    }

    pub fn unpair(&self, device_id: String) -> std::result::Result<(), CoreError> {
        if let Some(l) = self.inner.link() {
            // L14: tell the phone first so it forgets this desktop too (best effort).
            if l.send(&device_id, Body::Unpair(pb::Unpair {})).is_ok() {
                std::thread::sleep(Duration::from_millis(300));
            }
            l.disconnect(&device_id);
        }
        self.inner.db.delete_pairing(&device_id)
    }

    pub fn link_status(&self) -> Vec<LinkStatus> {
        let l = self.inner.link();
        self.pairings()
            .into_iter()
            .map(|p| {
                let conn = l.as_ref().and_then(|l| l.conn(&p.device_id));
                LinkStatus {
                    device_id: p.device_id.clone(),
                    name: p.name.clone(),
                    fingerprint: tls::short_fingerprint(&p.fingerprint),
                    connected: conn.is_some(),
                    via_usb: conn.as_ref().map(|c| c.via_usb).unwrap_or(false),
                    route: conn.as_ref().map(|c| link_route(c.via_usb, &c.addr.ip().to_string(), l.as_ref().and_then(|l| l.tunnel_serial(&p.device_id)))).unwrap_or_default(),
                    address: conn.as_ref().map(|c| c.addr.to_string()).unwrap_or_else(|| format!("{}:{}", p.last_host, p.last_port)),
                    adb_serial: p.adb_serial.clone(),
                    last_error: l.as_ref().map(|l| l.last_error(&p.device_id)).unwrap_or_default(),
                    error_kind: crate::link::manager::error_kind(&l.as_ref().map(|l| l.last_error(&p.device_id)).unwrap_or_default()).to_string(),
                    permissions: conn.as_ref().map(|c| c.hello.permissions.clone()).unwrap_or_default(),
                    app_version: conn.as_ref().map(|c| c.hello.app_version.clone()).unwrap_or_default(),
                }
            })
            .collect()
    }

    /// Reconnect links now (call after wake from sleep / network change).
    pub fn reconnect(&self) {
        if let Some(l) = self.inner.link() {
            l.kick();
        }
    }

    pub fn desktop_fingerprint(&self) -> String {
        tls::short_fingerprint(&self.inner.identity.fingerprint())
    }

    // ---------- contacts ----------

    pub fn contacts(&self, serial: String) -> std::result::Result<Vec<ContactInfo>, CoreError> {
        let r = self.inner.link_request(&serial, Body::ContactsRequest(pb::ContactsRequest {}), Duration::from_secs(60))?;
        match r.body {
            Some(Body::ContactsReply(c)) if c.no_permission => Err(CoreError::link(NO_CONTACTS)),
            Some(Body::ContactsReply(c)) => {
                Ok(c.contacts.into_iter().map(|c| ContactInfo { name: c.name, phones: c.phones, emails: c.emails, organization: c.organization }).collect())
            }
            _ => Err(CoreError::link("unexpected reply")),
        }
    }

    /// Export the phone's contacts as a .vcf file (Android's own vCard export).
    pub fn export_contacts(&self, serial: String, dest_path: String) -> std::result::Result<u32, CoreError> {
        let r = self.inner.link_request(&serial, Body::ContactsRequest(pb::ContactsRequest {}), Duration::from_secs(60))?;
        match r.body {
            Some(Body::ContactsReply(c)) if c.no_permission => Err(CoreError::link(NO_CONTACTS)),
            Some(Body::ContactsReply(c)) => {
                std::fs::write(&dest_path, c.vcard.as_bytes())?;
                Ok(c.contacts.len() as u32)
            }
            _ => Err(CoreError::link("unexpected reply")),
        }
    }

    // ---------- mirroring ----------

    pub fn start_mirror(&self, serial: String, options: MirrorOptions, sink: Arc<dyn MirrorSink>) -> std::result::Result<Arc<MirrorSession>, CoreError> {
        let serial = self.inner.best(&serial);
        if self.inner.adb_ready(&serial) {
            return MirrorSession::start(&self.inner.adb, &serial, options, sink);
        }
        // No adb: mirror through the companion (screen capture, view only).
        let conn = self
            .inner
            .link()
            .and_then(|l| l.conn_for_serial(&serial))
            .ok_or_else(|| CoreError::device("mirroring needs adb or the companion app"))?;
        MirrorSession::start_link(conn, &self.inner.identity, &serial, options, sink)
    }

    /// Phone camera as a video stream (for the Fedora webcam). Needs adb and Android 12+.
    pub fn start_camera(&self, serial: String, facing: String, sink: Arc<dyn MirrorSink>) -> std::result::Result<Arc<MirrorSession>, CoreError> {
        let serial = self.inner.best(&serial);
        if !self.inner.adb_ready(&serial) {
            return Err(CoreError::device("the webcam needs adb (USB or wireless debugging)"));
        }
        MirrorSession::start(&self.inner.adb, &serial, MirrorOptions::webcam(&facing), sink)
    }

    // ---------- speed test ----------

    /// Connections to this phone that can be speed-tested (fastest first):
    /// USB, Wi-Fi adb (or Tailscale), and the companion link.
    pub fn speed_routes(&self, serial: String) -> Vec<crate::speedtest::SpeedRoute> {
        use crate::speedtest::{phone_wifi, usb_link_speed, SpeedRoute};
        let best = self.inner.best(&serial);
        let dev = self.devices().into_iter().find(|d| d.serial == best);
        let mut serials: Vec<String> = Vec::new();
        if let Some(d) = &dev {
            if !d.serial.starts_with("link:") && !d.serial.starts_with("mtp:") {
                serials.push(d.serial.clone());
            }
            serials.extend(d.other_routes.iter().filter(|s| !s.starts_with("link:")).cloned());
        }
        let raw = self.inner.tracker().map(|t| t.snapshot()).unwrap_or_default();
        let mut out = Vec::new();
        for s in serials {
            let Some(d) = raw.iter().find(|d| d.serial == s && d.state == DeviceState::Device) else { continue };
            let wifi = || phone_wifi(&self.inner.adb, &s).unwrap_or_else(|| "Wi-Fi".into());
            let (kind, detail) = match d.transport {
                Transport::Usb => ("USB".to_string(), usb_link_speed(&s).map(|sp| format!("USB {sp}")).unwrap_or_else(|| "USB".into())),
                _ if s.starts_with("100.") => ("Tailscale".to_string(), format!("Tailscale via {}", wifi())),
                _ => ("Wi-Fi adb".to_string(), wifi()),
            };
            out.push(SpeedRoute { id: s, kind, detail });
        }
        if let Some(l) = self.inner.link() {
            if let Some(c) = l.conn_for_serial(&best) {
                let id = l.device_id_for_serial(&best).unwrap_or_else(|| c.hello.device_id.clone());
                let detail = link_route(c.via_usb, &c.addr.ip().to_string(), l.tunnel_serial(&id));
                out.push(SpeedRoute { id: format!("link:{id}"), kind: "Companion link".into(), detail });
            }
        }
        out
    }

    /// Upload and download `size_mb` MB of random data over one route and measure
    /// latency. The result is saved with your `note` (e.g. cable or network name).
    pub fn run_speed_test(&self, serial: String, route_id: String, size_mb: u32, note: String, listener: Arc<dyn crate::speedtest::SpeedTestListener>) -> std::result::Result<crate::speedtest::SpeedResult, CoreError> {
        let route = self.speed_routes(serial.clone()).into_iter().find(|r| r.id == route_id).ok_or_else(|| CoreError::device("that connection is no longer available"))?;
        let size = size_mb.clamp(1, 2000) as u64 * 1_000_000;
        let (up, down, lat) = if let Some(dev_id) = route_id.strip_prefix("link:") {
            let l = self.inner.link().ok_or_else(|| CoreError::link("link not started"))?;
            let conn = l.conn(dev_id).ok_or_else(|| CoreError::link("companion app not connected"))?;
            let fs = LinkFs { device_id: dev_id.to_string(), conn: conn.clone(), identity: self.inner.identity.clone() };
            let remote = "/storage/emulated/0/Android/data/za.co.hbit.droiddeck/files/speedtest.bin";
            let ping = || conn.request(Body::Ping(pb::Ping { ts: db::now_ms() }), Duration::from_secs(10)).map(|_| ());
            crate::speedtest::run(&fs, remote, size, &ping, &*listener)?
        } else {
            let fs = AdbFs::new(self.inner.adb.clone(), &route_id);
            let remote = "/sdcard/Download/.droiddeck-speedtest.bin";
            let adb = self.inner.adb.clone();
            let rid = route_id.clone();
            let ping = move || adb.shell_ok(&rid, "true").map(|_| ());
            crate::speedtest::run(&fs, remote, size, &ping, &*listener)?
        };
        let mut r = crate::speedtest::SpeedResult {
            id: 0,
            ts: db::now(),
            device: self.inner.device_name(&self.inner.best(&serial)),
            route_kind: route.kind,
            route_detail: route.detail,
            note,
            size_bytes: size,
            upload_mbps: up,
            download_mbps: down,
            latency_ms: lat,
        };
        r.id = self.inner.db.add_speed_result(&r)?;
        Ok(r)
    }

    pub fn speed_history(&self, limit: u32) -> Vec<crate::speedtest::SpeedResult> {
        self.inner.db.speed_results(limit).unwrap_or_default()
    }

    pub fn delete_speed_result(&self, id: i64) -> std::result::Result<(), CoreError> {
        self.inner.db.delete_speed_result(id)
    }

    // ---------- folder sync ----------

    pub fn sync_pairs(&self) -> Vec<SyncPairInfo> {
        self.inner
            .db
            .sync_pairs()
            .unwrap_or_default()
            .into_iter()
            .map(|(id, device, local_dir, remote_dir, dir, auto_run)| {
                let (last_run, last_result) = self.inner.sync_last(id);
                SyncPairInfo { id, device, local_dir, remote_dir, direction: SyncDirection::parse(&dir), auto_run, last_run, last_result }
            })
            .collect()
    }

    pub fn add_sync_pair(&self, serial: String, local_dir: String, remote_dir: String, direction: SyncDirection, auto_run: bool) -> std::result::Result<i64, CoreError> {
        self.inner.db.add_sync_pair(&serial, &local_dir, &remote_dir, direction.as_str(), auto_run)
    }

    pub fn remove_sync_pair(&self, id: i64) -> std::result::Result<(), CoreError> {
        let _ = std::fs::remove_file(sync::snapshot_path(&self.inner.data_dir, id));
        self.inner.db.delete_sync_pair(id)
    }

    /// Preview what a sync would do. Deletes/conflicts come back with `needs_review`.
    pub fn plan_sync(&self, id: i64) -> std::result::Result<Vec<SyncAction>, CoreError> {
        let p = self.sync_pairs().into_iter().find(|p| p.id == id).ok_or_else(|| CoreError::device("sync pair not found"))?;
        let _busy = self.inner.sync_lock(id).ok_or_else(|| CoreError::device("This sync is already running"))?;
        let fs = self.inner.fs(&p.device)?;
        sync::plan(&*fs, Path::new(&p.local_dir), &p.remote_dir, p.direction, &sync::snapshot_path(&self.inner.data_dir, id))
    }

    /// Apply the actions the user approved. Returns per-file errors.
    pub fn apply_sync(&self, id: i64, actions: Vec<SyncAction>) -> std::result::Result<Vec<String>, CoreError> {
        let p = self.sync_pairs().into_iter().find(|p| p.id == id).ok_or_else(|| CoreError::device("sync pair not found"))?;
        let _busy = self.inner.sync_lock(id).ok_or_else(|| CoreError::device("This sync is already running"))?;
        let fs = self.inner.fs(&p.device)?;
        let r = sync::apply(&*fs, Path::new(&p.local_dir), &p.remote_dir, &actions, &sync::snapshot_path(&self.inner.data_dir, id));
        match &r {
            Ok(errs) => self.inner.record_sync(id, false, actions.len(), errs, None),
            Err(e) => self.inner.record_sync(id, false, 0, &[], Some(&e.to_string())),
        }
        r
    }

    // ---------- MTP ----------

    pub fn mtp_available(&self) -> bool {
        mtp::available()
    }

    /// Scan for MTP devices and open them; they appear in the device list as `mtp:<bus>:<dev>`.
    pub fn mtp_scan(&self) -> std::result::Result<Vec<DeviceInfo>, CoreError> {
        let found = mtp::detect()?;
        let mut out = Vec::new();
        for info in found {
            if self.inner.mtp.lock().unwrap().contains_key(&info.id) {
                continue;
            }
            match MtpFs::open(&info) {
                Ok(fs) => {
                    let mut d = DeviceInfo::from_entry(&device::DeviceEntry {
                        serial: info.id.clone(),
                        state: DeviceState::Device,
                        transport: Transport::Mtp,
                        model: Some(info.product.clone()),
                        product: None,
                        device: None,
                        usb: Some(format!("{}-{}", info.bus, info.devnum)),
                        transport_id: None,
                    });
                    d.name = fs.name.clone();
                    d.manufacturer = info.vendor.clone();
                    self.inner.mtp.lock().unwrap().insert(info.id.clone(), fs);
                    if let Some(t) = self.inner.tracker() {
                        t.upsert_synthetic(d.clone());
                    }
                    out.push(d);
                }
                Err(e) => log::warn!("MTP {}: {e}", info.product),
            }
        }
        Ok(out)
    }

    pub fn mtp_close(&self, id: String) {
        self.unmount(id.clone());
        self.inner.mtp.lock().unwrap().remove(&id);
        if let Some(t) = self.inner.tracker() {
            t.remove_synthetic(&id);
        }
    }

    // ---------- settings & diagnostics ----------

    pub fn get_setting(&self, key: String) -> Option<String> {
        self.inner.db.get_setting(&key)
    }

    pub fn set_setting(&self, key: String, value: String) -> std::result::Result<(), CoreError> {
        if key == "language" {
            crate::i18n::set_lang(if value == "af" { crate::i18n::Lang::Af } else { crate::i18n::Lang::En });
        }
        self.inner.db.set_setting(&key, &value)?;
        if key == "wifi_fallback" && value == "0" {
            // DV18: drop the Wi-Fi adb routes DroidDeck opened to the addresses it learnt.
            let known: Vec<String> = self.inner.db.settings_with_prefix("wifi_addrs.").into_iter().flat_map(|(_, a)| a.split(',').map(str::to_string).collect::<Vec<_>>()).collect();
            for d in self.devices() {
                let host = d.serial.rsplit_once(':').map(|(h, _)| h.to_string()).unwrap_or_default();
                if d.serial.ends_with(":5555") && known.contains(&host) {
                    let _ = self.inner.srv().run(&["disconnect", &d.serial]);
                }
            }
        }
        Ok(())
    }

    pub fn tr(&self, key: String) -> String {
        crate::i18n::tr(&key)
    }

    pub fn diagnostics_report(&self) -> String {
        let i = &self.inner;
        let mut r = String::new();
        let line = |r: &mut String, s: String| {
            r.push_str(&s);
            r.push('\n');
        };
        line(&mut r, format!("DroidDeck diagnostics — core {} on {}", build_version(), std::env::consts::OS));
        line(&mut r, format!("Generated: {} (unix)", db::now()));
        line(&mut r, format!("OS: {} {}", std::env::consts::OS, std::env::consts::ARCH));
        line(&mut r, format!("Data dir: {}", i.data_dir.display()));
        let server = i.server.lock().unwrap();
        line(&mut r, format!("adb: {} (port {}, started {})", server.adb_path.display(), server.port, server.is_started()));
        drop(server);
        line(&mut r, format!("adb server version: {:?}", i.adb.server_version().ok()));
        line(&mut r, format!("scrcpy-server: {:?}", crate::mirror::find_server().ok()));
        line(&mut r, format!("libmtp: {}", if mtp::available() { "available" } else { "not installed" }));
        line(&mut r, format!("Desktop id: {}  cert: {}", i.desktop_id, tls::short_fingerprint(&i.identity.fingerprint())));
        line(&mut r, String::new());
        line(&mut r, "Devices:".into());
        for d in self.devices() {
            line(
                &mut r,
                format!(
                    "  {} | {} | {} {} | Android {} (SDK {}) | battery {:?}% {} | {} | {:?} | link {}",
                    d.serial, d.name, d.manufacturer, d.model, d.android_version, d.sdk, d.battery_percent, d.battery_status, d.transport.label(), d.state, d.link_connected
                ),
            );
            if d.state == DeviceState::Device && i.adb_ready(&d.serial) {
                if let Ok(f) = i.adb.features(&d.serial) {
                    line(&mut r, format!("    features: {}", f.join(",")));
                }
                line(&mut r, format!("    clipboard helper: {}", i.clip().map(|c| c.is_running(&d.serial)).unwrap_or(false)));
            }
        }
        line(&mut r, String::new());
        line(&mut r, "Companion links:".into());
        for s in self.link_status() {
            line(&mut r, format!("  {} ({}) cert {} connected={} usb={} route={} addr={} serial={} app={} err={} perms={}", s.name, s.device_id, s.fingerprint, s.connected, s.via_usb, s.route, s.address, s.adb_serial, s.app_version, s.last_error, s.permissions.join(",")));
        }
        line(&mut r, format!("Wi-Fi fallback: {}", i.setting_bool("wifi_fallback", true)));
        for (key, addrs) in i.db.settings_with_prefix("wifi_addrs.") {
            line(&mut r, format!("  {key}: {addrs}"));
        }
        for (hidden, best) in i.best_route.lock().unwrap().iter() {
            line(&mut r, format!("  standby route {hidden} → {best}"));
        }
        if let Some(l) = i.link() {
            for f in l.discovered() {
                line(&mut r, format!("  mDNS: {} {:?}", f.device_id, f.addrs));
            }
        }
        line(&mut r, String::new());
        line(&mut r, "Mounts:".into());
        for m in self.mounts() {
            line(&mut r, format!("  {} {} → {}", m.device, m.url, m.mount_point));
        }
        line(&mut r, String::new());
        line(&mut r, "Recent transfers:".into());
        for t in self.transfer_log(15) {
            line(&mut r, format!("  {} {} {} → {} {}B {} {}", t.ts, t.direction, t.local_path, t.remote_path, t.bytes, t.status, t.error));
        }
        line(&mut r, String::new());
        // L10: the log file keeps earlier runs too.
        let file = i.data_dir.join("droiddeck.log");
        let text = [file.with_extension("log.1"), file.clone()].iter().filter_map(|p| std::fs::read_to_string(p).ok()).collect::<Vec<_>>().join("");
        if text.is_empty() {
            line(&mut r, "Log (most recent last):".into());
            for l in logger().buf.lock().unwrap().iter() {
                line(&mut r, format!("  {l}"));
            }
        } else {
            line(&mut r, format!("Log, {} (last 800 lines, most recent last):", file.display()));
            let lines: Vec<&str> = text.lines().collect();
            for l in &lines[lines.len().saturating_sub(800)..] {
                line(&mut r, format!("  {l}"));
            }
        }
        r
    }

    pub fn export_diagnostics(&self, path: String) -> std::result::Result<String, CoreError> {
        std::fs::write(&path, self.diagnostics_report())?;
        Ok(path)
    }
}

impl Drop for DroidDeck {
    fn drop(&mut self) {
        if self.inner.started.load(Ordering::SeqCst) {
            self.shutdown();
        }
    }
}

fn sha2_short(s: &str) -> Vec<u8> {
    use sha2::Digest;
    sha2::Sha256::digest(s.as_bytes())[..8].to_vec()
}

/// Rust-side handle for the GTK app (no UniFFI): exposes the inner Arc for helpers.
impl DroidDeck {
    pub fn new_native(data_dir: Option<String>, listener: Arc<dyn EventListener>) -> Result<Arc<Self>> {
        Self::new(data_dir, listener)
    }
}

/// C18: the data folder is private (0700, files 0600), leftovers go, and the
/// thumbnail cache is capped (in the background).
fn tidy_data_dir(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        for name in ["droiddeck.sqlite3", "droiddeck.sqlite3-wal", "droiddeck.sqlite3-shm", "droiddeck.log", "droiddeck.log.1"] {
            let p = dir.join(name);
            if p.exists() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    // Nothing reads these; the QR holds a one-time token (L11).
    let _ = std::fs::remove_file(dir.join("contacts-last.vcf"));
    let _ = std::fs::remove_file(dir.join("pair-qr.png"));
    let thumbs = dir.join("thumbs");
    std::thread::spawn(move || photos::prune_cache(&thumbs, 300 * 1024 * 1024, Path::new("")));
}

/// The version, with the RPM release when the build script passes it in (DV20).
pub fn build_version() -> String {
    option_env!("DROIDDECK_RELEASE").map(str::to_string).unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// A readable name for a link's route (DV2).
fn link_route(tunnelled: bool, ip: &str, serial: Option<String>) -> String {
    if !tunnelled {
        return if is_tailscale(ip) { format!("Tailscale {ip}") } else { format!("Wi-Fi {ip}") };
    }
    match serial {
        Some(s) if crate::link::manager::is_network_serial(&s) => {
            let host = s.rsplit_once(':').map(|(h, _)| h.to_string()).unwrap_or(s.clone());
            if is_tailscale(&host) { format!("Tailscale adb {host}") } else { format!("Wi-Fi adb {host}") }
        }
        _ => "USB".into(),
    }
}

/// 100.64.0.0/10, the range Tailscale hands out.
fn is_tailscale(ip: &str) -> bool {
    match ip.parse::<std::net::Ipv4Addr>() {
        Ok(a) => a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]),
        Err(_) => false,
    }
}

/// New addresses first, then the old ones, at most 6; Tailscale addresses are
/// kept whatever the limit (DV5).
fn merge_addrs(new: &[String], old: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for a in new.iter().map(String::as_str).chain(old.split(',')) {
        let a = a.trim();
        if !a.is_empty() && !out.iter().any(|o| o == a) {
            out.push(a.to_string());
        }
    }
    let (ts, lan): (Vec<String>, Vec<String>) = out.into_iter().partition(|a| is_tailscale(a));
    let mut keep: Vec<String> = lan.into_iter().take(6usize.saturating_sub(ts.len().min(2))).collect();
    keep.extend(ts.into_iter().take(2));
    keep.join(",")
}

#[cfg(test)]
mod addr_tests {
    use super::*;

    #[test]
    fn merge_keeps_old_and_tailscale() {
        let m = merge_addrs(&["192.168.1.20".into()], "10.0.0.5,100.101.2.3");
        assert_eq!(m, "192.168.1.20,10.0.0.5,100.101.2.3");
        let m = merge_addrs(&["10.0.0.5".into()], "10.0.0.5");
        assert_eq!(m, "10.0.0.5");
        let many: Vec<String> = (1..=9).map(|i| format!("192.168.1.{i}")).collect();
        let m = merge_addrs(&many, "100.64.0.1");
        assert!(m.ends_with("100.64.0.1"));
        assert_eq!(m.split(',').count(), 6);
        assert!(is_tailscale("100.127.1.1") && !is_tailscale("100.128.0.1") && !is_tailscale("192.168.0.1"));
    }
}
