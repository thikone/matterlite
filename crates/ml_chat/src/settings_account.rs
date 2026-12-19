// SPDX-License-Identifier: AGPL-3.0-only

//! The Settings tab's Mattermost account pages (M9 step 3a): the webapp's Display, Sidebar and
//! Advanced settings that MatterLite follows. They are the account's preferences, saved to the
//! server (`Command::SavePreferences`), so the webapp and the other apps use them too. The
//! names, values and defaults are the webapp's (`utils/constants.tsx`, `user_settings/`).

use mm_model::{CollapsedThreads, Preference};
use mm_store::Store;
use mm_sync::Command;
use warpui::{AppContext, SingletonEntity as _};

use crate::Session;
use crate::settings_pages::{Change, Control, Row, Section, SettingKey, SettingsPage};

const DISPLAY: &str = "display_settings";
const SIDEBAR: &str = "sidebar_settings";
const ADVANCED: &str = "advanced_settings";

/// The webapp's choices for the number of direct messages shown.
const DM_LIMITS: [usize; 4] = [10, 15, 20, 40];

const CLOCKS: [&str; 2] = [
    "12-hour clock (example: 4:00 PM)",
    "24-hour clock (example: 16:00)",
];
const NAME_FORMATS: [(&str, &str); 3] = [
    ("username", "Show username"),
    (
        "nickname_full_name",
        "Show nickname if one exists, otherwise show first and last name",
    ),
    ("full_name", "Show first and last name"),
];
const IMAGE_PREVIEWS: [&str; 2] = ["Expanded", "Collapsed"];
/// The webapp's "On only for code blocks starting with ```" is shortened to fit.
const CTRL_ENTER: [&str; 3] = ["On for all messages", "Only for code blocks (```)", "Off"];

/// The shown account's store, and whether it is online (the settings can be saved).
fn account(app: &AppContext) -> Option<(&Session, bool)> {
    if !app.has_singleton_model::<Session>() {
        return None;
    }
    let session = Session::as_ref(app);
    let active = session.active()?;
    Some((session, active.ready))
}

/// The line at the top of an account page: whose settings these are.
fn account_row(page: SettingsPage, app: &AppContext) -> Row {
    let (label, enabled) = match account(app).and_then(|(session, ready)| {
        let active = session.active()?;
        Some((
            format!(
                "@{} on {}",
                active.user.username,
                crate::bookmarks::host(active.server.as_str())
            ),
            ready,
        ))
    }) {
        Some((name, true)) => (name, true),
        Some((name, false)) => (format!("{name} · offline, can't be saved now"), false),
        None => ("Not signed in".to_owned(), false),
    };
    Row {
        key: SettingKey::Account(page),
        label: "Mattermost account".into(),
        description: "Saved to your account on the server, so the webapp and the other apps \
                      use these settings too."
            .to_owned(),
        control: Control::Info(label),
        enabled,
        chat: None,
    }
}

fn row(key: SettingKey, label: &'static str, description: &str, control: Control) -> Row {
    Row {
        key,
        label: label.into(),
        description: description.to_owned(),
        control,
        enabled: true,
        chat: None,
    }
}

fn choice(options: &[&str], selected: usize) -> Control {
    Control::Choice {
        options: options.iter().map(|option| (*option).to_owned()).collect(),
        selected,
    }
}

/// A page's sections: the account line, then the settings (none while signed out).
fn page(
    page: SettingsPage,
    app: &AppContext,
    build: impl FnOnce(&Store) -> Vec<Section>,
) -> Vec<Section> {
    let mut sections = vec![Section {
        title: "Account",
        rows: vec![account_row(page, app)],
    }];
    let Some((session, ready)) = account(app) else {
        return sections;
    };
    let Some(store) = session.store().and_then(|store| store.read().ok()) else {
        return sections;
    };
    let mut built = build(&store);
    for row in built.iter_mut().flat_map(|section| section.rows.iter_mut()) {
        row.enabled &= ready;
    }
    sections.extend(built.into_iter().filter(|section| !section.rows.is_empty()));
    sections
}

pub(crate) fn display_page(app: &AppContext) -> Vec<Section> {
    page(SettingsPage::Display, app, display_sections)
}

