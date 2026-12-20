// SPDX-License-Identifier: AGPL-3.0-only

//! Settings → Storage (MatterLite.md §8.6, §8.7; M9 step 4c): what the shown account keeps on
//! this computer, overall and by chat, with Clear attachments, Clear history and Delete
//! everything; the other accounts' local data; and deleting accounts unused for a while.
//! Nothing here changes anything while offline (`MATTERLITE_OFFLINE`).

use mm_sync::Command;
use settings::Setting as _;
use warpui::{AppContext, SingletonEntity};

use crate::session::{Session, offline};
use crate::settings::OfflineSettings;
use crate::settings_pages::{Change, Control, Effect, Row, Section, SettingKey};

/// At most this many chats are listed, the largest first.
pub const MAX_CHATS: usize = 40;
/// "Delete accounts not used for" in days; 0 is never.
const UNUSED_DAYS: [usize; 5] = [0, 30, 90, 180, 365];

/// 1234567 bytes as "1.2 MB".
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    let mut value = bytes as f64 / 1024.;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    if value < 10. {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// A server's address without its scheme, its port kept: two servers on one host differ.
pub fn server_label(url: &str) -> String {
    url.trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned()
}

fn count(n: i64, word: &str) -> String {
    match n {
        1 => format!("1 {word}"),
        n => format!("{n} {word}s"),
    }
}

fn days(days: usize) -> String {
    match days {
        0 => "Never".to_owned(),
        365 => "1 year".to_owned(),
        days => format!("{days} days"),
    }
}

fn unused_options(current: usize) -> Vec<usize> {
    let mut options = UNUSED_DAYS.to_vec();
    if !options.contains(&current) {
        options.push(current);
        options.sort_unstable();
    }
    options
}

/// The chats listed, largest first, with their names.
fn chats(app: &AppContext) -> Vec<(String, mm_cache::ChatUsage)> {
    if !app.has_singleton_model::<Session>() {
        return Vec::new();
    }
    let session = Session::as_ref(app);
    let (Some(usage), Some(store)) = (
        session.storage(),
        session.store().and_then(|store| store.read().ok()),
    ) else {
        return Vec::new();
    };
    let mut chats = usage
        .chats
        .iter()
        .take(MAX_CHATS)
        .map(|chat| {
            let name = store
                .channel_name(&chat.channel)
                .unwrap_or_else(|| "A former chat".to_owned());
            (name, chat.clone())
        })
        .collect::<Vec<_>>();
    // A name in more than one team (Town Square) gets its team's, as in the Sense list.
    let mut counts: std::collections::HashMap<String, usize> = Default::default();
    for (name, _) in &chats {
        *counts.entry(name.clone()).or_default() += 1;
    }
    for (name, chat) in &mut chats {
        if counts[name.as_str()] > 1
            && let Some(team) = store
                .channels
                .get(&chat.channel)
                .and_then(|info| store.teams.get(&info.team_id))
        {
            name.push_str(&format!(" ({})", team.display_name));
        }
    }
    chats
}

/// The stored accounts that aren't running, most recently used first.
fn other_accounts(app: &AppContext) -> Vec<mm_cache::StoredAccount> {
    if !app.has_singleton_model::<Session>() {
        return Vec::new();
    }
    let session = Session::as_ref(app);
    let running: Vec<&str> = session
        .running()
        .map(|active| active.account_id.as_str())
        .collect();
    session
        .accounts()
        .iter()
        .filter(|account| {
            account
                .dir
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| !running.contains(&name))
        })
        .cloned()
        .collect()
}

fn info(key: SettingKey, label: &'static str, description: String, value: String) -> Row {
    Row {
        key,
        label: label.into(),
        description,
        control: Control::Info(value),
        enabled: true,
        chat: None,
    }
}

fn button(
    key: SettingKey,
    label: &'static str,
    description: String,
    value: String,
    action: &'static str,
    enabled: bool,
) -> Row {
    Row {
        key,
        label: label.into(),
        description,
        control: Control::Button {
            value,
            label: action,
        },
        enabled,
        chat: None,
    }
}

