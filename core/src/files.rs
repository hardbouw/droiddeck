//! Remote file operations over adb: list, stat, mkdir, rename, duplicate, delete.

use crate::adb::proto::{shell_quote, SyncStat};
use crate::adb::AdbClient;
use crate::error::{CoreError, Result};

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    /// Unix seconds
    pub mtime: i64,
    pub mode: u32,
}

impl FileEntry {
    pub fn from_stat(dir: &str, st: &SyncStat) -> Self {
        FileEntry {
            name: st.name.clone(),
            path: join(dir, &st.name),
            is_dir: st.is_dir(),
            is_symlink: st.is_symlink(),
            size: st.size,
            mtime: st.mtime,
            mode: st.mode,
        }
    }
}

/// Finder-style "natural" order: case-insensitive, and digit runs compared as
/// numbers, so IMG_2 comes before IMG_10 (FM1).
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n1 = String::new();
                while let Some(c) = x.peek().copied().filter(|c| c.is_ascii_digit()) {
                    n1.push(c);
                    x.next();
                }
                let mut n2 = String::new();
                while let Some(d) = y.peek().copied().filter(|d| d.is_ascii_digit()) {
                    n2.push(d);
                    y.next();
                }
                let (t1, t2) = (n1.trim_start_matches('0'), n2.trim_start_matches('0'));
                let o = t1.len().cmp(&t2.len()).then_with(|| t1.cmp(t2));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Default listing order: folders first, then natural name order.
pub fn sort_entries(v: &mut [FileEntry]) {
    v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural_cmp(&a.name, &b.name)));
}

/// Folders skipped by search: app-private data nobody browses, and huge.
pub fn search_skips(path: &str) -> bool {
    let p = path.trim_end_matches('/');
    p.ends_with("/Android/data") || p.ends_with("/Android/obb") || p.ends_with("/.thumbnails")
}

/// Join a remote directory and a name with exactly one slash.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Normalise a remote path: collapse `//`, resolve `.`/`..`, no trailing slash.
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            x => parts.push(x),
        }
    }
    format!("/{}", parts.join("/"))
}

pub fn parent(path: &str) -> String {
    let n = normalize(path);
    match n.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => n[..i].to_string(),
    }
}

pub fn basename(path: &str) -> String {
    normalize(path).rsplit('/').next().unwrap_or("").to_string()
}

/// The name a phone file gets on this computer. Windows can't store some names
/// Android allows, and there `:` and `\\` would even write somewhere else, so those
/// characters become their full-width look-alikes. Other systems keep the name.
pub fn local_name(name: &str) -> String {
    if cfg!(windows) {
        windows_name(name)
    } else {
        name.to_string()
    }
}

/// `local_name` for a `/`-separated path below a folder.
pub fn local_rel(rel: &str) -> std::path::PathBuf {
    rel.split('/').filter(|s| !s.is_empty()).map(local_name).collect()
}

/// A name Windows can store: the same for ordinary names, different for different names.
pub fn windows_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => char::from_u32(c as u32 + 0xFEE0).unwrap_or('_'),
            c if (c as u32) < 0x20 => char::from_u32(c as u32 + 0x2400).unwrap_or('_'),
            c => c,
        })
        .collect();
    // Windows drops dots and spaces at the end of a name ("..", "a." and "a " included).
    if let Some(last) = s.chars().last().filter(|c| matches!(c, '.' | ' ')) {
        s.pop();
        s.push(if last == '.' { '\u{FF0E}' } else { '\u{2420}' });
    }
    // Device names, with any extension: "con.txt" opens the console.
    let stem = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |p: &str| stem.strip_prefix(p).map(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit()).unwrap_or(false);
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT") {
        s.insert(0, '_');
    }
    s
}

/// Volume roots and the folders above them: never deleted, replaced or moved (C1).
pub fn is_protected_root(path: &str) -> bool {
    let n = normalize(path).to_lowercase();
    let segs: Vec<&str> = n.split('/').filter(|s| !s.is_empty()).collect();
    match segs.as_slice() {
        [] | ["sdcard"] | ["storage"] | ["mnt"] | ["data"] | ["storage", _] => true,
        ["storage", "emulated", _] | ["storage", "self", "primary"] => true,
        ["mnt", rest @ ..] => rest.len() <= 2,
        _ => false,
    }
}

/// True when `a` is `b` or a folder above it. Case is ignored: Android's shared
/// storage is case-insensitive, so `/x/Photos` and `/x/photos` are one folder.
pub fn is_same_or_ancestor(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a).to_lowercase(), normalize(b).to_lowercase());
    a == b || a == "/" || b.starts_with(&format!("{a}/"))
}

/// A rename that only changes letter case (`a.JPG` → `a.jpg`).
pub fn is_case_only(from: &str, to: &str) -> bool {
    let (f, t) = (normalize(from), normalize(to));
    f != t && f.to_lowercase() == t.to_lowercase()
}