pub(crate) fn display_sections(store: &Store) -> Vec<Section> {
    {
        let mut messages = Vec::new();
        if matches!(
            store.config.collapsed_threads(),
            CollapsedThreads::DefaultOn | CollapsedThreads::DefaultOff
        ) {
            messages.push(row(
                SettingKey::ThreadedDiscussions,
                "Threaded discussions",
                "When on, replies aren't shown in the channel, and the threads you follow are in \
                 Activity › Threads.",
                Control::Toggle(store.crt_enabled()),
            ));
        }
        let military = store.preference(DISPLAY, "use_military_time") == Some("true");
        messages.push(row(
            SettingKey::Clock,
            "Clock display",
            "How times are shown.",
            choice(&CLOCKS, usize::from(military)),
        ));
        let locked = store.license.bool("LockTeammateNameDisplay")
            && store.config.bool("LockTeammateNameDisplay");
        let format = store
            .preference(DISPLAY, "name_format")
            .filter(|_| !locked)
            .or(store.config.get("TeammateNameDisplay"))
            .unwrap_or("username");
        let mut names = row(
            SettingKey::TeammateNames,
            "Teammate name display",
            if locked {
                "How other users' names are shown. Your system administrator sets this."
            } else {
                "How other users' names are shown in messages and the direct messages list."
            },
            Control::Choice {
                options: NAME_FORMATS
                    .iter()
                    .map(|(_, label)| (*label).to_owned())
                    .collect(),
                selected: NAME_FORMATS
                    .iter()
                    .position(|(value, _)| *value == format)
                    .unwrap_or(0),
            },
        );
        names.enabled = !locked;
        messages.push(names);

        let mut previews = Vec::new();
        if store.config.get("EnableLinkPreviews") == Some("true") {
            previews.push(row(
                SettingKey::LinkPreviews,
                "Website link previews",
                "When available, the first web link in a message shows a preview of the website \
                 below the message.",
                Control::Toggle(store.preference(DISPLAY, "link_previews") != Some("false")),
            ));
        }
        let collapsed = store.preference(DISPLAY, "collapse_previews") == Some("true");
        previews.push(row(
            SettingKey::ImagePreviews,
            "Default appearance of image previews",
            "Whether previews of image links and image attachments start expanded or \
             collapsed.",
            choice(&IMAGE_PREVIEWS, usize::from(collapsed)),
        ));
        vec![
            Section {
                title: "Messages",
                rows: messages,
            },
            Section {
                title: "Previews",
                rows: previews,
            },
        ]
    }
}

pub(crate) fn sidebar_page(app: &AppContext) -> Vec<Section> {
    page(SettingsPage::Sidebar, app, sidebar_sections)
}

pub(crate) fn sidebar_sections(store: &Store) -> Vec<Section> {
    {
        let limit = store.dm_gm_limit();
        let mut limits = DM_LIMITS.to_vec();
        if !limits.contains(&limit) {
            limits.push(limit);
            limits.sort_unstable();
        }
        let options: Vec<String> = limits.iter().map(usize::to_string).collect();
        vec![Section {
            title: "Chats list",
            rows: vec![
                row(
                    SettingKey::GroupUnreads,
                    "Group unread channels separately",
                    "When on, unread channels and direct messages are grouped together at the \
                     top of the chats list.",
                    Control::Toggle(store.show_unread_section()),
                ),
                row(
                    SettingKey::DirectMessages,
                    "Number of direct messages to show",
                    "How many direct and group messages the chats list shows, the most recent \
                     first.",
                    Control::Choice {
                        selected: limits.iter().position(|l| *l == limit).unwrap_or(0),
                        options,
                    },
                ),
            ],
        }]
    }
}

pub(crate) fn advanced_page(app: &AppContext) -> Vec<Section> {
    page(SettingsPage::Advanced, app, advanced_sections)
}

