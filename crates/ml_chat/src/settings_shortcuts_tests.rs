// SPDX-License-Identifier: AGPL-3.0-only

use ml_workspace::keybindings::{self, group};
use warpui::platform::WindowStyle;
use warpui::{App, TypedActionView as _};

use super::*;
use crate::settings_pages::SettingsPage;
use crate::settings_view::SettingsView;

fn keys(text: &str) -> Vec<Keystroke> {
    text.split_whitespace()
        .map(|key| Keystroke::parse(key).unwrap())
        .collect()
}

fn shortcut(description: &str, group: &'static str, now: &str) -> Shortcut {
    Shortcut {
        name: "test:shortcut",
        description: description.to_owned(),
        group,
        keys: Some(keys(now)),
        default_keys: Some(keys(now)),
    }
}

#[test]
fn shortcuts_are_found_by_name_group_or_keys() {
    let switcher = shortcut("Open the chat switcher", group::CHATS, "ctrl-k");
    assert!(matches(&switcher, "switcher"));
    assert!(matches(&switcher, "CHAT open"));
    assert!(matches(&switcher, "chats"));
    assert!(matches(&switcher, "ctrl k"));
    assert!(matches(&switcher, "Ctrl+K"));
    assert!(!matches(&switcher, "ctrl j"));
    assert!(!matches(&switcher, "alt"));
    // A single character is a key, not part of a word.
    assert!(!matches(&switcher, "w"));

    let segment = shortcut("Next segment (Sense)", group::CHAT, "alt-pagedown");
    assert!(matches(&segment, "alt pgdn"));
    assert!(matches(&segment, "pagedown"));
    let panel = shortcut("Show or hide the tool panel", group::WINDOW, "ctrl-shift-|");
    assert!(matches(&panel, "ctrl shift \\"));
}

/// Every binding MatterLite registers, as the app does.
fn register_all(app: &mut App) {
    let dir = tempfile::tempdir().unwrap();
    crate::settings_pages::tests::initialize_app(app, &dir.path().join("settings.toml"));
    app.update(ml_workspace::init);
    app.update(crate::root_view::init);
    app.update(crate::channel_view::init);
    app.update(crate::channel_pane::init);
    app.update(crate::activity_pane::init);
    app.update(crate::chats_view::init);
    app.update(crate::files_pane::init);
    app.update(crate::search_pane::init);
    app.update(crate::composer_view::init);
    app.update(crate::history_pane::init);
    app.update(crate::edit_history::init);
    app.update(crate::settings_view::init);
    app.update(ml_file_views::init);
}

#[test]
fn the_default_shortcuts_have_no_conflicts() {
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            for name in [
                keybindings::SWITCHER,
                "window:zoom_in",
                "chat:jump_to_newest",
                "calendar:go_to_date",
                "file_viewer:find",
            ] {
                assert!(list.iter().any(|shortcut| shortcut.name == name), "{name}");
            }
            for shortcut in &list {
                if let Some(keys) = &shortcut.keys {
                    let found: Vec<_> = keybindings::conflicts(&list, shortcut.name, keys)
                        .into_iter()
                        .map(|other| other.name)
                        .collect();
                    assert!(found.is_empty(), "{} clashes with {found:?}", shortcut.name);
                }
            }
            // Each group shows, in the page's order.
            let mut groups: Vec<&str> = list.iter().map(|shortcut| shortcut.group).collect();
            groups.dedup();
            assert_eq!(groups, keybindings::GROUPS);
        });
    });
}

