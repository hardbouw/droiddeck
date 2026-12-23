//! Starting and stopping DroidDeck's private adb server (port 5038), and running
//! the bundled `adb` binary for the few things the native client doesn't do
//! (install, pair, connect).

use super::AdbClient;
use crate::error::{CoreError, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// DroidDeck's private adb server port. Never 5037, so a system adb is left alone.
pub const DROIDDECK_ADB_PORT: u16 = 5038;

#[derive(Debug)]
pub struct AdbServer {
    pub adb_path: PathBuf,
    pub port: u16,
    started: bool,
}

/// Search order for the adb binary:
/// 1. `DROIDDECK_ADB` env var
/// 2. `platform-tools/adb` next to the running executable, or in `../Resources` (Mac app bundle)
/// 3. `vendor/platform-tools/adb` in the current dir or any parent (dev checkouts)
/// 4. `$ANDROID_HOME/platform-tools/adb`, `~/Library/Android/sdk/platform-tools/adb`,
///    `~/.local/share/droiddeck/platform-tools/adb` (linux/install.sh) and, on Linux,
///    `/usr/share/droiddeck/platform-tools/adb` (the RPM; also found as `../share/droiddeck` above)
/// 5. `adb` on PATH
pub fn find_adb() -> Result<PathBuf> {
    let exe_name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("DROIDDECK_ADB") {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("platform-tools").join(exe_name));
            candidates.push(dir.join("../Resources/platform-tools").join(exe_name));
            candidates.push(dir.join("../share/droiddeck/platform-tools").join(exe_name));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let mut d: Option<&Path> = Some(cwd.as_path());
        while let Some(dir) = d {
            candidates.push(dir.join("vendor/platform-tools").join(exe_name));
            d = dir.parent();
        }
    }
    if let Some(dir) = option_env!("CARGO_MANIFEST_DIR") {
        candidates.push(Path::new(dir).join("../vendor/platform-tools").join(exe_name));
    }
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(h) = std::env::var(var) {
            candidates.push(Path::new(&h).join("platform-tools").join(exe_name));
        }
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join("Library/Android/sdk/platform-tools").join(exe_name));
        candidates.push(home.join("Android/Sdk/platform-tools").join(exe_name));
        candidates.push(home.join(".local/share/droiddeck/platform-tools").join(exe_name));
    }
    // The Fedora RPM's copy (when the binary isn't the one in /usr/bin, e.g. a ~/.local build).
    if cfg!(target_os = "linux") {
        candidates.push(PathBuf::from("/usr/share/droiddeck/platform-tools").join(exe_name));
    }
    if let Ok(path) = std::env::var("PATH") {
        for d in std::env::split_paths(&path) {
            candidates.push(d.join(exe_name));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| CoreError::AdbMissing { msg: "run scripts/fetch-platform-tools.sh or set DROIDDECK_ADB".into() })
}

impl AdbServer {
    pub fn new(adb_path: PathBuf, port: u16) -> Self {
        Self { adb_path, port, started: false }
    }

    pub fn locate(port: u16) -> Result<Self> {
        Ok(Self::new(find_adb()?, port))
    }

    pub fn command(&self) -> Command {
        let mut c = Command::new(&self.adb_path);
        c.env("ANDROID_ADB_SERVER_PORT", self.port.to_string());
        c.arg("-P").arg(self.port.to_string());
        c.stdin(Stdio::null());
        hide_console(&mut c);
        // Debug aid: DROIDDECK_ADB_TRACE=1 or a file named `adb-trace` in the
        // data dir turns on adb's own tracing (written to $TMPDIR/adb.<uid>.log).
        let trace_file = crate::db::default_data_dir().join("adb-trace");
        if std::env::var("DROIDDECK_ADB_TRACE").is_ok() || trace_file.exists() {
            c.env("ADB_TRACE", "all");
        }
        c
    }

