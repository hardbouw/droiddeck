//! Minimal WebDAV (class 1+2) server over a `PhoneFs`, bound to 127.0.0.1.
//! macOS mounts it with `mount_webdav` (shows in the Finder sidebar);
//! Fedora mounts it with `gio mount dav://…` (shows in Nautilus, plus a FUSE
//! path under /run/user/$UID/gvfs for non-GIO apps).
//!
//! The root lists the phone's storage volumes; `/Internal storage/…` maps to
//! `/storage/emulated/0/…`. AppleDouble (`._*`) and `.DS_Store` files that
//! Finder writes are kept in memory and never reach the phone.

use crate::device::StorageVolume;
use crate::error::{CoreError, Result};
use crate::files::{FileEntry, PhoneFs};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, CONTROLS};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Request, Response, Server, StatusCode};

const PATH_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}')
    .add(b'&')
    .add(b'+');

pub fn encode_path(p: &str) -> String {
    utf8_percent_encode(p, PATH_SET).to_string()
}

pub fn decode_path(p: &str) -> String {
    let p = p.split('?').next().unwrap_or("");
    percent_decode_str(p).decode_utf8_lossy().into_owned()
}

/// Provides the current filesystem + volumes, or None when the device is gone.
pub trait FsProvider: Send + Sync {
    fn fs(&self) -> Option<Arc<dyn PhoneFs>>;
    fn volumes(&self) -> Vec<StorageVolume>;
}

/// Where a DAV path points.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Root,
    /// (volume label, absolute phone path)
    Phone(String, String),
}

pub fn resolve(volumes: &[StorageVolume], dav_path: &str) -> Option<Target> {
    let p = dav_path.trim_matches('/');
    if p.is_empty() {
        return Some(Target::Root);
    }
    // C4: no empty, `.` or `..` segments (they could leave the volume).
    if p.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return None;
    }
    let (first, rest) = p.split_once('/').unwrap_or((p, ""));
    let v = volumes.iter().find(|v| v.label == first)?;
    let phone = if rest.is_empty() { v.path.clone() } else { format!("{}/{}", v.path, rest) };
    Some(Target::Phone(v.label.clone(), phone))
}

fn is_finder_junk(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or("");
    name.starts_with("._") || name == ".DS_Store" || name == ".localized" || name == ".hidden" || name == ".metadata_never_index"
}

fn http_date(secs: i64) -> String {
    // RFC 1123 date without pulling in a date crate.
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let secs = secs.max(0);
    let days = secs / 86400;
    let rem = secs % 86400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (y, mo, d) = civil_from_days(days);
    format!("{}, {:02} {} {} {:02}:{:02}:{:02} GMT", DAYS[(days % 7) as usize], d, MONTHS[(mo - 1) as usize], y, h, m, s)
}

/// Howard Hinnant's days→civil algorithm.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn iso_date(secs: i64) -> String {
    let days = secs.max(0) / 86400;
    let rem = secs.max(0) % 86400;
    let (y, mo, d) = civil_from_days(days);
    format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" => "text/plain",
        "json" => "application/json",
        "apk" => "application/vnd.android.package-archive",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

struct PropEntry {
    href: String,
    name: String,
    is_dir: bool,
    size: u64,
    mtime: i64,
    quota: Option<(u64, u64)>,
}

