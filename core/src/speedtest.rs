//! Transfer speed test: upload + download a block of random data over one
//! connection (USB adb, Wi-Fi adb or the companion link) and measure latency.
//! Results are kept so different cables and Wi-Fi networks can be compared.

use crate::adb::AdbClient;
use crate::error::{CoreError, Result};
use crate::files::PhoneFs;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpeedRoute {
    /// adb serial, or `link:<id>` for the companion link
    pub id: String,
    /// "USB", "Wi-Fi adb", "Tailscale", "Companion link"
    pub kind: String,
    /// What the route runs over, e.g. "USB 5 Gb/s" or "Wi-Fi “Home” 5 GHz, 866 Mbps"
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpeedResult {
    pub id: i64,
    pub ts: i64,
    pub device: String,
    pub route_kind: String,
    pub route_detail: String,
    /// Your label, e.g. the cable or network name
    pub note: String,
    pub size_bytes: u64,
    /// MB/s (1 MB = 1,000,000 bytes)
    pub upload_mbps: f64,
    pub download_mbps: f64,
    pub latency_ms: f64,
}

#[uniffi::export(with_foreign)]
pub trait SpeedTestListener: Send + Sync {
    /// phase: "latency", "upload", "download"
    fn on_progress(&self, phase: String, done: u64, total: u64, mb_per_s: f64);
}

/// Parse the Wi-Fi state from `cmd wifi status` (Android 11+).
/// Returns (ssid, link speed Mbps, frequency MHz).
pub fn parse_wifi_status(out: &str) -> Option<(String, Option<u32>, Option<u32>)> {
    let ssid = out.find("SSID: \"").map(|i| {
        let rest = &out[i + 7..];
        rest[..rest.find('"').unwrap_or(rest.len())].to_string()
    })?;
    let num_after = |key: &str| -> Option<u32> {
        let i = out.find(key)?;
        out[i + key.len()..].trim_start().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
    };
    let link = num_after("Link speed:").or_else(|| num_after("Tx Link speed:"));
    let freq = num_after("Frequency:");
    Some((ssid, link, freq))
}

pub fn describe_wifi(ssid: &str, link: Option<u32>, freq: Option<u32>) -> String {
    let band = freq.map(|f| if f >= 5925 { "6 GHz" } else if f >= 4900 { "5 GHz" } else { "2.4 GHz" });
    let mut s = format!("Wi-Fi “{ssid}”");
    if let Some(b) = band {
        s.push_str(&format!(" {b}"));
    }
    if let Some(l) = link {
        s.push_str(&format!(", {l} Mbps link"));
    }
    s
}

pub fn phone_wifi(adb: &AdbClient, serial: &str) -> Option<String> {
    let out = adb.shell_ok(serial, "cmd wifi status").ok()?;
    let (ssid, link, freq) = parse_wifi_status(&out)?;
    Some(describe_wifi(&ssid, link, freq))
}

/// USB link speed of the phone (e.g. "480 Mb/s" = USB 2, "5 Gb/s" = USB 3),
/// found by its USB serial number, which equals the adb serial.
pub fn usb_link_speed(serial: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/sbin/system_profiler").args(["SPUSBHostDataType", "-json"]).output().ok()?;
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
        fn walk(v: &serde_json::Value, serial: &str) -> Option<String> {
            match v {
                serde_json::Value::Object(m) => {
                    if m.get("USBDeviceKeySerialNumber").and_then(|s| s.as_str()) == Some(serial) {
                        if let Some(sp) = m.get("USBDeviceKeyLinkSpeed").and_then(|s| s.as_str()) {
                            return Some(sp.to_string());
                        }
                    }
                    m.values().find_map(|c| walk(c, serial))
                }
                serde_json::Value::Array(a) => a.iter().find_map(|c| walk(c, serial)),
                _ => None,
            }
        }
        walk(&v, serial)
    }
    #[cfg(target_os = "linux")]
    {
        for e in std::fs::read_dir("/sys/bus/usb/devices").ok()?.flatten() {
            let s = std::fs::read_to_string(e.path().join("serial")).unwrap_or_default();
            if s.trim() == serial {
                let sp = std::fs::read_to_string(e.path().join("speed")).ok()?;
                let mbps: f64 = sp.trim().parse().ok()?;
                return Some(if mbps >= 1000.0 { format!("{} Gb/s", mbps / 1000.0) } else { format!("{mbps} Mb/s") });
            }
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = serial;
        None
    }
}

/// Deterministic, incompressible test data.
pub fn test_data(len: usize) -> Vec<u8> {
    let mut v = vec![0u8; len];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for chunk in v.chunks_mut(8) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let b = x.to_le_bytes();
        chunk.copy_from_slice(&b[..chunk.len()]);
    }
    v
}

