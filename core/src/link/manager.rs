//! Keeps one control link per paired phone alive. Address preference:
//! 1. USB: `adb forward tcp:<local> tcp:47100` when the phone is on adb
//! 2. Wi-Fi: address found by mDNS
//! 3. Wi-Fi: last known address
//! Reconnects automatically with backoff.

use super::discovery::Discovery;
use super::{pb, tls, Body, LinkConn};
use crate::adb::AdbClient;
use crate::db::{Db, Pairing};
use crate::device::DeviceState;
use crate::error::{CoreError, Result};
use std::collections::HashMap;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const COMPANION_PACKAGE: &str = "za.co.hbit.droiddeck";
pub const DEVICE_ID_FILE: &str = "/sdcard/Android/data/za.co.hbit.droiddeck/files/device-id";

#[derive(Debug, Clone)]
pub enum LinkEvent {
    Connected { device_id: String, hello: pb::Hello, via_usb: bool, adb_serial: String },
    Disconnected { device_id: String, reason: String },
    Message { device_id: String, env: pb::Envelope },
}

pub type LinkEventFn = Arc<dyn Fn(LinkEvent) + Send + Sync>;
/// Returns adb serials currently in `device` state.
pub type AdbDevicesFn = Arc<dyn Fn() -> Vec<(String, DeviceState)> + Send + Sync>;

struct Slot {
    conn: Option<Arc<LinkConn>>,
    /// adb serial the link is tunnelled through (None = direct Wi-Fi).
    route: Option<String>,
    next_try: Instant,
    backoff: Duration,
    last_error: String,
}

pub struct LinkManager {
    pub identity: tls::Identity,
    pub desktop_id: String,
    pub desktop_name: String,
    db: Arc<Db>,
    adb: AdbClient,
    discovery: Mutex<Discovery>,
    slots: Mutex<HashMap<String, Slot>>,
    on_event: LinkEventFn,
    adb_devices: AdbDevicesFn,
    stop: Arc<AtomicBool>,
    /// adb serial → companion device id (read from the phone's device-id file)
    serial_map: Mutex<HashMap<String, String>>,
    /// adb serials without the companion's device id, and when that was checked (L8).
    no_id: Mutex<HashMap<String, Instant>>,
}

