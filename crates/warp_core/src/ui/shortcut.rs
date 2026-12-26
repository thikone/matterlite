// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code.

//! Shortcuts as menus and tooltips show them ("Ctrl+Shift+\", "⌘K"), from the keys bound now.
//! Here rather than in `ml_workspace::keybindings`, so text fields (`ml_editor`) can show them too.

use warpui_core::AppContext;
use warpui_core::keymap::{Keystroke, Trigger};

/// The keys of a trigger, if it has any.
pub fn trigger_keys(trigger: &Trigger) -> Option<Vec<Keystroke>> {
    match trigger {
        Trigger::Keystrokes(keys) if !keys.is_empty() => Some(keys.clone()),
        _ => None,
    }
}

/// The shortcut's keys now.
pub fn keys(app: &AppContext, name: &str) -> Option<Vec<Keystroke>> {
    app.editable_bindings()
        .find(|lens| lens.name == name)
        .and_then(|lens| trigger_keys(lens.trigger))
}

/// The shortcut's keys as menus and tooltips show them ("Ctrl+Shift+\"), if it has any.
pub fn label(app: &AppContext, name: &str) -> Option<String> {
    keys(app, name).map(|keys| keys_label(&keys))
}

/// Keys as shown: "Ctrl+K", a chord "Ctrl+K Ctrl+S"; "⌘K" on macOS.
pub fn keys_label(keys: &[Keystroke]) -> String {
    keys.iter()
        .map(|keys| keystroke_label(keys, cfg!(target_os = "macos")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// One keystroke as shown. A symbol typed with Shift is shown as its key ("Ctrl+Shift+\" for
/// `ctrl-shift-|`), on a US layout.
pub fn keystroke_label(keys: &Keystroke, mac: bool) -> String {
    let key = if keys.shift {
        unshifted(&keys.key).unwrap_or(&keys.key)
    } else {
        &keys.key
    };
    let key = key_name(key, mac);
    let mut parts: Vec<&str> = Vec::new();
    if mac {
        let mut label = String::new();
        for (on, symbol) in [
            (keys.ctrl, "⌃"),
            (keys.alt, "⌥"),
            (keys.shift, "⇧"),
            (keys.cmd, "⌘"),
            (keys.meta, "◆"),
        ] {
            if on {
                label.push_str(symbol);
            }
        }
        label.push_str(&key);
        return label;
    }
    for (on, name) in [
        (keys.ctrl, "Ctrl"),
        (keys.alt, "Alt"),
        (keys.shift, "Shift"),
        (keys.cmd, "Win"),
        (keys.meta, "Meta"),
    ] {
        if on {
            parts.push(name);
        }
    }
    parts.push(&key);
    parts.join("+")
}

fn key_name(key: &str, mac: bool) -> String {
    let name = match key {
        "up" => "↑",
        "down" => "↓",
        "left" => "←",
        "right" => "→",
        "pageup" => "PgUp",
        "pagedown" => "PgDn",
        "home" => "Home",
        "end" => "End",
        "enter" | "numpadenter" => {
            if mac {
                "↩"
            } else {
                "Enter"
            }
        }
        "escape" => "Esc",
        "tab" | "\t" => "Tab",
        " " => "Space",
        "backspace" => "Backspace",
        "delete" => "Del",
        "insert" => "Ins",
        key => return capitalized(key),
    };
    name.to_owned()
}

fn capitalized(key: &str) -> String {
    let mut chars = key.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The keystroke as shown: a symbol typed with Shift as its key (`ctrl-shift-|` as Ctrl+Shift+\).
pub fn shown_keystroke(keys: &Keystroke) -> Keystroke {
    let mut shown = keys.clone();
    if keys.shift
        && let Some(key) = unshifted(&keys.key)
    {
        shown.key = key.to_owned();
    }
    shown
}

/// The key a symbol is typed with Shift on, on a US layout.
fn unshifted(key: &str) -> Option<&'static str> {
    Some(match key {
        "|" => "\\",
        "{" => "[",
        "}" => "]",
        ":" => ";",
        "\"" => "'",
        "<" => ",",
        ">" => ".",
        "?" => "/",
        "~" => "`",
        "!" => "1",
        "@" => "2",
        "#" => "3",
        "$" => "4",
        "%" => "5",
        "^" => "6",
        "&" => "7",
        "*" => "8",
        "(" => "9",
        ")" => "0",
        "_" => "-",
        "+" => "=",
        _ => return None,
    })
}
