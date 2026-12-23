//! Transfer queue: push/pull files and folders with progress, speed, cancel and retry.
//! Every finished job goes into the transfer log (SQLite).

use crate::db::{now, Db, TransferLogEntry};
use crate::error::{CoreError, Result};
use crate::files::{basename, copy_name, join, local_name, local_rel, parent, FileEntry, PhoneFs};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransferState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TransferDirection {
    /// desktop → phone
    Push,
    /// phone → desktop
    Pull,
}

/// What to do when the target already has an item with the same name (FT1, C13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConflictPolicy {
    /// Overwrite files (folders are merged).
    Replace,
    /// Leave the existing item alone and copy nothing for it.
    Skip,
    /// Copy under a new name: "name (copy).ext".
    KeepBoth,
    /// Skip files that are already there and the same (same size; for uploads
    /// also the same date), keep both for the rest. Imports and sync.
    SkipIdentical,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TransferInfo {
    pub id: u64,
    pub device: String,
    pub direction: TransferDirection,
    pub name: String,
    pub local_path: String,
    pub remote_path: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub bytes_per_sec: u64,
    pub files_total: u32,
    pub files_done: u32,
    /// Files left alone because of the conflict policy.
    pub files_skipped: u32,
    /// The file being copied now (folder jobs).
    pub current_file: String,
    /// Seconds left at the current speed; 0 when unknown.
    pub eta_secs: u64,
    pub state: TransferState,
    pub error: String,
}

/// Finds the phone's filesystem over its best route when a job starts, on
/// Retry and after a route drops (FT2).
pub type FsResolver = Arc<dyn Fn() -> Result<Arc<dyn PhoneFs>> + Send + Sync>;

#[derive(Clone)]
struct Job {
    info: TransferInfo,
    fs: Arc<dyn PhoneFs>,
    resolve: Option<FsResolver>,
    policy: ConflictPolicy,
    cancel: Arc<AtomicBool>,
    /// Files already copied (source paths), so Retry continues (FT3).
    done_files: Arc<Mutex<HashSet<String>>>,
}

pub type TransferCallback = Arc<dyn Fn(TransferInfo) + Send + Sync>;

struct Inner {
    queue: VecDeque<u64>,
    jobs: BTreeMap<u64, Job>,
    stopped: bool,
}

pub struct TransferManager {
    inner: Arc<(Mutex<Inner>, Condvar)>,
    next_id: AtomicU64,
    cb: TransferCallback,
    db: Arc<Db>,
}

/// Names never copied from a computer folder (FT10).
pub fn is_junk(name: &str) -> bool {
    name.starts_with("._")
        || matches!(name, ".DS_Store" | ".Spotlight-V100" | ".Trashes" | ".fseventsd" | ".TemporaryItems" | "Thumbs.db" | "desktop.ini" | "$RECYCLE.BIN")
}

/// How long to wait for another route after a copy fails (FT2).
const ROUTE_WAIT: Duration = Duration::from_secs(30);

impl TransferManager {
    pub fn new(db: Arc<Db>, cb: TransferCallback) -> Arc<Self> {
        let me = Arc::new(Self {
            inner: Arc::new((Mutex::new(Inner { queue: VecDeque::new(), jobs: BTreeMap::new(), stopped: false }), Condvar::new())),
            next_id: AtomicU64::new(1),
            cb,
            db,
        });
        // Two workers: big transfers don't block small ones completely.
        for i in 0..2 {
            let m = Arc::clone(&me);
            std::thread::Builder::new().name(format!("dd-xfer-{i}")).spawn(move || m.worker()).expect("spawn worker");
        }
        me
    }

    pub fn stop(&self) {
        let (m, cv) = &*self.inner;
        let mut g = m.lock().unwrap();
        g.stopped = true;
        for j in g.jobs.values() {
            j.cancel.store(true, Ordering::SeqCst);
        }
        cv.notify_all();
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue(&self, fs: Arc<dyn PhoneFs>, resolve: Option<FsResolver>, direction: TransferDirection, local: &str, remote: &str, policy: ConflictPolicy) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let name = match direction {
            TransferDirection::Push => Path::new(local).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            TransferDirection::Pull => basename(remote),
        };
        let info = TransferInfo {
            id,
            device: fs.id(),
            direction,
            name,
            local_path: local.to_string(),
            remote_path: remote.to_string(),
            total_bytes: 0,
            done_bytes: 0,
            bytes_per_sec: 0,
            files_total: 0,
            files_done: 0,
            files_skipped: 0,
            current_file: String::new(),
            eta_secs: 0,
            state: TransferState::Queued,
            error: String::new(),
        };
        let job = Job { info: info.clone(), fs, resolve, policy, cancel: Arc::new(AtomicBool::new(false)), done_files: Default::default() };
        {
            let (m, cv) = &*self.inner;
            let mut g = m.lock().unwrap();
            g.jobs.insert(id, job);
            g.queue.push_back(id);
            cv.notify_one();
        }
        (self.cb)(info);
        id
    }