impl LinkManager {
    pub fn new(identity: tls::Identity, desktop_id: String, desktop_name: String, db: Arc<Db>, adb: AdbClient, on_event: LinkEventFn, adb_devices: AdbDevicesFn) -> Arc<Self> {
        Arc::new(Self {
            identity,
            desktop_id,
            desktop_name,
            db,
            adb,
            discovery: Mutex::new(Discovery::idle()),
            slots: Mutex::new(HashMap::new()),
            on_event,
            adb_devices,
            stop: Arc::new(AtomicBool::new(false)),
            serial_map: Mutex::new(HashMap::new()),
            no_id: Mutex::new(HashMap::new()),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let _ = std::thread::Builder::new().name("dd-linkmgr".into()).spawn(move || {
            while !me.stop.load(Ordering::SeqCst) {
                me.tick();
                for _ in 0..20 {
                    if me.stop.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        for s in self.slots.lock().unwrap().values() {
            if let Some(c) = &s.conn {
                c.close();
            }
        }
        self.discovery.lock().unwrap().stop();
    }

    pub fn conn(&self, device_id: &str) -> Option<Arc<LinkConn>> {
        self.slots.lock().unwrap().get(device_id).and_then(|s| s.conn.clone()).filter(|c| c.is_alive())
    }

    /// Find the link for an adb serial, or a `link:<id>` pseudo-serial.
    pub fn conn_for_serial(&self, serial: &str) -> Option<Arc<LinkConn>> {
        if let Some(id) = serial.strip_prefix("link:") {
            return self.conn(id);
        }
        let id = self.serial_map.lock().unwrap().get(serial).cloned().or_else(|| self.db.pairings().ok()?.into_iter().find(|p| p.adb_serial == serial).map(|p| p.device_id))?;
        self.conn(&id)
    }

    pub fn device_id_for_serial(&self, serial: &str) -> Option<String> {
        if let Some(id) = serial.strip_prefix("link:") {
            return Some(id.to_string());
        }
        self.serial_map.lock().unwrap().get(serial).cloned()
    }

    pub fn connected(&self) -> Vec<(String, Arc<LinkConn>)> {
        self.slots.lock().unwrap().iter().filter_map(|(k, s)| s.conn.clone().filter(|c| c.is_alive()).map(|c| (k.clone(), c))).collect()
    }

    pub fn last_error(&self, device_id: &str) -> String {
        self.slots.lock().unwrap().get(device_id).map(|s| s.last_error.clone()).unwrap_or_default()
    }

    /// The adb serial a tunnelled link goes through (USB, Wi-Fi or Tailscale adb).
    pub fn tunnel_serial(&self, device_id: &str) -> Option<String> {
        self.slots.lock().unwrap().get(device_id).and_then(|s| s.route.clone())
    }

    pub fn disconnect(&self, device_id: &str) {
        if let Some(s) = self.slots.lock().unwrap().remove(device_id) {
            if let Some(c) = s.conn {
                c.close();
            }
        }
    }

    /// Force an immediate reconnect attempt (e.g. on wake from sleep).
    pub fn kick(&self) {
        let live: Vec<Arc<LinkConn>> = {
            let mut slots = self.slots.lock().unwrap();
            for s in slots.values_mut() {
                s.next_try = Instant::now();
                s.backoff = Duration::from_secs(2);
            }
            slots.values().filter_map(|s| s.conn.clone()).filter(|c| c.is_alive()).collect()
        };
        // L6: after sleep or a network change a connection can look alive but be
        // dead; one that doesn't answer a ping within 3 s is closed and reopened.
        for c in live {
            std::thread::spawn(move || {
                if c.request(Body::Ping(pb::Ping { ts: crate::db::now_ms() }), Duration::from_secs(3)).is_err() {
                    log::info!("link to {} didn't answer a ping; reconnecting", c.hello.name);
                    c.close();
                }
            });
        }
    }

    pub fn discovered(&self) -> Vec<super::discovery::Found> {
        self.discovery.lock().unwrap().all()
    }

    fn refresh_serial_map(&self, adb_devices: &[(String, DeviceState)]) {
        for (serial, state) in adb_devices {
            if *state != DeviceState::Device || self.serial_map.lock().unwrap().contains_key(serial) {
                continue;
            }
            // L8: a phone without the companion is asked once a minute, not every tick.
            if self.no_id.lock().unwrap().get(serial).map(|t| t.elapsed() < Duration::from_secs(60)).unwrap_or(false) {
                continue;
            }
            if let Ok(out) = self.adb.shell(serial, &format!("cat {DEVICE_ID_FILE} 2>/dev/null")) {
                let id = out.stdout_str().trim().to_string();
                if !id.is_empty() && !id.contains(' ') {
                    self.serial_map.lock().unwrap().insert(serial.clone(), id.clone());
                    self.no_id.lock().unwrap().remove(serial);
                    if let Ok(pairs) = self.db.pairings() {
                        if let Some(mut p) = pairs.iter().find(|p| p.device_id == id).cloned() {
                            if p.adb_serial != *serial {
                                p.adb_serial = serial.clone();
                                let _ = self.db.save_pairing(&p);
                            }
                        } else if let Some(old) = pairs.iter().find(|p| p.adb_serial == *serial) {
                            // WP2 2 / L2: this phone was paired, but its app now has another
                            // id: it was reinstalled or its data cleared.
                            log::warn!("{} reports a new DroidDeck id; it was reinstalled", old.name);
                            if let Some(s) = self.slots.lock().unwrap().get_mut(&old.device_id) {
                                s.last_error = REINSTALLED.to_string();
                            }
                        }
                    }
                } else {
                    self.no_id.lock().unwrap().insert(serial.clone(), Instant::now());
                }
            }
        }
        let live: Vec<String> = adb_devices.iter().map(|d| d.0.clone()).collect();
        self.serial_map.lock().unwrap().retain(|k, _| live.contains(k));
        self.no_id.lock().unwrap().retain(|k, _| live.contains(k));
    }

    fn tick(self: &Arc<Self>) {
        let pairings = match self.db.pairings() {
            Ok(p) => p,
            Err(_) => return,
        };
        if !pairings.is_empty() {
            let mut d = self.discovery.lock().unwrap();
            if d.is_idle() {
                *d = Discovery::start();
            }
        }
        let adb_devices = (self.adb_devices)();
        self.refresh_serial_map(&adb_devices);
        // Drop slots for removed pairings.
        {
            let ids: Vec<String> = pairings.iter().map(|p| p.device_id.clone()).collect();
            let mut slots = self.slots.lock().unwrap();
            let gone: Vec<String> = slots.keys().filter(|k| !ids.contains(k)).cloned().collect();
            for g in gone {
                if let Some(s) = slots.remove(&g) {
                    if let Some(c) = s.conn {
                        c.close();
                    }
                }
            }
        }
        for p in pairings {
            let due = {
                let mut slots = self.slots.lock().unwrap();
                let s = slots.entry(p.device_id.clone()).or_insert(Slot { conn: None, route: None, next_try: Instant::now(), backoff: Duration::from_secs(2), last_error: String::new() });
                if let Some(c) = &s.conn {
                    if c.is_alive() {
                        // Move the link when a USB cable is plugged in, or when its adb
                        // tunnel changed. A healthy direct link is never moved onto a
                        // Wi-Fi or Tailscale adb tunnel (DV1).
                        let best = self.usb_serial_for(&p, &adb_devices);
                        let to_usb = best.as_deref().map(|b| !is_network_serial(b)).unwrap_or(false);
                        let moved = if s.route.is_none() { to_usb } else { best.is_some() && best != s.route };
                        if moved {
                            c.close();
                            s.conn = None;
                            s.next_try = Instant::now();
                        } else {
                            continue;
                        }
                    } else {
                        s.conn = None;
                    }
                }
                Instant::now() >= s.next_try
            };
            if !due {
                continue;
            }
            match self.try_connect(&p, &adb_devices) {
                Ok((conn, serial)) => {
                    let hello = conn.hello.clone();
                    let via_usb = conn.via_usb;
                    if !via_usb {
                        let mut p2 = p.clone();
                        p2.last_host = conn.addr.ip().to_string();
                        p2.last_port = conn.addr.port();
                        let _ = self.db.save_pairing(&p2);
                    }
                    log::info!("link to {} up via {}", p.name, if via_usb { serial.clone().unwrap_or_default() } else { conn.addr.to_string() });
                    let mut slots = self.slots.lock().unwrap();
                    if let Some(s) = slots.get_mut(&p.device_id) {
                        s.route = if via_usb { serial.clone() } else { None };
                        s.conn = Some(conn);
                        s.backoff = Duration::from_secs(2);
                        s.last_error.clear();
                    }
                    drop(slots);
                    (self.on_event)(LinkEvent::Connected { device_id: p.device_id.clone(), hello, via_usb, adb_serial: serial.clone().unwrap_or_default() });
                }
                Err(e) => {
                    let mut slots = self.slots.lock().unwrap();
                    if let Some(s) = slots.get_mut(&p.device_id) {
                        if s.last_error != e.to_string() && s.last_error != REINSTALLED {
                            log::warn!("link to {} failed: {e}", p.name);
                        }
                        // The reinstall notice is more useful than the pin error it causes.
                        if s.last_error != REINSTALLED {
                            s.last_error = e.to_string();
                        }
                        s.next_try = Instant::now() + s.backoff;
                        s.backoff = (s.backoff * 2).min(Duration::from_secs(30));
                    }
                }
            }
        }
    }

    fn usb_serial_for(&self, p: &Pairing, adb_devices: &[(String, DeviceState)]) -> Option<String> {
        let map = self.serial_map.lock().unwrap();
        adb_devices
            .iter()
            .filter(|(_, st)| *st == DeviceState::Device)
            .find(|(serial, _)| map.get(serial).map(|id| id == &p.device_id).unwrap_or(false) || (!p.adb_serial.is_empty() && &p.adb_serial == serial))
            .map(|(s, _)| s.clone())
    }

    fn try_connect(self: &Arc<Self>, p: &Pairing, adb_devices: &[(String, DeviceState)]) -> Result<(Arc<LinkConn>, Option<String>)> {
        let mut candidates: Vec<(SocketAddr, bool)> = Vec::new();
        let usb_serial = self.usb_serial_for(p, adb_devices);
        // A USB tunnel goes first; a Wi-Fi or Tailscale adb tunnel only after the
        // direct addresses, so it's used when no direct link connects (DV1).
        let mut tunnel = None;
        if let Some(serial) = &usb_serial {
            let local_port = 47200 + (fxhash(&p.device_id) % 500) as u16;
            if self.adb.forward(serial, &format!("tcp:{local_port}"), &format!("tcp:{}", p.last_port.max(1))).is_ok() {
                let t = (SocketAddr::from(([127, 0, 0, 1], local_port)), true);
                if is_network_serial(serial) {
                    tunnel = Some(t);
                } else {
                    candidates.push(t);
                }
            }
        }
        if let Some(f) = self.discovery.lock().unwrap().lookup(&p.device_id) {
            candidates.extend(f.addrs.into_iter().map(|a| (a, false)));
        }
        if !p.last_host.is_empty() {
            if let Ok(mut it) = format!("{}:{}", p.last_host, p.last_port).to_socket_addrs() {
                if let Some(a) = it.next() {
                    if !candidates.iter().any(|(c, _)| *c == a) {
                        candidates.push((a, false));
                    }
                }
            }
        }
        candidates.extend(tunnel);
        if candidates.is_empty() {
            return Err(CoreError::link("phone not found on USB or the network"));
        }
        let mut last = CoreError::link("no address worked");
        for (addr, via_usb) in candidates {
            let me = Arc::clone(self);
            let id = p.device_id.clone();
            let id2 = p.device_id.clone();
            let me2 = Arc::clone(self);
            let on_event: super::EventFn = Arc::new(move |env| (me.on_event)(LinkEvent::Message { device_id: id.clone(), env }));
            let on_closed: super::ClosedFn = Arc::new(move |reason| {
                // L7: when a route change replaced this connection, the slot already
                // holds the new one; only a slot without a live connection is cleared.
                let cleared = {
                    let mut slots = me2.slots.lock().unwrap();
                    match slots.get_mut(&id2) {
                        Some(s) if s.conn.as_ref().map(|c| !c.is_alive()).unwrap_or(true) => {
                            s.conn = None;
                            s.next_try = Instant::now() + Duration::from_secs(1);
                            s.last_error = reason.clone();
                            true
                        }
                        _ => false,
                    }
                };
                log::info!("link to {id2} dropped: {reason}");
                if cleared {
                    (me2.on_event)(LinkEvent::Disconnected { device_id: id2.clone(), reason });
                }
            });
            let hello = pb::Hello {
                device_id: self.desktop_id.clone(),
                name: self.desktop_name.clone(),
                model: std::env::consts::OS.to_string(),
                protocol: super::PROTOCOL_VERSION,
                app_version: env!("CARGO_PKG_VERSION").to_string(),
                desktop: true,
                ..Default::default()
            };
            match LinkConn::open(addr, via_usb, &self.identity, vec![p.fingerprint.clone()], hello, on_event, on_closed) {
                Ok(c) => return Ok((c, if via_usb { usb_serial.clone() } else { None })),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Send a one-way message to a device.
    pub fn send(&self, device_id: &str, body: Body) -> Result<()> {
        self.conn(device_id).ok_or_else(|| CoreError::link("companion not connected"))?.send(body)
    }

    pub fn request(&self, device_id: &str, body: Body, timeout: Duration) -> Result<pb::Envelope> {
        self.conn(device_id).ok_or_else(|| CoreError::link("companion not connected"))?.request(body, timeout)
    }
}

pub fn fxhash(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

/// adb over Wi-Fi or Tailscale ("ip:port" or an mDNS name), as opposed to USB.
/// Shown when a paired phone's app comes back with a different id.
pub const REINSTALLED: &str = "DroidDeck on this phone was reinstalled or its data cleared. Pair again.";

/// A short kind for a link error, for the UI (WP2 1): reinstalled, pin_mismatch,
/// refused, unreachable, timeout or other; empty when there is no error.
pub fn error_kind(err: &str) -> &'static str {
    let e = err.to_lowercase();
    if err.is_empty() {
        ""
    } else if err == REINSTALLED {
        "reinstalled"
    } else if e.contains("pin") || e.contains("certificate") || e.contains("fingerprint") || e.contains("unknownissuer") || e.contains("bad certificate") {
        "pin_mismatch"
    } else if e.contains("refused") {
        "refused"
    } else if e.contains("timed out") || e.contains("timeout") || e.contains("would block") {
        "timeout"
    } else if e.contains("unreachable") || e.contains("no route") || e.contains("no address") || e.contains("not found") {
        "unreachable"
    } else {
        "other"
    }
}

pub fn is_network_serial(serial: &str) -> bool {
    serial.contains(':') || serial.contains("._adb-tls-connect.")
}
