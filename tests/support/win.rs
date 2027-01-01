//! The Win32 calls the harness makes, typed, through the `windows` crate.
//!
//! Everything here is what the PowerShell harness this replaces did
//! with 23 `[DllImport]`s, and nothing more. A function returns `Result` or `Option`, says
//! `// SAFETY:` why it is sound, and never hides a failure.

#![allow(unsafe_code)]

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, RDW_ALLCHILDREN, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetClientRect, GetDlgCtrlID,
    GetWindowThreadProcessId, HWND_TOPMOST, IDCANCEL, IDNO, IDOK, IDYES, IsWindow, IsWindowVisible,
    PostMessageW, SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SendMessageTimeoutW, SendMessageW, SetWindowPos, SetWindowTextW, WM_CHAR, WM_COMMAND,
    WM_GETTEXT, WM_GETTEXTLENGTH, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NULL, WM_SETTEXT,
};

/// Once per process, before any window call: per-monitor-v2, the same as
/// the app. Without it every rect is virtualized to 96 DPI and every
/// pixel check lands in the wrong place.
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: a process-wide setting with no precondition beyond "no
        // HWND yet", which `Once` + "first line of the test" guarantee.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
    });
}

pub fn pid_of(h: HWND) -> u32 {
    // SAFETY: `h` is a live HWND the caller holds.
    unsafe {
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        p
    }
}

