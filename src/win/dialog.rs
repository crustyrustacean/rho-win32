// src/win/dialog.rs
//
// Sub-system: native Win32 modal dialogs.
//
// Classic Win32 modal dialog built from real system controls (STATIC,
// EDIT, LISTBOX, BUTTON) over a COLOR_BTNFACE dialog window with an
// IsDialogMessageW modal loop: native vertical/horizontal scrollbars,
// mouse click and double-click, keyboard Tab/Enter/Escape/Up/Down, and
// DPI-scaled system fonts.
//
// Public API:
//
//   pick(owner, &Picker) -> Option<String>
//   choose_open_file(owner, &[FileFilter]) -> Option<PathBuf>
//                    the common Open dialog; None when cancelled
//   choose_save_file(owner, &[FileFilter], suggested) -> Option<PathBuf>
//                    the common Save dialog, `suggested` pre-filled; None when
//                    cancelled
//
// [PAIN] #20/#21: this runs a nested modal message loop while up, so the
// caller must hold NO borrow into AppState across `pick`. Everything it
// needs is passed as owned `Picker` data, and it returns an owned
// `Option<String>`.

use std::sync::Once;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLOR_BTNFACE, CreateFontW, DEFAULT_CHARSET,
    DEFAULT_PITCH, DeleteObject, FF_DONTCARE, FIXED_PITCH, FW_NORMAL, HBRUSH, HFONT,
    OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CREATESTRUCTW, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EN_CHANGE, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW,
    GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HMENU, IDC_ARROW, IDCANCEL, IDOK,
    IsDialogMessageW, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL,
    LB_SETHORIZONTALEXTENT, LBN_DBLCLK, LBN_SELCHANGE, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY,
    LoadCursorW, MSG, RegisterClassExW, SW_SHOW, SWP_NOSIZE, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_NCCREATE,
    WM_NCDESTROY, WM_SETFONT, WNDCLASS_STYLES, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD,
    WS_HSCROLL, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::app::{BranchDialogResult, BranchesDialog, FileFilter, Picker, TextDialog};

/// The file buffer the common dialog writes into. Wide characters; the
/// dialog fails outright if the path does not fit, so it is generous.
const MAX_PATH_UNITS: usize = 32 * 1024;

/// Shows the common Open dialog for one file type, and returns the path.
///
/// `None` is a cancel. The dialog's own failure is also `None`, logged -
/// FALSE is both "cancelled" and "failed", and `CommDlgExtendedError`
/// tells them apart ([PAIN] #54's lesson: ask the API, never guess).
///
/// [PAIN] #19: the filter is ONE string with a double null terminator -
/// "Label", NUL, "*.jsonl", NUL, NUL - a pair of (description, pattern),
/// and a single-NUL-terminated string silently truncates the list. `w!`
/// cannot express embedded nulls, so the buffer is built from the app's
/// data.
/// [PAIN] #20: the dialog is MODAL and pumps messages; nothing may be
/// borrowed across this call.
pub(super) fn choose_open_file(owner: HWND, filters: &[FileFilter]) -> Option<std::path::PathBuf> {
    // [PAIN] #19: each (label, pattern) pair NUL-terminated, then one more
    // NUL to end the list. Built unit by unit; `w!` cannot express the nulls.
    let mut buffer: Vec<u16> = Vec::new();
    for f in filters {
        buffer.extend(f.label.encode_utf16());
        buffer.push(0);
        buffer.extend(f.pattern.encode_utf16());
        buffer.push(0);
    }
    buffer.push(0);
    let mut file = vec![0u16; MAX_PATH_UNITS];
    let mut ofn = OPENFILENAMEW {
        // [PAIN] #19: the dialog versions by this size; it must be exact.
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR::from_raw(buffer.as_ptr()),
        lpstrFile: PWSTR::from_raw(file.as_mut_ptr()),
        nMaxFile: MAX_PATH_UNITS as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: `ofn` is fully initialised and correctly sized, and every
    // pointer in it outlives the call. The dialog pumps messages
    // ([PAIN] #20]); nothing is borrowed across it.
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if !ok.as_bool() {
        // SAFETY: plain query, no arguments.
        let err = unsafe { windows::Win32::UI::Controls::Dialogs::CommDlgExtendedError() };
        if err.0 != 0 {
            eprintln!("file dialog failed: CommDlgExtendedError = {:#x}", err.0);
        }
        return None;
    }
    let len = file.iter().position(|&u| u == 0).unwrap_or(file.len());
    Some(std::path::PathBuf::from(String::from_utf16_lossy(
        &file[..len],
    )))
}

/// The common Save dialog: `suggested` pre-fills the file box, and the
/// dialog asks before an overwrite (the floor still refuses one - see
/// `import::write_archive`; the prompt is courtesy, the refusal is the rule).
/// [PAIN] #19/#20 as above.
pub(super) fn choose_save_file(
    owner: HWND,
    filters: &[FileFilter],
    suggested: &str,
) -> Option<std::path::PathBuf> {
    let mut buffer: Vec<u16> = Vec::new();
    for f in filters {
        buffer.extend(f.label.encode_utf16());
        buffer.push(0);
        buffer.extend(f.pattern.encode_utf16());
        buffer.push(0);
    }
    buffer.push(0);
    let mut file = vec![0u16; MAX_PATH_UNITS];
    for (slot, unit) in file.iter_mut().zip(suggested.encode_utf16()) {
        *slot = unit;
    }
    let mut ofn = OPENFILENAMEW {
        // [PAIN] #19: the dialog versions by this size; it must be exact.
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR::from_raw(buffer.as_ptr()),
        lpstrFile: PWSTR::from_raw(file.as_mut_ptr()),
        nMaxFile: MAX_PATH_UNITS as u32,
        Flags: OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: as `choose_open_file`: fully initialised, correctly sized,
    // every pointer outliving the call; nothing borrowed across the pump.
    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    if !ok.as_bool() {
        // SAFETY: plain query, no arguments.
        let err = unsafe { windows::Win32::UI::Controls::Dialogs::CommDlgExtendedError() };
        if err.0 != 0 {
            eprintln!("save dialog failed: CommDlgExtendedError = {:#x}", err.0);
        }
        return None;
    }
    let len = file.iter().position(|&u| u == 0).unwrap_or(file.len());
    Some(std::path::PathBuf::from(String::from_utf16_lossy(
        &file[..len],
    )))
}

/// The registered Win32 window classes for modal dialogs.
/// Shared with the e2e harness by spelling.
pub(super) const CLASS: PCWSTR = w!("RhoWin32Dialog");
pub(super) const TEXT_CLASS: PCWSTR = w!("RhoWin32TextDialog");
pub(super) const BRANCHES_CLASS: PCWSTR = w!("RhoWin32BranchesDialog");

const IDC_FILTER: isize = 101;
const IDC_LIST: isize = 102;
const IDC_TEXT: isize = 103;
const IDC_BRANCH_NAME: isize = 104;
const IDC_BRANCH_SWITCH: isize = 201;
const IDC_BRANCH_RENAME: isize = 202;
const IDC_BRANCH_FORK: isize = 203;

/// Owned GDI font handle, freed on drop.
struct AutoFont(HFONT);

impl Drop for AutoFont {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: handle came from CreateFontW and is owned solely here.
            let _ = unsafe { DeleteObject(self.0.into()) };
        }
    }
}