fn account_sections(app: &AppContext) -> Vec<Section> {
    let session = app
        .has_singleton_model::<Session>()
        .then(|| Session::as_ref(app));
    let Some((session, active)) = session.and_then(|session| Some((session, session.active()?)))
    else {
        return vec![Section {
            title: "This account",
            rows: vec![info(
                SettingKey::StorageAccount,
                "Account",
                String::new(),
                "Not signed in".to_owned(),
            )],
        }];
    };
    let whose = format!(
        "@{} on {}",
        active.user.username,
        server_label(active.server.as_str())
    );
    let editable = !offline();
    let Some(usage) = session.storage() else {
        return vec![Section {
            title: "This account",
            rows: vec![info(
                SettingKey::StorageAccount,
                "Account",
                String::new(),
                format!("{whose} · measuring…"),
            )],
        }];
    };
    let rows =
        vec![
        info(
            SettingKey::StorageAccount,
            "Account",
            if editable {
                "What MatterLite keeps on this computer for this account.".to_owned()
            } else {
                "Offline (MATTERLITE_OFFLINE): shown as it is; nothing can be deleted.".to_owned()
            },
            format!("{whose} · {} in all", size(usage.total)),
        ),
        button(
            SettingKey::StorageMessages,
            "Messages and search index",
            "Clear history deletes the cached messages and their attachments, then fetches them \
             again as Offline & sync says."
                .to_owned(),
            format!("{} · {}", size(usage.database), count(usage.messages, "message")),
            "Clear history",
            editable && usage.messages > 0,
        ),
        button(
            SettingKey::StorageAttachments,
            "Attachments",
            "Clearing deletes the downloaded files; they stay listed and searchable, and download \
             again when opened."
                .to_owned(),
            format!(
                "{} · {} downloaded",
                size(usage.downloaded_bytes.max(0) as u64),
                count(usage.downloaded, "file")
            ),
            "Clear attachments",
            editable && usage.downloaded > 0,
        ),
        info(
            SettingKey::StorageImages,
            "Pictures and emoji",
            "Profile pictures, custom emoji and link preview images, fetched again when shown."
                .to_owned(),
            size(usage.images),
        ),
        button(
            SettingKey::StorageEverything,
            "Delete everything",
            "Deletes all of this account's local data (messages, attachments, search index, \
             Sense analysis and chat modes, drafts and unsent messages), then syncs again from \
             the server. You stay signed in."
                .to_owned(),
            String::new(),
            "Delete everything",
            editable,
        ),
    ];
    let mut sections = vec![Section {
        title: "This account",
        rows,
    }];
    let chats: Vec<Row> = chats(app)
        .into_iter()
        .enumerate()
        .map(|(index, (name, chat))| {
            let value = if chat.files > 0 {
                format!(
                    "{} · {} in {}",
                    count(chat.messages, "message"),
                    size(chat.file_bytes.max(0) as u64),
                    count(chat.files, "file")
                )
            } else {
                count(chat.messages, "message")
            };
            Row {
                key: SettingKey::ChatStorage(index as u8),
                label: name.into(),
                description: String::new(),
                control: if chat.files > 0 && editable {
                    Control::Button {
                        value,
                        label: "Clear attachments",
                    }
                } else {
                    Control::Info(value)
                },
                enabled: true,
                chat: Some(chat.channel),
            }
        })
        .collect();
    if !chats.is_empty() {
        sections.push(Section {
            title: "By chat",
            rows: chats,
        });
    }
    sections
}

