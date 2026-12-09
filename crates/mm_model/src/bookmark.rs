// SPDX-License-Identifier: AGPL-3.0-only

//! Channel bookmarks (`server/public/model/channel_bookmark.go`): links and files pinned to the
//! top of a channel. A licensed server only (M6 step 11).

use serde::{Deserialize, Serialize};

use crate::{ChannelId, FileId, FileInfo, UserId};

/// At most this many per channel (`MaxBookmarksPerChannel`).
pub const MAX_BOOKMARKS: usize = 50;
/// A bookmark's name is at most this many characters (`DisplayNameMaxRunes`).
pub const MAX_BOOKMARK_NAME: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelBookmark {
    pub id: String,
    pub create_at: i64,
    pub update_at: i64,
    pub delete_at: i64,
    pub channel_id: ChannelId,
    pub owner_id: UserId,
    pub file_id: FileId,
    pub display_name: String,
    pub sort_order: i64,
    pub link_url: String,
    pub image_url: String,
    /// An emoji's name, without colons.
    pub emoji: String,
    /// `link`, `file` or `board` (made by Boards, not through the bookmarks API).
    #[serde(rename = "type")]
    pub kind: String,
    pub target_id: String,
    pub original_id: String,
    pub parent_id: String,
    /// A file bookmark's file (left out when I may not see it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileInfo>,
}

impl ChannelBookmark {
    pub fn is_file(&self) -> bool {
        self.kind == "file"
    }

    /// The address a link (or board) bookmark opens.
    pub fn url(&self) -> Option<&str> {
        (matches!(self.kind.as_str(), "link" | "board") && !self.link_url.is_empty())
            .then_some(self.link_url.as_str())
    }
}

/// The answer to a bookmark change (`UpdateChannelBookmarkResponse`): changing a file
/// bookmark's file makes a new bookmark and deletes the old one.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct UpdatedBookmark {
    pub updated: Option<ChannelBookmark>,
    pub deleted: Option<ChannelBookmark>,
}