/// Live state for one modal `pick()` call, owned on `pick()`'s stack for
/// the entire lifetime of the dialog window.
struct DialogState<'a> {
    picker: &'a Picker,
    /// Indices into `picker.items` currently displayed in the listbox.
    visible: Vec<usize>,
    filter_hwnd: HWND,
    list_hwnd: HWND,
    ok_hwnd: HWND,
    done: bool,
    chosen: Option<String>,
}

impl<'a> DialogState<'a> {
    /// Refill the listbox from `picker.items` filtered by `query`.
    fn refill(&mut self, query: &str) {
        let q = query.trim().to_lowercase();
        self.visible.clear();
        // SAFETY: `self.list_hwnd` is a live LISTBOX child owned by this dialog.
        unsafe {
            let _ = SendMessageW(self.list_hwnd, LB_RESETCONTENT, None, None);
        }
        let mut max_chars = 0usize;
        for (i, item) in self.picker.items.iter().enumerate() {
            if !q.is_empty()
                && !item.label.to_lowercase().contains(&q)
                && !item.value.to_lowercase().contains(&q)
            {
                continue;
            }
            self.visible.push(i);
            max_chars = max_chars.max(item.label.chars().count());
            let wide = HSTRING::from(item.label.as_str());
            // SAFETY: `wide` lives for the synchronous SendMessageW call.
            unsafe {
                let _ = SendMessageW(
                    self.list_hwnd,
                    LB_ADDSTRING,
                    None,
                    Some(LPARAM(wide.as_ptr() as isize)),
                );
            }
        }
        if !self.visible.is_empty() {
            let initial = if q.is_empty() {
                self.picker
                    .selected
                    .and_then(|idx| self.visible.iter().position(|&v| v == idx))
                    .unwrap_or(0)
            } else {
                0
            };
            // SAFETY: `self.list_hwnd` is a live LISTBOX with at least one item.
            unsafe {
                let _ = SendMessageW(self.list_hwnd, LB_SETCURSEL, Some(WPARAM(initial)), None);
            }
        }
        // Enable horizontal scrolling when rows are wider than the listbox.
        let extent = max_chars.saturating_mul(8) + 24;
        // SAFETY: plain listbox extent message on a live child handle.
        unsafe {
            let _ = SendMessageW(
                self.list_hwnd,
                LB_SETHORIZONTALEXTENT,
                Some(WPARAM(extent)),
                None,
            );
            if !self.ok_hwnd.is_invalid() {
                let _ = EnableWindow(self.ok_hwnd, !self.visible.is_empty());
            }
        }
    }

    /// Record the currently selected item and mark the modal loop done.
    fn accept_selection(&mut self) {
        // SAFETY: `self.list_hwnd` is a live LISTBOX child.
        let sel = unsafe { SendMessageW(self.list_hwnd, LB_GETCURSEL, None, None) }.0;
        if sel >= 0
            && let Some(&item_idx) = self.visible.get(sel as usize)
            && let Some(item) = self.picker.items.get(item_idx)
        {
            self.chosen = Some(item.value.clone());
            self.done = true;
        }
    }
}

