// SPDX-License-Identifier: AGPL-3.0-only

//! Which new posts get a desktop notification, and what it says: the webapp's
//! `sendDesktopNotification` (`CS/actions/notification_actions.tsx`, WebApp.md §13).
//! Whether the window is focused on the post's chat or thread is the UI's check
//! ([`Notification::forced`] skips it).

use mm_model::ws::Posted;
use mm_model::{ChannelId, ChannelType, PostId, TeamId};
use serde_json::Value;

use crate::store::Store;
use crate::unread::is_notification_suppressed;

/// A desktop notification for a new post.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub post: PostId,
    pub channel: ChannelId,
    pub team: TeamId,
    /// The thread's root for a reply under Collapsed Reply Threads (the notification opens
    /// the thread); empty otherwise (it opens the chat).
    pub thread: PostId,
    /// The chat's name, "Direct Message", or "Reply in …" for a thread reply.
    pub title: String,
    /// The sender's name (`override_username` when the server allows it).
    pub sender: String,
    /// The message (Markdown), or an attachment's fallback, pretext or text when it has none.
    pub text: String,
    /// What the body says when the text is empty.
    pub upload: Upload,
    /// The sound to play (`desktop_notification_sound`), or none when sound is off.
    pub sound: Option<String>,
    /// `force_notification`: shown even in the chat being looked at.
    pub forced: bool,
}

/// What a post without text carried, for the body ("@bob uploaded an image").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upload {
    None,
    /// An image file.
    Image,
    /// Other files.
    File,
    /// A message attachment with an image.
    PostedImage,
}

/// Why a post doesn't notify (the webapp's `reason`s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    OwnPost,
    SystemMessage,
    Suppressed,
    NotMember,
    Muted,
    /// My status is Do not disturb or Out of office.
    Status,
    LevelNone,
    NotMentioned,
    NotFollowingThread,
}

impl Notification {
    /// The body: `@sender: text`, with the text already stripped of Markdown by the caller
    /// (`plain_text`); "@sender uploaded an image" and the like without text.
    pub fn body(&self, plain_text: &str) -> String {
        let text = plain_text.trim();
        if !text.is_empty() {
            return format!("@{}: {text}", self.sender);
        }
        let what = match self.upload {
            Upload::Image => "uploaded an image",
            Upload::File => "uploaded a file",
            Upload::PostedImage => "posted an image",
            Upload::None => "posted a message",
        };
        format!("@{} {what}", self.sender)
    }
}

const DEFAULT_SOUND: &str = "Bing";

