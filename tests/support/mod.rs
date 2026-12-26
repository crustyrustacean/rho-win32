//! The harness's plumbing. One `App` per scenario; everything else is
//! a free function. The rules are in `AGENTS.md`, "Harness, in one screen".
//!
//! The toolbox is lifted whole from win32-boilerplate, and some of its
//! tools wait for the scenario that will use them (the dialog readers
//! for the modals, `Scratch` for a rename). A tool is written before the
//! scenario that uses it, so dead code here is a tool on the rack, not a
//! forgotten file - and the allow says so at the rack.
#![allow(unsafe_code)]
#![allow(
    dead_code,
    reason = "a toolbox: tools arrive before the scenarios that use them"
)]
#![allow(
    unused_imports,
    reason = "re-exports for scenarios; the gate's -D warnings is per-target"
)]

pub mod app;
pub mod theme;
pub mod win;

pub use app::{App, Failure, Result, Scratch, fail, id_of, run, secs, wait_for};

#[macro_use]
mod macros;

/// The rho the scenarios spawn, as an `RHO_PATH` value. In order:
/// `RHO_E2E_RHO` if set (a scenario may point at the fake); else the
/// real binary from the sibling `rho-coding-agent` checkout's release
/// build. Neither existing is a failure by name - a scenario that
/// silently ran against a stale PATH rho is the bug this prevents
/// (the PATH one is 0.33 and lacks `getHistory`).
pub fn rho() -> Result<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("RHO_E2E_RHO") {
        return Ok(std::path::PathBuf::from(p));
    }
    let sibling = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../rho-coding-agent/target/release/rho.exe");
    if sibling.exists() {
        return Ok(sibling);
    }
    fail(format!(
        "no rho to drive: set RHO_E2E_RHO; expected the sibling checkout's {}",
        sibling.display()
    ))
}

/// The scripted agent, `fake-rho.exe` in the workspace's release dir
/// (the gate builds it there). For scenarios that need a model's reply,
/// which the real rho cannot give without a provider.
pub fn fake_rho() -> Result<std::path::PathBuf> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/fake-rho.exe");
    if p.exists() {
        return Ok(p);
    }
    fail(format!(
        "no fake-rho: the gate builds it; expected {}",
        p.display()
    ))
}

/// How many `rho.exe` processes are running. The close scenarios assert
/// this is zero after the app exits: the child is killed by Drop, and
/// rho also exits on stdin EOF - either way, nothing outlives the window.
pub fn rho_count() -> usize {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq rho.exe", "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    out.lines()
        .filter(|l| l.to_lowercase().starts_with("rho.exe"))
        .count()
}