    /// Copy a local file or folder into remote directory `remote_dir`.
    pub fn push(&self, fs: Arc<dyn PhoneFs>, local: &str, remote_dir: &str) -> u64 {
        self.push_with(fs, None, local, remote_dir, ConflictPolicy::Replace)
    }

    pub fn push_with(&self, fs: Arc<dyn PhoneFs>, resolve: Option<FsResolver>, local: &str, remote_dir: &str, policy: ConflictPolicy) -> u64 {
        let name = Path::new(local).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.enqueue(fs, resolve, TransferDirection::Push, local, &join(remote_dir, &name), policy)
    }

    /// Push a local file to an exact remote path (edit-in-place save-back, APK installs).
    pub fn push_to(&self, fs: Arc<dyn PhoneFs>, local: &str, remote_path: &str) -> u64 {
        self.enqueue(fs, None, TransferDirection::Push, local, remote_path, ConflictPolicy::Replace)
    }

    /// Copy a remote file or folder into local directory `local_dir`.
    pub fn pull(&self, fs: Arc<dyn PhoneFs>, remote: &str, local_dir: &str, skip_existing: bool) -> u64 {
        let policy = if skip_existing { ConflictPolicy::SkipIdentical } else { ConflictPolicy::KeepBoth };
        self.pull_with(fs, None, remote, local_dir, policy)
    }

    pub fn pull_with(&self, fs: Arc<dyn PhoneFs>, resolve: Option<FsResolver>, remote: &str, local_dir: &str, policy: ConflictPolicy) -> u64 {
        let local = Path::new(local_dir).join(local_name(&basename(remote)));
        self.enqueue(fs, resolve, TransferDirection::Pull, &local.to_string_lossy(), remote, policy)
    }

    pub fn cancel(&self, id: u64) {
        let (m, _) = &*self.inner;
        let mut g = m.lock().unwrap();
        let mut changed = None;
        if let Some(j) = g.jobs.get_mut(&id) {
            j.cancel.store(true, Ordering::SeqCst);
            if j.info.state == TransferState::Queued {
                j.info.state = TransferState::Cancelled;
                changed = Some(j.info.clone());
            }
        }
        g.queue.retain(|q| *q != id);
        drop(g);
        if let Some(i) = changed {
            (self.cb)(i);
        }
    }

    /// Queue a failed or cancelled transfer again under the same id (the row is
    /// reused, FT9). Files that were already copied are not copied again (FT3).
    pub fn retry(&self, id: u64) -> Option<u64> {
        let info = {
            let (m, cv) = &*self.inner;
            let mut g = m.lock().unwrap();
            let j = g.jobs.get_mut(&id)?;
            if !matches!(j.info.state, TransferState::Failed | TransferState::Cancelled) {
                return None;
            }
            j.cancel = Arc::new(AtomicBool::new(false));
            j.info.state = TransferState::Queued;
            j.info.error.clear();
            j.info.bytes_per_sec = 0;
            j.info.eta_secs = 0;
            let info = j.info.clone();
            g.queue.push_back(id);
            cv.notify_one();
            info
        };
        (self.cb)(info);
        Some(id)
    }

    pub fn list(&self) -> Vec<TransferInfo> {
        let (m, _) = &*self.inner;
        m.lock().unwrap().jobs.values().map(|j| j.info.clone()).collect()
    }

    /// Remove finished jobs from the live list (the log keeps them).
    pub fn clear_finished(&self) {
        let (m, _) = &*self.inner;
        m.lock().unwrap().jobs.retain(|_, j| matches!(j.info.state, TransferState::Queued | TransferState::Running));
    }

    pub fn get(&self, id: u64) -> Option<TransferInfo> {
        let (m, _) = &*self.inner;
        m.lock().unwrap().jobs.get(&id).map(|j| j.info.clone())
    }