pub fn text(h: HWND) -> String {
    // ONE message. Two - GETTEXTLENGTH, then GETTEXT - let the app's
    // loop run in between, and a title that changes across that gap
    // (the query answer, then `refresh_title` after an effect) is read
    // with the OTHER's length: a truncated answer, or an answer with
    // the real title's tail. A fixed buffer, as large as a title may
    // be, and the one call that reports what it wrote.
    const CAP: usize = 64 * 1024;
    // SAFETY: `WM_GETTEXT` with a buffer we own and sized; a plain
    // message to a window of any process. The return value is the
    // count written, never more than the buffer.
    unsafe {
        let mut buf = vec![0u16; CAP];
        let got = SendMessageW(
            h,
            WM_GETTEXT,
            Some(WPARAM(CAP)),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
        .0 as usize;
        String::from_utf16_lossy(&buf[..got.min(CAP - 1)])
    }
}

pub fn class_name(h: HWND) -> String {
    // SAFETY: writes at most 64 u16s into a 64-u16 buffer.
    unsafe {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

pub fn client_rect(h: HWND) -> RECT {
    // SAFETY: out-param; failure leaves the zeroed RECT.
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(h, &mut r);
        r
    }
}

pub fn width(r: RECT) -> i32 {
    r.right - r.left
}

pub fn height(r: RECT) -> i32 {
    r.bottom - r.top
}

pub fn dpi(h: HWND) -> u32 {
    // SAFETY: any HWND; 96 if invalid.
    unsafe { GetDpiForWindow(h) }
}

pub fn post(h: HWND, msg: u32, w: usize, l: isize) {
    // SAFETY: PostMessageW to any HWND; failure (a dead window) is fine.
    unsafe {
        let _ = PostMessageW(Some(h), msg, WPARAM(w), LPARAM(l));
    }
}

/// The message the harness sends to ask "what are you showing?". The app
/// answers by setting its TITLE to `app::visible_text` for the duration
/// of one read; the harness reads it with `text` and the app's next
/// `act` puts the real title back. WM_APP + 100, in the application's
/// own range, far from the floor's own messages.
pub const MSG_QUERY_TEXT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 100;

/// "Where is the open modal's row `i`?". The app answers the same way:
/// the TITLE becomes "x,y,w,h" of the row's drawn rect, in PHYSICAL
/// pixels, or "none". WM_APP + 101.
pub const MSG_QUERY_MODAL_RECT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 101;

/// The drawn rect, in physical pixels, of the open modal's row `i`:
/// send the query, read the title. `None` when the app says none.
pub fn query_modal_rect(h: HWND, i: usize) -> Option<(i32, i32, i32, i32)> {
    // SAFETY: a message in the app's own range to a window of any
    // process; the app's arm sets its title and returns 0.
    let _ = unsafe { SendMessageW(h, MSG_QUERY_MODAL_RECT, Some(WPARAM(i)), None) };
    rect_from_title(text(h))
}

/// A "left,top,right,bottom" of four integers in the title - the
/// answer to a rect query - or `None` for the "none" the app answers
/// when there is no such rect.
fn rect_from_title(t: String) -> Option<(i32, i32, i32, i32)> {
    let mut parts = t.split(',');
    let mut n = || parts.next().and_then(|p| p.trim().parse::<i32>().ok());
    match (n(), n(), n(), n()) {
        (Some(a), Some(b), Some(c), Some(d)) => Some((a, b, c, d)),
        _ => None,
    }
}

pub const MSG_QUERY_COMPOSER_RECT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 104;

/// The composer box's drawn rect, in physical pixels: `(x, y, w, h)`.
pub fn query_composer_rect(h: HWND) -> Option<(i32, i32, i32, i32)> {
    // SAFETY: a message in the app's own range to a window of any
    // process; the app's arm sets its title and returns 0.
    unsafe {
        let _ = SendMessageW(h, MSG_QUERY_COMPOSER_RECT, None, None);
    }
    rect_from_title(text(h))
}

pub const MSG_QUERY_TRANSCRIPT_RECT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 105;
pub const MSG_QUERY_HEADER_HEIGHT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 106;
pub const MSG_QUERY_CONTENT_HEIGHT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 107;
pub const MSG_QUERY_BUTTON_RECT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 108;
pub const MSG_QUERY_TEXT_ROW_RECT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 109;
pub const MSG_QUERY_SELECTION: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 110;

/// The transcript selection as the app holds it: `anchor-focus-text`,
/// positions as `block.row.utf16`, or "none".
pub fn query_selection(h: HWND) -> String {
    // SAFETY: a message in the app's own range to a window of any
    // process; the arm sets the title and returns 0.
    unsafe {
        let _ = SendMessageW(h, MSG_QUERY_SELECTION, None, None);
    }
    text(h)
}

/// The transcript's total laid-out height, in physical pixels - the
/// zoom scenario's ruler: bigger type lays the same text out taller.
pub fn query_content_height(h: HWND) -> Option<i32> {
    // SAFETY: a message in the app's own range to a window of any
    // process; the arm sets the title and returns 0.
    unsafe {
        let _ = SendMessageW(h, MSG_QUERY_CONTENT_HEIGHT, None, None);
    }
    text(h).trim().parse().ok()
}

/// The header strip's height in physical pixels, as the app draws it.
pub fn query_header_height(h: HWND) -> Option<i32> {
    // SAFETY: a message in the app's own range to a window of any
    // process; the app's arm sets its title and returns 0.
    unsafe {
        let _ = SendMessageW(h, MSG_QUERY_HEADER_HEIGHT, None, None);
    }
    text(h).trim().parse().ok()
}

/// Empty the clipboard, so that what a scenario reads AFTER an action can
/// only have come from that action. (A copy test that reads a stale
/// clipboard passes with the copy sabotaged away - it did.)
pub fn empty_clipboard(h: HWND) {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard};
    // SAFETY: opened against a live window and closed on every path;
    // EmptyClipboard is only legal while open, and is called only then.
    unsafe {
        if OpenClipboard(Some(h)).is_ok() {
            let _ = EmptyClipboard();
            let _ = CloseClipboard();
        }
    }
}

/// What the clipboard holds, as UTF-16 text with line endings left as
/// Windows stores them (CRLF) - so a scenario can assert on exactly what
/// another program would paste. `None` when it holds no text.
/// The clipboard, held OPEN by the harness until dropped - so the
/// app's own write fails, as it would when another program has it.
/// Contention on demand, for the failure scenarios.
pub struct ClipboardHold(#[allow(dead_code)] pub ());

/// Open and hold the clipboard, with NO owner, until the guard drops.
/// Not against the app's own window: `OpenClipboard(hwnd)` makes that
/// window the clipboard's OWNER, and the owner may reopen it - the
/// hold was transparent to the app and the cut sailed through. With no
/// owner, the app's `OpenClipboard(Some(its_hwnd))` fails for as long
/// as this thread holds it, which is the contention being staged.
pub fn hold_clipboard() -> Option<ClipboardHold> {
    use windows::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..10 {
        // SAFETY: plain Win32 call; no window is named.
        if unsafe { OpenClipboard(None) }.is_ok() {
            return Some(ClipboardHold(()));
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    None
}

impl Drop for ClipboardHold {
    fn drop(&mut self) {
        // SAFETY: plain Win32 call; closes whatever this thread opened.
        unsafe {
            let _ = windows::Win32::System::DataExchange::CloseClipboard();
        }
    }
}

/// `OpenClipboard`, up to ten tries over ~100 ms - the app's own
/// rule (`clipboard::ClipboardGuard::open`), so the two sides agree on
/// how long the other may hold it.
fn open_with_retry(h: HWND) -> Option<()> {
    use windows::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..10 {
        // SAFETY: plain Win32 call against a live window.
        if unsafe { OpenClipboard(Some(h)) }.is_ok() {
            return Some(());
        }
        if attempt < 9 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    None
}

pub fn clipboard_text(h: HWND) -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    // SAFETY: the clipboard is opened against a live window and closed on
    // every path; the handle returned by GetClipboardData is borrowed and
    // not freed, and the slice is bounded by the allocation's own size.
    unsafe {
        // Open, retrying: the app's write and the harness's empty may
        // still hold the clipboard for a few milliseconds, and a single
        // OpenClipboard fails at once rather than waiting - which read
        // as "nothing on the clipboard" after a copy that succeeded.
        open_with_retry(h)?;
        let out = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let hmem = HGLOBAL(handle.0);
            let units = (GlobalSize(hmem) / size_of::<u16>()) as usize;
            if units == 0 {
                return None;
            }
            let ptr = GlobalLock(hmem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let slice = std::slice::from_raw_parts(ptr, units);
            let len = slice.iter().position(|&u| u == 0).unwrap_or(units);
            let text = String::from_utf16_lossy(&slice[..len]);
            let _ = GlobalUnlock(hmem);
            Some(text)
        })();
        let _ = CloseClipboard();
        out
    }
}

/// The drawn rect of BLOCK `block`'s button whose label is `label`, in
/// physical client pixels. The label is passed in the window's title,
/// which the app reads before answering in the same place - so the
/// answer overwrites the question, and the next `act` restores the real
/// title. By label, not ordinal: adding a button elsewhere moves nothing.
/// The drawn rect of block `block`'s first text row, physical client
/// pixels - where a drag over a message starts. `None` if the block
/// has no text (or is not laid out).
pub fn query_text_row_rect(h: HWND, block: usize) -> Option<(i32, i32, i32, i32)> {
    // SAFETY: a message in the app's own range to a window of any
    // process; the arm answers in the title and returns 0.
    unsafe {
        let _ = SendMessageW(h, MSG_QUERY_TEXT_ROW_RECT, Some(WPARAM(block)), None);
    }
    rect_from_title(text(h))
}

pub fn query_button_rect(h: HWND, block: usize, label: &str) -> Option<(i32, i32, i32, i32)> {
    // SAFETY: a message in the app's own range to a window of any
    // process; the arm reads the title, answers in it, and returns 0.
    unsafe {
        let _ = SetWindowTextW(h, &windows::core::HSTRING::from(label));
        let _ = SendMessageW(h, MSG_QUERY_BUTTON_RECT, Some(WPARAM(block)), None);
    }
    rect_from_title(text(h))
}

/// A transcript row's drawn rect, in physical client pixels:
/// `(x, y, w, h)`; `None` when the app says none.
pub fn query_transcript_rect(h: HWND, i: usize) -> Option<(i32, i32, i32, i32)> {
    // SAFETY: a message in the app's own range to a window of any
    // process; the app's arm sets its title and returns 0.
    unsafe {
        let _ = SendMessageW(h, MSG_QUERY_TRANSCRIPT_RECT, Some(WPARAM(i)), None);
    }
    rect_from_title(text(h))
}

/// What the window is showing, as the app reports it: send the query,
/// read the title. Synchronous (`SendMessageW`), so the answer is the
/// app's state AFTER every message the harness has posted so far.
pub fn query_text(h: HWND) -> String {
    // SAFETY: a message in the app's own range to a window of any
    // process; the app's arm sets its title and returns 0.
    let _ = unsafe { SendMessageW(h, MSG_QUERY_TEXT, None, None) };
    text(h)
}

/// The marker the harness POSTS to fence, and the query it SENDS to
/// ask for the count. WM_APP + 102 / 103, the floor's arms.
pub const MSG_FENCE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 102;
pub const MSG_QUERY_FENCE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 103;

/// The app's fence count, read now: a SENT query, answered at once.
pub fn fence_count(h: HWND) -> u64 {
    // SAFETY: messages in the app's own range to a window of any
    // process; the arm sets the title and returns 0.
    unsafe {
        let _ = SendMessageW(h, MSG_QUERY_FENCE, None, None);
    }
    text(h).trim().parse().unwrap_or(0)
}

/// Block until the app has processed every message queued before this
/// call. NOT `SendMessage(WM_NULL)`: a SENT message is dispatched at
/// the target's next queue poll, BEFORE the posted messages already in
/// its queue - so it fenced nothing that was posted, and a read right
/// after a posted key saw pre-key state one time in three. A POSTED
/// marker is a fence: the queue is FIFO, so once the app has processed
/// it, it has processed everything posted before it. The count it
/// bumps is read with a sent query, which IS answered at once.
pub fn fence(h: HWND) {
    let before = fence_count(h);
    post(h, MSG_FENCE, 0, 0);
    // The sent query below is answered at the next poll, and the posted
    // marker ahead of it in the queue may or may not have been
    // dequeued yet - so ask until the count moves.
    for _ in 0..10_000 {
        if fence_count(h) > before {
            return;
        }
        // Let the app's thread run.
        std::thread::yield_now();
    }
}

/// The visible, titled top-level windows of `pid` - the app's main
/// window and any dialog it owns.
pub fn windows_of(pid: u32) -> Vec<HWND> {
    // SAFETY: `EnumWindows` calls `cb` with live HWNDs; `l` carries a
    // `&mut Vec` that outlives the call.
    unsafe {
        let mut state = (pid, Vec::<HWND>::new());
        let _ = EnumWindows(Some(cb_windows), LPARAM(&mut state as *mut _ as isize));
        return state.1;

        unsafe extern "system" fn cb_windows(h: HWND, l: LPARAM) -> windows::core::BOOL {
            // SAFETY: `l` is the `&mut (u32, Vec)` the caller pinned for
            // the duration of `EnumWindows`.
            let (pid, found) = unsafe { &mut *(l.0 as *mut (u32, Vec<HWND>)) };
            // SAFETY: `h` is a live top-level HWND during the enumeration.
            let visible = unsafe { IsWindowVisible(h) }.as_bool();
            if pid_of(h) == *pid && visible {
                found.push(h);
            }
            true.into()
        }
    }
}

/// The first window of `pid` whose class is `class`.
pub fn find_by_class(pid: u32, class: &str) -> Option<HWND> {
    windows_of(pid)
        .into_iter()
        .find(|h| class_name(*h) == class)
}

/// The text of the first child of `h` with control id `id`. A message
/// box's body is `0xFFFF`; its buttons are their ids (IDOK = 1...).
pub fn child_text(h: HWND, id: i32) -> Option<String> {
    child_texts(h, id).into_iter().next()
}

/// The text of EVERY child of `h` with control id `id`, outermost first -
/// a common dialog's file-name ComboBox (1148) and the Edit inside it
/// share the id, and only the Edit holds what the operator sees.
pub fn child_texts(h: HWND, id: i32) -> Vec<String> {
    // SAFETY: `EnumChildWindows` with an out-param that outlives the call.
    unsafe {
        let mut state = (id, Vec::<String>::new());
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_child),
            LPARAM(&mut state as *mut _ as isize),
        );
        state.1
    }
}

/// The first descendant of `h` whose window class is `class`.
pub fn child_by_class(h: HWND, class: &str) -> Option<HWND> {
    // SAFETY: `EnumChildWindows` with an out-param that outlives the call.
    unsafe {
        let mut state = (class, None::<HWND>);
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_class),
            LPARAM(&mut state as *mut _ as isize),
        );
        state.1
    }
}