#[test]
fn a_recorded_key_is_saved_and_esc_cancels() {
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.add_singleton_model(|_| Appearance::mock());
        let (window, view) = app.add_window(WindowStyle::NotStealFocus, SettingsView::new);
        let act = |app: &mut App, action: SettingsViewAction| {
            view.update(app, |view, ctx| view.handle_action(&action, ctx))
        };
        view.update(&mut app, |view, ctx| {
            view.select_page(SettingsPage::Shortcuts, ctx)
        });
        // Keys nothing has on any platform (macOS's editor has Ctrl+Shift+P, for instance).
        let switcher = keybindings::SWITCHER;

        act(&mut app, SettingsViewAction::RecordShortcut(switcher));
        assert!(!app.key_bindings_dispatching_enabled(window));
        act(
            &mut app,
            SettingsViewAction::ShortcutKey(keys("ctrl-shift-f9")[0].clone()),
        );
        act(&mut app, SettingsViewAction::Shortcut(ShortcutChoice::Save));
        assert!(app.key_bindings_dispatching_enabled(window));
        app.read(|ctx| {
            assert_eq!(
                keybindings::keys(ctx, switcher),
                Some(keys("ctrl-shift-f9"))
            );
            assert_eq!(
                crate::settings_pages::match_count(SettingsPage::Shortcuts, "ctrl shift f9", ctx),
                1
            );
        });

        // Esc ends the recording and changes nothing.
        act(&mut app, SettingsViewAction::RecordShortcut(switcher));
        act(
            &mut app,
            SettingsViewAction::ShortcutKey(keys("ctrl-j")[0].clone()),
        );
        act(
            &mut app,
            SettingsViewAction::ShortcutKey(keys("escape")[0].clone()),
        );
        assert!(app.key_bindings_dispatching_enabled(window));
        view.read(&app, |view, _| assert!(view.shortcuts.recording.is_none()));
        app.read(|ctx| {
            assert_eq!(
                keybindings::keys(ctx, switcher),
                Some(keys("ctrl-shift-f9"))
            )
        });

        // Clear, then Default.
        act(&mut app, SettingsViewAction::RecordShortcut(switcher));
        act(
            &mut app,
            SettingsViewAction::Shortcut(ShortcutChoice::Clear),
        );
        app.read(|ctx| assert_eq!(keybindings::keys(ctx, switcher), None));
        act(&mut app, SettingsViewAction::RecordShortcut(switcher));
        act(
            &mut app,
            SettingsViewAction::Shortcut(ShortcutChoice::Default),
        );
        app.read(|ctx| assert_eq!(keybindings::keys(ctx, switcher), Some(keys("cmdorctrl-k"))));

        // Leaving the page ends a recording too.
        act(&mut app, SettingsViewAction::RecordShortcut(switcher));
        view.update(&mut app, |view, ctx| {
            view.select_page(SettingsPage::Appearance, ctx)
        });
        assert!(app.key_bindings_dispatching_enabled(window));
    });
}

#[test]
fn the_composer_buttons_have_shortcuts_attach_on_ctrl_u() {
    // ReportedIssues.md COMP-004: listed on the Shortcuts page, Attach files with the webapp's key
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            let find = |name: &str| list.iter().find(|shortcut| shortcut.name == name).cloned();
            let attach = find(crate::composer_view::ATTACH_FILES).unwrap();
            assert_eq!(attach.group, group::CHAT);
            assert_eq!(attach.default_keys, Some(keys("cmdorctrl-u")));
            let new_file = find(crate::composer_view::NEW_TEXT_FILE).unwrap();
            assert_eq!(new_file.keys, None);
        });
    });
}

#[test]
fn the_chat_buttons_have_shortcuts_without_keys() {
    // ReportedIssues.md UI-002 step 3
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            for name in [
                "chat:toggle_follow",
                "chat:open_thread_beside",
                "chat:open_thread_in_tab",
                "chat:jump_to_day",
                "chat:jump_to_segment",
                // the send button's schedule menu (COMP-003 step 4)
                crate::composer_view::SCHEDULE_MESSAGE,
            ] {
                let shortcut = list.iter().find(|shortcut| shortcut.name == name);
                let shortcut = shortcut.unwrap_or_else(|| panic!("{name}"));
                assert_eq!(shortcut.group, group::CHAT);
                assert_eq!(shortcut.default_keys, None, "{name}");
            }
        });
    });
}

