//! `PhoneFs` over the companion link (Wi-Fi files). Metadata ops go over the
//! control connection; file contents use a separate bulk TLS connection per
//! transfer so big copies don't block notifications.

use super::{connect_tls, pb, read_frame, tls, write_frame, Body, LinkConn};
use crate::error::{CoreError, Result};
use crate::files::{FileEntry, PhoneFs, Progress};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::Duration;

pub struct LinkFs {
    pub device_id: String,
    pub conn: Arc<LinkConn>,
    pub identity: tls::Identity,
}

fn to_entry(e: &pb::FileEntry) -> FileEntry {
    FileEntry {
        name: e.name.clone(),
        path: e.path.clone(),
        is_dir: e.is_dir,
        is_symlink: false,
        size: e.size,
        mtime: e.mtime,
        mode: if e.is_dir { 0o040755 } else { 0o100644 },
    }
}

impl LinkFs {
    fn op(&self, op: pb::file_request::Op, path: &str, to: &str) -> Result<pb::FileReply> {
        use pb::file_request::Op;
        // Copies, moves and deletes of big folders run on the phone for a while (FT6).
        let wait = match op {
            Op::Copy | Op::MoveReplace | Op::Delete | Op::Rename => Duration::from_secs(30 * 60),
            _ => Duration::from_secs(30),
        };
        let env = self.conn.request(Body::FileRequest(pb::FileRequest { op: op as i32, path: path.to_string(), to: to.to_string(), ..Default::default() }), wait)?;
        match env.body {
            Some(Body::FileReply(r)) if r.ok => Ok(r),
            Some(Body::FileReply(r)) => Err(CoreError::device(r.error)),
            _ => Err(CoreError::link("unexpected reply")),
        }
    }

    fn bulk(&self, open: pb::BulkOpen) -> Result<super::TlsClient> {
        let (mut s, _) = connect_tls(self.conn.addr, &self.identity, vec![self.conn.peer_fingerprint.clone()], Duration::from_secs(10))?;
        s.sock.set_read_timeout(Some(Duration::from_secs(60))).ok();
        write_frame(&mut s, &pb::Envelope { id: 1, reply_to: 0, body: Some(Body::BulkOpen(open)) })?;
        Ok(s)
    }

    pub fn volumes(&self) -> Result<Vec<FileEntry>> {
        Ok(self.op(pb::file_request::Op::Volumes, "", "")?.entries.iter().map(to_entry).collect())
    }
}

impl PhoneFs for LinkFs {
    fn id(&self) -> String {
        format!("link:{}", self.device_id)
    }

    fn list(&self, dir: &str) -> Result<Vec<FileEntry>> {
        let r = self.op(pb::file_request::Op::List, dir, "")?;
        let mut v: Vec<FileEntry> = r.entries.iter().map(to_entry).collect();
        crate::files::sort_entries(&mut v);
        Ok(v)
    }

    /// Search on the phone (protocol 2); older phone apps get the folder walk.
    fn search_thorough(&self, root: &str, query: &str, limit: usize) -> Result<Vec<FileEntry>> {
        self.search(root, query, limit, &|| false)
    }

    fn search(&self, root: &str, query: &str, limit: usize, cancel: &dyn Fn() -> bool) -> Result<Vec<FileEntry>> {
        if self.conn.hello.protocol < 2 {
            return crate::files::walk_search(self, root, query, limit, cancel);
        }
        let env = self.conn.request(
            Body::FileRequest(pb::FileRequest { op: pb::file_request::Op::Search as i32, path: root.to_string(), query: query.to_string(), limit: limit as u32, ..Default::default() }),
            Duration::from_secs(90),
        )?;
        match env.body {
            Some(Body::FileReply(r)) if r.ok => Ok(r.entries.iter().map(to_entry).collect()),
            Some(Body::FileReply(r)) => Err(CoreError::device(r.error)),
            _ => Err(CoreError::link("unexpected reply")),
        }
    }

    fn stat(&self, path: &str) -> Result<Option<FileEntry>> {
        let r = self.op(pb::file_request::Op::Stat, path, "")?;
        if !r.exists {
            return Ok(None);
        }
        Ok(r.entries.first().map(to_entry))
    }

    fn read_to(&self, path: &str, w: &mut dyn Write, progress: Progress) -> Result<u64> {
        let mut s = self.bulk(pb::BulkOpen { op: pb::bulk_open::Op::Read as i32, path: path.to_string(), size: 0, mtime: 0 })?;
        let head = read_frame(&mut s)?;
        let size = match head.body {
            Some(Body::FileReply(r)) if r.ok => r.size,
            Some(Body::FileReply(r)) => return Err(CoreError::device(r.error)),
            _ => return Err(CoreError::link("unexpected bulk reply")),
        };
        let mut done = 0u64;
        let mut buf = vec![0u8; 256 * 1024];
        while done < size {
            let want = buf.len().min((size - done) as usize);
            let n = s.read(&mut buf[..want])?;
            if n == 0 {
                return Err(CoreError::link("bulk stream ended early"));
            }
            w.write_all(&buf[..n])?;
            done += n as u64;
            if !progress(done, Some(size)) {
                return Err(CoreError::Cancelled);
            }
        }
        Ok(done)
    }

