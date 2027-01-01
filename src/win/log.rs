// src/win/log.rs
//
// Sub-system: the window's log. A GUI-subsystem process has no stdout and
// no stderr - `eprintln!` in release goes nowhere, and anything that DOES
// open a console (a wrapper, a debugger, `AttachConsole`) shows an empty
// console window that steals focus. So the floor's diagnostics go to a
// file, and nothing here ever touches a console.
//
// Public API, in full:
//
//   log(line)     append one line to the log, with a timestamp
//
// The file is `%LOCALAPPDATA%\rho-win32\window.log`; if that cannot be
// had, nothing is written - a log must never be the reason the window
// fails. Rotated once when it passes 1 MiB: `window.log` becomes
// `window.old.log`, overwriting the previous old.

use std::io::Write;
use std::sync::Mutex;

/// The one file, opened lazily and kept for the process's life.
static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);

/// Where the log lives: `%LOCALAPPDATA%\rho-win32\window.log`.
fn path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let dir = std::path::Path::new(&base).join("rho-win32");
    Some(dir.join("window.log"))
}

const ROTATE_AT: u64 = 1024 * 1024;

/// Append one line. Best effort: a failure is swallowed, because there is
/// nowhere left to report it.
pub(super) fn log(line: &str) {
    let Ok(mut guard) = FILE.lock() else {
        return;
    };
    if guard.is_none() {
        let Some(p) = path() else {
            return;
        };
        let Some(dir) = p.parent() else {
            return;
        };
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
        // Rotate: an oversized log is a dead log.
        if let Ok(meta) = std::fs::metadata(&p)
            && meta.len() > ROTATE_AT
        {
            let old = dir.join("window.old.log");
            let _ = std::fs::rename(&p, old);
        }
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
        {
            Ok(f) => *guard = Some(f),
            Err(_) => return,
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let Some(f) = guard.as_mut() else {
        return;
    };
    let _ = writeln!(f, "{stamp} {line}");
    let _ = f.flush();
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// The path is under LOCALAPPDATA and named for the window, never
    /// rho's own `logs/rho.log`.
    #[test]
    fn the_log_lives_under_local_appdata_named_for_the_window() {
        let p = path().expect("LOCALAPPDATA is set on any Windows session");
        let s = p.to_string_lossy().replace(char::from(92), "/");
        assert!(s.ends_with("rho-win32/window.log"), "{s}");
        assert!(!p.to_string_lossy().contains("rho.log"));
    }
}
