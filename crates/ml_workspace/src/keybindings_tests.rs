// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::BTreeMap;

use warpui::keymap::{EditableBinding, Keystroke, Trigger};
use warpui::{App, AppContext};
use warpui_extras::user_preferences::in_memory::InMemoryPreferences;

use super::*;

fn keys(text: &str) -> Vec<Keystroke> {
    text.split_whitespace()
        .map(|key| Keystroke::parse(key).unwrap())
        .collect()
}

fn entries(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, keys)| ((*name).to_owned(), (*keys).to_owned()))
        .collect()
}

#[test]
fn triggers_parse_as_warp_writes_them() {
    assert_eq!(
        parse_trigger("ctrl-k").unwrap(),
        Trigger::Keystrokes(keys("ctrl-k"))
    );
    assert_eq!(
        parse_trigger(" ctrl-k  ctrl-s ").unwrap(),
        Trigger::Keystrokes(keys("ctrl-k ctrl-s"))
    );
    assert_eq!(parse_trigger("none").unwrap(), Trigger::Empty);
    assert!(parse_trigger("ctrl-nokey").is_err());
    assert!(parse_trigger("").is_err());
}

#[test]
fn a_letter_takes_the_case_its_shift_says() {
    // The keymap wants `shift-K` and `ctrl-k`; the file may say either.
    assert_eq!(
        parse_trigger("ctrl-shift-k").unwrap(),
        Trigger::Keystrokes(keys("ctrl-shift-K"))
    );
    assert_eq!(
        parse_trigger("ctrl-K").unwrap(),
        Trigger::Keystrokes(keys("ctrl-k"))
    );
    assert_eq!(parse_trigger("G").unwrap(), Trigger::Keystrokes(keys("g")));
}

#[test]
fn the_file_round_trips_with_awkward_keys() {
    let written = entries(&[
        ("chats:switcher", "ctrl-shift-|"),
        ("window:themes", "none"),
        ("calendar:today", "["),
        ("tabs:new", "ctrl-#"),
        ("tabs:close", "ctrl-\\"),
    ]);
    let text = format_file(&written);
    assert!(text.starts_with("# MatterLite keyboard shortcuts"));
    assert_eq!(parse_file(&text).unwrap(), written);
}

#[test]
fn an_empty_file_or_only_comments_has_no_entries() {
    assert!(parse_file("").unwrap().is_empty());
    assert!(parse_file("# nothing yet\n\n---\n").unwrap().is_empty());
    assert!(
        parse_file(&format_file(&BTreeMap::new()))
            .unwrap()
            .is_empty()
    );
    assert!(parse_file("\"tabs:new\": [unclosed").is_err());
}

#[test]
fn removed_keys_are_written_as_none() {
    assert_eq!(persisted(&Trigger::Empty), "none");
    assert_eq!(
        persisted(&Trigger::Keystrokes(keys("ctrl-k ctrl-shift-S"))),
        "ctrl-k ctrl-shift-S"
    );
}

#[test]
fn labels_read_like_the_menus() {
    let label = |text: &str, mac| keystroke_label(&keys(text)[0], mac);
    assert_eq!(label("ctrl-shift-|", false), "Ctrl+Shift+\\");
    assert_eq!(label("ctrl-alt-shift-T", false), "Ctrl+Alt+Shift+T");
    assert_eq!(label("alt-pageup", false), "Alt+PgUp");
    assert_eq!(label("ctrl-,", false), "Ctrl+,");
    assert_eq!(label("alt-up", false), "Alt+↑");
    assert_eq!(label("escape", false), "Esc");
    assert_eq!(label("shift-f3", false), "Shift+F3");
    assert_eq!(label("cmd-k", true), "⌘K");
    assert_eq!(label("cmd-ctrl-t", true), "⌃⌘T");
    // The platform's own way: symbols on macOS.
    let chord = if cfg!(target_os = "macos") {
        "⌃K ⌃S"
    } else {
        "Ctrl+K Ctrl+S"
    };
    assert_eq!(keys_label(&keys("ctrl-k ctrl-s")), chord);
}

fn shortcut(name: &'static str, group: &'static str, now: &str, default: &str) -> Shortcut {
    let to_keys = |text: &str| (!text.is_empty()).then(|| keys(text));
    Shortcut {
        name,
        description: name.to_owned(),
        group,
        keys: to_keys(now),
        default_keys: to_keys(default),
    }
}

fn names(found: Vec<&Shortcut>) -> Vec<&str> {
    found.into_iter().map(|shortcut| shortcut.name).collect()
}

