// SPDX-License-Identifier: AGPL-3.0-only

use settings::Setting as _;
use warpui::App;

use super::*;
use crate::settings_pages::tests::initialize_app;

fn row(app: &App, key: SettingKey) -> Row {
    app.read(|app| rows(app).into_iter().find(|row| row.key == key).unwrap())
}

#[test]
fn upload_needs_another_theme_and_an_account() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        // The account's theme can't be uploaded to the account.
        let upload = row(&app, SettingKey::UploadTheme);
        assert!(!upload.enabled);
        assert!(
            upload.description.contains("already"),
            "{}",
            upload.description
        );
        assert!(row(&app, SettingKey::SaveThemeYaml).enabled);

        ThemeSettings::handle(&app).update(&mut app, |settings, ctx| {
            settings
                .theme_kind
                .set_value(ThemeKind::Dracula, ctx)
                .unwrap();
        });
        // Not signed in: nothing to upload to, and pressing it asks nothing.
        let upload = row(&app, SettingKey::UploadTheme);
        assert!(!upload.enabled);
        assert!(
            upload.description.starts_with("Sign in"),
            "{}",
            upload.description
        );
        assert_eq!(
            app.update(|app| apply(SettingKey::UploadTheme, Change::Press, app)),
            Some(None)
        );
        // Other keys aren't these rows'.
        assert_eq!(
            app.update(|app| apply(SettingKey::Theme, Change::Press, app)),
            None
        );
        assert_eq!(
            confirm_label(SettingKey::UploadTheme).as_deref(),
            Some("Replace my Mattermost theme")
        );
        assert_eq!(confirm_label(SettingKey::StorageMessages), None);
    });
}

#[test]
fn the_upload_is_the_theme_preference() {
    let json = mattermost::to_mattermost_json(&ml_themes::mattermost::builtin("onyx"));
    let preference = upload_preference(json.clone(), String::new());
    assert_eq!(preference.category, "theme");
    assert_eq!(preference.name, "");
    assert_eq!(preference.value, json);
    // The server's answer comes back as the account's theme.
    let theme = mattermost::from_mattermost_json(&preference.value).unwrap();
    assert_eq!(theme.chat(), ml_themes::mattermost::builtin("onyx").chat());
}
