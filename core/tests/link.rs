//! End-to-end link tests with a fake phone: pairing, pinned TLS, file ops and bulk transfers.

use droiddeck_core::db::Db;
use droiddeck_core::files::{MemFs, PhoneFs};
use droiddeck_core::link::fs::LinkFs;
use droiddeck_core::link::pairing::{pair_as_phone, PairingServer};
use droiddeck_core::link::tls::{self, Identity};
use droiddeck_core::link::{pb, read_frame, write_frame, Body, LinkConn};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::Duration;

#[test]
fn qr_pairing_records_phone_fingerprint() {
    let db = Arc::new(Db::open_in_memory().unwrap());
    let desktop = Identity::generate("desktop").unwrap();
    let phone = Identity::generate("phone").unwrap();
    let (tx, rx) = channel();
    let srv = PairingServer::start(&desktop, db.clone(), "desk-1", "Test Mac", vec!["127.0.0.1".into()], Arc::new(move |p| tx.send(p).unwrap())).unwrap();
    let mut payload = srv.payload.clone();
    payload.hosts = vec!["127.0.0.1".into()];

    // Wrong token is refused.
    let mut bad = payload.clone();
    bad.token = "nope".into();
    assert!(pair_as_phone(&bad, &phone, "phone-1", "S25").is_err());

    // Wrong desktop fingerprint (MITM) is refused by the phone side.
    let mut mitm = payload.clone();
    mitm.fingerprint = "0".repeat(64);
    assert!(pair_as_phone(&mitm, &phone, "phone-1", "S25").is_err());

    let accept = pair_as_phone(&payload, &phone, "phone-1", "S25").unwrap();
    assert_eq!(accept.desktop_id, "desk-1");
    let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(p.fingerprint, phone.fingerprint());
    assert_eq!(db.pairings().unwrap()[0].device_id, "phone-1");
}

/// Minimal fake companion link server backed by MemFs.
fn fake_phone(phone: Identity, trusted_desktop_fp: String, fs: Arc<MemFs>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let cfg = tls::server_config(&phone).unwrap();
    std::thread::spawn(move || {
        for sock in listener.incoming() {
            let Ok(sock) = sock else { break };
            let cfg = cfg.clone();
            let fs = fs.clone();
            let trusted = trusted_desktop_fp.clone();
            std::thread::spawn(move || {
                let conn = rustls::ServerConnection::new(cfg).unwrap();
                let mut s = rustls::StreamOwned::new(conn, sock);
                while s.conn.is_handshaking() {
                    if s.conn.complete_io(&mut s.sock).is_err() {
                        return;
                    }
                }
                if tls::peer_fingerprint(&s.conn).as_deref() != Some(trusted.as_str()) {
                    return; // unpaired desktop
                }
                let first = match read_frame(&mut s) {
                    Ok(f) => f,
                    Err(_) => return,
                };
                match first.body {
                    Some(Body::Hello(_)) => {
                        let hello = pb::Hello { device_id: "phone-1".into(), name: "Fake S25".into(), model: "SM-S938B".into(), android_version: "16".into(), protocol: 1, ..Default::default() };
                        write_frame(&mut s, &pb::Envelope { id: 0, reply_to: first.id, body: Some(Body::Hello(hello)) }).unwrap();
                        // Send one battery event, then serve requests.
                        let b = pb::Battery { level: 81, charging: true, temperature_c: 30.0 };
                        write_frame(&mut s, &pb::Envelope { id: 0, reply_to: 0, body: Some(Body::Battery(b)) }).unwrap();
                        while let Ok(req) = read_frame(&mut s) {
                            let reply = match req.body {
                                Some(Body::FileRequest(fr)) => {
                                    let op = pb::file_request::Op::try_from(fr.op).unwrap();
                                    let mut r = pb::FileReply { ok: true, ..Default::default() };
                                    match op {
                                        pb::file_request::Op::List => match fs.list(&fr.path) {
                                            Ok(list) => r.entries = list.iter().map(|e| pb::FileEntry { name: e.name.clone(), path: e.path.clone(), is_dir: e.is_dir, size: e.size, mtime: e.mtime }).collect(),
                                            Err(e) => {
                                                r.ok = false;
                                                r.error = e.to_string();
                                            }
                                        },
                                        pb::file_request::Op::Stat => {
                                            if let Some(e) = fs.stat(&fr.path).unwrap() {
                                                r.exists = true;
                                                r.entries.push(pb::FileEntry { name: e.name, path: e.path, is_dir: e.is_dir, size: e.size, mtime: e.mtime });
                                            }
                                        }
                                        pb::file_request::Op::Mkdir => fs.mkdir(&fr.path).unwrap(),
                                        _ => {}
                                    }
                                    Body::FileReply(r)
                                }
                                Some(Body::Ping(p)) => Body::Pong(pb::Pong { ts: p.ts }),
                                // Like the real phone: it can't read the clipboard in the background.
                                Some(Body::ClipboardRequest(_)) => Body::Error(pb::ErrorReply { message: "Tap the DroidDeck notification on the phone to send its clipboard".into() }),
                                _ => continue,
                            };
                            if write_frame(&mut s, &pb::Envelope { id: 0, reply_to: req.id, body: Some(reply) }).is_err() {
                                break;
                            }
                        }
                    }
                    Some(Body::BulkOpen(b)) => {
                        if b.op == pb::bulk_open::Op::Read as i32 {
                            let mut data = Vec::new();
                            fs.read_to(&b.path, &mut data, &mut |_, _| true).unwrap();
                            write_frame(&mut s, &pb::Envelope { body: Some(Body::FileReply(pb::FileReply { ok: true, size: data.len() as u64, ..Default::default() })), ..Default::default() }).unwrap();
                            s.write_all(&data).unwrap();
                            s.flush().unwrap();
                        } else {
                            let mut data = vec![0u8; b.size as usize];
                            s.read_exact(&mut data).unwrap();
                            fs.write_from(&b.path, &mut data.as_slice(), Some(b.size), b.mtime, &mut |_, _| true).unwrap();
                            write_frame(&mut s, &pb::Envelope { body: Some(Body::FileReply(pb::FileReply { ok: true, ..Default::default() })), ..Default::default() }).unwrap();
                        }
                        // wait for the client to close
                        let mut b = [0u8; 1];
                        let _ = s.read(&mut b);
                    }
                    _ => {}
                }
            });
        }
    });
    addr
}

