// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use settings::{PrivatePreferences, PublicPreferences, SettingsManager};
use warpui::App;
use warpui_extras::user_preferences::in_memory::InMemoryPreferences;
use warpui_extras::user_preferences::toml_backed::TomlBackedUserPreferences;

use super::*;

/// The settings groups the pages show, stored in `settings.toml` at `path`.
pub(crate) fn initialize_app(app: &mut App, path: &Path) {
    // `settings.toml` storage is behind the SettingsFile flag, as in the app.
    warp_core::features::init();
    let (public, error) = TomlBackedUserPreferences::new(path.to_path_buf());
    assert!(error.is_none());
    app.add_singleton_model(move |_| PublicPreferences::new(Box::new(public)));
    app.add_singleton_model(|_| PrivatePreferences::new(Box::<InMemoryPreferences>::default()));
    app.add_singleton_model(|_| SettingsManager::default());
    app.update(ThemeSettings::register);
    app.update(ml_themes::display::DisplaySettings::register);
    app.update(ml_editor::init);
    app.update(ChatSettings::register);
    app.update(SenseSettings::register);
    app.update(HistorySettings::register);
    app.update(crate::settings::OfflineSettings::register);
    app.update(ml_file_views::FileViewSettings::register);
    app.update(ml_workspace::tab_settings::TabSettings::register);
}

fn find_row(app: &App, page: SettingsPage, key: SettingKey) -> Row {
    app.read(|app| {
        page_sections(page, "", app)
            .into_iter()
            .flat_map(|section| section.rows)
            .find(|row| row.key == key)
            .unwrap_or_else(|| panic!("{key:?} isn't on {page:?}"))
    })
}

#[test]
fn every_page_has_settings_and_each_setting_is_on_one_page() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let mut seen = HashSet::new();
        app.read(|app| {
            // The Keyboard shortcuts page draws the shortcuts, not rows.
            for page in
                enum_iterator::all::<SettingsPage>().filter(|page| *page != SettingsPage::Shortcuts)
            {
                let sections = page_sections(page, "", app);
                assert!(!sections.is_empty(), "{page:?} is empty");
                for row in sections.into_iter().flat_map(|section| section.rows) {
                    assert!(seen.insert(row.key), "{:?} shows twice", row.key);
                }
            }
        });
    });
}

#[test]
fn a_row_says_what_settings_toml_says() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let row = find_row(&app, SettingsPage::TextEditing, SettingKey::VimMode);
        assert_eq!(
            row.description,
            "Whether Vim keybindings are enabled in the editors that support them."
        );
        let row = find_row(&app, SettingsPage::Chats, SettingKey::MaxOpenTabs);
        assert!(row.description.starts_with("How many unpinned chat tabs"));
    });
}

#[test]
fn search_finds_words_in_any_order_and_in_the_options() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        app.read(|app| {
            assert_eq!(match_count(SettingsPage::TextEditing, "vim", app), 4);
            assert_eq!(match_count(SettingsPage::Appearance, "vim", app), 0);
            // "Underline" is one of the cursor types' options.
            let sections = page_sections(SettingsPage::Appearance, "UNDERLINE", app);
            assert_eq!(sections.len(), 1);
            assert_eq!(sections[0].title, "Cursor");
            assert_eq!(sections[0].rows[0].key, SettingKey::CursorType);
            // The words may come from the label, the description and the section.
            assert_eq!(match_count(SettingsPage::Window, "icon TRAY", app), 3);
            assert_eq!(match_count(SettingsPage::Window, "close to tray", app), 1);
            for page in enum_iterator::all::<SettingsPage>() {
                assert_eq!(match_count(page, "no such setting", app), 0);
            }
        });
    });
}

