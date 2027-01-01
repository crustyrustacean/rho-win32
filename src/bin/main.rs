// src/bin/main.rs
//
// The entry point: make the state, hand it to the window, pump until the
// app quits. Returning `Result` prints a setup error and sets a nonzero
// exit code.

// A GUI app, not a console app: no terminal beside the window. Release only,
// so errors from `cargo run` still print.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> rho_win32::Result<()> {
    // rho's launch arguments, whitelisted by the app (`launch_args_for`):
    // the session arguments pass through to the rho subprocess; the
    // refused ones are reported on, not silently dropped.
    let launch_args = rho_win32::app::launch_args();
    for refused in &launch_args.refused {
        // Not a console: a GUI-subsystem process has none. The window's log.
        rho_win32::win::note(&format!(
            "rho-win32: not passing {refused} to rho (not a session argument)"
        ));
    }
    rho_win32::win::run(1024, 768, Default::default(), launch_args)
}