/// Refuse a move, rename or copy that would touch a storage root, replace the
/// source or a folder above it, or put a folder inside itself (C1).
pub fn check_move(from: &str, to: &str) -> Result<()> {
    if is_protected_root(from) || is_protected_root(to) {
        return Err(CoreError::device("refusing to move, replace or copy onto a storage root"));
    }
    if is_case_only(from, to) {
        return Ok(());
    }
    if is_same_or_ancestor(to, from) {
        return Err(CoreError::device(format!("{to} is the item itself or a folder that contains it")));
    }
    if is_same_or_ancestor(from, to) {
        return Err(CoreError::device(format!("cannot put {from} inside itself")));
    }
    Ok(())
}

/// Where an upload is written before it replaces the target (C2).
pub fn part_name(path: &str) -> String {
    join(&parent(path), &format!(".{}.droiddeck-part", basename(path)))
}

/// A hidden name next to `path`, for case-only renames and swaps.
fn aside_name(path: &str) -> String {
    join(&parent(path), &format!(".{}.droiddeck-old-{}", basename(path), std::process::id()))
}

/// `name` itself when free, else `copy_name`.
pub fn copy_name_or_same(name: &str, exists: &dyn Fn(&str) -> bool) -> String {
    if exists(name) {
        copy_name(name, exists)
    } else {
        name.to_string()
    }
}

/// Pick a non-clashing name: "name (copy).ext", "name (copy 2).ext", …
pub fn copy_name(name: &str, exists: &dyn Fn(&str) -> bool) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let first = format!("{stem} (copy){ext}");
    if !exists(&first) {
        return first;
    }
    for n in 2..1000 {
        let c = format!("{stem} (copy {n}){ext}");
        if !exists(&c) {
            return c;
        }
    }
    format!("{stem} (copy {}){ext}", std::process::id())
}

pub struct RemoteFs<'a> {
    pub adb: &'a AdbClient,
    pub serial: &'a str,
}

impl<'a> RemoteFs<'a> {
    pub fn new(adb: &'a AdbClient, serial: &'a str) -> Self {
        Self { adb, serial }
    }

    pub fn list(&self, dir: &str) -> Result<Vec<FileEntry>> {
        let mut s = self.adb.sync(self.serial)?;
        // Listing a symlinked dir (e.g. /sdcard) needs the trailing slash.
        let path = if dir.ends_with('/') { dir.to_string() } else { format!("{dir}/") };
        let mut entries: Vec<FileEntry> = s.list(&path)?.iter().map(|st| FileEntry::from_stat(dir, st)).collect();
        s.quit();
        sort_entries(&mut entries);
        Ok(entries)
    }

    pub fn stat(&self, path: &str) -> Result<Option<FileEntry>> {
        let mut s = self.adb.sync(self.serial)?;
        let st = s.stat(path)?;
        s.quit();
        if !st.exists() {
            return Ok(None);
        }
        let mut st = st;
        st.name = basename(path);
        Ok(Some(FileEntry::from_stat(&parent(path), &st)))
    }

    pub fn exists(&self, path: &str) -> bool {
        self.stat(path).map(|s| s.is_some()).unwrap_or(false)
    }

    fn sh(&self, cmd: &str) -> Result<String> {
        self.adb.shell_ok(self.serial, cmd)
    }

    pub fn mkdir(&self, path: &str) -> Result<()> {
        self.sh(&format!("mkdir -p {}", shell_quote(path))).map(|_| ())
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        check_move(from, to)?;
        if is_case_only(from, to) {
            // Same file on a case-insensitive volume: go through a temporary name.
            let tmp = aside_name(from);
            let (f, t, m) = (shell_quote(from), shell_quote(to), shell_quote(&tmp));
            return self.sh(&format!("mv {f} {m} && {{ mv {m} {t} || {{ mv {m} {f}; exit 1; }}; }}")).map(|_| ());
        }
        if self.exists(to) {
            return Err(CoreError::device(format!("{to} already exists")));
        }
        self.sh(&format!("mv {} {}", shell_quote(from), shell_quote(to))).map(|_| ())
    }

    /// Move, replacing the destination (WebDAV MOVE with Overwrite: T, uploads).
    /// Never `rm -rf` first: a file replaces a file with one `mv -f`; anything
    /// else moves the old item aside and removes it only after the move worked.
    pub fn move_replace(&self, from: &str, to: &str) -> Result<()> {
        check_move(from, to)?;
        if is_case_only(from, to) {
            return self.rename(from, to);
        }
        let (f, t, a) = (shell_quote(from), shell_quote(to), shell_quote(&aside_name(to)));
        self.sh(&format!(
            "if [ ! -e {t} ]; then mv {f} {t}; \
             elif [ -f {t} ] && [ ! -d {f} ]; then mv -f {f} {t}; \
             else mv {t} {a} && {{ mv {f} {t} && rm -rf {a} || {{ mv {a} {t}; exit 1; }}; }}; fi"
        ))
        .map(|_| ())
    }