#[test]
fn a_change_is_written_to_settings_toml() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);

        assert_eq!(
            app.update(|app| apply(SettingKey::VimMode, Change::Toggle, app)),
            None
        );
        let row = find_row(&app, SettingsPage::TextEditing, SettingKey::VimMode);
        assert_eq!(row.control, Control::Toggle(true));
        let file = fs::read_to_string(&path).unwrap();
        assert!(file.contains("vim_mode_enabled = true"), "{file}");

        app.update(|app| apply(SettingKey::CursorType, Change::Choose(2), app));
        let file = fs::read_to_string(&path).unwrap();
        assert!(
            file.contains("cursor_display_type = \"underline\""),
            "{file}"
        );

        app.update(|app| apply(SettingKey::WeekStart, Change::Choose(1), app));
        let row = find_row(&app, SettingsPage::Sense, SettingKey::WeekStart);
        assert_eq!(
            row.control,
            Control::Choice {
                options: vec!["Monday".into(), "Sunday".into(), "Saturday".into()],
                selected: 1,
            }
        );
    });
}

#[test]
fn numbers_step_within_their_bounds() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let tabs =
            |app: &App| match find_row(app, SettingsPage::Chats, SettingKey::MaxOpenTabs).control {
                Control::Number { value, .. } => value,
                control => panic!("{control:?}"),
            };
        let start = tabs(&app);
        app.update(|app| apply(SettingKey::MaxOpenTabs, Change::Step(true), app));
        assert_eq!(tabs(&app), start + 1);
        for _ in 0..100 {
            app.update(|app| apply(SettingKey::MaxOpenTabs, Change::Step(false), app));
        }
        assert_eq!(tabs(&app), MAX_OPEN_TABS.0);

        for _ in 0..100 {
            app.update(|app| apply(SettingKey::MapWidth, Change::Step(true), app));
        }
        let row = find_row(&app, SettingsPage::Sense, SettingKey::MapWidth);
        assert!(matches!(row.control, Control::Number { value, .. } if value == MAP_WIDTH.1));
    });
}

#[test]
fn syncing_with_the_system_offers_a_light_and_a_dark_theme() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let keys = |app: &App| -> Vec<SettingKey> {
            app.read(|app| {
                page_sections(SettingsPage::Appearance, "", app)[0]
                    .rows
                    .iter()
                    .map(|row| row.key)
                    .collect()
            })
        };
        assert_eq!(
            keys(&app),
            [
                SettingKey::Theme,
                SettingKey::SyncWithOs,
                SettingKey::EditTheme,
                SettingKey::CreateTheme,
                SettingKey::SaveThemeYaml,
                SettingKey::UploadTheme
            ]
        );
        assert_eq!(
            app.update(|app| apply(SettingKey::Theme, Change::Press, app)),
            Some(Effect::ChooseTheme(ThemeChooserMode::SystemAgnostic))
        );
        // The theme tools (M9 step 6).
        assert_eq!(
            app.update(|app| apply(SettingKey::EditTheme, Change::Press, app)),
            Some(Effect::EditTheme)
        );
        assert_eq!(
            app.update(|app| apply(SettingKey::CreateTheme, Change::Press, app)),
            Some(Effect::CreateTheme(ThemeChooserMode::SystemAgnostic))
        );

        app.update(|app| apply(SettingKey::SyncWithOs, Change::Toggle, app));
        assert_eq!(
            keys(&app),
            [
                SettingKey::SyncWithOs,
                SettingKey::LightTheme,
                SettingKey::DarkTheme,
                SettingKey::EditTheme,
                SettingKey::CreateTheme,
                SettingKey::SaveThemeYaml,
                SettingKey::UploadTheme
            ]
        );
        assert_eq!(
            app.update(|app| apply(SettingKey::DarkTheme, Change::Press, app)),
            Some(Effect::ChooseTheme(ThemeChooserMode::SystemDark))
        );
    });
}

#[test]
fn options_that_depend_on_another_setting_are_disabled_without_it() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        // Vim is off by default, the tray icon on.
        assert!(!find_row(&app, SettingsPage::TextEditing, SettingKey::VimStatusBar).enabled);
        assert!(find_row(&app, SettingsPage::Window, SettingKey::CloseToTray).enabled);
        app.update(|app| apply(SettingKey::VimMode, Change::Toggle, app));
        app.update(|app| apply(SettingKey::ShowTrayIcon, Change::Toggle, app));
        assert!(find_row(&app, SettingsPage::TextEditing, SettingKey::VimStatusBar).enabled);
        assert!(!find_row(&app, SettingsPage::Window, SettingKey::CloseToTray).enabled);
    });
}

