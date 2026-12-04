//! Screen mirroring through scrcpy-server (Apache 2.0), pinned to v5.0.1
//! (scripts/fetch-scrcpy-server.sh). The server streams raw H.264 over an adb
//! tunnel; the desktop UI decodes it (VideoToolbox on Mac, GStreamer on Fedora).
//! View only: scrcpy always runs with control=false and DroidDeck never sends
//! input to the phone (Hardus's banking app objects to remote control; D4).

use crate::adb::AdbClient;
use crate::error::{CoreError, Result};
use std::io::Read;
use std::net::{Shutdown, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SCRCPY_VERSION: &str = "5.0.1";
pub const SERVER_REMOTE: &str = "/data/local/tmp/droiddeck-scrcpy-server.jar";

pub const FLAG_SESSION: u64 = 1 << 63;
pub const FLAG_CONFIG: u64 = 1 << 62;
pub const FLAG_KEY_FRAME: u64 = 1 << 61;

/// Find the scrcpy-server jar: env, next to the executable / app Resources, vendor/.
pub fn find_server() -> Result<PathBuf> {
    let mut c: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("DROIDDECK_SCRCPY_SERVER") {
        c.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent() {
            c.push(d.join("scrcpy-server"));
            c.push(d.join("../Resources/scrcpy-server"));
            c.push(d.join("../share/droiddeck/scrcpy-server"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let mut d = Some(cwd.as_path());
        while let Some(dir) = d {
            c.push(dir.join("vendor/scrcpy-server"));
            d = dir.parent();
        }
    }
    c.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/scrcpy-server")));
    if let Some(h) = dirs::home_dir() {
        c.push(h.join(".local/share/droiddeck/scrcpy-server"));
    }
    // The Fedora RPM's copy (when the binary isn't the one in /usr/bin).
    if cfg!(target_os = "linux") {
        c.push(PathBuf::from("/usr/share/droiddeck/scrcpy-server"));
    }
    c.into_iter().find(|p| p.is_file()).ok_or_else(|| CoreError::unsupported("scrcpy-server missing: run scripts/fetch-scrcpy-server.sh"))
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MirrorOptions {
    /// Longest side in pixels (0 = native)
    pub max_size: u32,
    pub bit_rate: u32,
    pub max_fps: u32,
    pub stay_awake: bool,
    /// Stream a phone camera instead of the screen (webcam; Android 12+, adb only).
    pub camera: bool,
    /// "back" or "front"
    pub camera_facing: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MirrorQuality {
    /// For slow links (Wi-Fi, Tailscale relay): 1024 px, 2.5 Mbit/s, 30 fps.
    Fast,
    /// 1440 px, 5 Mbit/s, 60 fps.
    Balanced,
    /// Full resolution up to 1920 px, 10 Mbit/s, 60 fps (USB).
    Sharp,
}

/// Mirroring options for a quality preset.
#[uniffi::export]
pub fn mirror_preset(quality: MirrorQuality) -> MirrorOptions {
    let (max_size, bit_rate, max_fps) = match quality {
        MirrorQuality::Fast => (1024, 2_500_000, 30),
        MirrorQuality::Balanced => (1440, 5_000_000, 60),
        MirrorQuality::Sharp => (1920, 10_000_000, 60),
    };
    MirrorOptions { max_size, bit_rate, max_fps, ..Default::default() }
}

impl Default for MirrorOptions {
    fn default() -> Self {
        Self {
            max_size: 1920,
            bit_rate: 8_000_000,
            max_fps: 60,
            stay_awake: true,
            camera: false,
            camera_facing: "back".into(),
        }
    }
}

impl MirrorOptions {
    /// Settings for using the phone as a webcam.
    pub fn webcam(facing: &str) -> Self {
        Self { max_size: 1280, bit_rate: 6_000_000, max_fps: 30, camera: true, camera_facing: facing.to_string(), ..Default::default() }
    }
}

pub fn server_args(scid: u32, o: &MirrorOptions) -> String {
    let source = if o.camera {
        let facing = if o.camera_facing == "front" { "front" } else { "back" };
        // A keyframe every second so photos/recordings can start straight away.
        format!(" video_source=camera camera_facing={facing} video_codec_options=i-frame-interval=1")
    } else {
        String::new()
    };
    format!(
        "CLASSPATH={SERVER_REMOTE} app_process / com.genymobile.scrcpy.Server {SCRCPY_VERSION} scid={scid:08x} log_level=info \
         video=true audio=false control=false tunnel_forward=true video_codec=h264 max_size={} video_bit_rate={} max_fps={} \
         stay_awake={} clipboard_autosync=false power_off_on_close=false cleanup=true \
         send_device_meta=true send_frame_meta=true send_dummy_byte=true send_stream_meta=true{source}",
        o.max_size, o.bit_rate, o.max_fps, o.stay_awake
    )
}

/// One parsed 12-byte header from the video stream.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamHeader {
    Session { width: u32, height: u32 },
    Packet { pts: u64, config: bool, key_frame: bool, size: u32 },
}

pub fn parse_header(h: &[u8; 12]) -> StreamHeader {
    let v = u64::from_be_bytes([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]]);
    if v & FLAG_SESSION != 0 {
        let width = u32::from_be_bytes([h[4], h[5], h[6], h[7]]);
        let height = u32::from_be_bytes([h[8], h[9], h[10], h[11]]);
        StreamHeader::Session { width, height }
    } else {
        StreamHeader::Packet {
            pts: v & (FLAG_KEY_FRAME - 1),
            config: v & FLAG_CONFIG != 0,
            key_frame: v & FLAG_KEY_FRAME != 0,
            size: u32::from_be_bytes([h[8], h[9], h[10], h[11]]),
        }
    }
}

/// Receives the decoded-ready stream. Implemented by the UI layers.
#[uniffi::export(with_foreign)]
pub trait MirrorSink: Send + Sync {
    fn on_started(&self, device_name: String, codec_id: u32);
    fn on_session(&self, width: u32, height: u32);
    /// One H.264 access unit in Annex-B format. `config` packets carry SPS/PPS.
    fn on_packet(&self, data: Vec<u8>, pts_us: u64, config: bool, key_frame: bool);
    fn on_stopped(&self, reason: String);
}

#[derive(uniffi::Object)]
pub struct MirrorSession {
    video: Mutex<Option<TcpStream>>,
    shell: Mutex<Option<TcpStream>>,
    stopped: Arc<AtomicBool>,
    width: AtomicU32,
    height: AtomicU32,
    pub serial: String,
    /// Set for Wi-Fi mirroring through the companion app (screen capture).
    link: Option<Arc<crate::link::LinkConn>>,
}

impl MirrorSession {
    pub fn start(adb: &AdbClient, serial: &str, opts: MirrorOptions, sink: Arc<dyn MirrorSink>) -> Result<Arc<Self>> {
        let jar = find_server()?;
        let data = std::fs::read(&jar)?;
        {
            let mut s = adb.sync(serial)?;
            let st = s.stat(SERVER_REMOTE)?;
            if !(st.exists() && st.size == data.len() as u64) {
                let mut r = data.as_slice();
                s.push_from(&mut r, SERVER_REMOTE, 0o100644, 0, Some(data.len() as u64), &mut |_, _| true)?;
            }
            s.quit();
        }
        let scid: u32 = rand::random::<u32>() & 0x7fff_ffff;
        let shell = adb.shell_stream(serial, &server_args(scid, &opts))?;
        let shell_reader = shell.try_clone()?;
        std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(shell_reader);
            let mut line = String::new();
            while std::io::BufRead::read_line(&mut r, &mut line).map(|n| n > 0).unwrap_or(false) {
                log::info!("scrcpy: {}", line.trim_end());
                line.clear();
            }
        });
        let socket = format!("localabstract:scrcpy_{scid:08x}");
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut video = loop {
            if let Ok(mut s) = adb.open_service(serial, &socket) {
                let mut b = [0u8; 1];
                if s.read_exact(&mut b).is_ok() {
                    break s;
                }
            }
            if Instant::now() > deadline {
                let _ = shell.shutdown(Shutdown::Both);
                return Err(CoreError::device("scrcpy-server did not start (is the screen unlocked?)"));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let mut name = [0u8; 64];
        video.read_exact(&mut name)?;
        let device_name = String::from_utf8_lossy(&name).trim_end_matches('\0').to_string();
        let mut codec = [0u8; 4];
        video.read_exact(&mut codec)?;
        let codec_id = u32::from_be_bytes(codec);
        if codec_id == 0 {
            return Err(CoreError::device("video stream disabled by the device"));
        }
        if codec_id == 1 {
            return Err(CoreError::device("video encoder error on the device"));
        }
        let session = Arc::new(Self {
            video: Mutex::new(video.try_clone().ok()),
            shell: Mutex::new(Some(shell)),
            stopped: Arc::new(AtomicBool::new(false)),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            serial: serial.to_string(),
            link: None,
        });
        sink.on_started(device_name, codec_id);
        let me = Arc::clone(&session);
        std::thread::Builder::new().name("dd-mirror".into()).spawn(move || {
            let reason = me.video_loop(&mut video, &*sink);
            me.stop();
            sink.on_stopped(reason);
        })?;
        Ok(session)
    }

    /// Mirror over the companion link (no adb): the phone asks for screen-capture
    /// consent, then streams H.264 in the same framing as scrcpy-server.
    pub fn start_link(conn: Arc<crate::link::LinkConn>, identity: &crate::link::tls::Identity, serial: &str, opts: MirrorOptions, sink: Arc<dyn MirrorSink>) -> Result<Arc<Self>> {
        use crate::link::{connect_tls, pb, read_frame, write_frame, Body};
        let (mut s, _) = connect_tls(conn.addr, identity, vec![conn.peer_fingerprint.clone()], Duration::from_secs(10))?;
        let open = pb::BulkOpen { op: pb::bulk_open::Op::Mirror as i32, path: String::new(), size: opts.max_size as u64, mtime: opts.bit_rate as i64 };
        write_frame(&mut s, &pb::Envelope { id: 1, reply_to: 0, body: Some(Body::BulkOpen(open)) })?;
        // The user has up to 90 s to accept the screen-capture prompt on the phone.
        s.sock.set_read_timeout(Some(Duration::from_secs(95))).ok();
        let reply = read_frame(&mut s)?;
        match reply.body {
            Some(Body::FileReply(r)) if r.ok => {}
            Some(Body::FileReply(r)) => return Err(CoreError::device(r.error)),
            _ => return Err(CoreError::link("unexpected mirror reply")),
        }
        let mut codec = [0u8; 4];
        s.read_exact(&mut codec)?;
        s.sock.set_read_timeout(Some(Duration::from_secs(30))).ok();
        let session = Arc::new(Self {
            video: Mutex::new(s.sock.try_clone().ok()),
            shell: Mutex::new(None),
            stopped: Arc::new(AtomicBool::new(false)),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            serial: serial.to_string(),
            link: Some(conn.clone()),
        });
        let name = if conn.hello.name.is_empty() { conn.hello.model.clone() } else { conn.hello.name.clone() };
        sink.on_started(name, u32::from_be_bytes(codec));
        let me = Arc::clone(&session);
        std::thread::Builder::new().name("dd-mirror-link".into()).spawn(move || {
            let reason = me.video_loop(&mut s, &*sink);
            me.stop();
            sink.on_stopped(reason);
        })?;
        Ok(session)
    }

    fn video_loop(&self, video: &mut dyn Read, sink: &dyn MirrorSink) -> String {
        let mut h = [0u8; 12];
        loop {
            if self.stopped.load(Ordering::SeqCst) {
                return "stopped".into();
            }
            if let Err(e) = video.read_exact(&mut h) {
                return if self.stopped.load(Ordering::SeqCst) { "stopped".into() } else { format!("stream ended: {e}") };
            }
            match parse_header(&h) {
                StreamHeader::Session { width, height } => {
                    self.width.store(width, Ordering::SeqCst);
                    self.height.store(height, Ordering::SeqCst);
                    sink.on_session(width, height);
                }
                StreamHeader::Packet { pts, config, key_frame, size } => {
                    // C20: no H.264 packet is this big; a bad length would allocate GBs.
                    if size > 16 * 1024 * 1024 {
                        return format!("stream ended: packet of {size} bytes");
                    }
                    let mut data = vec![0u8; size as usize];
                    if let Err(e) = video.read_exact(&mut data) {
                        return format!("stream ended: {e}");
                    }
                    sink.on_packet(data, pts, config, key_frame);
                }
            }
        }
    }
}

#[uniffi::export]
impl MirrorSession {
    pub fn video_width(&self) -> u32 {
        self.width.load(Ordering::SeqCst)
    }
    pub fn video_height(&self) -> u32 {
        self.height.load(Ordering::SeqCst)
    }
    /// True when mirroring over the companion link (Wi-Fi, no adb).
    pub fn is_link(&self) -> bool {
        self.link.is_some()
    }

    pub fn is_running(&self) -> bool {
        !self.stopped.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        for s in [&self.video, &self.shell] {
            if let Some(c) = s.lock().unwrap().take() {
                let _ = c.shutdown(Shutdown::Both);
            }
        }
    }
}

impl Drop for MirrorSession {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Split an Annex-B H.264 buffer into NAL units (without start codes).
pub fn split_annexb(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut start: Option<usize> = None;
    while i + 3 <= data.len() {
        let sc3 = data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1;
        let sc4 = i + 4 <= data.len() && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 0 && data[i + 3] == 1;
        if sc3 || sc4 {
            if let Some(s) = start {
                let mut end = i;
                while end > s && data[end - 1] == 0 {
                    end -= 1;
                }
                out.push(&data[s..end]);
            }
            i += if sc4 { 4 } else { 3 };
            start = Some(i);
        } else {
            i += 1;
        }
    }
    if let Some(s) = start {
        if s < data.len() {
            out.push(&data[s..]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers() {
        let mut h = [0u8; 12];
        h[0] = 0x80;
        h[4..8].copy_from_slice(&1080u32.to_be_bytes());
        h[8..12].copy_from_slice(&2340u32.to_be_bytes());
        assert_eq!(parse_header(&h), StreamHeader::Session { width: 1080, height: 2340 });

        let mut h = [0u8; 12];
        h[..8].copy_from_slice(&(FLAG_KEY_FRAME | 123456).to_be_bytes());
        h[8..].copy_from_slice(&999u32.to_be_bytes());
        assert_eq!(parse_header(&h), StreamHeader::Packet { pts: 123456, config: false, key_frame: true, size: 999 });

        let mut h = [0u8; 12];
        h[..8].copy_from_slice(&FLAG_CONFIG.to_be_bytes());
        h[8..].copy_from_slice(&30u32.to_be_bytes());
        assert!(matches!(parse_header(&h), StreamHeader::Packet { config: true, size: 30, .. }));
    }

    #[test]
    fn annexb_split() {
        let d = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9, 9];
        let n = split_annexb(&d);
        assert_eq!(n, vec![&[0x67, 1, 2][..], &[0x68, 3][..], &[0x65, 9, 9][..]]);
    }

    #[test]
    fn args_contain_version() {
        let a = server_args(0xabc, &MirrorOptions::default());
        assert!(a.contains("Server 5.0.1 scid=00000abc"));
        assert!(a.contains("send_stream_meta=true"));
        assert!(!a.contains("video_source"));
        assert!(a.contains("control=false"), "mirroring is view only (D4)");
        let w = server_args(1, &MirrorOptions::webcam("front"));
        assert!(w.contains("video_source=camera camera_facing=front"));
        assert!(w.contains("control=false"));
    }
}
