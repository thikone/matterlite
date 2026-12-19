// SPDX-License-Identifier: AGPL-3.0-only

//! Settings → Offline & sync (MatterLite.md §8.5; M9 step 4a): how much the background sync
//! keeps on this computer, and its state for the shown account. The settings are in
//! `settings.toml` (`[sync]`) and apply to every account at once.

use mm_sync::Command;
use settings::Setting as _;
use warpui::{AppContext, SingletonEntity};

use crate::session::Session;
use crate::settings::offline::{
    AutoDownloads, BackfillChats, FormerChats, HistoryWindow, OfflineSettings, RequestRate,
    engine_history,
};
use crate::settings_pages::{Change, Control, Row, Section, SettingKey, choice, row};

const HISTORY: [(HistoryWindow, &str); 5] = [
    (HistoryWindow::RecentOnly, "Newest messages only"),
    (HistoryWindow::Month, "30 days"),
    (HistoryWindow::HalfYear, "180 days"),
    (HistoryWindow::Year, "1 year"),
    (HistoryWindow::All, "All history"),
];
const BACKFILL: [(BackfillChats, &str); 2] = [
    (BackfillChats::All, "All chats"),
    (
        BackfillChats::FavoritesAndDirect,
        "Favourites and direct messages",
    ),
];
const FORMER_CHATS: [(FormerChats, &str); 3] = [
    (FormerChats::DeleteAtOnce, "Delete at once"),
    (FormerChats::KeepDays, "Keep for some days"),
    (FormerChats::KeepForever, "Keep forever"),
];
const AUTO_DOWNLOADS: [(AutoDownloads, &str); 3] = [
    (AutoDownloads::All, "All, up to the size limit"),
    (AutoDownloads::Images, "Images only"),
    (AutoDownloads::Off, "Only when opened"),
];
const REQUEST_RATES: [(RequestRate, &str); 3] = [
    (RequestRate::Gentle, "Gentle (4 a second)"),
    (RequestRate::Normal, "Normal (8 a second)"),
    (RequestRate::Fast, "Fast (the server's limits only)"),
];
/// Choosing history option `index`: how many cached messages it would delete, when it narrows
/// the window and deletes some (the page asks first).
pub fn history_prunes(index: usize, app: &AppContext) -> Option<usize> {
    let current = *OfflineSettings::as_ref(app).history.value();
    let current = HISTORY.iter().position(|(window, _)| *window == current)?;
    if index >= current || !app.has_singleton_model::<Session>() {
        return None;
    }
    let (window, _) = HISTORY.get(index)?;
    let messages = Session::as_ref(app).prune_count(engine_history(*window));
    (messages > 0).then_some(messages)
}

/// Sets history option `index` (after the question, when it asked one).
pub fn set_history(index: usize, app: &mut AppContext) {
    apply(SettingKey::SyncHistory, Change::Choose(index), app);
}

/// The line under the history window when the server deletes messages or files sooner than
/// MatterLite keeps them (MatterLite.md §8.7): that can go against an organisation's policy,
/// so it is said.
fn server_retention(app: &AppContext, window: HistoryWindow) -> Option<Row> {
    if !app.has_singleton_model::<Session>() {
        return None;
    }
    let store = Session::as_ref(app).store()?.read().ok()?;
    Some(Row {
        key: SettingKey::ServerRetention,
        label: "The server's retention".into(),
        description: retention_text(&store.config, window)?,
        control: Control::Info(String::new()),
        enabled: true,
        chat: None,
    })
}

/// What [`server_retention`] says, if the server deletes sooner than the window keeps.
pub fn retention_text(config: &mm_model::ClientConfig, window: HistoryWindow) -> Option<String> {
    let days = |enabled: &str, hours: &str| {
        config
            .bool(enabled)
            .then(|| config.int(hours))
            .flatten()
            .filter(|hours| *hours > 0)
            .map(|hours| (hours + 23) / 24)
    };
    let messages = days(
        "DataRetentionEnableMessageDeletion",
        "DataRetentionMessageRetentionHours",
    );
    let files = days(
        "DataRetentionEnableFileDeletion",
        "DataRetentionFileRetentionHours",
    );
    let kept = match engine_history(window) {
        mm_sync::History::Days(days) => Some(i64::from(days)),
        mm_sync::History::All => None,
        // Only the newest page: never longer than the server, as far as can be said.
        mm_sync::History::Off => return None,
    };
    let longer =
        |server: Option<i64>| server.filter(|server| kept.is_none_or(|kept| kept > *server));
    let deletes = match (longer(messages), longer(files)) {
        (None, None) => return None,
        (Some(messages), Some(files)) if messages == files => {
            format!("messages and files after {}", plural(messages, "day"))
        }
        (Some(messages), Some(files)) => format!(
            "messages after {} and files after {}",
            plural(messages, "day"),
            plural(files, "day")
        ),
        (Some(messages), None) => format!("messages after {}", plural(messages, "day")),
        (None, Some(files)) => format!("files after {}", plural(files, "day")),
    };
    let keeps = match kept {
        Some(days) => format!("for {}", plural(days, "day")),
        None => "for good".to_owned(),
    };
    Some(format!(
        "This server deletes {deletes}. MatterLite keeps its copies on this computer {keeps}, \
         as History to keep offline says; check that this suits your organisation's policy."
    ))
}