    /// Block until a job finishes (used by CLI, tests and edit-in-place).
    pub fn wait(&self, id: u64, timeout: Duration) -> Option<TransferInfo> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if let Some(i) = self.get(id) {
                if !matches!(i.state, TransferState::Queued | TransferState::Running) {
                    return Some(i);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.get(id)
    }

    fn worker(self: Arc<Self>) {
        loop {
            let job = {
                let (m, cv) = &*self.inner;
                let mut g = m.lock().unwrap();
                loop {
                    if g.stopped {
                        return;
                    }
                    if let Some(id) = g.queue.pop_front() {
                        if let Some(j) = g.jobs.get_mut(&id) {
                            j.info.state = TransferState::Running;
                            break j.clone();
                        }
                    } else {
                        g = cv.wait(g).unwrap();
                    }
                }
            };
            self.publish(&job.info);
            let start = Instant::now();
            let result = self.run(&job);
            let mut info = self.get(job.info.id).unwrap_or(job.info.clone());
            match &result {
                Ok(()) => info.state = TransferState::Done,
                Err(CoreError::Cancelled) => info.state = TransferState::Cancelled,
                Err(e) => {
                    info.state = TransferState::Failed;
                    info.error = e.to_string();
                }
            }
            if job.cancel.load(Ordering::SeqCst) && info.state != TransferState::Done {
                info.state = TransferState::Cancelled;
            }
            info.bytes_per_sec = 0;
            info.eta_secs = 0;
            if info.state == TransferState::Done {
                info.current_file.clear();
            }
            self.set(&info);
            self.publish(&info);
            let _ = self.db.log_transfer(&TransferLogEntry {
                id: 0,
                ts: now(),
                device: info.device.clone(),
                direction: match info.direction {
                    TransferDirection::Push => "push",
                    TransferDirection::Pull => "pull",
                }
                .into(),
                local_path: info.local_path.clone(),
                remote_path: info.remote_path.clone(),
                bytes: info.done_bytes,
                status: format!("{:?}", info.state).to_lowercase(),
                error: info.error.clone(),
                duration_ms: start.elapsed().as_millis() as u64,
            });
        }
    }

    fn set(&self, info: &TransferInfo) {
        let (m, _) = &*self.inner;
        if let Some(j) = m.lock().unwrap().jobs.get_mut(&info.id) {
            j.info = info.clone();
        }
    }

    fn publish(&self, info: &TransferInfo) {
        (self.cb)(info.clone());
    }

    fn run(&self, job: &Job) -> Result<()> {
        // Resolve the route now, not when the job was queued (FT2).
        let fs = match &job.resolve {
            Some(r) => r().unwrap_or_else(|_| job.fs.clone()),
            None => job.fs.clone(),
        };
        let mut run = Run { tm: self, job, fs, info: self.get(job.info.id).unwrap_or(job.info.clone()), meter: Meter::new(), base: 0 };
        run.info.device = run.fs.id();
        match job.info.direction {
            TransferDirection::Push => run.push(),
            TransferDirection::Pull => run.pull(),
        }
    }
}

/// One run of a job: the route in use, progress and counters.
struct Run<'a> {
    tm: &'a TransferManager,
    job: &'a Job,
    fs: Arc<dyn PhoneFs>,
    info: TransferInfo,
    meter: Meter,
    base: u64,
}

