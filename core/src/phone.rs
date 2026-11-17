//! Phone quick controls over adb (no companion needed): media keys, volume,
//! screenshot, open URL, post a notification, wireless-adb helpers.

use crate::adb::proto::shell_quote;
use crate::adb::{AdbClient, AdbServer};
use crate::error::{CoreError, Result};
use std::io::Read;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaKey {
    PlayPause,
    Next,
    Previous,
    Stop,
    VolumeUp,
    VolumeDown,
    Mute,
}

pub fn media_keycode(k: MediaKey) -> i32 {
    match k {
        MediaKey::PlayPause => 85,
        MediaKey::Next => 87,
        MediaKey::Previous => 88,
        MediaKey::Stop => 86,
        MediaKey::VolumeUp => 24,
        MediaKey::VolumeDown => 25,
        MediaKey::Mute => 164,
    }
}

pub fn send_media_key(adb: &AdbClient, serial: &str, k: MediaKey) -> Result<()> {
    adb.shell_ok(serial, &format!("input keyevent {}", media_keycode(k))).map(|_| ())
}

/// Parse `cmd media_session volume --get` output: "volume is 7 in range [0..15]".
pub fn parse_volume(out: &str) -> Option<(i32, i32)> {
    let i = out.find("volume is ")?;
    let rest = &out[i + 10..];
    let cur: i32 = rest.split_whitespace().next()?.parse().ok()?;
    let lb = rest.find("..")?;
    let max: i32 = rest[lb + 2..].trim_end_matches(|c: char| !c.is_ascii_digit()).split(']').next()?.trim().parse().ok()?;
    Some((cur, max))
}

/// Music stream volume (current, max).
pub fn get_volume(adb: &AdbClient, serial: &str) -> Result<(i32, i32)> {
    let out = adb.shell_ok(serial, "cmd media_session volume --stream 3 --get")?;
    parse_volume(&out).ok_or_else(|| CoreError::parse(format!("volume: {out}")))
}

pub fn set_volume(adb: &AdbClient, serial: &str, level: i32) -> Result<()> {
    adb.shell_ok(serial, &format!("cmd media_session volume --stream 3 --set {}", level.max(0))).map(|_| ())
}

pub fn screenshot_png(adb: &AdbClient, serial: &str) -> Result<Vec<u8>> {
    let mut s = adb.exec_stream(serial, "screencap -p")?;
    let mut data = Vec::new();
    s.read_to_end(&mut data)?;
    if !data.starts_with(b"\x89PNG") {
        return Err(CoreError::device("screencap failed (is the screen on?)"));
    }
    Ok(data)
}

pub fn open_url(adb: &AdbClient, serial: &str, url: &str) -> Result<()> {
    adb.shell_ok(serial, &format!("am start -a android.intent.action.VIEW -d {}", shell_quote(url))).map(|_| ())
}

/// Post a notification on the phone from the shell (used for "file received").
pub fn post_notification(adb: &AdbClient, serial: &str, title: &str, text: &str) -> Result<()> {
    adb.shell(serial, &format!("cmd notification post -S bigtext -t {} droiddeck {}", shell_quote(title), shell_quote(text))).map(|_| ())
}

pub fn wake_and_unlock_prompt(adb: &AdbClient, serial: &str) -> Result<()> {
    adb.shell_ok(serial, "input keyevent KEYCODE_WAKEUP; wm dismiss-keyguard").map(|_| ())
}

/// Wireless adb (Android 11+): `adb pair host:port code`.
pub fn pair_wireless(server: &AdbServer, host_port: &str, code: &str) -> Result<String> {
    server.run(&["pair", host_port, code]).map(|s| s.trim().to_string())
}

pub fn connect_wireless(server: &AdbServer, host_port: &str) -> Result<String> {
    let out = server.run(&["connect", host_port])?;
    if out.contains("connected to") {
        Ok(out.trim().to_string())
    } else {
        Err(CoreError::adb(out.trim()))
    }
}

/// Switch a USB-connected phone to adb-over-TCP on port 5555 and return its Wi-Fi IP.
pub fn enable_tcpip(server: &AdbServer, adb: &AdbClient, serial: &str) -> Result<String> {
    let ip = phone_wifi_ip(adb, serial)?;
    server.run(&["-s", serial, "tcpip", "5555"])?;
    Ok(format!("{ip}:5555"))
}

/// Parse `ip -o -4 addr show wlan0` → IP.
pub fn parse_ip_addr(out: &str) -> Option<String> {
    let i = out.find("inet ")?;
    let rest = &out[i + 5..];
    rest.split('/').next().map(|s| s.trim().to_string())
}

pub fn phone_wifi_ip(adb: &AdbClient, serial: &str) -> Result<String> {
    let out = adb.shell_ok(serial, "ip -o -4 addr show wlan0")?;
    parse_ip_addr(&out).ok_or_else(|| CoreError::device("phone is not on Wi-Fi"))
}

/// mDNS-advertised wireless-debugging services found by the adb server.
pub fn mdns_services(server: &AdbServer) -> Vec<String> {
    server
        .run(&["mdns", "services"])
        .map(|o| o.lines().skip(1).filter(|l| l.contains("_adb-tls-connect")).filter_map(|l| l.split_whitespace().last().map(|s| s.to_string())).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_parse() {
        assert_eq!(parse_volume("[v] Stream type: 3\nvolume is 7 in range [0..15]\n"), Some((7, 15)));
        assert_eq!(parse_volume("nope"), None);
    }

    #[test]
    fn ip_parse() {
        assert_eq!(parse_ip_addr("30: wlan0    inet 192.168.1.40/24 brd 192.168.1.255 scope global wlan0"), Some("192.168.1.40".into()));
    }
}
