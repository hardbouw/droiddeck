//! Native adb host-protocol client. Talks to the DroidDeck adb server on its
//! private port (5038) over TCP, so file listing, push/pull with progress and
//! shell commands need no extra processes.

pub mod proto;
pub mod server;

use crate::error::{CoreError, Result};
use proto::*;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub use server::{AdbServer, DROIDDECK_ADB_PORT};

pub const SYNC_CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ShellOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: i32,
}

impl ShellOutput {
    pub fn stdout_str(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
    pub fn ok(&self) -> bool {
        self.exit_code == 0
    }
}

/// Lightweight handle; every call opens its own TCP connection to the server.
#[derive(Debug, Clone)]
pub struct AdbClient {
    pub port: u16,
}

/// The longest a one-shot shell command may stay silent (a thorough `find` over a full phone fits).
const SHELL_TIMEOUT: Duration = Duration::from_secs(600);

impl AdbClient {
    pub fn new(port: u16) -> Self {
        Self { port }
    }

    pub fn connect(&self) -> Result<TcpStream> {
        let s = TcpStream::connect(("127.0.0.1", self.port))
            .map_err(|e| CoreError::adb(format!("cannot reach adb server on port {}: {e}", self.port)))?;
        s.set_nodelay(true).ok();
        // C16: nothing waits for ever on the adb server. Streams that may be quiet
        // for long (track-devices, shell and exec streams, scrcpy) clear the read timeout.
        s.set_read_timeout(Some(Duration::from_secs(30))).ok();
        s.set_write_timeout(Some(Duration::from_secs(30))).ok();
        Ok(s)
    }

    fn send_request(s: &mut TcpStream, req: &str) -> Result<()> {
        s.write_all(&encode_request(req))?;
        Self::read_status(s)
    }

    fn read_status(s: &mut impl Read) -> Result<()> {
        let mut st = [0u8; 4];
        s.read_exact(&mut st)?;
        match &st {
            b"OKAY" => Ok(()),
            b"FAIL" => {
                let msg = Self::read_hex_string(s).unwrap_or_else(|_| "unknown failure".into());
                Err(CoreError::adb(msg))
            }
            other => Err(CoreError::adb(format!("unexpected status {:?}", String::from_utf8_lossy(other)))),
        }
    }

