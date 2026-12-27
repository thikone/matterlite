// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn the_buttons_go_beside_the_text_until_it_reaches_them() {
    // ReportedIssues.md COMP-003: the webapp's composer with formatting hidden
    // an empty or short text: one line
    assert!(fits_beside(0., 120., 600.));
    assert!(fits_beside(400., 120., 600.));
    // the text reaches the buttons: they go under it
    assert!(!fits_beside(472., 120., 600.));
    assert!(!fits_beside(900., 120., 600.));
    // a box narrower than the buttons
    assert!(!fits_beside(0., 120., 100.));
}
