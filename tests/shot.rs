//! Not a scenario: shoots the window with a draft in the composer, for a
//! person to look at. `cargo test --test shot -- --ignored --nocapture`.
mod support;
use support::App;

#[test]
#[ignore]
fn shoot() -> support::Result<()> {
    let mut app = App::launch_fake(&[])?;
    app.wait_title("Connected")?;
    // The placeholder, then a draft: two shots, for a person to look at.
    let bmp = support::win::capture_window(app.hwnd)?;
    bmp.save(std::path::Path::new(".tmp/shot-placeholder.bmp"))?;
    app.type_text("Fix the failing test in store.rs, then explain what changed");
    app.wait_text("@composer Fix")?;
    std::thread::sleep(std::time::Duration::from_millis(400));
    let bmp = support::win::capture_window(app.hwnd)?;
    bmp.save(std::path::Path::new(".tmp/shot-composer.bmp"))?;
    eprintln!("saved .tmp/shot-placeholder.bmp and .tmp/shot-composer.bmp");
    // A full transcript, from the fake: a streamed turn, then an
    // approval pending - so the header, the frames, the buttons and
    // the composer are all in one frame for a person to judge.
    app.key(0x0D);
    app.wait_text("The function is empty.")?;
    app.type_text("please approve deleting it");
    app.key(0x0D);
    app.wait_text("[Deny]")?;
    std::thread::sleep(std::time::Duration::from_millis(400));
    let bmp = support::win::capture_window(app.hwnd)?;
    bmp.save(std::path::Path::new(".tmp/shot-transcript.bmp"))?;
    eprintln!("saved .tmp/shot-transcript.bmp");
    app.close()?;
    Ok(())
}
