//! Folder sync and auto-import. `plan()` compares a desktop folder with a phone
//! folder and returns actions; deletions are only proposed (never applied)
//! unless the user approves them in the review step.

use crate::error::Result;
use crate::files::{join, PhoneFs};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
pub enum SyncDirection {
    /// Phone → desktop only (auto-import). Never deletes anything.
    PhoneToDesktop,
    /// Desktop → phone only.
    DesktopToPhone,
    /// Both ways; deletions detected from the last snapshot.
    TwoWay,
}

impl SyncDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PhoneToDesktop => "phone_to_desktop",
            Self::DesktopToPhone => "desktop_to_phone",
            Self::TwoWay => "two_way",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "desktop_to_phone" => Self::DesktopToPhone,
            "two_way" => Self::TwoWay,
            _ => Self::PhoneToDesktop,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncActionKind {
    CopyToPhone,
    CopyToDesktop,
    DeleteOnPhone,
    DeleteOnDesktop,
    /// Both sides changed since the last sync: keep both (desktop copy renamed).
    Conflict,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SyncAction {
    pub kind: SyncActionKind,
    /// Path relative to the synced folders, `/`-separated.
    pub rel_path: String,
    pub size: u64,
    /// Deletes and conflicts need explicit approval.
    pub needs_review: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    pub size: u64,
    pub mtime: i64,
    /// In a snapshot: the desktop copy's mtime when it differs from the phone's
    /// (`mtime` is the phone's). Older snapshots don't have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lmtime: Option<i64>,
}

impl FileState {
    pub fn new(size: u64, mtime: i64) -> Self {
        Self { size, mtime, lmtime: None }
    }
    /// The desktop side of a snapshot entry.
    fn local(&self) -> Self {
        Self::new(self.size, self.lmtime.unwrap_or(self.mtime))
    }
}

pub type Snapshot = BTreeMap<String, FileState>;

/// Two mtimes count as equal within 2 s (FAT/exFAT SD cards round to 2 s).
fn same(a: &FileState, b: &FileState) -> bool {
    a.size == b.size && (a.mtime - b.mtime).abs() <= 2
}

/// Pure planning function so it can be tested without a phone.
pub fn plan_actions(dir: SyncDirection, local: &Snapshot, remote: &Snapshot, last: &Snapshot) -> Vec<SyncAction> {
    let mut out = Vec::new();
    let all: BTreeSet<&String> = local.keys().chain(remote.keys()).chain(last.keys()).collect();
    for rel in all {
        let l = local.get(rel);
        let r = remote.get(rel);
        let p = last.get(rel);
        let pl = p.map(|p| p.local());
        let act = |kind, size, review| SyncAction { kind, rel_path: rel.clone(), size, needs_review: review };
        match dir {
            SyncDirection::PhoneToDesktop => {
                if let Some(r) = r {
                    match (l, p) {
                        (None, _) => out.push(act(SyncActionKind::CopyToDesktop, r.size, false)),
                        // C10: copy only when the phone side changed, so a desktop edit of
                        // an imported file isn't overwritten.
                        (Some(_), Some(p)) if same(r, p) => {}
                        (Some(l), Some(_)) if l.size != r.size => out.push(act(SyncActionKind::CopyToDesktop, r.size, false)),
                        (Some(l), None) if l.size != r.size => out.push(act(SyncActionKind::Conflict, r.size, true)),
                        _ => {}
                    }
                }
            }
            SyncDirection::DesktopToPhone => {
                if let Some(l) = l {
                    if r.map(|r| r.size != l.size || l.mtime > r.mtime + 2).unwrap_or(true) {
                        out.push(act(SyncActionKind::CopyToPhone, l.size, false));
                    }
                } else if r.is_some() && p.is_some() {
                    // Deleted on desktop since last sync.
                    out.push(act(SyncActionKind::DeleteOnPhone, 0, true));
                }
            }
            SyncDirection::TwoWay => match (l, r, p) {
                (Some(l), Some(r), _) if same(l, r) => {}
                (Some(l), Some(r), Some(p)) => {
                    let lc = !same(l, &p.local());
                    let rc = !same(r, p);
                    match (lc, rc) {
                        (false, false) => {}
                        (true, false) => out.push(act(SyncActionKind::CopyToPhone, l.size, false)),
                        (false, true) => out.push(act(SyncActionKind::CopyToDesktop, r.size, false)),
                        _ => out.push(act(SyncActionKind::Conflict, r.size, true)),
                    }
                }
                (Some(l), Some(r), None) => {
                    if l.mtime >= r.mtime {
                        out.push(act(SyncActionKind::Conflict, l.size, true))
                    } else {
                        out.push(act(SyncActionKind::Conflict, r.size, true))
                    }
                }
                (Some(l), None, None) => out.push(act(SyncActionKind::CopyToPhone, l.size, false)),
                (None, Some(r), None) => out.push(act(SyncActionKind::CopyToDesktop, r.size, false)),
                (Some(l), None, Some(_)) => {
                    if same(l, pl.as_ref().unwrap()) {
                        out.push(act(SyncActionKind::DeleteOnDesktop, 0, true))
                    } else {
                        out.push(act(SyncActionKind::CopyToPhone, l.size, false))
                    }
                }
                (None, Some(r), Some(p)) => {
                    if same(r, p) {
                        out.push(act(SyncActionKind::DeleteOnPhone, 0, true))
                    } else {
                        out.push(act(SyncActionKind::CopyToDesktop, r.size, false))
                    }
                }
                (None, None, _) => {}
            },
        }
    }
    out
}

fn skip_name(name: &str) -> bool {
    crate::transfers::is_junk(name) || name.ends_with(".droiddeck-part") || name == ".thumbnails" || name.starts_with(".pending-") || name.starts_with(".trashed-") || name == ".droiddeck-trash"
}

pub fn scan_local(root: &Path) -> Result<Snapshot> {
    let mut snap = Snapshot::new();
    if !root.exists() {
        return Ok(snap);
    }
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = stack.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if skip_name(&name) {
                continue;
            }
            let r = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let md = e.metadata()?;
            if md.is_dir() {
                stack.push((e.path(), r));
            } else {
                let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
                snap.insert(r, FileState::new(md.len(), mtime));
            }
        }
    }
    Ok(snap)
}

