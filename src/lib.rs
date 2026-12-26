// src/lib.rs
//
// The map. Three sub-systems, one dependency direction:
//
//   bin/main.rs ──► windowing ──► app
//        └─────────► rendering ──┘   (rendering reads app's state via Frame)
//
//   app            what the program is. Plain Rust, `#![forbid(unsafe_code)]`,
//                  unit-tested with no window. State + rules + Effects.
//                  The rho protocol lives here too (rpc.rs): parsing a line
//                  and building a request are pure functions.
//   win            the windowing floor. Raw Win32, `unsafe`, C rules. Owns
//                  the message pump and the WndProc. Its whole public API
//                  is one function: `run`.
//   win::d2d       the rendering floor. Direct2D draws, DirectWrite shapes.
//   win::rho       the rho subprocess: spawn, reader threads, the writer.
//                  Nothing in `app` knows a process exists; it asks for a
//                  request to be SENT and receives EVENTS back.
//
// The rule that shapes everything: **the app decides, the floor acts.**
// Handlers in `app` take `&mut AppState` and return an `Effect` - an
// intention (`Repaint`, `Send(RequestKind)`, `Spawn`...). Only `win`
// executes effects as Win32 calls. A reference into the state never
// crosses a call that could re-enter the WndProc ([PAIN] #3): owned data
// (`Frame`) crosses instead.
//
// Read in this order: `bin/main.rs`, `app`, `win` (the pump), `win/airlock`
// (the boundary), `win/paint` (the pipeline), `win/d2d` (the pixels),
// `win/rho` (the subprocess).

#![cfg(windows)]

pub mod app;
pub mod win;

/// Every fallible call in this crate returns this.
pub use windows::core::Result;