    /// Copy on the phone, keeping dates (`-p`, FT4).
    pub fn copy(&self, from: &str, to: &str) -> Result<()> {
        check_move(from, to)?;
        self.sh(&format!("cp -rp {} {}", shell_quote(from), shell_quote(to))).map(|_| ())
    }

    /// Remove an empty folder; fails on a folder with something in it (C12).
    pub fn rmdir(&self, path: &str) -> Result<()> {
        if is_protected_root(path) {
            return Err(CoreError::device("refusing to delete a storage root"));
        }
        self.sh(&format!("rmdir {}", shell_quote(&normalize(path)))).map(|_| ())
    }

    pub fn duplicate(&self, path: &str) -> Result<String> {
        let dir = parent(path);
        let name = basename(path);
        let target_name = copy_name(&name, &|n| self.exists(&join(&dir, n)));
        let target = join(&dir, &target_name);
        self.copy(path, &target)?;
        Ok(target)
    }

    pub fn delete(&self, path: &str) -> Result<()> {
        let n = normalize(path);
        // Guard rails: never delete volume roots.
        if is_protected_root(&n) {
            return Err(CoreError::device("refusing to delete a storage root"));
        }
        self.sh(&format!("rm -rf {}", shell_quote(&n))).map(|_| ())?;
        // Let MediaStore forget it.
        let _ = self.media_scan(&n);
        Ok(())
    }

    /// Ask MediaStore to (re)scan a path so Gallery etc. see changes.
    pub fn media_scan(&self, path: &str) -> Result<()> {
        let uri = format!("file://{path}");
        self.sh(&format!(
            "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d {} >/dev/null 2>&1; true",
            shell_quote(&uri)
        ))
        .map(|_| ())
    }

    /// Recursively walk a remote directory (files only, with their relative path).
    pub fn walk(&self, root: &str) -> Result<Vec<(String, FileEntry)>> {
        let mut out = Vec::new();
        let mut stack = vec![(root.to_string(), String::new())];
        while let Some((dir, rel)) = stack.pop() {
            for e in self.list(&dir)? {
                let r = if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) };
                if e.is_dir {
                    stack.push((e.path.clone(), r.clone()));
                    out.push((r, e));
                } else {
                    out.push((r, e));
                }
            }
        }
        Ok(out)
    }
}

/// Progress callback: (bytes done, total). Return false to cancel.
pub type Progress<'a> = &'a mut dyn FnMut(u64, Option<u64>) -> bool;