    fn read_hex_string(s: &mut impl Read) -> Result<String> {
        let mut lb = [0u8; 4];
        s.read_exact(&mut lb)?;
        let len = parse_hex_len(&lb)?;
        let mut buf = vec![0u8; len];
        s.read_exact(&mut buf)?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    /// A one-shot host request that returns a length-prefixed string (e.g. `host:devices-l`).
    pub fn host_query(&self, req: &str) -> Result<String> {
        let mut s = self.connect()?;
        Self::send_request(&mut s, req)?;
        Self::read_hex_string(&mut s)
    }

    /// A host request whose reply is just OKAY (optionally followed by a second OKAY).
    pub fn host_command(&self, req: &str) -> Result<()> {
        let mut s = self.connect()?;
        Self::send_request(&mut s, req)
    }

    pub fn server_version(&self) -> Result<u32> {
        let v = self.host_query("host:version")?;
        u32::from_str_radix(v.trim(), 16).map_err(CoreError::parse)
    }

    pub fn devices_l(&self) -> Result<String> {
        self.host_query("host:devices-l")
    }

    /// Open the long-lived `track-devices -l` stream.
    pub fn track_devices(&self) -> Result<TcpStream> {
        let mut s = self.connect()?;
        Self::send_request(&mut s, "host:track-devices-l")?;
        s.set_read_timeout(None).ok();
        Ok(s)
    }

    /// The device's adb features, cached for a minute per server port and serial:
    /// every shell and sync call needs them, and asking each time cost a round
    /// trip per file (FT5).
    pub fn features(&self, serial: &str) -> Result<Vec<String>> {
        use std::collections::HashMap;
        use std::sync::{Mutex, OnceLock};
        use std::time::Instant;
        type Cache = Mutex<HashMap<(u16, String), (Vec<String>, Instant)>>;
        static CACHE: OnceLock<Cache> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let key = (self.port, serial.to_string());
        if let Some((f, at)) = cache.lock().unwrap().get(&key) {
            if at.elapsed() < Duration::from_secs(60) {
                return Ok(f.clone());
            }
        }
        let f = self.host_query(&format!("host-serial:{serial}:features"))?;
        let f: Vec<String> = f.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        cache.lock().unwrap().insert(key, (f.clone(), Instant::now()));
        Ok(f)
    }

    /// Open a stream to a device service (shell:, sync:, localabstract:..., tcp:...).
    pub fn open_service(&self, serial: &str, service: &str) -> Result<TcpStream> {
        let mut s = self.connect()?;
        Self::send_request(&mut s, &format!("host:transport:{serial}"))?;
        Self::send_request(&mut s, service)?;
        // Device services may be quiet for long (a still screen, a waiting helper);
        // callers that expect an answer set their own limit.
        s.set_read_timeout(None).ok();
        Ok(s)
    }

    /// Run a shell command and collect its output. Uses shell protocol v2 when
    /// available so the exit code is known.
    pub fn shell(&self, serial: &str, cmd: &str) -> Result<ShellOutput> {
        let v2 = self.features(serial).map(|f| f.iter().any(|x| x == "shell_v2")).unwrap_or(false);
        if v2 {
            let mut s = self.open_service(serial, &format!("shell,v2,raw:{cmd}"))?;
            s.set_read_timeout(Some(SHELL_TIMEOUT)).ok();
            let mut out = ShellOutput { stdout: vec![], stderr: vec![], exit_code: -1 };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 16384];
            loop {
                let n = s.read(&mut tmp)?;
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                let (pkts, used) = split_shell_v2(&buf);
                buf.drain(..used);
                for (id, data) in pkts {
                    match id {
                        SHELL_STDOUT => out.stdout.extend(data),
                        SHELL_STDERR => out.stderr.extend(data),
                        SHELL_EXIT => {
                            out.exit_code = data.first().copied().unwrap_or(255) as i32;
                        }
                        _ => {}
                    }
                }
                if out.exit_code >= 0 {
                    break;
                }
            }
            Ok(out)
        } else {
            let mut s = self.open_service(serial, &format!("shell:{cmd}; echo \"\n__DDRC=$?\""))?;
            s.set_read_timeout(Some(SHELL_TIMEOUT)).ok();
            let mut data = Vec::new();
            s.read_to_end(&mut data)?;
            let text = String::from_utf8_lossy(&data).into_owned();
            let (body, code) = match text.rfind("\n__DDRC=") {
                Some(i) => (text[..i].to_string(), text[i + 8..].trim().parse().unwrap_or(-1)),
                None => (text.clone(), 0),
            };
            Ok(ShellOutput { stdout: body.into_bytes(), stderr: vec![], exit_code: code })
        }
    }

    /// Shell command whose stdout is returned as a String; fails on non-zero exit.
    pub fn shell_ok(&self, serial: &str, cmd: &str) -> Result<String> {
        let o = self.shell(serial, cmd)?;
        if !o.ok() {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            let msg = if err.is_empty() { o.stdout_str().trim().to_string() } else { err };
            return Err(CoreError::device(format!("`{cmd}` failed ({}): {msg}", o.exit_code)));
        }
        Ok(o.stdout_str())
    }

    /// Raw (v1) shell stream for long-running processes whose stdout we read incrementally.
    pub fn shell_stream(&self, serial: &str, cmd: &str) -> Result<TcpStream> {
        self.open_service(serial, &format!("shell:{cmd}"))
    }

    /// `exec:` service: binary-clean stdin/stdout, no pty.
    pub fn exec_stream(&self, serial: &str, cmd: &str) -> Result<TcpStream> {
        self.open_service(serial, &format!("exec:{cmd}"))
    }

    pub fn forward(&self, serial: &str, local: &str, remote: &str) -> Result<()> {
        let mut s = self.connect()?;
        Self::send_request(&mut s, &format!("host-serial:{serial}:forward:{local};{remote}"))?;
        // Newer servers send a second OKAY (and maybe a port); ignore errors here.
        let _ = Self::read_status(&mut s);
        Ok(())
    }

    pub fn kill_forward(&self, serial: &str, local: &str) -> Result<()> {
        self.host_command(&format!("host-serial:{serial}:killforward:{local}"))
    }

    pub fn reverse(&self, serial: &str, remote: &str, local: &str) -> Result<()> {
        let mut s = self.open_service(serial, &format!("reverse:forward:{remote};{local}"))?;
        let _ = Self::read_status(&mut s);
        Ok(())
    }

    // ---------- sync protocol ----------

