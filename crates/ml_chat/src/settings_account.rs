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
pub(crate) fn account(app: &AppContext) -> Option<(&Session, bool)> {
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
pub(crate) fn page(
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

        messages.push(row(
            SettingKey::AvailabilityOnPosts,
            "Show availability on profile pictures",
            "A status dot on the pictures in the chat: online, away, do not disturb or offline.",
            Control::Toggle(flag(store, DISPLAY, "availability_status_on_posts", true)),
        ));
        messages.push(row(
            SettingKey::QuickReactions,
            "Quick reactions",
            "Your recently used reactions next to a message's React button, one click away.",
            Control::Toggle(flag(store, DISPLAY, "one_click_reactions_enabled", true)),
        ));
        messages.push(row(
            SettingKey::EmoticonsAsEmoji,
            "Render emoticons as emoji",
            "Text emoticons such as :) and :D show as emoji.",
            Control::Toggle(flag(store, DISPLAY, "render_emoticons_as_emoji", true)),
        ));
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
            Section {
                title: "Timezone",
                rows: timezone_rows(store),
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
        let mut rows = vec![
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
            row(
                SettingKey::PostFormatting,
                "Post formatting",
                "When on, messages are formatted: links, emoji, styles and line breaks. Off, \
                     they show as typed.",
                Control::Toggle(flag(store, ADVANCED, "formatting", true)),
            ),
            row(
                SettingKey::UnreadScrollPosition,
                "Scroll position in an unread chat",
                "Where a chat with unread messages opens. It is marked read either way.",
                choice(
                    &SCROLL_POSITIONS,
                    usize::from(
                        store.preference(ADVANCED, "unread_scroll_position")
                            == Some("start_from_newest"),
                    ),
                ),
            ),
        ];
        // Only where the server syncs drafts (`AllowSyncedDrafts`), as in the webapp.
        if store.server_syncs_drafts() {
            rows.push(row(
                SettingKey::SyncDrafts,
                "Allow message drafts to sync with the server",
                "When on, unsent messages are saved to the server too, so the webapp and the \
                 other apps show them. Off, they stay on this computer.",
                Control::Toggle(store.syncs_drafts()),
            ));
        }
        vec![Section {
            title: "Messages",
            rows,
        }]
    }
}

const SCROLL_POSITIONS: [&str; 2] = ["Where I left off", "At the newest message"];

/// A true/false preference with its default.
fn flag(store: &Store, category: &str, name: &str, default: bool) -> bool {
    match store.preference(category, name) {
        Some(value) => value == "true",
        None => default,
    }
}

/// This computer's timezone, by its IANA name (none if the system's isn't one).
pub(crate) fn computer_timezone() -> Option<String> {
    iana_time_zone::get_timezone()
        .ok()
        .filter(|name| name.parse::<chrono_tz::Tz>().is_ok())
}

/// My timezone settings (`User.timezone`).
fn my_timezone(store: &Store) -> std::collections::HashMap<String, String> {
    store
        .users
        .get(&store.me)
        .map(|me| me.timezone.clone())
        .unwrap_or_default()
}

fn timezone_rows(store: &Store) -> Vec<Row> {
    let timezone = my_timezone(store);
    let automatic = timezone.get("useAutomaticTimezone").map(String::as_str) != Some("false");
    let computer = computer_timezone().unwrap_or_else(|| "this computer's".to_owned());
    let mut manual = row(
        SettingKey::ManualTimezone,
        "Timezone",
        "An IANA name such as Europe/Berlin or America/New_York; another name isn't saved. \
         Press Enter to save.",
        Control::Text {
            value: timezone.get("manualTimezone").cloned().unwrap_or_default(),
            placeholder: placeholder(SettingKey::ManualTimezone),
        },
    );
    manual.enabled = !automatic;
    vec![
        Row {
            description: format!(
                "Times and dates follow this computer's timezone ({computer}). It is saved to \
                 your account too, for email and reminders."
            ),
            ..row(
                SettingKey::AutomaticTimezone,
                "Automatic",
                "",
                Control::Toggle(automatic),
            )
        },
        manual,
    ]
}

/// The timezone a change saves (none if it changes nothing).
fn timezone_change(
    store: &Store,
    automatic: bool,
    manual: Option<&str>,
) -> Option<std::collections::HashMap<String, String>> {
    let mut timezone = my_timezone(store);
    let before = timezone.clone();
    timezone.insert("useAutomaticTimezone".to_owned(), automatic.to_string());
    if automatic {
        if let Some(computer) = computer_timezone() {
            timezone.insert("automaticTimezone".to_owned(), computer);
        }
    } else {
        let manual = manual
            .map(str::to_owned)
            .or_else(|| {
                timezone
                    .get("manualTimezone")
                    .cloned()
                    .filter(|m| !m.is_empty())
            })
            // Times don't jump: the manual zone starts as the automatic one.
            .or_else(|| timezone.get("automaticTimezone").cloned())
            .or_else(computer_timezone)
            .unwrap_or_default();
        timezone.insert("manualTimezone".to_owned(), manual);
    }
    (timezone != before).then_some(timezone)
}

/// Keeps the automatic timezone this computer's, as the webapp keeps it the browser's
/// (`autoUpdateTimezone`): what to save at start, if anything.
pub(crate) fn automatic_timezone_update(
    store: &Store,
) -> Option<std::collections::HashMap<String, String>> {
    let timezone = my_timezone(store);
    if timezone.get("useAutomaticTimezone").map(String::as_str) != Some("true") {
        return None;
    }
    let computer = computer_timezone()?;
    if timezone.get("automaticTimezone") == Some(&computer) {
        return None;
    }
    let mut timezone = timezone;
    timezone.insert("automaticTimezone".to_owned(), computer);
    Some(timezone)
}

/// What an account setting's change saves.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct AccountChange {
    pub preferences: Vec<Preference>,
    /// My notification settings (`notify_props`).
    pub notify_props: Vec<(String, String)>,
    /// My timezone, whole.
    pub timezone: Option<std::collections::HashMap<String, String>>,
    pub test_notification: bool,
}

