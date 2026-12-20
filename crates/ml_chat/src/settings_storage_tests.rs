// SPDX-License-Identifier: AGPL-3.0-only

use warpui::{App, SingletonEntity};

use super::*;
use crate::settings_pages::tests::initialize_app;
use crate::settings_pages::{SettingsPage, apply as apply_setting, page_sections};

#[test]
fn sizes_read_like_a_file_manager() {
    assert_eq!(size(512), "512 bytes");
    assert_eq!(size(2048), "2.0 KB");
    assert_eq!(size(1_234_567), "1.2 MB");
    assert_eq!(size(15 << 20), "15 MB");
    assert_eq!(size(3 << 30), "3.0 GB");
}

#[test]
fn servers_are_named_with_their_port() {
    assert_eq!(server_label("https://ubuntu:8443"), "ubuntu:8443");
    assert_eq!(
        server_label("https://chat.example.com/"),
        "chat.example.com"
    );
    assert_eq!(server_label("http://localhost:8065"), "localhost:8065");
}

#[test]
fn signed_out_the_page_has_the_account_line_and_the_unused_setting() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);
        let sections = app.read(|app| page_sections(SettingsPage::Storage, "", app));
        let titles: Vec<&str> = sections.iter().map(|section| section.title).collect();
        assert_eq!(titles, ["This account", "Accounts not used"]);
        assert_eq!(
            sections[0].rows[0].control,
            Control::Info("Not signed in".to_owned())
        );
        let unused = &sections[1].rows[0];
        assert_eq!(
            unused.control,
            Control::Choice {
                options: vec![
                    "Never".into(),
                    "30 days".into(),
                    "90 days".into(),
                    "180 days".into(),
                    "1 year".into()
                ],
                selected: 0
            }
        );

        let effect =
            app.update(|app| apply_setting(SettingKey::DeleteUnused, Change::Choose(2), app));
        assert_eq!(effect, None);
        assert_eq!(
            app.read(|app| *OfflineSettings::as_ref(app).delete_unused_days.value()),
            90
        );
        let toml = std::fs::read_to_string(&path).unwrap();
        assert!(toml.contains("[storage]") && toml.contains("delete_unused_days = 90"));

        // A deletion asks first; with nobody signed in there is nothing to confirm with.
        let effect =
            app.update(|app| apply_setting(SettingKey::StorageMessages, Change::Press, app));
        assert_eq!(effect, Some(Effect::Confirm(SettingKey::StorageMessages)));
        assert_eq!(
            app.read(|app| confirm_label(SettingKey::StorageMessages, app)),
            None
        );
    })
}
