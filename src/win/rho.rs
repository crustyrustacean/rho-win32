// src/win/rho.rs
//
// Sub-system: the rho subprocess. Spawn it, read its stdout on a thread,
// write requests to its stdin from the UI thread, kill it on the way out.
//
// Public API, in full:
//
//   Rho::spawn(hwnd)        start `rho` (RHO_PATH, else PATH) with piped
//                           stdio and start the reader threads. The
//                           threads post each stdout line to `hwnd` as
//                           MSG_RHO_LINE ([PAIN] #22]: the box is the
//                           message's; the arm takes it).
//   send(&mut self, line)   write one JSON-RPC line, flushed
//   kill(&mut self)         terminate and reap, idempotent
//
// Drop kills: nothing in this app wants rho to outlive the window, and
// rho-egui's lesson applies - `process::exit` would skip Drop and orphan
// the child with its pipes still open. Closing the window goes through
// WM_NCDESTROY, which drops the bundle, which drops this.
//
// Nothing here parses the protocol. Lines arrive as `String`s and the app
// (app/rpc.rs) decides what they mean; requests leave as `String`s the app
// built. The floor only moves bytes.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::HWND;

use super::bridge;

/// The program to run: `RHO_PATH` if set, else `rho` from the PATH.
pub(super) fn program() -> String {
    std::env::var("RHO_PATH").unwrap_or_else(|_| "rho".to_string())
}

/// A live rho child with its stdin writable and its stdout being read.
pub(super) struct Rho {
    child: Child,
    /// Shared with nothing today, but the writer must be reachable from
    /// the UI thread alone; the mutex is here so a future worker path
    /// cannot interleave two JSON lines.
    #[allow(dead_code, reason = "written by send(), which lands with Effect::Send")]
    stdin: Arc<Mutex<ChildStdin>>,
}

impl Drop for Rho {
    fn drop(&mut self) {
        self.kill();
    }
}

impl Rho {
    /// Spawn rho and start the readers. Errors are the OS's words, for the
    /// app to classify into an `Incident`.
    pub(super) fn spawn(hwnd: HWND) -> std::io::Result<Self> {
        let program = program();
        let mut child = Command::new(&program)
            .arg("--accept-external-provider")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // Piped above, so `take` succeeds on a successful spawn; a None
        // here would mean the OS lied, and the honest answer is an error.
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("rho stdin was not piped"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("rho stdout was not piped"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| std::io::Error::other("rho stderr was not piped"))?;

        // The handle as the plain number it is: HWND is a pointer in a
        // newtype, so it is not `Send` and cannot be captured by the thread.
        let hwnd = hwnd.0 as isize;

        // stdout: one line per message, then exactly one `None` at EOF.
        std::thread::spawn(move || {
            let hwnd = HWND(hwnd as *mut _);
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => {
                        // SAFETY: the handle was live at spawn; a dead window
                        // makes the post fail and leak one box ([PAIN] #22b).
                        unsafe { bridge::post_line(hwnd, Some(line)) };
                    }
                    Err(_) => break,
                }
            }
            // SAFETY: as above. The LAST post: the pipe is closed.
            unsafe { bridge::post_line(hwnd, None) };
        });

        // stderr: rho's diagnostics (warnings, budget info). Not the
        // protocol, so it goes to our own stderr and never wakes the loop.
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                match line {
                    Ok(line) => eprintln!("[rho] {line}"),
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            child,
            stdin: Arc::new(Mutex::new(stdin)),
        })
    }

    /// Write one line and flush. A broken pipe (rho exited) is an error
    /// the caller reports; it is not retried.
    #[allow(
        dead_code,
        reason = "the Effect::Send arm's call; lands with app/agent"
    )]
    pub(super) fn send(&mut self, line: &str) -> std::io::Result<()> {
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(stdin, "{line}")?;
        stdin.flush()
    }

    /// Terminate and reap. Idempotent: a second call on an exited child
    /// is a no-op.
    pub(super) fn kill(&mut self) {
        // `kill` errors only when the child is already gone; `wait` then
        // reaps it, and errors only if it was never ours.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