/// Shows a native Win32 modal picker dialog owned by `owner`. Returns the
/// chosen item's `value`, or `None` if the user cancelled.
pub(super) fn pick(owner: HWND, picker: &Picker) -> Option<String> {
    ensure_class_registered();

    // SAFETY: GetDpiForWindow is a plain query; 0 falls back to 96.
    let dpi = match unsafe { GetDpiForWindow(owner) } {
        0 => 96,
        d => d,
    };
    let s = |dip: i32| -> i32 { ((dip as f32) * (dpi as f32) / 96.0).round() as i32 };

    let client_w = s(640);
    let client_h = s(400);
    let style = WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0);
    let ex_style = WINDOW_EX_STYLE(0x0000_0001); // WS_EX_DLGMODALFRAME
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    // SAFETY: plain Win32 calculation on a stack RECT.
    let _ = unsafe { AdjustWindowRectEx(&mut rect, style, false, ex_style) };
    let win_w = rect.right - rect.left;
    let win_h = rect.bottom - rect.top;

    // Centre over the owner window.
    let mut owner_rect = RECT::default();
    // SAFETY: plain Win32 query on a live owner HWND.
    let (x, y) = if unsafe { GetWindowRect(owner, &mut owner_rect) }.is_ok() {
        let ox = owner_rect.left + ((owner_rect.right - owner_rect.left) - win_w) / 2;
        let oy = owner_rect.top + ((owner_rect.bottom - owner_rect.top) - win_h) / 2;
        (ox.max(0), oy.max(0))
    } else {
        (CW_USEDEFAULT, CW_USEDEFAULT)
    };

    let state_ptr = Box::into_raw(Box::new(DialogState {
        picker,
        visible: Vec::new(),
        filter_hwnd: HWND::default(),
        list_hwnd: HWND::default(),
        ok_hwnd: HWND::default(),
        done: false,
        chosen: None,
    }));

    // SAFETY: plain Win32 call; module handle for our own exe.
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        // SAFETY: `state_ptr` was just created by `Box::into_raw` and never parked.
        drop(unsafe { Box::from_raw(state_ptr) });
        return None;
    };

    let ui_font = AutoFont(make_font(s(14), false, w!("Segoe UI")));
    let mono_font = AutoFont(make_font(s(13), true, w!("Consolas")));

    // SAFETY: `state_ptr` lives until reclaimed by `Box::from_raw` after
    // `DestroyWindow` below, and `WM_NCDESTROY` unparks it from GWLP_USERDATA.
    let Ok(dlg) = (unsafe {
        CreateWindowExW(
            ex_style,
            CLASS,
            &HSTRING::from(picker.title.as_str()),
            style,
            x,
            y,
            win_w,
            win_h,
            Some(owner),
            None,
            Some(hinstance.into()),
            Some(state_ptr.cast()),
        )
    }) else {
        // SAFETY: window creation failed before taking ownership; reclaim once.
        drop(unsafe { Box::from_raw(state_ptr) });
        return None;
    };

    let pad = s(12);
    let inner_w = client_w - 2 * pad;

    // Filter label + edit box.
    let filter_lbl = create_child(
        dlg,
        hinstance.into(),
        w!("STATIC"),
        "Filter:",
        WS_CHILD | WS_VISIBLE,
        0,
        pad,
        s(14),
        s(46),
        s(20),
    );
    set_font(filter_lbl, ui_font.0);

    let filter_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("EDIT"),
        "",
        WINDOW_STYLE(
            WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
        ),
        IDC_FILTER,
        pad + s(50),
        s(10),
        inner_w - s(50),
        s(24),
    );
    set_font(filter_hwnd, ui_font.0);

    // Column header / prompt label.
    let prompt_lbl = create_child(
        dlg,
        hinstance.into(),
        w!("STATIC"),
        &picker.prompt,
        WS_CHILD | WS_VISIBLE,
        0,
        pad,
        s(42),
        inner_w,
        s(18),
    );
    set_font(prompt_lbl, mono_font.0);

    // Native scrollable listbox.
    let list_style = WINDOW_STYLE(
        WS_CHILD.0
            | WS_VISIBLE.0
            | WS_BORDER.0
            | WS_VSCROLL.0
            | WS_HSCROLL.0
            | WS_TABSTOP.0
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32,
    );
    let list_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("LISTBOX"),
        "",
        list_style,
        IDC_LIST,
        pad,
        s(62),
        inner_w,
        s(284),
    );
    set_font(list_hwnd, mono_font.0);

    // Bottom buttons: OK (default) + Cancel for pickers, or a single Close
    // button for read-only inspection dialogs.
    let btn_w = s(84);
    let btn_h = s(28);
    let btn_y = client_h - pad - btn_h;
    let cancel_x = client_w - pad - btn_w;
    let ok_x = cancel_x - s(8) - btn_w;

    let ok_hwnd = if let Some(ok_label) = &picker.ok_label {
        let ok = create_child(
            dlg,
            hinstance.into(),
            w!("BUTTON"),
            ok_label,
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
            IDOK.0 as isize,
            ok_x,
            btn_y,
            btn_w,
            btn_h,
        );
        set_font(ok, ui_font.0);

        let cancel = create_child(
            dlg,
            hinstance.into(),
            w!("BUTTON"),
            "Cancel",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
            IDCANCEL.0 as isize,
            cancel_x,
            btn_y,
            btn_w,
            btn_h,
        );
        set_font(cancel, ui_font.0);
        ok
    } else {
        let close = create_child(
            dlg,
            hinstance.into(),
            w!("BUTTON"),
            "Close",
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
            IDCANCEL.0 as isize,
            cancel_x,
            btn_y,
            btn_w,
            btn_h,
        );
        set_font(close, ui_font.0);
        HWND::default()
    };

    // SAFETY: no message loop is running yet, so `state_ptr` is unaliased.
    unsafe {
        let state = &mut *state_ptr;
        state.filter_hwnd = filter_hwnd;
        state.list_hwnd = list_hwnd;
        state.ok_hwnd = ok_hwnd;
        state.refill("");
    }

    // Disable owner while modal, show dialog, and focus the listbox so
    // arrow keys, mouse wheel, and Enter work right away.
    // SAFETY: plain Win32 calls on live HWNDs.
    unsafe {
        let _ = EnableWindow(owner, false);
        let _ = SetWindowPos(dlg, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = SetFocus(Some(list_hwnd));
    }

    // Modal message loop: IsDialogMessageW gives authentic Win32 Tab,
    // Enter (default button), Escape (Cancel), and arrow-key handling.
    let mut msg = MSG::default();
    loop {
        // SAFETY: `state_ptr` is alive and no `dlg_proc` frame is on the
        // stack between `GetMessageW`/`DispatchMessageW` calls.
        if unsafe { (*state_ptr).done } {
            break;
        }
        // SAFETY: `msg` is a valid out-pointer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        // SAFETY: `dlg` and `msg` are valid for the call.
        if unsafe { IsDialogMessageW(dlg, &msg) }.as_bool() {
            continue;
        }
        // SAFETY: plain Win32 message dispatch.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Re-enable owner BEFORE destroying the modal dialog so Windows keeps
    // focus on our main window instead of dropping it behind another app.
    // SAFETY: plain Win32 teardown on live HWNDs.
    unsafe {
        let _ = EnableWindow(owner, true);
        let _ = SetForegroundWindow(owner);
        let _ = DestroyWindow(dlg);
    }

    // SAFETY: `DestroyWindow` ran `WM_NCDESTROY` and unparked `GWLP_USERDATA`;
    // this is the sole remaining owner of `state_ptr`.
    let state = unsafe { Box::from_raw(state_ptr) };
    state.chosen
}

fn ensure_class_registered() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain Win32 class registration with a static WndProc.
        unsafe {
            let Ok(hinstance) = GetModuleHandleW(None) else {
                return;
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: WNDCLASS_STYLES(0),
                lpfnWndProc: Some(dlg_proc),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                // COLOR_BTNFACE + 1 is the standard Win32 dialog face brush.
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut _),
                lpszClassName: CLASS,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn create_child(
    parent: HWND,
    hinstance: windows::Win32::Foundation::HINSTANCE,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    id: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> HWND {
    // SAFETY: plain Win32 child control creation on a live parent HWND.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            &HSTRING::from(text),
            style,
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut _)),
            Some(hinstance),
            None,
        )
        .unwrap_or_default()
    }
}

