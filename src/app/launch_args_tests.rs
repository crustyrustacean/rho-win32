//! Which of rho-win32's own arguments reach the rho subprocess: the
//! session-shaping ones pass through in order, the ones that would change
//! what the window IS are refused by name, and unknown words are refused
//! (a typo must be visible, not silently change rho's behaviour).

use super::*;

fn parsed(argv: &[&str]) -> LaunchArgs {
    launch_args_for(&argv.iter().map(|s| s.to_string()).collect::<Vec<_>>())
}

#[test]
fn session_arguments_pass_through_in_order() {
    let out = parsed(&["--model", "gpt-5", "--compact", "--root", "C:/proj"]);
    assert_eq!(
        out.args,
        vec![
            "--model".to_owned(),
            "gpt-5".to_owned(),
            "--compact".to_owned(),
            "--root".to_owned(),
            "C:/proj".to_owned(),
        ]
    );
    assert!(out.refused.is_empty());
}

#[test]
fn every_documented_session_flag_is_accepted() {
    // Short and long forms of the value flags, every bare flag.
    let out = parsed(&[
        "-m",
        "m1",
        "--system",
        "sys",
        "-s",
        "s2",
        "--token-budget",
        "8192",
        "--session",
        "a.jsonl",
        "--compact",
    ]);
    assert_eq!(out.args.len(), 11);
    assert!(out.refused.is_empty());
    assert_eq!(out.args[0], "-m");
    assert_eq!(out.args[1], "m1");
}

#[test]
fn the_ones_that_change_what_the_window_is_are_refused_by_name() {
    let out = parsed(&[
        "--ephemeral",
        "--prompt-file",
        "x.md",
        "-h",
        "--version",
        "-V",
        "--help",
    ]);
    assert!(out.args.is_empty());
    // A refused value-flag's value is refused too (it would otherwise be
    // eaten or forwarded as a stray word) - both are named.
    assert_eq!(
        out.refused,
        vec![
            "--ephemeral".to_owned(),
            "--prompt-file".to_owned(),
            "x.md".to_owned(),
            "-h".to_owned(),
            "--version".to_owned(),
            "-V".to_owned(),
            "--help".to_owned(),
        ]
    );
}

#[test]
fn unknown_words_and_value_flags_without_values_are_refused() {
    let out = parsed(&["--modle", "gpt-5", "--model"]);
    assert!(out.args.is_empty(), "a typo is not a pass-through");
    assert_eq!(
        out.refused.len(),
        3,
        "the typo, its value, and the empty flag"
    );
    assert!(out.refused[0].contains("--modle"));
    assert!(out.refused[2].contains("no value"));
}

#[test]
fn the_apps_own_switches_are_not_forwarded() {
    let out = parsed(&["--new", "--isolated"]);
    assert!(out.args.is_empty());
    assert!(out.refused.is_empty(), "ours are consumed, not refused");
}

#[test]
fn the_floor_always_adds_the_consent_flag_itself() {
    // Refused here: it would be duplicated (harmless) but the honest
    // answer is that the floor owns it.
    let out = parsed(&["--accept-external-provider"]);
    assert!(out.args.is_empty());
    assert_eq!(out.refused, vec!["--accept-external-provider".to_owned()]);
}
