// SPDX-License-Identifier: AGPL-3.0-only

//! What Sense reads of a post (MatterLite-Sense.md §3, §9.1).

use mm_model::{Post, PostId};

use crate::text;

/// A message of a chat, in `(create_at, id)` order.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: PostId,
    /// `create_at`, ms since the epoch.
    pub at: i64,
    /// The author's display name; its words are left out of titles.
    pub user: String,
    /// The cleaned message plus the names of its attachments.
    pub text: String,
    /// The root of a reply: replies never start a segment and take their root's.
    pub root: Option<PostId>,
}

impl Message {
    /// The message Sense reads of `post`: none for deleted, system and empty posts.
    pub fn of(post: &Post, user: &str) -> Option<Message> {
        if post.is_deleted() || !matches!(post.post_type.as_str(), "" | "me") {
            return None;
        }
        let mut text = text::clean(&post.message);
        for file in post.metadata.iter().flat_map(|metadata| &metadata.files) {
            if file.delete_at == 0 && !file.name.is_empty() {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&file.name);
            }
        }
        if text.is_empty() {
            return None;
        }
        Some(Message {
            id: post.id.clone(),
            at: post.create_at,
            user: user.to_owned(),
            text,
            root: (!post.root_id.is_empty()).then(|| post.root_id.clone()),
        })
    }
}
