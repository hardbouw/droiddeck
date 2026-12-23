//! Pairing: the desktop shows a QR code (or pushes the same URI over USB);
//! the phone connects to the desktop's pairing port over TLS, checks the
//! desktop's certificate hash from the QR, presents its own certificate and
//! the one-time token. Both sides then pin each other's certificate.

use super::{read_frame, tls, write_frame, Body};
use crate::db::{now, Db, Pairing};
use crate::error::{CoreError, Result};
use crate::link::pb;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub struct PairPayload {
    pub hosts: Vec<String>,
    pub port: u16,
    pub fingerprint: String,
    pub token: String,
    pub name: String,
    pub desktop_id: String,
}

fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

impl PairPayload {
    pub fn to_uri(&self) -> String {
        format!(
            "droiddeck://pair?v=1&h={}&p={}&fp={}&t={}&n={}&id={}",
            enc(&self.hosts.join(",")),
            self.port,
            self.fingerprint,
            self.token,
            enc(&self.name),
            enc(&self.desktop_id)
        )
    }

    pub fn parse(uri: &str) -> Option<Self> {
        let q = uri.strip_prefix("droiddeck://pair?")?;
        let mut p = PairPayload { hosts: vec![], port: 0, fingerprint: String::new(), token: String::new(), name: String::new(), desktop_id: String::new() };
        for kv in q.split('&') {
            let (k, v) = kv.split_once('=')?;
            let v = percent_encoding::percent_decode_str(v).decode_utf8_lossy().into_owned();
            match k {
                "h" => p.hosts = v.split(',').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect(),
                "p" => p.port = v.parse().ok()?,
                "fp" => p.fingerprint = v,
                "t" => p.token = v,
                "n" => p.name = v,
                "id" => p.desktop_id = v,
                _ => {}
            }
        }
        if p.port == 0 || p.fingerprint.len() != 64 || p.token.is_empty() {
            return None;
        }
        Some(p)
    }
}

/// Addresses the phone may use to reach this desktop: the primary LAN address
/// first, then every other usable IPv4 address (other LANs, Tailscale 100.64/10…).
/// Loopback and link-local addresses are left out.
pub fn local_ips() -> Vec<String> {
    let mut v = Vec::new();
    if let Ok(s) = UdpSocket::bind("0.0.0.0:0") {
        // No packets are sent: this only asks the OS which source address it would use.
        if s.connect("192.0.2.1:9").is_ok() {
            if let Ok(a) = s.local_addr() {
                if !a.ip().is_loopback() && !a.ip().is_unspecified() {
                    v.push(a.ip().to_string());
                }
            }
        }
    }
    for ip in interface_ipv4s() {
        let s = ip.to_string();
        if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() && !v.contains(&s) {
            v.push(s);
        }
    }
    v
}

#[cfg(unix)]
fn interface_ipv4s() -> Vec<std::net::Ipv4Addr> {
    let mut out = Vec::new();
    // SAFETY: standard getifaddrs walk; the list is freed with freeifaddrs.
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let ifa = &*cur;
            let up = ifa.ifa_flags & (libc::IFF_UP as u32) != 0;
            if up && !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                out.push(std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
            }
            cur = ifa.ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

#[cfg(not(unix))]
fn interface_ipv4s() -> Vec<std::net::Ipv4Addr> {
    let all = if_addrs::get_if_addrs().unwrap_or_default();
    all.into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            _ => None,
        })
        .collect()
}

pub fn qr_png(data: &str, path: &std::path::Path) -> Result<()> {
    let code = qrcode::QrCode::new(data.as_bytes()).map_err(CoreError::link)?;
    let img = code.render::<image::Luma<u8>>().min_dimensions(360, 360).quiet_zone(true).build();
    img.save(path).map_err(|e| CoreError::Io { msg: e.to_string() })?;
    Ok(())
}

pub type PairedFn = Arc<dyn Fn(Pairing) + Send + Sync>;

pub struct PairingServer {
    pub payload: PairPayload,
    stop: Arc<AtomicBool>,
    pub expires: Instant,
}

