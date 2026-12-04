//! MTP devices (Kindle, GoPro, Garmin, Quest…) through libmtp (LGPL 2.1),
//! loaded at runtime with dlopen so DroidDeck builds and runs without it.
//! Install: `brew install libmtp` (Mac) or `dnf install libmtp` (Fedora).
//!
//! ADB and MTP can't share one USB interface: scanning MTP is opt-in from the
//! UI, and Android phones should stay in adb mode.

use crate::error::{CoreError, Result};
use crate::files::{basename, join, normalize, parent, FileEntry, PhoneFs, Progress};
use libloading::Library;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Arc, Mutex, OnceLock};

#[repr(C)]
struct DeviceEntry {
    vendor: *const c_char,
    vendor_id: u16,
    product: *const c_char,
    product_id: u16,
    device_flags: u32,
}

#[repr(C)]
struct RawDevice {
    device_entry: DeviceEntry,
    bus_location: u32,
    devnum: u8,
}

#[repr(C)]
struct MtpDevice {
    object_bitsize: u8,
    params: *mut c_void,
    usbinfo: *mut c_void,
    storage: *mut DeviceStorage,
    // remaining fields are not accessed
}

#[repr(C)]
struct DeviceStorage {
    id: u32,
    storage_type: u16,
    filesystem_type: u16,
    access_capability: u16,
    max_capacity: u64,
    free_space_in_bytes: u64,
    free_space_in_objects: u64,
    storage_description: *mut c_char,
    volume_identifier: *mut c_char,
    next: *mut DeviceStorage,
    prev: *mut DeviceStorage,
}

#[repr(C)]
struct MtpFile {
    item_id: u32,
    parent_id: u32,
    storage_id: u32,
    filename: *mut c_char,
    filesize: u64,
    modificationdate: libc_time_t,
    filetype: c_int,
    next: *mut MtpFile,
}

#[allow(non_camel_case_types)]
type libc_time_t = i64;

const FILETYPE_FOLDER: c_int = 0;
const FILES_AND_FOLDERS_ROOT: u32 = 0xffff_ffff;

type FnInit = unsafe extern "C" fn();
type FnDetect = unsafe extern "C" fn(*mut *mut RawDevice, *mut c_int) -> c_int;
type FnOpenRaw = unsafe extern "C" fn(*mut RawDevice) -> *mut MtpDevice;
type FnRelease = unsafe extern "C" fn(*mut MtpDevice);
type FnGetStr = unsafe extern "C" fn(*mut MtpDevice) -> *mut c_char;
type FnGetStorage = unsafe extern "C" fn(*mut MtpDevice, c_int) -> c_int;
type FnGetFiles = unsafe extern "C" fn(*mut MtpDevice, u32, u32) -> *mut MtpFile;
type FnDestroyFile = unsafe extern "C" fn(*mut MtpFile);
type FnGetFileToFd = unsafe extern "C" fn(*mut MtpDevice, u32, c_int, *const c_void, *const c_void) -> c_int;
type FnSendFileFromFd = unsafe extern "C" fn(*mut MtpDevice, c_int, *mut MtpFile, *const c_void, *const c_void) -> c_int;
type FnNewFile = unsafe extern "C" fn() -> *mut MtpFile;
type FnDelete = unsafe extern "C" fn(*mut MtpDevice, u32) -> c_int;
type FnCreateFolder = unsafe extern "C" fn(*mut MtpDevice, *mut c_char, u32, u32) -> u32;
type FnSetName = unsafe extern "C" fn(*mut MtpDevice, *mut MtpFile, *const c_char) -> c_int;
type FnClearErrors = unsafe extern "C" fn(*mut MtpDevice);

struct Api {
    _lib: Library,
    detect: FnDetect,
    open_raw: FnOpenRaw,
    release: FnRelease,
    friendly: FnGetStr,
    model: FnGetStr,
    serial: FnGetStr,
    get_storage: FnGetStorage,
    get_files: FnGetFiles,
    destroy_file: FnDestroyFile,
    get_to_fd: FnGetFileToFd,
    send_from_fd: FnSendFileFromFd,
    new_file: FnNewFile,
    delete: FnDelete,
    create_folder: FnCreateFolder,
    set_name: FnSetName,
    clear_errors: FnClearErrors,
}

unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<std::result::Result<Api, String>> = OnceLock::new();