fn prop_response(e: &PropEntry) -> String {
    let mut s = String::new();
    s.push_str("<D:response><D:href>");
    s.push_str(&xml_escape(&e.href));
    s.push_str("</D:href><D:propstat><D:prop>");
    s.push_str(&format!("<D:displayname>{}</D:displayname>", xml_escape(&e.name)));
    if e.is_dir {
        s.push_str("<D:resourcetype><D:collection/></D:resourcetype>");
    } else {
        s.push_str("<D:resourcetype/>");
        s.push_str(&format!("<D:getcontentlength>{}</D:getcontentlength>", e.size));
        s.push_str(&format!("<D:getcontenttype>{}</D:getcontenttype>", mime_for(&e.name)));
    }
    s.push_str(&format!("<D:getlastmodified>{}</D:getlastmodified>", http_date(e.mtime)));
    s.push_str(&format!("<D:creationdate>{}</D:creationdate>", iso_date(e.mtime)));
    s.push_str(&format!("<D:getetag>\"{:x}-{:x}\"</D:getetag>", e.mtime, e.size));
    s.push_str("<D:supportedlock><D:lockentry><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockentry></D:supportedlock>");
    if let Some((avail, used)) = e.quota {
        s.push_str(&format!("<D:quota-available-bytes>{avail}</D:quota-available-bytes><D:quota-used-bytes>{used}</D:quota-used-bytes>"));
    }
    s.push_str("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
    s
}

fn multistatus(entries: &[PropEntry]) -> String {
    let mut s = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\">");
    for e in entries {
        s.push_str(&prop_response(e));
    }
    s.push_str("</D:multistatus>");
    s
}

pub struct WebDavServer {
    server: Arc<Server>,
    pub port: u16,
    stop: Arc<AtomicBool>,
}

struct Ctx {
    provider: Arc<dyn FsProvider>,
    junk: Mutex<HashMap<String, Vec<u8>>>,
    name: String,
    port: u16,
}

/// Worker threads; Finder opens several connections at once (C26 raised it from 6).
const WORKERS: usize = 12;

impl WebDavServer {
    /// Start on 127.0.0.1:`port` (0 = any free port).
    pub fn start(provider: Arc<dyn FsProvider>, port: u16, name: &str) -> Result<Self> {
        let server = Server::http(("127.0.0.1", port)).map_err(|e| CoreError::Io { msg: format!("webdav bind: {e}") })?;
        let port = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(port);
        let server = Arc::new(server);
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = Arc::new(Ctx { provider, junk: Mutex::new(HashMap::new()), name: name.to_string(), port });
        for i in 0..WORKERS {
            let srv = Arc::clone(&server);
            let ctx = Arc::clone(&ctx);
            let stop = Arc::clone(&stop);
            std::thread::Builder::new().name(format!("dd-dav-{i}")).spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match srv.recv() {
                        Ok(req) => handle(&ctx, req),
                        Err(_) => break,
                    }
                }
            })?;
        }
        Ok(Self { server, port, stop })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        // C23: `unblock` wakes one waiting worker; there are WORKERS of them.
        for _ in 0..WORKERS {
            self.server.unblock();
        }
    }
}

impl Drop for WebDavServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid header")
}

fn req_header(req: &Request, name: &str) -> Option<String> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str().to_string())
}

fn respond_status(req: Request, code: u16) {
    let _ = req.respond(Response::empty(StatusCode(code)).with_header(header("DAV", "1, 2")));
}

fn respond_xml(req: Request, code: u16, body: String) {
    let r = Response::from_string(body)
        .with_status_code(StatusCode(code))
        .with_header(header("Content-Type", "application/xml; charset=utf-8"))
        .with_header(header("DAV", "1, 2"));
    let _ = req.respond(r);
}

fn status_for(e: &CoreError) -> u16 {
    let m = e.to_string().to_lowercase();
    if m.contains("no such file") || m.contains("not found") {
        404
    } else if m.contains("permission denied") || m.contains("read-only") {
        403
    } else if m.contains("already exists") {
        412
    } else {
        500
    }
}

/// C5: only this machine's WebDAV client may talk to us: the Host must be our
/// loopback address and port (no DNS rebinding), and browsers (which send
/// Origin) are refused.
fn allowed(ctx: &Ctx, req: &Request) -> bool {
    if req_header(req, "Origin").is_some() {
        return false;
    }
    match req_header(req, "Host") {
        Some(h) => {
            let h = h.to_ascii_lowercase();
            let host = h.strip_suffix(&format!(":{}", ctx.port)).unwrap_or(&h);
            host == "127.0.0.1" || host == "localhost" || host == "[::1]"
        }
        None => true, // HTTP/1.0 clients
    }
}

