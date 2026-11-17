//! Pure parsing/encoding helpers for the adb host protocol and the sync protocol.
//! Everything here works on byte slices so it can be unit-tested with fixtures.

use crate::error::{CoreError, Result};

/// Encode a host-protocol request: 4 hex digits of length followed by the payload.
pub fn encode_request(req: &str) -> Vec<u8> {
    let mut v = format!("{:04x}", req.len()).into_bytes();
    v.extend_from_slice(req.as_bytes());
    v
}

/// Parse a 4-hex-digit length prefix.
pub fn parse_hex_len(b: &[u8]) -> Result<usize> {
    if b.len() < 4 {
        return Err(CoreError::parse("short length prefix"));
    }
    let s = std::str::from_utf8(&b[..4]).map_err(CoreError::parse)?;
    usize::from_str_radix(s, 16).map_err(|e| CoreError::parse(format!("bad hex length {s:?}: {e}")))
}

/// Split a buffer containing zero or more complete length-prefixed messages
/// (the `track-devices` stream format). Returns complete payloads and the
/// number of bytes consumed.
pub fn split_length_prefixed(buf: &[u8]) -> Result<(Vec<String>, usize)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while buf.len() - pos >= 4 {
        let len = parse_hex_len(&buf[pos..])?;
        if buf.len() - pos - 4 < len {
            break;
        }
        let payload = &buf[pos + 4..pos + 4 + len];
        out.push(String::from_utf8_lossy(payload).into_owned());
        pos += 4 + len;
    }
    Ok((out, pos))
}

/// Sync protocol request header: 4-byte id + little-endian u32 length.
pub fn sync_header(id: &[u8; 4], len: u32) -> [u8; 8] {
    let mut h = [0u8; 8];
    h[..4].copy_from_slice(id);
    h[4..].copy_from_slice(&len.to_le_bytes());
    h
}

pub fn sync_request(id: &[u8; 4], arg: &[u8]) -> Vec<u8> {
    let mut v = sync_header(id, arg.len() as u32).to_vec();
    v.extend_from_slice(arg);
    v
}

pub fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
pub fn le_u64(b: &[u8]) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[..8]);
    u64::from_le_bytes(a)
}
pub fn le_i64(b: &[u8]) -> i64 {
    le_u64(b) as i64
}

/// A directory entry or stat result from the sync protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStat {
    pub name: String,
    pub mode: u32,
    pub size: u64,
    pub mtime: i64,
}

impl SyncStat {
    pub fn is_dir(&self) -> bool {
        self.mode & 0o170000 == 0o040000
    }
    pub fn is_file(&self) -> bool {
        self.mode & 0o170000 == 0o100000
    }
    pub fn is_symlink(&self) -> bool {
        self.mode & 0o170000 == 0o120000
    }
    pub fn exists(&self) -> bool {
        self.mode != 0
    }
}

/// Size of the fixed part of a v1 DENT record (after the id): mode,size,time,namelen.
pub const DENT_V1_FIXED: usize = 16;
/// Size of the fixed part of a v2 DNT2 record (after the id).
pub const DENT_V2_FIXED: usize = 4 + 8 + 8 + 4 + 4 + 4 + 4 + 8 + 8 + 8 + 8 + 4;

/// Parse the body (after the 4-byte id) of a v1 DENT record.
/// Returns the entry and total bytes consumed (fixed + name).
pub fn parse_dent_v1(b: &[u8]) -> Result<Option<(SyncStat, usize)>> {
    if b.len() < DENT_V1_FIXED {
        return Ok(None);
    }
    let mode = le_u32(&b[0..]);
    let size = le_u32(&b[4..]) as u64;
    let mtime = le_u32(&b[8..]) as i64;
    let nlen = le_u32(&b[12..]) as usize;
    if b.len() < DENT_V1_FIXED + nlen {
        return Ok(None);
    }
    let name = String::from_utf8_lossy(&b[16..16 + nlen]).into_owned();
    Ok(Some((SyncStat { name, mode, size, mtime }, DENT_V1_FIXED + nlen)))
}

/// Parse the body (after the 4-byte id) of a v2 DNT2 record.
pub fn parse_dent_v2(b: &[u8]) -> Result<Option<(SyncStat, usize)>> {
    if b.len() < DENT_V2_FIXED {
        return Ok(None);
    }
    // error(4) dev(8) ino(8) mode(4) nlink(4) uid(4) gid(4) size(8) atime(8) mtime(8) ctime(8) namelen(4)
    let mode = le_u32(&b[20..]);
    let size = le_u64(&b[36..]);
    let mtime = le_i64(&b[52..]);
    let nlen = le_u32(&b[68..]) as usize;
    if b.len() < DENT_V2_FIXED + nlen {
        return Ok(None);
    }
    let name = String::from_utf8_lossy(&b[DENT_V2_FIXED..DENT_V2_FIXED + nlen]).into_owned();
    Ok(Some((SyncStat { name, mode, size, mtime }, DENT_V2_FIXED + nlen)))
}

