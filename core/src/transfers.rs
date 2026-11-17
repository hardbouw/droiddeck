//! Transfer queue: push/pull files and folders with progress, speed, cancel and retry.
//! Every finished job goes into the transfer log (SQLite).

use crate::db::{now, Db, TransferLogEntry};
use crate::error::{CoreError, Result};
use crate::files::{basename, join, PhoneFs};
use std::collections::{BTreeMap, VecDeque};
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
    pub state: TransferState,
    pub error: String,
}

#[derive(Clone)]
struct Job {
    info: TransferInfo,
    fs: Arc<dyn PhoneFs>,
    /// Skip files that already exist with the same size (photo import).
    skip_existing: bool,
    cancel: Arc<AtomicBool>,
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

    fn enqueue(&self, fs: Arc<dyn PhoneFs>, direction: TransferDirection, local: &str, remote: &str, skip_existing: bool) -> u64 {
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
            state: TransferState::Queued,
            error: String::new(),
        };
        let job = Job { info: info.clone(), fs, skip_existing, cancel: Arc::new(AtomicBool::new(false)) };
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
        let name = Path::new(local).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        self.enqueue(fs, TransferDirection::Push, local, &join(remote_dir, &name), false)
    }

    /// Push a local file to an exact remote path (used by edit-in-place save-back).
    pub fn push_to(&self, fs: Arc<dyn PhoneFs>, local: &str, remote_path: &str) -> u64 {
        self.enqueue(fs, TransferDirection::Push, local, remote_path, false)
    }

    /// Copy a remote file or folder into local directory `local_dir`.
    pub fn pull(&self, fs: Arc<dyn PhoneFs>, remote: &str, local_dir: &str, skip_existing: bool) -> u64 {
        let local = Path::new(local_dir).join(basename(remote));
        self.enqueue(fs, TransferDirection::Pull, &local.to_string_lossy(), remote, skip_existing)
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

    /// Re-run a failed or cancelled transfer as a new job. Returns the new id.
    pub fn retry(&self, id: u64) -> Option<u64> {
        let job = {
            let (m, _) = &*self.inner;
            m.lock().unwrap().jobs.get(&id).cloned()
        }?;
        if !matches!(job.info.state, TransferState::Failed | TransferState::Cancelled) {
            return None;
        }
        Some(self.enqueue(job.fs, job.info.direction, &job.info.local_path, &job.info.remote_path, job.skip_existing))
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
            let mut info = self.current(job.info.id).unwrap_or(job.info.clone());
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

    fn current(&self, id: u64) -> Option<TransferInfo> {
        self.get(id)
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
        match job.info.direction {
            TransferDirection::Push => self.run_push(job),
            TransferDirection::Pull => self.run_pull(job),
        }
    }

    fn run_push(&self, job: &Job) -> Result<()> {
        let local = PathBuf::from(&job.info.local_path);
        let remote = job.info.remote_path.clone();
        // Build file list: (local file, remote path, size)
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
        let mut info = job.info.clone();
        info.total_bytes = total;
        info.files_total = files.len() as u32;
        self.set(&info);
        self.publish(&info);
        for d in &dirs {
            job.fs.mkdir(d)?;
        }
        let mut meter = Meter::new();
        let mut base = 0u64;
        for (lp, rp, size) in files {
            if job.cancel.load(Ordering::SeqCst) {
                return Err(CoreError::Cancelled);
            }
            let mut f = std::fs::File::open(&lp)?;
            let mtime = f
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let cancel = job.cancel.clone();
            let mut prog = |done: u64, _t: Option<u64>| -> bool {
                if let Some(bps) = meter.tick(base + done) {
                    info.done_bytes = base + done;
                    info.bytes_per_sec = bps;
                    self.set(&info);
                    self.publish(&info);
                }
                !cancel.load(Ordering::SeqCst)
            };
            job.fs.write_from(&rp, &mut f, Some(size), mtime, &mut prog)?;
            base += size;
            info.done_bytes = base;
            info.files_done += 1;
            self.set(&info);
        }
        let _ = job.fs.media_scan(&remote);
        Ok(())
    }

    fn run_pull(&self, job: &Job) -> Result<()> {
        let remote = job.info.remote_path.clone();
        let local = PathBuf::from(&job.info.local_path);
        let st = job.fs.stat(&remote)?.ok_or_else(|| CoreError::device(format!("{remote} not found")))?;
        let mut files: Vec<(String, PathBuf, u64)> = Vec::new();
        if st.is_dir {
            std::fs::create_dir_all(&local)?;
            for (rel, e) in job.fs.walk(&remote)? {
                let lp = local.join(&rel);
                if e.is_dir {
                    std::fs::create_dir_all(&lp)?;
                } else {
                    files.push((e.path.clone(), lp, e.size));
                }
            }
        } else {
            if let Some(p) = local.parent() {
                std::fs::create_dir_all(p)?;
            }
            files.push((remote.clone(), local.clone(), st.size));
        }
        if job.skip_existing {
            files.retain(|(_, lp, size)| std::fs::metadata(lp).map(|m| m.len() != *size).unwrap_or(true));
        }
        let total: u64 = files.iter().map(|f| f.2).sum();
        let mut info = job.info.clone();
        info.total_bytes = total;
        info.files_total = files.len() as u32;
        self.set(&info);
        self.publish(&info);
        let mut meter = Meter::new();
        let mut base = 0u64;
        for (rp, lp, size) in files {
            if job.cancel.load(Ordering::SeqCst) {
                return Err(CoreError::Cancelled);
            }
            let part = part_path(&lp);
            let mut f = std::fs::File::create(&part)?;
            let cancel = job.cancel.clone();
            let mut prog = |done: u64, _t: Option<u64>| -> bool {
                if let Some(bps) = meter.tick(base + done) {
                    info.done_bytes = base + done;
                    info.bytes_per_sec = bps;
                    self.set(&info);
                    self.publish(&info);
                }
                !cancel.load(Ordering::SeqCst)
            };
            let r = job.fs.read_to(&rp, &mut f, &mut prog);
            drop(f);
            if let Err(e) = r {
                let _ = std::fs::remove_file(&part);
                return Err(e);
            }
            std::fs::rename(&part, &lp)?;
            base += size;
            info.done_bytes = base;
            info.files_done += 1;
            self.set(&info);
        }
        Ok(())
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
        if name == ".DS_Store" {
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
        assert_eq!(r.files_total, 0);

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
        let id2 = tm.retry(id).unwrap();
        assert_ne!(id, id2);
        tm.stop();
    }
}
