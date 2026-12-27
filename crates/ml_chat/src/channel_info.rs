// SPDX-License-Identifier: AGPL-3.0-only

//! What the tool panel's Channel tab shows about the active chat, independent of the view
//! (MatterLite.md §10.6): favourite and muted state, the chat's link, whether it can be left,
//! and its members in the webapp's order.

use mm_model::{CategoryId, ChannelId, ChannelType, TeamId, UserId};
use mm_store::{Store, dm_partner};

use crate::chats::Presence;

/// The Favorites category of the chat's team and where the chat goes when it stops being a
/// favourite (Channels, or Direct Messages for DMs and GMs), as the webapp's
/// `favoriteChannel`/`unfavoriteChannel`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Favorite {
    pub team: TeamId,
    pub is_favorite: bool,
    /// The category to move the chat into to toggle it.
    pub target: CategoryId,
}

/// `team` is the team shown in the Chats tab, used for DMs and GMs (they have none).
pub fn favorite(store: &Store, channel: &ChannelId, team: Option<&TeamId>) -> Option<Favorite> {
    let info = store.channels.get(channel)?;
    let team = if info.team_id.is_empty() {
        team?.clone()
    } else {
        info.team_id.clone()
    };
    let categories = store.categories.get(&team)?;
    let of_type = |kind: &str| categories.iter().find(|c| c.category_type == kind);
    let favorites = of_type("favorites")?;
    let is_favorite = favorites.channel_ids.contains(channel);
    let target = if is_favorite {
        let home = match info.channel_type {
            ChannelType::Direct | ChannelType::Group => "direct_messages",
            _ => "channels",
        };
        of_type(home)?.id.clone()
    } else {
        favorites.id.clone()
    };
    Some(Favorite {
        team,
        is_favorite,
        target,
    })
}

/// Muted: `mark_unread` is `mention` (the webapp's `isChannelMuted`).
pub fn is_muted(store: &Store, channel: &ChannelId) -> bool {
    store
        .channel_members
        .get(channel)
        .and_then(|member| member.notify_props.get("mark_unread"))
        .map(String::as_str)
        == Some("mention")
}

/// Open and private channels can be left, except the team's Town Square (the webapp's
/// `canLeaveChannel` without the experimental settings). DMs and GMs are closed instead.
pub fn can_leave(store: &Store, channel: &ChannelId) -> bool {
    store.channels.get(channel).is_some_and(|info| {
        matches!(info.channel_type, ChannelType::Open | ChannelType::Private)
            && info.name != "town-square"
            && info.delete_at == 0
    })
}

/// The chat's link in the webapp (`getChannelURL`): `{site}/{team}/channels/{name}`, DMs as
/// `{site}/{team}/messages/@{username}`, GMs as `{site}/{team}/messages/{name}`. `site` is the
/// server's `SiteURL`, else the address MatterLite uses.
pub fn link(
    store: &Store,
    channel: &ChannelId,
    team: Option<&TeamId>,
    server: &str,
) -> Option<String> {
    let info = store.channels.get(channel)?;
    let team_url = team_url(store, channel, team, server)?;
    let path = match info.channel_type {
        ChannelType::Direct => {
            let partner = dm_partner(&info.name, &store.me)?;
            format!("messages/@{}", store.users.get(&partner)?.username)
        }
        ChannelType::Group => format!("messages/{}", info.name),
        _ => format!("channels/{}", info.name),
    };
    Some(format!("{team_url}/{path}"))
}

/// A post's permalink in the webapp (`getPermalinkURL`): `{site}/{team}/pl/{post id}`, the
/// team of the post's channel, or `team` for a DM or GM.
pub fn post_link(
    store: &Store,
    post: &mm_model::PostId,
    team: Option<&TeamId>,
    server: &str,
) -> Option<String> {
    let channel = &store.posts.get(post)?.channel_id;
    Some(format!(
        "{}/pl/{post}",
        team_url(store, channel, team, server)?
    ))
}