fn make_font(height: i32, monospace: bool, face: PCWSTR) -> HFONT {
    let pitch = if monospace {
        FIXED_PITCH.0
    } else {
        DEFAULT_PITCH.0
    };
    // SAFETY: plain GDI font creation; caller wraps in AutoFont.
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            u32::from(pitch | FF_DONTCARE.0),
            face,
        )
    }
}

fn set_font(hwnd: HWND, font: HFONT) {
    if !hwnd.is_invalid() && !font.is_invalid() {
        // SAFETY: plain WM_SETFONT on a live child control.
        unsafe {
            let _ = SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
    }
}

fn read_edit_text(hwnd: HWND) -> String {
    // SAFETY: `hwnd` is a live EDIT child control.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 1];
    // SAFETY: `buf` is allocated to `len + 1` UTF-16 units.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

/// Window procedure for `RhoWin32Dialog`.
///
/// SAFETY: `lpCreateParams` on `WM_NCCREATE` must point to a live
/// `DialogState` that outlives `DestroyWindow`.
unsafe extern "system" fn dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: Win32 passes `*const CREATESTRUCTW` in `lparam`.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        // SAFETY: plain Win32 call parking the stack state pointer.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        // SAFETY: plain Win32 call.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: plain Win32 read of the pointer parked in WM_NCCREATE.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut DialogState<'_>;

    match msg {
        WM_COMMAND if !ptr.is_null() => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            // SAFETY: `ptr` is non-null and points to `pick()`'s live stack
            // state until WM_NCDESTROY unparks it; nothing below pumps.
            let state = unsafe { &mut *ptr };
            if id == IDOK.0 {
                if state.picker.ok_label.is_some() {
                    state.accept_selection();
                } else {
                    state.done = true;
                }
                return LRESULT(0);
            }
            if id == IDCANCEL.0 {
                state.done = true;
                return LRESULT(0);
            }
            if id == IDC_LIST as i32 && code == LBN_DBLCLK && state.picker.ok_label.is_some() {
                state.accept_selection();
                return LRESULT(0);
            }
            if id == IDC_FILTER as i32 && code == EN_CHANGE {
                let query = read_edit_text(state.filter_hwnd);
                state.refill(&query);
                return LRESULT(0);
            }
        }
        WM_CLOSE if !ptr.is_null() => {
            // SAFETY: `ptr` is live on `pick()`'s stack.
            let state = unsafe { &mut *ptr };
            state.done = true;
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // SAFETY: unpark so no late message can see a dangling pointer.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        }
        _ => {}
    }
    // SAFETY: plain Win32 fallback.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ---------------------------------------------------------------------------
// Native scrollable read-only text dialog (Tools, Stats, Context, Help)
// ---------------------------------------------------------------------------

struct TextDialogState {
    done: bool,
    clicked: Option<u16>,
}

/// Convert LF to CRLF for native Win32 multiline EDIT controls.
fn to_crlf(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    let mut prev_cr = false;
    for ch in text.chars() {
        if ch == '\n' && !prev_cr {
            out.push('\r');
        }
        out.push(ch);
        prev_cr = ch == '\r';
    }
    out
}

fn ensure_text_class_registered() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain Win32 class registration with a static WndProc.
        unsafe {
            let Ok(hinstance) = GetModuleHandleW(None) else {
                return;
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: WNDCLASS_STYLES(0),
                lpfnWndProc: Some(text_dlg_proc),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut _),
                lpszClassName: TEXT_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
    });
}

