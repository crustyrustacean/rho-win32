//! The loop around `fake_rho::reply`: a line in, every reply out. Flushes
//! after each line, because the reader on the other end is line-buffered
//! and a turn's whole point is that it arrives as it happens. Exits on
//! EOF - the parent closed the pipe - which is the clean shutdown path.
use std::io::{BufRead, Write};

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    // SAFETY-free: nothing here is unsafe. The allow is for the lint on
    // a broken pipe, which is the parent going away - the one exit we want.
    if writeln!(out, "{}", fake_rho::READY)
        .and_then(|_| out.flush())
        .is_err()
    {
        return;
    }
    for line in stdin.lock().lines() {
        let Ok(line) = line else { return };
        let Some(replies) = fake_rho::reply(&line) else {
            continue;
        };
        for r in replies {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                return;
            }
        }
    }
}
