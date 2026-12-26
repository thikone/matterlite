// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn sign_in_tooltips_say_what_a_click_does_and_the_fields_keys() {
    // ReportedIssues.md UI-002 step 7
    let keys = |action: &LoginAction, label: &str| {
        let tooltip = login_tooltip(action, label);
        (
            tooltip.params.label.into_owned(),
            tooltip
                .params
                .options
                .keyboard_shortcut
                .map(|keys| keys.key),
        )
    };
    assert_eq!(
        keys(&LoginAction::Back, "Back"),
        ("Go back a step".to_owned(), Some("escape".to_owned()))
    );
    assert_eq!(
        keys(&LoginAction::Continue, "Continue").1.as_deref(),
        Some("enter")
    );
    assert_eq!(
        keys(&LoginAction::LogIn, "Verify").0,
        "Check the code and sign in"
    );
    assert_eq!(
        keys(&LoginAction::OpenBrowser, "Open the browser again").1,
        None
    );
}