/// Shows a native Win32 modal scrollable text dialog (Tools, Stats, Context,
/// Help). Returns the clicked action button's id, or `None` on Close/Escape.
pub(super) fn show_text(owner: HWND, dialog: &TextDialog) -> Option<u16> {
    ensure_text_class_registered();

    // SAFETY: GetDpiForWindow is a plain query; 0 falls back to 96.
    let dpi = match unsafe { GetDpiForWindow(owner) } {
        0 => 96,
        d => d,
    };
    let s = |dip: i32| -> i32 { ((dip as f32) * (dpi as f32) / 96.0).round() as i32 };

    let client_w = s(640);
    let client_h = s(440);
    let style = WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0);
    let ex_style = WINDOW_EX_STYLE(0x0000_0001); // WS_EX_DLGMODALFRAME
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    // SAFETY: plain Win32 calculation on a stack RECT.
    let _ = unsafe { AdjustWindowRectEx(&mut rect, style, false, ex_style) };
    let win_w = rect.right - rect.left;
    let win_h = rect.bottom - rect.top;

    let mut owner_rect = RECT::default();
    // SAFETY: plain Win32 query on a live owner HWND.
    let (x, y) = if unsafe { GetWindowRect(owner, &mut owner_rect) }.is_ok() {
        let ox = owner_rect.left + ((owner_rect.right - owner_rect.left) - win_w) / 2;
        let oy = owner_rect.top + ((owner_rect.bottom - owner_rect.top) - win_h) / 2;
        (ox.max(0), oy.max(0))
    } else {
        (CW_USEDEFAULT, CW_USEDEFAULT)
    };

    let state_ptr = Box::into_raw(Box::new(TextDialogState {
        done: false,
        clicked: None,
    }));

    // SAFETY: plain Win32 call; module handle for our own exe.
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        // SAFETY: never parked; reclaim once.
        drop(unsafe { Box::from_raw(state_ptr) });
        return None;
    };

    let ui_font = AutoFont(make_font(s(14), false, w!("Segoe UI")));
    let body_font = if dialog.monospace {
        AutoFont(make_font(s(13), true, w!("Consolas")))
    } else {
        AutoFont(make_font(s(14), false, w!("Segoe UI")))
    };

    // SAFETY: `state_ptr` lives until `Box::from_raw` after `DestroyWindow`.
    let Ok(dlg) = (unsafe {
        CreateWindowExW(
            ex_style,
            TEXT_CLASS,
            &HSTRING::from(dialog.title.as_str()),
            style,
            x,
            y,
            win_w,
            win_h,
            Some(owner),
            None,
            Some(hinstance.into()),
            Some(state_ptr.cast()),
        )
    }) else {
        // SAFETY: window creation failed before parking; reclaim once.
        drop(unsafe { Box::from_raw(state_ptr) });
        return None;
    };

    let pad = s(12);
    let inner_w = client_w - 2 * pad;
    let btn_h = s(28);
    let btn_y = client_h - pad - btn_h;
    let edit_h = btn_y - pad - s(10);

    let edit_style = WINDOW_STYLE(
        WS_CHILD.0
            | WS_VISIBLE.0
            | WS_BORDER.0
            | WS_VSCROLL.0
            | WS_HSCROLL.0
            | WS_TABSTOP.0
            | ES_MULTILINE as u32
            | ES_READONLY as u32
            | ES_AUTOVSCROLL as u32
            | ES_AUTOHSCROLL as u32,
    );
    let body_crlf = to_crlf(&dialog.body);
    let edit_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("EDIT"),
        &body_crlf,
        edit_style,
        IDC_TEXT,
        pad,
        pad,
        inner_w,
        edit_h,
    );
    set_font(edit_hwnd, body_font.0);

    // Action buttons on the left, Close on the right.
    let mut bx = pad;
    for btn in &dialog.buttons {
        let bw = s(96);
        let h = create_child(
            dlg,
            hinstance.into(),
            w!("BUTTON"),
            &btn.label,
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
            btn.id as isize,
            bx,
            btn_y,
            bw,
            btn_h,
        );
        set_font(h, ui_font.0);
        bx += bw + s(8);
    }

    let close_w = s(84);
    let close_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("BUTTON"),
        "Close",
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
        IDCANCEL.0 as isize,
        client_w - pad - close_w,
        btn_y,
        close_w,
        btn_h,
    );
    set_font(close_hwnd, ui_font.0);

    // SAFETY: plain Win32 modal setup on live HWNDs.
    unsafe {
        let _ = EnableWindow(owner, false);
        let _ = SetWindowPos(dlg, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = SetFocus(Some(close_hwnd));
    }

    let mut msg = MSG::default();
    loop {
        // SAFETY: `state_ptr` is alive and unaliased between message calls.
        if unsafe { (*state_ptr).done } {
            break;
        }
        // SAFETY: `msg` is a valid out-pointer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        // SAFETY: `dlg` and `msg` are valid for the call.
        if unsafe { IsDialogMessageW(dlg, &msg) }.as_bool() {
            continue;
        }
        // SAFETY: plain Win32 message dispatch.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // SAFETY: re-enable owner before destroying dialog.
    unsafe {
        let _ = EnableWindow(owner, true);
        let _ = SetForegroundWindow(owner);
        let _ = DestroyWindow(dlg);
    }

    // SAFETY: `DestroyWindow` ran `WM_NCDESTROY` and unparked `GWLP_USERDATA`.
    let state = unsafe { Box::from_raw(state_ptr) };
    state.clicked
}

/// Window procedure for `RhoWin32TextDialog`.
///
/// SAFETY: `lpCreateParams` on `WM_NCCREATE` must point to a live
/// `TextDialogState` that outlives `DestroyWindow`.
unsafe extern "system" fn text_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: Win32 passes `*const CREATESTRUCTW` in `lparam`.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        // SAFETY: plain Win32 call parking the state pointer.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        // SAFETY: plain Win32 call.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: plain Win32 read of the pointer parked in WM_NCCREATE.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TextDialogState;

    match msg {
        WM_COMMAND if !ptr.is_null() => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            // SAFETY: `ptr` is live until `DestroyWindow`; nothing below pumps.
            let state = unsafe { &mut *ptr };
            if id == IDCANCEL.0 || id == IDOK.0 {
                state.done = true;
                return LRESULT(0);
            }
            // BN_CLICKED (0) on an action button.
            if code == 0 && id >= 300 {
                state.clicked = Some(id as u16);
                state.done = true;
                return LRESULT(0);
            }
        }
        WM_CLOSE if !ptr.is_null() => {
            // SAFETY: `ptr` is live.
            let state = unsafe { &mut *ptr };
            state.done = true;
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // SAFETY: unpark before returning.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        }
        _ => {}
    }
    // SAFETY: plain Win32 fallback.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ---------------------------------------------------------------------------
// Native Branches dialog (switch, rename, fork)
// ---------------------------------------------------------------------------

struct BranchesDialogState<'a> {
    dialog: &'a BranchesDialog,
    list_hwnd: HWND,
    name_hwnd: HWND,
    switch_hwnd: HWND,
    rename_hwnd: HWND,
    done: bool,
    result: Option<BranchDialogResult>,
}