/// Abstract phone filesystem: implemented over adb (USB / wireless adb) and
/// over the companion link (Wi-Fi). Transfers, WebDAV and FUSE all use this.
pub trait PhoneFs: Send + Sync {
    fn id(&self) -> String;
    fn list(&self, dir: &str) -> Result<Vec<FileEntry>>;
    fn stat(&self, path: &str) -> Result<Option<FileEntry>>;
    fn read_to(&self, path: &str, w: &mut dyn std::io::Write, progress: Progress) -> Result<u64>;
    fn write_from(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64>;
    fn mkdir(&self, path: &str) -> Result<()>;
    /// Create many folders (with parents); adb does it in one shell call (FT5).
    fn mkdirs(&self, paths: &[String]) -> Result<()> {
        for p in paths {
            self.mkdir(p)?;
        }
        Ok(())
    }
    fn rename(&self, from: &str, to: &str) -> Result<()>;
    fn move_replace(&self, from: &str, to: &str) -> Result<()>;
    fn copy(&self, from: &str, to: &str) -> Result<()>;
    fn delete(&self, path: &str) -> Result<()>;
    /// Remove an empty folder; an error if it has anything in it (C12).
    fn rmdir(&self, path: &str) -> Result<()> {
        if is_protected_root(path) {
            return Err(CoreError::device("refusing to delete a storage root"));
        }
        if !self.list(path)?.is_empty() {
            return Err(CoreError::device(format!("{path}: Directory not empty")));
        }
        self.delete(path)
    }
    /// Write a file the caller knows is new: straight to its name, which is
    /// faster; a failed write removes what was written. `write_from` goes
    /// through a part file so an existing file is never left half-replaced.
    fn write_new_from(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        self.write_from(path, r, size, mtime, progress)
    }
    /// The next files `read_to` will be asked for, in order; adb requests them
    /// ahead so small files come back to back (FT5). Others ignore it.
    fn read_ahead(&self, _paths: &[String]) {}
    /// True when `write_new_deferred` really defers (adb).
    fn defers_writes(&self) -> bool {
        false
    }
    /// Like `write_new_from`, but the phone's confirmation may come later, from
    /// `flush_deferred`. Small new files then go back to back (FT5).
    fn write_new_deferred(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        self.write_new_from(path, r, size, mtime, progress)
    }
    /// Wait for the deferred writes: how many were confirmed, in order, and the
    /// error of the first one that failed (later ones count as not written).
    fn flush_deferred(&self) -> (usize, Option<CoreError>) {
        (0, None)
    }
    fn media_scan(&self, _path: &str) -> Result<()> {
        Ok(())
    }
    fn exists(&self, path: &str) -> bool {
        self.stat(path).map(|s| s.is_some()).unwrap_or(false)
    }
    fn duplicate(&self, path: &str) -> Result<String> {
        let dir = parent(path);
        let name = basename(path);
        let target_name = copy_name(&name, &|n| self.exists(&join(&dir, n)));
        let target = join(&dir, &target_name);
        self.copy(path, &target)?;
        Ok(target)
    }
    /// Files and folders under `root` whose name contains `query` (any case),
    /// at most `limit`. This default walks folder by folder; adb and the link
    /// override it with a search on the phone (FM2).
    fn search(&self, root: &str, query: &str, limit: usize, cancel: &dyn Fn() -> bool) -> Result<Vec<FileEntry>> {
        walk_search(self, root, query, limit, cancel)
    }

    /// A slower, complete search (adb: `find`); others use `search`.
    fn search_thorough(&self, root: &str, query: &str, limit: usize) -> Result<Vec<FileEntry>> {
        self.search(root, query, limit, &|| false)
    }

    /// Recursive walk returning (relative path, entry), dirs included.
    fn walk(&self, root: &str) -> Result<Vec<(String, FileEntry)>> {
        let mut out = Vec::new();
        let mut stack = vec![(root.to_string(), String::new())];
        while let Some((dir, rel)) = stack.pop() {
            for e in self.list(&dir)? {
                let r = if rel.is_empty() { e.name.clone() } else { format!("{rel}/{}", e.name) };
                if e.is_dir {
                    stack.push((e.path.clone(), r.clone()));
                }
                out.push((r, e));
            }
        }
        Ok(out)
    }
}

/// Search by walking folder by folder (MTP, older phone apps).
pub fn walk_search<F: PhoneFs + ?Sized>(fs: &F, root: &str, query: &str, limit: usize, cancel: &dyn Fn() -> bool) -> Result<Vec<FileEntry>> {
    let q = query.to_lowercase();
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::from([root.to_string()]);
    let start = std::time::Instant::now();
    while let Some(dir) = queue.pop_front() {
        if cancel() || out.len() >= limit || start.elapsed() > std::time::Duration::from_secs(60) {
            break;
        }
        let Ok(list) = fs.list(&dir) else { continue };
        for e in list {
            if e.is_dir && !search_skips(&e.path) {
                queue.push_back(e.path.clone());
            }
            if e.name.to_lowercase().contains(&q) {
                out.push(e);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// Parse `stat -c '%s|%Y|%F|%n'` lines from a search on the phone.
pub fn parse_search_lines(out: &str) -> Vec<FileEntry> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.splitn(4, '|');
            let size = it.next()?.trim().parse().ok()?;
            let mtime = it.next()?.trim().parse().ok()?;
            let kind = it.next()?;
            let path = it.next()?.trim_end_matches('\r').to_string();
            let is_dir = kind == "directory";
            Some(FileEntry { name: basename(&path), path, is_dir, is_symlink: kind == "symbolic link", size: if is_dir { 0 } else { size }, mtime, mode: if is_dir { 0o040755 } else { 0o100644 } })
        })
        .collect()
}

/// Parse `content query` rows (`_data`, `_size`, `date_modified`, `format`).
/// Paths may contain ", ", so the fixed fields are taken from the end.
pub fn parse_mediastore_lines(out: &str) -> Vec<FileEntry> {
    out.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("Row: ")?;
            let rest = &rest[rest.find(' ')? + 1..];
            let rest = rest.strip_prefix("_data=")?;
            let (rest, format) = rest.rsplit_once(", format=")?;
            let (rest, mtime) = rest.rsplit_once(", date_modified=")?;
            let (path, size) = rest.rsplit_once(", _size=")?;
            let is_dir = format.trim() == "12289";
            Some(FileEntry {
                name: basename(path),
                path: path.to_string(),
                is_dir,
                is_symlink: false,
                size: if is_dir { 0 } else { size.trim().parse().unwrap_or(0) },
                mtime: mtime.trim().parse().unwrap_or(0),
                mode: if is_dir { 0o040755 } else { 0o100644 },
            })
        })
        .collect()
}

/// `PhoneFs` over the adb sync protocol.
pub struct AdbFs {
    pub adb: AdbClient,
    pub serial: String,
    /// Open sync sessions kept for the next file of the same job (FT5).
    pool: std::sync::Mutex<Vec<(crate::adb::SyncSession, std::time::Instant)>>,
    /// The session with sent-but-unconfirmed files, and their paths.
    deferred: std::sync::Mutex<Option<(crate::adb::SyncSession, Vec<String>)>>,
    /// The session with requested-but-unread files (`read_ahead`), in order.
    ahead: std::sync::Mutex<Option<(crate::adb::SyncSession, std::collections::VecDeque<String>)>>,
}