#[test]
fn conflicts_need_both_scopes_active_at_once() {
    let list = [
        shortcut("switcher", group::CHATS, "ctrl-k", "ctrl-k"),
        shortcut("tabs", group::TABS, "ctrl-t", "ctrl-t"),
        shortcut("segment", group::CHAT, "alt-pageup", "alt-pageup"),
        shortcut("marked", group::CALENDAR, "alt-pageup", "alt-pageup"),
        shortcut("bold", group::TEXT_EDITING, "ctrl-b", "ctrl-b"),
        shortcut("find", group::FILE_VIEWER, "ctrl-f", "ctrl-f"),
    ];
    // Window-wide keys clash with every scope.
    assert_eq!(
        names(conflicts(&list, "tabs", &keys("ctrl-k"))),
        ["switcher"]
    );
    assert_eq!(names(conflicts(&list, "tabs", &keys("ctrl-b"))), ["bold"]);
    assert_eq!(names(conflicts(&list, "tabs", &keys("ctrl-f"))), ["find"]);
    // The chat and the Calendar are never active together.
    assert!(conflicts(&list, "segment", &keys("alt-pageup")).is_empty());
    // A chat's composer is inside the chat; the Calendar has none.
    assert_eq!(
        names(conflicts(&list, "segment", &keys("ctrl-b"))),
        ["bold"]
    );
    assert!(conflicts(&list, "marked", &keys("ctrl-b")).is_empty());
    // A chord clashes with its first keys.
    assert_eq!(
        names(conflicts(&list, "tabs", &keys("ctrl-k ctrl-s"))),
        ["switcher"]
    );
    assert!(conflicts(&list, "tabs", &keys("ctrl-j")).is_empty());
}

#[test]
fn defaults_shadowing_each_other_are_by_design() {
    let mut list = vec![
        shortcut("window_zoom", group::WINDOW, "ctrl-=", "ctrl-="),
        shortcut("calendar_zoom", group::CALENDAR, "ctrl-=", "ctrl-="),
    ];
    assert!(conflicts(&list, "calendar_zoom", &keys("ctrl-=")).is_empty());
    // A changed key taking another's is flagged, both ways.
    list[1] = shortcut("calendar_zoom", group::CALENDAR, "ctrl-k", "ctrl-=");
    list.push(shortcut("switcher", group::CHATS, "ctrl-k", "ctrl-k"));
    assert_eq!(
        names(conflicts(&list, "calendar_zoom", &keys("ctrl-k"))),
        ["switcher"]
    );
    assert_eq!(
        names(conflicts(&list, "switcher", &keys("ctrl-k"))),
        ["calendar_zoom"]
    );
}

#[derive(Debug)]
struct Pressed;

fn register(app: &mut AppContext) {
    app.register_editable_bindings([
        EditableBinding::new("test:one", "First", Pressed)
            .with_group(group::CHATS)
            .with_key_binding("ctrl-j"),
        EditableBinding::new("test:two", "Second", Pressed)
            .with_group(group::TABS)
            .with_key_binding("alt-pageup"),
        EditableBinding::new("test:editor", "Edit", Pressed).with_key_binding("ctrl-b"),
    ]);
}

#[test]
fn the_file_sets_keys_and_unnamed_shortcuts_keep_their_defaults() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keybindings.yaml");
        std::fs::write(
            &path,
            "\"test:one\": ctrl-shift-y\n\"test:editor\": none\n\"test:gone\": ctrl-q\n",
        )
        .unwrap();
        app.update(register);
        app.update(|ctx| init_with(ctx, Some(path.clone())));
        app.read(|ctx| {
            assert_eq!(keys_of(ctx, "test:one"), Some(keys("ctrl-shift-Y")));
            assert_eq!(keys_of(ctx, "test:two"), Some(keys("alt-pageup")));
            assert_eq!(keys_of(ctx, "test:editor"), None);
            let shown = if cfg!(target_os = "macos") {
                "⌥PgUp"
            } else {
                "Alt+PgUp"
            };
            assert_eq!(label(ctx, "test:two").as_deref(), Some(shown));
            // An entry for a shortcut that doesn't exist is reported.
            let error = Keybindings::as_ref(ctx).error().unwrap().to_owned();
            assert!(error.contains("test:gone: no such shortcut"), "{error}");
            let list = shortcuts(ctx);
            let groups: Vec<&str> = list.iter().map(|shortcut| shortcut.group).collect();
            assert_eq!(groups, [group::TABS, group::CHATS, group::TEXT_EDITING]);
            assert!(!list[1].is_default());
            assert!(list[0].is_default());
        });
    });
}

fn keys_of(app: &AppContext, name: &str) -> Option<Vec<Keystroke>> {
    super::keys(app, name)
}

#[test]
fn changes_are_saved_and_the_defaults_are_no_entry() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config").join("keybindings.yaml");
        app.update(register);
        app.update(|ctx| init_with(ctx, Some(path.clone())));
        let saved = || parse_file(&std::fs::read_to_string(&path).unwrap()).unwrap();

        app.update(|ctx| set(ctx, "test:one", Some(keys("ctrl-shift-Y")[0].clone())))
            .unwrap();
        app.update(|ctx| set(ctx, "test:two", None)).unwrap();
        assert_eq!(
            saved(),
            entries(&[("test:one", "ctrl-shift-Y"), ("test:two", "none")])
        );
        app.read(|ctx| {
            assert_eq!(keys_of(ctx, "test:one"), Some(keys("ctrl-shift-Y")));
            assert_eq!(keys_of(ctx, "test:two"), None);
        });

        // The default keys again: the entry goes.
        app.update(|ctx| set(ctx, "test:one", Some(keys("ctrl-j")[0].clone())))
            .unwrap();
        app.update(|ctx| reset(ctx, "test:two")).unwrap();
        assert!(saved().is_empty());
        app.read(|ctx| {
            assert_eq!(keys_of(ctx, "test:one"), Some(keys("ctrl-j")));
            assert_eq!(keys_of(ctx, "test:two"), Some(keys("alt-pageup")));
        });
    });
}