/// The callback `child_by_class` hands `EnumChildWindows`: the first
/// descendant whose class matches.
unsafe extern "system" fn cb_class(c: HWND, l: LPARAM) -> windows::core::BOOL {
    // SAFETY: `l` is the `&mut (&str, Option<HWND>)` the caller pinned,
    // alive for the whole enumeration.
    let (want, found) = unsafe { &mut *(l.0 as *mut (&str, Option<HWND>)) };
    if class_name(c) == *want {
        *found = Some(c);
        return false.into();
    }
    true.into()
}

/// The callback `child_texts` hands `EnumChildWindows`: collect the text
/// of each descendant whose control id matches.
unsafe extern "system" fn cb_child(c: HWND, l: LPARAM) -> windows::core::BOOL {
    // SAFETY: `l` is the `&mut (i32, Vec<String>)` the caller pinned, alive
    // for the whole enumeration.
    let (want, found) = unsafe { &mut *(l.0 as *mut (i32, Vec<String>)) };
    // SAFETY: `c` is a live child HWND the enumeration handed us.
    if unsafe { GetDlgCtrlID(c) } == *want {
        found.push(text(c));
    }
    true.into()
}

/// The first child of `h` with control id `id`, as a handle.
pub fn child_by_id(h: HWND, id: i32) -> Option<HWND> {
    let mut state = (id, None::<HWND>);
    // SAFETY: `lparam` is the `&mut (i32, Option<HWND>)` the caller
    // pinned; the callback reads a window property only.
    unsafe {
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_by_id),
            LPARAM(&mut state as *mut _ as isize),
        );
    }
    state.1
}

unsafe extern "system" fn cb_by_id(c: HWND, l: LPARAM) -> windows::core::BOOL {
    // SAFETY: `l` is the `&mut (i32, Option<HWND>)` the caller pinned.
    let (want, found) = unsafe { &mut *(l.0 as *mut (i32, Option<HWND>)) };
    // SAFETY: `c` is a live child HWND.
    if unsafe { GetDlgCtrlID(c) } == *want {
        *found = Some(c);
        return false.into();
    }
    true.into()
}

/// A left click at client (x, y), in physical pixels.
pub fn click(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 0, lp.0);
    post(h, WM_LBUTTONDOWN, 1, lp.0); // MK_LBUTTON
    post(h, WM_LBUTTONUP, 0, lp.0);
}

/// A left press at client (x, y), physical pixels, without the release.
/// The start of a drag; pair with `button_up`. Fenced, so the next
/// step's messages queue strictly after it.
pub fn button_down(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 0, lp.0);
    post(h, WM_LBUTTONDOWN, 1, lp.0); // MK_LBUTTON
    fence(h);
}

/// A pointer move to client (x, y), physical pixels. The body of a drag.
pub fn mouse_move(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEMOVE, 1, lp.0); // MK_LBUTTON: dragging
    fence(h);
}

/// A left release at client (x, y), physical pixels. The end of a drag.
pub fn button_up(h: HWND, x: i32, y: i32) {
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_LBUTTONUP, 0, lp.0);
    fence(h);
}

