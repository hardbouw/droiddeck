//! `DeviceTracker`: follows `adb track-devices -l`, keeps a live device list,
//! enriches connected devices with props + battery and emits change events.

use crate::adb::{proto::split_length_prefixed, AdbClient};
use crate::device::{self, BatteryInfo, DeviceEntry, DeviceProps, DeviceState, Transport};
use std::collections::BTreeMap;
use std::io::Read;
use std::net::Shutdown;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Snapshot of one device as shown in the UI tables.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DeviceInfo {
    pub serial: String,
    pub state: DeviceState,
    pub transport: Transport,
    /// Friendly name: device_name setting, else marketing name, else model.
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    pub android_version: String,
    pub sdk: String,
    pub battery_percent: Option<i32>,
    pub charging: bool,
    pub battery_status: String,
    pub battery_temp_c: Option<f32>,
    pub usb_path: Option<String>,
    pub product: Option<String>,
    /// True when the companion app link is up for this device.
    pub link_connected: bool,
    /// Hint shown for unauthorized / no-permission rows, empty otherwise.
    pub hint: String,
    /// Physical phone id (hardware serial), the same over USB and Wi-Fi. Empty until read.
    pub phone_id: String,
    /// Other connections to the same phone that are hidden behind this one
    /// (e.g. the Wi-Fi adb serial while USB is plugged in).
    pub other_routes: Vec<String>,
}

impl DeviceInfo {
    pub fn from_entry(e: &DeviceEntry) -> Self {
        let hint = match e.state {
            DeviceState::Unauthorized => "Accept the USB debugging prompt on the phone".to_string(),
            DeviceState::NoPermissions => "No USB permission: check udev rules (see docs/BUILD.md)".to_string(),
            // DV9: a hint that fits the route.
            DeviceState::Offline if e.serial.contains(':') => "Wi-Fi connection lost: DroidDeck reconnects when the phone is reachable again".to_string(),
            DeviceState::Offline => "Device offline: unplug and plug in again".to_string(),
            DeviceState::Authorizing => "Waiting for authorisation…".to_string(),
            _ => String::new(),
        };
        let model = e.model.clone().unwrap_or_default();
        DeviceInfo {
            serial: e.serial.clone(),
            state: e.state,
            transport: e.transport,
            name: if model.is_empty() { e.serial.clone() } else { model.clone() },
            manufacturer: String::new(),
            model,
            android_version: String::new(),
            sdk: String::new(),
            battery_percent: None,
            charging: false,
            battery_status: String::new(),
            battery_temp_c: None,
            usb_path: e.usb.clone(),
            product: e.product.clone(),
            link_connected: false,
            hint,
            phone_id: String::new(),
            other_routes: vec![],
        }
    }

    pub fn apply_props(&mut self, p: &DeviceProps) {
        if !p.manufacturer.is_empty() {
            self.manufacturer = p.manufacturer.clone();
        }
        if !p.model.is_empty() {
            self.model = p.model.clone();
        }
        self.android_version = p.android_version.clone();
        if !p.hw_serial.is_empty() {
            self.phone_id = p.hw_serial.clone();
        }
        self.sdk = p.sdk.clone();
        self.name = [&p.device_name, &p.marketing_name, &p.model]
            .iter()
            .find(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| self.name.clone());
    }

    pub fn apply_battery(&mut self, b: &BatteryInfo) {
        self.battery_percent = Some(b.percent());
        self.charging = b.charging;
        self.battery_status = b.status.clone();
        self.battery_temp_c = Some(b.temperature_c);
    }
}

/// Speed rank of a connection: lower is faster.
pub fn route_rank(d: &DeviceInfo) -> u8 {
    if d.state != DeviceState::Device {
        return 9;
    }
    match d.transport {
        Transport::Usb => 0,
        Transport::Wifi => 1,
        Transport::Link => 2,
        _ => 3,
    }
}