/// The settings on the account pages (greyed out while offline).
fn is_account_key(key: SettingKey) -> bool {
    matches!(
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
            | SettingKey::SyncDrafts
            | SettingKey::DesktopLevel
            | SettingKey::ThreadReplies
            | SettingKey::NotificationSound
            | SettingKey::EmailNotifications
            | SettingKey::FirstNameMention
            | SettingKey::UsernameMention
            | SettingKey::ChannelMentions
            | SettingKey::MentionKeywords
            | SettingKey::HighlightKeywords
            | SettingKey::AutoFollowChannelMentions
            | SettingKey::ReplyNotifications
            | SettingKey::AutoReply
            | SettingKey::AutoReplyMessage
            | SettingKey::TestNotification
            | SettingKey::AvailabilityOnPosts
            | SettingKey::QuickReactions
            | SettingKey::EmoticonsAsEmoji
            | SettingKey::PostFormatting
            | SettingKey::UnreadScrollPosition
            | SettingKey::AutomaticTimezone
            | SettingKey::ManualTimezone
    )
}

/// Makes `change` to an account setting; false if `key` isn't one.
pub(crate) fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> bool {
    let Some((session, true)) = account(app) else {
        return is_account_key(key);
    };
    let Some(store) = session.store().and_then(|store| store.read().ok()) else {
        return false;
    };
    let Some(change) = changes_for(key, change, &store) else {
        return false;
    };
    drop(store);
    send(session, change);
    true
}

/// Saves a text setting's new text (on Enter, or when it loses the focus).
pub(crate) fn set_text(key: SettingKey, text: &str, app: &mut AppContext) {
    if crate::settings_profile::is_profile_key(key) {
        crate::settings_profile::set_text(key, text, app);
        return;
    }
    let Some((session, true)) = account(app) else {
        return;
    };
    let Some(store) = session.store().and_then(|store| store.read().ok()) else {
        return;
    };
    let change = text_change(key, text, &store);
    drop(store);
    send(session, change);
}

fn send(session: &Session, change: AccountChange) {
    if !change.preferences.is_empty() {
        session.send(Command::SavePreferences(change.preferences));
    }
    if !change.notify_props.is_empty() {
        session.send(Command::SetNotifyProps(change.notify_props));
    }
    if let Some(timezone) = change.timezone {
        session.send(Command::SetTimezone(timezone));
    }
    if change.test_notification {
        session.send(Command::SendTestNotification);
    }
}

