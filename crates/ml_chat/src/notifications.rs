// SPDX-License-Identifier: AGPL-3.0-only

//! Desktop notifications for new posts (M7 step 2): what they say, and where a click goes.
//! Which posts notify is decided by the store (`mm_store::Store::notification`).

use mm_model::{ChannelId, PostId, TeamId};
use mm_store::{Notification, Store};
use serde::{Deserialize, Serialize};
use warpui::notification::UserNotification;

use crate::timeline::ChatLookup;

/// The longest body shown; toasts cut longer text anyway.
const MAX_BODY_CHARS: usize = 300;

/// Where a click on a notification goes, carried as the notification's data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// The account the post belongs to; a click after switching accounts does nothing.
    pub account: String,
    pub channel: ChannelId,
    /// The thread's root for a reply under Collapsed Reply Threads, else empty.
    #[serde(default)]
    pub thread: PostId,
    pub post: PostId,
}

impl Target {
    pub fn new(account: &str, notification: &Notification) -> Self {
        Self {
            account: account.to_owned(),
            channel: notification.channel.clone(),
            thread: notification.thread.clone(),
            post: notification.post.clone(),
        }
    }

    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn decode(data: &str) -> Option<Self> {
        serde_json::from_str(data).ok()
    }
}

/// The OS notification: the title, the body with its Markdown rendered to plain text, the
/// target as its data, and sound when it's on. `server` names the account's server in the
/// title, for an account that isn't shown (M8 step 2c).
pub fn user_notification(
    store: &Store,
    account: &str,
    notification: &Notification,
    server: Option<&str>,
) -> UserNotification {
    let team = store
        .channels
        .get(&notification.channel)
        .map(|channel| channel.team_id.clone())
        .filter(|team| !team.as_str().is_empty())
        .or_else(|| {
            Some(notification.team.clone()).filter(|team: &TeamId| !team.as_str().is_empty())
        });
    let lookup = ChatLookup::new(store, &notification.channel, team.as_ref());
    let plain = mm_render::render(&notification.text, &lookup.context()).plain_text();
    let mut body = notification.body(&plain);
    if body.chars().count() > MAX_BODY_CHARS {
        body = body.chars().take(MAX_BODY_CHARS - 1).collect::<String>() + "…";
    }
    let title = match server {
        Some(server) => format!("{} · {server}", notification.title),
        None => notification.title.clone(),
    };
    UserNotification::new_with_sound(
        title,
        body,
        Some(Target::new(account, notification).encode()),
        notification.sound.is_some(),
    )
}

#[cfg(test)]
#[path = "notifications_tests.rs"]
mod tests;