pub(crate) fn advanced_sections(store: &Store) -> Vec<Section> {
    {
        let send = store.preference(ADVANCED, "send_on_ctrl_enter") == Some("true");
        let code = store.preference(ADVANCED, "code_block_ctrl_enter") != Some("false");
        let selected = match (send, code) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 2,
        };
        vec![Section {
            title: "Messages",
            rows: vec![
                row(
                    SettingKey::CtrlEnter,
                    if cfg!(target_os = "macos") {
                        "Send messages on ⌘+Enter"
                    } else {
                        "Send messages on Ctrl+Enter"
                    },
                    "When on, Ctrl+Enter sends the message and Enter starts a new line.",
                    choice(&CTRL_ENTER, selected),
                ),
                row(
                    SettingKey::JoinLeave,
                    "Join and leave messages",
                    "When on, the system messages saying someone joined or left a channel are \
                     shown.",
                    Control::Toggle(store.show_join_leave()),
                ),
            ],
        }]
    }
}

/// Makes `change` to an account setting; false if `key` isn't one.
pub(crate) fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> bool {
    let Some((session, true)) = account(app) else {
        return matches!(
            key,
            SettingKey::ThreadedDiscussions
                | SettingKey::Clock
                | SettingKey::TeammateNames
                | SettingKey::LinkPreviews
                | SettingKey::ImagePreviews
                | SettingKey::GroupUnreads
                | SettingKey::DirectMessages
                | SettingKey::CtrlEnter
                | SettingKey::JoinLeave
        );
    };
    let Some(store) = session.store().and_then(|store| store.read().ok()) else {
        return false;
    };
    let Some(values) = preferences_for(key, change, &store) else {
        return false;
    };
    drop(store);
    if !values.is_empty() {
        session.send(Command::SavePreferences(values));
    }
    true
}

/// The preferences a change saves (none if it saves nothing); `None` if `key` isn't an
/// account setting.
pub(crate) fn preferences_for(
    key: SettingKey,
    change: Change,
    store: &Store,
) -> Option<Vec<Preference>> {
    let toggled = |on: bool| if on { "false" } else { "true" };
    let values: Vec<(&str, &str, String)> = match (key, change) {
        (SettingKey::ThreadedDiscussions, Change::Toggle) => vec![(
            DISPLAY,
            "collapsed_reply_threads",
            if store.crt_enabled() { "off" } else { "on" }.to_owned(),
        )],
        (SettingKey::Clock, Change::Choose(index)) => {
            vec![(DISPLAY, "use_military_time", (index == 1).to_string())]
        }
        (SettingKey::TeammateNames, Change::Choose(index)) => NAME_FORMATS
            .get(index)
            .map(|(value, _)| (DISPLAY, "name_format", (*value).to_owned()))
            .into_iter()
            .collect(),
        (SettingKey::LinkPreviews, Change::Toggle) => vec![(
            DISPLAY,
            "link_previews",
            toggled(store.preference(DISPLAY, "link_previews") != Some("false")).to_owned(),
        )],
        (SettingKey::ImagePreviews, Change::Choose(index)) => {
            vec![(DISPLAY, "collapse_previews", (index == 1).to_string())]
        }
        (SettingKey::GroupUnreads, Change::Toggle) => vec![(
            SIDEBAR,
            "show_unread_section",
            toggled(store.show_unread_section()).to_owned(),
        )],
        (SettingKey::DirectMessages, Change::Choose(index)) => {
            let limit = store.dm_gm_limit();
            let mut limits = DM_LIMITS.to_vec();
            if !limits.contains(&limit) {
                limits.push(limit);
                limits.sort_unstable();
            }
            limits
                .get(index)
                .map(|limit| (SIDEBAR, "limit_visible_dms_gms", limit.to_string()))
                .into_iter()
                .collect()
        }
        (SettingKey::CtrlEnter, Change::Choose(index)) => {
            let (send, code) = match index {
                0 => (true, true),
                1 => (false, true),
                _ => (false, false),
            };
            vec![
                (ADVANCED, "send_on_ctrl_enter", send.to_string()),
                (ADVANCED, "code_block_ctrl_enter", code.to_string()),
            ]
        }
        (SettingKey::JoinLeave, Change::Toggle) => vec![(
            ADVANCED,
            "join_leave",
            toggled(store.show_join_leave()).to_owned(),
        )],
        _ => return None,
    };
    Some(
        values
            .into_iter()
            .map(|(category, name, value)| Preference {
                user_id: Default::default(),
                category: category.to_owned(),
                name: name.to_owned(),
                value,
            })
            .collect(),
    )
}

#[cfg(test)]
#[path = "settings_account_tests.rs"]
mod tests;