impl<'a> BranchesDialogState<'a> {
    fn selected_index(&self) -> Option<usize> {
        // SAFETY: `self.list_hwnd` is a live LISTBOX child.
        let sel = unsafe { SendMessageW(self.list_hwnd, LB_GETCURSEL, None, None) }.0;
        (sel >= 0).then_some(sel as usize)
    }

    fn sync_selection_ui(&self) {
        let entry = self
            .selected_index()
            .and_then(|i| self.dialog.branches.get(i));
        let name_text = entry
            .filter(|b| b.is_named)
            .map(|b| b.label.as_str())
            .unwrap_or("");
        let can_switch = entry.is_some_and(|b| !b.active);
        let can_rename = entry.is_some();
        // SAFETY: plain Win32 updates on live child controls.
        unsafe {
            let _ = SetWindowTextW(self.name_hwnd, &HSTRING::from(name_text));
            let _ = EnableWindow(self.switch_hwnd, can_switch);
            let _ = EnableWindow(self.rename_hwnd, can_rename);
        }
    }

    fn accept_switch(&mut self) {
        if let Some(b) = self
            .selected_index()
            .and_then(|i| self.dialog.branches.get(i))
            .filter(|b| !b.active)
        {
            self.result = Some(BranchDialogResult::Switch(b.cursor_id.clone()));
            self.done = true;
        }
    }

    fn accept_rename(&mut self) {
        if let Some(b) = self
            .selected_index()
            .and_then(|i| self.dialog.branches.get(i))
        {
            let name = read_edit_text(self.name_hwnd);
            self.result = Some(BranchDialogResult::Rename {
                cursor_id: b.cursor_id.clone(),
                name,
            });
            self.done = true;
        }
    }
}

fn ensure_branches_class_registered() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain Win32 class registration with a static WndProc.
        unsafe {
            let Ok(hinstance) = GetModuleHandleW(None) else {
                return;
            };
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: WNDCLASS_STYLES(0),
                lpfnWndProc: Some(branches_dlg_proc),
                hInstance: hinstance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut _),
                lpszClassName: BRANCHES_CLASS,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        }
    });
}