impl AdbFs {
    pub fn new(adb: AdbClient, serial: &str) -> Self {
        Self { adb, serial: serial.to_string(), pool: Default::default(), deferred: Default::default(), ahead: Default::default() }
    }
    fn r(&self) -> RemoteFs<'_> {
        RemoteFs::new(&self.adb, &self.serial)
    }

    /// Run `f` on a sync session: a recently used one if there is one, else a
    /// new one. The session goes back to the pool only if `f` succeeded.
    fn with_sync<T>(&self, f: impl FnOnce(&mut crate::adb::SyncSession) -> Result<T>) -> Result<T> {
        let reuse = {
            let mut pool = self.pool.lock().unwrap();
            pool.retain(|(_, at)| at.elapsed() < std::time::Duration::from_secs(5));
            pool.pop().map(|(s, _)| s)
        };
        let mut s = match reuse {
            Some(s) => s,
            None => self.adb.sync(&self.serial)?,
        };
        let r = f(&mut s)?;
        let mut pool = self.pool.lock().unwrap();
        if pool.len() < 4 {
            pool.push((s, std::time::Instant::now()));
        }
        Ok(r)
    }

    fn push(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        let n = self.with_sync(|s| s.push_from(r, path, 0o100644, mtime.max(0) as u32, size, progress))?;
        if let Some(size) = size {
            if n != size {
                return Err(CoreError::device(format!("{path}: wrote {n} of {size} bytes")));
            }
        }
        Ok(n)
    }
}

impl PhoneFs for AdbFs {
    /// Search through Android's media index (MediaStore): a few seconds even
    /// on a full phone. Files in folders with `.nomedia` aren't indexed; the
    /// UI offers `search_thorough` for those (FM2).
    fn search(&self, root: &str, query: &str, limit: usize, _cancel: &dyn Fn() -> bool) -> Result<Vec<FileEntry>> {
        let like = |s: &str| s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_").replace('\'', "''");
        let root = root.trim_end_matches('/');
        let sql = format!("_display_name LIKE '%{}%' ESCAPE '\\' AND _data LIKE '{}/%' ESCAPE '\\'", like(query), like(root));
        let cmd = format!("content query --uri content://media/external/file --projection _data:_size:date_modified:format --where {}", shell_quote(&sql));
        let out = self.adb.shell_ok(&self.serial, &cmd)?;
        let mut v = parse_mediastore_lines(&out);
        v.retain(|e| !search_skips(&parent(&e.path)) && !e.path.contains("/Android/data/") && !e.path.contains("/Android/obb/"));
        v.truncate(limit);
        Ok(v)
    }