fn handle(ctx: &Ctx, req: Request) {
    if !allowed(ctx, &req) {
        log::warn!("webdav: refused a request for Host {:?}", req_header(&req, "Host"));
        return respond_status(req, 403);
    }
    let method = req.method().as_str().to_ascii_uppercase();
    let path = decode_path(req.url());
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route(ctx, req, &method, &path)));
    if r.is_err() {
        log::error!("webdav handler panicked for {method} {path}");
    }
}

fn route(ctx: &Ctx, req: Request, method: &str, path: &str) {
    if method == "OPTIONS" {
        let r = Response::empty(StatusCode(200))
            .with_header(header("DAV", "1, 2"))
            .with_header(header("MS-Author-Via", "DAV"))
            .with_header(header("Allow", "OPTIONS, GET, HEAD, PUT, DELETE, PROPFIND, PROPPATCH, MKCOL, COPY, MOVE, LOCK, UNLOCK"));
        let _ = req.respond(r);
        return;
    }
    if method == "LOCK" {
        return lock(req, path);
    }
    if method == "UNLOCK" {
        return respond_status(req, 204);
    }
    if is_finder_junk(path) {
        return junk(ctx, req, method, path);
    }
    let Some(fs) = ctx.provider.fs() else {
        return respond_status(req, 503);
    };
    let volumes = ctx.provider.volumes();
    let Some(target) = resolve(&volumes, path) else {
        return respond_status(req, 404);
    };
    match method {
        "PROPFIND" => propfind(ctx, req, &fs, &volumes, path, &target),
        "PROPPATCH" => proppatch(req, path),
        "GET" | "HEAD" => get(req, &fs, &target, method == "HEAD"),
        "PUT" => put(req, &fs, &target),
        "DELETE" => match &target {
            Target::Root => respond_status(req, 403),
            Target::Phone(_, p) if volumes.iter().any(|v| &v.path == p) => respond_status(req, 403),
            Target::Phone(_, p) => match fs.delete(p) {
                Ok(()) => respond_status(req, 204),
                Err(e) => respond_status(req, status_for(&e)),
            },
        },
        "MKCOL" => match &target {
            Target::Phone(_, p) => {
                if fs.exists(p) {
                    return respond_status(req, 405);
                }
                match fs.mkdir(p) {
                    Ok(()) => respond_status(req, 201),
                    Err(e) => respond_status(req, status_for(&e)),
                }
            }
            Target::Root => respond_status(req, 405),
        },
        "MOVE" | "COPY" => move_copy(req, &fs, &volumes, &target, method == "MOVE"),
        _ => respond_status(req, 405),
    }
}

fn lock(mut req: Request, path: &str) {
    let mut body = String::new();
    let _ = req.as_reader().read_to_string(&mut body);
    let token = format!("opaquelocktoken:{:x}-{:x}", crate::db::now_ms(), rand::random::<u64>());
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:prop xmlns:D=\"DAV:\"><D:lockdiscovery><D:activelock>\
         <D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope><D:depth>0</D:depth>\
         <D:timeout>Second-3600</D:timeout><D:locktoken><D:href>{token}</D:href></D:locktoken>\
         <D:lockroot><D:href>{}</D:href></D:lockroot></D:activelock></D:lockdiscovery></D:prop>",
        xml_escape(&encode_path(path))
    );
    let r = Response::from_string(xml)
        .with_status_code(StatusCode(200))
        .with_header(header("Content-Type", "application/xml; charset=utf-8"))
        .with_header(header("Lock-Token", &format!("<{token}>")))
        .with_header(header("DAV", "1, 2"));
    let _ = req.respond(r);
}