/// Collapse several connections to the same phone into one row: the fastest
/// usable route is shown, the others are listed in `other_routes`.
pub fn merge_routes(list: Vec<DeviceInfo>) -> Vec<DeviceInfo> {
    let mut out: Vec<DeviceInfo> = Vec::new();
    let mut by_phone: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut sorted = list;
    sorted.sort_by_key(route_rank);
    for d in sorted {
        if d.phone_id.is_empty() {
            out.push(d);
            continue;
        }
        match by_phone.get(&d.phone_id) {
            Some(&i) => {
                let best = &mut out[i];
                best.other_routes.push(d.serial.clone());
                best.link_connected |= d.link_connected;
            }
            None => {
                by_phone.insert(d.phone_id.clone(), out.len());
                out.push(d);
            }
        }
    }
    out.sort_by(|a, b| a.serial.cmp(&b.serial));
    out
}

pub type DevicesCallback = Arc<dyn Fn(Vec<DeviceInfo>) + Send + Sync>;
pub type EnsureServer = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Default)]
struct State {
    devices: BTreeMap<String, DeviceInfo>,
    /// serials with props already fetched (or in flight)
    enriched: BTreeMap<String, Instant>,
}

pub struct DeviceTracker {
    adb: AdbClient,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    cb: DevicesCallback,
    threads: Mutex<Vec<JoinHandle<()>>>,
    stream: Arc<Mutex<Option<std::net::TcpStream>>>,
}

/// Merge a fresh `devices -l` list into the current map. Returns true on change.
/// Kept as a free function so it's unit-testable without a server.
/// Rows added by the link (`link:<id>`) or MTP (`mtp:<bus>:<dev>`) layer.
fn is_synthetic(serial: &str) -> bool {
    serial.starts_with("link:") || serial.starts_with("mtp:")
}

pub fn merge_entries(current: &mut BTreeMap<String, DeviceInfo>, entries: &[DeviceEntry]) -> (bool, Vec<String>) {
    let mut changed = false;
    let mut need_enrich = Vec::new();
    let seen: std::collections::BTreeSet<&str> = entries.iter().map(|e| e.serial.as_str()).collect();
    let before = current.len();
    // C7: rows the link or MTP layer added aren't in adb's list; keep them.
    current.retain(|k, _| seen.contains(k.as_str()) || is_synthetic(k));
    if current.len() != before {
        changed = true;
    }
    for e in entries {
        match current.get_mut(&e.serial) {
            Some(d) => {
                if d.state != e.state {
                    let fresh = DeviceInfo::from_entry(e);
                    d.state = e.state;
                    d.hint = fresh.hint;
                    changed = true;
                    if e.state == DeviceState::Device {
                        need_enrich.push(e.serial.clone());
                    }
                }
                if d.model.is_empty() {
                    if let Some(m) = &e.model {
                        d.model = m.clone();
                        d.name = m.clone();
                        changed = true;
                    }
                }
            }
            None => {
                current.insert(e.serial.clone(), DeviceInfo::from_entry(e));
                changed = true;
                if e.state == DeviceState::Device {
                    need_enrich.push(e.serial.clone());
                }
            }
        }
    }
    (changed, need_enrich)
}

impl DeviceTracker {
    pub fn new(adb: AdbClient, cb: DevicesCallback) -> Arc<Self> {
        Arc::new(Self {
            adb,
            state: Arc::new(Mutex::new(State::default())),
            stop: Arc::new(AtomicBool::new(false)),
            cb,
            threads: Mutex::new(Vec::new()),
            stream: Arc::new(Mutex::new(None)),
        })
    }

    pub fn snapshot(&self) -> Vec<DeviceInfo> {
        self.state.lock().unwrap().devices.values().cloned().collect()
    }

    pub fn get(&self, serial: &str) -> Option<DeviceInfo> {
        self.state.lock().unwrap().devices.get(serial).cloned()
    }

    /// Update a device in place (used by the link layer to flag `link_connected`).
    pub fn update<F: FnOnce(&mut DeviceInfo)>(&self, serial: &str, f: F) {
        let snap = {
            let mut st = self.state.lock().unwrap();
            match st.devices.get_mut(serial) {
                Some(d) => {
                    f(d);
                    Some(st.devices.values().cloned().collect::<Vec<_>>())
                }
                None => None,
            }
        };
        if let Some(s) = snap {
            (self.cb)(s);
        }
    }