impl Store {
    /// The notification a `posted` event gives me, or why there is none. Call it after the
    /// event was applied.
    pub fn notification(&self, posted: &Posted) -> Result<Notification, Skip> {
        let post = &posted.post;
        let me = self.users.get(&self.me);
        let from_webhook =
            matches!(post.props.get("from_webhook"), Some(Value::String(v)) if v == "true");
        if post.user_id == self.me && !from_webhook {
            return Err(Skip::OwnPost);
        }
        if post.is_system() && !is_me_added(post, self.me.as_str()) {
            return Err(Skip::SystemMessage);
        }
        if is_notification_suppressed(post) {
            return Err(Skip::Suppressed);
        }
        let member = self
            .channel_members
            .get(&post.channel_id)
            .ok_or(Skip::NotMember)?;
        let forced = is_forced(post);
        let channel = self.channels.get(&post.channel_id);
        let channel_type = channel
            .map(|channel| channel.channel_type.as_str().to_owned())
            .unwrap_or_else(|| posted.channel_type.clone());
        let crt_reply = self.crt_enabled() && !post.root_id.is_empty();
        let user_prop = |key: &str| {
            me.and_then(|me| me.notify_props.get(key))
                .map(String::as_str)
        };
        let member_prop = |key: &str| member.notify_props.get(key).map(String::as_str);

        if !forced {
            if member.is_muted() {
                return Err(Skip::Muted);
            }
            let status = self.statuses.get(&self.me).map(|s| s.status.as_str());
            if matches!(status, Some("dnd" | "ooo")) {
                return Err(Skip::Status);
            }
            let channel_level = member_prop("desktop").unwrap_or("default");
            let mut level = channel_level;
            if level == "default" {
                level = user_prop("desktop").unwrap_or("all");
            }
            let group = channel_type == "G";
            if group && channel_level == "default" && user_prop("desktop") == Some("mention") {
                level = "all";
            }
            let mentioned =
                posted.mentions.contains(&self.me) || posted.followers.contains(&self.me);
            if level == "none" {
                return Err(Skip::LevelNone);
            } else if group && level == "mention" {
                let ignore_channel = match member_prop("ignore_channel_mentions") {
                    Some("on") => true,
                    Some("off") => false,
                    _ => user_prop("channel") == Some("false"),
                };
                let text = mentionable_text(post);
                if !self
                    .notify_mention_keys(ignore_channel)
                    .iter()
                    .any(|key| key.matches(&text))
                {
                    return Err(Skip::NotMentioned);
                }
            } else if level == "mention" && !mentioned && channel_type != "D" {
                return Err(Skip::NotMentioned);
            } else if crt_reply && level == "all" && !posted.followers.contains(&self.me) {
                return Err(Skip::NotFollowingThread);
            }
        }

        let mut title = match channel {
            Some(channel) if channel.channel_type == ChannelType::Direct => {
                "Direct Message".to_owned()
            }
            Some(channel) => channel.display_name.clone(),
            None => String::new(),
        };
        if title.is_empty() {
            title = if channel_type == "D" {
                "Direct Message".to_owned()
            } else {
                posted.channel_display_name.clone()
            };
        }
        if crt_reply {
            title = format!("Reply in {title}");
        }

        let (text, posted_image) = notify_text(post);
        let upload = if !post.file_ids.is_empty() || posted.other_file == "true" {
            if posted.image == "true"
                || post
                    .metadata
                    .iter()
                    .flat_map(|m| &m.files)
                    .any(|f| f.is_image())
            {
                Upload::Image
            } else {
                Upload::File
            }
        } else if posted_image {
            Upload::PostedImage
        } else {
            Upload::None
        };

        let sound_on = match member_prop("desktop_sound") {
            Some("on") => true,
            Some("off") => false,
            _ => user_prop("desktop_sound").is_none_or(|sound| sound == "true"),
        };
        let sound = sound_on.then(|| {
            [
                member_prop("desktop_notification_sound"),
                user_prop("desktop_notification_sound"),
            ]
            .into_iter()
            .flatten()
            .find(|sound| !sound.is_empty() && *sound != "default" && *sound != "Default")
            .unwrap_or(DEFAULT_SOUND)
            .to_owned()
        });

        Ok(Notification {
            post: post.id.clone(),
            channel: post.channel_id.clone(),
            team: channel
                .map(|channel| channel.team_id.clone())
                .filter(|team| !team.as_str().is_empty())
                .unwrap_or_else(|| posted.team_id.clone()),
            thread: if crt_reply {
                post.root_id.clone()
            } else {
                PostId::default()
            },
            title,
            sender: self.notification_sender(post, &posted.sender_name),
            text,
            upload,
            sound,
            forced,
        })
    }

    /// `getNotificationUsername`: `override_username` when the server allows it, the
    /// sender's name in my format, the event's `sender_name`, or "Someone".
    fn notification_sender(&self, post: &mm_model::Post, sender_name: &str) -> String {
        if let Some(Value::String(name)) = post.props.get("override_username")
            && !name.is_empty()
            && self.config.bool("EnablePostUsernameOverride")
        {
            return name.clone();
        }
        if let Some(user) = self.users.get(&post.user_id) {
            return self.name_format().display(user);
        }
        if !sender_name.is_empty() {
            return sender_name.trim_start_matches('@').to_owned();
        }
        "Someone".to_owned()
    }

    /// `getAllUserMentionKeys` for a GM at the "mention" level: `@username`, my custom keys,
    /// my first name (case-sensitive) and, unless ignored, `@channel`, `@all` and `@here`.
    /// Group mentions aren't known to the store yet.
    pub fn notify_mention_keys(&self, ignore_channel_mentions: bool) -> Vec<MentionKey> {
        let Some(me) = self.users.get(&self.me) else {
            return Vec::new();
        };
        let props = &me.notify_props;
        let mut keys = vec![MentionKey::new(format!("@{}", me.username), false)];
        if let Some(custom) = props.get("mention_keys") {
            keys.extend(
                custom
                    .split(',')
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(|key| MentionKey::new(key, false)),
            );
        }
        if props.get("first_name").map(String::as_str) == Some("true") && !me.first_name.is_empty()
        {
            keys.push(MentionKey::new(me.first_name.clone(), true));
        }
        if props.get("channel").map(String::as_str) == Some("true") && !ignore_channel_mentions {
            keys.extend(["@channel", "@all", "@here"].map(|key| MentionKey::new(key, false)));
        }
        keys
    }
}

/// A word that mentions me, as the webapp matches it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionKey {
    pub key: String,
    pub case_sensitive: bool,
}