    pub fn sync(&self, serial: &str) -> Result<SyncSession> {
        let v2 = self.features(serial).map(|f| f.iter().any(|x| x == "stat_v2")).unwrap_or(false);
        let s = self.open_service(serial, "sync:")?;
        s.set_read_timeout(Some(Duration::from_secs(60))).ok();
        Ok(SyncSession { s, v2 })
    }
}

/// An open `sync:` session. Not thread-safe; open one per operation/thread.
pub struct SyncSession {
    s: TcpStream,
    v2: bool,
}

/// Progress callback: (bytes done, total bytes if known). Return false to cancel.
pub type ProgressFn<'a> = &'a mut dyn FnMut(u64, Option<u64>) -> bool;

impl SyncSession {
    fn read_id(&mut self) -> Result<[u8; 4]> {
        let mut id = [0u8; 4];
        self.s.read_exact(&mut id)?;
        Ok(id)
    }

    fn read_fail(&mut self) -> CoreError {
        let mut lb = [0u8; 4];
        if self.s.read_exact(&mut lb).is_err() {
            return CoreError::device("sync failure");
        }
        let len = le_u32(&lb) as usize;
        let mut m = vec![0u8; len.min(1 << 16)];
        let _ = self.s.read_exact(&mut m);
        CoreError::device(String::from_utf8_lossy(&m).into_owned())
    }

    pub fn list(&mut self, path: &str) -> Result<Vec<SyncStat>> {
        let id: &[u8; 4] = if self.v2 { b"LIS2" } else { b"LIST" };
        self.s.write_all(&sync_request(id, path.as_bytes()))?;
        let mut out = Vec::new();
        loop {
            let rid = self.read_id()?;
            let fixed = if self.v2 { DENT_V2_FIXED } else { DENT_V1_FIXED };
            match &rid {
                b"DENT" | b"DNT2" => {
                    let mut fb = vec![0u8; fixed];
                    self.s.read_exact(&mut fb)?;
                    let nlen = le_u32(&fb[fixed - 4..]) as usize;
                    // C20: a file name is never longer than this; don't trust the phone's length.
                    if nlen > 4096 {
                        return Err(CoreError::adb(format!("bad directory entry (name length {nlen})")));
                    }
                    let mut full = fb;
                    let mut nb = vec![0u8; nlen];
                    self.s.read_exact(&mut nb)?;
                    full.extend(nb);
                    let parsed = if self.v2 { parse_dent_v2(&full)? } else { parse_dent_v1(&full)? };
                    if let Some((st, _)) = parsed {
                        if st.name != "." && st.name != ".." {
                            out.push(st);
                        }
                    }
                }
                b"DONE" => {
                    let mut fb = vec![0u8; fixed];
                    self.s.read_exact(&mut fb)?;
                    break;
                }
                b"FAIL" => return Err(self.read_fail()),
                other => return Err(CoreError::parse(format!("unexpected LIST reply {:?}", String::from_utf8_lossy(other)))),
            }
        }
        Ok(out)
    }

    pub fn stat(&mut self, path: &str) -> Result<SyncStat> {
        if self.v2 {
            self.s.write_all(&sync_request(b"STA2", path.as_bytes()))?;
            let rid = self.read_id()?;
            if &rid != b"STA2" {
                return Err(CoreError::parse("unexpected STA2 reply"));
            }
            let mut b = [0u8; 68];
            self.s.read_exact(&mut b)?;
            parse_stat_v2(&b)
        } else {
            self.s.write_all(&sync_request(b"STAT", path.as_bytes()))?;
            let rid = self.read_id()?;
            if &rid != b"STAT" {
                return Err(CoreError::parse("unexpected STAT reply"));
            }
            let mut b = [0u8; 12];
            self.s.read_exact(&mut b)?;
            parse_stat_v1(&b)
        }
    }

    /// Pull a remote file into `w`.
    pub fn pull_to(&mut self, remote: &str, w: &mut dyn Write, total: Option<u64>, progress: ProgressFn) -> Result<u64> {
        self.request_recv(remote)?;
        self.read_recv(w, total, progress)
    }

    /// Ask for a file; its data is read with `read_recv`. Several requests may
    /// be outstanding: the answers come back in order (FT5).
    pub fn request_recv(&mut self, remote: &str) -> Result<()> {
        self.s.write_all(&sync_request(b"RECV", remote.as_bytes()))?;
        Ok(())
    }

