// SPDX-License-Identifier: AGPL-3.0-only

//! Disk use of one account (Settings → Storage, MatterLite.md §8.7; M9 step 4c): its folder by
//! part, and each chat's messages and downloaded files.

use std::path::Path;

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Text};
use mm_model::ChannelId;

use crate::error::CacheError;

/// What one account keeps on this computer, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageUsage {
    /// The account's whole folder.
    pub total: u64,
    /// `cache.sqlite` with its journal: messages, the search index, everything else cached.
    pub database: u64,
    /// Downloaded attachments (`files/`), with thumbnails and previews.
    pub files: u64,
    /// Profile pictures, custom emoji and link-preview images (`images/`).
    pub images: u64,
    /// Cached messages.
    pub messages: i64,
    /// Downloaded attachments (not evicted), and their size as the server gave it (what the
    /// chats add up to; `files` is what the folder holds, thumbnails included).
    pub downloaded: i64,
    pub downloaded_bytes: i64,
    /// Chats with cached messages or downloaded files, the largest first.
    pub chats: Vec<ChatUsage>,
}

/// One chat's share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatUsage {
    pub channel: ChannelId,
    pub messages: i64,
    /// Downloaded attachments and their size (as the server gave it).
    pub files: i64,
    pub file_bytes: i64,
}

pub(crate) fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => dir_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

/// The disk use of the account in `account_dir`. Reads the cache through its own read-only
/// connection, and walks the folders: run it off the UI thread.
pub fn storage_usage(account_dir: &Path) -> Result<StorageUsage, CacheError> {
    let database = ["cache.sqlite", "cache.sqlite-wal", "cache.sqlite-shm"]
        .iter()
        .filter_map(|name| std::fs::metadata(account_dir.join(name)).ok())
        .map(|meta| meta.len())
        .sum();
    let mut usage = StorageUsage {
        total: dir_size(account_dir),
        database,
        files: dir_size(&account_dir.join("files")),
        images: dir_size(&account_dir.join("images")),
        ..StorageUsage::default()
    };
    let path = account_dir.join("cache.sqlite");
    if !path.is_file() {
        return Ok(usage);
    }
    let mut conn = crate::db::open_reader(&path)?;

    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type = Text)]
        channel_id: String,
        #[diesel(sql_type = BigInt)]
        messages: i64,
        #[diesel(sql_type = BigInt)]
        files: i64,
        #[diesel(sql_type = BigInt)]
        file_bytes: i64,
    }
    let rows: Vec<Row> = diesel::sql_query(
        "SELECT channel_id, SUM(messages) AS messages, SUM(files) AS files,
                SUM(file_bytes) AS file_bytes
         FROM (
           SELECT channel_id, COUNT(*) AS messages, 0 AS files, 0 AS file_bytes
             FROM posts GROUP BY channel_id
           UNION ALL
           SELECT channel_id, 0, COUNT(*), COALESCE(SUM(size), 0)
             FROM files WHERE dl_state = 'done' GROUP BY channel_id
         )
         GROUP BY channel_id",
    )
    .load(&mut conn)?;
    let mut chats: Vec<ChatUsage> = rows
        .into_iter()
        .filter(|row| !row.channel_id.is_empty())
        .map(|row| ChatUsage {
            channel: ChannelId::new(row.channel_id),
            messages: row.messages,
            files: row.files,
            file_bytes: row.file_bytes,
        })
        .collect();
    usage.messages = chats.iter().map(|chat| chat.messages).sum();
    usage.downloaded = chats.iter().map(|chat| chat.files).sum();
    usage.downloaded_bytes = chats.iter().map(|chat| chat.file_bytes).sum();
    chats.sort_by(|a, b| {
        (b.file_bytes, b.messages, &a.channel).cmp(&(a.file_bytes, a.messages, &b.channel))
    });
    usage.chats = chats;
    Ok(usage)
}
