// src/win/clipboard.rs
//
// Sub-system: the Win32 clipboard floor. Reads and writes UTF-16 Unicode
// text (`CF_UNICODETEXT`), normalizing CRLF/CR on read and writing CRLF
// on copy so pasted text round-trips cleanly with every Windows app.
//
// RAII guard ensures `CloseClipboard` runs on every exit path, including
// errors. On `SetClipboardData` failure, ownership of the `HGLOBAL` stays
// with us and we call `GlobalFree`; on success, Windows owns it and we
// MUST NOT free it.

use windows::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;

struct ClipboardGuard;

impl ClipboardGuard {
    /// Open the clipboard, retrying briefly. Another process may hold it
    /// for a few milliseconds - a copy in another window, the harness
    /// emptying it, a clipboard manager - and `OpenClipboard` fails at
    /// once rather than waiting. Ten tries over ~100 ms is the idiom;
    /// past that the clipboard really is busy, and `None` says so.
    fn open(hwnd: HWND) -> Option<Self> {
        for attempt in 0..10 {
            // SAFETY: plain Win32 call; hwnd is a valid window handle.
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Self);
            }
            if attempt < 9 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        None
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: only constructed after a successful `OpenClipboard`.
        let _ = unsafe { CloseClipboard() };
    }
}

/// Write `text` to the Windows clipboard as `CF_UNICODETEXT` (with CRLF
/// line endings). Returns `false` if the clipboard is busy or allocation fails.
pub(super) fn write_text(hwnd: HWND, text: &str) -> bool {
    let _guard = match ClipboardGuard::open(hwnd) {
        Some(g) => g,
        None => return false,
    };
    let normalized = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let mut utf16: Vec<u16> = normalized.encode_utf16().collect();
    utf16.push(0);
    let bytes = utf16.len() * size_of::<u16>();

    // SAFETY: plain Win32 clipboard sequence; `EmptyClipboard` is called
    // while we hold the open clipboard, and `GlobalAlloc` is sized for the
    // full NUL-terminated UTF-16 buffer.
    unsafe {
        if EmptyClipboard().is_err() {
            return false;
        }
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
        let _ = GlobalUnlock(hmem);
        let handle = windows::Win32::Foundation::HANDLE(hmem.0);
        if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(handle)).is_err() {
            // Transfer failed: we still own the allocation.
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        // Ownership transferred to the OS; do NOT free `hmem`.
        true
    }
}

/// Read UTF-16 text from the Windows clipboard, normalized to LF line
/// endings. Returns `None` if the clipboard is busy, empty, or holds no text.
pub(super) fn read_text(hwnd: HWND) -> Option<String> {
    let _guard = ClipboardGuard::open(hwnd)?;
    // SAFETY: plain Win32 clipboard read while we hold the open clipboard.
    unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let hmem = HGLOBAL(handle.0);
        let size_bytes = GlobalSize(hmem);
        if size_bytes < size_of::<u16>() {
            return None;
        }
        let ptr = GlobalLock(hmem) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let max_units = size_bytes / size_of::<u16>();
        let slice = std::slice::from_raw_parts(ptr, max_units);
        let len = slice.iter().position(|&u| u == 0).unwrap_or(max_units);
        let text = String::from_utf16_lossy(&slice[..len]);
        let _ = GlobalUnlock(hmem);
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        Some(normalized)
    }
}
