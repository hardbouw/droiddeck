//! FUSE mount of the phone for Fedora (feature `fuse`, Linux only).
//!
//! Mounts at `~/DroidDeck/<phone name>`: the root lists the storage volumes
//! ("Internal storage", "SD card (…)"), same layout as the WebDAV view. adb
//! can't seek inside a file, so a file is pulled into a local cache when it is
//! opened and pushed back on close if it was written — the same model as
//! edit-in-place. Uses fuser's pure-Rust mount (needs `fusermount3`, which
//! Fedora ships in the `fuse3` package).

use crate::device::StorageVolume;
use crate::error::{CoreError, Result};
use crate::files::{join, FileEntry, PhoneFs};
use crate::webdav::{resolve, FsProvider, Target};
use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyAttr, ReplyCreate, ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyStatfs, ReplyWrite, Request,
    TimeOrNow,
};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TTL: Duration = Duration::from_secs(1);
const ROOT: u64 = 1;

struct OpenFile {
    vpath: String,
    cache: File,
    dirty: bool,
}

pub struct PhoneFuse {
    provider: Arc<dyn FsProvider>,
    cache_dir: PathBuf,
    ino_to_path: HashMap<u64, String>,
    path_to_ino: HashMap<String, u64>,
    next_ino: u64,
    open: HashMap<u64, OpenFile>,
    next_fh: u64,
    uid: u32,
    gid: u32,
    volumes: Vec<StorageVolume>,
    volumes_at: std::time::Instant,
}

fn errno(e: &CoreError) -> i32 {
    let m = e.to_string().to_lowercase();
    if m.contains("no such file") || m.contains("not found") {
        libc::ENOENT
    } else if m.contains("permission") || m.contains("read-only") {
        libc::EACCES
    } else if m.contains("exists") {
        libc::EEXIST
    } else if m.contains("not connected") {
        libc::ENOTCONN
    } else {
        libc::EIO
    }
}

fn ts(secs: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs.max(0) as u64)
}

impl PhoneFuse {
    pub fn new(provider: Arc<dyn FsProvider>, cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        let mut me = Self {
            provider,
            cache_dir,
            ino_to_path: HashMap::new(),
            path_to_ino: HashMap::new(),
            next_ino: 2,
            open: HashMap::new(),
            next_fh: 1,
            // SAFETY: plain libc getters.
            uid: unsafe { libc::getuid() },
            gid: unsafe { libc::getgid() },
            volumes: vec![],
            volumes_at: std::time::Instant::now() - Duration::from_secs(3600),
        };
        me.ino_to_path.insert(ROOT, "/".into());
        me.path_to_ino.insert("/".into(), ROOT);
        me
    }

    fn fs(&self) -> std::result::Result<Arc<dyn PhoneFs>, i32> {
        self.provider.fs().ok_or(libc::ENOTCONN)
    }

    fn vols(&mut self) -> Vec<StorageVolume> {
        if self.volumes.is_empty() || self.volumes_at.elapsed() > Duration::from_secs(30) {
            self.volumes = self.provider.volumes();
            self.volumes_at = std::time::Instant::now();
        }
        self.volumes.clone()
    }

    fn ino(&mut self, vpath: &str) -> u64 {
        if let Some(i) = self.path_to_ino.get(vpath) {
            return *i;
        }
        let i = self.next_ino;
        self.next_ino += 1;
        self.ino_to_path.insert(i, vpath.to_string());
        self.path_to_ino.insert(vpath.to_string(), i);
        i
    }

    fn child_vpath(&self, parent: u64, name: &OsStr) -> Option<String> {
        let p = self.ino_to_path.get(&parent)?;
        Some(join(p, &name.to_string_lossy()))
    }

    fn dir_attr(&self, ino: u64, mtime: i64) -> FileAttr {
        FileAttr {
            ino,
            size: 0,
            blocks: 0,
            atime: ts(mtime),
            mtime: ts(mtime),
            ctime: ts(mtime),
            crtime: ts(mtime),
            kind: FileType::Directory,
            perm: 0o755,
            nlink: 2,
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: 4096,
            flags: 0,
        }
    }