#[test]
fn the_tool_panel_pages_buttons_have_shortcuts_without_keys() {
    // ReportedIssues.md UI-002 step 4a
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            let find = |name: &str| {
                list.iter()
                    .find(|shortcut| shortcut.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
                    .clone()
            };
            for name in [
                "channel_page:show_info",
                "channel_page:show_bookmarks",
                "channel_page:favorite",
                "channel_page:mute",
                "channel_page:copy_link",
                "channel_page:leave",
                "channel_page:add_link",
                "channel_page:attach_file",
                "activity_page:show_threads",
                "activity_page:show_scheduled",
            ] {
                let shortcut = find(name);
                assert_eq!(shortcut.group, group::TOOL_PANEL, "{name}");
                assert_eq!(shortcut.default_keys, None, "{name}");
            }
            assert_eq!(find("chats:team_menu").group, group::CHATS);
        });
    });
}

#[test]
fn the_files_and_search_pages_have_shortcuts_regex_and_case_with_keys() {
    // ReportedIssues.md UI-002 step 4b: Alt+R and Alt+C as in VS Code, the rest without keys
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            let find = |name: &str| {
                list.iter()
                    .find(|shortcut| shortcut.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
                    .clone()
            };
            let (regex, case) = if cfg!(target_os = "macos") {
                ("cmd-alt-r", "cmd-alt-c")
            } else {
                ("alt-r", "alt-c")
            };
            assert_eq!(find("files_page:regex").default_keys, Some(keys(regex)));
            assert_eq!(
                find("files_page:case_sensitive").default_keys,
                Some(keys(case))
            );
            for name in [
                "files_page:match_names",
                "files_page:match_content",
                "files_page:active_chat",
                "files_page:show_images",
                "files_page:download_remaining",
                "files_page:search_server",
                "search_page:all_teams",
                "search_page:show_files",
                "search_page:spreadsheets",
            ] {
                let shortcut = find(name);
                assert_eq!(shortcut.group, group::TOOL_PANEL, "{name}");
                assert_eq!(shortcut.default_keys, None, "{name}");
            }
        });
    });
}

#[test]
fn the_history_page_has_shortcuts_regex_and_case_with_keys() {
    // ReportedIssues.md UI-002 step 4c
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            let find = |name: &str| {
                list.iter()
                    .find(|shortcut| shortcut.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
                    .clone()
            };
            let regex = if cfg!(target_os = "macos") {
                "cmd-alt-r"
            } else {
                "alt-r"
            };
            assert_eq!(find("history_page:regex").default_keys, Some(keys(regex)));
            for name in [
                "history_page:match_messages",
                "history_page:filter_chat",
                "history_page:outline",
                "history_page:calendar",
                "history_page:show_menu",
                "history_page:clear_dates",
                "history_page:focus_menu",
                "history_page:next_in_focus",
                "history_page:load_older",
                "history_page:search_server",
                "history_page:reanalyse",
                "history_page:allow_model",
                "history_page:set_up_model",
            ] {
                let shortcut = find(name);
                assert_eq!(shortcut.group, group::TOOL_PANEL, "{name}");
                assert_eq!(shortcut.default_keys, None, "{name}");
            }
        });
    });
}

#[test]
fn the_tab_bar_and_window_buttons_have_shortcuts_without_keys() {
    // ReportedIssues.md UI-002 step 5
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            for name in [
                keybindings::SETTINGS_MENU,
                keybindings::ACCOUNT_MENU,
                "window:minimize",
                "window:maximize",
            ] {
                let shortcut = list.iter().find(|shortcut| shortcut.name == name);
                let shortcut = shortcut.unwrap_or_else(|| panic!("{name}"));
                assert_eq!(shortcut.group, group::WINDOW, "{name}");
                assert_eq!(shortcut.default_keys, None, "{name}");
            }
        });
    });
}