fn lib_candidates() -> Vec<&'static str> {
    if cfg!(target_os = "macos") {
        vec!["/opt/homebrew/lib/libmtp.9.dylib", "/usr/local/lib/libmtp.9.dylib", "libmtp.9.dylib", "libmtp.dylib"]
    } else {
        vec!["libmtp.so.9", "libmtp.so"]
    }
}

fn load() -> std::result::Result<Api, String> {
    let mut last = String::from("libmtp not found");
    for name in lib_candidates() {
        // SAFETY: loading a system library; symbols are resolved with their documented C signatures.
        match unsafe { Library::new(name) } {
            Ok(lib) => unsafe {
                macro_rules! sym {
                    ($n:literal) => {
                        *lib.get($n).map_err(|e| format!("{}: {e}", String::from_utf8_lossy($n)))?
                    };
                }
                let init: FnInit = sym!(b"LIBMTP_Init\0");
                init();
                let api = Api {
                    detect: sym!(b"LIBMTP_Detect_Raw_Devices\0"),
                    open_raw: sym!(b"LIBMTP_Open_Raw_Device_Uncached\0"),
                    release: sym!(b"LIBMTP_Release_Device\0"),
                    friendly: sym!(b"LIBMTP_Get_Friendlyname\0"),
                    model: sym!(b"LIBMTP_Get_Modelname\0"),
                    serial: sym!(b"LIBMTP_Get_Serialnumber\0"),
                    get_storage: sym!(b"LIBMTP_Get_Storage\0"),
                    get_files: sym!(b"LIBMTP_Get_Files_And_Folders\0"),
                    destroy_file: sym!(b"LIBMTP_destroy_file_t\0"),
                    get_to_fd: sym!(b"LIBMTP_Get_File_To_File_Descriptor\0"),
                    send_from_fd: sym!(b"LIBMTP_Send_File_From_File_Descriptor\0"),
                    new_file: sym!(b"LIBMTP_new_file_t\0"),
                    delete: sym!(b"LIBMTP_Delete_Object\0"),
                    create_folder: sym!(b"LIBMTP_Create_Folder\0"),
                    set_name: sym!(b"LIBMTP_Set_File_Name\0"),
                    clear_errors: sym!(b"LIBMTP_Clear_Errorstack\0"),
                    _lib: lib,
                };
                return Ok(api);
            },
            Err(e) => last = format!("{name}: {e}"),
        }
    }
    Err(last)
}

fn api() -> Result<&'static Api> {
    API.get_or_init(load).as_ref().map_err(|e| CoreError::unsupported(format!("MTP unavailable ({e}); install libmtp")))
}