    /// Walk the folders with `find` on the phone: finds everything, but takes
    /// about a minute on a full phone.
    fn search_thorough(&self, root: &str, query: &str, limit: usize) -> Result<Vec<FileEntry>> {
        let pattern = format!("*{}*", query.replace(['*', '?', '[', ']', '\\'], ""));
        let cmd = format!(
            "find {} \\( -path '*/Android/data' -o -path '*/Android/obb' -o -name .thumbnails \\) -prune -o -iname {} -exec stat -c '%s|%Y|%F|%n' {{}} + 2>/dev/null | head -n {}",
            shell_quote(root.trim_end_matches('/')),
            shell_quote(&pattern),
            limit
        );
        let out = self.adb.shell(&self.serial, &cmd)?;
        Ok(parse_search_lines(&String::from_utf8_lossy(&out.stdout)))
    }
    fn id(&self) -> String {
        self.serial.clone()
    }
    fn list(&self, dir: &str) -> Result<Vec<FileEntry>> {
        // Listing a symlinked dir (e.g. /sdcard) needs the trailing slash.
        let path = if dir.ends_with('/') { dir.to_string() } else { format!("{dir}/") };
        let mut entries: Vec<FileEntry> = self.with_sync(|s| s.list(&path))?.iter().map(|st| FileEntry::from_stat(dir, st)).collect();
        sort_entries(&mut entries);
        Ok(entries)
    }
    fn stat(&self, path: &str) -> Result<Option<FileEntry>> {
        let mut st = self.with_sync(|s| s.stat(path))?;
        if !st.exists() {
            return Ok(None);
        }
        st.name = basename(path);
        Ok(Some(FileEntry::from_stat(&parent(path), &st)))
    }
    fn read_ahead(&self, paths: &[String]) {
        let mut g = self.ahead.lock().unwrap();
        if g.is_none() {
            match self.adb.sync(&self.serial) {
                Ok(s) => *g = Some((s, Default::default())),
                Err(_) => return,
            }
        }
        let (s, q) = g.as_mut().unwrap();
        for p in paths {
            if q.contains(p) {
                continue;
            }
            if s.request_recv(p).is_err() {
                *g = None;
                return;
            }
            q.push_back(p.clone());
        }
    }
    fn read_to(&self, path: &str, w: &mut dyn std::io::Write, progress: Progress) -> Result<u64> {
        {
            let mut g = self.ahead.lock().unwrap();
            if let Some((s, q)) = g.as_mut() {
                if q.front().map(String::as_str) == Some(path) {
                    q.pop_front();
                    let r = s.read_recv(w, None, progress);
                    if r.is_err() {
                        // The answers after this one can't be trusted any more.
                        *g = None;
                    }
                    return r;
                }
                // Asked for something else: drop the read-ahead session.
                *g = None;
            }
        }
        self.with_sync(|s| {
            let total = s.stat(path).ok().filter(|s| s.exists()).map(|s| s.size);
            let n = s.pull_to(path, w, total, progress)?;
            if let Some(t) = total {
                if n < t {
                    return Err(CoreError::device(format!("{path}: read {n} of {t} bytes")));
                }
            }
            Ok(n)
        })
    }
    /// Upload to a part file next to the target, check the byte count, then
    /// `mv -f` over the target; the part file goes on any error (C2).
    fn write_from(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        let part = part_name(path);
        match self.push(&part, r, size, mtime, progress) {
            Ok(n) => {
                let r = self.r().sh(&format!("mv -f {} {}", shell_quote(&part), shell_quote(path)));
                if let Err(e) = r {
                    let _ = self.r().sh(&format!("rm -f {}", shell_quote(&part)));
                    return Err(e);
                }
                Ok(n)
            }
            Err(e) => {
                let _ = self.r().sh(&format!("rm -f {}", shell_quote(&part)));
                Err(e)
            }
        }
    }
    fn write_new_from(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        self.push(path, r, size, mtime, progress).inspect_err(|_| {
            let _ = self.r().sh(&format!("rm -f {}", shell_quote(path)));
        })
    }
    fn rmdir(&self, path: &str) -> Result<()> {
        self.r().rmdir(path)
    }
    fn defers_writes(&self) -> bool {
        true
    }
    fn write_new_deferred(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        let mut slot = self.deferred.lock().unwrap();
        if slot.is_none() {
            *slot = Some((self.adb.sync(&self.serial)?, Vec::new()));
        }
        let (s, pending) = slot.as_mut().unwrap();
        match s.send_no_ack(r, path, 0o100644, mtime.max(0) as u32, size, progress) {
            Ok(n) => {
                pending.push(path.to_string());
                if let Some(size) = size {
                    if n != size {
                        // The phone has a short file; flush_deferred reports it.
                        pending.push(format!("\0short:{path}:{n}:{size}"));
                    }
                }
                Ok(n)
            }
            Err(e) => {
                // The session is unusable; earlier sends are unconfirmed too.
                let (_, before) = slot.take().unwrap();
                drop(slot);
                for p in before {
                    let _ = self.r().sh(&format!("rm -f {}", shell_quote(&p)));
                }
                let _ = self.r().sh(&format!("rm -f {}", shell_quote(path)));
                Err(e)
            }
        }
    }
    fn flush_deferred(&self) -> (usize, Option<CoreError>) {
        let Some((mut s, pending)) = self.deferred.lock().unwrap().take() else { return (0, None) };
        let mut ok = 0;
        let mut i = 0;
        while i < pending.len() {
            let path = &pending[i];
            if let Err(e) = s.read_ack() {
                // This and every later file are not written: remove what may be there.
                for p in pending[i..].iter().filter(|p| !p.starts_with('\0')) {
                    let _ = self.r().sh(&format!("rm -f {}", shell_quote(p)));
                }
                return (ok, Some(e));
            }
            if let Some(short) = pending.get(i + 1).filter(|p| p.starts_with("\0short:")) {
                let _ = self.r().sh(&format!("rm -f {}", shell_quote(path)));
                for p in pending[i + 2..].iter().filter(|p| !p.starts_with('\0')) {
                    let _ = s.read_ack();
                    let _ = self.r().sh(&format!("rm -f {}", shell_quote(p)));
                }
                return (ok, Some(CoreError::device(format!("short write {}", &short[7..]))));
            }
            ok += 1;
            i += 1;
        }
        let mut pool = self.pool.lock().unwrap();
        if pool.len() < 4 {
            pool.push((s, std::time::Instant::now()));
        }
        (ok, None)
    }
    fn mkdirs(&self, paths: &[String]) -> Result<()> {
        // Batches of about 64 KB of arguments.
        let mut cmd = String::new();
        for p in paths {
            if cmd.len() > 64 * 1024 {
                self.r().sh(&cmd)?;
                cmd.clear();
            }
            if cmd.is_empty() {
                cmd.push_str("mkdir -p");
            }
            cmd.push(' ');
            cmd.push_str(&shell_quote(p));
        }
        if !cmd.is_empty() {
            self.r().sh(&cmd)?;
        }
        Ok(())
    }
    fn mkdir(&self, path: &str) -> Result<()> {
        self.r().mkdir(path)
    }
    fn rename(&self, from: &str, to: &str) -> Result<()> {
        self.r().rename(from, to)
    }
    fn move_replace(&self, from: &str, to: &str) -> Result<()> {
        self.r().move_replace(from, to)
    }
    fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.r().copy(from, to)
    }
    fn delete(&self, path: &str) -> Result<()> {
        self.r().delete(path)
    }
    fn media_scan(&self, path: &str) -> Result<()> {
        self.r().media_scan(path)
    }
}