#[test]
fn an_edited_file_applies_and_a_broken_one_is_left_alone() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keybindings.yaml");
        app.update(register);
        app.update(|ctx| init_with(ctx, Some(path.clone())));

        std::fs::write(&path, "\"test:two\": ctrl-alt-p\n").unwrap();
        app.update(reload);
        app.read(|ctx| {
            assert_eq!(keys_of(ctx, "test:two"), Some(keys("ctrl-alt-p")));
            assert!(Keybindings::as_ref(ctx).error().is_none());
        });

        // Broken: the keys stay, the error shows, and saving doesn't overwrite it.
        let broken = "\"test:two\": [ctrl-alt-p\n";
        std::fs::write(&path, broken).unwrap();
        app.update(reload);
        app.read(|ctx| {
            assert_eq!(keys_of(ctx, "test:two"), Some(keys("ctrl-alt-p")));
            assert!(Keybindings::as_ref(ctx).error().is_some());
        });
        let result = app.update(|ctx| set(ctx, "test:one", None));
        assert!(result.unwrap_err().contains("has an error"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        app.read(|ctx| assert_eq!(keys_of(ctx, "test:one"), Some(keys("ctrl-j"))));

        // A removed entry goes back to the default.
        std::fs::write(&path, "# empty\n").unwrap();
        app.update(reload);
        app.read(|ctx| assert_eq!(keys_of(ctx, "test:two"), Some(keys("alt-pageup"))));
    });
}

#[test]
fn the_workspace_and_editor_defaults_have_no_conflicts() {
    App::test((), |mut app| async move {
        app.add_singleton_model(|_| {
            settings::PublicPreferences::new(Box::<InMemoryPreferences>::default())
        });
        app.add_singleton_model(|_| {
            settings::PrivatePreferences::new(Box::<InMemoryPreferences>::default())
        });
        app.add_singleton_model(|_| settings::SettingsManager::default());
        app.update(ml_themes::ThemeSettings::register);
        app.update(ml_themes::display::DisplaySettings::register);
        app.update(ml_editor::init);
        app.update(crate::init);
        app.read(|ctx| {
            let list = shortcuts(ctx);
            assert!(list.iter().any(|shortcut| shortcut.name == SETTINGS));
            for shortcut in &list {
                if let Some(keys) = &shortcut.keys {
                    let found = names(conflicts(&list, shortcut.name, keys));
                    assert!(found.is_empty(), "{} clashes with {found:?}", shortcut.name);
                }
            }
            let mac = cfg!(target_os = "macos");
            let settings = if mac { "⌘," } else { "Ctrl+," };
            let panel = if mac { "⌘\\" } else { "Ctrl+Shift+\\" };
            assert_eq!(label(ctx, SETTINGS).as_deref(), Some(settings));
            assert_eq!(label(ctx, TOOL_PANEL).as_deref(), Some(panel));
        });
    });
}

#[test]
fn keys_a_text_field_keeps_are_flagged_unless_default() {
    App::test((), |mut app| async move {
        app.add_singleton_model(|_| {
            settings::PublicPreferences::new(Box::<InMemoryPreferences>::default())
        });
        app.add_singleton_model(|_| {
            settings::PrivatePreferences::new(Box::<InMemoryPreferences>::default())
        });
        app.add_singleton_model(|_| settings::SettingsManager::default());
        app.update(ml_editor::init);
        app.read(|ctx| {
            let fields = field_keys(ctx);
            let mac = cfg!(target_os = "macos");
            let send = if mac { "cmd-enter" } else { "ctrl-shift-enter" };
            let copy = if mac { "cmd-c" } else { "ctrl-c" };
            for key in ["enter", "shift-enter", send, copy] {
                let key = Keystroke::parse(key).unwrap();
                assert!(
                    fields.contains(&vec![key.clone()]),
                    "{key:?} isn't a field key"
                );
            }
            // Vim's own keys only work in Vim.
            assert!(!fields.contains(&keys("ctrl-[")));
            let list = [
                shortcut("panes:toggle_maximize", group::PANES, send, ""),
                shortcut("calendar:today", group::CALENDAR, send, ""),
                shortcut("tabs:next", group::TABS, "ctrl-pagedown", "ctrl-pagedown"),
            ];
            let takes = |name, text: &str| takes_field_keys(&list, &fields, name, &keys(text));
            assert!(takes("panes:toggle_maximize", send));
            // The Calendar holds no text field.
            assert!(!takes("calendar:today", send));
            assert!(!takes("panes:toggle_maximize", "ctrl-alt-m"));
        });
    });
}
