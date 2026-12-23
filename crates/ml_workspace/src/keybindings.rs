// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/keyboard.rs` @ 5bb7bcc6a (the `keybindings.yaml` format: a
// map of a shortcut's name to its keys, chords separated by spaces and `none` for a removed
// shortcut; loading it into the keymap) and from `set_custom_keybinding` and
// `reset_keybinding_to_default` in `app/src/util/bindings.rs`.
// Changed for MatterLite: the file is re-read when it changes; a file that doesn't parse is
// never overwritten; keys equal to the default are saved as no entry; labels, groups and the
// scope-aware conflict check are new.

//! Keyboard shortcuts (MatterLite.md §10.5): the editable bindings, their keys from
//! `keybindings.yaml`, the labels menus and tooltips show, and conflicts between them.
//!
//! The file maps a shortcut's name to its keys:
//!
//! ```yaml
//! "chats:switcher": ctrl-p
//! "window:themes": none
//! ```
//!
//! A shortcut not in the file has its default keys. The Settings tab's Keyboard shortcuts page
//! writes the file; edits to it apply at once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use warpui::keymap::{BindingDescription, Context, DescriptionContext, Keystroke, Trigger};
use warpui::{AppContext, Entity, SingletonEntity};

/// A removed shortcut in the file (Warp's `none`).
pub const REMOVED: &str = "none";

/// Written at the top of the file.
const HEADER: &str = "# MatterLite keyboard shortcuts: a shortcut's name and its keys (\"none\" \
                      removes them).\n# Settings > Keyboard shortcuts writes this file; edits \
                      here apply at once.\n";

/// The Keyboard shortcuts page's groups, in its order. A binding without a group is listed
/// under [`group::TEXT_EDITING`] (the editor's, from Warp).
pub mod group {
    pub const WINDOW: &str = "Window";
    pub const TABS: &str = "Tabs";
    pub const PANES: &str = "Split panes";
    pub const CHATS: &str = "Chats";
    pub const CHAT: &str = "Chat";
    pub const CALENDAR: &str = "Calendar";
    pub const FILE_VIEWER: &str = "File viewer";
    pub const TEXT_EDITING: &str = "Text editing";
}

pub const GROUPS: [&str; 8] = [
    group::WINDOW,
    group::TABS,
    group::PANES,
    group::CHATS,
    group::CHAT,
    group::CALENDAR,
    group::FILE_VIEWER,
    group::TEXT_EDITING,
];

/// Names whose keys are shown outside the Shortcuts page (menus and tooltips).
pub const SWITCHER: &str = "chats:switcher";
pub const TOOL_PANEL: &str = "window:toggle_tool_panel";
pub const SETTINGS: &str = "window:settings";
pub const THEMES: &str = "window:themes";
pub const SHOW_ACCOUNT: [&str; 9] = [
    "window:show_account_1",
    "window:show_account_2",
    "window:show_account_3",
    "window:show_account_4",
    "window:show_account_5",
    "window:show_account_6",
    "window:show_account_7",
    "window:show_account_8",
    "window:show_account_9",
];
pub const GO_TO_TAB: [&str; 9] = [
    "tabs:go_to_1",
    "tabs:go_to_2",
    "tabs:go_to_3",
    "tabs:go_to_4",
    "tabs:go_to_5",
    "tabs:go_to_6",
    "tabs:go_to_7",
    "tabs:go_to_8",
    "tabs:go_to_9",
];

/// A shortcut's description as written: Warp's [`BindingDescription::new`] makes it Title Case.
pub fn described(text: impl Into<String>) -> BindingDescription {
    BindingDescription::new_preserve_case(text)
}

