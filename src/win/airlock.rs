// src/win/airlock.rs
//
// Sub-system: the message boundary. The window procedure - the one place
// the OS calls back into the app - and the effects engine.
//
// Public API, as seen by the OS: [`wndproc`]. As seen by this crate:
// [`WindowBundle`], the pair (app state + renderer) a window owns, and
// `execute`, the ONLY place an [`Effect`] becomes a Win32 call.
//
// The contract every arm must keep:
//
// 1. Decode the message's `wparam`/`lparam` (their layout is per-message;
//    [PAIN] #4-style bit work stays inside this file).
// 2. Ask the app: one call into `app`, the borrow ended by the time the
//    arm proceeds. Owned data crosses every boundary - the paint arm
//    snapshots a `Frame` rather than holding a reference.
// 3. Execute the `Effect` here, and return the `LRESULT` the message
//    contract demands. Unknown messages MUST fall through to
//    `DefWindowProcW`, or the window misbehaves in ways unrelated to this
//    app.
//
// [PAIN] #2: WndProc has no `self`. It is a bare C callback with no captured
// state, so the state is boxed, passed to CreateWindowExW as a pointer, and
// parked in the window's GWLP_USERDATA slot at WM_NCCREATE.
//
// [PAIN] #3: WndProc is reentrant. Calls such as MessageBox and menu
// tracking pump messages and re-enter it on the same stack. A reference
// into the state held across such a call would be aliased; hence rule 2.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, GetWindowTextW,
    KillTimer, PostQuitMessage, SetWindowLongPtrW, SetWindowTextW, WM_APP, WM_CHAR, WM_CLOSE,
    WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_GETTEXT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WM_SETTINGCHANGE, WM_SIZE,
    WM_TIMER,
};
use windows::core::HSTRING;

use super::bridge;
use super::clipboard;
use super::d2d::D2dRenderer;
use super::dialog;
use super::import;
use super::menu::Menu;
use super::message;
use super::paint;
use super::rho::Rho;
use super::theme;
use crate::app::{self, AppState, Command, Effect, Effects, Key, KeyEvent, Modifiers};

/// What one window owns: the app state and the renderer that draws it.
///
/// Parked in the window's GWLP_USERDATA slot from `WM_NCCREATE` to
/// `WM_NCDESTROY`; every dereference in this file is justified by that.
pub(super) struct WindowBundle {
    pub state: AppState,
    pub renderer: D2dRenderer,
    /// The menu bar and its accelerators; the pump reads `accel()`.
    pub menu: Menu,
    /// The rho subprocess, once spawned. `None` before the spawn and
    /// after a failed one; the app sees the difference as an Incident.
    /// Dropped at WM_NCDESTROY with the rest of the bundle, which kills
    /// and reaps the child.
    pub rho: Option<Rho>,
    /// Pairs `WM_CHAR`'s UTF-16 units into chars. The floor's, not the
    /// app's: it is how Windows delivers a character, not a decision.
    pub utf16: app::Utf16Decoder,
    /// How many `MSG_FENCE`s have been processed: the harness's fence.
    pub fences: u64,
    /// The harness has borrowed the title (a query's answer is sitting
    /// in it) and has not read it yet. While set, `refresh_title` leaves
    /// the title alone - every WM_PAINT ends in an `act`, and without
    /// this the answer lived exactly one paint. Cleared by the read.
    pub title_borrowed: bool,
}

/// Timer id for the composer's blinking caret.
pub(super) const TIMER_CARET: usize = 1;

/// The harness's "what are you showing?" query (tests/support/win.rs
/// spells the same number). A test hook, and the only one: it reads.
pub(super) const MSG_QUERY_TEXT: u32 = WM_APP + 100;

/// The harness's other question: "where is the open modal's row
/// `wparam`?". Answered through the title as "x,y,w,h" in PHYSICAL
/// pixels (the renderer's DIPs at its DPI), or "none".
pub(super) const MSG_QUERY_MODAL_RECT: u32 = WM_APP + 101;
/// "Where is the composer box?" - the harness clicks it.
pub(super) const MSG_QUERY_COMPOSER_RECT: u32 = WM_APP + 104;
/// "Where is transcript row N?" - the harness clicks an approval's.
pub(super) const MSG_QUERY_TRANSCRIPT_RECT: u32 = WM_APP + 105;
/// "How tall is the header strip?" - the harness probes a pixel in it.
pub(super) const MSG_QUERY_HEADER_HEIGHT: u32 = WM_APP + 106;
/// "How tall is the whole transcript, in physical pixels?" - the zoom
/// scenario's ruler: bigger type lays the same text out taller.
pub(super) const MSG_QUERY_CONTENT_HEIGHT: u32 = WM_APP + 107;

/// "Where is block `i`'s button labelled LABEL?" - the harness's way to
/// click a button WITHOUT counting ordinals, so a new button on another
/// block cannot move what an old scenario clicks. The label travels in
/// the TITLE, which the harness sets before sending this (the mirror of
/// MSG_QUERY_TEXT, which answers through the title); `wParam` is the
/// block. Answered as MSG_QUERY_TRANSCRIPT_RECT is. WM_APP + 108.
pub(super) const MSG_QUERY_BUTTON_RECT: u32 = WM_APP + 108;

