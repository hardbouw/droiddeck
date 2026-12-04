//! WebDAV server tests against an in-memory phone, using raw HTTP over TCP.

use droiddeck_core::device::StorageVolume;
use droiddeck_core::files::{MemFs, PhoneFs};
use droiddeck_core::webdav::{FsProvider, WebDavServer};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;

struct P(Arc<MemFs>);
impl FsProvider for P {
    fn fs(&self) -> Option<Arc<dyn PhoneFs>> {
        Some(self.0.clone())
    }
    fn volumes(&self) -> Vec<StorageVolume> {
        vec![StorageVolume { id: "internal".into(), label: "Internal storage".into(), path: "/storage/emulated/0".into(), removable: false, total_bytes: 1000, free_bytes: 400 }]
    }
}

fn req(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut h = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("\r\n");
    s.write_all(h.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).unwrap();
    let split = resp.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&resp[..split]).into_owned();
    let code: u16 = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let mut body = resp[split + 4..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body = dechunk(&body);
    }
    (code, head, body)
}

fn dechunk(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        let end = i + b[i..].windows(2).position(|w| w == b"\r\n").unwrap();
        let n = usize::from_str_radix(std::str::from_utf8(&b[i..end]).unwrap().trim(), 16).unwrap();
        if n == 0 {
            break;
        }
        out.extend_from_slice(&b[end + 2..end + 2 + n]);
        i = end + 2 + n + 2;
    }
    out
}

#[test]
fn webdav_finder_flow() {
    let mem = Arc::new(MemFs::default());
    mem.mkdir("/storage/emulated/0/DCIM").unwrap();
    mem.write_from("/storage/emulated/0/notes.txt", &mut &b"hello phone"[..], None, 0, &mut |_, _| true).unwrap();
    let srv = WebDavServer::start(Arc::new(P(mem.clone())), 0, "Test Phone").unwrap();
    let port = srv.port;

    let (c, head, _) = req(port, "OPTIONS", "/", &[], b"");
    assert_eq!(c, 200);
    assert!(head.contains("DAV: 1, 2"));
    // C5: browsers (Origin) are refused.
    let (c, _, _) = req(port, "PROPFIND", "/", &[("Depth", "0"), ("Origin", "http://evil.example")], b"");
    assert_eq!(c, 403);

    let (c, _, body) = req(port, "PROPFIND", "/", &[("Depth", "1")], b"");
    assert_eq!(c, 207);
    let x = String::from_utf8(body).unwrap();
    assert!(x.contains("<D:href>/Internal%20storage/</D:href>"), "{x}");
    assert!(x.contains("quota-available-bytes>400<"));

    let (c, _, body) = req(port, "PROPFIND", "/Internal%20storage/", &[("Depth", "1")], b"");
    assert_eq!(c, 207);
    let x = String::from_utf8(body).unwrap();
    assert!(x.contains("/Internal%20storage/DCIM/"));
    assert!(x.contains("<D:getcontentlength>11</D:getcontentlength>"));

    let (c, _, body) = req(port, "GET", "/Internal%20storage/notes.txt", &[], b"");
    assert_eq!(c, 200);
    assert_eq!(body, b"hello phone");

    let (c, _, body) = req(port, "GET", "/Internal%20storage/notes.txt", &[("Range", "bytes=6-")], b"");
    assert_eq!(c, 206);
    assert_eq!(body, b"phone");

    // Edit in place: PUT over an existing file
    let (c, _, _) = req(port, "PUT", "/Internal%20storage/notes.txt", &[], b"edited on mac");
    assert_eq!(c, 204);
    let mut out = Vec::new();
    mem.read_to("/storage/emulated/0/notes.txt", &mut out, &mut |_, _| true).unwrap();
    assert_eq!(out, b"edited on mac");

    // Finder junk never reaches the phone, but reads back.
    let (c, _, _) = req(port, "PUT", "/Internal%20storage/._notes.txt", &[], b"appledouble");
    assert_eq!(c, 201);
    assert!(!mem.exists("/storage/emulated/0/._notes.txt"));
    let (c, _, body) = req(port, "GET", "/Internal%20storage/._notes.txt", &[], b"");
    assert_eq!((c, body.as_slice()), (200, &b"appledouble"[..]));

    let (c, _, _) = req(port, "MKCOL", "/Internal%20storage/New%20folder", &[], b"");
    assert_eq!(c, 201);
    assert!(mem.exists("/storage/emulated/0/New folder"));

    let (c, _, _) = req(port, "MOVE", "/Internal%20storage/notes.txt", &[("Destination", &format!("http://127.0.0.1:{port}/Internal%20storage/New%20folder/n.txt"))], b"");
    assert_eq!(c, 201);
    assert!(mem.exists("/storage/emulated/0/New folder/n.txt"));
    assert!(!mem.exists("/storage/emulated/0/notes.txt"));

    let (c, _, _) = req(port, "COPY", "/Internal%20storage/New%20folder/n.txt", &[("Destination", &format!("http://127.0.0.1:{port}/Internal%20storage/copy.txt")), ("Overwrite", "F")], b"");
    assert_eq!(c, 201);
    let (c, _, _) = req(port, "COPY", "/Internal%20storage/New%20folder/n.txt", &[("Destination", &format!("http://127.0.0.1:{port}/Internal%20storage/copy.txt")), ("Overwrite", "F")], b"");
    assert_eq!(c, 412);

    let (c, head, _) = req(port, "LOCK", "/Internal%20storage/copy.txt", &[], b"<lockinfo/>");
    assert_eq!(c, 200);
    assert!(head.contains("Lock-Token: <opaquelocktoken:"));

    let (c, _, _) = req(port, "DELETE", "/Internal%20storage/New%20folder", &[], b"");
    assert_eq!(c, 204);
    assert!(!mem.exists("/storage/emulated/0/New folder/n.txt"));

    // Volume roots can't be deleted.
    let (c, _, _) = req(port, "DELETE", "/Internal%20storage/", &[], b"");
    assert_eq!(c, 403);

    let (c, _, _) = req(port, "PROPFIND", "/Internal%20storage/missing", &[("Depth", "0")], b"");
    assert_eq!(c, 404);
    srv.stop();
}
