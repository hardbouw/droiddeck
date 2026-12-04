//! App manager over adb: install/update (`adb install -r`), list, uninstall, back up APKs.

use crate::adb::proto::shell_quote;
use crate::adb::{AdbClient, AdbServer};
use crate::error::{CoreError, Result};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AppInfo {
    pub package: String,
    /// Display name from the companion app; empty when unknown.
    pub label: String,
    pub apk_path: String,
    pub version_code: String,
    pub version_name: String,
    pub system: bool,
    /// 64x64 PNG from the companion app; empty when unknown.
    pub icon_png: Vec<u8>,
}

impl AppInfo {
    pub fn display_name(&self) -> &str {
        if self.label.is_empty() { &self.package } else { &self.label }
    }
}

/// Parse `pm list packages -f --show-versioncode` lines:
/// `package:/data/app/~~x==/com.foo-y==/base.apk=com.foo versionCode:123`
pub fn parse_pm_list(out: &str, system: bool) -> Vec<AppInfo> {
    let mut v: Vec<AppInfo> = out
        .lines()
        .filter_map(|l| {
            let l = l.trim().strip_prefix("package:")?;
            let (main, vc) = match l.rsplit_once(" versionCode:") {
                Some((m, v)) => (m, v.trim().to_string()),
                None => (l, String::new()),
            };
            // apk path may contain '=', package never does → split on the last '='
            let (apk, pkg) = main.rsplit_once('=')?;
            Some(AppInfo {
                package: pkg.to_string(),
                label: String::new(),
                apk_path: apk.to_string(),
                version_code: vc,
                version_name: String::new(),
                system,
                icon_png: vec![],
            })
        })
        .collect();
    v.sort_by(|a, b| a.package.cmp(&b.package));
    v
}

/// Parse `pm path <pkg>` → list of apk paths (base + splits).
pub fn parse_pm_path(out: &str) -> Vec<String> {
    out.lines().filter_map(|l| l.trim().strip_prefix("package:").map(|s| s.to_string())).collect()
}

/// Parse a versionName out of `dumpsys package <pkg>`.
pub fn parse_version_name(dumpsys: &str) -> Option<String> {
    dumpsys.lines().find_map(|l| l.trim().strip_prefix("versionName=").map(|s| s.to_string()))
}

pub fn list_apps(adb: &AdbClient, serial: &str, include_system: bool) -> Result<Vec<AppInfo>> {
    let mut apps = parse_pm_list(&adb.shell_ok(serial, "pm list packages -3 -f --show-versioncode")?, false);
    if include_system {
        apps.extend(parse_pm_list(&adb.shell_ok(serial, "pm list packages -s -f --show-versioncode")?, true));
    }
    Ok(apps)
}

/// Install an APK, or a folder of split APKs (as `backup` writes them) with
/// `install-multiple` (AP4).
pub fn install(server: &AdbServer, serial: &str, apk: &Path) -> Result<String> {
    // `--user current`: a plain `adb install` installs for every user on the phone,
    // which on Samsung includes the Dual Messenger profile and leaves a second copy.
    let out = if apk.is_dir() {
        let mut parts: Vec<String> = std::fs::read_dir(apk)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("apk")).unwrap_or(false))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if parts.is_empty() {
            return Err(CoreError::device(format!("{} holds no APK files", apk.display())));
        }
        parts.sort();
        let mut args = vec!["-s", serial, "install-multiple", "-r", "--user", "current"];
        args.extend(parts.iter().map(String::as_str));
        server.run(&args)?
    } else if apk.is_file() {
        server.run(&["-s", serial, "install", "-r", "--user", "current", &apk.to_string_lossy()])?
    } else {
        return Err(CoreError::device(format!("{} is not a file", apk.display())));
    };
    if out.contains("Success") {
        Ok(out.trim().to_string())
    } else {
        Err(CoreError::device(out.trim().to_string()))
    }
}

pub fn uninstall(adb: &AdbClient, serial: &str, package: &str) -> Result<()> {
    // `--user current`: without it `pm uninstall` removes the app for every user,
    // which on Samsung includes the Dual Messenger copy and its data.
    let out = adb.shell(serial, &format!("pm uninstall --user current {}", shell_quote(package)))?;
    let s = out.stdout_str();
    if s.contains("Success") {
        Ok(())
    } else {
        Err(CoreError::device(format!("uninstall failed: {}", s.trim())))
    }
}

