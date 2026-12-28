// SPDX-License-Identifier: AGPL-3.0-only

//! The alternative keys of copy, paste and cut (ReportedIssues.md CHAT-004): Ctrl+Insert,
//! Shift+Insert and Shift+Delete, as Windows and Linux programs have them.
//!
//! An alternative key is read as its main key (user decision): before a key press reaches
//! any shortcut or view, Ctrl+Insert becomes Ctrl/Cmd+C, Shift+Insert Ctrl/Cmd+V and
//! Shift+Delete Ctrl/Cmd+X. So it does, wherever it is pressed, what the main key does there:
//! in every text field, the file view, on a chat's selected messages, and from a chat in its
//! composer. Each is an entry of the Shortcuts page, where its keys can be changed; the entry's
//! own action is never dispatched.

use warpui::AppContext;
use warpui::event::Event;
use warpui::keymap::{EditableBinding, Keystroke};

use crate::keybindings::{self, group};

/// An alternative key: its shortcut's name, what the Shortcuts page calls it, its keys on
/// Windows and Linux (macOS keyboards have no Insert: no keys there) and the key it is read as.
struct Alternative {
    name: &'static str,
    description: &'static str,
    keys: &'static str,
    main: &'static str,
    action: AlternativeKey,
}

const ALTERNATIVES: [Alternative; 3] = [
    Alternative {
        name: "edit:copy_alternative",
        description: "Copy (alternative)",
        keys: "ctrl-insert",
        main: "cmdorctrl-c",
        action: AlternativeKey::Copy,
    },
    Alternative {
        name: "edit:paste_alternative",
        description: "Paste (alternative)",
        keys: "shift-insert",
        main: "cmdorctrl-v",
        action: AlternativeKey::Paste,
    },
    Alternative {
        name: "edit:cut_alternative",
        description: "Cut (alternative)",
        keys: "shift-delete",
        main: "cmdorctrl-x",
        action: AlternativeKey::Cut,
    },
];

/// What an alternative's shortcut would dispatch. No view handles it: the key is read as its
/// main key before the shortcuts are matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlternativeKey {
    Copy,
    Paste,
    Cut,
}

/// Registers the three shortcuts and the reading of their keys as the main ones.
pub fn init(app: &mut AppContext) {
    app.register_editable_bindings(ALTERNATIVES.iter().map(|alternative| {
        let binding = EditableBinding::new(
            alternative.name,
            keybindings::described(alternative.description),
            alternative.action,
        )
        .with_group(group::TEXT_EDITING);
        if cfg!(target_os = "macos") {
            binding
        } else {
            binding.with_key_binding(alternative.keys)
        }
    }));
    app.set_event_munger(|event, app| {
        let Event::KeyDown {
            keystroke, chars, ..
        } = event
        else {
            return;
        };
        // while the Shortcuts page records a key, every key is itself
        let recording = app
            .window_ids()
            .any(|window| !app.key_bindings_enabled(window));
        if recording {
            return;
        }
        if let Some(main) = main_key(keystroke, |name| keybindings::keys(app, name)) {
            *keystroke = main;
            // the main key types nothing
            chars.clear();
        }
    });
}

/// The main key `keystroke` is read as, when it is an alternative's keys as bound now
/// (`bound` gives a shortcut's keys by its name).
fn main_key(
    keystroke: &Keystroke,
    bound: impl Fn(&str) -> Option<Vec<Keystroke>>,
) -> Option<Keystroke> {
    ALTERNATIVES
        .iter()
        .find(|alternative| {
            bound(alternative.name).is_some_and(|keys| keys.as_slice() == [keystroke.clone()])
        })
        .and_then(|alternative| Keystroke::parse(alternative.main).ok())
}

#[cfg(test)]
#[path = "alternative_keys_tests.rs"]
mod tests;
