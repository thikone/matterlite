// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::accessibility::WarpA11yRole;

fn content(value: &str, help: Option<&str>) -> AccessibilityContent {
    AccessibilityContent {
        value: value.to_owned(),
        help: help.map(str::to_owned),
        frame: None,
        role: WarpA11yRole::TextareaRole,
    }
}

#[test]
fn an_announcement_says_the_value_then_the_help() {
    assert_eq!(spoken(&content("Write to Dev", None)), "Write to Dev");
    assert_eq!(
        spoken(&content("Write to Dev", Some("Enter sends"))),
        "Write to Dev. Enter sends"
    );
    assert_eq!(spoken(&content("", Some("Enter sends"))), "Enter sends");
    assert_eq!(spoken(&content("Dev", Some(""))), "Dev");
}

#[test]
fn the_tree_is_the_window_and_a_polite_live_region() {
    let state = State {
        title: "MatterLite".to_owned(),
        text: "Dev, 3 unread".to_owned(),
        ..State::default()
    };
    let tree = state.tree();
    assert_eq!(tree.focus, WINDOW);
    assert_eq!(tree.tree.as_ref().map(|tree| tree.root), Some(WINDOW));
    let (_, window) = &tree.nodes[0];
    assert_eq!(window.role(), Role::Window);
    assert_eq!(window.label(), Some("MatterLite"));
    assert_eq!(window.children(), [LIVE]);
    let (_, live) = &tree.nodes[1];
    assert_eq!(live.value(), Some("Dev, 3 unread"));
    assert_eq!(live.live(), Some(Live::Polite));
}

#[test]
fn activation_is_counted_once_per_window() {
    let before = ACTIVE.load(Ordering::Relaxed);
    let state = Arc::new(Mutex::new(State::default()));
    let mut activation = Activation(state.clone());
    assert!(activation.request_initial_tree().is_some());
    assert!(activation.request_initial_tree().is_some());
    assert_eq!(ACTIVE.load(Ordering::Relaxed), before + 1);
    assert!(is_active());
    Deactivation(state.clone()).deactivate_accessibility();
    Deactivation(state).deactivate_accessibility();
    assert_eq!(ACTIVE.load(Ordering::Relaxed), before);
}

#[test]
fn announcements_made_together_are_read_together() {
    let texts = |list: &[&str]| {
        list.iter()
            .map(|text| (*text).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        joined(&texts(&[
            "Off-Topic, channel",
            "Write to Off-Topic, message field"
        ]))
        .as_deref(),
        Some("Off-Topic, channel. Write to Off-Topic, message field")
    );
    // Empty ones left out, a repeat once, no doubled full stop.
    assert_eq!(
        joined(&texts(&[
            "",
            "Dialog. Escape closes it.",
            "Dialog. Escape closes it.",
            " "
        ]))
        .as_deref(),
        Some("Dialog. Escape closes it")
    );
    assert_eq!(joined(&texts(&["", "  "])), None);
}
