//! Phone clipboard via the shell-user helper (android/helper → assets/droiddeck-helper.jar).
//! One helper process per device; it reports clipboard changes and accepts SET commands.

use crate::adb::proto::shell_quote;
use crate::adb::AdbClient;
use crate::error::{CoreError, Result};
use base64::Engine;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const HELPER_JAR: &[u8] = include_bytes!("../assets/droiddeck-helper.jar");
pub const HELPER_REMOTE: &str = "/data/local/tmp/droiddeck-helper.jar";
pub const HELPER_CLASS: &str = "za.co.hbit.droiddeck.helper.Main";

#[derive(Debug, Clone, PartialEq)]
pub enum HelperEvent {
    Ready(u32),
    Text(String),
    Image { uri: String, mime: String },
    Ok,
    Err(String),
}

/// Parse one helper stdout line.
pub fn parse_helper_line(line: &str) -> Option<HelperEvent> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let line = line.trim_end_matches(['\r', '\n']);
    let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
    match cmd {
        "READY" => Some(HelperEvent::Ready(rest.trim().parse().unwrap_or(0))),
        "TEXT" => b64.decode(rest.trim()).ok().map(|b| HelperEvent::Text(String::from_utf8_lossy(&b).into_owned())),
        "IMG" => {
            let (u, mime) = rest.split_once(' ').unwrap_or((rest, "image/png"));
            let uri = b64.decode(u.trim()).ok().map(|b| String::from_utf8_lossy(&b).into_owned())?;
            Some(HelperEvent::Image { uri, mime: mime.trim().to_string() })
        }
        "OK" => Some(HelperEvent::Ok),
        "ERR" => Some(HelperEvent::Err(rest.to_string())),
        _ => None,
    }
}

pub fn encode_set(text: &str) -> String {
    format!("SET {}\n", base64::engine::general_purpose::STANDARD.encode(text.as_bytes()))
}

/// Push the helper jar if missing or changed.
pub fn ensure_helper(adb: &AdbClient, serial: &str) -> Result<()> {
    let mut s = adb.sync(serial)?;
    let st = s.stat(HELPER_REMOTE)?;
    if st.exists() && st.size == HELPER_JAR.len() as u64 {
        s.quit();
        return Ok(());
    }
    let mut r = HELPER_JAR;
    s.push_from(&mut r, HELPER_REMOTE, 0o100644, 0, Some(HELPER_JAR.len() as u64), &mut |_, _| true)?;
    s.quit();
    Ok(())
}

pub fn helper_command(mode: &str) -> String {
    format!("CLASSPATH={HELPER_REMOTE} app_process / {HELPER_CLASS} {mode}")
}

pub enum PhoneClip {
    Text(String),
    /// Local PNG/JPEG path of an image copied on the phone.
    Image(PathBuf),
}

pub type ClipCallback = Arc<dyn Fn(&str, PhoneClip) + Send + Sync>;

struct Session {
    writer: TcpStream,
}

/// Manages helper sessions for all devices.
pub struct ClipboardService {
    adb: AdbClient,
    sessions: Mutex<HashMap<String, Session>>,
    cb: ClipCallback,
    image_dir: PathBuf,
}