/// What a change saves; `None` if `key` isn't an account setting.
pub(crate) fn changes_for(key: SettingKey, change: Change, store: &Store) -> Option<AccountChange> {
    if let Some(preferences) = preferences_for(key, change, store) {
        return Some(AccountChange {
            preferences,
            ..AccountChange::default()
        });
    }
    if let (SettingKey::AutomaticTimezone, Change::Toggle) = (key, change) {
        let automatic = my_timezone(store)
            .get("useAutomaticTimezone")
            .map(String::as_str)
            != Some("false");
        return Some(AccountChange {
            timezone: timezone_change(store, !automatic, None),
            ..AccountChange::default()
        });
    }
    notify_changes_for(key, change, store)
}

/// What a text setting's new text saves.
pub(crate) fn text_change(key: SettingKey, text: &str, store: &Store) -> AccountChange {
    if key == SettingKey::ManualTimezone {
        let name = text.trim();
        // The field is greyed out while the timezone is automatic.
        let automatic = my_timezone(store)
            .get("useAutomaticTimezone")
            .map(String::as_str)
            != Some("false");
        if automatic || name.parse::<chrono_tz::Tz>().is_err() {
            return AccountChange::default();
        }
        return AccountChange {
            timezone: timezone_change(store, false, Some(name)),
            ..AccountChange::default()
        };
    }
    AccountChange {
        notify_props: text_props(key, text, store),
        ..AccountChange::default()
    }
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
        (SettingKey::AvailabilityOnPosts, Change::Toggle) => vec![(
            DISPLAY,
            "availability_status_on_posts",
            toggled(flag(store, DISPLAY, "availability_status_on_posts", true)).to_owned(),
        )],
        (SettingKey::QuickReactions, Change::Toggle) => vec![(
            DISPLAY,
            "one_click_reactions_enabled",
            toggled(flag(store, DISPLAY, "one_click_reactions_enabled", true)).to_owned(),
        )],
        (SettingKey::EmoticonsAsEmoji, Change::Toggle) => vec![(
            DISPLAY,
            "render_emoticons_as_emoji",
            toggled(flag(store, DISPLAY, "render_emoticons_as_emoji", true)).to_owned(),
        )],
        (SettingKey::PostFormatting, Change::Toggle) => vec![(
            ADVANCED,
            "formatting",
            toggled(flag(store, ADVANCED, "formatting", true)).to_owned(),
        )],
        (SettingKey::UnreadScrollPosition, Change::Choose(index)) => vec![(
            ADVANCED,
            "unread_scroll_position",
            if index == 1 {
                "start_from_newest"
            } else {
                "start_from_left_off"
            }
            .to_owned(),
        )],
        (SettingKey::SyncDrafts, Change::Toggle) => vec![(
            ADVANCED,
            "sync_drafts",
            toggled(store.syncs_drafts()).to_owned(),
        )],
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

/// My notification settings with the webapp's defaults (`getDefaultStateFromProps`).
struct NotifyProps<'a> {
    store: &'a Store,
}

impl NotifyProps<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.store
            .users
            .get(&self.store.me)
            .and_then(|me| me.notify_props.get(key))
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    }

    fn or<'b>(&'b self, key: &str, default: &'b str) -> &'b str {
        self.get(key).unwrap_or(default)
    }

    /// My username, and whether `mention_keys` holds it (the webapp's "non case-sensitive
    /// username" switch).
    fn username(&self) -> (String, bool) {
        let username = self
            .store
            .users
            .get(&self.store.me)
            .map(|me| me.username.clone())
            .unwrap_or_default();
        let on = self
            .keywords("mention_keys")
            .iter()
            .any(|key| key.eq_ignore_ascii_case(&username));
        (username, on)
    }

    fn keywords(&self, key: &str) -> Vec<String> {
        self.get(key)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// The custom mention keywords: `mention_keys` without the username.
    fn custom_keywords(&self) -> Vec<String> {
        let (username, _) = self.username();
        self.keywords("mention_keys")
            .into_iter()
            .filter(|key| !key.eq_ignore_ascii_case(&username))
            .collect()
    }
}

const DESKTOP_LEVELS: [(&str, &str); 3] = [
    ("all", "All new messages"),
    ("mention", "Mentions, DMs and keywords"),
    ("none", "Nothing"),
];
const REPLY_LEVELS: [(&str, &str); 3] = [
    ("any", "Threads I start or take part in"),
    ("root", "Threads I start"),
    ("never", "Only mentions"),
];
/// Email intervals in seconds (`Preferences.INTERVAL_*`).
const EMAIL_INTERVALS: [(u32, &str); 4] = [
    (30, "Immediately"),
    (900, "Every 15 minutes"),
    (3600, "Every hour"),
    (0, "Never"),
];
/// The webapp's automatic reply when the message is left empty.
const DEFAULT_AUTO_REPLY: &str = "Hello, I am out of office and unable to respond to messages.";