fn proppatch(mut req: Request, path: &str) {
    let mut body = String::new();
    let _ = req.as_reader().read_to_string(&mut body);
    // Accept everything (Finder sets quarantine/date props); nothing is stored.
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><D:multistatus xmlns:D=\"DAV:\"><D:response><D:href>{}</D:href>\
         <D:propstat><D:prop/><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>",
        xml_escape(&encode_path(path))
    );
    respond_xml(req, 207, xml);
}

fn junk(ctx: &Ctx, mut req: Request, method: &str, path: &str) {
    let key = path.trim_end_matches('/').to_string();
    match method {
        "PUT" => {
            let mut data = Vec::new();
            let _ = req.as_reader().read_to_end(&mut data);
            ctx.junk.lock().unwrap().insert(key, data);
            respond_status(req, 201)
        }
        "GET" | "HEAD" => match ctx.junk.lock().unwrap().get(&key).cloned() {
            Some(d) => {
                let _ = req.respond(Response::from_data(d));
            }
            None => respond_status(req, 404),
        },
        "DELETE" => {
            ctx.junk.lock().unwrap().remove(&key);
            respond_status(req, 204)
        }
        "PROPFIND" => match ctx.junk.lock().unwrap().get(&key).map(|d| d.len() as u64) {
            Some(size) => {
                let e = PropEntry {
                    href: encode_path(path),
                    name: path.rsplit('/').next().unwrap_or("").to_string(),
                    is_dir: false,
                    size,
                    mtime: crate::db::now(),
                    quota: None,
                };
                respond_xml(req, 207, multistatus(&[e]))
            }
            None => respond_status(req, 404),
        },
        "PROPPATCH" => proppatch(req, path),
        "MOVE" | "COPY" => respond_status(req, 201),
        _ => respond_status(req, 404),
    }
}

fn propfind(ctx: &Ctx, mut req: Request, fs: &Arc<dyn PhoneFs>, volumes: &[StorageVolume], path: &str, target: &Target) {
    let mut body = String::new();
    let _ = req.as_reader().read_to_string(&mut body);
    let depth = req_header(&req, "Depth").unwrap_or_else(|| "1".into());
    let base_href = {
        let p = if path.is_empty() { "/".to_string() } else { path.to_string() };
        encode_path(&p)
    };
    let mut entries = Vec::new();
    match target {
        Target::Root => {
            entries.push(PropEntry { href: "/".into(), name: ctx.name.clone(), is_dir: true, size: 0, mtime: crate::db::now(), quota: None });
            if depth != "0" {
                for v in volumes {
                    entries.push(PropEntry {
                        href: format!("/{}/", encode_path(&v.label)),
                        name: v.label.clone(),
                        is_dir: true,
                        size: 0,
                        mtime: crate::db::now(),
                        quota: Some((v.free_bytes, v.total_bytes.saturating_sub(v.free_bytes))),
                    });
                }
            }
        }
        Target::Phone(label, phone_path) => {
            let st = match fs.stat(phone_path) {
                Ok(Some(st)) => st,
                Ok(None) => return respond_status(req, 404),
                Err(e) => return respond_status(req, status_for(&e)),
            };
            let is_vol_root = volumes.iter().any(|v| &v.path == phone_path);
            let quota = volumes.iter().find(|v| &v.label == label).map(|v| (v.free_bytes, v.total_bytes.saturating_sub(v.free_bytes)));
            let self_href = if st.is_dir && !base_href.ends_with('/') { format!("{base_href}/") } else { base_href.clone() };
            entries.push(PropEntry {
                href: self_href.clone(),
                name: if is_vol_root { label.clone() } else { st.name.clone() },
                is_dir: st.is_dir,
                size: st.size,
                mtime: st.mtime,
                quota: if is_vol_root { quota } else { None },
            });
            if st.is_dir && depth != "0" {
                match fs.list(phone_path) {
                    Ok(list) => {
                        for e in list {
                            entries.push(child_entry(&self_href, &e));
                        }
                    }
                    Err(e) => return respond_status(req, status_for(&e)),
                }
            }
        }
    }
    respond_xml(req, 207, multistatus(&entries));
}

