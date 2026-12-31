// ---------------------------------------------------------------------------
// SUB-SYSTEM: single instance (the floor's half of "one app, one window")
//
// Launching the app a second time - from Explorer, from "Open with", from
// a shortcut - should focus the window that is already open and, if a
// file was passed, open it THERE, not start a second process with a second
// window. This module is that handoff. It has two halves, run in order:
//
// PUBLIC API
//   instance::claim()  -> Claim        call first thing in run(). Either
//                                        this process is the first
//                                        (`Claim::First`, and the mutex is
//                                        held until the process exits) or
//                                        it is not (`Claim::Second`)
//   instance::handoff()                a Second calls this: find the First's
//                                        window and bring it forward. Then
//                                        the Second exits.
//
// The mechanism is two Win32 facts:
//
// - A NAMED MUTEX is the standard "is one already running" probe:
//   CreateMutexW returns ERROR_ALREADY_EXISTS in every process after the
//   first. The kernel closes it when the process exits, so a crash does
//   not leave a stale "running" flag - which is why a lock file is the
//   wrong tool here.
//
// - A second launch brings the First's window forward and exits. The
//   starter also hands over a launch PATH with WM_COPYDATA; rho has no
//   "open this file" verb, so that half is deliberately absent here.
//
// The window is found by CLASS name, not title: the title is the app's
// status, the class is the app.
//
// [PAIN] #31: COPYDATASTRUCT lives in Win32::System::DataExchange, not in
// UI::WindowsAndMessaging with WM_COPYDATA - its own Cargo feature. The
// compiler finds it; memory does not.
// ---------------------------------------------------------------------------

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
use windows::core::{PCWSTR, w};

/// Whether this process is the one that runs the window.
pub enum Claim {
    /// No other instance: run the window. Keep this value alive for the
    /// life of the process - its Drop closes the mutex handle, and a
    /// closed handle would let a third launch in.
    First(MutexGuard),
    /// Another instance is running. Do not make a window; hand off and exit.
    Second,
}

/// The name of the window class and of the mutex: one app, one of each.
/// `pub(super)`: win/mod.rs registers the class under the same name the
/// handoff searches for - [PAIN] #44: the two used to be spelled in two
/// files, and a rename of one would have silently broken the handoff.
pub(super) const CLASS: PCWSTR = w!("RhoWin32");
const MUTEX: PCWSTR = w!("Local\\RhoWin32.SingleInstance");

/// An owned mutex handle. Closes on drop.
///
/// [PAIN] #44: `Claim::First` carried a bare HANDLE with
/// `#[allow(dead_code)]` on it - so "held for the life of the process"
/// was true only because nothing ever dropped it on purpose. The guard
/// makes it a property of the type.
pub struct MutexGuard(#[allow(dead_code)] HANDLE);

impl Drop for MutexGuard {
    fn drop(&mut self) {
        // A null handle (the "could not even ask" fallback) is not
        // ours to close.
        if !self.0.is_invalid() {
            // SAFETY: the handle came from CreateMutexW in `claim`; closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// Call before anything else in `run()` - unless the launch is isolated,
/// which claims nothing at all (`run` decides, and skips this call).
pub fn claim() -> Claim {
    // SAFETY: plain Win32 call; no security attributes; not initially owned
    // (ownership is not what is being asked - existence is).
    match unsafe { CreateMutexW(None, false, MUTEX) } {
        Ok(handle) => {
            // CreateMutexW succeeds even when the mutex already existed; the
            // error code says which. (GetLastError semantics: the Result
            // carries it.)
            // SAFETY: plain Win32 call; reads the thread's last error.
            if unsafe { windows::Win32::Foundation::GetLastError() } == ERROR_ALREADY_EXISTS {
                // The mutex existed: this handle is ours to close, and
                // nothing else will. (It used to leak one handle per
                // second launch.)
                // SAFETY: plain Win32 call; the handle is valid and ours.
                let _ = unsafe { CloseHandle(handle) };
                Claim::Second
            } else {
                Claim::First(MutexGuard(handle))
            }
        }
        Err(_) => {
            // Cannot even ask: the honest choice is to run as the first
            // rather than refuse to start.
            Claim::First(MutexGuard(HANDLE::default()))
        }
    }
}

/// A `Second` sends `path` to the `First`'s window and asks it forward.
/// Returns false if no window was found (the First is mid-shutdown, say):
/// the caller may then choose to run as a First after all.
pub fn handoff() -> bool {
    // SAFETY: plain Win32 call.
    let Ok(hwnd) = (unsafe { FindWindowW(CLASS, PCWSTR::null()) }) else {
        return false;
    };
    // Bring the First forward. There is no payload: rho has no "open this
    // file" verb, and a second launch means "show me the window".
    // SAFETY: plain Win32 call on a window we just found.
    let _ = unsafe { SetForegroundWindow(hwnd) };
    true
    // The WM_COPYDATA path the starter uses to hand over a launch path
    // is deliberately absent: nothing to hand over.
}