fn plural(count: i64, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

/// Download size limits in MB; 0 is none.
const DOWNLOAD_LIMITS: [usize; 4] = [10, 100, 1024, 0];
/// Attachment quotas in GB; 0 is none.
const QUOTAS: [usize; 4] = [2, 10, 50, 0];
pub const FORMER_CHATS_DAYS: (usize, usize) = (1, 3650);

/// The presets, with a hand-edited value from `settings.toml` among them.
fn with_current(presets: &[usize], current: usize) -> Vec<usize> {
    let mut values = presets.to_vec();
    if !values.contains(&current) {
        // Sorted by size, "none" (0) last.
        let at = values
            .iter()
            .position(|value| *value == 0 || *value > current)
            .unwrap_or(values.len());
        values.insert(at, current);
    }
    values
}

fn megabytes(mb: usize) -> String {
    match mb {
        0 => "No limit".to_owned(),
        mb if mb >= 1024 && mb % 1024 == 0 => format!("{} GB", mb / 1024),
        mb => format!("{mb} MB"),
    }
}

fn gigabytes(gb: usize) -> String {
    match gb {
        0 => "Unlimited".to_owned(),
        gb => format!("{gb} GB"),
    }
}

fn sized(values: &[usize], current: usize, label: fn(usize) -> String) -> Control {
    Control::Choice {
        options: values.iter().map(|value| label(*value)).collect(),
        selected: values
            .iter()
            .position(|value| *value == current)
            .unwrap_or(0),
    }
}

/// One step of the former-chat days: to the next or previous multiple of 30.
pub fn step_days(value: usize, up: bool) -> usize {
    let value = if up {
        (value / 30 + 1) * 30
    } else {
        value.saturating_sub(1) / 30 * 30
    };
    value.clamp(FORMER_CHATS_DAYS.0, FORMER_CHATS_DAYS.1)
}

/// The background sync of the shown account: what it is doing, pause and "Sync now".
fn status_rows(app: &AppContext) -> Vec<Row> {
    let active = app
        .has_singleton_model::<Session>()
        .then(|| Session::as_ref(app).active())
        .flatten();
    let (status, paused, ready, whose) = match active {
        Some(active) => {
            let text = crate::root_view::sync_text(active);
            let text = text.trim_start_matches("Background sync: ");
            let mut chars = text.chars();
            let text = chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default();
            (
                text,
                active.sync.paused,
                active.ready,
                format!(
                    "@{} on {}",
                    active.user.username,
                    crate::bookmarks::host(active.server.as_str())
                ),
            )
        }
        None => ("Not signed in".to_owned(), false, false, String::new()),
    };
    let control = match active {
        Some(_) => Control::Button {
            value: status,
            label: if paused { "Resume" } else { "Pause" },
        },
        None => Control::Info(status),
    };
    let state = Row {
        key: SettingKey::SyncStatus,
        label: "Background sync".into(),
        description: if whose.is_empty() {
            "What the background sync is fetching. New messages arrive live either way.".to_owned()
        } else {
            format!(
                "What the background sync is fetching for {whose}. New messages arrive live \
                 either way; pausing stops the rest until you resume or restart."
            )
        },
        control,
        enabled: active.is_some(),
        chat: None,
    };
    let sync_now = Row {
        key: SettingKey::SyncNow,
        label: "Check for changes".into(),
        description: "Look for edits, deletions and missing history in every chat now, instead \
                      of at the next check (every 30 minutes)."
            .to_owned(),
        control: Control::Button {
            value: String::new(),
            label: "Sync now",
        },
        enabled: ready && !paused,
        chat: None,
    };
    vec![state, sync_now]
}

pub fn offline_page(app: &AppContext) -> Vec<Section> {
    let settings = OfflineSettings::as_ref(app);
    let mut sync = status_rows(app);
    sync.push(row(
        SettingKey::RequestRate,
        "Request rate",
        "sync.request_rate",
        choice(&REQUEST_RATES, settings.request_rate.value()),
    ));
    let former = *settings.former_chats.value();
    let mut days = row(
        SettingKey::FormerChatsDays,
        "Days to keep former chats",
        "sync.former_chats_days",
        Control::Number {
            value: *settings.former_chats_days.value(),
            min: FORMER_CHATS_DAYS.0,
            max: FORMER_CHATS_DAYS.1,
            step: 30,
        },
    );
    days.enabled = former == FormerChats::KeepDays;
    let auto = *settings.auto_download.value();
    let limit = *settings.download_limit_mb.value();
    let mut size_limit = row(
        SettingKey::DownloadLimit,
        "Size limit for downloads",
        "sync.download_limit_mb",
        sized(&with_current(&DOWNLOAD_LIMITS, limit), limit, megabytes),
    );
    size_limit.enabled = auto != AutoDownloads::Off;
    let quota = *settings.attachment_quota_gb.value();
    vec![
        Section {
            title: "Background sync",
            rows: sync,
        },
        Section {
            title: "History",
            rows: [row(
                SettingKey::SyncHistory,
                "History to keep offline",
                "sync.history",
                choice(&HISTORY, settings.history.value()),
            )]
            .into_iter()
            .chain(server_retention(app, *settings.history.value()))
            .chain([
                row(
                    SettingKey::SyncBackfill,
                    "Chats with that history",
                    "sync.backfill",
                    choice(&BACKFILL, settings.backfill.value()),
                ),
                row(
                    SettingKey::FormerChats,
                    "Former chats",
                    "sync.former_chats",
                    choice(&FORMER_CHATS, &former),
                ),
                days,
            ])
            .collect(),
        },
        Section {
            title: "Attachments",
            rows: vec![
                row(
                    SettingKey::AutoDownload,
                    "Download attachments",
                    "sync.auto_download",
                    choice(&AUTO_DOWNLOADS, &auto),
                ),
                size_limit,
                row(
                    SettingKey::AttachmentQuota,
                    "Space for attachments",
                    "sync.attachment_quota_gb",
                    sized(&with_current(&QUOTAS, quota), quota, gigabytes),
                ),
                row(
                    SettingKey::ExtractText,
                    "Search inside attachments",
                    "sync.extract_text",
                    Control::Toggle(*settings.extract_text.value()),
                ),
            ],
        },
    ]
}

/// Makes a change on this page; false when `key` isn't one of its settings.
pub fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> bool {
    macro_rules! set {
        ($field:ident, $value:expr) => {{
            let value = $value;
            let handle = OfflineSettings::handle(app);
            let result = handle.update(app, |group, ctx| group.$field.set_value(value, ctx));
            if let Err(err) = result {
                log::error!("Couldn't save the setting {}: {err:#}", stringify!($field));
            }
        }};
    }
    macro_rules! pick {
        ($field:ident, $items:expr, $index:expr) => {{
            if let Some((value, _)) = $items.get($index) {
                set!($field, *value);
            }
        }};
    }
    match (key, change) {
        (SettingKey::SyncStatus, Change::Press) => {
            let session = Session::as_ref(app);
            let paused = session.active().is_some_and(|active| active.sync.paused);
            session.send(if paused {
                Command::ResumeSync
            } else {
                Command::PauseSync
            });
        }
        (SettingKey::SyncNow, Change::Press) => Session::as_ref(app).send(Command::SyncNow),
        (SettingKey::RequestRate, Change::Choose(index)) => {
            pick!(request_rate, REQUEST_RATES, index)
        }
        (SettingKey::SyncHistory, Change::Choose(index)) => pick!(history, HISTORY, index),
        (SettingKey::SyncBackfill, Change::Choose(index)) => pick!(backfill, BACKFILL, index),
        (SettingKey::FormerChats, Change::Choose(index)) => {
            pick!(former_chats, FORMER_CHATS, index)
        }
        (SettingKey::FormerChatsDays, Change::Step(up)) => {
            let days = *OfflineSettings::as_ref(app).former_chats_days.value();
            set!(former_chats_days, step_days(days, up));
        }
        (SettingKey::AutoDownload, Change::Choose(index)) => {
            pick!(auto_download, AUTO_DOWNLOADS, index)
        }
        (SettingKey::DownloadLimit, Change::Choose(index)) => {
            let current = *OfflineSettings::as_ref(app).download_limit_mb.value();
            if let Some(mb) = with_current(&DOWNLOAD_LIMITS, current).get(index) {
                set!(download_limit_mb, *mb);
            }
        }
        (SettingKey::AttachmentQuota, Change::Choose(index)) => {
            let current = *OfflineSettings::as_ref(app).attachment_quota_gb.value();
            if let Some(gb) = with_current(&QUOTAS, current).get(index) {
                set!(attachment_quota_gb, *gb);
            }
        }
        (SettingKey::ExtractText, Change::Toggle) => {
            let value = !*OfflineSettings::as_ref(app).extract_text.value();
            set!(extract_text, value);
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
#[path = "settings_sync_tests.rs"]
mod tests;
