// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn the_mode_is_named_as_in_vims_status_line() {
    assert_eq!(mode_label(VimMode::Normal, ""), "NORMAL");
    assert_eq!(mode_label(VimMode::Normal, "2d"), "NORMAL 2d");
    assert_eq!(mode_label(VimMode::Insert, ""), "INSERT");
    assert_eq!(
        mode_label(VimMode::Visual(MotionType::Linewise), ""),
        "VISUAL LINE"
    );
    assert_eq!(mode_label(VimMode::Replace, ""), "REPLACE");
}