    fn entry_attr(&self, ino: u64, e: &FileEntry) -> FileAttr {
        if e.is_dir {
            return self.dir_attr(ino, e.mtime);
        }
        FileAttr { size: e.size, blocks: e.size.div_ceil(512), kind: FileType::RegularFile, perm: 0o644, nlink: 1, ..self.dir_attr(ino, e.mtime) }
    }

    /// Resolve a virtual path to its attributes.
    fn stat_vpath(&mut self, vpath: &str) -> std::result::Result<FileAttr, i32> {
        let ino = self.ino(vpath);
        let vols = self.vols();
        match resolve(&vols, vpath) {
            Some(Target::Root) => Ok(self.dir_attr(ino, crate::db::now())),
            Some(Target::Phone(_, phone)) => {
                // Files open for writing report their cached size.
                if let Some(of) = self.open.values().find(|o| o.vpath == vpath && o.dirty) {
                    if let Ok(md) = of.cache.metadata() {
                        let mut a = self.dir_attr(ino, crate::db::now());
                        a.kind = FileType::RegularFile;
                        a.perm = 0o644;
                        a.nlink = 1;
                        a.size = md.len();
                        return Ok(a);
                    }
                }
                match self.fs()?.stat(&phone) {
                    Ok(Some(e)) => Ok(self.entry_attr(ino, &e)),
                    Ok(None) => Err(libc::ENOENT),
                    Err(e) => Err(errno(&e)),
                }
            }
            None => Err(libc::ENOENT),
        }
    }

    fn phone_path(&mut self, vpath: &str) -> std::result::Result<String, i32> {
        let vols = self.vols();
        match resolve(&vols, vpath) {
            Some(Target::Phone(_, p)) if !vols.iter().any(|v| v.path == p) => Ok(p),
            Some(Target::Phone(_, _)) | Some(Target::Root) => Err(libc::EACCES), // volume roots are fixed
            None => Err(libc::ENOENT),
        }
    }

    fn new_cache(&mut self) -> std::io::Result<File> {
        let p = self.cache_dir.join(format!("open-{}-{}", std::process::id(), self.next_fh));
        let f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&p)?;
        let _ = std::fs::remove_file(&p); // unlinked; lives until closed
        Ok(f)
    }

    fn push_back(&mut self, fh: u64) -> std::result::Result<(), i32> {
        let Some(of) = self.open.get_mut(&fh) else { return Ok(()) };
        if !of.dirty {
            return Ok(());
        }
        let vpath = of.vpath.clone();
        // Stream from the cache file instead of reading it all into memory.
        let mut f = of.cache.try_clone().map_err(|_| libc::EIO)?;
        f.seek(SeekFrom::Start(0)).map_err(|_| libc::EIO)?;
        let size = f.metadata().map(|m| m.len()).ok();
        let phone = self.phone_path(&vpath)?;
        let fs = self.fs()?;
        fs.write_from(&phone, &mut f, size, crate::db::now(), &mut |_, _| true).map_err(|e| errno(&e))?;
        // Saved only once the phone has it: a failed upload stays dirty and the
        // next flush, fsync or release tries again and reports the error (C11).
        if let Some(of) = self.open.get_mut(&fh) {
            of.dirty = false;
        }
        let _ = fs.media_scan(&phone);
        Ok(())
    }
}

impl Filesystem for PhoneFuse {
    fn lookup(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let Some(vp) = self.child_vpath(parent, name) else { return reply.error(libc::ENOENT) };
        match self.stat_vpath(&vp) {
            Ok(a) => reply.entry(&TTL, &a, 0),
            Err(e) => reply.error(e),
        }
    }