impl ClipboardService {
    pub fn new(adb: AdbClient, image_dir: PathBuf, cb: ClipCallback) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&image_dir);
        Arc::new(Self { adb, sessions: Mutex::new(HashMap::new()), cb, image_dir })
    }

    pub fn is_running(&self, serial: &str) -> bool {
        self.sessions.lock().unwrap().contains_key(serial)
    }

    /// Start the helper for a device (idempotent).
    pub fn start(self: &Arc<Self>, serial: &str) -> Result<()> {
        if self.is_running(serial) {
            return Ok(());
        }
        ensure_helper(&self.adb, serial)?;
        let stream = self.adb.exec_stream(serial, &helper_command("serve"))?;
        let writer = stream.try_clone()?;
        self.sessions.lock().unwrap().insert(serial.to_string(), Session { writer });
        let me = Arc::clone(self);
        let serial = serial.to_string();
        std::thread::Builder::new()
            .name(format!("dd-clip-{serial}"))
            .spawn(move || {
                let reader = BufReader::new(stream);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    match parse_helper_line(&line) {
                        Some(HelperEvent::Text(t)) => (me.cb)(&serial, PhoneClip::Text(t)),
                        Some(HelperEvent::Image { uri, mime }) => {
                            match me.fetch_image(&serial, &uri, &mime) {
                                Ok(p) => (me.cb)(&serial, PhoneClip::Image(p)),
                                Err(e) => log::warn!("clipboard image {uri}: {e}"),
                            }
                        }
                        Some(HelperEvent::Err(e)) => log::warn!("clipboard helper on {serial}: {e}"),
                        Some(HelperEvent::Ready(sdk)) => log::info!("clipboard helper ready on {serial} (sdk {sdk})"),
                        _ => {}
                    }
                }
                me.sessions.lock().unwrap().remove(&serial);
                log::info!("clipboard helper on {serial} stopped");
            })?;
        Ok(())
    }

    pub fn stop(&self, serial: &str) {
        if let Some(mut s) = self.sessions.lock().unwrap().remove(serial) {
            let _ = s.writer.write_all(b"QUIT\n");
            let _ = s.writer.shutdown(Shutdown::Both);
        }
    }

    pub fn stop_all(&self) {
        let keys: Vec<String> = self.sessions.lock().unwrap().keys().cloned().collect();
        for k in keys {
            self.stop(&k);
        }
    }

    /// Set the phone clipboard to `text`.
    pub fn set_text(self: &Arc<Self>, serial: &str, text: &str) -> Result<()> {
        if !self.is_running(serial) {
            self.start(serial)?;
        }
        let mut g = self.sessions.lock().unwrap();
        let s = g.get_mut(serial).ok_or_else(|| CoreError::device("clipboard helper not running"))?;
        s.writer.write_all(encode_set(text).as_bytes())?;
        Ok(())
    }

    /// Ask the helper to re-send the current clip (manual "pull").
    pub fn request_current(self: &Arc<Self>, serial: &str) -> Result<()> {
        if !self.is_running(serial) {
            self.start(serial)?;
        }
        let mut g = self.sessions.lock().unwrap();
        let s = g.get_mut(serial).ok_or_else(|| CoreError::device("clipboard helper not running"))?;
        s.writer.write_all(b"GET\n")?;
        Ok(())
    }

    /// Image clips are content:// URIs; the shell `content` tool can read
    /// many of them (screenshots, MediaStore). Best effort.
    fn fetch_image(&self, serial: &str, uri: &str, mime: &str) -> Result<PathBuf> {
        let mut s = self.adb.exec_stream(serial, &format!("content read --uri {}", shell_quote(uri)))?;
        let mut data = Vec::new();
        s.read_to_end(&mut data)?;
        if data.len() < 16 || data.starts_with(b"Error") || data.starts_with(b"java.") {
            return Err(CoreError::device(format!("cannot read {uri}: {}", String::from_utf8_lossy(&data[..data.len().min(200)]))));
        }
        let ext = match mime {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "png",
        };
        let path = self.image_dir.join(format!("clip-{}.{}", crate::db::now_ms(), ext));
        std::fs::write(&path, &data)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_lines() {
        assert_eq!(parse_helper_line("READY 36"), Some(HelperEvent::Ready(36)));
        assert_eq!(parse_helper_line("TEXT aMOpbGxv"), Some(HelperEvent::Text("héllo".into())));
        assert_eq!(
            parse_helper_line("IMG Y29udGVudDovL3gveQ== image/png"),
            Some(HelperEvent::Image { uri: "content://x/y".into(), mime: "image/png".into() })
        );
        assert_eq!(parse_helper_line("ERR boom"), Some(HelperEvent::Err("boom".into())));
        assert_eq!(parse_helper_line("garbage"), None);
        assert_eq!(encode_set("hi"), "SET aGk=\n");
    }

    #[test]
    fn helper_jar_is_embedded() {
        assert!(HELPER_JAR.len() > 100);
        assert_eq!(&HELPER_JAR[..2], b"PK");
    }
}
