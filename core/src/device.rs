//! Device list entries, `devices -l` parsing, and device-info parsing
//! (getprop, dumpsys battery).

use crate::adb::AdbClient;
use crate::error::Result;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum DeviceState {
    Device,
    Unauthorized,
    Offline,
    Authorizing,
    NoPermissions,
    Other,
}

impl DeviceState {
    pub fn parse(s: &str) -> Self {
        match s {
            "device" => Self::Device,
            "unauthorized" => Self::Unauthorized,
            "offline" => Self::Offline,
            "authorizing" => Self::Authorizing,
            "no" | "no permissions" => Self::NoPermissions,
            _ => Self::Other,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Device => "connected",
            Self::Unauthorized => "unauthorized",
            Self::Offline => "offline",
            Self::Authorizing => "authorizing",
            Self::NoPermissions => "no permissions",
            Self::Other => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Transport {
    Usb,
    Wifi,
    Link,
    Mtp,
    Unknown,
}

impl Transport {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Usb => "USB",
            Self::Wifi => "Wi-Fi",
            Self::Link => "Link",
            Self::Mtp => "MTP",
            Self::Unknown => "?",
        }
    }
}

/// One row of `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub serial: String,
    pub state: DeviceState,
    pub transport: Transport,
    pub model: Option<String>,
    pub product: Option<String>,
    pub device: Option<String>,
    pub usb: Option<String>,
    pub transport_id: Option<String>,
}

/// Parse the full payload of `host:devices-l` / one `track-devices-l` message.
pub fn parse_devices_l(payload: &str) -> Vec<DeviceEntry> {
    payload.lines().filter_map(parse_device_line).collect()
}

pub fn parse_device_line(line: &str) -> Option<DeviceEntry> {
    let line = line.trim();
    if line.is_empty() || line.starts_with("List of devices") || line.starts_with('*') {
        return None;
    }
    let mut parts = line.split_whitespace();
    let serial = parts.next()?.to_string();
    let rest: Vec<&str> = parts.collect();
    // State may be "no permissions" (two words, followed by a hint in brackets).
    let (state, attrs_start) = match rest.first() {
        Some(&"no") if rest.get(1).map(|s| s.starts_with("permissions")).unwrap_or(false) => {
            // skip until the closing bracket of the hint if present
            let mut i = 2;
            if line.contains('[') {
                while i < rest.len() && !rest[i - 1].ends_with(']') {
                    i += 1;
                }
            }
            (DeviceState::NoPermissions, i.min(rest.len()))
        }
        Some(s) => (DeviceState::parse(s), 1),
        None => return None,
    };
    let mut kv: HashMap<&str, String> = HashMap::new();
    for a in &rest[attrs_start..] {
        if let Some((k, v)) = a.split_once(':') {
            kv.insert(k, v.to_string());
        }
    }
    let transport = if kv.contains_key("usb") {
        Transport::Usb
    } else if serial.contains("._adb-tls-connect.") || serial.contains(':') {
        Transport::Wifi
    } else if serial.starts_with("emulator-") {
        Transport::Unknown
    } else {
        // USB devices on macOS don't always report `usb:` — assume USB.
        Transport::Usb
    };
    Some(DeviceEntry {
        serial,
        state,
        transport,
        model: kv.get("model").map(|m| m.replace('_', " ")),
        product: kv.get("product").cloned(),
        device: kv.get("device").cloned(),
        usb: kv.get("usb").cloned(),
        transport_id: kv.get("transport_id").cloned(),
    })
}

/// Properties read from a device in `device` state.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct DeviceProps {
    pub manufacturer: String,
    pub model: String,
    pub marketing_name: String,
    pub android_version: String,
    pub sdk: String,
    pub device_name: String,
    /// Hardware serial (ro.serialno): the same over USB and Wi-Fi, so it
    /// identifies the physical phone across connections.
    pub hw_serial: String,
}

