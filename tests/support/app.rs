//! `App`: the one object a scenario holds. Launch, wait, stop.
//!
//! The rule, from `[PAIN]` #46 and #51: wait for a CONDITION, never for
//! time. Every method here that can race the app returns through
//! `wait_for`, and every failure names what it was waiting for.
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;

use rho_win32::app::{self, Command as AppCommand};

use super::win;

/// What went wrong, in the harness's words.
#[derive(Debug)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
impl std::error::Error for Failure {}

/// Filesystem failures in a scenario read as what they are.
impl From<std::io::Error> for Failure {
    fn from(e: std::io::Error) -> Self {
        Failure(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Failure>;

pub fn fail<T>(what: impl Into<String>) -> Result<T> {
    Err(Failure(what.into()))
}

/// Poll `f` until it returns `Some`, or `timeout` passes. The failure
/// message is `what`, so a scenario reads like its own diagnosis:
/// `wait_for("the title to go dirty", secs(5), || ...)`.
pub fn wait_for<T>(what: &str, timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Result<T> {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return Ok(v);
        }
        if start.elapsed() > timeout {
            return fail(format!("timed out after {timeout:?} waiting for {what}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The exe under test: release, what ships, unless `E2E_EXE` says else.
pub fn exe() -> PathBuf {
    if let Some(p) = std::env::var_os("E2E_EXE") {
        return PathBuf::from(p);
    }
    // Walk up from the test binary to the `target` directory: cargo
    // puts the e2e exe somewhere under target/debug (and a build.rs
    // adds a level), so count nothing - look for the dir named `target`.
    // A harness may panic on "where am I": there is nothing to recover to.
    #[allow(clippy::expect_used)]
    let mut p = std::env::current_exe().expect("the test binary has a path");
    loop {
        if p.file_name().is_some_and(|n| n == "target") {
            break;
        }
        if !p.pop() {
            panic!("could not find target/ above the test binary");
        }
    }
    p.push("release");
    p.push(concat!(env!("CARGO_PKG_NAME"), ".exe"));
    p
}

/// The app's window class - must match `instance.rs`. One spelling in
/// the harness.
pub const CLASS: &str = "RhoWin32";

/// A running instance. Dropping it kills the process if it is still
/// alive, so a failing scenario never leaves a window behind.
pub struct App {
    child: Child,
    /// Read by the dialog scenarios (which `#32770` is ours) and by the
    /// isolation scenario (two processes, proved).
    pub pid: u32,
    pub hwnd: HWND,
}

impl Drop for App {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// A scratch directory under %TEMP%, unique per scenario, removed on
/// the way out - however the scenario ends. Files a scenario writes are
/// the app's to open and the harness's to inspect; nothing here is
/// meant to survive the run, and a failed run must not leave it.
pub struct Scratch(std::path::PathBuf);

impl Scratch {
    /// Make `%TEMP%\<crate>-e2e-<name>-<pid>/`. The pid keeps two
    /// harness runs - or a stale directory from a crash - from sharing
    /// a path.
    pub fn new(name: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!(
            "{}-e2e-{name}-{}",
            env!("CARGO_PKG_NAME"),
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)
            .map_err(|e| Failure(format!("creating {}: {e}", dir.display())))?;
        Ok(Self(dir))
    }

    /// A path inside the scratch directory. The file is not made; the
    /// scenario writes it (or the app does).
    pub fn path(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A second instance: a `Child` that cannot outlive the scenario. See
/// `App::second_instance`.
pub struct Second(pub std::process::Child);

impl Second {
    pub fn id(&self) -> u32 {
        self.0.id()
    }

    /// Has it exited? (Reaps it if so.)
    pub fn exited(&mut self) -> bool {
        self.0.try_wait().ok().flatten().is_some()
    }
}

impl Drop for Second {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl App {
    /// Launch with `args`, wait until the window has PAINTED FROM STATE,
    /// and hand back the handle. "Painted from state" is the title: the
    /// bootstrap caption is `APP_NAME` alone (`CreateWindowExW`'s
    /// argument), and `title_text` is `<name><*>` - "Untitled" for a
    /// fresh document, the file's name for a launch path. That
    /// transition happens on the first `act` after `AppState` exists -
    /// after the DPI is applied, after a launch path is opened - and it
    /// is what every scenario reads. The client rect must ALSO have
    /// settled: [PAIN] #51, `MainWindowHandle` is non-zero before the
    /// first `WM_SIZE`, and a capture taken then is of a window still
    /// being sized.
    pub fn launch(args: &[&std::ffi::OsStr]) -> Result<App> {
        let rho = super::rho()?;
        let rho = rho.to_string_lossy().into_owned();
        Self::launch_with(args, &[("RHO_PATH", &rho)])
    }

    /// Launch against `fake-rho`, the scripted agent: a prompt replays a
    /// deterministic turn (reasoning, a tool call and its result, an
    /// answer in two deltas, agent/end). No provider needed.
    pub fn launch_fake(args: &[&std::ffi::OsStr]) -> Result<App> {
        let fake = super::fake_rho()?;
        let fake = fake.to_string_lossy().into_owned();
        Self::launch_with(args, &[("RHO_PATH", &fake)])
    }

    /// Launch with extra environment variables - `RHO_PATH` above all,
    /// which picks the rho (real, or the `fake-rho` replay binary).
    pub fn launch_with(args: &[&std::ffi::OsStr], env: &[(&str, &str)]) -> Result<App> {
        win::init();
        let exe = exe();
        if !exe.exists() {
            return fail(format!(
                "{} does not exist - build --release first, or set E2E_EXE",
                exe.display()
            ));
        }
        let mut cmd = Command::new(&exe);
        cmd.args(args);
        // Every harness launch rasterises on the CPU. The harness
        // creates and destroys a dozen GPU render targets per run, and
        // on a hybrid-GPU laptop that took the display driver down - a
        // VIDEO_TDR_FAILURE bugcheck, and the machine rebooted. A test
        // may not do that. The same Direct2D, the same pixels, no GPU.
        cmd.env("RHO_WIN32_SOFTWARE", "1");
        // Every harness launch is isolated: the app under test must make
        // its own window and its own rho, not hand off to a rho-win32 the
        // developer is using - which, before this, would have swallowed
        // the launch and failed the scenario while stealing their window.
        // The harness launches isolated BY DEFAULT; a scenario that
        // tests the shared handoff passes RHO_WIN32_ISOLATED=0 and wins
        // (an explicit env always overrides this default).
        if !env.iter().any(|(k, _)| *k == "RHO_WIN32_ISOLATED") {
            cmd.env("RHO_WIN32_ISOLATED", "1");
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = cmd
            .spawn()
            .map_err(|e| Failure(format!("launching {}: {e}", exe.display())))?;
        let pid = child.id();
        // Arm the kill BEFORE the first wait that can fail: `App`'s Drop
        // is what stops a left-behind window, and a launch that times out
        // "the window to exist" must not orphan the process it started.
        let mut app = App {
            child,
            pid,
            hwnd: HWND::default(),
        };
        app.hwnd = wait_for("the window to exist", secs(10), || {
            win::find_by_class(pid, CLASS)
        })?;
        app.wait_ready()?;
        Ok(app)
    }

    /// A second instance of the running `app`, with `args`. NOT waited
    /// for: a second instance is expected to make no window and exit,
    /// which is the scenario's assertion, not the launch's. Returned as
    /// a `Second`, whose `Drop` kills - so a scenario that fails on the
    /// way cannot leave an app running. (It did: a bare `Child` outlived
    /// a failed run, inherited the test's pipes, and `cargo test` hung
    /// on the pipe until the stray was killed by hand.)
    pub fn second_instance(&self, args: &[&std::ffi::OsStr]) -> Result<Second> {
        let mut cmd = Command::new(exe());
        cmd.args(args);
        cmd.spawn()
            .map_err(|e| Failure(format!("launching the second instance: {e}")))
            .map(Second)
    }

    /// The first paint from state: the title is no longer the bootstrap
    /// caption - AND the client rect is non-empty and unchanged across
    /// two reads. See `launch`.
    ///
    /// Measured, not assumed: with this call stubbed out, 20/20 launches
    /// and 10/10 launches-on-a-file read the right title - on this
    /// machine, today. The first wait ("the window to exist") only
    /// returns once `EnumWindows` sees a VISIBLE, TITLED window, and
    /// `run()` opens the launch path before `ShowWindow`; so the race
    /// [PAIN] #51 describes (a handle before the first `WM_SIZE`) is
    /// one this harness never runs, because it never reads
    /// `MainWindowHandle`. This stays as the contract - `launch` returns
    /// a window painted from state, whatever the launch path does
    /// before showing it - and it is what a future app that shows first
    /// and loads after will need. It is not what makes today's checks
    /// pass, and a claim otherwise would be a lie with a number on it.
    pub fn wait_ready(&self) -> Result<()> {
        wait_for(
            "the first paint from state (the title to leave the bootstrap caption)",
            secs(10),
            || (self.title() != app::APP_NAME).then_some(()),
        )?;
        let mut last = self.client_rect();
        wait_for("the client rect to settle", secs(10), || {
            let now = self.client_rect();
            let settled = now.left == 0
                && now.top == 0
                && now.right > 0
                && now.bottom > 0
                && now.right == last.right
                && now.bottom == last.bottom;
            last = now;
            settled.then_some(())
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The main window's handle, for the `win::` readers a scenario
    /// calls directly (`menu_rows`, `capture`).
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn title(&self) -> String {
        win::text(self.hwnd)
    }

    /// Block until the app has handled everything the harness has posted
    /// so far. A fence, not a sleep - see `win::fence`.
    pub fn sync(&self) {
        win::fence(self.hwnd);
    }

    /// Paint synchronously - the clock around this one includes the
    /// paint, which a fence does not: `WM_PAINT` is generated when the
    /// queue is idle, AFTER a posted marker has been through it.
    pub fn paint_now(&self) {
        win::paint_now(self.hwnd);
    }

    /// The window's DPI, as the floor reads it: what turns a DIP into a
    /// pixel for a scenario that wants to probe at a drawn position.
    pub fn dpi(&self) -> (f32, f32) {
        let d = win::dpi(self.hwnd) as f32;
        (d, d)
    }

    /// Whether the window's chrome is set to dark: the
    /// USE_IMMERSIVE_DARK_MODE attribute, read back from DWM. This is
    /// the boolean the app CONTROLS - the one win/theme.rs sends - so
    /// it is the honest thing to assert. Not the title bar's luma: with
    /// "show accent colour on title bars" on, the frame is the accent,
    /// and a pixel test would be testing the desktop's settings.
    pub fn chrome_dark(&self) -> Option<bool> {
        use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute};
        let mut value: i32 = -1;
        // SAFETY: out-pointer sized to the attribute's documented 4 bytes.
        let hr = unsafe {
            DwmGetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_mut(&mut value).cast(),
                4,
            )
        };
        hr.is_ok().then_some(value != 0)
    }

    /// The palette the app is painting in, from the paper it paints:
    /// the app's own `LIGHT` or `DARK` - imported, not mirrored, so the
    /// pixel checks cannot drift from the palettes they assert. `None`
    /// when the paper is neither, which is the self-test's check (rule
    /// 12: a locked desktop paints black, and that is neither).
    pub fn palette(&self) -> Result<Option<app::Theme>> {
        let paper = self.paper()?;
        Ok([app::LIGHT, app::DARK]
            .into_iter()
            .find(|t| win::rgb(t.paper) == paper))
    }

    /// `palette()`, as a failure when the paper is neither: for the
    /// scenarios that need the palette's OTHER colours (the status
    /// strip's) and cannot proceed without knowing which is live.
    pub fn require_palette(&self) -> Result<app::Theme> {
        let paper = self.paper()?;
        self.palette()?
            .ok_or_else(|| Failure(format!("{paper:?} is neither palette's paper")))
    }

    /// The paper colour: the pixel at the centre of the client area,
    /// which is blank in every scenario that asks.
    pub fn paper(&self) -> Result<(u8, u8, u8)> {
        let b = win::capture(self.hwnd)?;
        Ok(b.rgb(b.w / 2, b.h / 2))
    }

    /// A pixel of the header strip, well away from its text (the strip's
    /// height is the app's to know, so it is asked) - and one of the
    /// status strip at the bottom, likewise. The strips' own colours,
    /// read from the window: [PAIN] #52 was a strip that drew NOTHING
    /// for two releases because no test looked at it.
    pub fn strip_pixels(&self) -> Result<(win::Rgb, win::Rgb)> {
        let b = win::capture(self.hwnd)?;
        let dpi = win::dpi(self.hwnd);
        let scale = dpi as f32 / 96.0;
        let header_h = win::query_header_height(self.hwnd)
            .ok_or_else(|| Failure("no header height".into()))?;
        let header_y = header_h / 2;
        let status_y = b.h - (6.0 * scale) as i32;
        // x: 90% across, past the title text; the status strip's panes
        // are left-aligned and end well before that.
        let x = b.w * 9 / 10;
        Ok((b.rgb(x, header_y), b.rgb(x, status_y)))
    }

    /// Wait until the title contains `needle`. The title is the app's
    /// own account (`app::title_text`): the connection state, the busy
    /// state, the model. `contains`, never equality - the title carries
    /// several facts at once.
    pub fn wait_title(&self, needle: &str) -> Result<()> {
        wait_for(
            &format!("the title to contain {needle:?}"),
            secs(10),
            || self.title().contains(needle).then_some(()),
        )
    }

    /// The text the window is SHOWING, as the app's own account of it:
    /// the harness sends `QUERY_TEXT` and reads the answer back through
    /// `WM_GETTEXT`. It is the honest thing to assert on - the frame is
    /// built from the same `app::visible_text` - where a pixel check
    /// could only say "something was drawn".
    pub fn visible_text(&self) -> String {
        win::query_text(self.hwnd)
    }

    /// Wait until `visible_text` contains `needle`.
    pub fn wait_text(&self, needle: &str) -> Result<()> {
        wait_for(&format!("the window to show {needle:?}"), secs(10), || {
            self.visible_text().contains(needle).then_some(())
        })
    }

    /// `notches` of the mouse wheel over the window. Positive is away
    /// from the user, which the app reads as "toward older rows".
    /// Type text into the composer, as the keyboard would.
    pub fn type_text(&self, text: &str) {
        win::type_text(self.hwnd, text);
    }

    /// Press a key (virtual-key code).
    pub fn key(&self, vk: u32) {
        win::key(self.hwnd, vk);
    }

    /// The drawn rect of the open modal's row `i`, in physical pixels:
    /// `(x, y, w, h)`. The renderer's own numbers, so a click lands where
    /// the row was drawn.
    pub fn modal_row_rect(&self, i: usize) -> Option<(i32, i32, i32, i32)> {
        win::query_modal_rect(self.hwnd, i)
    }

    /// The composer box's drawn rect, in physical pixels: `(x, y, w, h)`.
    pub fn composer_rect(&self) -> Option<(i32, i32, i32, i32)> {
        win::query_composer_rect(self.hwnd)
    }

    /// A transcript row's drawn rect, in physical pixels: `(x, y, w, h)`.
    /// `row` indexes the app's row list (one per Row; a wrapped text is
    /// one Row) - which `visible_text` does NOT line up with, so prefer
    /// [`Self::transcript_button_rect`].
    pub fn transcript_row_rect(&self, row: usize) -> Option<(i32, i32, i32, i32)> {
        win::query_transcript_rect(self.hwnd, row)
    }

    /// The drawn rect of the transcript's n-th BUTTON (0-based, top to
    /// bottom), in physical pixels: the honest way to aim a click, since
    /// a button is one row and a wrapped text is several lines.
    pub fn transcript_button_rect(&self, n: usize) -> Option<(i32, i32, i32, i32)> {
        win::query_transcript_rect(self.hwnd, usize::MAX / 2 + n)
    }

    /// The drawn rect of the transcript's n-th INPUT row (0-based).
    pub fn transcript_input_rect(&self, n: usize) -> Option<(i32, i32, i32, i32)> {
        win::query_transcript_rect(self.hwnd, usize::MAX / 2 + usize::MAX / 4 + n)
    }

    /// The drawn rect of BLOCK `block`'s button labelled `label`, in
    /// physical pixels. Prefer this over `transcript_button_rect`: a
    /// scenario that names its button cannot be moved by a new button on
    /// some other block.
    pub fn button_rect(&self, block: usize, label: &str) -> Option<(i32, i32, i32, i32)> {
        win::query_button_rect(self.hwnd, block, label)
    }

    /// The drawn rect of the FIRST button labelled `label`, anywhere in
    /// the transcript, in physical pixels - for a label only one block
    /// has (the one Approve, the one Collapse). Names the button, counts
    /// nothing.
    pub fn button_rect_any(&self, label: &str) -> Option<(i32, i32, i32, i32)> {
        win::query_button_rect(self.hwnd, usize::MAX, label)
    }

    /// Empty the clipboard before an action whose copy is about to be
    /// read back - so the read cannot be satisfied by a stale value.
    pub fn empty_clipboard(&self) {
        win::empty_clipboard(self.hwnd)
    }

    /// What the clipboard holds right now, verbatim (CRLF as Windows
    /// stores it). A scenario that copies must READ IT BACK: an effect
    /// that was emitted is not text that was pasted.
    pub fn clipboard_text(&self) -> Option<String> {
        win::clipboard_text(self.hwnd)
    }

    /// The transcript's total laid-out height, in physical pixels: the
    /// zoom scenario's ruler (bigger type lays the same text out taller).
    pub fn content_height(&self) -> Result<i32> {
        win::query_content_height(self.hwnd)
            .ok_or_else(|| Failure("the app reports no content height".into()))
    }

    /// The app's fence count now.
    pub fn fence(&self) -> Result<u64> {
        Ok(win::fence_count(self.hwnd))
    }

    /// Wait until the fence count reaches `at_least` - everything posted
    /// before it is done.
    pub fn wait_fence_at_least(&self, at_least: u64) -> Result<()> {
        wait_for(&format!("the fence to reach {at_least}"), secs(10), || {
            (win::fence_count(self.hwnd) >= at_least).then_some(())
        })
    }

    /// How many rows the open modal has, as drawn. Zero with none open.
    pub fn modal_row_count(&self) -> usize {
        win::query_modal_rect(self.hwnd, usize::MAX)
            .map(|(n, ..)| n as usize)
            .unwrap_or(0)
    }

    /// A left click at client coordinates, in physical pixels.
    pub fn click(&self, x: i32, y: i32) {
        win::click(self.hwnd, x, y);
    }

    /// A left drag from (x0, y0) to (x1, y1), physical pixels: press,
    /// move, release - the mouse's own sequence, fenced.
    pub fn drag(&self, x0: i32, y0: i32, x1: i32, y1: i32) {
        win::button_down(self.hwnd, x0, y0);
        win::mouse_move(self.hwnd, x1, y1);
        win::button_up(self.hwnd, x1, y1);
    }

    /// The drawn rect of block `block`'s first text row - the first
    /// `Text`/`RichText` row - in physical pixels, for a drag's start.
    pub fn text_row_rect(&self, block: usize) -> Option<(i32, i32, i32, i32)> {
        win::query_text_row_rect(self.hwnd, block)
    }

    /// The transcript selection as the app holds it, for a drag's
    /// diagnosis: `anchor-focus-text`.
    pub fn selection(&self) -> String {
        win::query_selection(self.hwnd)
    }

    pub fn wheel(&self, notches: i16) {
        const WM_MOUSEWHEEL: u32 = 0x020A;
        let w = ((notches as i32) * 120) << 16;
        win::post(self.hwnd(), WM_MOUSEWHEEL, w as usize, 0);
        self.sync();
    }

    /// A menu command by id - the ids `id_of` mints from `app::MENUS`.
    pub fn command(&self, id: u32) {
        win::command(self.hwnd, id);
    }

    pub fn client_rect(&self) -> windows::Win32::Foundation::RECT {
        win::client_rect(self.hwnd)
    }

    /// Is the process still running?
    pub fn alive(&mut self) -> bool {
        self.child.try_wait().ok().flatten().is_none()
    }

    /// Wait for the process to exit; `what` names the expectation.
    pub fn wait_exit(&mut self, what: &str) -> Result<std::process::ExitStatus> {
        wait_for(what, secs(10), || self.child.try_wait().ok().flatten())
    }

    /// WM_CLOSE, then wait for the exit. Nothing in this app stands in
    /// the way of a close, so a timeout here is a real hang.
    pub fn close(&mut self) -> Result<std::process::ExitStatus> {
        win::close(self.hwnd);
        self.wait_exit("the app to exit on WM_CLOSE")
    }
}

/// `secs(5)`: a timeout, in seconds.
pub fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// Scenarios run ONE AT A TIME: the app is single-instance, the theme
/// is the desktop's, and a scenario flips it. `cargo test` runs
/// `#[test]`s in parallel by default; this lock makes them serial, and
/// the held guard is what proves it. (`--test-threads=1` would do the
/// same from the gate's side; the lock makes it true however the test
/// is run.)
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How many times each scenario runs. `E2E_REPEAT=10` - the plan's
/// rule 4: a timing-shaped claim is "N of N under load, written down",
/// never "it passed three times". Unset is 1. Read once, at startup.
pub fn repeat() -> usize {
    std::env::var("E2E_REPEAT")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(1)
}

/// Run one scenario and turn a `Failure` into the test's panic - so the
/// gate sees a normal failed test, with the diagnosis as its message.
///
/// With `E2E_REPEAT=N`, runs it N times and reports every pass and
/// every failure, by attempt. The loop is INSIDE the serial lock: a
/// repeated scenario must not interleave with another's single-instance
/// state, any more than a single run would. The first failure panics -
/// with the attempt number in its message - because one flake in N is
/// the finding, and the point of repeating is to see it.
pub fn run(name: &str, f: fn() -> Result<()>) {
    let n = repeat();
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if n == 1 {
        eprint!("  {name}: ");
        match f() {
            Ok(()) => eprintln!("ok"),
            Err(e) => {
                eprintln!("FAIL  {e}");
                panic!("{name}: {e}");
            }
        }
        return;
    }
    eprintln!("  {name}: x{n}");
    let mut passes = 0usize;
    for attempt in 1..=n {
        eprint!("    #{attempt}: ");
        match f() {
            Ok(()) => {
                eprintln!("ok");
                passes += 1;
            }
            Err(e) => {
                eprintln!("FAIL  {e}");
                panic!("{name}: attempt {attempt}/{n}: {e} ({passes} passed before it)");
            }
        }
    }
    eprintln!("    {passes}/{n}");
}

/// The id a `Command` is posted as: the flattened `app::MENUS` index plus
/// one, the same numbering the floor builds the menu and the accelerator
/// table with. Derived, never spelled - the PS1 harness wrote `Cmd $h 4`
/// for Fetch, and an item inserted above it would have silently turned
/// that into Open. Round-trips through `app::command`, which is what the
/// airlock uses, so the two cannot disagree.
pub fn id_of(command: AppCommand) -> u32 {
    app::menu_items()
        .enumerate()
        .find(|(_, item)| item.command == command)
        .map(|(i, _)| i as u32 + 1)
        .unwrap_or(0)
}

// Windowless, and NOT `#[ignore]`d: plain `cargo test` runs these, so they
// belong to the gate's step 3. No window is made.
#[cfg(test)]
mod tests {
    use super::*;

    /// Every command reaches the harness as the id the floor will hand
    /// back to `app::command` - for every variant, by round trip.
    #[test]
    fn id_of_round_trips_through_app_command() {
        for &command in AppCommand::ALL {
            let id = id_of(command);
            assert_ne!(id, 0, "{command:?} is on no menu row");
            assert_eq!(app::command(id as u16), Some(command), "id {id}");
        }
    }

    /// The ids are positions, so they are distinct by construction; a
    /// duplicate would make `find` a silent wrong answer.
    #[test]
    fn ids_are_distinct() {
        let ids: Vec<u32> = app::menu_items()
            .enumerate()
            .map(|(i, _)| i as u32 + 1)
            .collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(ids.len(), sorted.len());
    }

    /// The exe the harness drives is the release binary, named after the
    /// crate - so a copied app has nothing to spell here.
    #[test]
    fn the_exe_is_the_release_binary_named_after_the_crate() {
        let exe = exe();
        assert_eq!(
            exe.file_name().and_then(|n| n.to_str()),
            Some(concat!(env!("CARGO_PKG_NAME"), ".exe")),
            "{}",
            exe.display()
        );
        assert!(
            exe.parent()
                .is_some_and(|d| d.file_name().is_some_and(|n| n == "release")),
            "{}",
            exe.display()
        );
    }

    /// Every `[PAIN] #n` cited in the tree has a row in the README's
    /// table. The rule was prose ("every [PAIN] cited must be in the
    /// table") and two shipped without one (#53, #54), so it is a test.
    /// Reads the files as the repo holds them, not as the binary baked
    /// them; `CARGO_MANIFEST_DIR` is the root.
    /// Every scenario in `tests/e2e.rs` is `#[ignore]`d: a scenario
    /// launches the real window, and a plain `cargo test` must never
    /// do that. Three written during the modals work were not, and ran
    /// unseen among the unit tests, until a gate's tally showed them
    /// filtered out of the e2e step that was meant to run them.
    #[test]
    fn every_scenario_is_ignored() {
        let src = include_str!("../e2e.rs");
        let lines: Vec<&str> = src.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            if line.trim_start() == "#[test]" {
                let next = lines.get(n + 1).copied().unwrap_or_default();
                assert!(
                    next.trim_start().starts_with("#[ignore"),
                    "tests/e2e.rs:{}: a scenario without #[ignore] - it would launch a window under plain `cargo test`",
                    n + 1,
                );
            }
        }
    }

    #[test]
    fn every_pain_cited_is_in_the_readme_table() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let readme = std::fs::read_to_string(root.join("README.md"))
            .unwrap_or_else(|e| panic!("README.md unreadable: {e}"));
        let mut cited = std::collections::BTreeSet::new();
        for dir in ["src", "tests", "tools"] {
            let mut stack = vec![root.join(dir)];
            while let Some(d) = stack.pop() {
                let Ok(entries) = std::fs::read_dir(&d) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    // Any text file, not only .rs: a [PAIN] can be cited in a
                    // shell script, a comment in an .svg, a .rc - #59 is, and
                    // this lint did not see it until the row was sabotaged and
                    // the test stayed green. `target/` is build output.
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if path.is_dir() {
                        if name != "target" {
                            stack.push(path);
                        }
                    } else if std::fs::read_to_string(&path).is_ok() {
                        collect_pains(
                            &std::fs::read_to_string(&path).unwrap_or_default(),
                            &mut cited,
                        );
                    }
                }
            }
        }
        for file in ["Cargo.toml", "build.rs", "AGENTS.md"] {
            collect_pains(
                &std::fs::read_to_string(root.join(file)).unwrap_or_default(),
                &mut cited,
            );
        }
        assert!(
            !cited.is_empty(),
            "no [PAIN] found anywhere - the lint is reading the wrong tree"
        );
        let missing: Vec<_> = cited
            .iter()
            .filter(|n| !readme.contains(&format!("\n| {n} |")))
            .collect();
        assert!(
            missing.is_empty(),
            "[PAIN] cited in the tree but with no row in README.md: {missing:?}"
        );
    }

    /// `[PAIN] #n` and `[PAIN] #n-m` (a range) - the number(s) each cites.
    fn collect_pains(text: &str, into: &mut std::collections::BTreeSet<u32>) {
        let mut rest = text;
        while let Some(i) = rest.find("[PAIN] #") {
            let tail = &rest[i + "[PAIN] #".len()..];
            let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(n) = digits.parse() {
                into.insert(n);
            }
            rest = tail;
        }
    }
}
