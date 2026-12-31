//! The View > Font zoom steps, as pure data: the ladder is ordered,
//! bounded, and labelled; the step moves are exact; and the state change
//! is a repaint (the floor rebuilds its text formats from the scale).

use super::*;

#[test]
fn the_ladder_is_ordered_and_bounded_and_labels_itself() {
    let steps = FontScale::STEPS;
    assert_eq!(steps.len(), 7);
    for pair in steps.windows(2) {
        assert!(pair[0].basis_points() < pair[1].basis_points(), "ordered");
    }
    assert_eq!(FontScale::BASE, steps[2], "100% is the middle step");
    assert_eq!(FontScale::BASE.label(), "100%");
    assert_eq!(steps[0].label(), "85%");
    assert_eq!(steps[6].label(), "175%");
    assert_eq!(FontScale::BASE.ratio(), 1.0);
    assert_eq!(steps[4].ratio(), 1.3);
}

#[test]
fn zoom_moves_one_step_and_stops_at_the_ends() {
    assert_eq!(FontScale::BASE.larger(), Some(FontScale::STEPS[3]));
    assert_eq!(FontScale::BASE.smaller(), Some(FontScale::STEPS[1]));
    assert_eq!(FontScale::STEPS[6].larger(), None, "the top is the top");
    assert_eq!(
        FontScale::STEPS[0].smaller(),
        None,
        "the bottom is the bottom"
    );
}

#[test]
fn zoom_commands_move_the_scale_and_repaint_only_on_a_change() {
    let mut s = AppState::default();
    assert_eq!(s.font_scale, FontScale::BASE);

    let e = zoom_in(&mut s);
    assert_eq!(s.font_scale, FontScale::STEPS[3]);
    assert!(e.requests_repaint(), "the floor must rebuild its formats");

    let e = zoom_reset(&mut s);
    assert_eq!(s.font_scale, FontScale::BASE);
    assert!(e.requests_repaint());

    // Reset when already at 100% is silent: no repaint for nothing.
    let e = zoom_reset(&mut s);
    assert!(!e.requests_repaint());

    // At the bottom, zoom out stays and stays silent.
    s.font_scale = FontScale::STEPS[0];
    let e = zoom_out(&mut s);
    assert_eq!(s.font_scale, FontScale::STEPS[0]);
    assert!(!e.requests_repaint());
}

#[test]
fn the_view_menu_carries_the_three_zoom_commands() {
    let view = MENUS.iter().find(|m| m.name == "View").unwrap();
    let commands: Vec<_> = view
        .items
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item(it) => Some(it.command),
            MenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(
        commands,
        vec![
            Command::FontLarger,
            Command::FontSmaller,
            Command::FontReset,
            Command::Stats,
            Command::Tools
        ]
    );
    // And the commands are wired: each fires its zoom.
    let mut s = AppState::default();
    assert!(handle_command(&mut s, Command::FontLarger).requests_repaint());
    assert_eq!(s.font_scale, FontScale::STEPS[3]);
}