    fn write_from(&self, path: &str, r: &mut dyn Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        self.write_op(pb::bulk_open::Op::Write, path, r, size, mtime, progress)
    }

    fn mkdir(&self, path: &str) -> Result<()> {
        self.op(pb::file_request::Op::Mkdir, path, "").map(|_| ())
    }
    fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.op(pb::file_request::Op::Rename, from, to).map(|_| ())
    }
    fn move_replace(&self, from: &str, to: &str) -> Result<()> {
        self.op(pb::file_request::Op::MoveReplace, from, to).map(|_| ())
    }
    fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.op(pb::file_request::Op::Copy, from, to).map(|_| ())
    }
    fn delete(&self, path: &str) -> Result<()> {
        self.op(pb::file_request::Op::Delete, path, "").map(|_| ())
    }
    fn media_scan(&self, path: &str) -> Result<()> {
        self.op(pb::file_request::Op::Scan, path, "").map(|_| ())
    }
}

impl LinkFs {
    /// Stream bytes to the phone over a bulk connection (WRITE, or UPDATE for a DroidDeck APK).
    fn write_op(&self, op: pb::bulk_open::Op, path: &str, r: &mut dyn Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        // The phone needs the size up front; spool unknown-size bodies to a temp file.
        let mut spooled;
        let (reader, size): (&mut dyn Read, u64) = match size {
            Some(s) => (r, s),
            None => {
                spooled = tempfile_spool(r)?;
                let len = spooled.1;
                (&mut spooled.0 as &mut dyn Read, len)
            }
        };
        let mut s = self.bulk(pb::BulkOpen { op: op as i32, path: path.to_string(), size, mtime })?;
        if op == pb::bulk_open::Op::Update {
            // The phone verifies the APK before answering.
            s.sock.set_read_timeout(Some(Duration::from_secs(120))).ok();
        }
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        while done < size {
            let want = buf.len().min((size - done) as usize);
            let n = reader.read(&mut buf[..want])?;
            if n == 0 {
                return Err(CoreError::Io { msg: "source ended early".into() });
            }
            s.write_all(&buf[..n])?;
            done += n as u64;
            if !progress(done, Some(size)) {
                return Err(CoreError::Cancelled);
            }
        }
        s.flush()?;
        let reply = read_frame(&mut s)?;
        match reply.body {
            Some(Body::FileReply(r)) if r.ok => Ok(done),
            Some(Body::FileReply(r)) => Err(CoreError::device(r.error)),
            _ => Err(CoreError::link("unexpected bulk reply")),
        }
    }

}

fn tempfile_spool(r: &mut dyn Read) -> Result<(std::fs::File, u64)> {
    let path = std::env::temp_dir().join(format!("droiddeck-spool-{}-{}", std::process::id(), crate::db::now_ms()));
    let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path)?;
    let _ = std::fs::remove_file(&path); // unlinked; lives until closed
    let n = std::io::copy(r, &mut f)?;
    use std::io::Seek;
    f.seek(std::io::SeekFrom::Start(0))?;
    Ok((f, n))
}

/// Sends a DroidDeck APK as an update. Used through the transfer queue so the
/// desktop shows progress; the phone downloads in the background and then
/// notifies "Update ready — tap to install".
pub struct UpdateFs(pub LinkFs);

impl PhoneFs for UpdateFs {
    fn id(&self) -> String {
        self.0.id()
    }
    fn list(&self, _dir: &str) -> Result<Vec<FileEntry>> {
        Ok(vec![])
    }
    fn stat(&self, _path: &str) -> Result<Option<FileEntry>> {
        Ok(None)
    }
    fn read_to(&self, _path: &str, _w: &mut dyn Write, _p: Progress) -> Result<u64> {
        Err(CoreError::unsupported("update channel is send-only"))
    }
    fn write_from(&self, path: &str, r: &mut dyn Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        self.0.write_op(pb::bulk_open::Op::Update, path, r, size, mtime, progress)
    }
    fn mkdir(&self, _path: &str) -> Result<()> {
        Ok(())
    }
    fn rename(&self, _f: &str, _t: &str) -> Result<()> {
        Err(CoreError::unsupported("update channel"))
    }
    fn move_replace(&self, _f: &str, _t: &str) -> Result<()> {
        Err(CoreError::unsupported("update channel"))
    }
    fn copy(&self, _f: &str, _t: &str) -> Result<()> {
        Err(CoreError::unsupported("update channel"))
    }
    fn delete(&self, _p: &str) -> Result<()> {
        Err(CoreError::unsupported("update channel"))
    }
}