    /// Read the data of the oldest outstanding `request_recv`.
    pub fn read_recv(&mut self, w: &mut dyn Write, total: Option<u64>, progress: ProgressFn) -> Result<u64> {
        let mut done = 0u64;
        let mut buf = vec![0u8; SYNC_CHUNK];
        loop {
            let rid = self.read_id()?;
            match &rid {
                b"DATA" => {
                    let mut lb = [0u8; 4];
                    self.s.read_exact(&mut lb)?;
                    let len = le_u32(&lb) as usize;
                    if len > buf.len() {
                        buf.resize(len, 0);
                    }
                    self.s.read_exact(&mut buf[..len])?;
                    w.write_all(&buf[..len])?;
                    done += len as u64;
                    if !progress(done, total) {
                        // Abandon the connection; the server cleans up.
                        let _ = self.s.shutdown(Shutdown::Both);
                        return Err(CoreError::Cancelled);
                    }
                }
                b"DONE" => {
                    let mut lb = [0u8; 4];
                    self.s.read_exact(&mut lb)?;
                    return Ok(done);
                }
                b"FAIL" => return Err(self.read_fail()),
                other => return Err(CoreError::parse(format!("unexpected RECV reply {:?}", String::from_utf8_lossy(other)))),
            }
        }
    }

    pub fn pull_file(&mut self, remote: &str, local: &Path, progress: ProgressFn) -> Result<u64> {
        let total = self.stat(remote).ok().filter(|s| s.exists()).map(|s| s.size);
        let tmp = local.with_extension(format!(
            "{}droiddeck-part",
            local.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()
        ));
        let mut f = std::fs::File::create(&tmp)?;
        let r = self.pull_to(remote, &mut f, total, progress);
        drop(f);
        match r {
            Ok(n) => {
                std::fs::rename(&tmp, local)?;
                Ok(n)
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Push bytes from `r` to `remote` with the given unix mode and mtime.
    /// Send a file without waiting for the phone's answer; read it later with
    /// `read_ack` (in order). Lets many small files go back to back (FT5).
    pub fn send_no_ack(&mut self, r: &mut dyn Read, remote: &str, mode: u32, mtime: u32, total: Option<u64>, progress: ProgressFn) -> Result<u64> {
        let spec = format!("{remote},{mode}");
        self.s.write_all(&sync_request(b"SEND", spec.as_bytes()))?;
        let mut buf = vec![0u8; SYNC_CHUNK];
        let mut done = 0u64;
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            self.s.write_all(&sync_header(b"DATA", n as u32))?;
            self.s.write_all(&buf[..n])?;
            done += n as u64;
            if !progress(done, total) {
                let _ = self.s.shutdown(Shutdown::Both);
                return Err(CoreError::Cancelled);
            }
        }
        self.s.write_all(&sync_header(b"DONE", mtime))?;
        Ok(done)
    }

    /// The phone's answer to one `send_no_ack`.
    pub fn read_ack(&mut self) -> Result<()> {
        let rid = self.read_id()?;
        match &rid {
            b"OKAY" => {
                let mut lb = [0u8; 4];
                self.s.read_exact(&mut lb)?;
                Ok(())
            }
            b"FAIL" => Err(self.read_fail()),
            other => Err(CoreError::parse(format!("unexpected SEND reply {:?}", String::from_utf8_lossy(other)))),
        }
    }

    pub fn push_from(&mut self, r: &mut dyn Read, remote: &str, mode: u32, mtime: u32, total: Option<u64>, progress: ProgressFn) -> Result<u64> {
        let spec = format!("{remote},{mode}");
        self.s.write_all(&sync_request(b"SEND", spec.as_bytes()))?;
        let mut buf = vec![0u8; SYNC_CHUNK];
        let mut done = 0u64;
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 {
                break;
            }
            self.s.write_all(&sync_header(b"DATA", n as u32))?;
            self.s.write_all(&buf[..n])?;
            done += n as u64;
            if !progress(done, total) {
                let _ = self.s.shutdown(Shutdown::Both);
                return Err(CoreError::Cancelled);
            }
        }
        self.s.write_all(&sync_header(b"DONE", mtime))?;
        let rid = self.read_id()?;
        match &rid {
            b"OKAY" => {
                let mut lb = [0u8; 4];
                self.s.read_exact(&mut lb)?;
                Ok(done)
            }
            b"FAIL" => Err(self.read_fail()),
            other => Err(CoreError::parse(format!("unexpected SEND reply {:?}", String::from_utf8_lossy(other)))),
        }
    }

    pub fn push_file(&mut self, local: &Path, remote: &str, progress: ProgressFn) -> Result<u64> {
        let mut f = std::fs::File::open(local)?;
        let md = f.metadata()?;
        let mtime = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as u32)
            .unwrap_or(0);
        self.push_from(&mut f, remote, 0o100644, mtime, Some(md.len()), progress)
    }

    pub fn quit(mut self) {
        let _ = self.s.write_all(&sync_header(b"QUIT", 0));
    }
}

/// Cancellation flag helper shared by long operations.
#[derive(Debug, Default)]
pub struct CancelFlag(AtomicBool);
impl CancelFlag {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst)
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}
