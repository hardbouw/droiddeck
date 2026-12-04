//! Companion-app link: protobuf frames over pinned TLS 1.3.
//! See proto/droiddeck.proto for the message definitions.

pub mod discovery;
pub mod fs;
pub mod manager;
pub mod pairing;
pub mod tls;

use crate::error::{CoreError, Result};
use prost::Message;
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub mod pb {
    include!(concat!(env!("OUT_DIR"), "/droiddeck.link.rs"));
}

pub use pb::envelope::Body;

/// 2: ClipboardRequest (2026-12-04).
pub const PROTOCOL_VERSION: u32 = 2;
/// Port the companion's link server listens on (phone side).
pub const PHONE_LINK_PORT: u16 = 47100;
/// Port the desktop pairing server listens on.
pub const DESKTOP_PAIR_PORT: u16 = 47101;
pub const MAX_FRAME: usize = 64 * 1024 * 1024;

pub fn encode_frame(env: &pb::Envelope) -> Vec<u8> {
    let body = env.encode_to_vec();
    let mut v = Vec::with_capacity(4 + body.len());
    v.extend_from_slice(&(body.len() as u32).to_be_bytes());
    v.extend_from_slice(&body);
    v
}

pub fn write_frame(w: &mut impl Write, env: &pb::Envelope) -> Result<()> {
    w.write_all(&encode_frame(env))?;
    w.flush()?;
    Ok(())
}

pub fn read_frame(r: &mut impl Read) -> Result<pb::Envelope> {
    let mut lb = [0u8; 4];
    r.read_exact(&mut lb)?;
    let len = u32::from_be_bytes(lb) as usize;
    if len > MAX_FRAME {
        return Err(CoreError::link(format!("frame too large: {len}")));
    }
    // L12: grow with the data that actually arrives instead of allocating the
    // claimed length up front.
    let mut b = Vec::with_capacity(len.min(1 << 20));
    let got = r.take(len as u64).read_to_end(&mut b)?;
    if got != len {
        return Err(CoreError::link("connection closed inside a frame"));
    }
    Ok(pb::Envelope::decode(b.as_slice())?)
}

/// Accumulates bytes and yields complete frames (for non-blocking reads).
#[derive(Default)]
pub struct FrameBuf {
    buf: Vec<u8>,
}

impl FrameBuf {
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }
    pub fn next(&mut self) -> Result<Option<pb::Envelope>> {
        if self.buf.len() < 4 {
            return Ok(None);
        }
        let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
        if len > MAX_FRAME {
            return Err(CoreError::link(format!("frame too large: {len}")));
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let env = pb::Envelope::decode(&self.buf[4..4 + len])?;
        self.buf.drain(..4 + len);
        Ok(Some(env))
    }
}

pub fn envelope(body: Body) -> pb::Envelope {
    pb::Envelope { id: 0, reply_to: 0, body: Some(body) }
}

pub type TlsClient = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

/// Open a TLS 1.3 client connection pinned to `pins`.
pub fn connect_tls(addr: SocketAddr, id: &tls::Identity, pins: Vec<String>, timeout: Duration) -> Result<(TlsClient, String)> {
    let (cfg, verifier) = tls::client_config(id, pins)?;
    let tcp = TcpStream::connect_timeout(&addr, timeout).map_err(|e| CoreError::link(format!("connect {addr}: {e}")))?;
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(timeout)).ok();
    tcp.set_write_timeout(Some(timeout)).ok();
    let conn = rustls::ClientConnection::new(cfg, tls::server_name())?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    // Drive the handshake now so pin failures surface here.
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock).map_err(|e| CoreError::link(format!("TLS handshake with {addr}: {e}")))?;
    }
    let fp = verifier.seen.lock().unwrap().clone().unwrap_or_default();
    Ok((s, fp))
}

pub type EventFn = Arc<dyn Fn(pb::Envelope) + Send + Sync>;
pub type ClosedFn = Arc<dyn Fn(String) + Send + Sync>;

/// A live control connection. An I/O thread owns the TLS stream; writes are
/// queued and interleaved with short-timeout reads.
pub struct LinkConn {
    tx: Mutex<Sender<Vec<u8>>>,
    pending: Arc<Mutex<HashMap<u64, Sender<pb::Envelope>>>>,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    pub peer_fingerprint: String,
    pub hello: pb::Hello,
    pub addr: SocketAddr,
    pub via_usb: bool,
}

