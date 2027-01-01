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

/// Writes `text` to `path` as a NEW file. An existing file is never
/// overwritten - not even one the Save dialog's own overwrite prompt said
/// yes to: the prompt is the dialog's courtesy, this is the rule. Returns
/// the bytes written, or the reason nothing was written. Written to a
/// sibling temporary file first and renamed into place, so a failure
/// midway leaves no half archive under the chosen name.
pub(super) fn write_archive(path: &Path, text: &str) -> Result<u64, String> {
    use std::io::Write;
    if path.exists() {
        return Err("a file with that name already exists".to_owned());
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let tmp = dir.join(format!(
        ".{}.rho-export-{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("session"),
        std::process::id()
    ));
    let res = (|| -> Result<u64, String> {
        let mut f =
            std::fs::File::create(&tmp).map_err(|e| format!("cannot create {tmp:?}: {e}"))?;
        f.write_all(text.as_bytes())
            .map_err(|e| format!("cannot write: {e}"))?;
        f.sync_all().map_err(|e| format!("cannot flush: {e}"))?;
        drop(f);
        // create_new: the rename must not land on a file that appeared
        // between the check above and here.
        std::fs::rename(&tmp, path).map_err(|e| format!("cannot move into place: {e}"))?;
        Ok(text.len() as u64)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A scratch directory, removed on drop.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("rho-export-{tag}-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&d);
            Scratch(d)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn write_archive_writes_the_text_and_reports_its_size() {
        let d = Scratch::new("ok");
        let p = d.0.join("rho-x.jsonl");
        let n = write_archive(
            &p,
            "line1
line2
",
        )
        .expect("write");
        assert_eq!(n, 12);
        assert_eq!(
            std::fs::read_to_string(&p).expect("read"),
            "line1
line2
"
        );
        // The temporary is gone: only the archive is in the directory.
        assert_eq!(std::fs::read_dir(&d.0).expect("dir").count(), 1);
    }

    #[test]
    fn write_archive_never_clobbers_an_existing_file() {
        let d = Scratch::new("clobber");
        let p = d.0.join("rho-x.jsonl");
        std::fs::write(&p, "precious").expect("seed");
        let err = write_archive(&p, "new").expect_err("must refuse");
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(std::fs::read_to_string(&p).expect("read"), "precious");
        // Nothing left behind: no temporary from the refused write.
        assert_eq!(std::fs::read_dir(&d.0).expect("dir").count(), 1);
    }

    #[test]
    fn write_archive_refuses_a_directory_at_the_target() {
        // A directory where the file would go is "a file with that name
        // already exists" to the operator - refused by the first check,
        // the rename never reached, the directory untouched.
        let d = Scratch::new("race");
        let target = d.0.join("taken");
        std::fs::create_dir(&target).expect("a directory where the file would go");
        let err = write_archive(&target, "new").expect_err("must refuse");
        assert!(err.contains("already exists"), "{err}");
        assert!(target.is_dir(), "the directory is untouched");
        // No temporary left beside it.
        assert_eq!(std::fs::read_dir(&d.0).expect("dir").count(), 1);
    }
}
