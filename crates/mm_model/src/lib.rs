// SPDX-License-Identifier: AGPL-3.0-only

//! Mattermost API types.
//!
//! Field names follow the Go structs in the server's `server/public/model` (the wire format).
//! Every struct is tolerant: missing fields take their defaults, unknown fields are ignored and
//! `null` for a list or map (a nil Go slice or map) reads as empty, because servers add fields
//! with every release. See `docs/WebApp.md` §8 for what the fields mean.

mod de;

pub mod bookmark;
pub mod channel;
pub mod command;
pub mod config;
pub mod dialog;
pub mod error;
pub mod ids;
pub mod post;
pub mod preference;
pub mod role;
pub mod security;
pub mod team;
pub mod thread;
pub mod token;
pub mod user;
pub mod version;
pub mod ws;

pub use bookmark::{ChannelBookmark, UpdatedBookmark};
pub use channel::{
    Channel, ChannelMember, ChannelStats, ChannelType, OrderedSidebarCategories, SidebarCategory,
};
pub use command::{AutocompleteSuggestion, CommandResponse};
pub use config::{ClientConfig, CollapsedThreads};
pub use dialog::{Dialog, DialogElement, DialogOption, OpenDialogRequest, SubmitDialogResponse};
pub use error::AppError;
pub use ids::{CategoryId, ChannelId, EmojiId, FileId, PostId, TeamId, UserId, is_valid_id};
pub use post::{
    Draft, Emoji, FileInfo, FileInfoList, FileUploadResponse, Post, PostList, PostMetadata,
    Reaction, ScheduledPost,
};
pub use preference::Preference;
pub use role::Role;
pub use security::{CreatedAccessToken, MfaSecret, UserAccessToken, UserSession};
pub use team::{Team, TeamMember, TeamUnread};
pub use thread::{ThreadList, ThreadResponse};
pub use token::SessionToken;
pub use user::{Status, User};
pub use version::ServerVersion;