impl LinkConn {
    /// Connect, exchange Hello, and start the I/O thread.
    pub fn open(addr: SocketAddr, via_usb: bool, id: &tls::Identity, pins: Vec<String>, my_hello: pb::Hello, on_event: EventFn, on_closed: ClosedFn) -> Result<Arc<Self>> {
        let (mut s, fp) = connect_tls(addr, id, pins, Duration::from_secs(5))?;
        write_frame(&mut s, &pb::Envelope { id: 1, reply_to: 0, body: Some(Body::Hello(my_hello)) })?;
        let reply = read_frame(&mut s)?;
        let hello = match reply.body {
            Some(Body::Hello(h)) => h,
            Some(Body::Error(e)) => return Err(CoreError::link(format!("phone refused link: {}", e.message))),
            _ => return Err(CoreError::link("expected Hello")),
        };
        s.sock.set_read_timeout(Some(Duration::from_millis(30))).ok();
        let (tx, rx) = channel::<Vec<u8>>();
        let conn = Arc::new(Self {
            tx: Mutex::new(tx),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(100),
            alive: Arc::new(AtomicBool::new(true)),
            peer_fingerprint: fp,
            hello,
            addr,
            via_usb,
        });
        let pending = Arc::clone(&conn.pending);
        let alive = Arc::clone(&conn.alive);
        std::thread::Builder::new().name(format!("dd-link-{addr}")).spawn(move || {
            let reason = io_loop(s, rx, pending.clone(), alive.clone(), on_event);
            alive.store(false, Ordering::SeqCst);
            pending.lock().unwrap().clear();
            on_closed(reason);
        })?;
        Ok(conn)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn close(&self) {
        self.alive.store(false, Ordering::SeqCst);
    }

    pub fn send(&self, body: Body) -> Result<()> {
        self.send_env(envelope(body))
    }

    fn send_env(&self, env: pb::Envelope) -> Result<()> {
        if !self.is_alive() {
            return Err(CoreError::link("link is down"));
        }
        self.tx.lock().unwrap().send(encode_frame(&env)).map_err(|_| CoreError::link("link is down"))
    }

    pub fn reply(&self, to: u64, body: Body) -> Result<()> {
        self.send_env(pb::Envelope { id: 0, reply_to: to, body: Some(body) })
    }

    /// Send a request and wait for the reply.
    pub fn request(&self, body: Body, timeout: Duration) -> Result<pb::Envelope> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx): (Sender<pb::Envelope>, Receiver<pb::Envelope>) = channel();
        self.pending.lock().unwrap().insert(id, tx);
        if let Err(e) = self.send_env(pb::Envelope { id, reply_to: 0, body: Some(body) }) {
            self.pending.lock().unwrap().remove(&id);
            return Err(e);
        }
        let r = rx.recv_timeout(timeout);
        self.pending.lock().unwrap().remove(&id);
        match r {
            Ok(env) => match env.body {
                Some(Body::Error(e)) => Err(CoreError::link(e.message)),
                _ => Ok(env),
            },
            Err(_) => Err(CoreError::link("request timed out")),
        }
    }
}

fn io_loop(mut s: TlsClient, rx: Receiver<Vec<u8>>, pending: Arc<Mutex<HashMap<u64, Sender<pb::Envelope>>>>, alive: Arc<AtomicBool>, on_event: EventFn) -> String {
    let mut fb = FrameBuf::default();
    let mut buf = vec![0u8; 64 * 1024];
    let mut last_rx = Instant::now();
    let mut last_ping = Instant::now();
    loop {
        if !alive.load(Ordering::SeqCst) {
            s.conn.send_close_notify();
            let _ = s.flush();
            return "closed".into();
        }
        // writes
        loop {
            match rx.try_recv() {
                Ok(frame) => {
                    if let Err(e) = s.write_all(&frame).and_then(|_| s.flush()) {
                        return format!("write failed: {e}");
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => return "closed".into(),
            }
        }
        // keepalive
        if last_ping.elapsed() > Duration::from_secs(10) {
            last_ping = Instant::now();
            let ping = encode_frame(&envelope(Body::Ping(pb::Ping { ts: crate::db::now_ms() })));
            if let Err(e) = s.write_all(&ping).and_then(|_| s.flush()) {
                return format!("write failed: {e}");
            }
        }
        if last_rx.elapsed() > Duration::from_secs(35) {
            return "timed out".into();
        }
        // reads
        match s.read(&mut buf) {
            Ok(0) => return "peer closed".into(),
            Ok(n) => {
                last_rx = Instant::now();
                fb.push(&buf[..n]);
                loop {
                    match fb.next() {
                        Ok(Some(env)) => dispatch(env, &pending, &on_event, &mut s),
                        Ok(None) => break,
                        Err(e) => return format!("bad frame: {e}"),
                    }
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return format!("read failed: {e}"),
        }
    }
}

fn dispatch(env: pb::Envelope, pending: &Arc<Mutex<HashMap<u64, Sender<pb::Envelope>>>>, on_event: &EventFn, s: &mut TlsClient) {
    if env.reply_to != 0 {
        if let Some(tx) = pending.lock().unwrap().remove(&env.reply_to) {
            let _ = tx.send(env);
        }
        return;
    }
    if let Some(Body::Ping(p)) = &env.body {
        let pong = pb::Envelope { id: 0, reply_to: env.id, body: Some(Body::Pong(pb::Pong { ts: p.ts })) };
        let _ = s.write_all(&encode_frame(&pong)).and_then(|_| s.flush());
        return;
    }
    if let Some(Body::Pong(_)) = &env.body {
        return;
    }
    on_event(env);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_roundtrip_partial() {
        let env = envelope(Body::Clipboard(pb::ClipboardUpdate { text: "héllo".into(), image_png: vec![], ts: 5 }));
        let bytes = encode_frame(&env);
        let mut fb = FrameBuf::default();
        fb.push(&bytes[..3]);
        assert!(fb.next().unwrap().is_none());
        fb.push(&bytes[3..]);
        fb.push(&bytes);
        assert_eq!(fb.next().unwrap().unwrap(), env);
        assert_eq!(fb.next().unwrap().unwrap(), env);
        assert!(fb.next().unwrap().is_none());
        let mut r = std::io::Cursor::new(bytes);
        assert_eq!(read_frame(&mut r).unwrap(), env);
    }
}