impl Run<'_> {
    fn cancelled(&self) -> bool {
        self.job.cancel.load(Ordering::SeqCst)
    }

    fn is_done(&self, key: &str) -> bool {
        self.job.done_files.lock().unwrap().contains(key)
    }

    fn mark_done(&mut self, key: &str, size: u64, copied: bool) {
        self.job.done_files.lock().unwrap().insert(key.to_string());
        self.base += size;
        self.info.done_bytes = self.base;
        if copied {
            self.info.files_done += 1;
        } else {
            self.info.files_skipped += 1;
        }
        self.tm.set(&self.info);
    }

    fn start_totals(&mut self, total: u64, files: usize) {
        self.info.total_bytes = total;
        self.info.files_total = files as u32;
        self.info.done_bytes = 0;
        self.info.files_done = 0;
        self.info.files_skipped = 0;
        self.base = 0;
        self.tm.set(&self.info);
        self.tm.publish(&self.info);
    }

    fn set_current(&mut self, name: &str) {
        self.info.current_file = name.to_string();
        self.tm.set(&self.info);
    }

    /// Run one file's copy; if it fails and the phone is reachable over another
    /// route within 30 s, switch to it and try that file again (FT2).
    fn with_route<T>(&mut self, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<T> {
        match f(self) {
            Ok(v) => Ok(v),
            Err(CoreError::Cancelled) => Err(CoreError::Cancelled),
            Err(e) => {
                let Some(resolve) = self.job.resolve.clone() else { return Err(e) };
                let old = self.fs.id();
                let end = Instant::now() + ROUTE_WAIT;
                while Instant::now() < end && !self.cancelled() {
                    if let Ok(fs) = resolve() {
                        if fs.id() != old {
                            self.fs = fs;
                            self.info.device = self.fs.id();
                            return f(self);
                        }
                        // Same route still answering: the error is real.
                        if fs.stat("/").is_ok() {
                            return Err(e);
                        }
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                Err(e)
            }
        }
    }

    fn progress_fn(&mut self) -> Box<dyn FnMut(u64, Option<u64>) -> bool + '_> {
        let cancel = self.job.cancel.clone();
        Box::new(move |done: u64, _t: Option<u64>| -> bool {
            let at = self.base + done;
            if let Some(bps) = self.meter.tick(at) {
                self.info.done_bytes = at;
                self.info.bytes_per_sec = bps;
                self.info.eta_secs = if bps > 0 { self.info.total_bytes.saturating_sub(at) / bps } else { 0 };
                self.tm.set(&self.info);
                self.tm.publish(&self.info);
            }
            !cancel.load(Ordering::SeqCst)
        })
    }

    fn push(&mut self) -> Result<()> {
        let local = PathBuf::from(&self.job.info.local_path);
        let mut remote = self.job.info.remote_path.clone();
        let policy = self.job.policy;
        // The top item: Skip and Keep both act on it as a whole.
        let first_run = self.job.done_files.lock().unwrap().is_empty();
        let top = if first_run { self.fs.stat(&remote)? } else { None };
        if top.is_some() {
            match policy {
                ConflictPolicy::Skip => {
                    self.start_totals(0, 0);
                    self.info.files_skipped = 1;
                    self.tm.set(&self.info);
                    return Ok(());
                }
                ConflictPolicy::KeepBoth => {
                    let dir = parent(&remote);
                    let names: HashSet<String> = self.fs.list(&dir).map(|v| v.into_iter().map(|e| e.name).collect()).unwrap_or_default();
                    remote = join(&dir, &copy_name(&basename(&remote), &|n| names.contains(n)));
                    self.info.remote_path = remote.clone();
                    self.remember_target(&remote);
                }
                _ => {}
            }
        } else if !first_run {
            remote = self.info.remote_path.clone();
        }
        // A target that didn't exist means every file is new: no per-folder listing.
        let fresh = first_run && top.is_none();
        let mut files: Vec<(PathBuf, String, u64)> = Vec::new();
        let mut dirs: Vec<String> = Vec::new();
        if local.is_dir() {
            dirs.push(remote.clone());
            walk_local(&local, &remote, &mut files, &mut dirs)?;
        } else {
            let md = std::fs::metadata(&local)?;
            files.push((local.clone(), remote.clone(), md.len()));
        }
        let total: u64 = files.iter().map(|f| f.2).sum();
        self.start_totals(total, files.len());
        if !dirs.is_empty() {
            self.with_route(|r| r.fs.mkdirs(&dirs))?;
        }
        let mut listing: HashMap<String, HashMap<String, FileEntry>> = HashMap::new();
        // Small new files are sent back to back and confirmed in batches (FT5).
        let defer = self.fs.defers_writes();
        let mut pending: Vec<(String, u64)> = Vec::new();
        for (lp, rp, size) in files {
            if self.cancelled() {
                self.flush_pending(&mut pending)?;
                return Err(CoreError::Cancelled);
            }
            let key = lp.to_string_lossy().into_owned();
            if self.is_done(&key) {
                self.mark_done(&key, size, true);
                continue;
            }
            let mtime = std::fs::metadata(&lp)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let existing = if fresh {
                None
            } else {
                let dir = parent(&rp);
                let fs = self.fs.clone();
                listing
                    .entry(dir.clone())
                    .or_insert_with(|| fs.list(&dir).map(|v| v.into_iter().map(|e| (e.name.clone(), e)).collect()).unwrap_or_default())
                    .get(&basename(&rp))
                    .cloned()
            };
            let mut target = rp.clone();
            if let Some(e) = &existing {
                let same = !e.is_dir && e.size == size && (e.mtime - mtime).abs() <= 2;
                match policy {
                    ConflictPolicy::Skip => {
                        self.mark_done(&key, size, false);
                        continue;
                    }
                    ConflictPolicy::SkipIdentical if same => {
                        self.mark_done(&key, size, false);
                        continue;
                    }
                    ConflictPolicy::KeepBoth | ConflictPolicy::SkipIdentical => {
                        let names = listing.get(&parent(&rp)).cloned().unwrap_or_default();
                        target = join(&parent(&rp), &copy_name(&basename(&rp), &|n| names.contains_key(n)));
                    }
                    ConflictPolicy::Replace => {}
                }
            }
            self.set_current(&basename(&lp.to_string_lossy()));
            let replace = existing.is_some() && target == rp;
            if defer && !replace && size <= 4 * 1024 * 1024 {
                let mut f = std::fs::File::open(&lp)?;
                let fs = self.fs.clone();
                let mut prog = self.progress_fn();
                let r = fs.write_new_deferred(&target, &mut f, Some(size), mtime, &mut prog);
                drop(prog);
                if let Err(e) = r {
                    // Everything sent before this one is unconfirmed now.
                    pending.clear();
                    return Err(e);
                }
                pending.push((key, size));
                self.base += size;
                if pending.len() >= 64 {
                    self.flush_pending(&mut pending)?;
                }
                continue;
            }
            self.flush_pending(&mut pending)?;
            self.with_route(|r| {
                let mut f = std::fs::File::open(&lp)?;
                let fs = r.fs.clone();
                let mut prog = r.progress_fn();
                if replace {
                    fs.write_from(&target, &mut f, Some(size), mtime, &mut prog)
                } else {
                    fs.write_new_from(&target, &mut f, Some(size), mtime, &mut prog)
                }
            })?;
            if let Some(m) = listing.get_mut(&parent(&target)) {
                m.insert(basename(&target), FileEntry { name: basename(&target), path: target.clone(), is_dir: false, is_symlink: false, size, mtime, mode: 0 });
            }
            self.mark_done(&key, size, true);
        }
        self.flush_pending(&mut pending)?;
        let _ = self.fs.media_scan(&remote);
        Ok(())
    }

    /// Confirm the deferred files; mark the confirmed ones done (FT3, FT5).
    fn flush_pending(&mut self, pending: &mut Vec<(String, u64)>) -> Result<()> {
        if pending.is_empty() {
            return Ok(());
        }
        let (ok, err) = self.fs.flush_deferred();
        // `base` already counted every pending file; recount the confirmed ones.
        self.base -= pending.iter().map(|p| p.1).sum::<u64>();
        for (key, size) in pending.drain(..).take(ok) {
            self.mark_done(&key, size, true);
        }
        match err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Keep a renamed target (Keep both) for Retry.
    fn remember_target(&mut self, remote: &str) {
        self.info.remote_path = remote.to_string();
        let (m, _) = &*self.tm.inner;
        if let Some(j) = m.lock().unwrap().jobs.get_mut(&self.info.id) {
            j.info.remote_path = remote.to_string();
            j.info.local_path = self.info.local_path.clone();
        }
    }

    fn pull(&mut self) -> Result<()> {
        let remote = self.job.info.remote_path.clone();
        let mut local = PathBuf::from(&self.info.local_path);
        let policy = self.job.policy;
        let first_run = self.job.done_files.lock().unwrap().is_empty();
        let st = self.with_route(|r| r.fs.stat(&remote))?.ok_or_else(|| CoreError::device(format!("{remote} not found")))?;
        if first_run && local.exists() {
            match policy {
                ConflictPolicy::Skip => {
                    self.start_totals(0, 0);
                    self.info.files_skipped = 1;
                    self.tm.set(&self.info);
                    return Ok(());
                }
                ConflictPolicy::KeepBoth => {
                    let dir = local.parent().map(Path::to_path_buf).unwrap_or_default();
                    let name = copy_name(&local_name(&basename(&remote)), &|n| dir.join(n).exists());
                    local = dir.join(name);
                    self.info.local_path = local.to_string_lossy().into_owned();
                    self.remember_target(&remote);
                }
                _ => {}
            }
        }
        let mut files: Vec<(String, PathBuf, u64, i64)> = Vec::new();
        let mut dirs: Vec<(PathBuf, i64)> = Vec::new();
        if st.is_dir {
            std::fs::create_dir_all(&local)?;
            dirs.push((local.clone(), st.mtime));
            let entries = self.with_route(|r| r.fs.walk(&remote))?;
            for (rel, e) in entries {
                let lp = local.join(local_rel(&rel));
                if e.is_dir {
                    std::fs::create_dir_all(&lp)?;
                    dirs.push((lp, e.mtime));
                } else {
                    files.push((e.path.clone(), lp, e.size, e.mtime));
                }
            }
        } else {
            if let Some(p) = local.parent() {
                std::fs::create_dir_all(p)?;
            }
            files.push((remote.clone(), local.clone(), st.size, st.mtime));
        }
        let total: u64 = files.iter().map(|f| f.2).sum();
        self.start_totals(total, files.len());
        // First decide what each file becomes (skips are counted now), then copy.
        let mut plan: Vec<(String, PathBuf, u64, i64)> = Vec::new();
        for (rp, lp, size, mtime) in files {
            if self.is_done(&rp) {
                self.mark_done(&rp, size, true);
                continue;
            }
            let mut target = lp.clone();
            if let Ok(md) = std::fs::metadata(&lp) {
                let same = md.is_file() && md.len() == size;
                match policy {
                    ConflictPolicy::Skip => {
                        self.mark_done(&rp, size, false);
                        continue;
                    }
                    ConflictPolicy::SkipIdentical if same => {
                        self.mark_done(&rp, size, false);
                        continue;
                    }
                    ConflictPolicy::KeepBoth | ConflictPolicy::SkipIdentical => {
                        let dir = lp.parent().map(Path::to_path_buf).unwrap_or_default();
                        target = dir.join(copy_name(&local_name(&basename(&rp)), &|n| dir.join(n).exists()));
                    }
                    ConflictPolicy::Replace => {}
                }
            }
            plan.push((rp, target, size, mtime));
        }
        for i in 0..plan.len() {
            if self.cancelled() {
                return Err(CoreError::Cancelled);
            }
            // Ask for the next small files ahead of time (FT5).
            let ahead: Vec<String> = plan[i..].iter().take(16).take_while(|p| p.2 <= 4 * 1024 * 1024).map(|p| p.0.clone()).collect();
            if ahead.len() > 1 {
                self.fs.read_ahead(&ahead);
            }
            let (rp, target, size, mtime) = plan[i].clone();
            self.set_current(&basename(&rp));
            let part = part_path(&target);
            let r = self.with_route(|r| {
                let mut f = std::fs::File::create(&part)?;
                let fs = r.fs.clone();
                let mut prog = r.progress_fn();
                let n = fs.read_to(&rp, &mut f, &mut prog)?;
                if n < size {
                    return Err(CoreError::device(format!("{rp}: read {n} of {size} bytes")));
                }
                Ok(())
            });
            if let Err(e) = r {
                let _ = std::fs::remove_file(&part);
                return Err(e);
            }
            std::fs::rename(&part, &target)?;
            set_mtime(&target, mtime);
            self.mark_done(&rp, size, true);
        }
        // Folder dates last: writing files into them changed them (FT4).
        for (d, m) in dirs.iter().rev() {
            set_mtime(d, *m);
        }
        Ok(())
    }
}

/// Give a copied file or folder the phone's date (FT4). Best effort.
pub fn set_mtime(p: &Path, secs: i64) {
    if secs <= 0 {
        return;
    }
    let t = std::time::UNIX_EPOCH + Duration::from_secs(secs as u64);
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    // Windows needs the right to change attributes, and a flag to open a folder.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        o.access_mode(FILE_WRITE_ATTRIBUTES).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    if let Ok(f) = o.open(p) {
        let _ = f.set_times(std::fs::FileTimes::new().set_modified(t).set_accessed(t));
    }
}

pub fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".droiddeck-part");
    PathBuf::from(s)
}