fn child_entry(parent_href: &str, e: &FileEntry) -> PropEntry {
    let mut href = format!("{parent_href}{}", encode_path(&e.name));
    if e.is_dir {
        href.push('/');
    }
    PropEntry { href, name: e.name.clone(), is_dir: e.is_dir, size: e.size, mtime: e.mtime, quota: None }
}

/// What the pull thread sends: data, then either the end or an error.
enum Chunk {
    Data(Vec<u8>),
    End,
    Fail(String),
}

/// Reader fed by a background pull thread through a bounded channel. A failed
/// or short read is an error, never a normal end, so the HTTP connection is cut
/// and Finder or GVfs doesn't keep a truncated file (C3).
struct ChanReader {
    rx: Receiver<Chunk>,
    cur: Vec<u8>,
    pos: usize,
    ended: bool,
}

impl Read for ChanReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.cur.len() {
            if self.ended {
                return Ok(0);
            }
            match self.rx.recv() {
                Ok(Chunk::Data(v)) => {
                    self.cur = v;
                    self.pos = 0;
                }
                Ok(Chunk::End) => self.ended = true,
                Ok(Chunk::Fail(e)) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, e)),
                Err(_) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "phone read stopped")),
            }
        }
        let n = buf.len().min(self.cur.len() - self.pos);
        buf[..n].copy_from_slice(&self.cur[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

struct ChanWriter(std::sync::mpsc::SyncSender<Chunk>);
impl Write for ChanWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.send(Chunk::Data(buf.to_vec())).map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "client gone"))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn parse_range(h: &str, size: u64) -> Option<(u64, u64)> {
    let r = h.strip_prefix("bytes=")?;
    let (a, b) = r.split_once('-')?;
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        return Some((size.saturating_sub(n), size.saturating_sub(1)));
    }
    let start: u64 = a.parse().ok()?;
    let end: u64 = if b.is_empty() { size.saturating_sub(1) } else { b.parse::<u64>().ok()?.min(size.saturating_sub(1)) };
    if start > end {
        return None;
    }
    Some((start, end))
}

fn get(req: Request, fs: &Arc<dyn PhoneFs>, target: &Target, head: bool) {
    let Target::Phone(_, p) = target else {
        return respond_status(req, 405);
    };
    let st = match fs.stat(p) {
        Ok(Some(s)) => s,
        Ok(None) => return respond_status(req, 404),
        Err(e) => return respond_status(req, status_for(&e)),
    };
    if st.is_dir {
        let _ = req.respond(Response::from_string(format!("{} is a folder", st.name)).with_header(header("Content-Type", "text/plain")));
        return;
    }
    let common = |r: Response<Box<dyn Read + Send>>| {
        r.with_header(header("Content-Type", mime_for(&st.name)))
            .with_header(header("Last-Modified", &http_date(st.mtime)))
            .with_header(header("ETag", &format!("\"{:x}-{:x}\"", st.mtime, st.size)))
            .with_header(header("Accept-Ranges", "bytes"))
    };
    if head {
        let r: Response<Box<dyn Read + Send>> = Response::new(StatusCode(200), vec![], Box::new(std::io::empty()), Some(st.size as usize), None);
        let _ = req.respond(common(r));
        return;
    }
    let range_hdr = req_header(&req, "Range");
    let range = range_hdr.as_deref().and_then(|h| parse_range(h, st.size));
    // A range past the end (or any range of an empty file) can't be served.
    if range_hdr.as_deref().is_some_and(|h| h.starts_with("bytes=")) && (st.size == 0 || range.is_none()) {
        let r = Response::from_string("").with_status_code(416).with_header(header("Content-Range", &format!("bytes */{}", st.size)));
        let _ = req.respond(r);
        return;
    }
    let (tx, rx) = sync_channel::<Chunk>(16);
    let fs2 = Arc::clone(fs);
    let path = p.clone();
    let (skip, take) = match range {
        Some((a, b)) => (a, b - a + 1),
        None => (0, st.size),
    };
    std::thread::spawn(move || {
        // adb sync can't seek, so ranges are served by skipping.
        let tx2 = tx.clone();
        let mut w = RangeWriter { inner: ChanWriter(tx), skip, remaining: take };
        let r = fs2.read_to(&path, &mut w, &mut |_, _| true);
        // RangeWriter stops the pull with an error once the range is served.
        let _ = tx2.send(if w.remaining == 0 {
            Chunk::End
        } else {
            Chunk::Fail(r.err().map(|e| e.to_string()).unwrap_or_else(|| format!("{path}: file ended early")))
        });
    });
    let reader: Box<dyn Read + Send> = Box::new(ChanReader { rx, cur: vec![], pos: 0, ended: false });
    let mut r = Response::new(StatusCode(if range.is_some() { 206 } else { 200 }), vec![], reader, Some(take as usize), None);
    if let Some((a, b)) = range {
        r = r.with_header(header("Content-Range", &format!("bytes {a}-{b}/{}", st.size)));
    }
    let _ = req.respond(common(r));
}

