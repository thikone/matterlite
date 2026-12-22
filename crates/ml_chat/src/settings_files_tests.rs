// SPDX-License-Identifier: AGPL-3.0-only

use warpui::App;

use super::*;
use crate::settings_pages::tests::initialize_app;
use crate::settings_pages::{SettingsPage, apply as apply_setting, page_sections};

fn control(app: &App, key: SettingKey) -> Control {
    app.read(|app| {
        page_sections(SettingsPage::Files, "", app)
            .into_iter()
            .flat_map(|section| section.rows)
            .find(|row| row.key == key)
            .map(|row| row.control)
            .unwrap_or_else(|| panic!("no row {key:?}"))
    })
}

#[test]
fn the_files_page_writes_its_settings() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);
        assert!(matches!(
            control(&app, SettingKey::OpenFilesIn),
            Control::Choice { selected: 0, .. }
        ));
        assert_eq!(control(&app, SettingKey::SoftWrap), Control::Toggle(false));
        assert_eq!(
            control(&app, SettingKey::LineNumbers),
            Control::Toggle(true)
        );

        app.update(|app| {
            apply_setting(SettingKey::OpenFilesIn, Change::Choose(1), app);
            apply_setting(SettingKey::SoftWrap, Change::Toggle, app);
            apply_setting(SettingKey::LineNumbers, Change::Toggle, app);
            apply_setting(SettingKey::DocumentFontSize, Change::Step(true), app);
        });
        app.read(|app| {
            assert_eq!(
                *ChatSettings::as_ref(app).open_files_in.value(),
                OpenFilesIn::RightPanel
            );
            let viewer = FileViewSettings::as_ref(app);
            assert!(*viewer.soft_wrap.value());
            assert!(!*viewer.line_numbers.value());
            assert_eq!(viewer.document_font_size(), 15.);
        });
        let toml = std::fs::read_to_string(&path).unwrap();
        assert!(toml.contains("open_in = \"right_panel\""), "{toml}");
        assert!(toml.contains("soft_wrap = true"), "{toml}");
        assert!(toml.contains("line_numbers = false"), "{toml}");
        // A split pane beside the chat (M9 step 9b).
        app.update(|app| apply_setting(SettingKey::OpenFilesIn, Change::Choose(2), app));
        let toml = std::fs::read_to_string(&path).unwrap();
        assert!(toml.contains("open_in = \"split_pane\""), "{toml}");
        assert!(toml.contains("document_font_size = 15"), "{toml}");
    });
}

#[test]
fn the_text_size_stays_within_its_bounds() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        app.update(|app| {
            for _ in 0..40 {
                apply_setting(SettingKey::DocumentFontSize, Change::Step(false), app);
            }
        });
        assert!(matches!(
            control(&app, SettingKey::DocumentFontSize),
            Control::Number { value, .. } if value == usize::from(DOCUMENT_FONT_SIZES.0)
        ));
    });
}

#[test]
fn the_download_folder_is_asked_for_or_cleared() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        let options = |app: &App| match control(app, SettingKey::DownloadFolder) {
            Control::Choice { options, selected } => (options, selected),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            options(&app),
            (
                vec![
                    "Ask every time".to_owned(),
                    "Choose a folder\u{2026}".to_owned()
                ],
                0
            )
        );
        // "Choose a folder…" asks the view for the picker.
        let effect =
            app.update(|app| apply_setting(SettingKey::DownloadFolder, Change::Choose(1), app));
        assert_eq!(effect, Some(Effect::ChooseDownloadFolder));

        let folder = dir.path().join("Downloads").to_string_lossy().into_owned();
        app.update(|app| set_download_folder(folder.clone(), app));
        let (listed, selected) = options(&app);
        assert_eq!(listed.len(), 3);
        assert_eq!((listed[1].as_str(), selected), (folder.as_str(), 1));
        app.read(|app| {
            assert_eq!(
                ml_file_views::download::download_folder(app),
                Some(std::path::PathBuf::from(&folder))
            );
            assert_eq!(ml_file_views::view::save_label(app), "Save to Downloads");
        });
        // The folder itself changes nothing; "Ask every time" clears it.
        let effect =
            app.update(|app| apply_setting(SettingKey::DownloadFolder, Change::Choose(1), app));
        assert_eq!(effect, None);
        app.update(|app| apply_setting(SettingKey::DownloadFolder, Change::Choose(0), app));
        assert_eq!(options(&app).1, 0);
        app.read(|app| assert_eq!(ml_file_views::download::download_folder(app), None));
    });
}