#[test]
fn starting_in_the_tray_needs_start_at_login_and_the_tray_icon() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);
        let in_tray =
            |app: &App| find_row(app, SettingsPage::Window, SettingKey::StartInTray).enabled;
        assert_eq!(
            find_row(&app, SettingsPage::Window, SettingKey::StartAtLogin).control,
            Control::Toggle(false)
        );
        assert!(!in_tray(&app));
        app.update(|app| apply(SettingKey::StartAtLogin, Change::Toggle, app));
        assert!(in_tray(&app));
        app.update(|app| apply(SettingKey::ShowTrayIcon, Change::Toggle, app));
        assert!(!in_tray(&app));
        // The taskbar flash is on by default, on the Alerts page.
        assert_eq!(
            find_row(&app, SettingsPage::Notifications, SettingKey::FlashWindow).control,
            Control::Toggle(true)
        );
        app.update(|app| apply(SettingKey::FlashWindow, Change::Toggle, app));
        let toml = std::fs::read_to_string(&path).unwrap();
        assert!(toml.contains("start_at_login = true"), "{toml}");
        assert!(toml.contains("flash_window = false"), "{toml}");
    });
}

#[test]
fn zoom_and_the_monospace_font_are_on_the_appearance_page() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);

        // Zoom: the steps, 100 % chosen; 150 % is saved.
        let row = find_row(&app, SettingsPage::Appearance, SettingKey::Zoom);
        let Control::Choice { options, selected } = row.control else {
            panic!("{:?}", row.control);
        };
        assert_eq!(options.len(), ZOOM_LEVELS.len());
        assert_eq!(options[selected], "100% (default)");
        let index = options.iter().position(|option| option == "150%").unwrap();
        app.update(|app| apply(SettingKey::Zoom, Change::Choose(index), app));
        assert_eq!(app.read(ml_themes::display::zoom_level), 150);
        let file = fs::read_to_string(&path).unwrap();
        assert!(file.contains("zoom_level = 150"), "{file}");

        // The font: the bundled one first, then the installed ones; choosing one saves it.
        set_system_monospace_fonts(vec!["Consolas".into(), "Cascadia Mono".into()]);
        let row = find_row(&app, SettingsPage::Appearance, SettingKey::MonospaceFont);
        assert_eq!(
            row.control,
            Control::Choice {
                options: vec![
                    "Hack (bundled)".into(),
                    "Cascadia Mono".into(),
                    "Consolas".into()
                ],
                selected: 0,
            }
        );
        app.update(|app| apply(SettingKey::MonospaceFont, Change::Choose(2), app));
        let file = fs::read_to_string(&path).unwrap();
        assert!(file.contains("font_name = \"Consolas\""), "{file}");

        // The size stops at its bounds.
        for _ in 0..40 {
            app.update(|app| apply(SettingKey::MonospaceFontSize, Change::Step(true), app));
        }
        let row = find_row(
            &app,
            SettingsPage::Appearance,
            SettingKey::MonospaceFontSize,
        );
        assert!(
            matches!(row.control, Control::Number { value, .. } if value == usize::from(MONOSPACE_SIZES.1))
        );
    });
}

#[test]
fn a_zoom_level_typed_into_settings_toml_is_offered_too() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        fs::write(&path, "[appearance.window]\nzoom_level = 115\n").unwrap();
        initialize_app(&mut app, &path);
        let row = find_row(&app, SettingsPage::Appearance, SettingKey::Zoom);
        let Control::Choice { options, selected } = row.control else {
            panic!("{:?}", row.control);
        };
        assert_eq!(options.len(), ZOOM_LEVELS.len() + 1);
        assert_eq!(options[selected], "115%");
        assert_eq!(options[selected + 1], "125%");
    });
}