struct RangeWriter<W: Write> {
    inner: W,
    skip: u64,
    remaining: u64,
}
impl<W: Write> Write for RangeWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let len = buf.len();
        let mut b = buf;
        if self.skip > 0 {
            let s = (self.skip as usize).min(b.len());
            self.skip -= s as u64;
            b = &b[s..];
        }
        if self.remaining == 0 {
            // Stop the pull early once the range is served.
            return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "range done"));
        }
        let n = (self.remaining as usize).min(b.len());
        if n > 0 {
            self.inner.write_all(&b[..n])?;
            self.remaining -= n as u64;
        }
        Ok(len)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn put(mut req: Request, fs: &Arc<dyn PhoneFs>, target: &Target) {
    let Target::Phone(_, p) = target else {
        return respond_status(req, 405);
    };
    let existed = fs.exists(p);
    let size = req_header(&req, "X-Expected-Entity-Length")
        .or_else(|| req_header(&req, "Content-Length"))
        .and_then(|s| s.parse().ok());
    let mtime = crate::db::now();
    let result = {
        let mut reader = req.as_reader();
        fs.write_from(p, &mut reader, size, mtime, &mut |_, _| true)
    };
    match result {
        Ok(_) => {
            let _ = fs.media_scan(p);
            respond_status(req, if existed { 204 } else { 201 })
        }
        Err(e) => {
            log::warn!("PUT {p}: {e}");
            respond_status(req, status_for(&e))
        }
    }
}

fn move_copy(req: Request, fs: &Arc<dyn PhoneFs>, volumes: &[StorageVolume], target: &Target, is_move: bool) {
    let Target::Phone(_, from) = target else {
        return respond_status(req, 403);
    };
    let Some(dest) = req_header(&req, "Destination") else {
        return respond_status(req, 400);
    };
    // Destination is an absolute URL; keep only the path part.
    let dest_path = match dest.find("://") {
        Some(i) => {
            let rest = &dest[i + 3..];
            rest.find('/').map(|j| &rest[j..]).unwrap_or("/").to_string()
        }
        None => dest.clone(),
    };
    let dest_path = decode_path(&dest_path);
    if is_finder_junk(&dest_path) {
        return respond_status(req, 201);
    }
    let Some(Target::Phone(_, to)) = resolve(volumes, &dest_path) else {
        return respond_status(req, 403);
    };
    // Never onto a storage root, the item itself, a folder above it, or into itself (C1).
    if crate::files::check_move(from, &to).is_err() {
        return respond_status(req, 403);
    }
    let overwrite = req_header(&req, "Overwrite").map(|v| !v.eq_ignore_ascii_case("F")).unwrap_or(true);
    let existed = fs.exists(&to) && !crate::files::is_case_only(from, &to);
    if existed && !overwrite {
        return respond_status(req, 412);
    }
    let r = if is_move {
        if existed {
            fs.move_replace(from, &to)
        } else {
            fs.rename(from, &to)
        }
    } else {
        if existed {
            let _ = fs.delete(&to);
        }
        fs.copy(from, &to)
    };
    match r {
        Ok(()) => respond_status(req, if existed { 204 } else { 201 }),
        Err(e) => respond_status(req, status_for(&e)),
    }
}