/// A wheel notch at SCREEN (x, y), physical pixels - the way Windows
/// posts it ([PAIN] #55: WM_MOUSEWHEEL's position is screen, not
/// client). `delta` is Win32's: 120 per notch, positive away from the
/// user.
pub fn wheel(h: HWND, x: i32, y: i32, delta: i16) {
    // Delta in the high word; the low word (modifier keys) is zero.
    let w = (delta as u16 as usize) << 16;
    let lp = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
    post(h, WM_MOUSEWHEEL, w, lp.0);
    fence(h);
}

/// Where the client area's (0, 0) is on the screen, in physical pixels.
/// ClientToScreen, so a scenario can turn a client position into the
/// screen position a wheel message carries.
pub fn client_origin(h: HWND) -> super::Result<(i32, i32)> {
    // SAFETY: any HWND; the call fills the POINT or leaves it alone.
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: any HWND; the call fills the POINT or reports failure.
    unsafe { ClientToScreen(h, &mut p) }
        .ok()
        .map_err(|e| super::app::Failure(format!("ClientToScreen: {e}")))?;
    Ok((p.x, p.y))
}

/// A key press and release, by virtual-key code. Fenced.
pub fn key(h: HWND, vk: u32) {
    post(h, WM_KEYDOWN, vk as usize, 0);
    post(h, WM_KEYUP, vk as usize, 0);
    fence(h);
}

/// Type text as the keyboard would: one WM_CHAR per UTF-16 unit,
/// posted (so the WndProc pairs surrogates itself), then a fence.
/// Enter and Backspace are NOT text here - use `key` for those, as
/// the OS delivers them as WM_KEYDOWN first.
pub fn type_text(h: HWND, text: &str) {
    for unit in text.encode_utf16() {
        post(h, WM_CHAR, unit as usize, 1);
    }
    fence(h);
}

/// A menu command by id.
pub fn command(h: HWND, id: u32) {
    post(h, WM_COMMAND, id as usize, 0);
}

/// WM_CLOSE.
pub fn close(h: HWND) {
    post(h, 0x0010, 0, 0);
}

// ---- pixels ---------------------------------------------------------------

/// A captured client area: top-down, BGRA, PHYSICAL pixels.
pub struct Bitmap {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u8>,
}

/// An `app::Rgba`'s first three channels, as the pixel checks spell them.
/// A pixel's colour, as the capture reads it and the palettes state it.
pub type Rgb = (u8, u8, u8);

pub fn rgb(c: rho_win32::app::Rgba) -> Rgb {
    (c.0, c.1, c.2)
}

impl Bitmap {
    pub fn rgb(&self, x: i32, y: i32) -> (u8, u8, u8) {
        let i = ((y as usize) * (self.w as usize) + x as usize) * 4;
        (self.px[i + 2], self.px[i + 1], self.px[i])
    }

    /// Far enough from `paper` to be a drawn thing - the PS1 threshold.
    pub fn is_ink(&self, x: i32, y: i32, paper: (u8, u8, u8)) -> bool {
        let c = self.rgb(x, y);
        (c.0 as i32 - paper.0 as i32).abs()
            + (c.1 as i32 - paper.1 as i32).abs()
            + (c.2 as i32 - paper.2 as i32).abs()
            > 60
    }

    /// How many pixels inside `r` differ between two captures - the
    /// highlight's own account, read as pixels: a tint behind the
    /// glyphs changes nearly every pixel of the swept rect, and an
    /// unpainted one changes none.
    pub fn changed(&self, other: &Bitmap, r: RECT) -> usize {
        let mut n = 0;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                if self.rgb(x, y) != other.rgb(x, y) {
                    n += 1;
                }
            }
        }
        n
    }

    pub fn count_ink(&self, r: RECT, paper: (u8, u8, u8)) -> usize {
        let mut n = 0;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                if self.is_ink(x, y, paper) {
                    n += 1;
                }
            }
        }
        n
    }

    /// The bounding box of pixels within `tol` of `colour` inside `r` -
    /// a specific colour, not "anything that is not the paper". The
    /// click marker is a hard-edged square of `theme.marker`, so its box
    /// is read directly.
    pub fn colour_bbox(&self, r: RECT, colour: (u8, u8, u8), tol: i32) -> Option<RECT> {
        let close = |c: (u8, u8, u8)| {
            (c.0 as i32 - colour.0 as i32).abs() <= tol
                && (c.1 as i32 - colour.1 as i32).abs() <= tol
                && (c.2 as i32 - colour.2 as i32).abs() <= tol
        };
        let mut b: Option<RECT> = None;
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                if close(self.rgb(x, y)) {
                    b = Some(match b {
                        None => RECT {
                            left: x,
                            top: y,
                            right: x + 1,
                            bottom: y + 1,
                        },
                        Some(b) => RECT {
                            left: b.left.min(x),
                            top: b.top.min(y),
                            right: b.right.max(x + 1),
                            bottom: b.bottom.max(y + 1),
                        },
                    });
                }
            }
        }
        b
    }

    /// Write a 24-bit BMP by hand - no image crate in the harness. For a
    /// human, after a failure. Kept though no scenario calls it: it is
    /// the instrument for rule 12 (a capture that looks wrong is looked
    /// at, not debugged), and `#[allow]` on a diagnostic is cheaper than
    /// re-deriving it under pressure. Earned its keep the day the capture itself
    /// turned out to be a white/black mask: no histogram answers "what
    /// IS this"; a picture does.
    #[allow(dead_code)] // rule 12's instrument; see the doc comment
    pub fn save(&self, path: &std::path::Path) -> std::io::Result<()> {
        let row = ((self.w * 3 + 3) / 4) * 4;
        let size = 54 + (row * self.h) as u32;
        let mut f = Vec::with_capacity(size as usize);
        f.extend_from_slice(b"BM");
        f.extend_from_slice(&size.to_le_bytes());
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(&54u32.to_le_bytes());
        f.extend_from_slice(&40u32.to_le_bytes());
        f.extend_from_slice(&self.w.to_le_bytes());
        f.extend_from_slice(&(-self.h).to_le_bytes());
        f.extend_from_slice(&1u16.to_le_bytes());
        f.extend_from_slice(&24u16.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&((row * self.h) as u32).to_le_bytes());
        f.extend_from_slice(&2835u32.to_le_bytes());
        f.extend_from_slice(&2835u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        for y in 0..self.h {
            for x in 0..self.w {
                let i = ((y * self.w + x) * 4) as usize;
                f.push(self.px[i]);
                f.push(self.px[i + 1]);
                f.push(self.px[i + 2]);
            }
            let pad = (row - self.w * 3) as usize;
            f.extend(std::iter::repeat_n(0u8, pad));
        }
        std::fs::write(path, f)
    }
}