#[test]
fn link_control_and_bulk() {
    let desktop = Identity::generate("desktop").unwrap();
    let phone = Identity::generate("phone").unwrap();
    let mem = Arc::new(MemFs::default());
    mem.mkdir("/storage/emulated/0/Download").unwrap();
    mem.write_from("/storage/emulated/0/Download/a.txt", &mut &b"phone data"[..], None, 0, &mut |_, _| true).unwrap();
    let addr = fake_phone(phone.clone(), desktop.fingerprint(), mem.clone());

    let (etx, erx) = channel();
    let conn = LinkConn::open(
        addr,
        false,
        &desktop,
        vec![phone.fingerprint()],
        pb::Hello { desktop: true, ..Default::default() },
        Arc::new(move |env| {
            let _ = etx.send(env);
        }),
        Arc::new(|_| {}),
    )
    .unwrap();
    assert_eq!(conn.hello.name, "Fake S25");
    let ev = erx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(ev.body, Some(Body::Battery(ref b)) if b.level == 81));

    let fs = LinkFs { device_id: "phone-1".into(), conn: conn.clone(), identity: desktop.clone() };
    let list = fs.list("/storage/emulated/0/Download").unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "a.txt");

    let mut out = Vec::new();
    fs.read_to("/storage/emulated/0/Download/a.txt", &mut out, &mut |_, _| true).unwrap();
    assert_eq!(out, b"phone data");

    fs.write_from("/storage/emulated/0/Download/b.txt", &mut &b"from desktop"[..], None, 0, &mut |_, _| true).unwrap();
    let mut out = Vec::new();
    mem.read_to("/storage/emulated/0/Download/b.txt", &mut out, &mut |_, _| true).unwrap();
    assert_eq!(out, b"from desktop");

    assert!(fs.stat("/nope").unwrap().is_none());

    // Manual pull over the link (protocol 2): the phone says what to do.
    let r = conn.request(Body::ClipboardRequest(pb::ClipboardRequest {}), Duration::from_secs(5));
    assert!(matches!(r, Err(ref e) if e.to_string().contains("Tap the DroidDeck notification")), "{r:?}");
    conn.close();
}

#[test]
fn link_rejects_wrong_phone_certificate() {
    let desktop = Identity::generate("desktop").unwrap();
    let phone = Identity::generate("phone").unwrap();
    let impostor = Identity::generate("impostor").unwrap();
    let addr = fake_phone(impostor, desktop.fingerprint(), Arc::new(MemFs::default()));
    let r = LinkConn::open(addr, false, &desktop, vec![phone.fingerprint()], pb::Hello::default(), Arc::new(|_| {}), Arc::new(|_| {}));
    assert!(r.is_err());
}

#[test]
fn identity_persists() {
    let tmp = tempfile::tempdir().unwrap();
    let a = Identity::load_or_create(tmp.path(), "x").unwrap();
    let b = Identity::load_or_create(tmp.path(), "x").unwrap();
    assert_eq!(a.fingerprint(), b.fingerprint());
    assert_eq!(a.fingerprint().len(), 64);
}