/// Parse the 12-byte body of a v1 STAT reply (mode,size,time).
pub fn parse_stat_v1(b: &[u8]) -> Result<SyncStat> {
    if b.len() < 12 {
        return Err(CoreError::parse("short STAT reply"));
    }
    Ok(SyncStat { name: String::new(), mode: le_u32(b), size: le_u32(&b[4..]) as u64, mtime: le_u32(&b[8..]) as i64 })
}

/// Parse the body of a v2 STA2/LST2 reply (no name).
pub fn parse_stat_v2(b: &[u8]) -> Result<SyncStat> {
    if b.len() < 68 {
        return Err(CoreError::parse("short STA2 reply"));
    }
    let error = le_u32(b);
    if error != 0 {
        return Ok(SyncStat { name: String::new(), mode: 0, size: 0, mtime: 0 });
    }
    Ok(SyncStat { name: String::new(), mode: le_u32(&b[20..]), size: le_u64(&b[36..]), mtime: le_i64(&b[52..]) })
}

/// Shell protocol v2 packet ids.
pub const SHELL_STDIN: u8 = 0;
pub const SHELL_STDOUT: u8 = 1;
pub const SHELL_STDERR: u8 = 2;
pub const SHELL_EXIT: u8 = 3;
pub const SHELL_CLOSE_STDIN: u8 = 4;

/// Decode as many complete shell-v2 packets as are in `buf`.
/// Returns (packets, bytes consumed).
pub fn split_shell_v2(buf: &[u8]) -> (Vec<(u8, Vec<u8>)>, usize) {
    let mut out = Vec::new();
    let mut pos = 0;
    while buf.len() - pos >= 5 {
        let id = buf[pos];
        let len = le_u32(&buf[pos + 1..]) as usize;
        if buf.len() - pos - 5 < len {
            break;
        }
        out.push((id, buf[pos + 5..pos + 5 + len].to_vec()));
        pos += 5 + len;
    }
    (out, pos)
}

pub fn shell_v2_packet(id: u8, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(5 + data.len());
    v.push(id);
    v.extend_from_slice(&(data.len() as u32).to_le_bytes());
    v.extend_from_slice(data);
    v
}

/// Quote a string for the Android (mksh/toybox) shell.
pub fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_encoding() {
        assert_eq!(encode_request("host:version"), b"000chost:version".to_vec());
    }

    #[test]
    fn split_stream_partial() {
        let data = b"0005hello0003ab";
        let (msgs, used) = split_length_prefixed(data).unwrap();
        assert_eq!(msgs, vec!["hello".to_string()]);
        assert_eq!(used, 9);
    }

    #[test]
    fn split_stream_empty_message() {
        let (msgs, used) = split_length_prefixed(b"00000002ok").unwrap();
        assert_eq!(msgs, vec!["".to_string(), "ok".to_string()]);
        assert_eq!(used, 10);
    }

    #[test]
    fn dent_v1_roundtrip() {
        let mut b = Vec::new();
        b.extend_from_slice(&0o100644u32.to_le_bytes());
        b.extend_from_slice(&1234u32.to_le_bytes());
        b.extend_from_slice(&1_700_000_000u32.to_le_bytes());
        b.extend_from_slice(&5u32.to_le_bytes());
        b.extend_from_slice(b"a.txt");
        let (st, used) = parse_dent_v1(&b).unwrap().unwrap();
        assert_eq!(used, b.len());
        assert_eq!(st.name, "a.txt");
        assert!(st.is_file());
        assert_eq!(st.size, 1234);
    }

    #[test]
    fn dent_v2_parse() {
        let mut b = vec![0u8; DENT_V2_FIXED];
        b[20..24].copy_from_slice(&0o040755u32.to_le_bytes());
        b[36..44].copy_from_slice(&(5_000_000_000u64).to_le_bytes());
        b[52..60].copy_from_slice(&1_700_000_001i64.to_le_bytes());
        b[68..72].copy_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(b"DCIM");
        let (st, used) = parse_dent_v2(&b).unwrap().unwrap();
        assert_eq!(used, b.len());
        assert!(st.is_dir());
        assert_eq!(st.size, 5_000_000_000);
        assert_eq!(st.mtime, 1_700_000_001);
        assert_eq!(st.name, "DCIM");
    }

    #[test]
    fn shell_v2_split() {
        let mut b = shell_v2_packet(SHELL_STDOUT, b"hi\n");
        b.extend(shell_v2_packet(SHELL_EXIT, &[0]));
        b.extend_from_slice(&[1, 9, 0]);
        let (p, used) = split_shell_v2(&b);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0], (SHELL_STDOUT, b"hi\n".to_vec()));
        assert_eq!(p[1], (SHELL_EXIT, vec![0]));
        assert_eq!(used, b.len() - 3);
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
    }
}