/// The OTHER capture: a copy of the screen, over the client area. Goes
/// through the compositor, so it needs the window on top and unobscured,
/// and colours may shift by the colour profile - which a probe can
/// measure. For the day PrintWindow stops rendering D2D content.
#[allow(dead_code)] // rule 12's cross-check; unused until a capture lies
/// Put the window TOPMOST for the duration of a screen capture: the
/// compositor copy sees whatever is on top, and a background process
/// cannot take the foreground (SetForegroundWindow refuses - honestly,
/// and a scenario here tried). TOPMOST is granted to any process for its
/// own window, needs no activation, and is undone by [`untop`]. A
/// scenario that reads pixels brackets its capture with the two.
pub fn top(h: HWND) {
    // SAFETY: a Z-order change on a window the caller owns; no pointers.
    unsafe {
        let _ = SetWindowPos(
            h,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// Return a window made TOPMOST by [`top`] to the normal Z order.
pub fn untop(h: HWND) {
    // SAFETY: as `top`; HWND_NOTOPMOST only clears the TOPMOST bit.
    unsafe {
        let _ = SetWindowPos(
            h,
            Some(windows::Win32::UI::WindowsAndMessaging::HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn capture_screen(h: HWND) -> super::app::Result<Bitmap> {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    // SAFETY: handles are checked; every object is deleted on every path.
    unsafe {
        let cr = client_rect(h);
        let (w, hgt) = (width(cr), height(cr));
        let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        let _ = ClientToScreen(h, &mut pt);
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(Some(sdc));
        let bmp = CreateCompatibleBitmap(sdc, w, hgt);
        let old = SelectObject(mdc, bmp.into());
        BitBlt(mdc, 0, 0, w, hgt, Some(sdc), pt.x, pt.y, SRCCOPY)
            .map_err(|e| super::app::Failure(format!("BitBlt: {e}")))?;
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -hgt,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * hgt * 4) as usize];
        let lines = GetDIBits(
            mdc,
            bmp,
            0,
            hgt as u32,
            Some(px.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        if lines == 0 {
            return Err(super::app::Failure("GetDIBits returned no lines".into()));
        }
        Ok(Bitmap { w, h: hgt, px })
    }
}

/// `PrintWindow` the whole window, frame and all: the one place the
/// harness asks the compositor for pixels. [`capture`] crops it.
/// `PW_RENDERFULLCONTENT`
/// is the compositor's view: D2D content included, colours exact (a screen
/// copy goes through the compositor and shifts them).
fn print_window(h: HWND) -> super::app::Result<Bitmap> {
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    // [PAIN] #53: PrintWindow is filed under Storage::Xps in the windows
    // crate - the SDK's header grouping, not Win32's - and needs the
    // Win32_Storage_Xps feature. It is a user32 call about windows.
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    // PW_RENDERFULLCONTENT (2): the compositor's view, so D2D content is
    // included and colours are exact. The crate names only PW_CLIENTONLY;
    // the SDK's value is 2 and has been since Windows 8.1.
    const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    use super::app::Failure;

    // SAFETY: every handle below is checked; every object is deleted on
    // every path, including the error ones.
    unsafe {
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let (fw, fh) = (width(wr), height(wr));

        let hdc = GetDC(Some(h));
        let mdc = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, fw, fh);
        let old = SelectObject(mdc, bmp.into());
        PrintWindow(h, mdc, PW_RENDERFULLCONTENT)
            .ok()
            .map_err(|e| Failure(format!("PrintWindow: {e}")))?;
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: fw,
                biHeight: -fh,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut full = vec![0u8; (fw * fh * 4) as usize];
        let lines = GetDIBits(
            mdc,
            bmp,
            0,
            fh as u32,
            Some(full.as_mut_ptr() as *mut _),
            &mut bi,
            DIB_RGB_COLORS,
        );
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mdc);
        ReleaseDC(Some(h), hdc);
        if lines == 0 {
            return Err(Failure("GetDIBits returned no lines".into()));
        }
        Ok(Bitmap {
            w: fw,
            h: fh,
            px: full,
        })
    }
}

/// `PrintWindow` the whole window, frame and all - the title bar, the
/// menu, the client area. For the day a picture of the app is wanted
/// (the README's shot, `docs/window.png`); a scenario asserts on the
/// client area, so it uses [`capture`], which crops this. Re-shoot
/// from a scratch scenario: launch on a file, place the marker,
/// `capture_window(hwnd)?.save(path)`, then `magick path.bmp
/// docs/window.png`. Not a scenario because nothing asserts on a
/// picture's look - a person looks at it.
#[allow(dead_code)] // the README's shot; see the doc comment
pub fn capture_window(h: HWND) -> super::app::Result<Bitmap> {
    print_window(h)
}

/// The client area of a [`capture_window`], cropped: what a scenario
/// asserts on. The frame is chrome the OS draws, not the app's.
pub fn capture(h: HWND) -> super::app::Result<Bitmap> {
    use super::app::Failure;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let full = print_window(h)?;
    let cr = client_rect(h);
    let (w, hgt) = (width(cr), height(cr));
    // SAFETY: two read-only geometry queries on a window the caller
    // owns; neither touches memory beyond the out-parameters.
    let (ox, oy) = unsafe {
        let mut pt = windows::Win32::Foundation::POINT { x: 0, y: 0 };
        let _ = ClientToScreen(h, &mut pt);
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        (pt.x - wr.left, pt.y - wr.top)
    };
    let fw = full.w;
    let mut px = Vec::with_capacity((w * hgt * 4) as usize);
    for y in 0..hgt {
        let src = ((oy + y) * fw + ox) as usize * 4;
        if src + (w as usize) * 4 > full.px.len() {
            return Err(Failure(
                "client area lies outside the captured window".into(),
            ));
        }
        px.extend_from_slice(&full.px[src..src + (w as usize) * 4]);
    }
    Ok(Bitmap { w, h: hgt, px })
}

/// The shortcut hint as the floor spells it in a menu row: modifiers in
/// a fixed order, the key upper-cased, joined with "+". A second
/// spelling of `win::menu`'s private one, on purpose - the scenario
/// `menu_matches_the_data` compares the WINDOW's hint against this, so
/// if the two ever drift the e2e suite fails by name. The alternative,
/// reaching into the floor from the harness, is worse.
pub fn shortcut_text(key: char, ctrl: bool, shift: bool) -> String {
    let mut text = String::new();
    if ctrl {
        text.push_str("Ctrl+");
    }
    if shift {
        text.push_str("Shift+");
    }
    text.push(key.to_ascii_uppercase());
    text
}

// ---- the menu ---------------------------------------------------------------

/// One row of a menu as the window carries it: what `app::MENU` claims,
/// read back. `command` is `None` for a separator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRow {
    /// The command id, exactly as the window will report it in WM_COMMAND.
    pub id: u32,
    /// The text with the accelerator marker (`&`) stripped: "Save As...", and the
    /// hint after the tab, if any: "Ctrl+Shift+S".
    pub text: String,
    /// The text after the tab, if any - the shortcut hint.
    pub hint: Option<String>,
    pub separator: bool,
}

/// Every menu bar item: its label, and the rows of its dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuTop {
    /// The top-level label with the accelerator marker stripped: "File".
    pub label: String,
    pub rows: Vec<MenuRow>,
}

/// The menu the window ACTUALLY carries - read back from the window, so
/// a claim about a menu row is a fact about the window and not about
/// `app::MENU`. Cross-process: a menu is a kernel object and Win32
/// marshals the read, the same way it does for a window's text.
pub fn menu_rows(h: HWND) -> super::app::Result<Vec<MenuTop>> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenu, GetMenuItemCount, GetMenuItemInfoW, GetMenuStringW, GetSubMenu, MENU_ITEM_FLAGS,
        MENUITEMINFOW, MF_BYPOSITION, MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STRING,
    };
    /// Read one item by position: id, type, and text. `mii.cch` is in
    /// OUT for the text length, so the text is fetched in a second call
    /// sized to it - the documented two-step.
    fn item(
        hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
        pos: u32,
    ) -> Option<(u32, bool, String)> {
        let mut mii = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_FTYPE | MIIM_STRING,
            ..Default::default()
        };
        // SAFETY: `hmenu` is live (it is the window's bar, or a submenu
        // of it that GetSubMenu returned); `mii` is sized correctly.
        unsafe { GetMenuItemInfoW(hmenu, pos, true, &mut mii) }.ok()?;
        let separator = mii.fType == MFT_SEPARATOR;
        let mut buf = vec![0u16; mii.cch as usize + 1];
        mii.dwTypeData = windows::core::PWSTR::from_raw(buf.as_mut_ptr());
        mii.cch = buf.len() as u32;
        // SAFETY: as above; `buf` is live for the call and sized to the
        // length Win32 reported, plus the terminator.
        unsafe { GetMenuItemInfoW(hmenu, pos, true, &mut mii) }.ok()?;
        let text = String::from_utf16_lossy(&buf[..mii.cch as usize]);
        Some((mii.wID, separator, text))
    }
    fn count(hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU) -> i32 {
        // SAFETY: a plain query on a live menu.
        unsafe { GetMenuItemCount(Some(hmenu)) }
    }
    // SAFETY: `h` is the harness's own app's window; GetMenu is a plain
    // query and returns a null menu for a window without one.
    let bar = unsafe { GetMenu(h) };
    if bar.is_invalid() {
        return Err(super::app::Failure("the window carries no menu bar".into()));
    }
    let by_position = MENU_ITEM_FLAGS(MF_BYPOSITION.0);
    let mut tops = Vec::new();
    for top in 0..count(bar) {
        // SAFETY: `bar` is live; `top` is in range by the count above.
        let sub = unsafe { GetSubMenu(bar, top) };
        let mut buf = [0u16; 64];
        // SAFETY: as above; `buf` outlives the call.
        let n = unsafe { GetMenuStringW(bar, top as u32, Some(&mut buf), by_position) };
        let label = String::from_utf16_lossy(&buf[..n as usize]);
        let mut rows = Vec::new();
        if !sub.is_invalid() {
            for pos in 0..count(sub) {
                let (id, separator, text) = item(sub, pos as u32).ok_or_else(|| {
                    super::app::Failure(format!("reading menu row {pos} of {label}"))
                })?;
                let (text, hint) = match text.split_once('\t') {
                    Some((t, hint)) => (t.to_owned(), Some(hint.to_owned())),
                    None => (text, None),
                };
                rows.push(MenuRow {
                    id,
                    text: text.replace('&', ""),
                    hint,
                    separator,
                });
            }
        }
        tops.push(MenuTop {
            label: label.replace('&', ""),
            rows,
        });
    }
    Ok(tops)
}