/// Parse `getprop` output (`[key]: [value]` lines).
pub fn parse_getprop(out: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for line in out.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('[') {
            if let Some((k, v)) = rest.split_once("]: [") {
                let v = v.strip_suffix(']').unwrap_or(v);
                m.insert(k.to_string(), v.to_string());
            }
        }
    }
    m
}

pub fn props_from_getprop(m: &HashMap<String, String>) -> DeviceProps {
    let g = |k: &str| m.get(k).cloned().unwrap_or_default();
    let marketing = ["ro.product.vendor.marketname", "ro.product.marketname", "ro.config.marketing_name"]
        .iter()
        .find_map(|k| m.get(*k).filter(|v| !v.is_empty()).cloned())
        .unwrap_or_default();
    DeviceProps {
        manufacturer: g("ro.product.manufacturer"),
        model: g("ro.product.model"),
        marketing_name: marketing,
        android_version: g("ro.build.version.release"),
        sdk: g("ro.build.version.sdk"),
        device_name: String::new(),
        hw_serial: ["ro.serialno", "ro.boot.serialno"].iter().find_map(|k| m.get(*k).filter(|v| !v.is_empty()).cloned()).unwrap_or_default(),
    }
}

/// Battery status from `dumpsys battery`.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct BatteryInfo {
    pub level: i32,
    pub scale: i32,
    pub charging: bool,
    pub status: String,
    pub temperature_c: f32,
    pub plugged: String,
}

impl BatteryInfo {
    pub fn percent(&self) -> i32 {
        if self.scale > 0 && self.scale != 100 {
            self.level * 100 / self.scale
        } else {
            self.level
        }
    }
}

pub fn parse_dumpsys_battery(out: &str) -> Option<BatteryInfo> {
    let mut kv: HashMap<String, String> = HashMap::new();
    for line in out.lines() {
        if let Some((k, v)) = line.trim().split_once(':') {
            // Only the first occurrence counts (Samsung adds extra sections later).
            kv.entry(k.trim().to_string()).or_insert_with(|| v.trim().to_string());
        }
    }
    let level: i32 = kv.get("level")?.parse().ok()?;
    let scale: i32 = kv.get("scale").and_then(|s| s.parse().ok()).unwrap_or(100);
    let status_code: i32 = kv.get("status").and_then(|s| s.parse().ok()).unwrap_or(1);
    let status = match status_code {
        2 => "charging",
        3 => "discharging",
        4 => "not charging",
        5 => "full",
        _ => "unknown",
    }
    .to_string();
    let mut plugged = Vec::new();
    for (k, name) in [("AC powered", "AC"), ("USB powered", "USB"), ("Wireless powered", "wireless"), ("Dock powered", "dock")] {
        if kv.get(k).map(|v| v == "true").unwrap_or(false) {
            plugged.push(name);
        }
    }
    let temperature_c = kv.get("temperature").and_then(|t| t.parse::<f32>().ok()).map(|t| t / 10.0).unwrap_or(0.0);
    Some(BatteryInfo {
        level,
        scale,
        charging: status_code == 2 || status_code == 5 && !plugged.is_empty(),
        status,
        temperature_c,
        plugged: plugged.join(", "),
    })
}

/// Read props + battery from a device.
pub fn read_props(adb: &AdbClient, serial: &str) -> Result<DeviceProps> {
    let out = adb.shell_ok(serial, "getprop")?;
    let m = parse_getprop(&out);
    let mut p = props_from_getprop(&m);
    if let Ok(name) = adb.shell_ok(serial, "settings get global device_name") {
        let n = name.trim();
        if !n.is_empty() && n != "null" {
            p.device_name = n.to_string();
        }
    }
    Ok(p)
}

pub fn read_battery(adb: &AdbClient, serial: &str) -> Result<Option<BatteryInfo>> {
    let out = adb.shell_ok(serial, "dumpsys battery")?;
    Ok(parse_dumpsys_battery(&out))
}

/// Storage volumes visible to the shell user: internal storage plus SD cards.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StorageVolume {
    pub id: String,
    pub label: String,
    pub path: String,
    pub removable: bool,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

