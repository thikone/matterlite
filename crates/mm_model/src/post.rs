// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::de::null_default;
use crate::ids::{ChannelId, EmojiId, FileId, PostId, UserId};
use crate::user::User;

/// A post (`server/public/model/post.go`). Timestamps are milliseconds since the epoch; `0`
/// means "not set" (`edit_at == 0`: never edited, `delete_at == 0`: not deleted).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Post {
    pub id: PostId,
    pub create_at: i64,
    pub update_at: i64,
    pub edit_at: i64,
    pub delete_at: i64,
    pub is_pinned: bool,
    pub user_id: UserId,
    pub channel_id: ChannelId,
    /// Empty for a root post.
    pub root_id: PostId,
    pub original_id: PostId,
    pub message: String,
    /// Empty for a normal post; `system_*` types are rendered by the client from `props`.
    #[serde(rename = "type")]
    pub post_type: String,
    #[serde(deserialize_with = "null_default")]
    pub props: Map<String, Value>,
    pub hashtags: String,
    #[serde(deserialize_with = "null_default")]
    pub file_ids: Vec<FileId>,
    /// `"{user_id}:{epoch_ms}"` of an optimistic post; the server echoes it back.
    pub pending_post_id: String,
    pub has_reactions: bool,
    pub remote_id: Option<String>,
    pub reply_count: i64,
    pub last_reply_at: i64,
    #[serde(deserialize_with = "null_default")]
    pub participants: Vec<User>,
    pub is_following: Option<bool>,
    pub metadata: Option<PostMetadata>,
}

impl Post {
    pub fn is_root(&self) -> bool {
        self.root_id.is_empty()
    }

    pub fn is_deleted(&self) -> bool {
        self.delete_at != 0
    }

    pub fn is_system(&self) -> bool {
        self.post_type.starts_with("system_")
    }

    /// Only I see it, for this session: a slash command's reply or a server notice
    /// (`PostTypeEphemeral`).
    pub fn is_ephemeral(&self) -> bool {
        self.post_type == "system_ephemeral"
    }
}

/// Data the server attaches to a post (`server/public/model/post_metadata.go`). Embeds,
/// images, priority and acknowledgements stay untyped until the renderer needs them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostMetadata {
    #[serde(deserialize_with = "null_default")]
    pub embeds: Vec<Value>,
    #[serde(deserialize_with = "null_default")]
    pub emojis: Vec<Emoji>,
    #[serde(deserialize_with = "null_default")]
    pub files: Vec<FileInfo>,
    #[serde(deserialize_with = "null_default")]
    pub images: Map<String, Value>,
    #[serde(deserialize_with = "null_default")]
    pub reactions: Vec<Reaction>,
    pub priority: Option<Value>,
    #[serde(deserialize_with = "null_default")]
    pub acknowledgements: Vec<Value>,
}

/// A page of posts (`server/public/model/post_list.go`). `order` is newest first; `posts` may
/// hold more posts than `order` (root posts of replies).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostList {
    #[serde(deserialize_with = "null_default")]
    pub order: Vec<PostId>,
    #[serde(deserialize_with = "null_default")]
    pub posts: HashMap<PostId, Post>,
    /// Empty when this page reaches the newest post.
    pub next_post_id: PostId,
    /// Empty when this page reaches the oldest post.
    pub prev_post_id: PostId,
    pub has_next: Option<bool>,
    /// Older history is hidden by a license limit when this is set.
    pub first_inaccessible_post_time: i64,
    /// Search results only: the words the server matched in each post.
    #[serde(
        deserialize_with = "null_default",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub matches: HashMap<PostId, Vec<String>>,
}

impl PostList {
    /// The posts in `order` (newest first), skipping ids missing from `posts`.
    pub fn ordered(&self) -> impl Iterator<Item = &Post> {
        self.order.iter().filter_map(|id| self.posts.get(id))
    }
}