    /// Start (or attach to) the server and wait until it answers.
    /// The `start-server` client is spawned without pipes (the daemon it forks
    /// would otherwise inherit them) and never waited on without a timeout.
    pub fn start(&mut self) -> Result<()> {
        let client = AdbClient::new(self.port);
        if client.server_version().is_ok() {
            self.started = true;
            return Ok(());
        }
        let mut child = Spawned::start(self)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut exit_err = None;
        while Instant::now() < deadline {
            if client.server_version().is_ok() {
                self.started = true;
                child.detach();
                return Ok(());
            }
            if let Some(code) = child.reap() {
                if code != 0 {
                    exit_err = Some(format!("adb start-server exited with status {code}"));
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        child.detach();
        // The daemon may still be waiting for macOS to allow USB access; the
        // tracker keeps retrying, so a later approval still works.
        self.started = true;
        Err(CoreError::adb(exit_err.unwrap_or_else(|| {
            "adb server is not answering yet. If macOS asked whether DroidDeck may access USB accessories, allow it.".into()
        })))
    }

    /// Stop the private server. Only ever touches our own port.
    pub fn stop(&mut self) {
        if !self.started {
            return;
        }
        let client = AdbClient::new(self.port);
        if client.host_command("host:kill").is_err() {
            let _ = self.command().arg("kill-server").output();
        }
        self.started = false;
    }

    /// Run the adb binary with arguments, returning stdout (or an error with stderr).
    pub fn run(&self, args: &[&str]) -> Result<String> {
        // C16: an adb command never blocks for ever (`connect` to a dead address,
        // a stuck install); 15 minutes fits a large APK over Wi-Fi.
        let out = run_with_deadline(self.command().args(args), Duration::from_secs(if args.contains(&"connect") { 20 } else { 900 }))
            .map_err(|e| CoreError::adb(format!("failed to run adb {}: {e}", args.first().unwrap_or(&""))))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        if !out.status.success() || stdout.contains("Failure [") || stdout.starts_with("failed to") {
            return Err(CoreError::adb(format!("adb {}: {}{}", args.join(" "), stdout.trim(), stderr.trim())));
        }
        Ok(stdout)
    }

    /// Forget about the running server without stopping it (for temporary handles).
    pub fn detach(mut self) {
        self.started = false;
    }

    /// Record that the server on our port is running (started by another handle).
    pub fn mark_started(&mut self) {
        self.started = true;
    }

    pub fn is_started(&self) -> bool {
        self.started
    }
}

impl Drop for AdbServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The `adb start-server` client process.
///
/// Note (macOS 27): the adb daemon's USB enumeration blocks in IOServiceOpen
/// until macOS has allowed USB accessory access for the *responsible* app.
/// When DroidDeck starts adb, that is DroidDeck, so the first launch may wait
/// for the user to approve the system prompt. We therefore never block on the
/// client and keep polling the server instead.
struct Spawned(std::process::Child);

impl Spawned {
    fn start(server: &AdbServer) -> Result<Self> {
        let child = server
            .command()
            .arg("start-server")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| CoreError::adb(format!("failed to run {}: {e}", server.adb_path.display())))?;
        Ok(Spawned(child))
    }

    /// Returns the exit code if the process has finished.
    fn reap(&mut self) -> Option<i32> {
        self.0.try_wait().ok().flatten().map(|s| s.code().unwrap_or(-1))
    }

    fn detach(self) {
        // Let a slow client finish on its own; reap it in the background.
        let mut c = self.0;
        std::thread::spawn(move || {
            let _ = c.wait();
        });
    }
}

/// Windows opens a console window for every command-line program a window app runs.
pub fn hide_console(c: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = c;
}

/// `Command::output` with a deadline: the child is killed when it runs too long.
pub fn run_with_deadline(cmd: &mut std::process::Command, limit: Duration) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let t1 = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(s) = so.as_mut() {
            let _ = s.read_to_end(&mut v);
        }
        v
    });
    let t2 = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(s) = se.as_mut() {
            let _ = s.read_to_end(&mut v);
        }
        v
    });
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, format!("timed out after {} s", limit.as_secs())));
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    Ok(std::process::Output { status, stdout: t1.join().unwrap_or_default(), stderr: t2.join().unwrap_or_default() })
}