/// IPv4 addresses a desktop can use to reach the phone over the network
/// (Wi-Fi and VPNs such as Tailscale; mobile data and loopback are skipped).
/// Input: `ip -4 -o addr show`.
pub fn parse_reachable_ips(out: &str) -> Vec<String> {
    let mut v = Vec::new();
    for line in out.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        let Some(ifname) = cols.get(1) else { continue };
        if !(ifname.starts_with("wlan") || ifname.starts_with("tun") || ifname.starts_with("eth") || ifname.starts_with("tailscale")) {
            continue;
        }
        if let Some(i) = cols.iter().position(|c| *c == "inet") {
            if let Some(ip) = cols.get(i + 1).and_then(|a| a.split('/').next()) {
                if !v.contains(&ip.to_string()) {
                    v.push(ip.to_string());
                }
            }
        }
    }
    // LAN first (fastest), then VPN.
    v.sort_by_key(|ip| if ip.starts_with("100.") { 1 } else { 0 });
    v
}

/// Parse `df -k` (toybox) output for the given paths.
pub fn parse_df_k(out: &str) -> HashMap<String, (u64, u64)> {
    let mut m = HashMap::new();
    for line in out.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 6 {
            let total: u64 = cols[1].parse().unwrap_or(0);
            let avail: u64 = cols[3].parse().unwrap_or(0);
            m.insert(cols[5].to_string(), (total * 1024, avail * 1024));
        }
    }
    m
}

/// Parse `ls /storage` to find SD card volume ids (format XXXX-XXXX).
pub fn parse_storage_ls(out: &str) -> Vec<String> {
    out.split_whitespace()
        .filter(|n| *n != "emulated" && *n != "self" && !n.is_empty())
        .filter(|n| n.len() == 9 && n.as_bytes()[4] == b'-')
        .map(|s| s.to_string())
        .collect()
}

pub fn list_volumes(adb: &AdbClient, serial: &str) -> Result<Vec<StorageVolume>> {
    let mut vols = vec![StorageVolume {
        id: "internal".into(),
        label: "Internal storage".into(),
        path: "/storage/emulated/0".into(),
        removable: false,
        total_bytes: 0,
        free_bytes: 0,
    }];
    if let Ok(out) = adb.shell_ok(serial, "ls /storage") {
        for id in parse_storage_ls(&out) {
            vols.push(StorageVolume {
                label: format!("SD card ({id})"),
                path: format!("/storage/{id}"),
                id,
                removable: true,
                total_bytes: 0,
                free_bytes: 0,
            });
        }
    }
    let paths: Vec<String> = vols.iter().map(|v| v.path.clone()).collect();
    if let Ok(out) = adb.shell_ok(serial, &format!("df -k {}", paths.join(" "))) {
        let m = parse_df_k(&out);
        for v in vols.iter_mut() {
            // toybox df prints the mount point, which for internal is /storage/emulated
            let key = m.keys().find(|k| v.path.starts_with(k.as_str())).cloned();
            if let Some(k) = key {
                let (t, f) = m[&k];
                v.total_bytes = t;
                v.free_bytes = f;
            }
        }
    }
    Ok(vols)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_labels() {
        assert_eq!(DeviceState::parse("device"), DeviceState::Device);
        assert_eq!(DeviceState::parse("weird"), DeviceState::Other);
    }

    #[test]
    fn reachable_ips() {
        let out = "1: lo    inet 127.0.0.1/8 scope host lo\n30: wlan0    inet 192.168.0.27/24 brd 192.168.0.255 scope global wlan0\n40: rmnet_data2    inet 55.28.21.120/28 scope global rmnet_data2\n50: tun1    inet 100.64.10.20/32 scope global tun1\n";
        assert_eq!(parse_reachable_ips(out), vec!["192.168.0.27".to_string(), "100.64.10.20".to_string()]);
    }

    #[test]
    fn battery_percent_scale() {
        let b = BatteryInfo { level: 50, scale: 200, ..Default::default() };
        assert_eq!(b.percent(), 25);
    }
}
