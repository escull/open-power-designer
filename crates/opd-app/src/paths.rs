// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the program keeps its files (Beta, 2026-11-15).
//!
//! Portable: a `data` folder next to the exe holds the component library, the settings, the auto-save and the projects,
//! and its `seed` folder the shipped core and material tables. Unzip anywhere and run; nothing is written elsewhere.
//! Without that folder the program behaves as before: `Documents\OpenPowerDesigner`. `--home <dir>` or `OPD_HOME` choose
//! a folder explicitly. After the Beta the library moves to a network share (`library=` in `settings.txt`) and the
//! projects to each user's own folder (`projects=`).

use std::path::PathBuf;

/// The folder the exe is in.
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(PathBuf::from)
}

/// `--home <dir>` or `OPD_HOME`.
fn explicit() -> Option<PathBuf> {
    std::env::args().skip_while(|a| a != "--home").nth(1).map(PathBuf::from).or_else(|| std::env::var_os("OPD_HOME").map(PathBuf::from))
}

/// The portable `data` folder next to the exe, if there is one.
pub fn portable_dir() -> Option<PathBuf> {
    exe_dir().map(|d| d.join("data")).filter(|d| d.is_dir())
}

/// The program's folder: explicit, else the portable `data` folder, else `Documents\OpenPowerDesigner`.
pub fn root() -> PathBuf {
    if let Some(p) = explicit() {
        return p;
    }
    if let Some(p) = portable_dir() {
        return p;
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
    home.join("Documents").join("OpenPowerDesigner")
}

/// One `key=value` line of `settings.txt` (in the program's folder).
pub fn setting(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(root().join("settings.txt")).ok()?;
    let prefix = format!("{key}=");
    text.lines().find_map(|l| l.strip_prefix(prefix.as_str())).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// The shipped core and material tables: `seed` in the program's folder, else next to the exe, else the repository's
/// `release/seed` above the exe (a `cargo run` build in `target/`).
pub fn seed_dir() -> Option<PathBuf> {
    let a = root().join("seed");
    if a.is_dir() {
        return Some(a);
    }
    let exe = exe_dir()?;
    Some(exe.join("seed")).filter(|d| d.is_dir()).or_else(|| exe.ancestors().map(|d| d.join("release/seed")).find(|d| d.is_dir()))
}