/// Warp's Title Case descriptions (the editor's) in sentence case: "Select One Word to the
/// Left" as "Select one word to the left". Words with capitals inside ("IME") stay.
fn sentence_case(text: &str) -> String {
    text.split(' ')
        .enumerate()
        .map(|(index, word)| {
            let inner_capitals = word.chars().skip(1).any(char::is_uppercase);
            if index == 0 || inner_capitals {
                word.to_owned()
            } else {
                word.to_lowercase()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Where a binding works, for conflicts: bindings in scopes that are active at the same time
/// can't share keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The workspace and the root view: everywhere in the window.
    Global,
    Chat,
    Calendar,
    FileViewer,
    TextEditing,
}

impl Scope {
    pub fn of(group: &str) -> Self {
        match group {
            group::CHAT => Self::Chat,
            group::CALENDAR => Self::Calendar,
            group::FILE_VIEWER => Self::FileViewer,
            group::TEXT_EDITING => Self::TextEditing,
            _ => Self::Global,
        }
    }

    /// Both can be active at once: one is everywhere, or one holds the other (a chat's
    /// composer, a file viewer's find box).
    fn overlaps(self, other: Self) -> bool {
        use Scope::*;
        self == other
            || self == Global
            || other == Global
            || matches!(
                (self, other),
                (Chat, TextEditing)
                    | (TextEditing, Chat)
                    | (FileViewer, TextEditing)
                    | (TextEditing, FileViewer)
            )
    }
}

/// The file's state; emits [`KeybindingsEvent::Changed`] when the keys change.
pub struct Keybindings {
    /// `None`: nothing is read or saved (tests).
    path: Option<PathBuf>,
    /// Why the file, or some of its entries, couldn't be used.
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeybindingsEvent {
    Changed,
}

impl Entity for Keybindings {
    type Event = KeybindingsEvent;
}

impl SingletonEntity for Keybindings {}

impl Keybindings {
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Why the file, or some of its entries, couldn't be used.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// Registers the model and applies `keybindings.yaml`. Call once every binding is registered.
pub fn init(app: &mut AppContext) {
    init_with(app, Some(warp_core::paths::keybindings_file_path()));
}

/// [`init`] with another file, or none.
pub fn init_with(app: &mut AppContext, path: Option<PathBuf>) {
    app.add_singleton_model(move |_| Keybindings { path, error: None });
    reload(app);
}

/// Re-reads the file and applies it: the shortcuts it names get its keys, the others their
/// defaults. A file that doesn't parse leaves the keys as they are.
pub fn reload(app: &mut AppContext) {
    if !app.has_singleton_model::<Keybindings>() {
        return;
    }
    let Some(path) = Keybindings::as_ref(app).path.clone() else {
        return;
    };
    let error = match read(&path) {
        Ok(entries) => {
            let problems = apply(app, &entries);
            for problem in &problems {
                log::warn!("{}: {problem}", path.display());
            }
            (!problems.is_empty())
                .then(|| format!("keybindings.yaml: couldn't use {}", problems.join("; ")))
        }
        Err(err) => {
            log::error!(
                "{} could not be read; keeping the current shortcuts: {err}",
                path.display()
            );
            Some(format!(
                "keybindings.yaml has an error, so the shortcuts stay as they were until it is \
                 fixed: {err}"
            ))
        }
    };
    Keybindings::handle(app).update(app, |keybindings, ctx| {
        keybindings.error = error;
        ctx.emit(KeybindingsEvent::Changed);
    });
}

/// Puts the entries' keys on the shortcuts they name, the defaults on the others. Returns the
/// entries that couldn't be used.
fn apply(app: &mut AppContext, entries: &BTreeMap<String, String>) -> Vec<String> {
    let mut names: Vec<&'static str> = app.editable_bindings().map(|lens| lens.name).collect();
    names.sort_unstable();
    names.dedup();
    let mut problems = Vec::new();
    for name in &names {
        match entries.get(*name).map(|keys| parse_trigger(keys)) {
            None => app.remove_custom_trigger(name),
            Some(Ok(trigger)) => app.set_custom_trigger((*name).to_owned(), trigger),
            Some(Err(err)) => {
                problems.push(format!("{name}: {err}"));
                app.remove_custom_trigger(name);
            }
        }
    }
    for name in entries.keys() {
        if names.binary_search(&name.as_str()).is_err() {
            problems.push(format!("{name}: no such shortcut"));
        }
    }
    problems
}

/// Gives the shortcut new keys (`None` removes them) and saves them. Keys equal to the
/// default are saved as no entry. Fails, changing nothing, when the file can't be written.
pub fn set(app: &mut AppContext, name: &str, keys: Option<Keystroke>) -> Result<(), String> {
    let trigger = keys.map_or(Trigger::Empty, |keys| Trigger::Keystrokes(vec![keys]));
    let entry =
        (default_trigger(app, name).as_ref() != Some(&trigger)).then(|| persisted(&trigger));
    save(app, name, entry.as_deref())?;
    if entry.is_some() {
        app.set_custom_trigger(name.to_owned(), trigger);
    } else {
        app.remove_custom_trigger(name);
    }
    changed(app);
    Ok(())
}

/// Gives the shortcut its default keys again.
pub fn reset(app: &mut AppContext, name: &str) -> Result<(), String> {
    save(app, name, None)?;
    app.remove_custom_trigger(name);
    changed(app);
    Ok(())
}

fn changed(app: &mut AppContext) {
    if app.has_singleton_model::<Keybindings>() {
        Keybindings::handle(app).update(app, |_, ctx| ctx.emit(KeybindingsEvent::Changed));
    }
}

/// Writes the shortcut's entry (`None` removes it), keeping the file's other entries.
fn save(app: &AppContext, name: &str, entry: Option<&str>) -> Result<(), String> {
    if !app.has_singleton_model::<Keybindings>() {
        return Ok(());
    }
    let Some(path) = Keybindings::as_ref(app).path.clone() else {
        return Ok(());
    };
    let mut entries = read(&path).map_err(|err| {
        format!(
            "{} has an error, so it wasn't changed: {err}",
            path.display()
        )
    })?;
    match entry {
        Some(keys) => entries.insert(name.to_owned(), keys.to_owned()),
        None => entries.remove(name),
    };
    let text = format_file(&entries);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("Couldn't save the shortcut: {err}"))?;
    }
    std::fs::write(&path, text).map_err(|err| format!("Couldn't save the shortcut: {err}"))?;
    log::info!("Saved shortcut {name} to {}", path.display());
    Ok(())
}

/// The file's entries; none when it doesn't exist.
fn read(path: &Path) -> Result<BTreeMap<String, String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_file(&text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(err) => Err(err.to_string()),
    }
}

/// The entries of a `keybindings.yaml`. Empty or only comments: none.
pub fn parse_file(text: &str) -> Result<BTreeMap<String, String>, String> {
    let blank = text
        .lines()
        .map(str::trim)
        .all(|line| line.is_empty() || line.starts_with('#') || line == "---");
    if blank {
        return Ok(BTreeMap::new());
    }
    serde_yaml::from_str(text).map_err(|err| err.to_string())
}

/// The file for these entries: the header, then the entries sorted by name.
pub fn format_file(entries: &BTreeMap<String, String>) -> String {
    let mut text = HEADER.to_owned();
    for (name, keys) in entries {
        // Both quoted: keys like `[` or `ctrl-#` mean something else in YAML.
        text.push_str(&format!("{name:?}: {keys:?}\n"));
    }
    text
}

/// An entry's keys: `none`, or keystrokes separated by spaces (`ctrl-k ctrl-s`).
pub fn parse_trigger(text: &str) -> Result<Trigger, String> {
    let text = text.trim();
    if text == REMOVED {
        return Ok(Trigger::Empty);
    }
    let keystrokes = text
        .split_whitespace()
        .map(|source| {
            Keystroke::parse(normalize(source)).map_err(|err| format!("{err} in \"{text}\""))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if keystrokes.is_empty() {
        return Err("no keys".to_owned());
    }
    Ok(Trigger::Keystrokes(keystrokes))
}

/// A letter is upper case with Shift and lower case without, as the keymap expects (it rejects
/// `shift-k`), so either spelling works in the file.
fn normalize(source: &str) -> String {
    let shift = source.split('-').any(|part| part == "shift");
    match source.rsplit_once('-') {
        Some((mods, key)) if key.chars().count() == 1 && key.chars().all(char::is_alphabetic) => {
            let key = if shift {
                key.to_uppercase()
            } else {
                key.to_lowercase()
            };
            format!("{mods}-{key}")
        }
        None if source.chars().count() == 1 && source.chars().all(char::is_alphabetic) => {
            source.to_lowercase()
        }
        _ => source.to_owned(),
    }
}

/// How the keys are written in the file.
pub fn persisted(trigger: &Trigger) -> String {
    match trigger {
        Trigger::Keystrokes(keys) if !keys.is_empty() => keys
            .iter()
            .map(Keystroke::normalized)
            .collect::<Vec<_>>()
            .join(" "),
        _ => REMOVED.to_owned(),
    }
}

/// The shortcut's default trigger.
fn default_trigger(app: &AppContext, name: &str) -> Option<Trigger> {
    app.editable_bindings()
        .find(|lens| lens.name == name)
        .map(|lens| lens.original_trigger.unwrap_or(lens.trigger).clone())
}

/// The keys of a trigger, if it has any.
fn trigger_keys(trigger: &Trigger) -> Option<Vec<Keystroke>> {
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

/// A shortcut as the Shortcuts page lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shortcut {
    pub name: &'static str,
    pub description: String,
    pub group: &'static str,
    pub keys: Option<Vec<Keystroke>>,
    pub default_keys: Option<Vec<Keystroke>>,
}

impl Shortcut {
    pub fn is_default(&self) -> bool {
        self.keys == self.default_keys
    }

    pub fn scope(&self) -> Scope {
        Scope::of(self.group)
    }
}

/// Every editable shortcut once (a name registered for several views is listed once), by
/// group in [`GROUPS`] order, then in the order they were registered.
pub fn shortcuts(app: &AppContext) -> Vec<Shortcut> {
    let mut lenses: Vec<_> = app.editable_bindings().collect();
    lenses.sort_by_key(|lens| lens.id);
    let mut seen = std::collections::HashSet::new();
    let mut list: Vec<Shortcut> = lenses
        .into_iter()
        .filter(|lens| seen.insert(lens.name))
        .map(|lens| Shortcut {
            name: lens.name,
            // MatterLite's have a group and their own case; Warp's editor ones are Title Case.
            description: {
                let text = lens.description.in_context(DescriptionContext::Default);
                match lens.group {
                    Some(_) => text.to_owned(),
                    None => sentence_case(text),
                }
            },
            group: lens.group.unwrap_or(group::TEXT_EDITING),
            keys: trigger_keys(lens.trigger),
            default_keys: trigger_keys(lens.original_trigger.unwrap_or(lens.trigger)),
        })
        .collect();
    list.sort_by_key(|shortcut| {
        GROUPS
            .iter()
            .position(|group| *group == shortcut.group)
            .unwrap_or(GROUPS.len())
    });
    list
}

/// The other shortcuts that `keys` would clash with if `name` had them: same keys (or one a
/// chord starting with the other) where both work at once. Two shortcuts both on their default
/// keys don't clash: an inner one taking an outer one's keys is by design (the Calendar's
/// Ctrl+= zooms the Calendar, not the window).
pub fn conflicts<'a>(
    shortcuts: &'a [Shortcut],
    name: &str,
    keys: &[Keystroke],
) -> Vec<&'a Shortcut> {
    let Some(this) = shortcuts.iter().find(|shortcut| shortcut.name == name) else {
        return Vec::new();
    };
    let default = this.default_keys.as_deref() == Some(keys);
    shortcuts
        .iter()
        .filter(|other| other.name != name)
        .filter(|other| other.scope().overlaps(this.scope()))
        .filter(|other| !(default && other.is_default()))
        .filter(|other| {
            other
                .keys
                .as_deref()
                .is_some_and(|theirs| clash(theirs, keys))
        })
        .collect()
}

/// The keys text fields keep for themselves: the editor's fixed bindings (outside Vim and an
/// open IME), such as Enter, Shift+Enter and Ctrl+Shift+Enter (send) in the message field. A
/// shortcut on one of them doesn't work while a text field has the keyboard, as the message
/// field has in a chat.
pub fn field_keys(app: &AppContext) -> Vec<Vec<Keystroke>> {
    let field = Context {
        set: ["EditorView"].into_iter().collect(),
        map: Default::default(),
    };
    let mut keys: Vec<Vec<Keystroke>> = Vec::new();
    for lens in app.get_key_bindings() {
        // Fixed bindings are the unnamed ones.
        if !lens.name.is_empty() || !lens.in_context(&field) {
            continue;
        }
        if let Some(found) = trigger_keys(lens.trigger)
            && !keys.contains(&found)
        {
            keys.push(found);
        }
    }
    keys
}

/// Whether `keys`, given to the shortcut `name`, are keys a text field keeps (see
/// [`field_keys`]) where that shortcut works. As with [`conflicts`], a shortcut on its default
/// keys is never flagged.
pub fn takes_field_keys(
    shortcuts: &[Shortcut],
    field_keys: &[Vec<Keystroke>],
    name: &str,
    keys: &[Keystroke],
) -> bool {
    let Some(this) = shortcuts.iter().find(|shortcut| shortcut.name == name) else {
        return false;
    };
    this.default_keys.as_deref() != Some(keys)
        && this.scope().overlaps(Scope::TextEditing)
        && field_keys.iter().any(|theirs| clash(theirs, keys))
}

/// The same keys, or one is a chord that starts with the other.
fn clash(a: &[Keystroke], b: &[Keystroke]) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

#[cfg(test)]
#[path = "keybindings_tests.rs"]
mod tests;
