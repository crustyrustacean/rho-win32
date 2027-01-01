// src/win/mod.rs
//
// Sub-system: the windowing floor. The only directory that names
// windows::Win32; raw, `unsafe`, C rules.
//
// What it owns: the window class, the HWND, the message loop, and the
// lifetime of the `WindowBundle` (app state + renderer) the window carries.
//
// Public API, in full: [`run`]. Create the state, call `run`, block until
// the user closes the window. Everything below `win/` is called BY the OS;
// nothing else in the crate calls into it.
//
// The lifecycle contract, in one line: park at `WM_NCCREATE`
// (win/airlock.rs), use from every message between, free at `WM_NCDESTROY`
// - never `WM_DESTROY`, which is not the last message (see README, Traps).
//
// [PAIN] #1: the `windows` crate is feature-gated by Win32 namespace. A
// missing feature gives an "unresolved import" error that does not name the
// feature to add. Look the API up in the feature search:
// https://microsoft.github.io/windows-rs/features
// Each feature costs compile time.

mod airlock;
mod bridge;
mod clipboard;
mod d2d;
mod dialog;
mod icon;
mod import;
mod instance;
mod log;
mod menu;
mod message;
mod paint;
mod rho;
mod theme;

use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DispatchMessageW,
    GetCaretBlinkTime, GetMessageW, IDC_ARROW, LoadCursorW, MSG, RegisterClassExW, SW_SHOW,
    SetTimer, ShowWindow, TranslateAcceleratorW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE,
    WNDCLASS_STYLES, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowPos,
};
use windows::core::{HSTRING, Result};

use crate::app::{self, AppState};
use airlock::{WindowBundle, bundle};
use d2d::D2dRenderer;
use menu::Menu;

/// Creates one window that owns `state` (and its renderer), and pumps
/// messages until the app quits.
///
/// Blocks the calling thread for the life of the window - the message loop
/// IS the app's main loop; there is no async runtime here. On return, the
/// window is destroyed, the bundle freed, and `WM_QUIT` received
/// (\[PAIN\] #10: the loop, `WM_QUIT`, and `WM_DESTROY`'s `PostQuitMessage`
/// must all agree; \[PAIN\] #11: the loop breaks on `<= 0`, because
/// `GetMessageW` returns -1 on error).
///
/// One window per call, and the call does not return while it lives. To
/// change what the app IS, change `app.rs`; to change how it is DRIVEN,
/// change win/airlock.rs; to change how it is DRAWN, change win/d2d.rs.
/// One line for the window's log, from outside the floor (the bin's
/// startup notes). The same file `rho`'s stderr and the exit report go to.
pub fn note(line: &str) {
    log::log(line);
}

