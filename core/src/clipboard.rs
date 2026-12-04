//! Phone clipboard via the shell-user helper (android/helper → assets/droiddeck-helper.jar).
//! One helper process per phone (on its best adb route); it reports clipboard
//! changes and accepts SET commands. Text only (Hardus's decision D1).

use crate::adb::AdbClient;
use crate::error::{CoreError, Result};
use base64::Engine;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const HELPER_JAR: &[u8] = include_bytes!("../assets/droiddeck-helper.jar");
/// Where the helper goes on the phone. The name carries a checksum of the jar,
/// so a changed helper is always pushed (a size check alone can miss it).
pub fn helper_remote() -> &'static str {
    static P: OnceLock<String> = OnceLock::new();
    P.get_or_init(|| {
        let mut h: u32 = 0x811c_9dc5;
        for b in HELPER_JAR {
            h = (h ^ *b as u32).wrapping_mul(0x0100_0193);
        }
        format!("/data/local/tmp/droiddeck-helper-{h:08x}.jar")
    })
}
pub const HELPER_CLASS: &str = "za.co.hbit.droiddeck.helper.Main";

#[derive(Debug, Clone, PartialEq)]
pub enum HelperEvent {
    Ready(u32),
    Text(String),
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
        // Older helpers report image clips; DroidDeck syncs text only.
        "IMG" => None,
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
    let st = s.stat(helper_remote())?;
    if st.exists() && st.size == HELPER_JAR.len() as u64 {
        s.quit();
        return Ok(());
    }
    let mut r = HELPER_JAR;
    s.push_from(&mut r, helper_remote(), 0o100644, 0, Some(HELPER_JAR.len() as u64), &mut |_, _| true)?;
    s.quit();
    Ok(())
}

pub fn helper_command(mode: &str) -> String {
    format!("CLASSPATH={} app_process / {HELPER_CLASS} {mode}", helper_remote())
}

/// (serial, text) for each copy the helper reports.
pub type ClipCallback = Arc<dyn Fn(&str, String) + Send + Sync>;

/// How long an echo of our own write can take to come back.
pub const ECHO_WINDOW: Duration = Duration::from_secs(10);

/// Remembers the text we just wrote to one side, so the first report of that
/// same text coming back is dropped. It only drops once, and any other text
/// clears it: copying "A" again later (after "B") is a real copy (CB1).
#[derive(Default)]
pub struct EchoGuard {
    pending: Option<(String, Instant)>,
}

impl EchoGuard {
    pub fn wrote(&mut self, text: &str) {
        self.pending = Some((text.to_string(), Instant::now()));
    }

    /// True if `text` is the echo of our own write.
    pub fn is_echo(&mut self, text: &str) -> bool {
        matches!(self.pending.take(), Some((t, at)) if t == text && at.elapsed() < ECHO_WINDOW)
    }

    pub fn clear(&mut self) {
        self.pending = None;
    }
}

struct Session {
    writer: TcpStream,
}

/// Manages helper sessions for all devices.
pub struct ClipboardService {
    adb: AdbClient,
    sessions: Mutex<HashMap<String, Session>>,
    /// Why the helper last failed to start or stopped, per serial.
    errors: Mutex<HashMap<String, String>>,
    /// A manual pull waiting for the helper's answer (TEXT or ERR), per serial.
    waiters: Mutex<HashMap<String, std::sync::mpsc::Sender<std::result::Result<(), String>>>>,
    cb: ClipCallback,
}

impl ClipboardService {
    pub fn new(adb: AdbClient, cb: ClipCallback) -> Arc<Self> {
        Arc::new(Self { adb, sessions: Mutex::new(HashMap::new()), errors: Mutex::new(HashMap::new()), waiters: Mutex::new(HashMap::new()), cb })
    }

    pub fn running(&self) -> Vec<String> {
        self.sessions.lock().unwrap().keys().cloned().collect()
    }

    pub fn last_error(&self, serial: &str) -> Option<String> {
        self.errors.lock().unwrap().get(serial).cloned()
    }

    pub fn is_running(&self, serial: &str) -> bool {
        self.sessions.lock().unwrap().contains_key(serial)
    }

