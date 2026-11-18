//! Local SQLite store: pairings, clipboard + notification history, transfer log, settings.
//! One database per desktop, under the OS data dir. Nothing leaves the machine.

use crate::error::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub fn default_data_dir() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        base.join("DroidDeck")
    } else {
        base.join("droiddeck")
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ClipEntry {
    pub id: i64,
    pub ts: i64,
    /// "phone" or "desktop"
    pub source: String,
    pub device: String,
    /// "text" or "image"
    pub kind: String,
    pub text: String,
    /// Local path of a PNG for image clips
    pub image_path: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TransferLogEntry {
    pub id: i64,
    pub ts: i64,
    pub device: String,
    /// "push" | "pull" | "install" | "import"
    pub direction: String,
    pub local_path: String,
    pub remote_path: String,
    pub bytes: u64,
    pub status: String,
    pub error: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StoredNotification {
    pub id: i64,
    pub ts: i64,
    pub device: String,
    pub key: String,
    pub package: String,
    pub app_name: String,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Pairing {
    pub device_id: String,
    pub name: String,
    /// SHA-256 of the phone's certificate (hex)
    pub fingerprint: String,
    pub last_host: String,
    pub last_port: u16,
    pub adb_serial: String,
    pub paired_at: i64,
}

pub struct Db {
    conn: Mutex<Connection>,
    pub dir: PathBuf,
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS clipboard (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  source TEXT NOT NULL,
  device TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL,
  text TEXT NOT NULL DEFAULT '',
  image_path TEXT NOT NULL DEFAULT '',
  pinned INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS clipboard_ts ON clipboard(ts);
CREATE TABLE IF NOT EXISTS transfers (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  device TEXT NOT NULL,
  direction TEXT NOT NULL,
  local_path TEXT NOT NULL,
  remote_path TEXT NOT NULL,
  bytes INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL,
  error TEXT NOT NULL DEFAULT '',
  duration_ms INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS notifications (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  device TEXT NOT NULL,
  key TEXT NOT NULL,
  package TEXT NOT NULL,
  app_name TEXT NOT NULL,
  title TEXT NOT NULL,
  text TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS notif_filters (
  package TEXT PRIMARY KEY,
  app_name TEXT NOT NULL DEFAULT '',
  allowed INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS pairings (
  device_id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  fingerprint TEXT NOT NULL,
  last_host TEXT NOT NULL DEFAULT '',
  last_port INTEGER NOT NULL DEFAULT 0,
  adb_serial TEXT NOT NULL DEFAULT '',
  paired_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS speed_tests (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  device TEXT NOT NULL,
  route_kind TEXT NOT NULL,
  route_detail TEXT NOT NULL,
  note TEXT NOT NULL DEFAULT '',
  size_bytes INTEGER NOT NULL,
  upload_mbps REAL NOT NULL,
  download_mbps REAL NOT NULL,
  latency_ms REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS sync_pairs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  device TEXT NOT NULL,
  local_dir TEXT NOT NULL,
  remote_dir TEXT NOT NULL,
  direction TEXT NOT NULL,
  auto INTEGER NOT NULL DEFAULT 0
);
"#;

impl Db {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let conn = Connection::open(dir.join("droiddeck.sqlite3"))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn), dir: dir.to_path_buf() })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn), dir: std::env::temp_dir().join("droiddeck-test") })
    }

    // ---- settings ----
    pub fn get_setting(&self, key: &str) -> Option<String> {
        let c = self.conn.lock().unwrap();
        c.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).optional().ok().flatten()
    }
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![key, value])?;
        Ok(())
    }

    pub fn settings_with_prefix(&self, prefix: &str) -> Vec<(String, String)> {
        let c = self.conn.lock().unwrap();
        let Ok(mut st) = c.prepare("SELECT key,value FROM settings WHERE key LIKE ?1 || '%'") else { return vec![] };
        st.query_map([prefix], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    // ---- clipboard ----
    /// Add a clip unless it equals the most recent one. Returns the stored entry.
    pub fn add_clip(&self, source: &str, device: &str, kind: &str, text: &str, image_path: &str) -> Result<Option<ClipEntry>> {
        let c = self.conn.lock().unwrap();
        // Skip exact repeats from the same side (e.g. the same copy reported twice).
        let last: Option<(String, String, String)> = c
            .query_row("SELECT kind,text,source FROM clipboard ORDER BY id DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        if let Some((k, t, src)) = &last {
            if k == kind && kind == "text" && t == text && src == source {
                return Ok(None);
            }
        }
        let ts = now();
        c.execute(
            "INSERT INTO clipboard(ts,source,device,kind,text,image_path) VALUES(?1,?2,?3,?4,?5,?6)",
            params![ts, source, device, kind, text, image_path],
        )?;
        let id = c.last_insert_rowid();
        // Keep history bounded: 500 unpinned entries.
        c.execute(
            "DELETE FROM clipboard WHERE pinned=0 AND id NOT IN (SELECT id FROM clipboard WHERE pinned=0 ORDER BY id DESC LIMIT 500)",
            [],
        )?;
        Ok(Some(ClipEntry {
            id,
            ts,
            source: source.into(),
            device: device.into(),
            kind: kind.into(),
            text: text.into(),
            image_path: image_path.into(),
            pinned: false,
        }))
    }

    pub fn clips(&self, query: &str, limit: u32) -> Result<Vec<ClipEntry>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id,ts,source,device,kind,text,image_path,pinned FROM clipboard
             WHERE (?1 = '' OR text LIKE '%' || ?1 || '%')
             ORDER BY pinned DESC, id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![query, limit], |r| {
            Ok(ClipEntry {
                id: r.get(0)?,
                ts: r.get(1)?,
                source: r.get(2)?,
                device: r.get(3)?,
                kind: r.get(4)?,
                text: r.get(5)?,
                image_path: r.get(6)?,
                pinned: r.get::<_, i64>(7)? != 0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn clip(&self, id: i64) -> Result<Option<ClipEntry>> {
        Ok(self.clips("", 100_000)?.into_iter().find(|c| c.id == id))
    }

    pub fn set_clip_pinned(&self, id: i64, pinned: bool) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("UPDATE clipboard SET pinned=?2 WHERE id=?1", params![id, pinned as i64])?;
        Ok(())
    }

    pub fn delete_clip(&self, id: i64) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("DELETE FROM clipboard WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn clear_clips(&self) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("DELETE FROM clipboard WHERE pinned=0", [])?;
        Ok(())
    }

    // ---- transfers ----
    pub fn log_transfer(&self, e: &TransferLogEntry) -> Result<i64> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO transfers(ts,device,direction,local_path,remote_path,bytes,status,error,duration_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![e.ts, e.device, e.direction, e.local_path, e.remote_path, e.bytes as i64, e.status, e.error, e.duration_ms as i64],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn transfer_log(&self, limit: u32) -> Result<Vec<TransferLogEntry>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id,ts,device,direction,local_path,remote_path,bytes,status,error,duration_ms FROM transfers ORDER BY id DESC LIMIT ?1")?;
        let rows = st.query_map([limit], |r| {
            Ok(TransferLogEntry {
                id: r.get(0)?,
                ts: r.get(1)?,
                device: r.get(2)?,
                direction: r.get(3)?,
                local_path: r.get(4)?,
                remote_path: r.get(5)?,
                bytes: r.get::<_, i64>(6)? as u64,
                status: r.get(7)?,
                error: r.get(8)?,
                duration_ms: r.get::<_, i64>(9)? as u64,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    // ---- notifications ----
    pub fn add_notification(&self, n: &StoredNotification) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO notifications(ts,device,key,package,app_name,title,text) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![n.ts, n.device, n.key, n.package, n.app_name, n.title, n.text],
        )?;
        c.execute("DELETE FROM notifications WHERE id NOT IN (SELECT id FROM notifications ORDER BY id DESC LIMIT 2000)", [])?;
        Ok(())
    }

    pub fn notifications(&self, limit: u32) -> Result<Vec<StoredNotification>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id,ts,device,key,package,app_name,title,text FROM notifications ORDER BY id DESC LIMIT ?1")?;
        let rows = st.query_map([limit], |r| {
            Ok(StoredNotification {
                id: r.get(0)?,
                ts: r.get(1)?,
                device: r.get(2)?,
                key: r.get(3)?,
                package: r.get(4)?,
                app_name: r.get(5)?,
                title: r.get(6)?,
                text: r.get(7)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn clear_notifications(&self) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM notifications", [])?;
        Ok(())
    }

    /// Returns whether notifications from `package` should be shown. Unknown
    /// packages are recorded (allowed) so they appear in the filter list.
    pub fn notif_allowed(&self, package: &str, app_name: &str) -> bool {
        let c = self.conn.lock().unwrap();
        let r: Option<i64> = c.query_row("SELECT allowed FROM notif_filters WHERE package=?1", [package], |r| r.get(0)).optional().ok().flatten();
        match r {
            Some(a) => a != 0,
            None => {
                let _ = c.execute("INSERT OR IGNORE INTO notif_filters(package,app_name,allowed) VALUES(?1,?2,1)", params![package, app_name]);
                true
            }
        }
    }

    pub fn set_notif_allowed(&self, package: &str, allowed: bool) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO notif_filters(package,allowed) VALUES(?1,?2) ON CONFLICT(package) DO UPDATE SET allowed=excluded.allowed",
            params![package, allowed as i64],
        )?;
        Ok(())
    }

    pub fn notif_filters(&self) -> Result<Vec<(String, String, bool)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT package,app_name,allowed FROM notif_filters ORDER BY app_name, package")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    // ---- pairings ----
    pub fn save_pairing(&self, p: &Pairing) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO pairings(device_id,name,fingerprint,last_host,last_port,adb_serial,paired_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(device_id) DO UPDATE SET name=excluded.name, fingerprint=excluded.fingerprint, last_host=excluded.last_host,
             last_port=excluded.last_port, adb_serial=CASE WHEN excluded.adb_serial='' THEN pairings.adb_serial ELSE excluded.adb_serial END",
            params![p.device_id, p.name, p.fingerprint, p.last_host, p.last_port, p.adb_serial, p.paired_at],
        )?;
        Ok(())
    }

    pub fn pairings(&self) -> Result<Vec<Pairing>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT device_id,name,fingerprint,last_host,last_port,adb_serial,paired_at FROM pairings ORDER BY paired_at")?;
        let rows = st.query_map([], |r| {
            Ok(Pairing {
                device_id: r.get(0)?,
                name: r.get(1)?,
                fingerprint: r.get(2)?,
                last_host: r.get(3)?,
                last_port: r.get::<_, i64>(4)? as u16,
                adb_serial: r.get(5)?,
                paired_at: r.get(6)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn delete_pairing(&self, device_id: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM pairings WHERE device_id=?1", [device_id])?;
        Ok(())
    }

    // ---- speed tests ----
    pub fn add_speed_result(&self, r: &crate::speedtest::SpeedResult) -> Result<i64> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO speed_tests(ts,device,route_kind,route_detail,note,size_bytes,upload_mbps,download_mbps,latency_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![r.ts, r.device, r.route_kind, r.route_detail, r.note, r.size_bytes as i64, r.upload_mbps, r.download_mbps, r.latency_ms],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn speed_results(&self, limit: u32) -> Result<Vec<crate::speedtest::SpeedResult>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id,ts,device,route_kind,route_detail,note,size_bytes,upload_mbps,download_mbps,latency_ms FROM speed_tests ORDER BY id DESC LIMIT ?1")?;
        let rows = st.query_map([limit], |r| {
            Ok(crate::speedtest::SpeedResult {
                id: r.get(0)?,
                ts: r.get(1)?,
                device: r.get(2)?,
                route_kind: r.get(3)?,
                route_detail: r.get(4)?,
                note: r.get(5)?,
                size_bytes: r.get::<_, i64>(6)? as u64,
                upload_mbps: r.get(7)?,
                download_mbps: r.get(8)?,
                latency_ms: r.get(9)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn delete_speed_result(&self, id: i64) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM speed_tests WHERE id=?1", [id])?;
        Ok(())
    }

    // ---- sync pairs ----
    pub fn sync_pairs(&self) -> Result<Vec<(i64, String, String, String, String, bool)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT id,device,local_dir,remote_dir,direction,auto FROM sync_pairs ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get::<_, i64>(5)? != 0)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn add_sync_pair(&self, device: &str, local: &str, remote: &str, direction: &str, auto: bool) -> Result<i64> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO sync_pairs(device,local_dir,remote_dir,direction,auto) VALUES(?1,?2,?3,?4,?5)",
            params![device, local, remote, direction, auto as i64],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn delete_sync_pair(&self, id: i64) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM sync_pairs WHERE id=?1", [id])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_history_dedupe_pin_search() {
        let db = Db::open_in_memory().unwrap();
        let first = db.add_clip("phone", "X", "text", "hello", "").unwrap().unwrap();
        assert!(db.add_clip("phone", "X", "text", "hello", "").unwrap().is_none());
        // the same text from the other side is a new entry (manual pull after a push)
        assert!(db.add_clip("desktop", "", "text", "hello", "").unwrap().is_some());
        db.delete_clip(first.id + 1).unwrap();
        db.add_clip("desktop", "", "text", "world", "").unwrap().unwrap();
        db.set_clip_pinned(first.id, true).unwrap();
        let all = db.clips("", 10).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].text, "hello"); // pinned first
        assert_eq!(db.clips("wor", 10).unwrap().len(), 1);
        db.clear_clips().unwrap();
        assert_eq!(db.clips("", 10).unwrap().len(), 1);
    }

    #[test]
    fn settings_and_filters() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.get_setting("a"), None);
        db.set_setting("a", "1").unwrap();
        db.set_setting("a", "2").unwrap();
        assert_eq!(db.get_setting("a").as_deref(), Some("2"));
        assert!(db.notif_allowed("com.x", "X"));
        db.set_notif_allowed("com.x", false).unwrap();
        assert!(!db.notif_allowed("com.x", "X"));
    }

    #[test]
    fn pairings_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let p = Pairing {
            device_id: "d1".into(),
            name: "S25".into(),
            fingerprint: "ab".into(),
            last_host: "10.0.0.2".into(),
            last_port: 47100,
            adb_serial: "R5C".into(),
            paired_at: 1,
        };
        db.save_pairing(&p).unwrap();
        let mut p2 = p.clone();
        p2.adb_serial = String::new();
        p2.last_host = "10.0.0.3".into();
        db.save_pairing(&p2).unwrap();
        let all = db.pairings().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].adb_serial, "R5C");
        assert_eq!(all[0].last_host, "10.0.0.3");
    }
}
