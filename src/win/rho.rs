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

use crate::app::rpc::Exit;

use super::{bridge, log};

/// The program to run: `RHO_PATH` if set, else `rho` from the PATH.
pub(super) fn program() -> String {
    std::env::var("RHO_PATH").unwrap_or_else(|_| "rho".to_string())
}

/// Spawn's command line, as one testable decision: the program, the
/// consent flag the floor always adds (rho-win32 cannot answer rho's
/// stdin prompt), then the user's own arguments in the order given.
pub(super) fn command_line(program: &str, launch_args: &[String]) -> Vec<String> {
    let mut out = vec![program.to_owned()];
    out.push("--accept-external-provider".to_owned());
    out.extend(launch_args.iter().cloned());
    out
}

/// Lines of rho's stderr kept for an exit report. Enough to hold a
/// clap error and its usage banner; not a wall.
const TAIL_LINES: usize = 20;

/// A live rho child with its stdin writable and its stdout being read.
pub(super) struct Rho {
    child: Arc<Mutex<Option<Child>>>,
    /// Written from the UI thread by `write()`; the mutex keeps each
    /// JSON line atomic if a worker path ever shares it.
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
    pub(super) fn spawn(hwnd: HWND, launch_args: &[String]) -> std::io::Result<Self> {
        let line = command_line(&program(), launch_args);
        let mut child = Command::new(&line[0])
            .args(&line[1..])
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

        // stderr: rho's diagnostics (warnings, budget info, and the one
        // place a child that dies before `ready` says why). Not the
        // protocol, so it never wakes the loop: each line goes to the log,
        // and the last few are kept in a ring for the reaper to quote if
        // rho leaves abnormally. The ring is shared with the reaper below.
        let tail: Arc<Mutex<std::collections::VecDeque<String>>> = Arc::new(Mutex::new(
            std::collections::VecDeque::with_capacity(TAIL_LINES + 1),
        ));
        let stderr_tail = Arc::clone(&tail);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                match line {
                    Ok(line) => {
                        log::log(&format!("[rho] {line}"));
                        let Ok(mut t) = stderr_tail.lock() else {
                            continue;
                        };
                        if t.len() == TAIL_LINES {
                            t.pop_front();
                        }
                        t.push_back(line);
                    }
                    Err(_) => break,
                }
            }
        });

        // stdout: one line per message, then EOF. At EOF the REAPER takes
        // over: it waits for the exit code (rho may still be shutting
        // down), gathers the stderr tail, and posts the one `Closed`.
        let child = Arc::new(Mutex::new(Some(child)));
        let reaper_child = Arc::clone(&child);
        std::thread::spawn(move || {
            let hwnd = HWND(hwnd as *mut _);
            for line in BufReader::new(stdout).lines() {
                match line {
                    Ok(line) => {
                        // SAFETY: the handle was live at spawn; a dead window
                        // makes the post fail and leak one box ([PAIN] #22b]).
                        unsafe { bridge::post_line(hwnd, bridge::Line::Text(line)) };
                    }
                    Err(_) => break,
                }
            }
            // The pipe is closed. Reap: take the child (once - `kill` may
            // have taken it first, on the way out), wait for its status.
            let code = reaper_child
                .lock()
                .ok()
                .and_then(|mut guard| guard.take())
                .and_then(|mut c| c.wait().ok())
                .and_then(|s| s.code());
            let stderr_tail = tail
                .lock()
                .map(|t| t.iter().cloned().collect())
                .unwrap_or_default();
            log::log(&format!(
                "rho exited: code={code:?} stderr_tail={stderr_tail:?}"
            ));
            // SAFETY: as above. The LAST post: the pipe is closed.
            unsafe { bridge::post_line(hwnd, bridge::Line::Closed(Exit { code, stderr_tail })) };
        });

        Ok(Self {
            child,
            stdin: Arc::new(Mutex::new(stdin)),
        })
    }

    /// Write one line and flush. A broken pipe (rho exited) is an error
    /// the caller reports; it is not retried. `&self`: stdin is shared
    /// with nothing, but the mutex makes the write atomic regardless.
    pub(super) fn write(&self, line: &str) -> std::io::Result<()> {
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(stdin, "{line}")?;
        stdin.flush()
    }

    /// Terminate and reap. Idempotent: a second call on an exited child
    /// is a no-op.
    pub(super) fn kill(&mut self) {
        // Take the child (the reaper may have taken it first - then there
        // is nothing to kill). `kill` errors only when the child is already
        // gone; `wait` then reaps it, and errors only if it was never ours.
        let taken = self.child.lock().ok().and_then(|mut g| g.take());
        if let Some(mut c) = taken {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod command_line_tests {
    use super::*;

    #[test]
    fn the_command_line_is_program_consent_then_args() {
        let line = command_line(
            "rho.exe",
            &["--compact".to_owned(), "--model".to_owned(), "m".to_owned()],
        );
        assert_eq!(
            line,
            vec![
                "rho.exe".to_owned(),
                "--accept-external-provider".to_owned(),
                "--compact".to_owned(),
                "--model".to_owned(),
                "m".to_owned(),
            ]
        );
    }

    #[test]
    fn no_user_args_is_just_program_and_consent() {
        assert_eq!(
            command_line("rho", &[]),
            vec!["rho".to_owned(), "--accept-external-provider".to_owned()]
        );
    }
}
