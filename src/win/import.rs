// src/win/import.rs
//
// Sub-system: reading a session archive for Import session.
//
// Public API, in full:
//
//   size_of(path) -> u64
//                    the file's length; 0 when it cannot be stat'd, so a
//                    vanished file reads as "at most 0 bytes" and is then
//                    refused by the read below, not waved through
//   read_archive(path, limit) -> Result<String, String>
//                    the whole file as UTF-8 text, or the reason it could
//                    not be read; `limit` is the most bytes read, and a
//                    file past it is an Err, never a truncated Ok
//
// The app never names a file: `app::handle_import_file_read` takes the
// text or the reason and decides. Parsing is rho's; this only moves bytes.
// Every error is the OS's words plus the path, so the operator can act.

use std::io::Read;
use std::path::Path;

pub(super) fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// Reads at most `limit` bytes (`None` is no limit: an import this app
/// cannot size is one it will refuse elsewhere anyway). A file one byte
/// past the limit is refused whole: a half archive is a corrupt one, and
/// rho would say so at record N - better to say it here, before sending.
pub(super) fn read_archive(path: &Path, limit: Option<u64>) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("cannot open: {e}"))?;
    let mut text = String::new();
    let read = match limit {
        Some(max) => file.take(max + 1).read_to_string(&mut text),
        None => file.take(u64::MAX).read_to_string(&mut text),
    };
    read.map_err(|e| format!("cannot read: {e}"))?;
    if text.len() as u64 > limit.unwrap_or(u64::MAX) {
        return Err(format!(
            "the file is larger than this rho imports ({})",
            limit.unwrap_or(0)
        ));
    }
    Ok(text)
}