fn walk_local(dir: &Path, remote: &str, files: &mut Vec<(PathBuf, String, u64)>, dirs: &mut Vec<String>) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_junk(&name) {
            continue;
        }
        let p = e.path();
        let rp = join(remote, &name);
        let md = std::fs::metadata(&p)?;
        if md.is_dir() {
            dirs.push(rp.clone());
            walk_local(&p, &rp, files, dirs)?;
        } else {
            files.push((p, rp, md.len()));
        }
    }
    Ok(())
}

/// Throttled speed meter: yields at most ~5 updates per second.
pub struct Meter {
    start: Instant,
    last_emit: Instant,
    last_bytes: u64,
    last_t: Instant,
    bps: f64,
}

impl Meter {
    pub fn new() -> Self {
        let n = Instant::now();
        Self { start: n, last_emit: n - Duration::from_secs(1), last_bytes: 0, last_t: n, bps: 0.0 }
    }
    pub fn tick(&mut self, bytes: u64) -> Option<u64> {
        let now = Instant::now();
        if now.duration_since(self.last_emit) < Duration::from_millis(200) {
            return None;
        }
        let dt = now.duration_since(self.last_t).as_secs_f64();
        if dt > 0.0 {
            let inst = (bytes.saturating_sub(self.last_bytes)) as f64 / dt;
            self.bps = if self.bps == 0.0 { inst } else { self.bps * 0.7 + inst * 0.3 };
        }
        self.last_bytes = bytes;
        self.last_t = now;
        self.last_emit = now;
        let _ = self.start;
        Some(self.bps as u64)
    }
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::files::MemFs;