pub fn available() -> bool {
    api().is_ok()
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MtpDeviceInfo {
    pub id: String,
    pub vendor: String,
    pub product: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub bus: u32,
    pub devnum: u8,
}

/// List MTP devices on USB (doesn't open them).
pub fn detect() -> Result<Vec<MtpDeviceInfo>> {
    let a = api()?;
    let mut raw: *mut RawDevice = std::ptr::null_mut();
    let mut n: c_int = 0;
    // SAFETY: libmtp allocates `raw` (n entries) with malloc; we free it.
    let rc = unsafe { (a.detect)(&mut raw, &mut n) };
    if rc != 0 || raw.is_null() {
        return Ok(vec![]); // LIBMTP_ERROR_NO_DEVICE_ATTACHED and friends
    }
    let mut out = Vec::new();
    for i in 0..n as usize {
        // SAFETY: index within the n entries returned.
        let d = unsafe { &*raw.add(i) };
        out.push(MtpDeviceInfo {
            id: format!("mtp:{}:{}", d.bus_location, d.devnum),
            vendor: unsafe { cstr(d.device_entry.vendor) },
            product: unsafe { cstr(d.device_entry.product) },
            vendor_id: d.device_entry.vendor_id,
            product_id: d.device_entry.product_id,
            bus: d.bus_location,
            devnum: d.devnum,
        });
    }
    unsafe { free(raw as *mut c_void) };
    Ok(out)
}

extern "C" {
    fn free(p: *mut c_void);
}

struct Handle(*mut MtpDevice);
unsafe impl Send for Handle {}

/// An opened MTP device, exposed as a `PhoneFs`. Paths look like
/// `/<storage description>/folder/file`.
pub struct MtpFs {
    id: String,
    pub name: String,
    dev: Mutex<Handle>,
}

#[derive(Clone)]
struct Obj {
    id: u32,
    storage: u32,
    is_dir: bool,
    size: u64,
    mtime: i64,
    name: String,
}

impl MtpFs {
    pub fn open(info: &MtpDeviceInfo) -> Result<Arc<Self>> {
        let a = api()?;
        let mut raw: *mut RawDevice = std::ptr::null_mut();
        let mut n: c_int = 0;
        unsafe { (a.detect)(&mut raw, &mut n) };
        if raw.is_null() {
            return Err(CoreError::device("MTP device gone"));
        }
        let mut dev: *mut MtpDevice = std::ptr::null_mut();
        for i in 0..n as usize {
            let d = unsafe { raw.add(i) };
            let r = unsafe { &*d };
            if r.bus_location == info.bus && r.devnum == info.devnum {
                dev = unsafe { (a.open_raw)(d) };
                break;
            }
        }
        unsafe { free(raw as *mut c_void) };
        if dev.is_null() {
            return Err(CoreError::device("could not open MTP device (in use by another app?)"));
        }
        let name = unsafe {
            let f = (a.friendly)(dev);
            let s = cstr(f);
            if !f.is_null() {
                free(f as *mut c_void);
            }
            if s.is_empty() {
                let m = (a.model)(dev);
                let s = cstr(m);
                if !m.is_null() {
                    free(m as *mut c_void);
                }
                s
            } else {
                s
            }
        };
        unsafe { (a.get_storage)(dev, 0) };
        Ok(Arc::new(Self { id: info.id.clone(), name: if name.is_empty() { info.product.clone() } else { name }, dev: Mutex::new(Handle(dev)) }))
    }

    pub fn serial(&self) -> String {
        let a = match api() {
            Ok(a) => a,
            Err(_) => return String::new(),
        };
        let g = self.dev.lock().unwrap();
        unsafe {
            let p = (a.serial)(g.0);
            let s = cstr(p);
            if !p.is_null() {
                free(p as *mut c_void);
            }
            s
        }
    }

    fn storages(&self) -> Vec<(u32, String, u64, u64)> {
        let g = self.dev.lock().unwrap();
        let mut out = Vec::new();
        unsafe {
            let mut s = (*g.0).storage;
            while !s.is_null() {
                let st = &*s;
                let mut label = cstr(st.storage_description);
                if label.is_empty() {
                    label = format!("Storage {:08x}", st.id);
                }
                out.push((st.id, label.replace('/', "-"), st.max_capacity, st.free_space_in_bytes));
                s = st.next;
            }
        }
        out
    }

    fn children(&self, storage: u32, parent: u32) -> Result<Vec<Obj>> {
        let a = api()?;
        let g = self.dev.lock().unwrap();
        let mut out = Vec::new();
        unsafe {
            let head = (a.get_files)(g.0, storage, parent);
            let mut f = head;
            while !f.is_null() {
                let x = &*f;
                out.push(Obj { id: x.item_id, storage: x.storage_id, is_dir: x.filetype == FILETYPE_FOLDER, size: x.filesize, mtime: x.modificationdate, name: cstr(x.filename) });
                let next = x.next;
                (a.destroy_file)(f);
                f = next;
            }
            (a.clear_errors)(g.0);
        }
        Ok(out)
    }

    /// Resolve a path to (storage id, object id or ROOT, entry).
    fn resolve(&self, path: &str) -> Result<Option<(u32, u32, Option<Obj>)>> {
        let p = normalize(path);
        let mut parts = p.split('/').filter(|s| !s.is_empty());
        let Some(st_label) = parts.next() else {
            return Ok(Some((0, FILES_AND_FOLDERS_ROOT, None)));
        };
        let Some((sid, ..)) = self.storages().into_iter().find(|s| s.1 == st_label) else {
            return Ok(None);
        };
        let mut cur = FILES_AND_FOLDERS_ROOT;
        let mut obj = None;
        for part in parts {
            let kids = self.children(sid, cur)?;
            match kids.into_iter().find(|k| k.name == part) {
                Some(k) => {
                    cur = k.id;
                    obj = Some(k);
                }
                None => return Ok(None),
            }
        }
        Ok(Some((sid, cur, obj)))
    }

    fn entry(path: &str, o: &Obj) -> FileEntry {
        FileEntry { name: o.name.clone(), path: path.to_string(), is_dir: o.is_dir, is_symlink: false, size: o.size, mtime: o.mtime, mode: if o.is_dir { 0o040755 } else { 0o100644 } }
    }
}

impl Drop for MtpFs {
    fn drop(&mut self) {
        if let Ok(a) = api() {
            let g = self.dev.lock().unwrap();
            unsafe { (a.release)(g.0) };
        }
    }
}

/// An unnamed temp file (C24: no predictable path another user could pre-create).
fn tmp_fd_file() -> Result<std::fs::File> {
    Ok(tempfile::tempfile()?)
}

#[cfg(unix)]
fn raw_fd(f: &std::fs::File) -> c_int {
    use std::os::unix::io::AsRawFd;
    f.as_raw_fd()
}
#[cfg(not(unix))]
fn raw_fd(_f: &std::fs::File) -> c_int {
    -1
}

impl PhoneFs for MtpFs {
    fn id(&self) -> String {
        self.id.clone()
    }

    fn list(&self, dir: &str) -> Result<Vec<FileEntry>> {
        let d = normalize(dir);
        if d == "/" {
            return Ok(self
                .storages()
                .into_iter()
                .map(|(_, label, _, _)| FileEntry { path: format!("/{label}"), name: label, is_dir: true, is_symlink: false, size: 0, mtime: 0, mode: 0o040755 })
                .collect());
        }
        let (sid, oid, _) = self.resolve(&d)?.ok_or_else(|| CoreError::device(format!("{d}: No such file or directory")))?;
        Ok(self.children(sid, oid)?.iter().map(|o| Self::entry(&join(&d, &o.name), o)).collect())
    }

    fn stat(&self, path: &str) -> Result<Option<FileEntry>> {
        let p = normalize(path);
        match self.resolve(&p)? {
            None => Ok(None),
            Some((_, _, Some(o))) => Ok(Some(Self::entry(&p, &o))),
            Some((_, _, None)) => Ok(Some(FileEntry { name: basename(&p), path: p, is_dir: true, is_symlink: false, size: 0, mtime: 0, mode: 0o040755 })),
        }
    }

    fn read_to(&self, path: &str, w: &mut dyn std::io::Write, progress: Progress) -> Result<u64> {
        let a = api()?;
        let (_, oid, o) = self.resolve(path)?.ok_or_else(|| CoreError::device("No such file or directory"))?;
        let size = o.map(|o| o.size);
        let mut f = tmp_fd_file()?;
        let rc = {
            let g = self.dev.lock().unwrap();
            unsafe { (a.get_to_fd)(g.0, oid, raw_fd(&f), std::ptr::null(), std::ptr::null()) }
        };
        if rc != 0 {
            return Err(CoreError::device("MTP read failed"));
        }
        use std::io::Seek;
        f.seek(std::io::SeekFrom::Start(0))?;
        let n = std::io::copy(&mut f, w)?;
        progress(n, size);
        Ok(n)
    }

    fn write_from(&self, path: &str, r: &mut dyn std::io::Read, _size: Option<u64>, mtime: i64, progress: Progress) -> Result<u64> {
        let a = api()?;
        let p = normalize(path);
        // C15: send the new object first and delete the old one only after that
        // worked (MTP allows two objects with one name in a folder).
        let old = match self.resolve(&p)? {
            Some((_, oid, Some(o))) if !o.is_dir => Some(oid),
            Some((_, _, Some(_))) => return Err(CoreError::device("a folder with that name exists")),
            _ => None,
        };
        let (sid, parent_id, _) = self.resolve(&parent(&p))?.ok_or_else(|| CoreError::device("parent folder missing"))?;
        let mut f = tmp_fd_file()?;
        let n = std::io::copy(r, &mut f)?;
        use std::io::Seek;
        f.seek(std::io::SeekFrom::Start(0))?;
        let name = CString::new(basename(&p)).map_err(CoreError::parse)?;
        let rc = unsafe {
            let meta = (a.new_file)();
            (*meta).filename = libc_strdup(name.as_ptr());
            (*meta).filesize = n;
            (*meta).parent_id = parent_id;
            (*meta).storage_id = sid;
            (*meta).modificationdate = mtime;
            (*meta).filetype = 44; // LIBMTP_FILETYPE_UNKNOWN
            let g = self.dev.lock().unwrap();
            let rc = (a.send_from_fd)(g.0, raw_fd(&f), meta, std::ptr::null(), std::ptr::null());
            (a.destroy_file)(meta);
            rc
        };
        if rc != 0 {
            return Err(CoreError::device("MTP write failed"));
        }
        if let Some(oid) = old {
            let rc = unsafe {
                let g = self.dev.lock().unwrap();
                (a.delete)(g.0, oid)
            };
            if rc != 0 {
                log::warn!("MTP: new {p} written but the old copy could not be removed");
            }
        }
        progress(n, Some(n));
        Ok(n)
    }

    fn mkdir(&self, path: &str) -> Result<()> {
        let a = api()?;
        let p = normalize(path);
        if self.exists(&p) {
            return Ok(());
        }
        let par = parent(&p);
        if !self.exists(&par) {
            self.mkdir(&par)?;
        }
        let (sid, pid, _) = self.resolve(&par)?.ok_or_else(|| CoreError::device("parent folder missing"))?;
        let name = CString::new(basename(&p)).map_err(CoreError::parse)?;
        let id = unsafe {
            let g = self.dev.lock().unwrap();
            (a.create_folder)(g.0, libc_strdup(name.as_ptr()), pid, sid)
        };
        if id == 0 {
            return Err(CoreError::device("MTP create folder failed"));
        }
        Ok(())
    }

    fn rename(&self, from: &str, to: &str) -> Result<()> {
        let a = api()?;
        if parent(from) != parent(to) {
            return Err(CoreError::unsupported("MTP can only rename within a folder"));
        }
        let (_, _, o) = self.resolve(from)?.ok_or_else(|| CoreError::device("No such file or directory"))?;
        let o = o.ok_or_else(|| CoreError::device("can't rename a storage"))?;
        let name = CString::new(basename(to)).map_err(CoreError::parse)?;
        let rc = unsafe {
            let meta = (a.new_file)();
            (*meta).item_id = o.id;
            (*meta).storage_id = o.storage;
            (*meta).filetype = if o.is_dir { FILETYPE_FOLDER } else { 44 };
            let g = self.dev.lock().unwrap();
            let rc = (a.set_name)(g.0, meta, name.as_ptr());
            (a.destroy_file)(meta);
            rc
        };
        if rc != 0 {
            return Err(CoreError::device("MTP rename failed"));
        }
        Ok(())
    }

    fn move_replace(&self, from: &str, to: &str) -> Result<()> {
        // C15: check the rename can work before removing the target.
        if parent(from) != parent(to) {
            return Err(CoreError::unsupported("MTP can only rename within a folder"));
        }
        let _ = self.delete(to);
        self.rename(from, to)
    }

    fn copy(&self, from: &str, to: &str) -> Result<()> {
        let mut buf = Vec::new();
        self.read_to(from, &mut buf, &mut |_, _| true)?;
        self.write_from(to, &mut buf.as_slice(), Some(buf.len() as u64), crate::db::now(), &mut |_, _| true).map(|_| ())
    }

    fn delete(&self, path: &str) -> Result<()> {
        let a = api()?;
        let (_, oid, o) = self.resolve(path)?.ok_or_else(|| CoreError::device("No such file or directory"))?;
        if o.is_none() {
            return Err(CoreError::device("refusing to delete a storage root"));
        }
        let rc = unsafe {
            let g = self.dev.lock().unwrap();
            (a.delete)(g.0, oid)
        };
        if rc != 0 {
            return Err(CoreError::device("MTP delete failed (folders must be empty on some devices)"));
        }
        Ok(())
    }
}

extern "C" {
    #[link_name = "strdup"]
    fn libc_strdup(s: *const c_char) -> *mut c_char;
}

#[cfg(test)]
mod tests {
    #[test]
    fn struct_layouts_match_libmtp_on_64bit() {
        // Offsets from libmtp.h on LP64.
        assert_eq!(std::mem::size_of::<super::DeviceEntry>(), 32);
        assert_eq!(std::mem::size_of::<super::RawDevice>(), 40);
        assert_eq!(std::mem::offset_of!(super::MtpDevice, storage), 24);
        assert_eq!(std::mem::offset_of!(super::DeviceStorage, max_capacity), 16);
        assert_eq!(std::mem::offset_of!(super::DeviceStorage, next), 56);
        assert_eq!(std::mem::offset_of!(super::MtpFile, filename), 16);
        assert_eq!(std::mem::offset_of!(super::MtpFile, filesize), 24);
        assert_eq!(std::mem::offset_of!(super::MtpFile, next), 48);
    }

    #[test]
    fn detect_without_libmtp_is_an_error_not_a_crash() {
        // Either libmtp is installed (returns a list) or we get Unsupported.
        let _ = super::detect();
    }
}