    /// Start the helper for a device (idempotent).
    pub fn start(self: &Arc<Self>, serial: &str) -> Result<()> {
        if self.is_running(serial) {
            return Ok(());
        }
        let started = ensure_helper(&self.adb, serial).and_then(|_| self.adb.exec_stream(serial, &helper_command("serve")));
        let stream = match started {
            Ok(s) => s,
            Err(e) => {
                self.errors.lock().unwrap().insert(serial.to_string(), e.to_string());
                return Err(e);
            }
        };
        self.errors.lock().unwrap().remove(serial);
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
                        Some(HelperEvent::Text(t)) => {
                            (me.cb)(&serial, t);
                            if let Some(w) = me.waiters.lock().unwrap().remove(&serial) {
                                let _ = w.send(Ok(()));
                            }
                        }
                        Some(HelperEvent::Err(e)) => {
                            log::warn!("clipboard helper on {serial}: {e}");
                            // An answer to a pull is for the user, not a helper fault.
                            match me.waiters.lock().unwrap().remove(&serial) {
                                Some(w) => {
                                    let _ = w.send(Err(e));
                                }
                                None => {
                                    me.errors.lock().unwrap().insert(serial.clone(), e);
                                }
                            }
                        }
                        Some(HelperEvent::Ready(sdk)) => log::info!("clipboard helper ready on {serial} (sdk {sdk})"),
                        _ => {}
                    }
                }
                // The supervisor in the core starts it again (CB3).
                me.sessions.lock().unwrap().remove(&serial);
                me.errors.lock().unwrap().entry(serial.clone()).or_insert_with(|| "the helper stopped".into());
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

    /// Ask the helper for the current clip (manual "pull") and wait up to 3 s
    /// for it; the text itself arrives through the callback (L4).
    pub fn request_current(self: &Arc<Self>, serial: &str) -> Result<()> {
        if !self.is_running(serial) {
            self.start(serial)?;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.waiters.lock().unwrap().insert(serial.to_string(), tx);
        {
            let mut g = self.sessions.lock().unwrap();
            let s = g.get_mut(serial).ok_or_else(|| CoreError::device("clipboard helper not running"))?;
            s.writer.write_all(b"GET\n")?;
        }
        let r = rx.recv_timeout(Duration::from_secs(3));
        self.waiters.lock().unwrap().remove(serial);
        match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(CoreError::device(e)),
            Err(_) => Err(CoreError::device("The phone didn't answer. Unlock it and try again")),
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_lines() {
        assert_eq!(parse_helper_line("READY 36"), Some(HelperEvent::Ready(36)));
        assert_eq!(parse_helper_line("TEXT aMOpbGxv"), Some(HelperEvent::Text("héllo".into())));
        assert_eq!(parse_helper_line("IMG Y29udGVudDovL3gveQ== image/png"), None, "text only (D1)");
        assert_eq!(parse_helper_line("ERR boom"), Some(HelperEvent::Err("boom".into())));
        assert_eq!(parse_helper_line("garbage"), None);
        assert_eq!(encode_set("hi"), "SET aGk=\n");
    }

    #[test]
    fn helper_jar_is_embedded() {
        assert!(HELPER_JAR.len() > 100);
        assert_eq!(&HELPER_JAR[..2], b"PK");
    }

    #[test]
    fn helper_remote_name_tracks_the_jar() {
        let r = helper_remote();
        assert!(r.starts_with("/data/local/tmp/droiddeck-helper-") && r.ends_with(".jar"));
        assert!(helper_command("serve").contains(r));
    }

    /// CB1: copy A on the desktop (sent to the phone), then B on the phone, then A
    /// on the phone again: the second A is a real copy and must not be dropped.
    #[test]
    fn echo_guard_drops_only_the_echo() {
        let mut to_phone = EchoGuard::default();
        to_phone.wrote("A");
        assert!(to_phone.is_echo("A"), "the helper reporting our own write");
        assert!(!to_phone.is_echo("B"));
        assert!(!to_phone.is_echo("A"), "A copied again on the phone is real");

        // The phone reports something else before the echo: the guard is cleared.
        to_phone.wrote("C");
        assert!(!to_phone.is_echo("B"));
        assert!(!to_phone.is_echo("C"));
    }

    /// CB1 the other way: phone B → desktop, desktop copies C, then B again.
    #[test]
    fn echo_guard_other_direction() {
        let mut to_desktop = EchoGuard::default();
        to_desktop.wrote("B");
        assert!(to_desktop.is_echo("B"), "the desktop UI reporting the clip we applied");
        assert!(!to_desktop.is_echo("C"));
        assert!(!to_desktop.is_echo("B"));
    }

    #[test]
    fn echo_guard_expires() {
        let mut g = EchoGuard { pending: Some(("A".into(), Instant::now() - ECHO_WINDOW - Duration::from_secs(1))) };
        assert!(!g.is_echo("A"));
    }
}