pub fn run(width: i32, height: i32, state: AppState, launch_args: app::LaunchArgs) -> Result<()> {
    // One app, one window (win/instance.rs) - unless the launch asked to
    // be isolated (`--new`, or the harness's RHO_WIN32_ISOLATED=1): then
    // this process runs its own window and its own rho, whatever else is
    // running. The decision is the app's; the floor only obeys.
    let first = if app::isolation() == app::Isolation::Isolated {
        // Isolated: no mutex is claimed and none is needed - nothing is
        // shared. `None` keeps the binding's shape; it holds nothing.
        None
    } else {
        match instance::claim() {
            // First: the guard is the mutex, held for the process's life.
            instance::Claim::First(guard) => Some(guard),
            // Second: hand the first instance's window forward and exit.
            // If it cannot - the first instance is mid-startup and has no
            // window yet, or is mid-shutdown and just lost it - the only
            // sane answer is to BE the app. [PAIN] #44: handoff returns a
            // bool for exactly this.
            instance::Claim::Second => {
                if instance::handoff() {
                    return Ok(());
                }
                log::log("single instance: no window to hand off to; running as the app");
                None
            }
        }
    };
    // Held, not dropped, until `run` returns - i.e. for the process's life.
    let _ = first;

    // Per-monitor DPI awareness, BEFORE any window exists. [PAIN] #29:
    // without this the process is DPI-unaware - Windows bitmap-stretches
    // the window on a scaled monitor (blurry), and GetDpi reports 96
    // because that is all an unaware process is allowed to see. A
    // manifest can declare the same thing; the call keeps it in source.
    // SAFETY: plain Win32 call; fails harmlessly if already set.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // The renderer is device-independent until first paint: factories and
    // text format here, render target only once there is a window to bind
    // one to.
    let renderer = D2dRenderer::new()?;

    // The app decides what the user's settings mean; the floor probes
    // (win/theme.rs) and reports plain data. Seeding the state here means
    // the FIRST paint is already in the user's palette - no flash of the
    // wrong theme.
    let mut state = state;
    state.theme = app::theme_for(theme::read());
    // The chrome decision, captured before the state moves into the
    // bundle. The palette is the decision; the app owns the policy.
    let dark_chrome = app::wants_dark_chrome(state.theme);
    // The menu is the app's data, built once; the floor translates it.
    let menu = Menu::build()?;

    // `hwnd` and `accel` are bound outside the block: the message pump
    // below needs both.
    let hwnd;
    let accel;
    // SAFETY: plain Win32 calls with checked arguments.
    // SAFETY: window creation. Every call in this block is a plain Win32
    // call on handles this block itself obtained (the module, the class,
    // the window); the one raw pointer, `boxed`, is tracked explicitly
    // and freed below if the window never takes it.
    unsafe {
        // [PAIN] #8: GetModuleHandleW(None) is "my own exe".
        let hinstance = GetModuleHandleW(None)?;
        // The same name instance.rs searches for: one const, one spelling.
        let class_name = instance::CLASS;

        // A window class is the template windows are created from. Register
        // once per process.
        let wcex = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            // Repaint the whole window on any resize; and a second press
            // within the double-click time is WM_*DBLCLK, not two Downs
            // (the system needs CS_DBLCLKS to say so).
            style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0 | CS_DBLCLKS.0),
            lpfnWndProc: Some(airlock::wndproc),
            hInstance: hinstance.into(),
            // [PAIN] #9: a resource ID (IDC_ARROW is a MAKEINTRESOURCE) that
            // the type system calls a wide string.
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            // The application icon (win/icon.rs), loaded at two sizes.
            // hIcon is the 32px one (Alt-Tab, taskbar); hIconSm the 16px
            // one (title bar, menu) - each from its own entry in the .ico,
            // never scaled. [PAIN] #47 is the MAKEINTRESOURCE trick, kept
            // inside icon.rs.
            hIcon: icon::load(hinstance, icon::IDI_APP, 32)?,
            hIconSm: icon::load(hinstance, icon::IDI_APP, 16)?,
            // No background brush: WM_PAINT draws everything.
            hbrBackground: HBRUSH::default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        // A zero atom is failure (the class name is taken, or memory).
        // Unchecked, CreateWindowExW would then fail with a less useful
        // error - or, worse, succeed against somebody else's class.
        // SAFETY: plain Win32 call; `wcex` is fully initialized.
        if RegisterClassExW(&wcex) == 0 {
            return Err(windows::core::Error::from_thread());
        }

        // Box the bundle — state plus its renderer — and pass the raw
        // pointer. It comes back in WM_NCCREATE, which parks it.
        // The pump needs only the table handle; it is a copy, and the
        // bundle keeps the owner alive for as long as the window.
        accel = menu.accel();
        let boxed = Box::into_raw(Box::new(WindowBundle {
            state,
            renderer,
            menu,
            rho: None,
            utf16: app::Utf16Decoder::default(),
            title_borrowed: false,
            fences: 0,
        }));
        // From here the raw pointer is the window's: WM_NCCREATE parks it
        // and WM_NCDESTROY frees it. If creation fails BEFORE WM_NCCREATE,
        // nobody has taken it - so this is the one place that must take it
        // back, or the bundle (and everything in it) leaks on every failed
        // launch. [PAIN] #44.
        let created = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            // The bootstrap caption: the airlock replaces it with
            // `app::title_text` before the first paint. APP_NAME, so a
            // copied app has one less thing to spell.
            &HSTRING::from(app::APP_NAME),
            WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_VISIBLE.0),
            CW_USEDEFAULT, // let Windows place it
            CW_USEDEFAULT,
            width,
            height,
            None,
            None,
            Some(hinstance.into()),
            Some(boxed.cast()),
        );
        // Resolve into the outer binding: the pump below uses `hwnd` as
        // an HWND, not a Result.
        hwnd = match created {
            Ok(hwnd) => hwnd,
            Err(e) => {
                // SAFETY: the pointer from Box::into_raw just above; no
                // message has seen it (creation failed before WM_NCCREATE
                // delivered it - the OS returns the lpParam untouched), so
                // this is the only owner and the only free.
                drop(Box::from_raw(boxed));
                return Err(e);
            }
        };
        // The window's DPI is known now that it exists on a monitor: record
        // it (the status bar shows it), and scale the requested size - the
        // caller asked for `width` x `height` DIPs, CreateWindowExW takes
        // pixels. [PAIN] #29, the other half: an aware window that is not
        // scaled is a small window on a scaled monitor.
        // SAFETY: `hwnd` is valid; a plain query.
        let dpi = GetDpiForWindow(hwnd);
        // Through the checked door, like every other access ([PAIN] #33).
        bundle(hwnd).with(|s| s.dpi = dpi);
        let scale = dpi as f32 / 96.0;
        let (w, h) = (
            (width as f32 * scale) as i32,
            (height as f32 * scale) as i32,
        );
        // SAFETY: plain Win32 call.
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            w,
            h,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );

        // The title bar follows the palette before the window is shown, so
        // the chrome never flashes light.
        theme::set_dark_mode(hwnd, dark_chrome);
        // The menu bar, from the app's data. The bundle owns the `Menu`
        // and was parked by WM_NCCREATE during CreateWindowExW; attach
        // through it so the owner and the attached bar stay one object.
        // Through the checked door, like every other access ([PAIN] #33).
        bundle(hwnd)
            .with_bundle(|b| b.menu.attach(hwnd))
            .unwrap_or(Ok(()))?;
        // Returns the previous show state, which is not needed.
        let _ = ShowWindow(hwnd, SW_SHOW);
        // Start the composer's caret blink timer using the user's Windows
        // caret blink rate (clamped so 0/INFINITE still blinks sensibly).
        let blink_ms = GetCaretBlinkTime().clamp(250, 1000);
        let _ = SetTimer(Some(hwnd), airlock::TIMER_CARET, blink_ms, None);

        // Spawn rho now that there is a window to report a failure to, and
        // for the reader threads to post to. The bundle was parked by
        // WM_NCCREATE during CreateWindowExW. The app decides what a
        // failure means (an Incident -> a Notice); the floor classifies.
        let spawned = rho::Rho::spawn(hwnd, &launch_args.args);
        // Decide INSIDE the borrow, act OUTSIDE it ([PAIN] #3]): `act`
        // sets the title, and SetWindowTextW re-enters WndProc - which
        // re-fetches the bundle. A live `&mut` across that is an alias.
        let effects = bundle(hwnd)
            .with_bundle(|b| match spawned {
                Ok(child) => {
                    b.rho = Some(child);
                    app::handle_started(&mut b.state)
                }
                Err(e) => app::handle_spawn_failed(
                    &mut b.state,
                    &app::Incident::SpawnFailed {
                        program: rho::program(),
                        reason: e.to_string(),
                    },
                ),
            })
            .unwrap_or_default();
        airlock::act(hwnd, effects);
        // A spawn that failed leaves no child to drop; one that succeeded
        // is owned by the bundle and dies with it (WM_NCDESTROY).
    }

    // The message loop: events are pulled from a queue and handed to WndProc.
    //
    // [PAIN] #11: GetMessageW returns -1 on error, not just 0 on quit. Tests
    // like `!= WM_QUIT` or `.as_bool()` read -1 as true and spin forever.
    // https://learn.microsoft.com/en-us/windows/win32/winmsg/about-messages-and-message-queues
    //
    // [PAIN] #10: nothing checks that this loop, WM_QUIT, and WM_DESTROY's
    // PostQuitMessage agree. All three must be present.
    let mut msg = MSG::default();
    loop {
        // SAFETY: `msg` is a valid out-pointer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break; // 0 = WM_QUIT, -1 = error
        }
        // [PAIN] #16: an accelerator eats the key here, as a WM_COMMAND,
        // BEFORE TranslateMessage would turn it into a WM_CHAR - or Ctrl+S
        // types an 's'. Non-zero means "handled"; skip the rest.
        // SAFETY: `msg` was filled in by GetMessageW; the table is live.
        if unsafe { TranslateAcceleratorW(hwnd, accel, &msg) } != 0 {
            continue;
        }
        // SAFETY: `msg` was filled in by GetMessageW.
        let _ = unsafe { TranslateMessage(&msg) }; // WM_KEYDOWN -> WM_CHAR
        // SAFETY: as above.
        unsafe { DispatchMessageW(&msg) };
    }
    Ok(())
}
