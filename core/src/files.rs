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
        if self.exists(to) {
            return Err(CoreError::device(format!("{to} already exists")));
        }
        self.sh(&format!("mv {} {}", shell_quote(from), shell_quote(to))).map(|_| ())
    }

    /// Move, replacing the destination (used by WebDAV MOVE with Overwrite: T).
    pub fn move_replace(&self, from: &str, to: &str) -> Result<()> {
        self.sh(&format!("rm -rf {1} && mv {0} {1}", shell_quote(from), shell_quote(to))).map(|_| ())
    }

    pub fn copy(&self, from: &str, to: &str) -> Result<()> {
        self.sh(&format!("cp -r {} {}", shell_quote(from), shell_quote(to))).map(|_| ())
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
        if n == "/" || n == "/sdcard" || n == "/storage" || n == "/storage/emulated" || n == "/storage/emulated/0" {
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
    fn rename(&self, from: &str, to: &str) -> Result<()>;
    fn move_replace(&self, from: &str, to: &str) -> Result<()>;
    fn copy(&self, from: &str, to: &str) -> Result<()>;
    fn delete(&self, path: &str) -> Result<()>;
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
#[derive(Debug, Clone)]
pub struct AdbFs {
    pub adb: AdbClient,
    pub serial: String,
}

impl AdbFs {
    pub fn new(adb: AdbClient, serial: &str) -> Self {
        Self { adb, serial: serial.to_string() }
    }
    fn r(&self) -> RemoteFs<'_> {
        RemoteFs::new(&self.adb, &self.serial)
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
        self.r().list(dir)
    }
    fn stat(&self, path: &str) -> Result<Option<FileEntry>> {
        self.r().stat(path)
    }
    fn read_to(&self, path: &str, w: &mut dyn std::io::Write, progress: Progress) -> Result<u64> {
        let mut s = self.adb.sync(&self.serial)?;
        let total = s.stat(path).ok().filter(|s| s.exists()).map(|s| s.size);
        let n = s.pull_to(path, w, total, progress)?;
        s.quit();
        Ok(n)
    }
    fn write_from(&self, path: &str, r: &mut dyn std::io::Read, size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        let mut s = self.adb.sync(&self.serial)?;
        let n = s.push_from(r, path, 0o100644, mtime.max(0) as u32, size, progress)?;
        s.quit();
        Ok(n)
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
        self.files.lock().unwrap().retain(|k, _| *k != p && !k.starts_with(&format!("{p}/")));
        self.dirs.lock().unwrap().retain(|k| *k != p && !k.starts_with(&format!("{p}/")));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_helpers() {
        assert_eq!(normalize("/sdcard//DCIM/./Camera/../x/"), "/sdcard/DCIM/x");
        assert_eq!(parent("/sdcard/DCIM"), "/sdcard");
        assert_eq!(parent("/sdcard"), "/");
        assert_eq!(basename("/sdcard/DCIM/a.jpg"), "a.jpg");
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