/// The harness asks for the drawn rect of a block's first TEXT row -
/// the start of a drag it is about to make - and the answer comes back
/// in the title as "left,top,right,bottom" in physical client pixels,
/// or "none". `wParam` is the block. WM_APP + 109.
pub(super) const MSG_QUERY_TEXT_ROW_RECT: u32 = WM_APP + 109;

/// The harness asks what the transcript selection IS right now - the
/// diagnostic for a drag that copied the wrong thing: anchor and focus
/// as `block.row.utf16` each, then the text, `-`-joined. "none" when
/// nothing is selected. WM_APP + 110.
pub(super) const MSG_QUERY_SELECTION: u32 = WM_APP + 110;

/// The harness's fence. `SendMessage(WM_NULL)` is NOT a fence: a sent
/// message is dispatched at the target's next queue poll, BEFORE the
/// posted messages already in its queue - so a read right after a
/// `PostMessage(WM_CHAR)` could see pre-char state, and did, one time
/// in three. A POSTED marker is a fence: the queue is FIFO, so when the
/// app has processed this, it has processed everything posted before
/// it. It counts; the harness asks for the count with a SENT query
/// (which, being sent, is answered at once) until it has moved.
pub(super) const MSG_FENCE: u32 = WM_APP + 102;
/// "Your fence count?" - answered through the title as a number.
pub(super) const MSG_QUERY_FENCE: u32 = WM_APP + 103;

/// The bundle pointer parked in the window, recovered per message.
///
/// Valid from WM_NCCREATE to WM_NCDESTROY, null outside that. NOT `Copy`,
/// and never passed across a call that can pump messages ([PAIN] #32):
/// a modal call runs a nested loop, and that loop can deliver
/// `WM_NCDESTROY` - the bundle is freed and the slot nulled while an outer
/// frame still holds a pointer to it. So: fetch `bundle(hwnd)` fresh, use
/// it in one straight run, done. The raw pointer is private to this type;
/// every access goes through a checked method ([PAIN] #33).
pub(super) struct BundlePtr(*mut WindowBundle);

/// The bundle parked in `hwnd`, freshly read. The ONLY way to get one.
pub(super) fn bundle(hwnd: HWND) -> BundlePtr {
    BundlePtr::get(hwnd)
}

impl BundlePtr {
    /// [PAIN] #4: an isize claims to be a pointer, and nothing verifies it.
    fn get(hwnd: HWND) -> Self {
        // SAFETY: plain Win32 call.
        Self(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut WindowBundle)
    }

    fn park(self, hwnd: HWND) {
        // SAFETY: plain Win32 call.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, self.0 as isize) };
    }

    fn unpark(hwnd: HWND) {
        // SAFETY: plain Win32 call.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    }

    /// Runs `f` with the whole bundle if it is parked. The one checked
    /// door to the raw pointer; `R` must not borrow from the bundle.
    pub(super) fn with_bundle<R>(&self, f: impl FnOnce(&mut WindowBundle) -> R) -> Option<R> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: non-null, and valid from WM_NCCREATE to WM_NCDESTROY -
        // and this type is never held across a pump, so "valid" holds for
        // the whole call.
        Some(f(unsafe { &mut *self.0 }))
    }

    /// Runs `f` with the state if it is parked. `R` must not borrow from it.
    pub(super) fn with<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
        self.with_bundle(|b| f(&mut b.state))
    }

    /// As `with`, but read-only: for taking a snapshot.
    fn read<R>(&self, f: impl FnOnce(&AppState) -> R) -> Option<R> {
        self.with_bundle(|b| f(&b.state))
    }

    /// Teardown: frees the boxed bundle, if parked. Call it once, at
    /// `WM_NCDESTROY`, then `unpark` so late messages find null.
    fn free(self) {
        if !self.0.is_null() {
            // SAFETY: from `Box::into_raw` in `run`; freed once, because
            // the caller unparks the slot immediately after; not aliased,
            // because nothing holds a `BundlePtr` across a message.
            drop(unsafe { Box::from_raw(self.0) });
        }
    }
}

