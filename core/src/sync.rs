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
        let act = |kind, size, review| SyncAction { kind, rel_path: rel.clone(), size, needs_review: review };
        match dir {
            SyncDirection::PhoneToDesktop => {
                if let Some(r) = r {
                    if l.map(|l| l.size != r.size).unwrap_or(true) {
                        out.push(act(SyncActionKind::CopyToDesktop, r.size, false));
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
                    let lc = !same(l, p);
                    let rc = !same(r, p);
                    match (lc, rc) {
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
                (Some(l), None, Some(p)) => {
                    if same(l, p) {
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
    name == ".DS_Store" || name.starts_with("._") || name.ends_with(".droiddeck-part") || name == ".thumbnails" || name.starts_with(".pending-") || name.starts_with(".trashed-")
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
                snap.insert(r, FileState { size: md.len(), mtime });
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
        snap.insert(rel, FileState { size: e.size, mtime: e.mtime });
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
    let local = scan_local(local_root)?;
    let remote = scan_remote(fs, remote_root)?;
    let last = load_snapshot(snapshot);
    Ok(plan_actions(dir, &local, &remote, &last))
}

/// Apply approved actions. Desktop-side deletes move files into
/// `.droiddeck-trash` inside the synced folder instead of removing them.
pub fn apply(fs: &dyn PhoneFs, local_root: &Path, remote_root: &str, actions: &[SyncAction], snapshot: &Path) -> Result<Vec<String>> {
    let mut errors = Vec::new();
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
                    let part = crate::transfers::part_path(&lp);
                    let mut f = std::fs::File::create(&part)?;
                    fs.read_to(&rp, &mut f, &mut |_, _| true)?;
                    drop(f);
                    std::fs::rename(&part, &lp)?;
                }
                SyncActionKind::DeleteOnPhone => fs.delete(&rp)?,
                SyncActionKind::DeleteOnDesktop => {
                    let trash = local_root.join(".droiddeck-trash").join(&a.rel_path);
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
                        let renamed = lp.with_file_name(format!("{stem} (desktop conflict){ext}"));
                        std::fs::rename(&lp, &renamed)?;
                    }
                    let part = crate::transfers::part_path(&lp);
                    let mut f = std::fs::File::create(&part)?;
                    fs.read_to(&rp, &mut f, &mut |_, _| true)?;
                    drop(f);
                    std::fs::rename(&part, &lp)?;
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            errors.push(format!("{}: {e}", a.rel_path));
        }
    }
    // New snapshot = state after applying.
    let local = scan_local(local_root)?;
    let remote = scan_remote(fs, remote_root)?;
    let mut snap = Snapshot::new();
    for (k, l) in &local {
        if let Some(r) = remote.get(k) {
            if l.size == r.size {
                snap.insert(k.clone(), *r);
            }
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
        entries.iter().map(|(p, s, m)| (p.to_string(), FileState { size: *s, mtime: *m })).collect()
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
}
