// SPDX-License-Identifier: AGPL-3.0-only

use warpui::App;

use super::*;

fn key(text: &str) -> Keystroke {
    Keystroke::parse(text).unwrap()
}

/// Every alternative on its Windows and Linux keys.
fn defaults(name: &str) -> Option<Vec<Keystroke>> {
    ALTERNATIVES
        .iter()
        .find(|alternative| alternative.name == name)
        .map(|alternative| vec![key(alternative.keys)])
}

#[test]
fn an_alternative_key_is_read_as_its_main_key() {
    // ReportedIssues.md CHAT-004: Ctrl+Insert, Shift+Insert and Shift+Delete
    assert_eq!(
        main_key(&key("ctrl-insert"), defaults),
        Some(key("cmdorctrl-c"))
    );
    assert_eq!(
        main_key(&key("shift-insert"), defaults),
        Some(key("cmdorctrl-v"))
    );
    assert_eq!(
        main_key(&key("shift-delete"), defaults),
        Some(key("cmdorctrl-x"))
    );
    // other keys are themselves, the ones beside them too
    for other in [
        "insert",
        "delete",
        "ctrl-delete",
        "ctrl-shift-insert",
        "ctrl-c",
    ] {
        assert_eq!(main_key(&key(other), defaults), None, "{other}");
    }
    // an alternative without keys (macOS, or cleared on the Shortcuts page) reads nothing
    assert_eq!(main_key(&key("ctrl-insert"), |_| None), None);
}

#[test]
fn the_alternatives_are_shortcuts_whose_keys_can_be_changed() {
    App::test((), |mut app| async move {
        app.update(init);
        app.update(|ctx| keybindings::init_with(ctx, None));
        let listed: Vec<(String, &str, Option<Vec<Keystroke>>)> = app.read(|ctx| {
            keybindings::shortcuts(ctx)
                .into_iter()
                .map(|shortcut| (shortcut.description, shortcut.group, shortcut.keys))
                .collect()
        });
        // on the Shortcuts page, with keys on Windows and Linux only
        let keys = |keys: &str| (!cfg!(target_os = "macos")).then(|| vec![key(keys)]);
        assert_eq!(
            listed,
            [
                (
                    "Copy (alternative)".to_owned(),
                    group::TEXT_EDITING,
                    keys("ctrl-insert")
                ),
                (
                    "Paste (alternative)".to_owned(),
                    group::TEXT_EDITING,
                    keys("shift-insert")
                ),
                (
                    "Cut (alternative)".to_owned(),
                    group::TEXT_EDITING,
                    keys("shift-delete")
                ),
            ]
        );

        // another key for copy: that one is read as Ctrl/Cmd+C, the old one as itself
        app.update(|ctx| keybindings::set(ctx, "edit:copy_alternative", Some(key("ctrl-f9"))))
            .unwrap();
        app.read(|ctx| {
            let bound = |name: &str| keybindings::keys(ctx, name);
            assert_eq!(main_key(&key("ctrl-f9"), bound), Some(key("cmdorctrl-c")));
            assert_eq!(main_key(&key("ctrl-insert"), bound), None);
        });
    });
}
