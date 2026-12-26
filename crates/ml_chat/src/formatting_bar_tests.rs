// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn the_bar_shows_as_many_buttons_as_the_webapp_for_the_width() {
    // ReportedIssues.md COMP-003: the rest go into the ⋯ menu
    assert_eq!(fitting(None, false), 9);
    assert_eq!(fitting(Some(800.), false), 9);
    assert_eq!(fitting(Some(641.), false), 9);
    assert_eq!(fitting(Some(640.), false), 5);
    assert_eq!(fitting(Some(424.), false), 5);
    assert_eq!(fitting(Some(400.), false), 2);
    assert_eq!(fitting(Some(200.), false), 1);
    // a thread's editor is narrower: smaller widths
    assert_eq!(fitting(Some(630.), true), 9);
    assert_eq!(fitting(Some(600.), true), 5);
    assert_eq!(fitting(Some(400.), true), 2);
    assert_eq!(fitting(Some(300.), true), 1);
}