// ---- dialogs ---------------------------------------------------------------

/// Every modal `#32770` owned by our process.
pub fn dialogs(pid: u32) -> Vec<HWND> {
    // Over every top-level window of the pid - not `windows_of`, which
    // drops untitled windows: a MessageBox's title is the Notice's, and
    // "Cut" was a window `windows_of` would not hand back while the
    // main window's own title was a harness answer.
    all_top_level(pid)
        .into_iter()
        .filter(|h| class_name(*h) == "#32770")
        .collect()
}

/// Every visible top-level window of `pid`, titled or not.
fn all_top_level(pid: u32) -> Vec<HWND> {
    // SAFETY: `EnumWindows` calls `cb` with live HWNDs; `l` carries a
    // `&mut Vec` that outlives the call.
    unsafe {
        let mut found = Vec::<HWND>::new();
        let mut state: (u32, &mut Vec<HWND>) = (pid, &mut found);
        let _ = EnumWindows(Some(cb_all), LPARAM(&mut state as *mut _ as isize));
        return found;
    }

    unsafe extern "system" fn cb_all(h: HWND, l: LPARAM) -> windows::core::BOOL {
        // SAFETY: `l` is the `&mut (u32, &mut Vec)` pinned by the caller.
        let (pid, found) = unsafe { &mut *(l.0 as *mut (u32, &mut Vec<HWND>)) };
        // SAFETY: `h` is a live top-level HWND during the enumeration.
        if pid_of(h) == *pid && unsafe { IsWindowVisible(h) }.as_bool() {
            found.push(h);
        }
        true.into()
    }
}

/// The message a MessageBox shows its user: its static, id 0xFFFF.
pub fn dialog_text(h: HWND) -> String {
    child_text(h, 0xFFFF).unwrap_or_default()
}

/// The buttons of a MessageBox as (control id, label) - "Yes", "No",
/// "Cancel", "OK" in whatever language Windows is running.
pub fn dialog_buttons(h: HWND) -> Vec<(u32, String)> {
    [IDOK, IDCANCEL, IDYES, IDNO]
        .into_iter()
        .filter_map(|id| child_text(h, id.0).map(|t| (id.0 as u32, t)))
        .collect()
}

