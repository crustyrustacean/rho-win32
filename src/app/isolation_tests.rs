//! The isolation decision: the default shares (hand off), `--new` or
//! exactly `RHO_WIN32_ISOLATED=1` isolates - and nothing else does.

use super::*;

#[test]
fn the_default_is_shared_and_one_exact_switch_isolates() {
    // The default: no arguments, no switch.
    assert_eq!(isolation_for(&[], None), Isolation::Shared);
    assert_eq!(isolation_for(&[], Some("")), Isolation::Shared);
    assert_eq!(isolation_for(&[], Some("0")), Isolation::Shared);
    assert_eq!(isolation_for(&[], Some("true")), Isolation::Shared);
    assert_eq!(isolation_for(&[], Some("yes")), Isolation::Shared);

    // The arguments that isolate.
    assert_eq!(isolation_for(&["--new".into()], None), Isolation::Isolated);
    assert_eq!(
        isolation_for(&["--isolated".into()], None),
        Isolation::Isolated
    );
    assert_eq!(
        isolation_for(&["--other".into(), "--new".into()], None),
        Isolation::Isolated
    );

    // The environment that isolates: exactly "1".
    assert_eq!(isolation_for(&[], Some("1")), Isolation::Isolated);

    // Both present: still isolated, once.
    assert_eq!(
        isolation_for(&["--new".into()], Some("1")),
        Isolation::Isolated
    );
}