struct CountingReader<'a> {
    data: &'a [u8],
    pos: usize,
}
impl Read for CountingReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

struct Sink(u64);
impl Write for Sink {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0 += b.len() as u64;
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Run the test. `ping` measures one round trip; `remote` is a scratch file path.
pub fn run(fs: &dyn PhoneFs, remote: &str, size: u64, ping: &dyn Fn() -> Result<()>, listener: &dyn SpeedTestListener) -> Result<(f64, f64, f64)> {
    // Latency: median of 7 round trips.
    let mut rtts = Vec::new();
    for i in 0..7 {
        let t = Instant::now();
        ping()?;
        rtts.push(t.elapsed().as_secs_f64() * 1000.0);
        listener.on_progress("latency".into(), i + 1, 7, 0.0);
    }
    rtts.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let latency = rtts[rtts.len() / 2];

    let data = test_data(size as usize);
    let t = Instant::now();
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut r = CountingReader { data: &data, pos: 0 };
    fs.write_from(remote, &mut r, Some(size), crate::db::now(), &mut |done, _| {
        if last.elapsed() > Duration::from_millis(150) {
            last = Instant::now();
            listener.on_progress("upload".into(), done, size, done as f64 / 1e6 / t.elapsed().as_secs_f64().max(1e-6));
        }
        true
    })?;
    let up = size as f64 / 1e6 / t.elapsed().as_secs_f64().max(1e-6);
    listener.on_progress("upload".into(), size, size, up);

    let t = Instant::now();
    let mut sink = Sink(0);
    fs.read_to(remote, &mut sink, &mut |done, _| {
        if last.elapsed() > Duration::from_millis(150) {
            last = Instant::now();
            listener.on_progress("download".into(), done, size, done as f64 / 1e6 / t.elapsed().as_secs_f64().max(1e-6));
        }
        true
    })?;
    let down = sink.0 as f64 / 1e6 / t.elapsed().as_secs_f64().max(1e-6);
    listener.on_progress("download".into(), size, size, down);
    let _ = fs.delete(remote);
    if sink.0 != size {
        return Err(CoreError::device(format!("read back {} of {size} bytes", sink.0)));
    }
    Ok((up, down, latency))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_status_parse() {
        let out = "Wifi is enabled\nWifi is connected to \"Home\"\nWifiInfo: SSID: \"Home 5G\", BSSID: aa:bb, MAC: 02:00, IP: /192.168.0.27, Security type: 2, Supplicant state: COMPLETED, Wi-Fi standard: 11ax, RSSI: -48, Link speed: 1201Mbps, Tx Link speed: 1201Mbps, Max Supported Tx Link speed: 2401Mbps, Rx Link speed: 960Mbps, Frequency: 5180MHz, Net ID: 3";
        let (ssid, link, freq) = parse_wifi_status(out).unwrap();
        assert_eq!(ssid, "Home 5G");
        assert_eq!(link, Some(1201));
        assert_eq!(freq, Some(5180));
        assert_eq!(describe_wifi(&ssid, link, freq), "Wi-Fi “Home 5G” 5 GHz, 1201 Mbps link");
        assert!(parse_wifi_status("Wifi is disabled").is_none());
    }

    #[test]
    fn data_is_incompressible_ish() {
        let d = test_data(4096);
        let distinct: std::collections::HashSet<u8> = d.iter().copied().collect();
        assert!(distinct.len() > 200);
        assert_eq!(test_data(100), test_data(100));
    }

    struct Quiet;
    impl SpeedTestListener for Quiet {
        fn on_progress(&self, _p: String, _d: u64, _t: u64, _m: f64) {}
    }

    #[test]
    fn run_against_memfs() {
        let mem = crate::files::MemFs::default();
        mem.mkdir("/sdcard").unwrap();
        let (up, down, lat) = run(&mem, "/sdcard/.t.bin", 2_000_000, &|| Ok(()), &Quiet).unwrap();
        assert!(up > 0.0 && down > 0.0 && lat >= 0.0);
        assert!(!mem.exists("/sdcard/.t.bin"));
    }
}