    fn getattr(&mut self, _req: &Request<'_>, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        let Some(vp) = self.ino_to_path.get(&ino).cloned() else { return reply.error(libc::ENOENT) };
        match self.stat_vpath(&vp) {
            Ok(a) => reply.attr(&TTL, &a),
            Err(e) => reply.error(e),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn setattr(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _mode: Option<u32>,
        _uid: Option<u32>,
        _gid: Option<u32>,
        size: Option<u64>,
        _atime: Option<TimeOrNow>,
        _mtime: Option<TimeOrNow>,
        _ctime: Option<SystemTime>,
        fh: Option<u64>,
        _crtime: Option<SystemTime>,
        _chgtime: Option<SystemTime>,
        _bkuptime: Option<SystemTime>,
        _flags: Option<u32>,
        reply: ReplyAttr,
    ) {
        let Some(vp) = self.ino_to_path.get(&ino).cloned() else { return reply.error(libc::ENOENT) };
        if let Some(sz) = size {
            // Truncate: through the open handle if there is one, else rewrite the file.
            let handle = fh.or_else(|| self.open.iter().find(|(_, o)| o.vpath == vp).map(|(k, _)| *k));
            match handle.and_then(|h| self.open.get_mut(&h)) {
                Some(of) => {
                    if of.cache.set_len(sz).is_err() {
                        return reply.error(libc::EIO);
                    }
                    of.dirty = true;
                }
                None if sz == 0 => {
                    let phone = match self.phone_path(&vp) {
                        Ok(p) => p,
                        Err(e) => return reply.error(e),
                    };
                    match self.fs() {
                        Ok(fs) => {
                            if let Err(e) = fs.write_from(&phone, &mut std::io::empty(), Some(0), crate::db::now(), &mut |_, _| true) {
                                return reply.error(errno(&e));
                            }
                        }
                        Err(e) => return reply.error(e),
                    }
                }
                None => return reply.error(libc::ENOTSUP),
            }
        }
        match self.stat_vpath(&vp) {
            Ok(a) => reply.attr(&TTL, &a),
            Err(e) => reply.error(e),
        }
    }

    fn readdir(&mut self, _req: &Request<'_>, ino: u64, _fh: u64, offset: i64, mut reply: ReplyDirectory) {
        let Some(vp) = self.ino_to_path.get(&ino).cloned() else { return reply.error(libc::ENOENT) };
        let vols = self.vols();
        let mut entries: Vec<(u64, FileType, String)> = vec![(ino, FileType::Directory, ".".into()), (ino, FileType::Directory, "..".into())];
        match resolve(&vols, &vp) {
            Some(Target::Root) => {
                for v in &vols {
                    let i = self.ino(&join("/", &v.label));
                    entries.push((i, FileType::Directory, v.label.clone()));
                }
            }
            Some(Target::Phone(_, phone)) => {
                let fs = match self.fs() {
                    Ok(f) => f,
                    Err(e) => return reply.error(e),
                };
                match fs.list(&phone) {
                    Ok(list) => {
                        for e in list {
                            let i = self.ino(&join(&vp, &e.name));
                            entries.push((i, if e.is_dir { FileType::Directory } else { FileType::RegularFile }, e.name));
                        }
                    }
                    Err(e) => return reply.error(errno(&e)),
                }
            }
            None => return reply.error(libc::ENOENT),
        }
        for (i, (ino, kind, name)) in entries.into_iter().enumerate().skip(offset as usize) {
            if reply.add(ino, (i + 1) as i64, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn open(&mut self, _req: &Request<'_>, ino: u64, flags: i32, reply: ReplyOpen) {
        let Some(vp) = self.ino_to_path.get(&ino).cloned() else { return reply.error(libc::ENOENT) };
        let phone = match self.phone_path(&vp) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let mut cache = match self.new_cache() {
            Ok(f) => f,
            Err(_) => return reply.error(libc::EIO),
        };
        let truncate = flags & libc::O_TRUNC != 0;
        if !truncate {
            let fs = match self.fs() {
                Ok(f) => f,
                Err(e) => return reply.error(e),
            };
            if let Err(e) = fs.read_to(&phone, &mut cache, &mut |_, _| true) {
                return reply.error(errno(&e));
            }
        }
        let fh = self.next_fh;
        self.next_fh += 1;
        self.open.insert(fh, OpenFile { vpath: vp, cache, dirty: truncate });
        reply.opened(fh, 0);
    }

    fn read(&mut self, _req: &Request<'_>, _ino: u64, fh: u64, offset: i64, size: u32, _flags: i32, _lock: Option<u64>, reply: ReplyData) {
        let Some(of) = self.open.get(&fh) else { return reply.error(libc::EBADF) };
        let mut buf = vec![0u8; size as usize];
        match of.cache.read_at(&mut buf, offset.max(0) as u64) {
            Ok(n) => reply.data(&buf[..n]),
            Err(_) => reply.error(libc::EIO),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn write(&mut self, _req: &Request<'_>, _ino: u64, fh: u64, offset: i64, data: &[u8], _wf: u32, _flags: i32, _lock: Option<u64>, reply: ReplyWrite) {
        let Some(of) = self.open.get_mut(&fh) else { return reply.error(libc::EBADF) };
        match of.cache.write_all_at(data, offset.max(0) as u64) {
            Ok(()) => {
                of.dirty = true;
                reply.written(data.len() as u32)
            }
            Err(_) => reply.error(libc::EIO),
        }
    }

    fn create(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, _mode: u32, _umask: u32, _flags: i32, reply: ReplyCreate) {
        let Some(vp) = self.child_vpath(parent, name) else { return reply.error(libc::ENOENT) };
        if let Err(e) = self.phone_path(&vp) {
            return reply.error(e);
        }
        let cache = match self.new_cache() {
            Ok(f) => f,
            Err(_) => return reply.error(libc::EIO),
        };
        let fh = self.next_fh;
        self.next_fh += 1;
        self.open.insert(fh, OpenFile { vpath: vp.clone(), cache, dirty: true });
        // Create the (empty) file right away so other processes can see it.
        if let Err(e) = self.push_back(fh) {
            return reply.error(e);
        }
        if let Some(of) = self.open.get_mut(&fh) {
            of.dirty = false;
        }
        let ino = self.ino(&vp);
        let mut a = self.dir_attr(ino, crate::db::now());
        a.kind = FileType::RegularFile;
        a.perm = 0o644;
        a.nlink = 1;
        reply.created(&TTL, &a, 0, fh, 0);
    }

    fn flush(&mut self, _req: &Request<'_>, _ino: u64, fh: u64, _lock: u64, reply: ReplyEmpty) {
        match self.push_back(fh) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn fsync(&mut self, _req: &Request<'_>, _ino: u64, fh: u64, _datasync: bool, reply: ReplyEmpty) {
        match self.push_back(fh) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn release(&mut self, _req: &Request<'_>, _ino: u64, fh: u64, _flags: i32, _lock: Option<u64>, _flush: bool, reply: ReplyEmpty) {
        let r = self.push_back(fh);
        self.open.remove(&fh);
        match r {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn mkdir(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, _mode: u32, _umask: u32, reply: ReplyEntry) {
        let Some(vp) = self.child_vpath(parent, name) else { return reply.error(libc::ENOENT) };
        let phone = match self.phone_path(&vp) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        let r = self.fs().and_then(|fs| fs.mkdir(&phone).map_err(|e| errno(&e)));
        match r.and_then(|_| self.stat_vpath(&vp)) {
            Ok(a) => reply.entry(&TTL, &a, 0),
            Err(e) => reply.error(e),
        }
    }

    fn unlink(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEmpty) {
        let Some(vp) = self.child_vpath(parent, name) else { return reply.error(libc::ENOENT) };
        let phone = match self.phone_path(&vp) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        match self.fs().and_then(|fs| fs.delete(&phone).map_err(|e| errno(&e))) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    /// Only empty folders, as POSIX wants (C12).
    fn rmdir(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEmpty) {
        let Some(vp) = self.child_vpath(parent, name) else { return reply.error(libc::ENOENT) };
        let phone = match self.phone_path(&vp) {
            Ok(p) => p,
            Err(e) => return reply.error(e),
        };
        match self.fs().and_then(|fs| {
            fs.rmdir(&phone).map_err(|e| if e.to_string().to_lowercase().contains("not empty") { libc::ENOTEMPTY } else { errno(&e) })
        }) {
            Ok(()) => reply.ok(),
            Err(e) => reply.error(e),
        }
    }

    fn rename(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, newparent: u64, newname: &OsStr, _flags: u32, reply: ReplyEmpty) {
        let (Some(from), Some(to)) = (self.child_vpath(parent, name), self.child_vpath(newparent, newname)) else {
            return reply.error(libc::ENOENT);
        };
        let (pf, pt) = match (self.phone_path(&from), self.phone_path(&to)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => return reply.error(e),
        };
        let fs = match self.fs() {
            Ok(f) => f,
            Err(e) => return reply.error(e),
        };
        // Editors save by writing a temp file and renaming it over the original.
        let r = if fs.exists(&pt) { fs.move_replace(&pf, &pt) } else { fs.rename(&pf, &pt) };
        match r {
            Ok(()) => {
                if let Some(i) = self.path_to_ino.remove(&from) {
                    self.ino_to_path.insert(i, to.clone());
                    self.path_to_ino.insert(to, i);
                }
                reply.ok()
            }
            Err(e) => reply.error(errno(&e)),
        }
    }

    fn statfs(&mut self, _req: &Request<'_>, _ino: u64, reply: ReplyStatfs) {
        let vols = self.vols();
        let total: u64 = vols.iter().map(|v| v.total_bytes).sum();
        let free: u64 = vols.iter().map(|v| v.free_bytes).sum();
        let bs = 4096u64;
        reply.statfs(total / bs, free / bs, free / bs, 0, 0, bs as u32, 255, bs as u32);
    }
}

/// A live FUSE mount; unmounts when dropped.
pub struct FuseMount {
    pub mount_point: PathBuf,
    _session: fuser::BackgroundSession,
}

/// Mount the phone at `~/DroidDeck/<name>` and add it to the Nautilus sidebar.
pub fn mount(provider: Arc<dyn FsProvider>, name: &str, cache_dir: PathBuf) -> Result<FuseMount> {
    let base = dirs::home_dir().unwrap_or_default().join("DroidDeck");
    let mp = base.join(name.replace('/', "-"));
    std::fs::create_dir_all(&mp)?;
    // A stale mount from a crash would make the directory unusable.
    let _ = std::process::Command::new("fusermount3").arg("-u").arg(&mp).output();
    let opts = [MountOption::FSName("droiddeck".into()), MountOption::Subtype("droiddeck".into()), MountOption::NoDev, MountOption::NoSuid, MountOption::DefaultPermissions];
    let session = fuser::spawn_mount2(PhoneFuse::new(provider, cache_dir), &mp, &opts).map_err(|e| CoreError::Io { msg: format!("FUSE mount failed ({e}); is fuse3 installed?") })?;
    add_bookmark(&mp, name);
    Ok(FuseMount { mount_point: mp, _session: session })
}

/// GTK bookmarks show in the Nautilus sidebar.
fn add_bookmark(path: &std::path::Path, name: &str) {
    let Some(cfg) = dirs::config_dir() else { return };
    let file = cfg.join("gtk-3.0/bookmarks");
    let uri = format!("file://{} {}", percent_encoding::utf8_percent_encode(&path.to_string_lossy(), percent_encoding::NON_ALPHANUMERIC).to_string().replace("%2F", "/"), name);
    let existing = std::fs::read_to_string(&file).unwrap_or_default();
    if existing.lines().any(|l| l.starts_with(uri.split(' ').next().unwrap_or(""))) {
        return;
    }
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
        let _ = writeln!(f, "{uri}");
    }
}
