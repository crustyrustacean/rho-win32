// src/win/bridge.rs
//
// Sub-system: the worker bridge. The one way a thread that is not the UI
// thread hands something to the window. The message loop is single-threaded,
// WndProc blocks the whole window, and there is no async runtime: anything
// that runs elsewhere posts its result home as a message.
//
// Public API, in full:
//
//   MSG_RHO_LINE     the message a rho reader thread posts (WM_APP + 1)
//   post_line(hwnd, line)   a reader thread's half: box the line, post it
//   take_line(lparam)       the arm's half: reclaim it, freeing the box
//
// [PAIN] #22: ownership crosses a C boundary as a raw pointer in an
// LPARAM. The reader boxes the line, `Box::into_raw` makes it a pointer,
// PostMessage carries it, and the arm MUST `take` it - which frees the box
// even when the bundle is gone and the line is refused. Two hazards, named:
//
//   (a) A message can arrive after WM_NCDESTROY. The arm still frees the
//       box; it just has no state to deliver to.
//   (b) PostMessageW to a destroyed window fails, and the box leaks.
//       Bounded: one box per in-flight line, at shutdown only. Said out
//       loud rather than hidden behind an Arc<AtomicBool> handshake.
//
// The payload is `Line`: `Text` is one stdout line, `Closed` is EOF - the
// pipe closed - and carries HOW rho left (its exit code and the tail of
// its stderr, which the reaper gathered before posting). The reader
// thread's last post is a `Closed`, once.

use crate::app::rpc::Exit;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// What a reader thread hands the window: one line, or the news that rho
/// left and how.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Line {
    Text(String),
    Closed(Exit),
}

/// The message a reader thread posts. WM_APP and up are the application's
/// own range: no window class, no control, and nothing in the OS sends it.
pub(super) const MSG_RHO_LINE: u32 = WM_APP + 1;

/// The reader's half: box `line` and post it to `hwnd`. Called from the
/// reader thread, which owns no reference to the window - `hwnd` is a
/// copy of the handle, carried as the plain number it is.
///
/// SAFETY: `hwnd` must be a handle that was live when the reader was
/// spawned. The window may have gone by the time this runs: the post then
/// fails and the box leaks ([PAIN] #22b), which is bounded and accepted.
pub(super) unsafe fn post_line(hwnd: HWND, line: Line) {
    let raw = Box::into_raw(Box::new(line));
    // SAFETY: plain Win32 call. On failure the box leaks ([PAIN] #22b).
    let _ = unsafe {
        PostMessageW(
            Some(hwnd),
            MSG_RHO_LINE,
            Default::default(),
            LPARAM(raw as isize),
        )
    };
}

/// The arm's half of [PAIN] #22: reclaims the line from MSG_RHO_LINE's
/// lParam, freeing the box. Call it for every message, deliverable or not
/// - or the box leaks.
///
/// SAFETY: `lparam` must be exactly the value a reader thread posted, and
/// `take_line` must be called exactly once per message.
pub(super) unsafe fn take_line(lparam: LPARAM) -> Option<Line> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: from Box::into_raw in `post_line`; freed here, once.
    Some(*unsafe { Box::from_raw(lparam.0 as *mut Line) })
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn take_reclaims_what_post_boxes() {
        // The boxing step without the PostMessage: a null lparam is "nothing
        // was posted", never a dereference.
        // SAFETY: a test with no message; a null lparam is the "nothing
        // posted" case and is never dereferenced.
        assert!(unsafe { take_line(LPARAM(0)) }.is_none());
        // A boxed payload round-trips through the raw pointer exactly as the
        // message carries it.
        let boxed = Box::into_raw(Box::new(Line::Text("line".to_owned())));
        // SAFETY: `boxed` is the pointer `Box::into_raw` just returned,
        // exactly what a posted lparam would carry; taken once.
        let taken = unsafe { take_line(LPARAM(boxed as isize)) };
        assert_eq!(taken, Some(Line::Text("line".to_owned())));
    }
}