impl MentionKey {
    pub fn new(key: impl Into<String>, case_sensitive: bool) -> Self {
        Self {
            key: key.into(),
            case_sensitive,
        }
    }

    /// The webapp's pattern: `(^|\W)key(\b|_+\b)` (JavaScript's ASCII `\w`), or the key
    /// anywhere when it has CJK or Hangul characters.
    pub fn matches(&self, text: &str) -> bool {
        let key: Vec<char> = self.key.chars().collect();
        if key.is_empty() {
            return false;
        }
        let text: Vec<char> = text.chars().collect();
        let same = |a: char, b: char| {
            a == b || (!self.case_sensitive && a.to_lowercase().eq(b.to_lowercase()))
        };
        let anywhere = key.iter().any(|c| is_cjkr(*c));
        let word = |at: usize| {
            text.get(at)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
        };
        let boundary = |at: usize| (at > 0 && word(at - 1)) != word(at);
        (0..text.len().saturating_sub(key.len() - 1)).any(|start| {
            let end = start + key.len();
            if !text[start..end].iter().zip(&key).all(|(a, b)| same(*a, *b)) {
                return false;
            }
            if anywhere {
                return true;
            }
            if start > 0 && word(start - 1) {
                return false;
            }
            if boundary(end) {
                return true;
            }
            let mut underscores = end;
            while text.get(underscores) == Some(&'_') {
                underscores += 1;
            }
            underscores > end && boundary(underscores)
        })
    }
}

/// `cjkrPattern` in `utils/text_formatting.tsx`.
fn is_cjkr(c: char) -> bool {
    matches!(c,
        '\u{3000}'..='\u{303f}' | '\u{3040}'..='\u{309f}' | '\u{30a0}'..='\u{30ff}'
        | '\u{ff00}'..='\u{ff9f}' | '\u{4e00}'..='\u{9faf}' | '\u{3400}'..='\u{4dbf}'
        | '\u{ac00}'..='\u{d7a3}')
}

/// `force_notification` set (a non-empty value).
fn is_forced(post: &mm_model::Post) -> bool {
    match post.props.get("force_notification") {
        Some(Value::Bool(forced)) => *forced,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Null) | None => false,
        Some(_) => true,
    }
}

/// `isUserAddedInChannel`: "… added you to the channel".
fn is_me_added(post: &mm_model::Post, me: &str) -> bool {
    post.post_type == "system_add_to_channel"
        && matches!(post.props.get("addedUserId"), Some(Value::String(id)) if id == me)
}

fn attachments(post: &mm_model::Post) -> &[Value] {
    match post.props.get("attachments") {
        Some(Value::Array(attachments)) => attachments,
        _ => &[],
    }
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The text a notification shows, and whether an attachment has an image.
fn notify_text(post: &mm_model::Post) -> (String, bool) {
    let mut text = post.message.clone();
    let mut image = false;
    for attachment in attachments(post) {
        if text.is_empty() {
            text = ["fallback", "pretext", "text"]
                .iter()
                .map(|key| field(attachment, key))
                .find(|value| !value.is_empty())
                .unwrap_or_default()
                .to_owned();
        }
        image |= !field(attachment, "image_url").is_empty();
    }
    (text, image)
}

/// The message with its attachments' texts, without code (where mentions don't count), for
/// matching mention keys in a GM.
fn mentionable_text(post: &mm_model::Post) -> String {
    let mut text = post.message.clone();
    let mut append = |part: &str| {
        if !part.is_empty() {
            text.push('\n');
            text.push_str(part);
        }
    };
    for attachment in attachments(post) {
        for key in ["pretext", "title", "text", "footer"] {
            append(field(attachment, key));
        }
        if let Some(Value::Array(fields)) = attachment.get("fields") {
            for item in fields {
                append(field(item, "title"));
                append(field(item, "value"));
            }
        }
    }
    strip_code(&text)
}

/// Code blocks (```` ``` ```` / `~~~` fences) and inline code spans removed.
fn strip_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            out.push('\n');
            continue;
        }
        if let Some(open) = ["```", "~~~"].into_iter().find(|f| trimmed.starts_with(f)) {
            fence = Some(open);
            out.push('\n');
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find('`') {
            let ticks = rest[start..].chars().take_while(|c| *c == '`').count();
            let closing = "`".repeat(ticks);
            let after = &rest[start + ticks..];
            match after.find(&closing) {
                Some(end) => {
                    out.push_str(&rest[..start]);
                    out.push(' ');
                    rest = &after[end + ticks..];
                }
                None => break,
            }
        }
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
#[path = "notify_tests.rs"]
mod tests;