/// The buttons of `h` by CLASS: every child whose class is "Button",
/// as (control id, label). `dialog_buttons` knows the four MessageBox
/// ids; this asks the dialog what it has.
pub fn buttons(h: HWND) -> Vec<(u32, String)> {
    // SAFETY: `EnumChildWindows` with an out-param that outlives the call;
    // the callback reads window properties only.
    unsafe {
        let mut found = Vec::<(u32, String)>::new();
        let _ = EnumChildWindows(
            Some(h),
            Some(cb_buttons),
            LPARAM(&mut found as *mut _ as isize),
        );
        found
    }
}

unsafe extern "system" fn cb_buttons(c: HWND, l: LPARAM) -> windows::core::BOOL {
    // SAFETY: `l` is the `&mut Vec` the caller pinned for the enumeration.
    let found = unsafe { &mut *(l.0 as *mut Vec<(u32, String)>) };
    // SAFETY: `c` is a live child HWND.
    unsafe {
        if class_name(c) == "Button" {
            found.push((GetDlgCtrlID(c) as u32, text(c)));
        }
    }
    true.into()
}

/// Press the ONLY button of a one-button box, whichever id Windows gave
/// it, and wait for the box to close. The id is read, not assumed: on
/// current Windows an `MB_OK` MessageBox's single button carries
/// IDCANCEL (2), not IDOK (1) - a posted `WM_COMMAND(IDOK)` names a
/// control the box does not have, and the box stays up forever. (Found
/// by `dump_children` on the About box; the Yes/No/Cancel triad carries
/// its documented ids and `press` works on it.)
pub fn press_only_button(h: HWND) -> super::app::Result<()> {
    let ids: Vec<u32> = buttons(h).into_iter().map(|b| b.0).collect();
    match ids.as_slice() {
        [id] => press(h, *id),
        _ => Err(super::app::Failure(format!(
            "expected one button, found {ids:?}"
        ))),
    }
}

/// The file-name Edit of an open file dialog. `[PAIN] #54`: the
/// documented id is 0x480 ("edt1") and that is what the old-style
/// dialog uses, but the Explorer-style dialog Windows has shown since 7
/// gives it id 0x3E9 (1001) - the ComboBox's inner Edit. Found by
/// enumerating: id=0x03e9 class=Edit, first in the walk.
/// `[PAIN] #46`: wait for IT, not for the dialog - the dialog window
/// exists before its controls are created, and a WM_SETTEXT to a
/// half-built dialog is lost.
pub fn file_dialog_edit(pid: u32) -> Option<HWND> {
    // The class check too: while the dialog's shell band is being built,
    // id 1001 is a ToolbarWindow32 placeholder that accepts WM_SETTEXT and
    // writes nothing to disk (the PS1 harness's FileBox-Edit found this).
    dialogs(pid)
        .into_iter()
        .find_map(|d| child_by_id(d, 0x3E9).filter(|&e| class_name(e) == "Edit"))
}

/// Name a file in an open file dialog and press OK. Waits for the
/// dialog to be gone - [PAIN] #46 - so on return the app has the path.
pub fn file_dialog_answer(h: HWND, edit: HWND, name: &str) -> super::app::Result<()> {
    let w: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `edit` came from `file_dialog_edit`, an enumerated child
    // of a dialog of our pid; `w` is null-terminated and outlives the call.
    unsafe {
        let _ = SendMessageW(
            edit,
            WM_SETTEXT,
            Some(WPARAM(0)),
            Some(LPARAM(w.as_ptr() as isize)),
        );
    }
    press(h, IDOK.0 as u32)
}

/// Paint NOW, synchronously: `RDW_UPDATENOW` dispatches the
/// `WM_PAINT` before this returns, so the caller's clock includes
/// the paint and not only the keystroke that asked for it.
pub fn paint_now(h: HWND) {
    // SAFETY: a paint request to a live window; no pointers cross.
    unsafe {
        let _ = RedrawWindow(
            Some(h),
            None,
            None,
            RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
        );
    }
}

/// Whether `h` is processing messages: a `WM_NULL` through a timeout
/// answers in a hung window's own currency (the `hung` flag on a
/// zero return), rather than the caller's `SendMessage` blocking.
pub fn is_responding(h: HWND) -> bool {
    // SAFETY: `h` is a live HWND during the scenario; WM_NULL is a no-op.
    unsafe {
        let mut out = 0usize;
        SendMessageTimeoutW(
            h,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            2_000,
            Some(&mut out),
        ) != LRESULT(0)
    }
}

/// Debugging aid, for the day a control id is wrong: every descendant
/// of `h` with its id, class and text, on stderr. How [PAIN] #54 was
/// found.
#[allow(dead_code)] // debugging aid; see the doc comment
pub fn dump_children(h: HWND) {
    // SAFETY: reads window properties only.
    unsafe {
        let _ = EnumChildWindows(Some(h), Some(cb_dump), LPARAM(0));
    }
}

#[allow(dead_code)]
unsafe extern "system" fn cb_dump(c: HWND, _l: LPARAM) -> windows::core::BOOL {
    // SAFETY: reads window properties of a live HWND.
    unsafe {
        let id = GetDlgCtrlID(c);
        let class = class_name(c);
        let text = text(c);
        eprintln!("PROBE   id={id:#06x} class={class:?} text={text:?}");
        true.into()
    }
}

/// True once `h` is no longer a window.
pub fn gone(h: HWND) -> bool {
    // SAFETY: defined for invalid handles; returns FALSE for them.
    !unsafe { IsWindow(Some(h)) }.as_bool()
}

/// Press a button on a dialog, and wait until the dialog is gone.
/// `[PAIN] #46`: a MessageBox runs its own message loop, so the app is
/// frozen until the button lands, and a test that assumes it has landed
/// races the teardown. "Gone" is the condition.
pub fn press(h: HWND, id: u32) -> super::app::Result<()> {
    // SAFETY: `h` came from `dialogs()`, an enumerated window of our pid.
    unsafe { PostMessageW(Some(h), WM_COMMAND, WPARAM(id as usize), LPARAM(0)) }
        .map_err(|e| super::app::Failure(format!("pressing {id} on the dialog: {e}")))?;
    super::app::wait_for(
        "the dialog to close",
        std::time::Duration::from_secs(5),
        || gone(h).then_some(()),
    )
}

// ---- the window class -------------------------------------------------------