// ---------------- mounting ----------------

/// Mount the server in the OS file manager. Returns the mount point (Mac) or URI (Linux).
pub fn mount(url: &str, volume_name: &str) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        let base = dirs::home_dir().unwrap_or_default().join(".droiddeck/mnt");
        let mp = base.join(volume_name.replace('/', "-"));
        std::fs::create_dir_all(&mp)?;
        let _ = std::process::Command::new("/sbin/umount").arg(&mp).output();
        let out = std::process::Command::new("/sbin/mount_webdav")
            .args(["-S", "-v", volume_name])
            .arg(url)
            .arg(&mp)
            .output()?;
        if !out.status.success() {
            return Err(CoreError::Io { msg: format!("mount_webdav failed: {}", String::from_utf8_lossy(&out.stderr)) });
        }
        Ok(mp.to_string_lossy().into_owned())
    }
    #[cfg(target_os = "linux")]
    {
        let _ = volume_name;
        let dav = url.replacen("http://", "dav://", 1);
        let out = std::process::Command::new("gio").args(["mount", &dav]).output()?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if !err.contains("already mounted") {
                return Err(CoreError::Io { msg: format!("gio mount failed: {err}") });
            }
        }
        Ok(dav)
    }
    #[cfg(windows)]
    {
        // A network drive through Windows' own WebDAV client, on the last free letter.
        let letter = ('D'..='Z')
            .rev()
            .find(|l| !std::path::Path::new(&format!("{l}:\\")).exists())
            .ok_or_else(|| CoreError::Io { msg: "no free drive letter".into() })?;
        let drive = format!("{letter}:");
        let out = windows_tool("net.exe", &["use", &drive, url, "/persistent:no"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().replace("\r\n", " ");
            return Err(CoreError::Io { msg: format!("net use failed: {err}") });
        }
        // Explorer's name for the drive (otherwise "DavWWWRoot").
        if let Some(key) = drive_label_key(url) {
            let _ = windows_tool("reg.exe", &["add", &key, "/v", "_LabelFromReg", "/d", volume_name, "/f"]);
        }
        Ok(format!("{drive}\\"))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (url, volume_name);
        Err(CoreError::unsupported("mounting"))
    }
}

/// Runs a Windows command-line tool without a console window.
#[cfg(windows)]
fn windows_tool(exe: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let mut c = std::process::Command::new(std::path::Path::new(&dir).join("System32").join(exe));
    crate::adb::server::hide_console(&mut c);
    c.args(args).stdin(std::process::Stdio::null()).output()
}