    #[test]
    fn push_folder_and_pull_back() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), b"hello").unwrap();
        std::fs::write(src.join("sub/b.txt"), b"world!").unwrap();

        let fs: Arc<dyn PhoneFs> = Arc::new(MemFs::default());
        fs.mkdir("/sdcard").unwrap();
        let db = Arc::new(Db::open_in_memory().unwrap());
        let tm = TransferManager::new(db.clone(), Arc::new(|_| {}));
        let id = tm.push(fs.clone(), &src.to_string_lossy(), "/sdcard");
        let r = tm.wait(id, Duration::from_secs(5)).unwrap();
        assert_eq!(r.state, TransferState::Done, "{}", r.error);
        assert_eq!(r.files_total, 2);
        assert_eq!(r.done_bytes, 11);

        let out = tmp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let id = tm.pull(fs.clone(), "/sdcard/src", &out.to_string_lossy(), false);
        let r = tm.wait(id, Duration::from_secs(5)).unwrap();
        assert_eq!(r.state, TransferState::Done, "{}", r.error);
        assert_eq!(std::fs::read(out.join("src/sub/b.txt")).unwrap(), b"world!");

        // skip_existing: nothing to copy the second time
        let id = tm.pull(fs.clone(), "/sdcard/src", &out.to_string_lossy(), true);
        let r = tm.wait(id, Duration::from_secs(5)).unwrap();
        assert_eq!((r.files_done, r.files_skipped), (0, 2));

        assert!(db.transfer_log(10).unwrap().len() >= 3);
        tm.stop();
    }

    #[test]
    fn failed_job_can_retry() {
        let fs: Arc<dyn PhoneFs> = Arc::new(MemFs::default());
        let db = Arc::new(Db::open_in_memory().unwrap());
        let tm = TransferManager::new(db, Arc::new(|_| {}));
        let tmp = tempfile::tempdir().unwrap();
        let id = tm.pull(fs.clone(), "/missing.txt", &tmp.path().to_string_lossy(), false);
        let r = tm.wait(id, Duration::from_secs(5)).unwrap();
        assert_eq!(r.state, TransferState::Failed);
        // Retry reuses the row.
        let id2 = tm.retry(id).unwrap();
        assert_eq!(id, id2);
        tm.stop();
    }

    fn setup() -> (Arc<MemFs>, Arc<TransferManager>, tempfile::TempDir) {
        let fs = Arc::new(MemFs::default());
        fs.mkdir("/sdcard/Download").unwrap();
        let db = Arc::new(Db::open_in_memory().unwrap());
        (fs, TransferManager::new(db, Arc::new(|_| {})), tempfile::tempdir().unwrap())
    }

    fn put(fs: &MemFs, path: &str, data: &[u8]) {
        fs.files.lock().unwrap().insert(path.into(), data.to_vec());
    }

    #[test]
    fn push_conflict_policies() {
        let (fs, tm, tmp) = setup();
        let f = tmp.path().join("report.pdf");
        std::fs::write(&f, b"new").unwrap();
        let dfs: Arc<dyn PhoneFs> = fs.clone();
        let run = |p: ConflictPolicy| {
            let id = tm.push_with(dfs.clone(), None, &f.to_string_lossy(), "/sdcard/Download", p);
            tm.wait(id, Duration::from_secs(5)).unwrap()
        };
        put(&fs, "/sdcard/Download/report.pdf", b"old");
        let r = run(ConflictPolicy::Skip);
        assert_eq!(r.state, TransferState::Done);
        assert_eq!(fs.files.lock().unwrap()["/sdcard/Download/report.pdf"], b"old");
        let r = run(ConflictPolicy::KeepBoth);
        assert_eq!(r.remote_path, "/sdcard/Download/report (copy).pdf");
        assert_eq!(fs.files.lock().unwrap()["/sdcard/Download/report (copy).pdf"], b"new");
        assert_eq!(fs.files.lock().unwrap()["/sdcard/Download/report.pdf"], b"old");
        run(ConflictPolicy::Replace);
        assert_eq!(fs.files.lock().unwrap()["/sdcard/Download/report.pdf"], b"new");
        tm.stop();
    }

    #[test]
    fn pull_keeps_both_and_dates() {
        let (fs, tm, tmp) = setup();
        put(&fs, "/sdcard/Download/a.jpg", b"phone");
        let out = tmp.path();
        std::fs::write(out.join("a.jpg"), b"desk").unwrap();
        let id = tm.pull(fs.clone(), "/sdcard/Download/a.jpg", &out.to_string_lossy(), false);
        let r = tm.wait(id, Duration::from_secs(5)).unwrap();
        assert_eq!(r.state, TransferState::Done, "{}", r.error);
        assert_eq!(std::fs::read(out.join("a.jpg")).unwrap(), b"desk");
        assert_eq!(std::fs::read(out.join("a (copy).jpg")).unwrap(), b"phone");
        // MemFs dates are 1_700_000_000.
        let m = std::fs::metadata(out.join("a (copy).jpg")).unwrap().modified().unwrap();
        assert_eq!(m.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1_700_000_000);
        tm.stop();
    }

    /// Fails reads of one path until `fail` is cleared.
    struct Flaky {
        mem: MemFs,
        fail: AtomicBool,
        reads: Mutex<Vec<String>>,
    }
    impl PhoneFs for Flaky {
        fn id(&self) -> String { "flaky".into() }
        fn list(&self, d: &str) -> Result<Vec<FileEntry>> { self.mem.list(d) }
        fn stat(&self, p: &str) -> Result<Option<FileEntry>> { self.mem.stat(p) }
        fn read_to(&self, p: &str, w: &mut dyn std::io::Write, pr: crate::files::Progress) -> Result<u64> {
            self.reads.lock().unwrap().push(p.to_string());
            if p.ends_with("3.txt") && self.fail.load(Ordering::SeqCst) {
                return Err(CoreError::device("unplugged"));
            }
            self.mem.read_to(p, w, pr)
        }
        fn write_from(&self, p: &str, r: &mut dyn std::io::Read, s: Option<u64>, m: i64, pr: crate::files::Progress) -> Result<u64> { self.mem.write_from(p, r, s, m, pr) }
        fn mkdir(&self, p: &str) -> Result<()> { self.mem.mkdir(p) }
        fn rename(&self, a: &str, b: &str) -> Result<()> { self.mem.rename(a, b) }
        fn move_replace(&self, a: &str, b: &str) -> Result<()> { self.mem.move_replace(a, b) }
        fn copy(&self, a: &str, b: &str) -> Result<()> { self.mem.copy(a, b) }
        fn delete(&self, p: &str) -> Result<()> { self.mem.delete(p) }
    }

    #[test]
    fn retry_continues_where_it_stopped() {
        let fl = Arc::new(Flaky { mem: MemFs::default(), fail: AtomicBool::new(true), reads: Mutex::new(vec![]) });
        fl.mem.mkdir("/sdcard/F").unwrap();
        for i in 1..=4 {
            put(&fl.mem, &format!("/sdcard/F/{i}.txt"), b"x");
        }
        let db = Arc::new(Db::open_in_memory().unwrap());
        let tm = TransferManager::new(db, Arc::new(|_| {}));
        let tmp = tempfile::tempdir().unwrap();
        let id = tm.pull(fl.clone(), "/sdcard/F", &tmp.path().to_string_lossy(), false);
        let r = tm.wait(id, Duration::from_secs(5)).unwrap();
        assert_eq!(r.state, TransferState::Failed);
        let before = fl.reads.lock().unwrap().len();
        fl.fail.store(false, Ordering::SeqCst);
        tm.retry(id).unwrap();
        let r = tm.wait(id, Duration::from_secs(5)).unwrap();
        assert_eq!(r.state, TransferState::Done, "{}", r.error);
        assert_eq!(r.files_done, 4);
        let reads = fl.reads.lock().unwrap();
        // Only the failed file and the ones never tried are read again.
        assert_eq!(reads.len() - before, 4 - (before - 1));
        assert!(tmp.path().join("F/3.txt").exists());
        tm.stop();
    }

    #[test]
    fn junk_is_skipped() {
        assert!(is_junk(".DS_Store") && is_junk("._photo.jpg") && is_junk("Thumbs.db") && is_junk("desktop.ini"));
        assert!(!is_junk(".hidden_but_real") && !is_junk("photo.jpg"));
    }
}
