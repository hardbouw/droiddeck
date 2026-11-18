//! Screen mirroring + remote control through scrcpy-server (Apache 2.0),
//! pinned to v5.0.1 (scripts/fetch-scrcpy-server.sh). The server streams raw
//! H.264 over an adb tunnel; the desktop UI decodes it (VideoToolbox on Mac,
//! GStreamer on Fedora) and sends input back as scrcpy control messages.

use crate::adb::AdbClient;
use crate::error::{CoreError, Result};
use std::io::{Read, Write};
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
    pub turn_screen_off: bool,
    pub stay_awake: bool,
    pub control: bool,
    /// Stream a phone camera instead of the screen (webcam; Android 12+, adb only).
    pub camera: bool,
    /// "back" or "front"
    pub camera_facing: String,
    /// Run on a separate virtual display ("WxH/dpi", e.g. "1080x1920/400"),
    /// so only the started app is shown and controlled. Empty = mirror the phone screen.
    pub new_display: String,
    /// Package to launch on that display (with `new_display`).
    pub start_app: String,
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
            turn_screen_off: false,
            stay_awake: true,
            control: true,
            camera: false,
            camera_facing: "back".into(),
            new_display: String::new(),
            start_app: String::new(),
        }
    }
}

impl MirrorOptions {
    /// Settings for using the phone as a webcam.
    pub fn webcam(facing: &str) -> Self {
        Self { max_size: 1280, bit_rate: 6_000_000, max_fps: 30, control: false, camera: true, camera_facing: facing.to_string(), ..Default::default() }
    }
}