/// A text setting's placeholder.
pub(crate) fn placeholder(key: SettingKey) -> &'static str {
    match key {
        SettingKey::MentionKeywords => "e.g. release, outage",
        SettingKey::HighlightKeywords => "e.g. invoice, deploy",
        SettingKey::AutoReplyMessage => DEFAULT_AUTO_REPLY,
        SettingKey::ManualTimezone => "e.g. Europe/Berlin",
        // An empty field without a placeholder would draw no line at all.
        SettingKey::FirstName => "First name",
        SettingKey::LastName => "Last name",
        SettingKey::Nickname => "Nickname",
        SettingKey::Position => "e.g. Support engineer",
        SettingKey::Username => "username",
        _ => "",
    }
}

/// The text settings: each has a text field in the view.
pub(crate) const TEXT_KEYS: [SettingKey; 4] = [
    SettingKey::MentionKeywords,
    SettingKey::HighlightKeywords,
    SettingKey::AutoReplyMessage,
    SettingKey::ManualTimezone,
];

/// The email intervals offered: all with batching, else immediately or never.
fn email_intervals(store: &Store) -> Vec<(u32, &'static str)> {
    if store.config.get("EnableEmailBatching") == Some("true") {
        EMAIL_INTERVALS.to_vec()
    } else {
        vec![EMAIL_INTERVALS[0], EMAIL_INTERVALS[3]]
    }
}

/// The email interval shown (`getEmailInterval`).
fn email_interval(store: &Store) -> u32 {
    let enabled = NotifyProps { store }.or("email", "true") == "true";
    let batching = store.config.get("EnableEmailBatching") == Some("true");
    let preference: Option<u32> = store
        .preference("notifications", "email_interval")
        .and_then(|value| value.parse().ok());
    let valid = |value: u32| {
        if batching {
            [30, 0, 900, 3600].contains(&value)
        } else {
            [30, 0].contains(&value)
        }
    };
    match preference {
        _ if !enabled => 0,
        Some(value) if valid(value) && value != 0 => value,
        Some(0) => 30,
        _ if batching => 900,
        _ => 30,
    }
}

/// Highlight keywords are a Professional feature (`isEnterpriseOrSKUStarterFree`).
fn highlights_licensed(store: &Store) -> bool {
    store.config.get("BuildEnterpriseReady") == Some("true")
        && store.license.get("IsLicensed") == Some("true")
        && !matches!(store.license.get("SkuShortName"), Some("starter") | None)
}

fn select<T: PartialEq>(options: &[(T, &str)], value: &T) -> Control {
    Control::Choice {
        options: options
            .iter()
            .map(|(_, label)| (*label).to_owned())
            .collect(),
        selected: options
            .iter()
            .position(|(option, _)| option == value)
            .unwrap_or(0),
    }
}

pub(crate) fn notifications_page(app: &AppContext) -> Vec<Section> {
    let mut sections = page(
        SettingsPage::AccountNotifications,
        app,
        notifications_sections,
    );
    // The test works whatever is saved; it needs the connection only.
    let ready = account(app).is_some_and(|(_, ready)| ready);
    for row in sections
        .iter_mut()
        .flat_map(|section| section.rows.iter_mut())
    {
        if row.key == SettingKey::TestNotification {
            row.enabled = ready;
        }
    }
    sections
}