pub fn scan_remote(fs: &dyn PhoneFs, root: &str) -> Result<Snapshot> {
    let mut snap = Snapshot::new();
    if fs.stat(root)?.is_none() {
        return Ok(snap);
    }
    for (rel, e) in fs.walk(root)? {
        if e.is_dir || rel.split('/').any(skip_name) {
            continue;
        }
        // A name this computer can't store would come back under another name and
        // look like a new file on the next run, so such files stay on the phone.
        if rel.split('/').any(|s| crate::files::local_name(s) != s) {
            log::warn!("sync: {rel} has a name this computer can't store; skipped");
            continue;
        }
        snap.insert(rel, FileState::new(e.size, e.mtime));
    }
    Ok(snap)
}

pub fn snapshot_path(data_dir: &Path, pair_id: i64) -> PathBuf {
    data_dir.join("sync").join(format!("pair-{pair_id}.json"))
}

pub fn load_snapshot(p: &Path) -> Snapshot {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_snapshot(p: &Path, s: &Snapshot) -> Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(p, serde_json::to_vec(s).unwrap_or_default())?;
    Ok(())
}

/// Plan a sync for a configured pair.
pub fn plan(fs: &dyn PhoneFs, local_root: &Path, remote_root: &str, dir: SyncDirection, snapshot: &Path) -> Result<Vec<SyncAction>> {
    let mut last = load_snapshot(snapshot);
    // C10: a folder that was synced before and is now missing (an unplugged disk, an
    // ejected SD card) is an error, not "everything was deleted".
    if !last.is_empty() {
        if !local_root.is_dir() {
            return Err(crate::error::CoreError::device(format!("{} is missing; is the disk connected?", local_root.display())));
        }
        if fs.stat(remote_root)?.is_none() {
            return Err(crate::error::CoreError::device(format!("{remote_root} is missing on the phone")));
        }
    }
    let local = scan_local(local_root)?;
    let remote = scan_remote(fs, remote_root)?;
    let mut actions = plan_actions(dir, &local, &remote, &last);
    if dir == SyncDirection::TwoWay {
        // SY2: files on both sides with no history and the same size are compared
        // byte for byte; identical ones are recorded as in sync instead of conflicts.
        let mut budget: u64 = COMPARE_BUDGET;
        let mut matched = false;
        actions.retain(|a| {
            if a.kind != SyncActionKind::Conflict || last.contains_key(&a.rel_path) {
                return true;
            }
            let (Some(l), Some(r)) = (local.get(&a.rel_path), remote.get(&a.rel_path)) else { return true };
            if l.size != r.size || l.size > budget {
                return true;
            }
            budget -= l.size;
            if same_content(fs, &join(remote_root, &a.rel_path), &local_root.join(&a.rel_path)) {
                last.insert(a.rel_path.clone(), FileState { size: r.size, mtime: r.mtime, lmtime: Some(l.mtime) });
                matched = true;
                false
            } else {
                true
            }
        });
        if matched {
            save_snapshot(snapshot, &last)?;
        }
    }
    // C10: a pair that is already in sync records that, so a later delete is seen as one.
    if actions.is_empty() {
        let mut snap = Snapshot::new();
        for (k, l) in &local {
            if let Some(r) = remote.get(k) {
                if same(l, r) || last.contains_key(k) {
                    snap.insert(k.clone(), last.get(k).copied().unwrap_or(*r));
                }
            }
        }
        if snap != last {
            save_snapshot(snapshot, &snap)?;
        }
    }
    Ok(actions)
}