/// The icons the window CLASS carries: (large, small), each the handle
/// or 0 when the class has none.
///
/// [PAIN] #48: `WM_GETICON` reports only WINDOW-level icons and truthfully
/// says "none" for a class icon, which is what every app that sets
/// `hIcon` on the class has - so the CLASS is asked, not the window.
pub fn class_icons(h: HWND) -> (isize, isize) {
    use windows::Win32::UI::WindowsAndMessaging::{GCLP_HICON, GCLP_HICONSM, GetClassLongPtrW};
    // SAFETY: plain queries on any HWND; zero means "not set".
    unsafe {
        (
            GetClassLongPtrW(h, GCLP_HICON) as isize,
            GetClassLongPtrW(h, GCLP_HICONSM) as isize,
        )
    }
}

/// Draw a window class icon into a bitmap so scenarios can inspect the
/// actual resource Windows loaded, rather than only checking its handle.
pub fn draw_class_icon(h: HWND, small: bool) -> super::app::Result<Bitmap> {
    use super::app::Failure;
    use windows::Win32::Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DrawIconEx, HICON};
    const SIZE: i32 = 256;
    let (large, little) = class_icons(h);
    let icon = if small { little } else { large };
    if icon == 0 {
        return Err(Failure("window class has no icon".into()));
    }
    // SAFETY: the class icon is borrowed from a live window, and the DC and
    // bitmap are released after drawing, including when drawing fails.
    unsafe {
        let screen = GetDC(Some(h));
        if screen.is_invalid() {
            return Err(Failure("GetDC for icon failed".into()));
        }
        let dc = CreateCompatibleDC(Some(screen));
        if dc.is_invalid() {
            ReleaseDC(Some(h), screen);
            return Err(Failure("CreateCompatibleDC for icon failed".into()));
        }
        let bmp = CreateCompatibleBitmap(screen, SIZE, SIZE);
        if bmp.is_invalid() {
            let _ = DeleteDC(dc);
            ReleaseDC(Some(h), screen);
            return Err(Failure("CreateCompatibleBitmap for icon failed".into()));
        }
        let old = SelectObject(dc, bmp.into());
        if old.is_invalid() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            ReleaseDC(Some(h), screen);
            return Err(Failure("SelectObject for icon failed".into()));
        }
        let drawn = DrawIconEx(
            dc,
            0,
            0,
            HICON(icon as *mut _),
            SIZE,
            SIZE,
            0,
            None,
            DI_NORMAL,
        );
        SelectObject(dc, old);
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE,
                biHeight: -SIZE,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0; (SIZE * SIZE * 4) as usize];
        let lines = GetDIBits(
            dc,
            bmp,
            0,
            SIZE as u32,
            Some(px.as_mut_ptr().cast()),
            &mut bi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(Some(h), screen);
        drawn.map_err(|e| Failure(format!("DrawIconEx: {e}")))?;
        if lines != SIZE {
            return Err(Failure("GetDIBits for icon failed".into()));
        }
        Ok(Bitmap {
            w: SIZE,
            h: SIZE,
            px,
        })
    }
}

/// The system's own default icon (`IDI_APPLICATION`, loaded with no
/// instance): what a class shows when its icon load failed and fell
/// back. A class icon equal to this is "not ours".
pub fn default_icon() -> isize {
    use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};
    // SAFETY: a shared stock icon; `hinst` None means "the system's".
    unsafe {
        LoadIconW(None, IDI_APPLICATION)
            .map(|i| i.0 as isize)
            .unwrap_or(0)
    }
}

// ---- the process ------------------------------------------------------------

/// The child's CPU time so far, user + kernel, in milliseconds. The
/// harness is the parent, so it asks the kernel directly - what
/// PowerShell's `TotalProcessorTime` read, without a `Refresh()`.
pub fn process_cpu_ms(pid: u32) -> super::app::Result<f64> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let to_ms = |t: FILETIME| {
        (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) as f64 / 10_000.0
    };
    // SAFETY: the handle is opened with query rights only, used for one
    // plain query, and closed on every path.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|e| super::app::Failure(format!("OpenProcess({pid}): {e}")))?;
        let mut idle = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let got = GetProcessTimes(process, &mut idle, &mut exit, &mut kernel, &mut user);
        let _ = windows::Win32::Foundation::CloseHandle(process);
        got.map_err(|e| super::app::Failure(format!("GetProcessTimes({pid}): {e}")))?;
        Ok(to_ms(kernel) + to_ms(user))
    }
}

/// What a canvas scenario needs to make a claim about the marker: the
/// app, the DPI scale, the gold it is drawn in, and the client area to
/// look in - derived once, so two scenarios cannot derive them
/// differently. Every method waits for a CONDITION; none sleeps.
pub struct Canvas<'a> {
    app: &'a super::app::App,
    /// Physical pixels per DIP, at the window's current DPI.
    pub scale: f32,
    gold: (u8, u8, u8),
    whole: RECT,
}

impl<'a> Canvas<'a> {
    pub fn new(app: &'a super::app::App) -> Canvas<'a> {
        Self {
            app,
            scale: dpi(app.hwnd()) as f32 / 96.0,
            gold: rgb(rho_win32::app::LIGHT.marker),
            whole: app.client_rect(),
        }
    }

    /// A DIP measurement in physical pixels, rounded: where a DIP
    /// coordinate (200, 150) lands on this window at this DPI.
    pub fn px(&self, dips: f32) -> i32 {
        (dips * self.scale).round() as i32
    }

    /// The centre of a captured bounding box, in client pixels.
    pub fn centre(r: RECT) -> (i32, i32) {
        ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
    }

    /// Waits until the marker's CENTRE is within `tol` px of (x, y)
    /// and returns its bounding box. Not merely until some gold
    /// exists: the marker's PREVIOUS position already satisfies that,
    /// so a wait for "gold" is a wait that never waits. The wait is
    /// the claim, and a timeout names what it was waiting for.
    pub fn marker_at(&self, what: &str, x: i32, y: i32, tol: i32) -> super::app::Result<RECT> {
        let (gold, whole) = (self.gold, self.whole);
        let hwnd = self.app.hwnd();
        super::app::wait_for(what, super::app::secs(5), || {
            let r = capture(hwnd).ok()?.colour_bbox(whole, gold, 12)?;
            let (cx, cy) = Self::centre(r);
            ((cx - x).abs() <= tol && (cy - y).abs() <= tol).then_some(r)
        })
    }

    /// Waits until there is no gold anywhere in the client area.
    pub fn marker_gone(&self, what: &str) -> super::app::Result<()> {
        let (gold, whole) = (self.gold, self.whole);
        let hwnd = self.app.hwnd();
        super::app::wait_for(what, super::app::secs(5), || {
            (capture(hwnd).ok()?.colour_bbox(whole, gold, 12).is_none()).then_some(())
        })
    }
}