pub fn storage_page(app: &AppContext) -> Vec<Section> {
    let mut sections = account_sections(app);
    let others: Vec<Row> = other_accounts(app)
        .into_iter()
        .enumerate()
        .map(|(index, account)| {
            let host = account
                .server_url
                .as_deref()
                .map(server_label)
                .unwrap_or_default();
            let used = account
                .last_used
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map(|at| {
                    format!(
                        "last opened {}",
                        at.with_timezone(&chrono::Local).format("%-d %b %Y")
                    )
                })
                .unwrap_or_else(|| "never opened".to_owned());
            let unsent = match account.unsent {
                0 => String::new(),
                unsent => format!(", {} not sent", count(unsent as i64, "message")),
            };
            Row {
                key: SettingKey::OtherAccount(index as u8),
                label: format!("@{} on {host}", account.user.username).into(),
                description: format!("Signed out or not open: {used}{unsent}."),
                control: Control::Button {
                    value: size(account.size),
                    label: "Delete",
                },
                enabled: !offline(),
                chat: None,
            }
        })
        .collect();
    if !others.is_empty() {
        sections.push(Section {
            title: "Other accounts on this computer",
            rows: others,
        });
    }
    let current = *OfflineSettings::as_ref(app).delete_unused_days.value();
    let options = unused_options(current);
    sections.push(Section {
        title: "Accounts not used",
        rows: vec![Row {
            key: SettingKey::DeleteUnused,
            label: "Delete signed-out accounts not opened for".into(),
            description: crate::settings_pages::description("storage.delete_unused_days"),
            control: Control::Choice {
                options: options.iter().map(|value| days(*value)).collect(),
                selected: options
                    .iter()
                    .position(|value| *value == current)
                    .unwrap_or(0),
            },
            enabled: true,
            chat: None,
        }],
    });
    sections
}

/// The button that confirms `key`'s action, when it asks first.
pub fn confirm_label(key: SettingKey, app: &AppContext) -> Option<String> {
    if !app.has_singleton_model::<Session>() {
        return None;
    }
    let session = Session::as_ref(app);
    let usage = session.storage();
    match key {
        SettingKey::StorageMessages => Some(format!(
            "Delete {}",
            count(usage.map_or(0, |usage| usage.messages), "message")
        )),
        SettingKey::StorageAttachments => Some(format!(
            "Delete {}",
            size(usage.map_or(0, |usage| usage.downloaded_bytes.max(0) as u64))
        )),
        SettingKey::StorageEverything => Some(match session.unsent() {
            0 => format!("Delete {}", size(usage.map_or(0, |usage| usage.total))),
            unsent => format!("Delete, with {} not sent", count(unsent as i64, "message")),
        }),
        SettingKey::OtherAccount(index) => other_accounts(app)
            .get(index as usize)
            .map(|account| format!("Delete {}", size(account.size))),
        _ => None,
    }
}

/// Does what `key` asked once confirmed.
pub fn confirmed(key: SettingKey, app: &mut AppContext) {
    if !app.has_singleton_model::<Session>() {
        return;
    }
    match key {
        SettingKey::StorageMessages => Session::as_ref(app).send(Command::ClearHistory),
        SettingKey::StorageAttachments => {
            Session::as_ref(app).send(Command::ClearAttachments(None))
        }
        SettingKey::StorageEverything => {
            Session::handle(app).update(app, |session, ctx| {
                session.start_fresh(ctx);
            });
        }
        SettingKey::OtherAccount(index) => {
            if let Some(account) = other_accounts(app).get(index as usize) {
                let dir = account.dir.clone();
                Session::handle(app).update(app, |session, ctx| {
                    session.delete_account(&dir, ctx);
                    session.measure_storage(ctx);
                });
            }
        }
        _ => {}
    }
}

/// A change on this page: `None` when `key` isn't one of its settings.
pub fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> Option<Option<Effect>> {
    match (key, change) {
        (
            SettingKey::StorageMessages
            | SettingKey::StorageAttachments
            | SettingKey::StorageEverything
            | SettingKey::OtherAccount(_),
            Change::Press,
        ) => Some((!offline()).then_some(Effect::Confirm(key))),
        (SettingKey::ChatStorage(index), Change::Press) => {
            if let Some((_, chat)) = chats(app).get(index as usize)
                && !offline()
            {
                Session::as_ref(app).send(Command::ClearAttachments(Some(chat.channel.clone())));
            }
            Some(None)
        }
        (SettingKey::DeleteUnused, Change::Choose(index)) => {
            let current = *OfflineSettings::as_ref(app).delete_unused_days.value();
            if let Some(value) = unused_options(current).get(index).copied() {
                let handle = OfflineSettings::handle(app);
                let result = handle.update(app, |group, ctx| {
                    group.delete_unused_days.set_value(value, ctx)
                });
                if let Err(err) = result {
                    log::error!("Couldn't save the setting delete_unused_days: {err:#}");
                }
            }
            Some(None)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "settings_storage_tests.rs"]
mod tests;