pub(crate) fn notifications_sections(store: &Store) -> Vec<Section> {
    let props = NotifyProps { store };
    let crt = store.crt_enabled();
    let desktop = props.or("desktop", "mention");

    let mut desktop_rows = vec![row(
        SettingKey::DesktopLevel,
        "Desktop notifications",
        "What sends a desktop notification. A channel can have its own (Channel › Info).",
        select(&DESKTOP_LEVELS, &desktop),
    )];
    if crt && desktop == "mention" {
        desktop_rows.push(row(
            SettingKey::ThreadReplies,
            "Replies to threads I follow",
            "Also notify about replies in the threads you follow.",
            Control::Toggle(props.or("desktop_threads", "all") == "all"),
        ));
    }
    let mut sound = row(
        SettingKey::NotificationSound,
        "Notification sound",
        "Play the system's notification sound with a desktop notification.",
        Control::Toggle(props.or("desktop_sound", "true") == "true"),
    );
    sound.enabled = desktop != "none";
    desktop_rows.push(sound);
    let mut sections = vec![Section {
        title: "Desktop",
        rows: desktop_rows,
    }];

    if store.config.get("SendEmailNotifications") == Some("true") {
        let intervals = email_intervals(store);
        sections.push(Section {
            title: "Email",
            rows: vec![row(
                SettingKey::EmailNotifications,
                "Email notifications",
                "Emails about mentions and direct messages while you are away or offline.",
                select(&intervals, &email_interval(store)),
            )],
        });
    }

    let mut keywords = Vec::new();
    let first_name = store
        .users
        .get(&store.me)
        .map(|me| me.first_name.clone())
        .unwrap_or_default();
    if !first_name.is_empty() {
        keywords.push(Row {
            label: format!("Your first name \"{first_name}\"").into(),
            ..row(
                SettingKey::FirstNameMention,
                "",
                "Notifies when someone writes it, with the same capitals.",
                Control::Toggle(props.or("first_name", "false") == "true"),
            )
        });
    }
    let (username, username_on) = props.username();
    keywords.push(Row {
        label: format!("Your username \"{username}\"").into(),
        ..row(
            SettingKey::UsernameMention,
            "",
            "Notifies when someone writes it without the @, in any capitals. @username always \
             notifies.",
            Control::Toggle(username_on),
        )
    });
    keywords.push(row(
        SettingKey::ChannelMentions,
        "Channel-wide mentions",
        "@channel, @all and @here notify you. A channel can ignore them (Channel › Info).",
        Control::Toggle(props.or("channel", "true") == "true"),
    ));
    keywords.push(row(
        SettingKey::MentionKeywords,
        "Other keywords",
        "Words that notify you, in any capitals, separated by commas. Press Enter to save.",
        Control::Text {
            value: props.custom_keywords().join(", "),
            placeholder: placeholder(SettingKey::MentionKeywords),
        },
    ));
    if highlights_licensed(store) {
        keywords.push(row(
            SettingKey::HighlightKeywords,
            "Highlighted keywords",
            "Words shown highlighted in messages, without a notification. Separated by \
             commas.",
            Control::Text {
                value: props.keywords("highlight_keys").join(", "),
                placeholder: placeholder(SettingKey::HighlightKeywords),
            },
        ));
    }
    if crt {
        keywords.push(row(
            SettingKey::AutoFollowChannelMentions,
            "Follow threads on channel-wide mentions",
            "A thread where @channel, @all or @here mentions you is followed, so its replies \
             reach you.",
            Control::Toggle(props.or("channel_mention_auto_follow_threads", "false") == "true"),
        ));
    }
    sections.push(Section {
        title: "Mentions and keywords",
        rows: keywords,
    });

    if !crt {
        sections.push(Section {
            title: "Replies",
            rows: vec![row(
                SettingKey::ReplyNotifications,
                "Reply notifications",
                "Replies that count as mentions, besides those that mention you.",
                select(&REPLY_LEVELS, &props.or("comments", "never")),
            )],
        });
    }

    if store.config.get("ExperimentalEnableAutomaticReplies") == Some("true") {
        let active = props.or("auto_responder_active", "false") == "true";
        let mut message = row(
            SettingKey::AutoReplyMessage,
            "Message",
            "Sent once a day to each person who writes to you directly. Press Enter to save.",
            Control::Text {
                value: props
                    .get("auto_responder_message")
                    .unwrap_or(DEFAULT_AUTO_REPLY)
                    .to_owned(),
                placeholder: placeholder(SettingKey::AutoReplyMessage),
            },
        );
        message.enabled = active;
        sections.push(Section {
            title: "Automatic replies",
            rows: vec![
                row(
                    SettingKey::AutoReply,
                    "Automatic direct message replies",
                    "While on, your status is Out of office, and direct messages get the reply \
                     below.",
                    Control::Toggle(active),
                ),
                message,
            ],
        });
    }

    sections.push(Section {
        title: "Test",
        rows: vec![row(
            SettingKey::TestNotification,
            "Test notification",
            "The system bot sends you a direct message that notifies as your settings say.",
            Control::Button {
                value: String::new(),
                label: "Send",
            },
        )],
    });
    sections
}