/// Copy the APK(s) of `package` into `dest_dir`. Split APKs go into a folder.
pub fn backup(adb: &AdbClient, serial: &str, package: &str, dest_dir: &Path) -> Result<PathBuf> {
    let paths = parse_pm_path(&adb.shell_ok(serial, &format!("pm path {}", shell_quote(package)))?);
    if paths.is_empty() {
        return Err(CoreError::device(format!("{package} not found")));
    }
    std::fs::create_dir_all(dest_dir)?;
    if paths.len() == 1 {
        let out = dest_dir.join(format!("{package}.apk"));
        let mut s = adb.sync(serial)?;
        s.pull_file(&paths[0], &out, &mut |_, _| true)?;
        s.quit();
        Ok(out)
    } else {
        let dir = dest_dir.join(package);
        std::fs::create_dir_all(&dir)?;
        for p in &paths {
            let name = p.rsplit('/').next().unwrap_or("split.apk");
            let mut s = adb.sync(serial)?;
            s.pull_file(p, &dir.join(name), &mut |_, _| true)?;
            s.quit();
        }
        Ok(dir)
    }
}

pub fn launch(adb: &AdbClient, serial: &str, package: &str) -> Result<()> {
    adb.shell_ok(serial, &format!("monkey -p {} -c android.intent.category.LAUNCHER 1", shell_quote(package))).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pm_list() {
        let out = "package:/data/app/~~a1b2==/za.co.hbit.droiddeck-x9==/base.apk=za.co.hbit.droiddeck versionCode:7\n\
                   package:/data/app/com.weird=name-1/base.apk=com.weird versionCode:12\n\
                   package:/system/app/Foo/Foo.apk=com.foo\n";
        let apps = parse_pm_list(out, false);
        assert_eq!(apps.len(), 3);
        assert_eq!(apps[0].package, "com.foo");
        assert_eq!(apps[0].version_code, "");
        assert_eq!(apps[1].package, "com.weird");
        assert_eq!(apps[1].apk_path, "/data/app/com.weird=name-1/base.apk");
        assert_eq!(apps[2].version_code, "7");
    }

    #[test]
    fn pm_path_and_version() {
        assert_eq!(parse_pm_path("package:/a/base.apk\npackage:/a/split_config.arm64_v8a.apk\n").len(), 2);
        assert_eq!(parse_version_name("  versionCode=7 minSdk=26\n    versionName=0.3.1\n").as_deref(), Some("0.3.1"));
    }
}

/// Merge names/icons from the companion into the adb list. Apps only the
/// companion reports (no adb) are added as-is.
pub fn merge_labels(adb_list: Vec<AppInfo>, companion: Vec<AppInfo>) -> Vec<AppInfo> {
    let mut by_pkg: std::collections::HashMap<String, AppInfo> = companion.into_iter().map(|a| (a.package.clone(), a)).collect();
    let mut out: Vec<AppInfo> = adb_list
        .into_iter()
        .map(|mut a| {
            if let Some(c) = by_pkg.remove(&a.package) {
                a.label = c.label;
                a.version_name = c.version_name;
                a.icon_png = c.icon_png;
                if a.version_code.is_empty() {
                    a.version_code = c.version_code;
                }
            }
            a
        })
        .collect();
    out.extend(by_pkg.into_values());
    out.sort_by(|a, b| a.display_name().to_lowercase().cmp(&b.display_name().to_lowercase()));
    out
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    #[test]
    fn labels_merge_and_sort() {
        let adb = parse_pm_list("package:/a/base.apk=com.b versionCode:2\npackage:/b/base.apk=com.a versionCode:1\n", false);
        let comp = vec![AppInfo { package: "com.b".into(), label: "Alpha".into(), apk_path: String::new(), version_code: "2".into(), version_name: "2.0".into(), system: false, icon_png: vec![1] }];
        let m = merge_labels(adb, comp);
        assert_eq!(m[0].display_name(), "Alpha");
        assert_eq!(m[0].version_name, "2.0");
        assert_eq!(m[1].display_name(), "com.a");
    }
}

/// Packages with a launcher icon (`cmd package query-activities` output).
pub fn parse_launcher_packages(out: &str) -> std::collections::BTreeSet<String> {
    out.lines()
        .filter_map(|l| l.trim().strip_prefix("packageName=").map(|p| p.trim().to_string()))
        .collect()
}

pub fn launcher_packages(adb: &AdbClient, serial: &str) -> Result<std::collections::BTreeSet<String>> {
    let out = adb.shell_ok(serial, "cmd package query-activities --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER")?;
    let mut set = parse_launcher_packages(&out);
    if set.is_empty() {
        // --brief prints "package/activity" lines
        set = out.lines().filter_map(|l| l.trim().split('/').next()).filter(|p| p.contains('.') && !p.contains(' ')).map(|s| s.to_string()).collect();
    }
    Ok(set)
}

#[cfg(test)]
mod launcher_tests {
    #[test]
    fn launcher_parse() {
        let full = "  Activity #0:\n    packageName=com.whatsapp\n    name=.Main\n  Activity #1:\n    packageName=com.android.chrome\n";
        let s = super::parse_launcher_packages(full);
        assert!(s.contains("com.whatsapp") && s.contains("com.android.chrome"));
    }
}
