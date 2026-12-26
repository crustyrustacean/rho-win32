//! Not a scenario: shoots the window with a draft in the composer, for a
//! person to look at. `cargo test --test shot -- --ignored --nocapture`.
mod support;
use support::App;

#[test]
#[ignore]
fn shoot() -> support::Result<()> {
    let mut app = App::launch(&[])?;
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
    app.close()?;
    Ok(())
}