/// The notification settings a change saves; `None` if `key` isn't one.
fn notify_changes_for(key: SettingKey, change: Change, store: &Store) -> Option<AccountChange> {
    let props = NotifyProps { store };
    let flip = |key: &str, default: &str, on: &str, off: &str| {
        let value = if props.or(key, default) == on {
            off
        } else {
            on
        };
        vec![(key.to_owned(), value.to_owned())]
    };
    let notify_props = match (key, change) {
        (SettingKey::DesktopLevel, Change::Choose(index)) => DESKTOP_LEVELS
            .get(index)
            .map(|(value, _)| vec![("desktop".to_owned(), (*value).to_owned())])
            .unwrap_or_default(),
        (SettingKey::ThreadReplies, Change::Toggle) => {
            flip("desktop_threads", "all", "all", "mention")
        }
        (SettingKey::NotificationSound, Change::Toggle) => {
            flip("desktop_sound", "true", "true", "false")
        }
        (SettingKey::FirstNameMention, Change::Toggle) => {
            flip("first_name", "false", "true", "false")
        }
        (SettingKey::ChannelMentions, Change::Toggle) => flip("channel", "true", "true", "false"),
        (SettingKey::AutoFollowChannelMentions, Change::Toggle) => flip(
            "channel_mention_auto_follow_threads",
            "false",
            "true",
            "false",
        ),
        (SettingKey::AutoReply, Change::Toggle) => {
            let mut changes = flip("auto_responder_active", "false", "true", "false");
            if props.get("auto_responder_message").is_none() {
                changes.push((
                    "auto_responder_message".to_owned(),
                    DEFAULT_AUTO_REPLY.to_owned(),
                ));
            }
            changes
        }
        (SettingKey::UsernameMention, Change::Toggle) => {
            let (username, on) = props.username();
            let mut keys = props.custom_keywords();
            if !on {
                keys.insert(0, username);
            }
            vec![("mention_keys".to_owned(), keys.join(","))]
        }
        (SettingKey::ReplyNotifications, Change::Choose(index)) => REPLY_LEVELS
            .get(index)
            .map(|(value, _)| vec![("comments".to_owned(), (*value).to_owned())])
            .unwrap_or_default(),
        (SettingKey::EmailNotifications, Change::Choose(index)) => {
            let Some((interval, _)) = email_intervals(store).get(index).copied() else {
                return Some(AccountChange::default());
            };
            return Some(AccountChange {
                notify_props: vec![("email".to_owned(), (interval != 0).to_string())],
                preferences: vec![Preference {
                    user_id: Default::default(),
                    category: "notifications".to_owned(),
                    name: "email_interval".to_owned(),
                    value: interval.to_string(),
                }],
                ..AccountChange::default()
            });
        }
        (SettingKey::TestNotification, Change::Press) => {
            return Some(AccountChange {
                test_notification: true,
                ..AccountChange::default()
            });
        }
        _ => return None,
    };
    Some(AccountChange {
        notify_props,
        ..AccountChange::default()
    })
}

/// The notification settings a text setting's new text saves (none if it didn't change).
pub(crate) fn text_props(key: SettingKey, text: &str, store: &Store) -> Vec<(String, String)> {
    let props = NotifyProps { store };
    let mut words: Vec<String> = Vec::new();
    for word in text
        .split(',')
        .map(str::trim)
        .filter(|word| !word.is_empty())
    {
        if !words.iter().any(|known| known.eq_ignore_ascii_case(word)) {
            words.push(word.to_owned());
        }
    }
    let (name, value) = match key {
        SettingKey::MentionKeywords => {
            let (username, on) = props.username();
            words.retain(|word| !word.eq_ignore_ascii_case(&username));
            if on {
                words.insert(0, username);
            }
            ("mention_keys", words.join(","))
        }
        SettingKey::HighlightKeywords => ("highlight_keys", words.join(",")),
        SettingKey::AutoReplyMessage => {
            let message = text.trim();
            (
                "auto_responder_message",
                if message.is_empty() {
                    DEFAULT_AUTO_REPLY
                } else {
                    message
                }
                .to_owned(),
            )
        }
        _ => return Vec::new(),
    };
    if props.get(name).unwrap_or_default() == value {
        return Vec::new();
    }
    vec![(name.to_owned(), value)]
}

#[cfg(test)]
#[path = "settings_account_tests.rs"]
mod tests;