/// `{site}/{team name}` for a chat; `team` stands in for a DM's or GM's.
pub(crate) fn team_url(
    store: &Store,
    channel: &ChannelId,
    team: Option<&TeamId>,
    server: &str,
) -> Option<String> {
    let info = store.channels.get(channel)?;
    let team_id = if info.team_id.is_empty() {
        team?
    } else {
        &info.team_id
    };
    let team_name = &store.teams.get(team_id)?.name;
    let site = store
        .config
        .get("SiteURL")
        .filter(|url| !url.is_empty())
        .unwrap_or(server)
        .trim_end_matches('/');
    Some(format!("{site}/{team_name}"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub id: UserId,
    pub name: String,
    pub username: String,
    pub presence: Presence,
    pub me: bool,
}

/// The loaded members, online first, then away, do not disturb and offline, each by name.
pub fn members(store: &Store, channel: &ChannelId) -> Option<Vec<MemberRow>> {
    let ids = store.channel_users.get(channel)?;
    let format = store.name_format();
    let mut rows: Vec<MemberRow> = ids
        .iter()
        .filter_map(|id| store.users.get(id))
        .filter(|user| !user.is_deleted())
        .map(|user| MemberRow {
            id: user.id.clone(),
            name: format.display(user),
            username: user.username.clone(),
            presence: Presence::from_status(
                store
                    .statuses
                    .get(&user.id)
                    .map(|status| status.status.as_str()),
            ),
            me: user.id == store.me,
        })
        .collect();
    let rank = |presence: Presence| match presence {
        Presence::Online => 0,
        Presence::Away => 1,
        Presence::Dnd => 2,
        Presence::Offline => 3,
    };
    rows.sort_by(|a, b| {
        rank(a.presence)
            .cmp(&rank(b.presence))
            .then_with(|| mm_store::compare_names(&a.name, &b.name))
    });
    Some(rows)
}

#[cfg(test)]
#[path = "channel_info_tests.rs"]
mod tests;

/// My notification settings for a chat as the webapp's channel notification dialog shows
/// them (`getInitialValuesOfChannelNotifyProps`): a channel's `default` is my own setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelNotify {
    /// `all`, `mention` or `none`.
    pub desktop: String,
    /// My own level, which `default` means.
    pub my_desktop: String,
    /// Replies to the threads I follow notify (`desktop_threads`).
    pub thread_replies: bool,
    /// @channel, @here and @all don't mention me here (`ignore_channel_mentions`).
    pub ignore_channel_mentions: bool,
    pub sound: bool,
    /// Every new thread here is followed (`channel_auto_follow_threads`).
    pub follow_all_threads: bool,
    pub muted: bool,
}

/// One of a chat's notification settings, as the Info tab changes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelNotifyChange {
    Desktop(&'static str),
    ThreadReplies,
    IgnoreChannelMentions,
    Sound,
    FollowAllThreads,
}

/// The desktop levels, as the Info tab's dropdown offers them.
pub const DESKTOP_LEVELS: [(&str, &str); 3] = [
    ("all", "All new messages"),
    ("mention", "Mentions, DMs and keywords"),
    ("none", "Nothing"),
];

pub fn channel_notify(store: &Store, channel: &ChannelId) -> Option<ChannelNotify> {
    let member = store.channel_members.get(channel)?;
    let me = store.users.get(&store.me);
    let mine = |key: &str| {
        me.and_then(|me| me.notify_props.get(key))
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    };
    let channel_prop = |key: &str| {
        member
            .notify_props
            .get(key)
            .map(String::as_str)
            .filter(|value| !value.is_empty() && *value != "default")
    };
    let my_desktop = mine("desktop").unwrap_or("mention").to_owned();
    Some(ChannelNotify {
        desktop: channel_prop("desktop").unwrap_or(&my_desktop).to_owned(),
        thread_replies: channel_prop("desktop_threads")
            .or(mine("desktop_threads"))
            .unwrap_or("all")
            == "all",
        ignore_channel_mentions: match channel_prop("ignore_channel_mentions") {
            Some(value) => value == "on",
            None => mine("channel") == Some("false"),
        },
        sound: match channel_prop("desktop_sound") {
            Some(value) => value == "on",
            None => mine("desktop_sound").unwrap_or("true") == "true",
        },
        follow_all_threads: channel_prop("channel_auto_follow_threads") == Some("on"),
        muted: member.is_muted(),
        my_desktop,
    })
}

/// The channel notify props a change saves.
pub fn channel_notify_props(
    current: &ChannelNotify,
    change: ChannelNotifyChange,
) -> Vec<(String, String)> {
    let on_off = |on: bool| if on { "on" } else { "off" }.to_owned();
    let (key, value) = match change {
        ChannelNotifyChange::Desktop(level) => ("desktop", level.to_owned()),
        ChannelNotifyChange::ThreadReplies => (
            "desktop_threads",
            if current.thread_replies {
                "mention"
            } else {
                "all"
            }
            .to_owned(),
        ),
        ChannelNotifyChange::IgnoreChannelMentions => (
            "ignore_channel_mentions",
            on_off(!current.ignore_channel_mentions),
        ),
        ChannelNotifyChange::Sound => ("desktop_sound", on_off(!current.sound)),
        ChannelNotifyChange::FollowAllThreads => (
            "channel_auto_follow_threads",
            on_off(!current.follow_all_threads),
        ),
    };
    vec![(key.to_owned(), value)]
}