#[test]
fn the_sense_switch_and_the_mode_for_new_chats_are_written() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);
        let row = find_row(&app, SettingsPage::Sense, SettingKey::NewChats);
        assert_eq!(
            row.control,
            Control::Choice {
                options: chat_mode_options(),
                selected: 2,
            },
            "the embedding by default"
        );
        app.update(|app| apply(SettingKey::NewChats, Change::Choose(3), app));
        let file = fs::read_to_string(&path).unwrap();
        assert!(file.contains("new_chats = \"embedding_llm\""), "{file}");
        // Off: the mode for new chats and "Apply to all chats" are greyed out.
        app.update(|app| apply(SettingKey::SenseEnabled, Change::Toggle, app));
        let file = fs::read_to_string(&path).unwrap();
        assert!(file.contains("enabled = false"), "{file}");
        assert!(!find_row(&app, SettingsPage::Sense, SettingKey::NewChats).enabled);
        assert!(!find_row(&app, SettingsPage::Sense, SettingKey::ApplyToAll).enabled);
        // The language model's setup and "Apply…" are for the view to do.
        assert_eq!(
            app.update(|app| apply(SettingKey::LanguageModel, Change::Press, app)),
            Some(Effect::SetUpLlm)
        );
        assert_eq!(
            app.update(|app| apply(SettingKey::ApplyToAll, Change::Press, app)),
            Some(Effect::ConfirmApplyToAll)
        );
    });
}

#[test]
fn chats_set_on_their_own_are_listed_and_any_chat_is_found_by_name() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let chat = |name: &str, mode: usize| Row {
            key: SettingKey::ChatMode(0),
            label: name.to_owned().into(),
            description: String::new(),
            control: Control::Choice {
                options: chat_mode_options(),
                selected: mode,
            },
            enabled: true,
            chat: Some(ChannelId::from(name)),
        };
        let hint = row(
            SettingKey::ChatsHint,
            "Each chat's mode",
            "",
            Control::Info(String::new()),
        );
        let mut rows = vec![hint, chat("town-square", 2), chat("design", 0)];
        rows.extend((0..60).map(|n| chat(&format!("team-{n}"), 1)));
        // Without a query: the chats not in the default mode (the embedding), numbered.
        let listed = app.read(|app| number_chat_rows(rows.clone(), false, app));
        let keys: Vec<SettingKey> = listed.iter().map(|row| row.key).collect();
        assert_eq!(
            keys[..3],
            [
                SettingKey::ChatsHint,
                SettingKey::ChatMode(0),
                SettingKey::ChatMode(1),
            ]
        );
        assert_eq!(listed[1].label, "design");
        assert_eq!(
            listed.len(),
            1 + MAX_CHAT_ROWS,
            "at most {MAX_CHAT_ROWS} chats"
        );
        // A chat is found by its name or mode, whatever its mode.
        let terms = |row: &Row| search_terms(SettingsPage::Sense, "Chats", row);
        assert!(search_terms_match("town", &terms(&rows[1])));
        assert!(search_terms_match("off", &terms(&rows[2])));
        assert!(!search_terms_match("sense", &terms(&rows[1])));
        let found = app.read(|app| number_chat_rows(vec![rows[1].clone()], true, app));
        assert_eq!(found[0].key, SettingKey::ChatMode(0));
    });
}

#[test]
fn the_idle_time_before_activity_stops_is_on_the_chats_page() {
    // ReportedIssues.md CHAT-001: the end of the Chats page, in a section "Status"
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let sections = app.read(|app| page_sections(SettingsPage::Chats, "", app));
        let last = sections.last().unwrap();
        assert_eq!(last.title, "Status");
        assert_eq!(last.rows[0].key, SettingKey::AwayAfter);
        let secs =
            |app: &App| match find_row(app, SettingsPage::Chats, SettingKey::AwayAfter).control {
                Control::Number { value, .. } => value,
                control => panic!("{control:?}"),
            };
        assert_eq!(secs(&app), 60);
        app.update(|app| apply(SettingKey::AwayAfter, Change::Step(true), app));
        assert_eq!(secs(&app), 90);
        for _ in 0..200 {
            app.update(|app| apply(SettingKey::AwayAfter, Change::Step(true), app));
        }
        assert_eq!(secs(&app), AWAY_AFTER_SECS.1);
        for _ in 0..200 {
            app.update(|app| apply(SettingKey::AwayAfter, Change::Step(false), app));
        }
        assert_eq!(secs(&app), AWAY_AFTER_SECS.0);
    });
}