/// A post waiting to be sent at a time (`server/public/model/scheduled_post.go`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduledPost {
    pub id: String,
    pub create_at: i64,
    pub update_at: i64,
    pub user_id: UserId,
    pub channel_id: ChannelId,
    pub root_id: PostId,
    pub message: String,
    #[serde(deserialize_with = "null_default")]
    pub file_ids: Vec<FileId>,
    pub scheduled_at: i64,
    pub processed_at: i64,
    /// Why sending failed (`unknown`, `channel_archived`, …); empty while waiting.
    pub error_code: String,
    /// `weekly` for a post sent again every week (servers with `RecurringScheduledPosts`), else
    /// empty.
    pub repeat_type: String,
    /// The IANA zone a weekly post keeps its local time in; empty for a post sent once.
    pub repeat_timezone: String,
}

impl ScheduledPost {
    /// The `repeat_type` of a post sent again every week.
    pub const WEEKLY: &'static str = "weekly";

    /// Sent again every week (`isRecurringScheduledPost`).
    pub fn is_recurring(&self) -> bool {
        self.repeat_type == Self::WEEKLY
    }
}

/// A message not sent yet, kept on the server so the other apps show it
/// (`server/public/model/draft.go`; `ServiceSettings.AllowSyncedDrafts`). `root_id` is empty
/// for a chat's message box. The server sets `update_at` when it saves one; `metadata.files`
/// comes with the files of `file_ids`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub create_at: i64,
    pub update_at: i64,
    pub delete_at: i64,
    pub user_id: UserId,
    pub channel_id: ChannelId,
    pub root_id: PostId,
    pub message: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(deserialize_with = "null_default")]
    pub props: Map<String, Value>,
    #[serde(deserialize_with = "null_default")]
    pub file_ids: Vec<FileId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<PostMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<Value>,
}

/// An emoji reaction (`server/public/model/reaction.go`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reaction {
    pub user_id: UserId,
    pub post_id: PostId,
    pub emoji_name: String,
    pub create_at: i64,
    pub update_at: i64,
    pub delete_at: i64,
    pub channel_id: ChannelId,
    pub remote_id: Option<String>,
}

/// An uploaded file (`server/public/model/file_info.go`). `mini_preview` is a base64 tiny JPEG
/// for placeholders.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileInfo {
    pub id: FileId,
    pub user_id: UserId,
    pub post_id: PostId,
    pub channel_id: ChannelId,
    pub create_at: i64,
    pub update_at: i64,
    pub delete_at: i64,
    pub name: String,
    pub extension: String,
    pub size: i64,
    pub mime_type: String,
    pub width: i64,
    pub height: i64,
    pub has_preview_image: bool,
    pub mini_preview: Option<String>,
    pub remote_id: Option<String>,
    pub archived: bool,
}

impl FileInfo {
    /// An image the server made a thumbnail and preview of.
    pub fn is_image(&self) -> bool {
        self.mime_type.starts_with("image/") || self.width > 0 && self.height > 0
    }
}

/// A page of file search results (`FileInfoList`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileInfoList {
    #[serde(deserialize_with = "null_default")]
    pub order: Vec<FileId>,
    #[serde(deserialize_with = "null_default")]
    pub file_infos: HashMap<FileId, FileInfo>,
    pub next_file_info_id: String,
    pub prev_file_info_id: String,
    pub has_next: Option<bool>,
    pub first_inaccessible_file_time: i64,
}

impl FileInfoList {
    /// The files in `order`, skipping ids missing from `file_infos`.
    pub fn ordered(&self) -> impl Iterator<Item = &FileInfo> {
        self.order.iter().filter_map(|id| self.file_infos.get(id))
    }
}

/// The answer to `POST /files`: the uploaded files in the order sent, with the client ids
/// that were sent with them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileUploadResponse {
    #[serde(deserialize_with = "null_default")]
    pub file_infos: Vec<FileInfo>,
    #[serde(deserialize_with = "null_default")]
    pub client_ids: Vec<String>,
}

/// A custom emoji (`server/public/model/emoji.go`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Emoji {
    pub id: EmojiId,
    pub create_at: i64,
    pub update_at: i64,
    pub delete_at: i64,
    pub creator_id: UserId,
    pub name: String,
}

#[cfg(test)]
#[path = "post_tests.rs"]
mod tests;