impl PairingServer {
    /// Start listening for one pairing for up to 10 minutes.
    pub fn start(id: &tls::Identity, db: Arc<Db>, desktop_id: &str, desktop_name: &str, extra_hosts: Vec<String>, on_paired: PairedFn) -> Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", super::DESKTOP_PAIR_PORT))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
            .map_err(|e| CoreError::link(format!("pairing listen: {e}")))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let token: String = hex::encode(rand::random::<[u8; 16]>());
        let mut hosts = extra_hosts;
        hosts.extend(local_ips());
        let payload = PairPayload {
            hosts,
            port,
            fingerprint: id.fingerprint(),
            token: token.clone(),
            name: desktop_name.to_string(),
            desktop_id: desktop_id.to_string(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let expires = Instant::now() + Duration::from_secs(600);
        let cfg = tls::server_config(id)?;
        let st = Arc::clone(&stop);
        let desktop_id = desktop_id.to_string();
        let desktop_name = desktop_name.to_string();
        let done = Arc::new(Mutex::new(false));
        let busy = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        std::thread::Builder::new().name("dd-pair".into()).spawn(move || {
            while !st.load(Ordering::SeqCst) && Instant::now() < expires && !*done.lock().unwrap() {
                match listener.accept() {
                    Ok((sock, peer)) => {
                        // L11: each attempt on its own thread, so a host that connects
                        // and stays silent can't hold up the real phone.
                        if busy.load(Ordering::SeqCst) >= 8 {
                            continue;
                        }
                        busy.fetch_add(1, Ordering::SeqCst);
                        let (cfg, token, db, desktop_id, desktop_name) = (cfg.clone(), token.clone(), Arc::clone(&db), desktop_id.clone(), desktop_name.clone());
                        let (done, on_paired, busy) = (Arc::clone(&done), Arc::clone(&on_paired), Arc::clone(&busy));
                        std::thread::spawn(move || {
                            let r = handle_pair(sock, peer, cfg, &token, &db, &desktop_id, &desktop_name);
                            busy.fetch_sub(1, Ordering::SeqCst);
                            match r {
                                Ok(p) => {
                                    let first = !std::mem::replace(&mut *done.lock().unwrap(), true);
                                    if first {
                                        on_paired(p);
                                    }
                                }
                                Err(e) => log::warn!("pairing attempt from {peer} failed: {e}"),
                            }
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
                    Err(e) => {
                        log::warn!("pairing accept: {e}");
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        })?;
        Ok(Self { payload, stop, expires })
    }

    pub fn uri(&self) -> String {
        self.payload.to_uri()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for PairingServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn handle_pair(sock: std::net::TcpStream, peer: SocketAddr, cfg: Arc<rustls::ServerConfig>, token: &str, db: &Db, desktop_id: &str, desktop_name: &str) -> Result<Pairing> {
    sock.set_nonblocking(false)?;
    sock.set_read_timeout(Some(Duration::from_secs(5)))?;
    sock.set_write_timeout(Some(Duration::from_secs(5)))?;
    let conn = rustls::ServerConnection::new(cfg)?;
    let mut s = rustls::StreamOwned::new(conn, sock);
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock)?;
    }
    let fp = tls::peer_fingerprint(&s.conn).ok_or_else(|| CoreError::link("phone sent no certificate"))?;
    let req = read_frame(&mut s)?;
    let Some(Body::PairRequest(pr)) = req.body else {
        return Err(CoreError::link("expected PairRequest"));
    };
    if pr.token != token {
        let _ = write_frame(&mut s, &pb::Envelope { id: 0, reply_to: req.id, body: Some(Body::Error(pb::ErrorReply { message: "invalid pairing code".into() })) });
        return Err(CoreError::link("wrong pairing token"));
    }
    let host = if peer.ip().is_loopback() { String::new() } else { peer.ip().to_string() };
    let pairing = Pairing {
        device_id: pr.device_id.clone(),
        name: if pr.name.is_empty() { pr.model.clone() } else { pr.name.clone() },
        fingerprint: fp,
        last_host: host,
        last_port: if pr.link_port == 0 { super::PHONE_LINK_PORT } else { pr.link_port as u16 },
        adb_serial: String::new(),
        paired_at: now(),
    };
    db.save_pairing(&pairing)?;
    write_frame(
        &mut s,
        &pb::Envelope {
            id: 0,
            reply_to: req.id,
            body: Some(Body::PairAccept(pb::PairAccept { desktop_id: desktop_id.into(), desktop_name: desktop_name.into() })),
        },
    )?;
    s.conn.send_close_notify();
    let _ = std::io::Write::flush(&mut s);
    Ok(pairing)
}

/// Test/CLI helper: act as the phone side of a pairing.
pub fn pair_as_phone(payload: &PairPayload, phone_id: &tls::Identity, device_id: &str, name: &str) -> Result<pb::PairAccept> {
    let host = payload.hosts.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let addr: SocketAddr = format!("{host}:{}", payload.port).parse().map_err(CoreError::link)?;
    let (mut s, _) = super::connect_tls(addr, phone_id, vec![payload.fingerprint.clone()], Duration::from_secs(5))?;
    write_frame(
        &mut s,
        &pb::Envelope {
            id: 1,
            reply_to: 0,
            body: Some(Body::PairRequest(pb::PairRequest { token: payload.token.clone(), device_id: device_id.into(), name: name.into(), model: "test".into(), link_port: super::PHONE_LINK_PORT as u32 })),
        },
    )?;
    let r = read_frame(&mut s)?;
    match r.body {
        Some(Body::PairAccept(a)) => Ok(a),
        Some(Body::Error(e)) => Err(CoreError::link(e.message)),
        _ => Err(CoreError::link("unexpected pairing reply")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_roundtrip() {
        let p = PairPayload {
            hosts: vec!["192.168.1.2".into(), "127.0.0.1".into()],
            port: 47101,
            fingerprint: "a".repeat(64),
            token: "abc".into(),
            name: "Hardus's MacBook Air".into(),
            desktop_id: "d-1".into(),
        };
        let uri = p.to_uri();
        assert!(uri.starts_with("droiddeck://pair?v=1&"));
        assert_eq!(PairPayload::parse(&uri), Some(p));
        assert_eq!(PairPayload::parse("droiddeck://pair?p=1"), None);
    }

    #[test]
    fn local_ips_exclude_loopback() {
        let ips = local_ips();
        assert!(ips.iter().all(|i| i != "127.0.0.1" && !i.starts_with("169.254.")));
    }

    #[test]
    fn qr_renders() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("qr.png");
        qr_png("droiddeck://pair?v=1", &p).unwrap();
        assert!(image::open(&p).unwrap().width() >= 360);
    }
}