/// In-memory `PhoneFs` used by tests and the CLI's demo mode.
#[derive(Default)]
pub struct MemFs {
    pub files: std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    pub dirs: std::sync::Mutex<std::collections::BTreeSet<String>>,
}

impl MemFs {
    fn entry(&self, path: &str) -> Option<FileEntry> {
        if let Some(v) = self.files.lock().unwrap().get(path) {
            return Some(FileEntry { name: basename(path), path: path.into(), is_dir: false, is_symlink: false, size: v.len() as u64, mtime: 1_700_000_000, mode: 0o100644 });
        }
        if self.dirs.lock().unwrap().contains(path) {
            return Some(FileEntry { name: basename(path), path: path.into(), is_dir: true, is_symlink: false, size: 0, mtime: 1_700_000_000, mode: 0o040755 });
        }
        None
    }
}

impl PhoneFs for MemFs {
    fn id(&self) -> String {
        "mem".into()
    }
    fn list(&self, dir: &str) -> Result<Vec<FileEntry>> {
        let dir = normalize(dir);
        if !self.dirs.lock().unwrap().contains(&dir) {
            return Err(CoreError::device(format!("{dir}: No such file or directory")));
        }
        let prefix = if dir == "/" { "/".to_string() } else { format!("{dir}/") };
        let mut names: Vec<String> = Vec::new();
        for k in self.files.lock().unwrap().keys().chain(self.dirs.lock().unwrap().iter()) {
            if let Some(rest) = k.strip_prefix(&prefix) {
                if !rest.is_empty() && !rest.contains('/') {
                    names.push(k.clone());
                }
            }
        }
        Ok(names.iter().filter_map(|p| self.entry(p)).collect())
    }
    fn stat(&self, path: &str) -> Result<Option<FileEntry>> {
        Ok(self.entry(&normalize(path)))
    }
    fn read_to(&self, path: &str, w: &mut dyn std::io::Write, p: Progress) -> Result<u64> {
        let d = self.files.lock().unwrap().get(&normalize(path)).cloned().ok_or_else(|| CoreError::device("No such file or directory"))?;
        w.write_all(&d)?;
        p(d.len() as u64, Some(d.len() as u64));
        Ok(d.len() as u64)
    }
    fn write_from(&self, path: &str, r: &mut dyn std::io::Read, _s: Option<u64>, _m: i64, p: Progress) -> Result<u64> {
        let mut v = Vec::new();
        r.read_to_end(&mut v)?;
        let n = v.len() as u64;
        if !p(n, Some(n)) {
            return Err(CoreError::Cancelled);
        }
        self.files.lock().unwrap().insert(normalize(path), v);
        Ok(n)
    }
    fn mkdir(&self, path: &str) -> Result<()> {
        let mut cur = String::new();
        for part in normalize(path).split('/').filter(|s| !s.is_empty()) {
            cur.push('/');
            cur.push_str(part);
            self.dirs.lock().unwrap().insert(cur.clone());
        }
        Ok(())
    }
    fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (normalize(from), normalize(to));
        let mut files = self.files.lock().unwrap();
        let mut dirs = self.dirs.lock().unwrap();
        let fk: Vec<String> = files.keys().filter(|k| **k == from || k.starts_with(&format!("{from}/"))).cloned().collect();
        for k in fk {
            let v = files.remove(&k).unwrap();
            files.insert(format!("{to}{}", &k[from.len()..]), v);
        }
        let dk: Vec<String> = dirs.iter().filter(|k| **k == from || k.starts_with(&format!("{from}/"))).cloned().collect();
        for k in dk {
            dirs.remove(&k);
            dirs.insert(format!("{to}{}", &k[from.len()..]));
        }
        Ok(())
    }
    fn move_replace(&self, from: &str, to: &str) -> Result<()> {
        check_move(from, to)?;
        self.delete(to)?;
        self.rename(from, to)
    }
    fn copy(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (normalize(from), normalize(to));
        let mut files = self.files.lock().unwrap();
        let fk: Vec<(String, Vec<u8>)> = files.iter().filter(|(k, _)| **k == from || k.starts_with(&format!("{from}/"))).map(|(k, v)| (k.clone(), v.clone())).collect();
        for (k, v) in fk {
            files.insert(format!("{to}{}", &k[from.len()..]), v);
        }
        let mut dirs = self.dirs.lock().unwrap();
        let dk: Vec<String> = dirs.iter().filter(|k| **k == from || k.starts_with(&format!("{from}/"))).cloned().collect();
        for k in dk {
            dirs.insert(format!("{to}{}", &k[from.len()..]));
        }
        Ok(())
    }
    fn delete(&self, path: &str) -> Result<()> {
        let p = normalize(path);
        if is_protected_root(&p) {
            return Err(CoreError::device("refusing to delete a storage root"));
        }
        self.files.lock().unwrap().retain(|k, _| *k != p && !k.starts_with(&format!("{p}/")));
        self.dirs.lock().unwrap().retain(|k| *k != p && !k.starts_with(&format!("{p}/")));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_guards() {
        for root in ["/", "/sdcard", "/storage", "/storage/emulated", "/storage/emulated/0", "/storage/1234-ABCD", "/storage/self/primary", "/sdcard/"] {
            assert!(is_protected_root(root), "{root}");
        }
        assert!(!is_protected_root("/sdcard/DCIM") && !is_protected_root("/storage/emulated/0/Download"));
        // Onto a root, onto itself, onto its parent, into itself.
        assert!(check_move("/sdcard/a", "/storage/emulated/0").is_err());
        assert!(check_move("/sdcard/a", "/sdcard/a").is_err());
        assert!(check_move("/sdcard/a/b", "/sdcard/a").is_err());
        assert!(check_move("/sdcard/a", "/sdcard/a/b").is_err());
        assert!(check_move("/sdcard/A", "/sdcard/a/x").is_err());
        // A case-only rename is fine; so is a sibling.
        assert!(check_move("/sdcard/a.JPG", "/sdcard/a.jpg").is_ok());
        assert!(check_move("/sdcard/a", "/sdcard/ab").is_ok());
        let m = MemFs::default();
        m.mkdir("/sdcard/a/b").unwrap();
        assert!(m.move_replace("/sdcard/a/b", "/sdcard/a").is_err());
        assert!(m.exists("/sdcard/a/b"));
        assert!(m.delete("/sdcard").is_err());
        // rmdir refuses a folder with something in it.
        assert!(m.rmdir("/sdcard/a").is_err());
        m.rmdir("/sdcard/a/b").unwrap();
        assert_eq!(part_name("/sdcard/x/r.pdf"), "/sdcard/x/.r.pdf.droiddeck-part");
    }

    #[test]
    fn path_helpers() {
        assert_eq!(normalize("/sdcard//DCIM/./Camera/../x/"), "/sdcard/DCIM/x");
        assert_eq!(parent("/sdcard/DCIM"), "/sdcard");
        assert_eq!(parent("/sdcard"), "/");
        assert_eq!(basename("/sdcard/DCIM/a.jpg"), "a.jpg");
        // Names Windows can't store.
        assert_eq!(windows_name("IMG 1 (copy).tar.gz"), "IMG 1 (copy).tar.gz");
        assert_eq!(windows_name(".nomedia"), ".nomedia");
        assert_eq!(windows_name("a:b?.txt"), "a\u{FF1A}b\u{FF1F}.txt");
        assert_eq!(windows_name("..\\..\\x.exe"), "..\u{FF3C}..\u{FF3C}x.exe");
        assert_eq!(windows_name(".."), ".\u{FF0E}");
        assert_eq!(windows_name("end. "), "end.\u{2420}");
        assert_eq!(windows_name("con.txt"), "_con.txt");
        assert_eq!(windows_name("COM7"), "_COM7");
        assert_eq!(windows_name("company.txt"), "company.txt");
        #[cfg(not(windows))]
        assert_eq!(local_rel("a:b/c?"), std::path::PathBuf::from("a:b/c?"));
        #[cfg(windows)]
        assert_eq!(local_rel("a:b/c?"), std::path::PathBuf::from("a\u{FF1A}b\\c\u{FF1F}"));
        assert_eq!(join("/a/", "b"), "/a/b");
        assert_eq!(join("/a", "b"), "/a/b");
    }

    #[test]
    fn copy_names() {
        let taken = ["a (copy).txt", "a (copy 2).txt"];
        assert_eq!(copy_name("a.txt", &|n| taken.contains(&n)), "a (copy 3).txt");
        assert_eq!(copy_name("dir", &|_| false), "dir (copy)");
        assert_eq!(copy_name(".hidden", &|_| false), ".hidden (copy)");
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["IMG_10.jpg", "img_2.jpg", "IMG_1.jpg", "b", "A", "file007", "file7a"];
        v.sort_by(|a, b| super::natural_cmp(a, b));
        assert_eq!(v, vec!["A", "b", "file007", "file7a", "IMG_1.jpg", "img_2.jpg", "IMG_10.jpg"]);
    }

    #[test]
    fn search_lines() {
        let v = super::parse_search_lines("1234|1700000000|regular file|/sdcard/DCIM/Invoice 1.pdf\n0|1700000001|directory|/sdcard/Invoices\ngarbage\n");
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].name, "Invoice 1.pdf");
        assert_eq!(v[0].size, 1234);
        assert!(v[1].is_dir);
        assert!(super::search_skips("/storage/emulated/0/Android/data"));
        let m = super::parse_mediastore_lines("Row: 0 _data=/storage/emulated/0/DCIM/Screenshots, _size=NULL, date_modified=1758187891, format=12289\nRow: 1 _data=/sdcard/Docs/A, B invoice.pdf, _size=104444, date_modified=NULL, format=12288\nNo result found.\n");
        assert_eq!(m.len(), 2);
        assert!(m[0].is_dir && m[0].name == "Screenshots");
        assert_eq!(m[1].name, "A, B invoice.pdf");
        assert_eq!(m[1].size, 104444);
        assert_eq!(m[1].mtime, 0);
    }
}