#[test]
fn every_calendar_level_has_a_shortcut_week_on_ctrl_0() {
    // ReportedIssues.md UI-002 step 8: the level buttons' shortcuts
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            let find = |name: &str| {
                list.iter()
                    .find(|shortcut| shortcut.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
                    .clone()
            };
            assert_eq!(
                find("calendar:week_level").default_keys,
                Some(keys("cmdorctrl-0"))
            );
            for name in [
                "calendar:month_level",
                "calendar:year_level",
                "calendar:all_level",
            ] {
                let shortcut = find(name);
                assert_eq!(shortcut.group, group::CALENDAR, "{name}");
                assert_eq!(shortcut.default_keys, None, "{name}");
            }
        });
    });
}

#[test]
fn a_messages_buttons_and_the_chats_copy_and_save_have_shortcuts() {
    // ReportedIssues.md CHAT-004: copy and save on their keys; a message's own buttons
    // (UI-002) without keys, to be given some on the page
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            let find = |name: &str| {
                list.iter()
                    .find(|shortcut| shortcut.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
                    .clone()
            };
            assert_eq!(find("chat:copy").default_keys, Some(keys("cmdorctrl-c")));
            assert_eq!(find("chat:save").default_keys, Some(keys("cmdorctrl-s")));
            for name in [
                "chat:message_react",
                "chat:message_reply",
                "chat:message_more",
                "chat:message_quick_reaction_1",
                "chat:message_quick_reaction_2",
                "chat:message_quick_reaction_3",
            ] {
                let shortcut = find(name);
                assert_eq!(shortcut.group, group::CHAT, "{name}");
                assert_eq!(shortcut.default_keys, None, "{name}");
                assert!(shortcut.description.contains("selected message"), "{name}");
            }
        });
    });
}

#[test]
fn the_formatting_shortcuts_have_the_webapps_keys_and_reach_the_composer() {
    // ReportedIssues.md COMP-003 step 2
    App::test((), |mut app| async move {
        register_all(&mut app);
        app.read(|ctx| {
            let list = keybindings::shortcuts(ctx);
            let find = |name: &str| {
                list.iter()
                    .find(|shortcut| shortcut.name == name)
                    .unwrap_or_else(|| panic!("{name}"))
                    .clone()
            };
            assert_eq!(
                find("formatting:bold").default_keys,
                Some(keys("cmdorctrl-b"))
            );
            assert_eq!(
                find("formatting:link").default_keys,
                Some(keys("cmdorctrl-alt-k"))
            );
            assert_eq!(
                find("formatting:quote").default_keys,
                Some(keys("shift-alt-("))
            );
            assert_eq!(find("formatting:heading").default_keys, None);
            assert_eq!(find("formatting:code").group, group::TEXT_EDITING);
            // the bar's "Aa" button, and the chat passes its keys on too (step 2b)
            assert_eq!(
                find(crate::formatting_bar::TOGGLE_BAR).default_keys,
                Some(keys("cmdorctrl-alt-t"))
            );
            let toggle = keys("cmdorctrl-alt-t").remove(0);
            assert!(crate::composer_view::is_formatting_key(ctx, &toggle));
            // the emoji button's key, the webapp's, passed on too (step 3)
            let emoji = find(crate::composer_view::EMOJI_PICKER);
            assert_eq!(emoji.default_keys, Some(keys("cmdorctrl-alt-e")));
            assert_eq!(emoji.group, group::TEXT_EDITING);
            let emoji = keys("cmdorctrl-alt-e").remove(0);
            assert!(crate::composer_view::is_formatting_key(ctx, &emoji));
            // the chat passes Ctrl/Cmd+Alt keys on when they are formatting keys
            let link = keys("cmdorctrl-alt-k").remove(0);
            assert!(crate::composer_view::is_formatting_key(ctx, &link));
            let other = keys("cmdorctrl-alt-j").remove(0);
            assert!(!crate::composer_view::is_formatting_key(ctx, &other));
        });
    });
}