/// The window procedure: a trampoline around a `Result`-returning body, so
/// handler code can use `?`.
///
/// SAFETY: must be the WndProc of a window created with a `*mut WindowBundle`
/// from `Box::into_raw` as lpParam.
pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // The first message. Must fall through to DefWindowProcW: returning
        // early fails window creation, silently.
        // [PAIN] #4: lparam points at a CREATESTRUCTW carrying our pointer.
        // SAFETY: Win32 defines lparam as *const CREATESTRUCTW here.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        BundlePtr(cs.lpCreateParams.cast::<WindowBundle>()).park(hwnd);
    }

    // SAFETY: `bundle` is the pointer parked in `hwnd`.
    match unsafe { dispatch(hwnd, msg, wparam, lparam) } {
        Ok(result) => result,
        // A handler error is logged, then given the default handling.
        Err(e) => {
            eprintln!("wndproc error in msg {msg:#x}: {e}");
            // For WM_PAINT, DefWindowProcW validates the region, which is
            // what stops a persistent failure from becoming a storm.
            // SAFETY: plain Win32 call.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Decodes one message, asks the app what it means, and executes the effect.
///
/// Every access to the bundle in here is a fresh `bundle(hwnd)` at the
/// point of use - so a pump earlier in the same arm can never leave a
/// stale pointer in a local ([PAIN] #32).
unsafe fn dispatch(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::core::Result<LRESULT> {
    match msg {
        WM_PAINT => on_paint(hwnd),
        WM_GETTEXT => {
            // The harness reads the title: the answer is delivered, and
            // the title is the app's again.
            bundle(hwnd).with_bundle(|b| b.title_borrowed = false);
            // SAFETY: for a genuine WM_GETTEXT, lParam is a buffer of
            // wParam UTF-16 units; the default procedure fills it.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        WM_SIZE => on_size(hwnd, lparam),
        WM_DPICHANGED => {
            // SAFETY: for a genuine WM_DPICHANGED, lParam points at a RECT
            // owned by the sender for the duration of the call.
            unsafe { on_dpi_changed(hwnd, wparam, lparam) };
            Ok(LRESULT(0))
        }
        WM_KEYDOWN => {
            on_key(hwnd, wparam, lparam);
            Ok(LRESULT(0))
        }
        WM_CHAR => {
            on_char(hwnd, wparam);
            Ok(LRESULT(0))
        }
        WM_MOUSEWHEEL => {
            on_wheel(hwnd, wparam);
            Ok(LRESULT(0))
        }
        WM_LBUTTONDOWN => {
            on_lbutton_down(hwnd, lparam);
            Ok(LRESULT(0))
        }
        WM_MOUSEMOVE => {
            if wparam.0 & 0x0001 != 0 {
                on_lbutton_drag(hwnd, lparam);
            }
            Ok(LRESULT(0))
        }
        WM_LBUTTONUP => {
            on_lbutton_up(hwnd, lparam);
            Ok(LRESULT(0))
        }
        WM_SETTINGCHANGE => {
            on_setting_change(hwnd, lparam);
            // Must always reach the default procedure: every window in the
            // system receives this broadcast.
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        WM_COMMAND => on_command(hwnd, msg, wparam, lparam),
        // The harness's questions, in the application's own message range.
        // "What are you showing?" sets the title to `app::visible_text`; the
        // others to a rect, a height or a count. The next `act` puts the
        // real title back. Each computes its answer as owned
        // text and hands it to `answer_in_title`, which writes it and
        // marks the title borrowed: one place for the pair, so the next
        // question is one line of arithmetic and not a fifth copy.
        MSG_QUERY_TEXT => {
            // `visible_text` is always an answer; only a window with no
            // bundle has none, and then there is no title to borrow.
            if let Some(shown) = bundle(hwnd).read(app::visible_text) {
                answer_in_title(hwnd, shown);
            }
            Ok(LRESULT(0))
        }
        MSG_QUERY_MODAL_RECT => {
            let rect = bundle(hwnd)
                .with_bundle(|b| b.renderer.modal_row_rect_px(hwnd, wparam.0))
                .flatten();
            answer_in_title(hwnd, rect.map_or_else(none_text, rect_text));
            Ok(LRESULT(0))
        }
        MSG_QUERY_HEADER_HEIGHT => {
            let height = bundle(hwnd).with_bundle(|b| b.renderer.header_height_px(hwnd));
            answer_in_title(hwnd, height.map_or_else(none_text, |h| h.to_string()));
            Ok(LRESULT(0))
        }
        MSG_QUERY_TRANSCRIPT_RECT => {
            let rect = bundle(hwnd)
                .with_bundle(|b| b.renderer.transcript_row_rect_px(hwnd, wparam.0))
                .flatten();
            answer_in_title(hwnd, rect.map_or_else(none_text, rect_text));
            Ok(LRESULT(0))
        }
        MSG_QUERY_BUTTON_RECT => {
            // The label is whatever the title says right now; the answer
            // overwrites it, so it is read BEFORE answering.
            let label = own_title(hwnd);
            let rect = bundle(hwnd)
                .with_bundle(|b| b.renderer.button_rect_px(hwnd, wparam.0, &label))
                .flatten();
            answer_in_title(hwnd, rect.map_or_else(none_text, rect_text));
            Ok(LRESULT(0))
        }
        MSG_QUERY_SELECTION => {
            let text = bundle(hwnd).with_bundle(|b| {
                b.state.selection.as_ref().map(|sel| {
                    format!(
                        "{}.{}.{}-{}.{}.{}-{}",
                        sel.anchor.block,
                        sel.anchor.row,
                        sel.anchor.utf16,
                        sel.focus.block,
                        sel.focus.row,
                        sel.focus.utf16,
                        sel.text.replace(['\r', '\n'], "\n")
                    )
                })
            });
            answer_in_title(hwnd, text.flatten().unwrap_or_else(|| "none".into()));
            Ok(LRESULT(0))
        }
        MSG_QUERY_TEXT_ROW_RECT => {
            let rect = bundle(hwnd)
                .with_bundle(|b| b.renderer.text_row_rect_px(hwnd, wparam.0))
                .flatten();
            answer_in_title(hwnd, rect.map_or_else(none_text, rect_text));
            Ok(LRESULT(0))
        }
        MSG_QUERY_COMPOSER_RECT => {
            let rect = bundle(hwnd)
                .with_bundle(|b| b.renderer.composer_rect_px(hwnd))
                .flatten();
            answer_in_title(hwnd, rect.map_or_else(none_text, rect_text));
            Ok(LRESULT(0))
        }
        MSG_QUERY_CONTENT_HEIGHT => {
            let px = bundle(hwnd).with_bundle(|b| {
                let scale = 96.0 / b.renderer.dpi(hwnd).0;
                (b.renderer.content_height() / scale) as i32
            });
            answer_in_title(hwnd, px.map_or_else(none_text, |v| v.to_string()));
            Ok(LRESULT(0))
        }
        MSG_FENCE => {
            bundle(hwnd).with_bundle(|b| b.fences += 1);
            Ok(LRESULT(0))
        }
        MSG_QUERY_FENCE => {
            // A window with no bundle has processed no fences.
            let fences = bundle(hwnd).with_bundle(|b| b.fences).unwrap_or(0);
            answer_in_title(hwnd, fences.to_string());
            Ok(LRESULT(0))
        }
        bridge::MSG_RHO_LINE => {
            // SAFETY: every MSG_RHO_LINE comes from rho::spawn with a boxed
            // line in lParam; taken exactly once.
            unsafe { on_rho_line(hwnd, lparam) };
            Ok(LRESULT(0))
        }
        WM_TIMER => {
            if wparam.0 == TIMER_CARET {
                decide(hwnd, app::handle_caret_blink);
            }
            Ok(LRESULT(0))
        }
        // Only the app posts WM_QUIT. DefWindowProcW never does.
        WM_CLOSE => {
            close(hwnd)?;
            Ok(LRESULT(0))
        }
        WM_DESTROY => {
            // SAFETY: plain Win32 call; stops the caret blink timer.
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_CARET) };
            // SAFETY: plain Win32 call.
            unsafe { PostQuitMessage(0) };
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        // The last message. Messages can arrive after WM_DESTROY, so the
        // bundle is freed here.
        WM_NCDESTROY => {
            bundle(hwnd).free();
            // A late message now finds null, not freed memory.
            BundlePtr::unpark(hwnd);
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
        // Everything else must reach the default procedure.
        _ => {
            // SAFETY: plain Win32 call.
            Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
        }
    }
}

/// A harness question's answer, put in the title for the harness to
/// read; the title is then the harness's until it reads it (or
/// `WM_GETTEXT` arrives). The one place the pair - write, then mark
/// borrowed - happens.
fn answer_in_title(hwnd: HWND, answer: String) {
    // SAFETY: plain Win32 call; the HSTRING lives for the call.
    let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(answer)) };
    bundle(hwnd).with_bundle(|b| b.title_borrowed = true);
}

/// The window's own title, read back - the channel a harness query
/// uses for a short argument (a button label) it could not otherwise
/// pass across the process boundary.
fn own_title(hwnd: HWND) -> String {
    // SAFETY: reads this window's title into a buffer we size; the
    // return value is bounded by the buffer.
    unsafe {
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

/// A rect as the harness reads it: "x,y,w,h".
fn rect_text((x, y, w, h): (i32, i32, i32, i32)) -> String {
    format!("{x},{y},{w},{h}")
}

/// What a question answers when the thing it asked about is not on
/// screen: the WORD "none", not a withheld answer. The harness reads
/// the title after every query, so a query that wrote nothing would
/// hand back the previous answer - row 3's rect for a question about
/// row 5. A window with no bundle (gone already) answers it too.
fn none_text() -> String {
    "none".to_owned()
}

/// `WM_PAINT`: snapshot the state into a `Frame`, lay out, and draw.
fn on_paint(hwnd: HWND) -> windows::core::Result<LRESULT> {
    // An owned snapshot: the borrow ends here, and nothing below
    // holds a reference into the state.
    let frame = bundle(hwnd).read(paint::frame);
    if let Some(frame) = frame {
        // Nothing here pumps: one fetch, one straight run.
        let drawn = bundle(hwnd).with_bundle(|b| -> windows::core::Result<()> {
            paint::layout(&mut b.renderer, hwnd, &frame)?;
            paint::draw(&mut b.renderer, hwnd, &frame)
        });
        drawn.unwrap_or(Ok(()))?;
        // The geometry the layout found goes back to the app, in a borrow
        // of its own - never inside the bundle's ([PAIN] #58). It clamps
        // the scroll; a moved offset asks for the repaint that shows it.
        let (content_h, viewport_h) = bundle(hwnd)
            .with_bundle(|b| (b.renderer.content_height(), b.renderer.viewport_height()))
            .unwrap_or((0.0, 0.0));
        decide(hwnd, |s| app::handle_layout(s, content_h, viewport_h));
    } else {
        // No bundle yet (before WM_NCCREATE parked one, or after
        // WM_NCDESTROY freed it). The region must still be VALIDATED, or
        // WM_PAINT repeats forever ([PAIN] #12).
        // SAFETY: plain Win32 call.
        let _ = unsafe { ValidateRect(Some(hwnd), None) };
    }
    Ok(LRESULT(0))
}

/// `WM_SIZE`: width and height are unsigned here.
fn on_size(hwnd: HWND, lparam: LPARAM) -> windows::core::Result<LRESULT> {
    use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U;
    let width = (lparam.0 & 0xFFFF) as u32;
    let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
    decide(hwnd, |s| app::handle_resize(s, width, height));
    // The render target resizes in pixels; the app reasons in DIPs.
    let px = D2D_SIZE_U { width, height };
    if px.width > 0 && px.height > 0 {
        bundle(hwnd)
            .with_bundle(|b| b.renderer.resize(px))
            .unwrap_or(Ok(()))?;
    }
    Ok(LRESULT(0))
}

/// `WM_MOUSEWHEEL`: the wheel over the window. wParam's HIWORD is the
/// distance in notches of WHEEL_DELTA (120), as a signed value; positive
/// is "away from the user", which by convention shows OLDER rows (scrolls
/// up). Converted to DIPs - three lines per notch, at the body's font -
/// and handed to the app, which owns the scroll.
fn on_wheel(hwnd: HWND, wparam: WPARAM) {
    let raw = (wparam.0 >> 16) as u16 as i16;
    let notches = f32::from(raw) / 120.0;
    let dip = notches * 3.0 * 14.0;
    decide(hwnd, |s| app::handle_wheel(s, dip));
}

/// `WM_DPICHANGED`: the window moved to a monitor with a different scale.
/// [PAIN] #30: wParam's HIWORD is the new DPI, and lParam is a POINTER to
/// a RECT - Windows' suggestion for the window at the new scale.
///
/// SAFETY: if `lparam.0 != 0`, it must point to a valid `RECT` for the
/// duration of this call.
unsafe fn on_dpi_changed(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
    let dpi = ((wparam.0 >> 16) & 0xFFFF) as u32;
    let effect = bundle(hwnd).with(|s| app::handle_dpi_changed(s, dpi));
    act(hwnd, effect.unwrap_or_else(Effects::none));
    // The target is rebuilt on the next paint, at the new DPI.
    bundle(hwnd).with_bundle(|b| b.renderer.dpi_changed());
    // A null lParam is not a RECT: a message posted from outside the
    // process cannot pass a pointer that is valid here, so it is ignored -
    // the DPI is recorded either way.
    if lparam.0 != 0 {
        // SAFETY: for a genuine WM_DPICHANGED lParam points at a RECT
        // owned by the sender, valid for this call.
        let suggested = unsafe { &*(lparam.0 as *const RECT) };
        // SAFETY: plain Win32 call; the RECT is a plain struct.
        let _ = unsafe {
            SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
}

/// `WM_KEYDOWN`: a key, its modifiers, and whether it is auto-repeat.
fn on_key(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    let event = KeyEvent {
        key: vk_to_key(wparam.0 as u16),
        modifiers: modifiers_now(),
        repeat: is_repeat(lparam.0),
    };
    decide(hwnd, |s| app::handle_key(s, event));
}

/// `WM_CHAR`: one UTF-16 unit of typed text (TranslateMessage made it
/// from the WM_KEYDOWN). Paired with a held surrogate if need be, then
/// to the composer - which ignores it when it does not have the
/// keyboard. Control characters come through here too (Enter as 0x0D,
/// Backspace as 0x08, Escape as 0x1B): they are the key handler's
/// business, already delivered as WM_KEYDOWN, so they are not text.
fn on_char(hwnd: HWND, wparam: WPARAM) {
    let unit = (wparam.0 & 0xFFFF) as u16;
    let effects = bundle(hwnd).with_bundle(|b| {
        let Some(c) = b.utf16.push(unit) else {
            return Effects::none();
        };
        // Control chars (U+0000..U+001F) are keys, not text. Enter,
        // Tab and Backspace arrived as WM_KEYDOWN first; letting them
        // in here would put a newline in the draft under every submit.
        if c.is_control() {
            return Effects::none();
        }
        b.state.handle_char(c.encode_utf8(&mut [0u8; 4]))
    });
    if let Some(effects) = effects {
        act(hwnd, effects);
    }
}

/// Which modifier keys are down right now, read from the keyboard state
/// rather than tracked from key messages.
fn modifiers_now() -> Modifiers {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
    // SAFETY: GetKeyState has no preconditions; it reads thread-local
    // state that is valid on the window's thread, which this is.
    let down = |vk: u16| unsafe { GetKeyState(vk as i32) } < 0;
    Modifiers {
        ctrl: down(VK_CONTROL.0),
        shift: down(VK_SHIFT.0),
        alt: down(VK_MENU.0),
    }
}

/// The virtual-key code, in the app's vocabulary.
fn vk_to_key(vk: u16) -> Key {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    // The VK_* constants are `VIRTUAL_KEY` newtypes; compare the number.
    match vk {
        x if x == VK_ESCAPE.0 => Key::Escape,
        x if x == VK_RETURN.0 => Key::Enter,
        x if x == VK_BACK.0 => Key::Backspace,
        x if x == VK_DELETE.0 => Key::Delete,
        x if x == VK_TAB.0 => Key::Tab,
        x if x == VK_LEFT.0 => Key::Left,
        x if x == VK_RIGHT.0 => Key::Right,
        x if x == VK_UP.0 => Key::Up,
        x if x == VK_DOWN.0 => Key::Down,
        x if x == VK_HOME.0 => Key::Home,
        x if x == VK_END.0 => Key::End,
        x if x == VK_SPACE.0 => Key::Space,
        _ => Key::Other(vk),
    }
}

/// Bit 30 of lParam: the key was already down (auto-repeat).
fn is_repeat(lparam: isize) -> bool {
    (lparam as u32 & (1 << 30)) != 0
}

/// `WM_SETTINGCHANGE`: a system setting changed. lParam masquerades as a
/// pointer to UTF-16 naming the setting ([PAIN] #15); "ImmersiveColorSet"
/// means a theme change.
fn on_setting_change(hwnd: HWND, lparam: LPARAM) {
    let setting = decode_setting_name(lparam);
    let means_palette = matches!(
        setting.as_deref(),
        Some("ImmersiveColorSet" | "Accessibility" | "HighContrast")
    );
    if !means_palette {
        return;
    }
    let choice = theme::read();
    let Some(effect) = bundle(hwnd).with(|s| app::handle_settings_changed(s, choice)) else {
        return;
    };
    // The chrome follows the PALETTE, and the palette is the app's.
    // [PAIN] #38: the hint is a boolean: send both values.
    if let Some(dark) = bundle(hwnd).read(|s| app::wants_dark_chrome(s.theme)) {
        theme::set_dark_mode(hwnd, dark);
    }
    act(hwnd, effect);
}

/// The setting name a WM_SETTINGCHANGE broadcast carries, decoded from the
/// lParam pointer ([PAIN] #15). None when absent or unrepresentable - and
/// every arm decision treats None as "not ours".
fn decode_setting_name(lparam: LPARAM) -> Option<String> {
    if lparam.0 == 0 {
        return None;
    }
    // SAFETY: per the broadcast contract, lParam points at UTF-16 data
    // owned by the sender for the duration of the call. A bounded read:
    // up to 256 units, stopping at the terminator.
    let wide = unsafe {
        let ptr = lparam.0 as *const u16;
        (0..256)
            .map(|i| *ptr.add(i))
            .take_while(|&u| u != 0)
            .collect::<Vec<u16>>()
    };
    String::from_utf16(&wide).ok()
}

/// `WM_COMMAND`: a menu item or accelerator fired. LOWORD(wparam) is the id
/// the floor assigned from `app::MENUS`' flattened position; `app::command`
/// inverts it. Exit is platform work; every other command is the app's.
fn on_command(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> windows::core::Result<LRESULT> {
    let id = (wparam.0 & 0xFFFF) as u16;
    match app::command(id) {
        Some(Command::Exit) => close(hwnd)?,
        Some(command) => decide(hwnd, |s| app::handle_command(s, command)),
        None => {
            // Not ours: an id from some other source.
            // SAFETY: plain Win32 call.
            return Ok(unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
        }
    }
    Ok(LRESULT(0))
}

/// `bridge::MSG_RHO_LINE`: the rho reader thread posted one stdout line.
/// The line is parsed (pure) and handed to the app as an event; a closed
/// pipe arrives as `None`.
///
/// SAFETY: `lparam` must be a pointer posted by `rho::post_line`, taken once.
unsafe fn on_rho_line(hwnd: HWND, lparam: LPARAM) {
    // SAFETY: the lparam this arm was called with is the boxed line the
    // reader thread posted (bridge::post_line); taken exactly once, here.
    let Some(line) = (unsafe { bridge::take_line(lparam) }) else {
        return;
    };
    let effects = bundle(hwnd)
        .with(|s| match line {
            bridge::Line::Text(text) => app::handle_line(s, &text),
            bridge::Line::Closed(exit) => app::handle_closed_with(s, exit),
        })
        .unwrap_or_else(Effects::none);
    act(hwnd, effects);
}

/// Close the window (X, Alt+F4, File > Exit).
fn close(hwnd: HWND) -> windows::core::Result<()> {
    // SAFETY: plain Win32 call.
    unsafe { DestroyWindow(hwnd)? };
    Ok(())
}

/// A client-area position in pixels -> the same position in DIPs.
///
/// The ONE place a pointer position changes units. Pure: the caller
/// supplies the DPI, so this is testable with no window.
fn px_to_dip(x: i32, y: i32, dpi: (f32, f32)) -> app::Point {
    app::Point {
        x: x as f32 * 96.0 / dpi.0,
        y: y as f32 * 96.0 / dpi.1,
    }
}

/// Acts on an effect, then brings the window's title back in line with
/// the state. Every dispatch arm goes through here, so the title can never
/// go stale after a handler, whatever changed it.
pub(super) fn act(hwnd: HWND, effects: Effects) {
    execute(hwnd, effects);
    refresh_title(hwnd);
}

/// Asks the app to decide, then acts. The state is borrowed for the decision
/// and released before `act` runs (the reentrancy rule). A window with no
/// bundle yet is simply not asked, so it is not acted on either.
fn decide(hwnd: HWND, ask: impl FnOnce(&mut AppState) -> Effects) {
    if let Some(effects) = bundle(hwnd).with(ask) {
        act(hwnd, effects);
    }
}

/// The renderer's DPI, copied out through the bundle: what turns a client
/// pixel into a `Point` in DIPs.
fn dpi_at(hwnd: HWND) -> (f32, f32) {
    bundle(hwnd)
        .with_bundle(|b| b.renderer.dpi(hwnd))
        .unwrap_or((96.0, 96.0))
}

/// `WM_LBUTTONDOWN`: the left button went down. lParam's LOWORD/HIWORD are
/// the client coordinates in physical pixels - signed, so a drag that
/// starts left of the window still reports where. Converted to DIPs and
/// asked of the renderer, in order: which modal row, if any, is under
/// the point - resolved to the action of the row THAT WAS DRAWN; else
/// which transcript button (an approval's Approve, Deny or Redirect),
/// by the same rule and the scroll undone; else whether it is in the
/// composer box, which gives the composer the keyboard (or the body
/// takes it). The app decides what each means; with a panel open, its
/// scrim is the whole answer.
fn on_lbutton_down(hwnd: HWND, lparam: LPARAM) {
    let x = lparam.0 as u16 as i16 as i32;
    let y = (lparam.0 >> 16) as u16 as i16 as i32;
    let dpi = dpi_at(hwnd);
    let at = px_to_dip(x, y, dpi);
    let effects = bundle(hwnd)
        .with_bundle(|b| {
            // A press on transcript text may become a drag: anchor it
            // and take capture, so the moves and the release arrive
            // here even if the pointer leaves the window.
            if let Some(pos) = b.renderer.transcript_pos(at, b.renderer.scrolled_by()) {
                b.state.selection_anchor(pos);
                // SAFETY: plain Win32 call on our own window.
                let _ = unsafe { SetCapture(hwnd) };
            }
            if let Some(action) = b.renderer.modal_click(at) {
                return Some(app::handle_action(&mut b.state, action));
            }
            if let Some(action) = b.renderer.transcript_click(at, b.renderer.scrolled_by()) {
                return Some(app::handle_action(&mut b.state, action));
            }
            Some(b.state.handle_body_click(b.renderer.composer_click(at)))
        })
        .flatten();
    if let Some(effects) = effects {
        act(hwnd, effects);
    }
}

/// `WM_MOUSEMOVE` with the left button held: the body of a drag. The
/// app records nothing yet - the selection is captured once, at
/// release - so this only repaints the live highlight when a drag is
/// under way. Capture is taken on the press, so a drag that leaves the
/// window still reports where it is.
fn on_lbutton_drag(hwnd: HWND, lparam: LPARAM) {
    let (x, y) = client_xy(lparam);
    let at = px_to_dip(x, y, dpi_at(hwnd));
    let dragging = bundle(hwnd)
        .with_bundle(|b| {
            b.renderer
                .transcript_pos(at, b.renderer.scrolled_by())
                .map(|p| b.state.selection_extend(p))
                .is_some()
        })
        .unwrap_or(false);
    if dragging {
        // SAFETY: plain Win32 call; InvalidateRect has no preconditions.
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
}

/// `WM_LBUTTONUP`: the drag, if any, ends here. The app reads the text
/// between its anchor and this position from the rows as laid out NOW.
fn on_lbutton_up(hwnd: HWND, lparam: LPARAM) {
    // SAFETY: plain Win32 call; valid whether or not we hold capture.
    let _ = unsafe { ReleaseCapture() };
    let (x, y) = client_xy(lparam);
    let at = px_to_dip(x, y, dpi_at(hwnd));
    let effects = bundle(hwnd)
        .with_bundle(|b| {
            let Some(at) = b.renderer.transcript_pos(at, b.renderer.scrolled_by()) else {
                // Released off the transcript: the drag ends with nothing
                // new; whatever was selected stays selected.
                b.state.selection_cancel();
                return Effects::none();
            };
            let rows: Vec<Vec<app::layout::Row>> =
                b.renderer.transcript_rows_by_block().into_iter().collect();
            b.state.selection_end(at, &rows);
            Effects::one(Effect::Repaint)
        })
        .unwrap_or_else(Effects::none);
    act(hwnd, effects);
}

/// The LOWORD/HIWORD of a mouse message's lParam: client coordinates
/// in physical pixels, signed.
fn client_xy(lparam: LPARAM) -> (i32, i32) {
    let x = lparam.0 as u16 as i16 as i32;
    let y = (lparam.0 >> 16) as u16 as i16 as i32;
    (x, y)
}

/// The window title is a pure function of the state (`app::title_text`);
/// this copies it out and sets it. Owned data; no borrow across the call.
fn refresh_title(hwnd: HWND) {
    if bundle(hwnd).with_bundle(|b| b.title_borrowed) == Some(true) {
        // The harness's answer is in the title until it reads it.
        return;
    }
    let title = bundle(hwnd).read(app::title_text);
    if let Some(title) = title {
        // SAFETY: plain Win32 call; the HSTRING lives for the call.
        let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
    }
}

/// The only place an [`Effect`] becomes a Win32 call: the effects engine.
///
/// Executes the list in order, one call per effect - and nothing else.
fn execute(hwnd: HWND, effects: Effects) {
    for effect in effects.into_iter() {
        execute_one(hwnd, effect);
    }
}

/// One effect -> one Win32 call.
fn execute_one(hwnd: HWND, effect: Effect) {
    match effect {
        // Through the queue, never UpdateWindow: that paints now, on this
        // stack ([PAIN] #3]).
        Effect::Repaint => {
            // SAFETY: plain Win32 call.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        // The box pumps messages ([PAIN] #21]); it is safe because the
        // effect is owned data and no borrow is live here.
        Effect::Report(notice) => message::show(hwnd, &notice),
        // Native Win32 modal picker dialog ([PAIN] #20: pumps messages;
        // owned data, no borrow live here).
        Effect::ShowPicker(picker) => {
            if let Some(value) = dialog::pick(hwnd, &picker) {
                decide(hwnd, |s| app::handle_picker_result(s, picker.kind, value));
            }
        }
        // Native Win32 scrollable text dialog (Tools, Stats, Context, Help).
        Effect::ShowTextDialog(dialog) => {
            if let Some(button_id) = dialog::show_text(hwnd, &dialog) {
                decide(hwnd, |s| app::handle_text_dialog_result(s, button_id));
            }
        }
        // Native Win32 Branches modal dialog.
        Effect::ShowBranchesDialog(dialog) => {
            if let Some(result) = dialog::show_branches(hwnd, &dialog) {
                decide(hwnd, |s| app::handle_branches_dialog_result(s, result));
            }
        }
        // Write the line. A child that is gone (or was never started) is
        // a closed connection, reported as one - never a silent drop.
        Effect::Send(request) => {
            let written = bundle(hwnd).with_bundle(|b| match &b.rho {
                Some(child) => child.write(&request.line),
                None => Err(std::io::Error::other("rho is not running")),
            });
            // Two layers: the bundle door (`Option` - None is a window
            // on its way out, nothing to report to) and the write
            // (`io::Result`). A failed write is "not sent", and is said.
            let failure = match written {
                Some(Ok(())) | None => None,
                Some(Err(e)) => Some(e.to_string()),
            };
            if let Some(reason) = failure {
                let notice = app::Notice::error(
                    "Send to rho",
                    format!("Could not send {} to rho: {reason}.", request.kind.name()),
                );
                message::show(hwnd, &notice);
            }
        }
        Effect::CopyToClipboard(text) => {
            if !clipboard::write_text(hwnd, &text) {
                // Said, not swallowed: the paste will not be what the
                // user expects, and silence is how that was learned.
                for e in app::handle_clipboard_unavailable(app::CopyOrCut::Copy) {
                    execute_one(hwnd, e);
                }
            }
        }
        Effect::CutToClipboard(text) => {
            if clipboard::write_text(hwnd, &text) {
                // The write landed; NOW the draft goes.
                decide(hwnd, app::cut_confirmed);
            } else {
                for e in app::handle_clipboard_unavailable(app::CopyOrCut::Cut) {
                    execute_one(hwnd, e);
                }
            }
        }
        Effect::PasteFromClipboard => {
            if let Some(text) = clipboard::read_text(hwnd) {
                decide(hwnd, |s| app::handle_paste(s, &text));
            }
        }
        // Import session, in three steps: each a modal on the floor's side
        // and a pure handler on the app's ([PAIN] #20/#21: the dialogs
        // pump messages, so everything crossing is owned data).
        Effect::PickImportFile => {
            let chosen = dialog::choose_open_file(hwnd, app::IMPORT_FILTERS)
                .map(|path| (path.display().to_string(), import::size_of(&path)));
            decide(hwnd, |s| match &chosen {
                Some((path, size)) => app::handle_import_file_chosen(s, path.clone(), *size),
                None => Effects::none(),
            });
        }
        Effect::ConfirmImport { notice, path } => {
            let yes = matches!(message::ask(hwnd, &notice), message::Answer::Yes);
            decide(hwnd, |s| app::handle_import_confirmed(s, path.clone(), yes));
        }
        // Export session: the Save dialog, then the write - each on the
        // floor's side, each reporting back through a pure handler.
        Effect::PickExportFile { suggested } => {
            let chosen = dialog::choose_save_file(hwnd, app::EXPORT_FILTERS, &suggested)
                .map(|p| p.display().to_string());
            decide(hwnd, |s| app::handle_export_file_chosen(s, chosen));
        }
        Effect::WriteExportFile {
            path,
            jsonl,
            entry_count,
        } => {
            let written = import::write_archive(std::path::Path::new(&path), &jsonl);
            decide(hwnd, |s| {
                app::handle_export_written(s, path.clone(), written, entry_count)
            });
        }
        Effect::ReadImportFile { path } => {
            // Bounded by the limit rho advertised: a file that grew between
            // the pick and the read still cannot balloon the read.
            let limit = bundle(hwnd).read(|s| s.max_import_bytes).flatten();
            let text = import::read_archive(std::path::Path::new(&path), limit);
            decide(hwnd, |s| {
                app::handle_import_file_read(s, path.clone(), text)
            });
        }
    }
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn pixels_to_dips_at_100_percent_is_identity() {
        let p = px_to_dip(120, 48, (96.0, 96.0));
        assert_eq!((p.x, p.y), (120.0, 48.0));
    }

    #[test]
    fn pixels_to_dips_at_150_percent_shrinks_by_the_scale() {
        let p = px_to_dip(150, 75, (144.0, 144.0));
        assert_eq!((p.x, p.y), (100.0, 50.0));
    }

    #[test]
    fn repeat_is_bit_30() {
        assert!(!is_repeat(0));
        assert!(is_repeat(1 << 30));
    }

    #[test]
    fn named_keys_map_and_the_rest_pass_through() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_ESCAPE, VK_F5};
        assert_eq!(vk_to_key(VK_ESCAPE.0), Key::Escape);
        assert_eq!(vk_to_key(VK_DELETE.0), Key::Delete);
        assert_eq!(vk_to_key(VK_F5.0), Key::Other(VK_F5.0));
    }
}