/// Shows the native Win32 modal Branches dialog. Returns the chosen action
/// (Switch, Rename, or Fork), or `None` on Close/Escape.
pub(super) fn show_branches(owner: HWND, dialog: &BranchesDialog) -> Option<BranchDialogResult> {
    ensure_branches_class_registered();

    // SAFETY: GetDpiForWindow is a plain query; 0 falls back to 96.
    let dpi = match unsafe { GetDpiForWindow(owner) } {
        0 => 96,
        d => d,
    };
    let s = |dip: i32| -> i32 { ((dip as f32) * (dpi as f32) / 96.0).round() as i32 };

    let client_w = s(520);
    let client_h = s(360);
    let style = WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0);
    let ex_style = WINDOW_EX_STYLE(0x0000_0001); // WS_EX_DLGMODALFRAME
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: client_w,
        bottom: client_h,
    };
    // SAFETY: plain Win32 calculation on a stack RECT.
    let _ = unsafe { AdjustWindowRectEx(&mut rect, style, false, ex_style) };
    let win_w = rect.right - rect.left;
    let win_h = rect.bottom - rect.top;

    let mut owner_rect = RECT::default();
    // SAFETY: plain Win32 query on a live owner HWND.
    let (x, y) = if unsafe { GetWindowRect(owner, &mut owner_rect) }.is_ok() {
        let ox = owner_rect.left + ((owner_rect.right - owner_rect.left) - win_w) / 2;
        let oy = owner_rect.top + ((owner_rect.bottom - owner_rect.top) - win_h) / 2;
        (ox.max(0), oy.max(0))
    } else {
        (CW_USEDEFAULT, CW_USEDEFAULT)
    };

    let state_ptr = Box::into_raw(Box::new(BranchesDialogState {
        dialog,
        list_hwnd: HWND::default(),
        name_hwnd: HWND::default(),
        switch_hwnd: HWND::default(),
        rename_hwnd: HWND::default(),
        done: false,
        result: None,
    }));

    // SAFETY: plain Win32 call; module handle for our own exe.
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        // SAFETY: never parked; reclaim once.
        drop(unsafe { Box::from_raw(state_ptr) });
        return None;
    };

    let ui_font = AutoFont(make_font(s(14), false, w!("Segoe UI")));
    let mono_font = AutoFont(make_font(s(13), true, w!("Consolas")));

    // SAFETY: `state_ptr` lives until `Box::from_raw` after `DestroyWindow`.
    let Ok(dlg) = (unsafe {
        CreateWindowExW(
            ex_style,
            BRANCHES_CLASS,
            &HSTRING::from("Branches"),
            style,
            x,
            y,
            win_w,
            win_h,
            Some(owner),
            None,
            Some(hinstance.into()),
            Some(state_ptr.cast()),
        )
    }) else {
        // SAFETY: creation failed before parking; reclaim once.
        drop(unsafe { Box::from_raw(state_ptr) });
        return None;
    };

    let pad = s(12);
    let inner_w = client_w - 2 * pad;
    let n = dialog.branches.len();
    let header_text = format!(
        "{n} branch{}. Double-click a branch to switch to it.",
        if n == 1 { "" } else { "es" }
    );
    let lbl = create_child(
        dlg,
        hinstance.into(),
        w!("STATIC"),
        &header_text,
        WS_CHILD | WS_VISIBLE,
        0,
        pad,
        pad,
        inner_w,
        s(20),
    );
    set_font(lbl, ui_font.0);

    let list_style = WINDOW_STYLE(
        WS_CHILD.0
            | WS_VISIBLE.0
            | WS_BORDER.0
            | WS_VSCROLL.0
            | WS_TABSTOP.0
            | LBS_NOTIFY as u32
            | LBS_NOINTEGRALHEIGHT as u32,
    );
    let list_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("LISTBOX"),
        "",
        list_style,
        IDC_LIST,
        pad,
        s(36),
        inner_w,
        s(226),
    );
    set_font(list_hwnd, mono_font.0);

    // Rename row: Name label + Edit + Rename button.
    let rename_y = s(274);
    let rename_btn_w = s(84);
    let name_lbl = create_child(
        dlg,
        hinstance.into(),
        w!("STATIC"),
        "Name:",
        WS_CHILD | WS_VISIBLE,
        0,
        pad,
        rename_y + s(4),
        s(46),
        s(20),
    );
    set_font(name_lbl, ui_font.0);

    let name_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("EDIT"),
        "",
        WINDOW_STYLE(
            WS_CHILD.0 | WS_VISIBLE.0 | WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
        ),
        IDC_BRANCH_NAME,
        pad + s(50),
        rename_y,
        inner_w - s(50) - rename_btn_w - s(8),
        s(24),
    );
    set_font(name_hwnd, ui_font.0);

    let rename_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("BUTTON"),
        "Rename",
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
        IDC_BRANCH_RENAME,
        client_w - pad - rename_btn_w,
        rename_y - s(2),
        rename_btn_w,
        s(28),
    );
    set_font(rename_hwnd, ui_font.0);

    // Bottom buttons: Switch, Fork on the left; Close on the right.
    let btn_w = s(84);
    let btn_h = s(28);
    let btn_y = client_h - pad - btn_h;

    let switch_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("BUTTON"),
        "Switch",
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32),
        IDC_BRANCH_SWITCH,
        pad,
        btn_y,
        btn_w,
        btn_h,
    );
    set_font(switch_hwnd, ui_font.0);

    let fork_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("BUTTON"),
        "Fork",
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
        IDC_BRANCH_FORK,
        pad + btn_w + s(8),
        btn_y,
        btn_w,
        btn_h,
    );
    set_font(fork_hwnd, ui_font.0);

    let close_hwnd = create_child(
        dlg,
        hinstance.into(),
        w!("BUTTON"),
        "Close",
        WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32),
        IDCANCEL.0 as isize,
        client_w - pad - btn_w,
        btn_y,
        btn_w,
        btn_h,
    );
    set_font(close_hwnd, ui_font.0);

    // Populate listbox and pre-select the active branch.
    let active_idx = dialog.branches.iter().position(|b| b.active).unwrap_or(0);
    for b in &dialog.branches {
        let label = if b.active {
            format!("✓ {}", b.label)
        } else {
            format!("  {}", b.label)
        };
        let wide = HSTRING::from(label.as_str());
        // SAFETY: `wide` lives for the synchronous SendMessageW call.
        unsafe {
            let _ = SendMessageW(
                list_hwnd,
                LB_ADDSTRING,
                None,
                Some(LPARAM(wide.as_ptr() as isize)),
            );
        }
    }
    if !dialog.branches.is_empty() {
        // SAFETY: `list_hwnd` is a live LISTBOX with at least one item.
        unsafe {
            let _ = SendMessageW(list_hwnd, LB_SETCURSEL, Some(WPARAM(active_idx)), None);
        }
    }

    // SAFETY: no message loop is running yet, so `state_ptr` is unaliased.
    unsafe {
        let state = &mut *state_ptr;
        state.list_hwnd = list_hwnd;
        state.name_hwnd = name_hwnd;
        state.switch_hwnd = switch_hwnd;
        state.rename_hwnd = rename_hwnd;
        state.sync_selection_ui();
    }

    // SAFETY: plain Win32 modal setup on live HWNDs.
    unsafe {
        let _ = EnableWindow(owner, false);
        let _ = SetWindowPos(dlg, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
        let _ = ShowWindow(dlg, SW_SHOW);
        let _ = SetFocus(Some(list_hwnd));
    }

    let mut msg = MSG::default();
    loop {
        // SAFETY: `state_ptr` is alive and unaliased between message calls.
        if unsafe { (*state_ptr).done } {
            break;
        }
        // SAFETY: `msg` is a valid out-pointer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        // SAFETY: `dlg` and `msg` are valid for the call.
        if unsafe { IsDialogMessageW(dlg, &msg) }.as_bool() {
            continue;
        }
        // SAFETY: plain Win32 message dispatch.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // SAFETY: re-enable owner before destroying dialog.
    unsafe {
        let _ = EnableWindow(owner, true);
        let _ = SetForegroundWindow(owner);
        let _ = DestroyWindow(dlg);
    }

    // SAFETY: `DestroyWindow` ran `WM_NCDESTROY` and unparked `GWLP_USERDATA`.
    let state = unsafe { Box::from_raw(state_ptr) };
    state.result
}

/// Window procedure for `RhoWin32BranchesDialog`.
///
/// SAFETY: `lpCreateParams` on `WM_NCCREATE` must point to a live
/// `BranchesDialogState` that outlives `DestroyWindow`.
unsafe extern "system" fn branches_dlg_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: Win32 passes `*const CREATESTRUCTW` in `lparam`.
        let cs = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
        // SAFETY: plain Win32 call parking the state pointer.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        // SAFETY: plain Win32 call.
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }

    // SAFETY: plain Win32 read of the pointer parked in WM_NCCREATE.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut BranchesDialogState<'_>;

    match msg {
        WM_COMMAND if !ptr.is_null() => {
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            // SAFETY: `ptr` is live until `DestroyWindow`; nothing below pumps.
            let state = unsafe { &mut *ptr };
            if id == IDCANCEL.0 {
                state.done = true;
                return LRESULT(0);
            }
            if id == IDC_BRANCH_SWITCH as i32 || id == IDOK.0 {
                state.accept_switch();
                return LRESULT(0);
            }
            if id == IDC_BRANCH_RENAME as i32 {
                state.accept_rename();
                return LRESULT(0);
            }
            if id == IDC_BRANCH_FORK as i32 {
                state.result = Some(BranchDialogResult::Fork);
                state.done = true;
                return LRESULT(0);
            }
            if id == IDC_LIST as i32 && code == LBN_SELCHANGE {
                state.sync_selection_ui();
                return LRESULT(0);
            }
            if id == IDC_LIST as i32 && code == LBN_DBLCLK {
                state.accept_switch();
                return LRESULT(0);
            }
        }
        WM_CLOSE if !ptr.is_null() => {
            // SAFETY: `ptr` is live.
            let state = unsafe { &mut *ptr };
            state.done = true;
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // SAFETY: unpark before returning.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        }
        _ => {}
    }
    // SAFETY: plain Win32 fallback.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