/// How many bytes one plan may read from the phone to compare files.
const COMPARE_BUDGET: u64 = 4 << 30;

/// Reads the phone file and compares it with the desktop file as it streams.
fn same_content(fs: &dyn PhoneFs, remote: &str, local: &Path) -> bool {
    struct Cmp {
        f: std::io::BufReader<std::fs::File>,
        buf: Vec<u8>,
    }
    impl std::io::Write for Cmp {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            use std::io::Read;
            self.buf.resize(data.len(), 0);
            self.f.read_exact(&mut self.buf)?;
            if self.buf != data {
                return Err(std::io::Error::other("files differ"));
            }
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let Ok(f) = std::fs::File::open(local) else { return false };
    let mut cmp = Cmp { f: std::io::BufReader::new(f), buf: Vec::new() };
    if fs.read_to(remote, &mut cmp, &mut |_, _| true).is_err() {
        return false;
    }
    use std::io::Read;
    let mut rest = [0u8; 1];
    matches!(cmp.f.read(&mut rest), Ok(0))
}

/// Download through a part file that is removed on failure (C10); keeps the phone's date.
fn pull_into(fs: &dyn PhoneFs, remote: &str, local: &Path) -> Result<()> {
    let part = crate::transfers::part_path(local);
    let r = (|| -> Result<()> {
        let mut f = std::fs::File::create(&part)?;
        fs.read_to(remote, &mut f, &mut |_, _| true)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = r {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, local)?;
    if let Ok(Some(e)) = fs.stat(remote) {
        if e.mtime > 0 {
            crate::transfers::set_mtime(local, e.mtime);
        }
    }
    Ok(())
}

/// Apply approved actions. Desktop-side deletes move files into
/// `.droiddeck-trash` inside the synced folder instead of removing them.
pub fn apply(fs: &dyn PhoneFs, local_root: &Path, remote_root: &str, actions: &[SyncAction], snapshot: &Path) -> Result<Vec<String>> {
    let mut errors = Vec::new();
    let mut failed = BTreeSet::new();
    let run_stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0).to_string();
    for a in actions {
        let lp = local_root.join(&a.rel_path);
        let rp = join(remote_root, &a.rel_path);
        let r: Result<()> = (|| {
            match a.kind {
                SyncActionKind::CopyToPhone => {
                    if let Some(parent) = Path::new(&rp).parent() {
                        fs.mkdir(&parent.to_string_lossy())?;
                    }
                    let mut f = std::fs::File::open(&lp)?;
                    let md = f.metadata()?;
                    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
                    fs.write_from(&rp, &mut f, Some(md.len()), mtime, &mut |_, _| true)?;
                    let _ = fs.media_scan(&rp);
                }
                SyncActionKind::CopyToDesktop => {
                    if let Some(parent) = lp.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    pull_into(fs, &rp, &lp)?;
                }
                SyncActionKind::DeleteOnPhone => fs.delete(&rp)?,
                SyncActionKind::DeleteOnDesktop => {
                    // C9: a time-stamped folder per run, so a second delete of the same path doesn't replace the first.
                    let trash = local_root.join(".droiddeck-trash").join(&run_stamp).join(&a.rel_path);
                    if let Some(parent) = trash.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::rename(&lp, &trash)?;
                }
                SyncActionKind::Conflict => {
                    // Keep both: the desktop version gets a "(desktop)" suffix, phone's version wins the name.
                    if lp.exists() {
                        let stem = lp.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                        let ext = lp.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                        // C10: never over an earlier conflict copy.
                        let mut renamed = lp.with_file_name(format!("{stem} (desktop conflict){ext}"));
                        let mut n = 2;
                        while renamed.exists() {
                            renamed = lp.with_file_name(format!("{stem} (desktop conflict {n}){ext}"));
                            n += 1;
                        }
                        std::fs::rename(&lp, &renamed)?;
                    }
                    pull_into(fs, &rp, &lp)?;
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            errors.push(format!("{}: {e}", a.rel_path));
            failed.insert(a.rel_path.as_str());
        }
    }
    // New snapshot = state after applying. A file counts as in sync when both
    // sides match, or when it was copied just now. A skipped conflict keeps its
    // old entry (or none), so it is offered again next time.
    let done: BTreeSet<&str> = actions.iter().map(|a| a.rel_path.as_str()).filter(|p| !failed.contains(p)).collect();
    let old = load_snapshot(snapshot);
    let local = scan_local(local_root)?;
    let remote = scan_remote(fs, remote_root)?;
    let mut snap = Snapshot::new();
    for (k, l) in &local {
        let Some(r) = remote.get(k) else { continue };
        if same(l, r) || (l.size == r.size && done.contains(k.as_str())) {
            snap.insert(k.clone(), FileState { size: r.size, mtime: r.mtime, lmtime: (l.mtime != r.mtime).then_some(l.mtime) });
        } else if let Some(p) = old.get(k) {
            snap.insert(k.clone(), *p);
        }
    }
    save_snapshot(snapshot, &snap)?;
    Ok(errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::MemFs;

    fn fs(entries: &[(&str, u64, i64)]) -> Snapshot {
        entries.iter().map(|(p, s, m)| (p.to_string(), FileState::new(*s, *m))).collect()
    }

    #[test]
    fn import_never_deletes() {
        let a = plan_actions(SyncDirection::PhoneToDesktop, &fs(&[("old.jpg", 1, 1)]), &fs(&[("new.jpg", 5, 5)]), &fs(&[]));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].kind, SyncActionKind::CopyToDesktop);
    }

    #[test]
    fn two_way_cases() {
        let last = fs(&[("same", 1, 1), ("ldel", 1, 1), ("rdel", 1, 1), ("lchg", 1, 1), ("both", 1, 1)]);
        let local = fs(&[("same", 1, 1), ("rdel", 1, 1), ("lchg", 2, 10), ("both", 3, 10), ("lnew", 1, 1)]);
        let remote = fs(&[("same", 1, 1), ("ldel", 1, 1), ("lchg", 1, 1), ("both", 4, 11), ("rnew", 1, 1)]);
        let a = plan_actions(SyncDirection::TwoWay, &local, &remote, &last);
        let get = |p: &str| a.iter().find(|x| x.rel_path == p).map(|x| x.kind);
        assert_eq!(get("same"), None);
        assert_eq!(get("ldel"), Some(SyncActionKind::DeleteOnPhone));
        assert_eq!(get("rdel"), Some(SyncActionKind::DeleteOnDesktop));
        assert_eq!(get("lchg"), Some(SyncActionKind::CopyToPhone));
        assert_eq!(get("both"), Some(SyncActionKind::Conflict));
        assert_eq!(get("lnew"), Some(SyncActionKind::CopyToPhone));
        assert_eq!(get("rnew"), Some(SyncActionKind::CopyToDesktop));
        assert!(a.iter().filter(|x| x.needs_review).count() == 3);
    }

    #[test]
    fn apply_end_to_end() {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("local");
        std::fs::create_dir_all(local.join("sub")).unwrap();
        std::fs::write(local.join("sub/a.txt"), b"aaa").unwrap();
        let mem = MemFs::default();
        mem.mkdir("/sdcard/Sync").unwrap();
        mem.write_from("/sdcard/Sync/b.txt", &mut &b"bb"[..], None, 0, &mut |_, _| true).unwrap();
        let snap = tmp.path().join("snap.json");
        let actions = plan(&mem, &local, "/sdcard/Sync", SyncDirection::TwoWay, &snap).unwrap();
        assert_eq!(actions.len(), 2);
        let errs = apply(&mem, &local, "/sdcard/Sync", &actions, &snap).unwrap();
        assert!(errs.is_empty(), "{errs:?}");
        assert!(mem.exists("/sdcard/Sync/sub/a.txt"));
        assert_eq!(std::fs::read(local.join("b.txt")).unwrap(), b"bb");
        // Second run: in sync (sizes equal; mtimes may differ on MemFs but sizes+snapshot agree)
        let again = plan(&mem, &local, "/sdcard/Sync", SyncDirection::PhoneToDesktop, &snap).unwrap();
        assert!(again.is_empty(), "{again:?}");
    }

    #[test]
    fn first_two_way_sync_of_matching_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("local");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::write(local.join("same.txt"), b"hello").unwrap();
        std::fs::write(local.join("diff.txt"), b"abcde").unwrap();
        let mem = MemFs::default();
        mem.mkdir("/sdcard/S").unwrap();
        // Different mtimes than the desktop copies (e.g. copied without dates).
        mem.write_from("/sdcard/S/same.txt", &mut &b"hello"[..], None, 1000, &mut |_, _| true).unwrap();
        mem.write_from("/sdcard/S/diff.txt", &mut &b"vwxyz"[..], None, 1000, &mut |_, _| true).unwrap();
        let snap = tmp.path().join("snap.json");
        let a = plan(&mem, &local, "/sdcard/S", SyncDirection::TwoWay, &snap).unwrap();
        assert_eq!(a.iter().map(|x| (x.rel_path.as_str(), x.kind)).collect::<Vec<_>>(), vec![("diff.txt", SyncActionKind::Conflict)]);
        // Skip the conflict: nothing is recorded for it, so it is offered again,
        // and the identical file is not uploaded.
        apply(&mem, &local, "/sdcard/S", &[], &snap).unwrap();
        let again = plan(&mem, &local, "/sdcard/S", SyncDirection::TwoWay, &snap).unwrap();
        assert_eq!(again.iter().map(|x| (x.rel_path.as_str(), x.kind)).collect::<Vec<_>>(), vec![("diff.txt", SyncActionKind::Conflict)]);
        // A later desktop edit is still seen as a desktop change.
        std::fs::write(local.join("same.txt"), b"hello, world").unwrap();
        let after = plan(&mem, &local, "/sdcard/S", SyncDirection::TwoWay, &snap).unwrap();
        assert!(after.iter().any(|x| x.rel_path == "same.txt" && x.kind == SyncActionKind::CopyToPhone), "{after:?}");
    }

    #[test]
    fn import_keeps_desktop_edits_and_missing_roots_fail() {
        // Phone unchanged since the snapshot, desktop edited: nothing to copy.
        let last = fs(&[("a.jpg", 10, 100)]);
        let a = plan_actions(SyncDirection::PhoneToDesktop, &fs(&[("a.jpg", 12, 200)]), &fs(&[("a.jpg", 10, 100)]), &last);
        assert!(a.is_empty(), "{a:?}");
        // Phone changed: copied.
        let a = plan_actions(SyncDirection::PhoneToDesktop, &fs(&[("a.jpg", 12, 200)]), &fs(&[("a.jpg", 11, 300)]), &last);
        assert_eq!(a[0].kind, SyncActionKind::CopyToDesktop);

        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().join("local");
        std::fs::create_dir_all(local.join(".droiddeck-trash/1")).unwrap();
        std::fs::write(local.join(".droiddeck-trash/1/old.txt"), b"x").unwrap();
        std::fs::write(local.join("a.txt"), b"a").unwrap();
        let mem = MemFs::default();
        mem.mkdir("/sdcard/S").unwrap();
        let snap = tmp.path().join("snap.json");
        let a = plan(&mem, &local, "/sdcard/S", SyncDirection::TwoWay, &snap).unwrap();
        assert_eq!(a.iter().map(|x| x.rel_path.as_str()).collect::<Vec<_>>(), vec!["a.txt"], "trash is not synced");
        apply(&mem, &local, "/sdcard/S", &a, &snap).unwrap();
        std::fs::remove_dir_all(&local).unwrap();
        assert!(plan(&mem, &local, "/sdcard/S", SyncDirection::TwoWay, &snap).is_err(), "missing root after a sync is an error");
    }
}