pub fn server_args(scid: u32, o: &MirrorOptions) -> String {
    let mut source = if o.camera {
        let facing = if o.camera_facing == "front" { "front" } else { "back" };
        // A keyframe every second so photos/recordings can start straight away.
        format!(" video_source=camera camera_facing={facing} video_codec_options=i-frame-interval=1")
    } else {
        String::new()
    };
    let safe = |v: &str| v.chars().all(|c| c.is_ascii_alphanumeric() || "._/x".contains(c));
    if !o.camera && !o.new_display.is_empty() && safe(&o.new_display) {
        // Apps left on the virtual display move back to the main screen when it closes.
        source.push_str(&format!(" new_display={} vd_destroy_content=false vd_system_decorations=false", o.new_display));
    }

    let control = o.control && !o.camera;
    format!(
        "CLASSPATH={SERVER_REMOTE} app_process / com.genymobile.scrcpy.Server {SCRCPY_VERSION} scid={scid:08x} log_level=info \
         video=true audio=false control={} tunnel_forward=true video_codec=h264 max_size={} video_bit_rate={} max_fps={} \
         stay_awake={} clipboard_autosync=false power_off_on_close=false cleanup=true \
         send_device_meta=true send_frame_meta=true send_dummy_byte=true send_stream_meta=true{source}",
        control, o.max_size, o.bit_rate, o.max_fps, o.stay_awake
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

// ---------------- control messages ----------------

pub mod msg {
    pub const KEY_DOWN: u8 = 0;
    pub const KEY_UP: u8 = 1;
    pub const TOUCH_DOWN: u8 = 0;
    pub const TOUCH_UP: u8 = 1;
    pub const TOUCH_MOVE: u8 = 2;
    /// Pointer id scrcpy uses for the mouse.
    pub const POINTER_MOUSE: i64 = -1;
    pub const BUTTON_PRIMARY: i32 = 1;
    pub const BUTTON_SECONDARY: i32 = 2;

    fn fp_u16(f: f32) -> u16 {
        let v = (f.clamp(0.0, 1.0) * 65536.0) as u32;
        v.min(0xffff) as u16
    }
    fn fp_i16(f: f32) -> i16 {
        let v = (f.clamp(-1.0, 1.0) * 32768.0) as i32;
        v.clamp(-0x8000, 0x7fff) as i16
    }

    pub fn keycode(action: u8, keycode: i32, repeat: i32, meta: i32) -> Vec<u8> {
        let mut v = vec![0u8, action];
        v.extend_from_slice(&keycode.to_be_bytes());
        v.extend_from_slice(&repeat.to_be_bytes());
        v.extend_from_slice(&meta.to_be_bytes());
        v
    }

    pub fn text(t: &str) -> Vec<u8> {
        // scrcpy caps injected text at 300 bytes; cut on a char boundary.
        let mut end = t.len().min(300);
        while !t.is_char_boundary(end) {
            end -= 1;
        }
        let b = &t.as_bytes()[..end];
        let mut v = vec![1u8];
        v.extend_from_slice(&(b.len() as u32).to_be_bytes());
        v.extend_from_slice(b);
        v
    }

    #[allow(clippy::too_many_arguments)]
    pub fn touch(action: u8, pointer: i64, x: i32, y: i32, w: u16, h: u16, pressure: f32, action_button: i32, buttons: i32) -> Vec<u8> {
        let mut v = vec![2u8, action];
        v.extend_from_slice(&pointer.to_be_bytes());
        v.extend_from_slice(&x.to_be_bytes());
        v.extend_from_slice(&y.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&fp_u16(pressure).to_be_bytes());
        v.extend_from_slice(&action_button.to_be_bytes());
        v.extend_from_slice(&buttons.to_be_bytes());
        v
    }

    /// `hscroll`/`vscroll` in "clicks" (scrcpy divides by 16 on the wire).
    pub fn scroll(x: i32, y: i32, w: u16, h: u16, hscroll: f32, vscroll: f32, buttons: i32) -> Vec<u8> {
        let mut v = vec![3u8];
        v.extend_from_slice(&x.to_be_bytes());
        v.extend_from_slice(&y.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&fp_i16(hscroll / 16.0).to_be_bytes());
        v.extend_from_slice(&fp_i16(vscroll / 16.0).to_be_bytes());
        v.extend_from_slice(&buttons.to_be_bytes());
        v
    }

    pub fn back_or_screen_on(action: u8) -> Vec<u8> {
        vec![4, action]
    }
    pub fn expand_notifications() -> Vec<u8> {
        vec![5]
    }
    pub fn expand_settings() -> Vec<u8> {
        vec![6]
    }
    pub fn collapse_panels() -> Vec<u8> {
        vec![7]
    }
    pub fn set_clipboard(seq: u64, text: &str, paste: bool) -> Vec<u8> {
        let mut v = vec![9u8];
        v.extend_from_slice(&seq.to_be_bytes());
        v.push(paste as u8);
        v.extend_from_slice(&(text.len() as u32).to_be_bytes());
        v.extend_from_slice(text.as_bytes());
        v
    }
    pub fn set_display_power(on: bool) -> Vec<u8> {
        vec![10, on as u8]
    }
    pub fn rotate() -> Vec<u8> {
        vec![11]
    }
    pub fn start_app(name: &str) -> Vec<u8> {
        let b = &name.as_bytes()[..name.len().min(255)];
        let mut v = vec![16u8, b.len() as u8];
        v.extend_from_slice(b);
        v
    }
}

/// Android key codes for keys that don't produce text.
pub fn android_keycode(name: &str) -> Option<i32> {
    Some(match name {
        "home" => 3,
        "back" => 4,
        "call" => 5,
        "endcall" => 6,
        "up" => 19,
        "down" => 20,
        "left" => 21,
        "right" => 22,
        "volume_up" => 24,
        "volume_down" => 25,
        "power" => 26,
        "tab" => 61,
        "space" => 62,
        "enter" => 66,
        "backspace" => 67,
        "menu" => 82,
        "page_up" => 92,
        "page_down" => 93,
        "escape" => 111,
        "delete" => 112,
        "move_home" => 122,
        "move_end" => 123,
        "volume_mute" => 164,
        "app_switch" => 187,
        "media_play_pause" => 85,
        "media_next" => 87,
        "media_previous" => 88,
        "a" => 29,
        "c" => 31,
        "v" => 50,
        "x" => 52,
        "z" => 54,
        _ => return None,
    })
}

pub const META_SHIFT: i32 = 0x1 | 0x40;
pub const META_ALT: i32 = 0x2 | 0x10;
pub const META_CTRL: i32 = 0x1000 | 0x2000;
pub const META_META: i32 = 0x10000 | 0x20000;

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
    control: Mutex<Option<TcpStream>>,
    video: Mutex<Option<TcpStream>>,
    shell: Mutex<Option<TcpStream>>,
    stopped: Arc<AtomicBool>,
    width: AtomicU32,
    height: AtomicU32,
    clip_seq: Mutex<u64>,
    pub serial: String,
    /// Set for Wi-Fi mirroring through the companion app (input goes to its
    /// AccessibilityService instead of scrcpy).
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
        let control = if opts.control && !opts.camera { Some(adb.open_service(serial, &socket)?) } else { None };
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
            control: Mutex::new(control.as_ref().and_then(|c| c.try_clone().ok())),
            video: Mutex::new(video.try_clone().ok()),
            shell: Mutex::new(Some(shell)),
            stopped: Arc::new(AtomicBool::new(false)),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            clip_seq: Mutex::new(1),
            serial: serial.to_string(),
            link: None,
        });
        sink.on_started(device_name, codec_id);
        // Launch the requested app on the (virtual) display.
        if !opts.start_app.is_empty() {
            session.send_raw(&msg::start_app(&opts.start_app))?;
        }
        // Drain device messages (clipboard etc.) from the control socket.
        if let Some(mut c) = control {
            std::thread::spawn(move || {
                let mut b = [0u8; 4096];
                while c.read(&mut b).map(|n| n > 0).unwrap_or(false) {}
            });
        }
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
            control: Mutex::new(None),
            video: Mutex::new(s.sock.try_clone().ok()),
            shell: Mutex::new(None),
            stopped: Arc::new(AtomicBool::new(false)),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            clip_seq: Mutex::new(1),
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

    fn input(&self, ev: crate::link::pb::InputEvent) -> Result<()> {
        let l = self.link.as_ref().ok_or_else(|| CoreError::device("no link"))?;
        l.send(crate::link::Body::Input(ev))
    }

    fn link_input(&self, kind: crate::link::pb::input_event::Kind) -> crate::link::pb::InputEvent {
        crate::link::pb::InputEvent { kind: kind as i32, width: self.video_width(), height: self.video_height(), ..Default::default() }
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
                    let mut data = vec![0u8; size as usize];
                    if let Err(e) = video.read_exact(&mut data) {
                        return format!("stream ended: {e}");
                    }
                    sink.on_packet(data, pts, config, key_frame);
                }
            }
        }
    }

    fn send_raw(&self, m: &[u8]) -> Result<()> {
        let mut g = self.control.lock().unwrap();
        let c = g.as_mut().ok_or_else(|| CoreError::device("control disabled"))?;
        c.write_all(m)?;
        Ok(())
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

    /// Touch/mouse in video pixel coordinates. action: 0 down, 1 up, 2 move.
    pub fn touch(&self, action: u8, x: i32, y: i32, buttons: i32) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            let mut ev = self.link_input(crate::link::pb::input_event::Kind::Touch);
            ev.action = action as u32;
            ev.x = x;
            ev.y = y;
            return self.input(ev);
        }
        let (w, h) = (self.video_width() as u16, self.video_height() as u16);
        let pressure = if action == msg::TOUCH_UP { 0.0 } else { 1.0 };
        let action_button = if action == msg::TOUCH_MOVE { 0 } else { msg::BUTTON_PRIMARY };
        self.send_raw(&msg::touch(action, msg::POINTER_MOUSE, x, y, w, h, pressure, action_button, buttons))
    }

    pub fn scroll(&self, x: i32, y: i32, dx: f32, dy: f32) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            let mut ev = self.link_input(crate::link::pb::input_event::Kind::Scroll);
            ev.x = x;
            ev.y = y;
            ev.dx = dx.clamp(-3.0, 3.0);
            ev.dy = dy.clamp(-3.0, 3.0);
            return self.input(ev);
        }
        let (w, h) = (self.video_width() as u16, self.video_height() as u16);
        self.send_raw(&msg::scroll(x, y, w, h, dx, dy, 0))
    }

    /// action: 0 down, 1 up
    pub fn key(&self, action: u8, keycode: i32, meta: i32) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            // The accessibility service acts on whole key presses; send on key-down only.
            if action != msg::KEY_DOWN {
                return Ok(());
            }
            let name = match keycode {
                66 => "enter",
                67 => "backspace",
                112 => "delete",
                111 => "escape",
                4 => "back",
                3 => "home",
                187 => "app_switch",
                _ => return Ok(()),
            };
            return self.press(name.to_string());
        }
        self.send_raw(&msg::keycode(action, keycode, 0, meta))
    }

    /// Press + release a named key ("home", "back", "app_switch", …).
    pub fn press(&self, name: String) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            use crate::link::pb::input_event::Kind;
            let global = matches!(name.as_str(), "back" | "home" | "app_switch" | "notifications" | "quick_settings" | "power" | "lock" | "screenshot");
            if name.starts_with("volume_") {
                let delta = if name == "volume_up" { 1 } else { -1 };
                let l = self.link.as_ref().unwrap();
                return l.send(crate::link::Body::Volume(crate::link::pb::VolumeCommand { stream: 0, level: -1, delta, mute: false }));
            }
            let mut ev = self.link_input(if global { Kind::Global } else { Kind::Key });
            ev.name = name;
            return self.input(ev);
        }
        if name == "back" {
            self.send_raw(&msg::back_or_screen_on(msg::KEY_DOWN))?;
            return self.send_raw(&msg::back_or_screen_on(msg::KEY_UP));
        }
        let code = android_keycode(&name).ok_or_else(|| CoreError::unsupported(format!("key {name}")))?;
        self.key(msg::KEY_DOWN, code, 0)?;
        self.key(msg::KEY_UP, code, 0)
    }

    pub fn text(&self, text: String) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            let mut ev = self.link_input(crate::link::pb::input_event::Kind::Text);
            ev.text = text;
            return self.input(ev);
        }
        self.send_raw(&msg::text(&text))
    }

    /// Put text on the phone clipboard and optionally paste it.
    pub fn paste(&self, text: String, paste: bool) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            if !paste {
                let l = self.link.as_ref().unwrap();
                return l.send(crate::link::Body::Clipboard(crate::link::pb::ClipboardUpdate { text, image_png: vec![], ts: crate::db::now_ms() }));
            }
            return self.text(text);
        }
        let seq = {
            let mut s = self.clip_seq.lock().unwrap();
            *s += 1;
            *s
        };
        self.send_raw(&msg::set_clipboard(seq, &text, paste))
    }

    pub fn display_power(&self, on: bool) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            return Err(CoreError::unsupported("turning the screen off needs adb"));
        }
        self.send_raw(&msg::set_display_power(on))
    }

    pub fn notifications_panel(&self) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            return self.press("notifications".into());
        }
        self.send_raw(&msg::expand_notifications())
    }

    pub fn rotate(&self) -> std::result::Result<(), CoreError> {
        if self.link.is_some() {
            return Err(CoreError::unsupported("rotating needs adb"));
        }
        self.send_raw(&msg::rotate())
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        for s in [&self.control, &self.video, &self.shell] {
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
    fn control_message_sizes() {
        assert_eq!(msg::keycode(0, 3, 0, 0).len(), 14);
        assert_eq!(msg::touch(0, -1, 10, 20, 1080, 2340, 1.0, 1, 1).len(), 32);
        assert_eq!(msg::scroll(1, 2, 3, 4, 0.0, -1.0, 0).len(), 21);
        let t = msg::text("héllo");
        assert_eq!(t[0], 1);
        assert_eq!(u32::from_be_bytes([t[1], t[2], t[3], t[4]]), 6);
        assert_eq!(msg::set_clipboard(1, "ab", true).len(), 1 + 8 + 1 + 4 + 2);
        assert_eq!(msg::text(&"é".repeat(200)).len(), 5 + 300);
    }

    #[test]
    fn touch_encoding() {
        let m = msg::touch(msg::TOUCH_DOWN, -1, 100, 200, 1080, 2340, 1.0, 1, 1);
        assert_eq!(&m[2..10], &(-1i64).to_be_bytes());
        assert_eq!(&m[10..14], &100i32.to_be_bytes());
        assert_eq!(&m[22..24], &0xffffu16.to_be_bytes());
        let s = msg::scroll(0, 0, 1, 1, 0.0, 16.0, 0);
        assert_eq!(&s[15..17], &0x7fffi16.to_be_bytes());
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
        let app = server_args(1, &MirrorOptions { new_display: "1080x1920/400".into(), start_app: "com.whatsapp".into(), ..Default::default() });
        assert!(app.contains("new_display=1080x1920/400 vd_destroy_content=false"));
        assert!(!app.contains("start_app")); // sent as a control message instead
        let bad = server_args(1, &MirrorOptions { new_display: "1x1; reboot".into(), ..Default::default() });
        assert!(!bad.contains("reboot"));
        let w = server_args(1, &MirrorOptions::webcam("front"));
        assert!(w.contains("video_source=camera camera_facing=front"));
        assert!(w.contains("control=false"));
    }
}