#[test]
fn the_button_tooltip_delay_is_on_the_appearance_page() {
    // ReportedIssues.md UI-002: 2000 ms by default, in 100 ms steps from 0 (off) to 5000
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let delay = |app: &App| match find_row(
            app,
            SettingsPage::Appearance,
            SettingKey::ButtonTooltipDelay,
        )
        .control
        {
            Control::Number { value, .. } => value,
            control => panic!("{control:?}"),
        };
        assert_eq!(delay(&app), 2000);
        app.update(|app| apply(SettingKey::ButtonTooltipDelay, Change::Step(true), app));
        assert_eq!(delay(&app), 2100);
        for _ in 0..100 {
            app.update(|app| apply(SettingKey::ButtonTooltipDelay, Change::Step(false), app));
        }
        assert_eq!(delay(&app), 0);
        app.read(|app| assert_eq!(ml_themes::display::button_tooltip_delay(app), None));
        for _ in 0..100 {
            app.update(|app| apply(SettingKey::ButtonTooltipDelay, Change::Step(true), app));
        }
        assert_eq!(delay(&app), 5000);
    });
}

#[test]
fn the_idle_time_steps_by_more_as_it_grows() {
    let ups: Vec<usize> = std::iter::successors(Some(10), |&secs| {
        Some(away_after_step(secs, true)).filter(|&next| next != secs)
    })
    .collect();
    assert_eq!(&ups[..8], [10, 20, 30, 40, 50, 60, 90, 120]);
    assert!(ups.contains(&300) && ups.contains(&360) && ups.ends_with(&[3600]));
    // down retraces the same values
    assert_eq!(away_after_step(360, false), 300);
    assert_eq!(away_after_step(300, false), 270);
    assert_eq!(away_after_step(60, false), 50);
    assert_eq!(away_after_step(10, false), 10);
    // a value from settings.toml outside the range is clamped
    assert_eq!(away_after_step(5, true), 20);
}

#[test]
fn how_messages_are_copied_is_on_the_chats_page() {
    // ReportedIssues.md CHAT-002 step 2: a section "Copying messages" with three choices
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);
        let sections = app.read(|app| page_sections(SettingsPage::Chats, "", app));
        let section = sections
            .iter()
            .find(|section| section.title == "Copying messages")
            .unwrap();
        let rows: Vec<(SettingKey, Control)> = section
            .rows
            .iter()
            .map(|row| (row.key, row.control.clone()))
            .collect();
        let choice = |options: [&str; 2], selected| Control::Choice {
            options: options.map(str::to_owned).to_vec(),
            selected,
        };
        // the defaults: plain tags, plain text, a whole message as typed
        assert_eq!(
            rows,
            [
                (
                    SettingKey::CopiedHtmlStyle,
                    choice(["Plain tags", "Tags with light styles"], 0)
                ),
                (
                    SettingKey::CopiedHtmlLinks,
                    choice(["Plain text", "Links"], 0)
                ),
                (
                    SettingKey::CopiedMarkdown,
                    choice(["As typed", "Written again"], 0)
                ),
            ]
        );
        assert_eq!(
            app.read(crate::message_copy::CopySettings::read),
            crate::message_copy::CopySettings::default()
        );

        for key in [
            SettingKey::CopiedHtmlStyle,
            SettingKey::CopiedHtmlLinks,
            SettingKey::CopiedMarkdown,
        ] {
            app.update(|app| apply(key, Change::Choose(1), app));
        }
        let file = fs::read_to_string(&path).unwrap();
        assert!(file.contains("html_style = \"styled\""), "{file}");
        assert!(file.contains("html_links = true"), "{file}");
        assert!(file.contains("markdown = \"rewritten\""), "{file}");
        assert_eq!(
            app.read(crate::message_copy::CopySettings::read),
            crate::message_copy::CopySettings {
                html_style: CopiedHtmlStyle::Styled,
                html_links: true,
                markdown: CopiedMarkdown::Rewritten,
            }
        );
    });
}
