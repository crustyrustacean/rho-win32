//! The loop around `fake_rho::reply`: a line in, every reply out. Flushes
//! after each line, because the reader on the other end is line-buffered
//! and a turn's whole point is that it arrives as it happens. Exits on
//! EOF - the parent closed the pipe - which is the clean shutdown path.
use std::io::{BufRead, Write};

fn main() {
    // Die before `ready`, as the real rho does on an unknown argument -
    // and say why, on stderr, where only a reaper will find it.
    if fake_rho::die_on_start() {
        eprintln!("error: unexpected argument '--isolated' found");
        eprintln!();
        eprintln!("Usage: rho.exe --accept-external-provider");
        std::process::exit(2);
    }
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
    // The one thing the fake remembers: a turn paused at an approval.
    let mut replier = fake_rho::Replier::default();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { return };
        let Some(replies) = fake_rho::reply_with(&mut replier, &line) else {
            continue;
        };
        for r in replies {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                return;
            }
        }
    }
}