/// Where Explorer keeps its own name for a WebDAV drive.
#[cfg(windows)]
fn drive_label_key(url: &str) -> Option<String> {
    let (host, port) = url.strip_prefix("http://")?.trim_end_matches('/').split_once(':')?;
    Some(format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2\##{host}@{port}#DavWWWRoot"))
}

/// Remove the drive (Windows) or the volume. `url` is the server's address.
pub fn unmount(mount_point: &str, url: &str) -> Result<()> {
    let _ = url;
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/sbin/umount").arg(mount_point).output()?;
        if !out.status.success() {
            let _ = std::process::Command::new("/usr/sbin/diskutil").args(["unmount", "force", mount_point]).output();
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("gio").args(["mount", "-u", mount_point]).output()?;
        Ok(())
    }
    #[cfg(windows)]
    {
        windows_tool("net.exe", &["use", mount_point.trim_end_matches('\\'), "/delete", "/y"])?;
        if let Some(key) = drive_label_key(url) {
            let _ = windows_tool("reg.exe", &["delete", &key, "/f"]);
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = mount_point;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn short_reads_are_errors() {
        use std::io::Read;
        // End after data: a normal end.
        let (tx, rx) = sync_channel::<Chunk>(4);
        tx.send(Chunk::Data(b"abc".to_vec())).unwrap();
        tx.send(Chunk::End).unwrap();
        let mut r = ChanReader { rx, cur: vec![], pos: 0, ended: false };
        let mut v = Vec::new();
        r.read_to_end(&mut v).unwrap();
        assert_eq!(v, b"abc");
        // A failed phone read and a vanished reader thread are errors, not EOF (C3).
        let (tx, rx) = sync_channel::<Chunk>(4);
        tx.send(Chunk::Data(b"ab".to_vec())).unwrap();
        tx.send(Chunk::Fail("unplugged".into())).unwrap();
        let mut r = ChanReader { rx, cur: vec![], pos: 0, ended: false };
        assert!(r.read_to_end(&mut Vec::new()).is_err());
        let (tx, rx) = sync_channel::<Chunk>(4);
        tx.send(Chunk::Data(b"ab".to_vec())).unwrap();
        drop(tx);
        let mut r = ChanReader { rx, cur: vec![], pos: 0, ended: false };
        assert!(r.read_to_end(&mut Vec::new()).is_err());
    }

    use super::*;

    fn vols() -> Vec<StorageVolume> {
        vec![
            StorageVolume { id: "internal".into(), label: "Internal storage".into(), path: "/storage/emulated/0".into(), removable: false, total_bytes: 100, free_bytes: 40 },
            StorageVolume { id: "1A2B-3C4D".into(), label: "SD card (1A2B-3C4D)".into(), path: "/storage/1A2B-3C4D".into(), removable: true, total_bytes: 0, free_bytes: 0 },
        ]
    }

    #[test]
    fn resolves_paths() {
        let v = vols();
        assert_eq!(resolve(&v, "/"), Some(Target::Root));
        assert_eq!(resolve(&v, "/Internal storage/DCIM/a b.jpg"), Some(Target::Phone("Internal storage".into(), "/storage/emulated/0/DCIM/a b.jpg".into())));
        assert_eq!(resolve(&v, "/Internal storage/"), Some(Target::Phone("Internal storage".into(), "/storage/emulated/0".into())));
        assert_eq!(resolve(&v, "/Nope/x"), None);
        assert_eq!(resolve(&v, "/Internal storage/DCIM/.."), None);
        assert_eq!(resolve(&v, "/Internal storage/../../data"), None);
        assert_eq!(resolve(&v, "/Internal storage/./x"), None);
        assert_eq!(resolve(&v, "/Internal storage//x"), None);
    }

    #[test]
    fn encoding_roundtrip() {
        let p = "/Internal storage/My #1 file & more%.txt";
        assert_eq!(decode_path(&encode_path(p)), p);
        assert!(!encode_path(p).contains(' '));
    }

    #[test]
    fn dates() {
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(http_date(1_700_000_000), "Tue, 14 Nov 2023 22:13:20 GMT");
        assert_eq!(iso_date(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=5-1", 1000), None);
    }

    #[test]
    fn junk_names() {
        assert!(is_finder_junk("/Internal storage/._a.jpg"));
        assert!(is_finder_junk("/Internal storage/DCIM/.DS_Store"));
        assert!(!is_finder_junk("/Internal storage/a.jpg"));
    }

    #[test]
    fn range_writer_skips_and_truncates() {
        let mut out = Vec::new();
        {
            let mut w = RangeWriter { inner: &mut out, skip: 3, remaining: 4 };
            w.write_all(b"0123").unwrap();
            let _ = w.write_all(b"456789");
        }
        assert_eq!(out, b"3456");
    }
}
