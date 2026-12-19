// SPDX-License-Identifier: AGPL-3.0-only

use std::time::Duration;

use warpui::{App, SingletonEntity};

use super::*;
use crate::settings::offline::sync_settings;
use crate::settings_pages::tests::initialize_app;
use crate::settings_pages::{SettingsPage, apply as apply_setting, page_sections};

fn control(app: &App, key: SettingKey) -> (Control, bool) {
    app.read(|app| {
        page_sections(SettingsPage::OfflineSync, "", app)
            .into_iter()
            .flat_map(|section| section.rows)
            .find(|row| row.key == key)
            .map(|row| (row.control, row.enabled))
            .unwrap_or_else(|| panic!("no row {key:?}"))
    })
}

#[test]
fn former_chat_days_step_by_thirty() {
    assert_eq!(step_days(90, true), 120);
    assert_eq!(step_days(90, false), 60);
    assert_eq!(step_days(45, true), 60);
    assert_eq!(step_days(45, false), 30);
    assert_eq!(step_days(30, false), 1);
    assert_eq!(step_days(1, true), 30);
    assert_eq!(step_days(3650, true), 3650);
}

#[test]
fn a_hand_edited_size_is_listed_in_order() {
    assert_eq!(with_current(&DOWNLOAD_LIMITS, 100), [10, 100, 1024, 0]);
    assert_eq!(with_current(&DOWNLOAD_LIMITS, 250), [10, 100, 250, 1024, 0]);
    assert_eq!(with_current(&QUOTAS, 500), [2, 10, 50, 500, 0]);
    assert_eq!(megabytes(1024), "1 GB");
    assert_eq!(megabytes(0), "No limit");
    assert_eq!(gigabytes(0), "Unlimited");
}

#[test]
fn the_page_writes_the_settings_the_engines_get() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        initialize_app(&mut app, &path);
        let defaults = app.read(|app| sync_settings(OfflineSettings::as_ref(app)));
        assert_eq!(defaults, mm_sync::SyncSettings::default());
        // Not signed in: the state only.
        assert!(matches!(
            control(&app, SettingKey::SyncStatus),
            (Control::Info(text), false) if text == "Not signed in"
        ));

        app.update(|app| {
            apply_setting(SettingKey::SyncHistory, Change::Choose(4), app);
            apply_setting(SettingKey::SyncBackfill, Change::Choose(1), app);
            apply_setting(SettingKey::FormerChatsDays, Change::Step(true), app);
            apply_setting(SettingKey::AutoDownload, Change::Choose(1), app);
            apply_setting(SettingKey::DownloadLimit, Change::Choose(3), app);
            apply_setting(SettingKey::AttachmentQuota, Change::Choose(0), app);
            apply_setting(SettingKey::ExtractText, Change::Toggle, app);
            apply_setting(SettingKey::RequestRate, Change::Choose(0), app);
        });
        let sync = app.read(|app| sync_settings(OfflineSettings::as_ref(app)));
        assert_eq!(sync.history, mm_sync::History::All);
        assert_eq!(sync.backfill, mm_sync::Backfill::FavoritesAndDirect);
        assert_eq!(
            sync.former_retention,
            Some(Duration::from_secs(120 * 24 * 60 * 60))
        );
        assert_eq!(sync.files.auto, mm_sync::AutoDownload::Images);
        assert_eq!(sync.files.size_limit, None);
        assert_eq!(sync.files.quota, Some(2 << 30));
        assert!(!sync.extract_text);
        assert_eq!(sync.rate, mm_sync::Rate::GENTLE);
        let toml = std::fs::read_to_string(&path).unwrap();
        for line in [
            "history = \"all\"",
            "backfill = \"favorites_and_direct\"",
            "former_chats_days = 120",
            "auto_download = \"images\"",
            "download_limit_mb = 0",
            "attachment_quota_gb = 2",
            "extract_text = false",
            "request_rate = \"gentle\"",
        ] {
            assert!(toml.contains(line), "{line} in {toml}");
        }

        // The days count only while former chats are kept for some days; the size limit only
        // while files download in the background.
        assert!(control(&app, SettingKey::FormerChatsDays).1);
        app.update(|app| {
            apply_setting(SettingKey::FormerChats, Change::Choose(2), app);
            apply_setting(SettingKey::AutoDownload, Change::Choose(2), app);
        });
        assert!(!control(&app, SettingKey::FormerChatsDays).1);
        assert!(!control(&app, SettingKey::DownloadLimit).1);
        let sync = app.read(|app| sync_settings(OfflineSettings::as_ref(app)));
        assert_eq!(sync.former_retention, None);
        assert_eq!(sync.files.auto, mm_sync::AutoDownload::Off);
    })
}

#[test]
fn the_server_retention_is_said_when_it_deletes_sooner() {
    let config = |pairs: &[(&str, &str)]| -> mm_model::ClientConfig {
        serde_json::from_value(serde_json::Value::Object(
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).into()))
                .collect(),
        ))
        .unwrap()
    };
    let unlicensed = config(&[
        ("DataRetentionEnableMessageDeletion", "false"),
        ("DataRetentionMessageRetentionHours", "0"),
    ]);
    assert_eq!(retention_text(&unlicensed, HistoryWindow::All), None);
    let ninety = config(&[
        ("DataRetentionEnableMessageDeletion", "true"),
        ("DataRetentionMessageRetentionHours", "2160"),
        ("DataRetentionEnableFileDeletion", "true"),
        ("DataRetentionFileRetentionHours", "240"),
    ]);
    assert_eq!(
        retention_text(&ninety, HistoryWindow::HalfYear).unwrap(),
        "This server deletes messages after 90 days and files after 10 days. MatterLite keeps \
         its copies on this computer for 180 days, as History to keep offline says; check that \
         this suits your organisation's policy."
    );
    // 30 days: only the files go sooner.
    assert!(
        retention_text(&ninety, HistoryWindow::Month)
            .unwrap()
            .starts_with(
                "This server deletes files after 10 days. MatterLite keeps its copies on this \
                 computer for 30 days"
            )
    );
    assert!(
        retention_text(&ninety, HistoryWindow::All)
            .unwrap()
            .contains("for good")
    );
    assert_eq!(retention_text(&ninety, HistoryWindow::RecentOnly), None);
}

#[test]
fn a_wider_window_or_no_account_asks_nothing() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        initialize_app(&mut app, &dir.path().join("settings.toml"));
        app.read(|app| {
            // Wider than 180 days.
            assert_eq!(history_prunes(4, app), None);
            // Narrower, but no account is running.
            assert_eq!(history_prunes(1, app), None);
        });
        let effect =
            app.update(|app| apply_setting(SettingKey::SyncHistory, Change::Choose(1), app));
        assert_eq!(effect, None);
        let sync = app.read(|app| sync_settings(OfflineSettings::as_ref(app)));
        assert_eq!(sync.history, mm_sync::History::Days(30));
    })
}