    fn emit(&self) {
        (self.cb)(self.snapshot());
    }

    pub fn start(self: &Arc<Self>, ensure_server: EnsureServer) {
        let me = Arc::clone(self);
        let h = std::thread::Builder::new()
            .name("dd-track".into())
            .spawn(move || me.track_loop(ensure_server))
            .expect("spawn tracker");
        let me2 = Arc::clone(self);
        let h2 = std::thread::Builder::new()
            .name("dd-battery".into())
            .spawn(move || me2.battery_loop())
            .expect("spawn battery");
        self.threads.lock().unwrap().extend([h, h2]);
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(s) = self.stream.lock().unwrap().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
        for h in self.threads.lock().unwrap().drain(..) {
            let _ = h.join();
        }
    }

    fn track_loop(self: Arc<Self>, ensure_server: EnsureServer) {
        while !self.stop.load(Ordering::SeqCst) {
            let stream = match self.adb.track_devices() {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("track-devices failed: {e}; restarting server");
                    ensure_server();
                    self.sleep(Duration::from_millis(800));
                    continue;
                }
            };
            *self.stream.lock().unwrap() = stream.try_clone().ok();
            let mut stream = stream;
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                if self.stop.load(Ordering::SeqCst) {
                    return;
                }
                match stream.read(&mut tmp) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        buf.extend_from_slice(&tmp[..n]);
                        match split_length_prefixed(&buf) {
                            Ok((msgs, used)) => {
                                buf.drain(..used);
                                for m in msgs {
                                    self.on_payload(&m);
                                }
                            }
                            Err(e) => {
                                log::warn!("bad track-devices data: {e}");
                                buf.clear();
                            }
                        }
                    }
                }
            }
            if self.stop.load(Ordering::SeqCst) {
                return;
            }
            // Stream dropped: server died. Clear list so UI doesn't show stale rows.
            {
                let mut st = self.state.lock().unwrap();
                st.devices.retain(|k, _| is_synthetic(k));
                st.enriched.clear();
            }
            self.emit();
            ensure_server();
            self.sleep(Duration::from_millis(500));
        }
    }

    fn sleep(&self, d: Duration) {
        let end = Instant::now() + d;
        while Instant::now() < end && !self.stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn on_payload(self: &Arc<Self>, payload: &str) {
        let entries = device::parse_devices_l(payload);
        let (changed, enrich) = {
            let mut st = self.state.lock().unwrap();
            let r = merge_entries(&mut st.devices, &entries);
            let keys: Vec<String> = st.enriched.keys().cloned().collect();
            for k in keys {
                if !st.devices.contains_key(&k) {
                    st.enriched.remove(&k);
                }
            }
            r
        };
        if changed {
            self.emit();
        }
        for serial in enrich {
            self.spawn_enrich(serial);
        }
    }

    fn spawn_enrich(self: &Arc<Self>, serial: String) {
        {
            let mut st = self.state.lock().unwrap();
            st.enriched.insert(serial.clone(), Instant::now());
        }
        let me = Arc::clone(self);
        std::thread::spawn(move || {
            let props = device::read_props(&me.adb, &serial);
            let batt = device::read_battery(&me.adb, &serial).ok().flatten();
            let mut st = me.state.lock().unwrap();
            if let Some(d) = st.devices.get_mut(&serial) {
                if let Ok(p) = &props {
                    d.apply_props(p);
                }
                if let Some(b) = &batt {
                    d.apply_battery(b);
                }
                drop(st);
                me.emit();
            }
        });
    }

    /// Refresh battery level for connected devices every 20 s.
    fn battery_loop(self: Arc<Self>) {
        while !self.stop.load(Ordering::SeqCst) {
            self.sleep(Duration::from_secs(20));
            let serials: Vec<String> = self
                .snapshot()
                .into_iter()
                .filter(|d| d.state == DeviceState::Device && d.transport != Transport::Mtp)
                .map(|d| d.serial)
                .collect();
            let mut any = false;
            for s in serials {
                if let Ok(Some(b)) = device::read_battery(&self.adb, &s) {
                    let mut st = self.state.lock().unwrap();
                    if let Some(d) = st.devices.get_mut(&s) {
                        let before = (d.battery_percent, d.charging);
                        d.apply_battery(&b);
                        any |= before != (d.battery_percent, d.charging);
                    }
                }
            }
            if any {
                self.emit();
            }
        }
    }

    /// Force a battery refresh now (e.g. when the menu opens).
    pub fn refresh_battery(&self, serial: &str) {
        if let Ok(Some(b)) = device::read_battery(&self.adb, serial) {
            self.update(serial, |d| d.apply_battery(&b));
        }
    }

    /// Insert/remove synthetic devices (MTP or link-only devices).
    pub fn upsert_synthetic(&self, info: DeviceInfo) {
        {
            let mut st = self.state.lock().unwrap();
            st.devices.insert(info.serial.clone(), info);
        }
        self.emit();
    }

    pub fn remove_synthetic(&self, serial: &str) {
        let removed = self.state.lock().unwrap().devices.remove(serial).is_some();
        if removed {
            self.emit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_rows_survive_adb_changes() {
        let mut cur = BTreeMap::new();
        let link = DeviceEntry { serial: "link:abc".into(), state: DeviceState::Device, transport: Transport::Link, model: None, product: None, device: None, usb: None, transport_id: None };
        cur.insert("link:abc".to_string(), DeviceInfo::from_entry(&link));
        let usb = DeviceEntry { serial: "R5C".into(), state: DeviceState::Device, transport: Transport::Usb, model: None, product: None, device: None, usb: None, transport_id: None };
        merge_entries(&mut cur, &[usb]);
        merge_entries(&mut cur, &[]);
        assert!(cur.contains_key("link:abc"));
        assert!(!cur.contains_key("R5C"));
    }

    #[test]
    fn routes_prefer_usb() {
        let mk = |serial: &str, t: Transport, id: &str| {
            let mut d = DeviceInfo::from_entry(&device::parse_devices_l(&format!("{serial} device transport_id:1\n"))[0]);
            d.transport = t;
            d.phone_id = id.into();
            d
        };
        let merged = merge_routes(vec![mk("100.64.10.20:5555", Transport::Wifi, "R5C"), mk("R5CXYZ", Transport::Usb, "R5C"), mk("other", Transport::Usb, "")]);
        assert_eq!(merged.len(), 2);
        let phone = merged.iter().find(|d| d.phone_id == "R5C").unwrap();
        assert_eq!(phone.serial, "R5CXYZ");
        assert_eq!(phone.other_routes, vec!["100.64.10.20:5555".to_string()]);
        // USB unplugged: Wi-Fi takes over
        let merged = merge_routes(vec![mk("100.64.10.20:5555", Transport::Wifi, "R5C")]);
        assert_eq!(merged[0].serial, "100.64.10.20:5555");
    }

    #[test]
    fn merge_add_change_remove() {
        let mut map = BTreeMap::new();
        let e1 = device::parse_devices_l("ABC unauthorized usb:1-1 transport_id:1\n");
        let (ch, en) = merge_entries(&mut map, &e1);
        assert!(ch);
        assert!(en.is_empty());
        assert_eq!(map["ABC"].hint, "Accept the USB debugging prompt on the phone");
        let e2 = device::parse_devices_l("ABC device usb:1-1 product:x model:SM_S938B device:e3q transport_id:1\n");
        let (ch, en) = merge_entries(&mut map, &e2);
        assert!(ch);
        assert_eq!(en, vec!["ABC".to_string()]);
        assert_eq!(map["ABC"].hint, "");
        assert_eq!(map["ABC"].model, "SM S938B");
        let (ch, _) = merge_entries(&mut map, &[]);
        assert!(ch);
        assert!(map.is_empty());
    }
}
