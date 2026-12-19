// SPDX-License-Identifier: AGPL-3.0-only

//! Attachments (MatterLite.md §8.3, §8.6): every `FileInfo` of a cached post (or of a file
//! search) has a row with its download state (the text index is `file_texts`). Writing a post
//! records its files; a deleted post's files, or files an edit removed, become `gone`.

use std::collections::HashSet;

use diesel::prelude::*;
use diesel::sql_types::{BigInt, Text};
use diesel::sqlite::SqliteConnection;
use mm_model::{ChannelId, FileId, FileInfo, Post, PostId};

use crate::error::CacheError;
use crate::schema::{channel_file_sync, files};

/// Where a file's bytes stand (§8.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DlState {
    /// Not downloaded yet.
    Pending,
    Done,
    /// Downloaded, then deleted for the quota; its text stays.
    Evicted,
    /// Over the size limit for automatic downloads.
    SkippedSize,
    /// Automatic downloads are off (or images only) for it.
    SkippedPolicy,
    /// `403`: not retried.
    Denied,
    /// Deleted on the server (`404`/`410`, a deleted post or file).
    Gone,
    /// The last attempt failed; retried with backoff.
    Failed,
}

impl DlState {
    pub const ALL: [DlState; 8] = [
        Self::Pending,
        Self::Done,
        Self::Evicted,
        Self::SkippedSize,
        Self::SkippedPolicy,
        Self::Denied,
        Self::Gone,
        Self::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Evicted => "evicted",
            Self::SkippedSize => "skipped_size",
            Self::SkippedPolicy => "skipped_policy",
            Self::Denied => "denied",
            Self::Gone => "gone",
            Self::Failed => "failed",
        }
    }

    pub fn parse(text: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == text)
            .unwrap_or(Self::Pending)
    }
}

/// A file's row.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredFile {
    pub info: FileInfo,
    /// Relative to the account's files folder, once downloaded.
    pub local_path: Option<String>,
    pub dl_state: DlState,
    pub dl_error: Option<String>,
    pub dl_attempts: u32,
    pub sha256: Option<String>,
    /// When it was last opened (ms), for eviction.
    pub last_access: Option<i64>,
}

/// A download's outcome ([`crate::Op::SetFileDownload`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDownload {
    pub id: FileId,
    pub state: DlState,
    pub local_path: Option<String>,
    pub error: Option<String>,
    pub attempts: u32,
    pub sha256: Option<String>,
}

/// Files in one download state: how many and their total size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileCount {
    pub files: i64,
    pub bytes: i64,
}

pub(crate) type Row = (
    String,
    Option<String>,
    String,
    Option<String>,
    i32,
    Option<String>,
    Option<i64>,
);

pub(crate) fn columns() -> (
    files::json,
    files::local_path,
    files::dl_state,
    files::dl_error,
    files::dl_attempts,
    files::sha256,
    files::last_access,
) {
    (
        files::json,
        files::local_path,
        files::dl_state,
        files::dl_error,
        files::dl_attempts,
        files::sha256,
        files::last_access,
    )
}

pub(crate) fn stored(row: Row) -> Option<StoredFile> {
    let (json, local_path, dl_state, dl_error, dl_attempts, sha256, last_access) = row;
    Some(StoredFile {
        info: serde_json::from_str(&json).ok()?,
        local_path,
        dl_state: DlState::parse(&dl_state),
        dl_error,
        dl_attempts: dl_attempts.max(0) as u32,
        sha256,
        last_access,
    })
}

/// Records a file's metadata, keeping its states.
pub(crate) fn put_file(conn: &mut SqliteConnection, file: &FileInfo) -> QueryResult<()> {
    if file.id.as_str().is_empty() {
        return Ok(());
    }
    if file.delete_at > 0 {
        return mark_gone(conn, &[file.id.as_str()]);
    }
    let json = serde_json::to_string(file).expect("file infos serialize");
    diesel::insert_into(files::table)
        .values((
            files::id.eq(file.id.as_str()),
            files::post_id.eq(file.post_id.as_str()),
            files::channel_id.eq(file.channel_id.as_str()),
            files::user_id.eq(file.user_id.as_str()),
            files::name.eq(&file.name),
            files::extension.eq(&file.extension),
            files::size.eq(file.size),
            files::create_at.eq(file.create_at),
            files::json.eq(&json),
        ))
        .on_conflict(files::id)
        .do_update()
        .set((
            files::post_id.eq(file.post_id.as_str()),
            files::channel_id.eq(file.channel_id.as_str()),
            files::user_id.eq(file.user_id.as_str()),
            files::name.eq(&file.name),
            files::extension.eq(&file.extension),
            files::size.eq(file.size),
            files::create_at.eq(file.create_at),
            files::json.eq(&json),
        ))
        .execute(conn)?;
    Ok(())
}

/// Records a post's files; those it no longer has (an edit removed them) become `gone`.
pub(crate) fn put_post_files(conn: &mut SqliteConnection, post: &Post) -> QueryResult<()> {
    let mut keep: HashSet<String> = post.file_ids.iter().map(FileId::to_string).collect();
    if let Some(metadata) = &post.metadata {
        for file in &metadata.files {
            let mut file = file.clone();
            // Files in a post's metadata belong to it.
            if file.post_id.as_str().is_empty() {
                file.post_id = post.id.clone();
            }
            if file.channel_id.as_str().is_empty() {
                file.channel_id = post.channel_id.clone();
            }
            if file.user_id.as_str().is_empty() {
                file.user_id = post.user_id.clone();
            }
            if file.create_at == 0 {
                file.create_at = post.create_at;
            }
            put_file(conn, &file)?;
            if file.delete_at == 0 {
                keep.insert(file.id.to_string());
            }
        }
    }
    let known: Vec<String> = files::table
        .filter(files::post_id.eq(post.id.as_str()))
        .filter(files::dl_state.ne(DlState::Gone.as_str()))
        .select(files::id)
        .load(conn)?;
    let removed: Vec<&str> = known
        .iter()
        .map(String::as_str)
        .filter(|id| !keep.contains(*id))
        .collect();
    mark_gone(conn, &removed)
}

/// A deleted post's files become `gone`.
pub(crate) fn delete_post_files(conn: &mut SqliteConnection, post: &PostId) -> QueryResult<()> {
    let ids: Vec<String> = files::table
        .filter(files::post_id.eq(post.as_str()))
        .select(files::id)
        .load(conn)?;
    mark_gone(conn, &ids.iter().map(String::as_str).collect::<Vec<_>>())
}

/// `gone`, with their text out of the index. The bytes are the pipeline's to delete (it
/// finds them by `local_path`).
fn mark_gone(conn: &mut SqliteConnection, ids: &[&str]) -> QueryResult<()> {
    for id in ids {
        diesel::update(files::table.filter(files::id.eq(id)))
            .set(files::dl_state.eq(DlState::Gone.as_str()))
            .execute(conn)?;
        crate::file_texts::delete(conn, id)?;
    }
    Ok(())
}

pub(crate) fn set_download(
    conn: &mut SqliteConnection,
    download: &FileDownload,
) -> QueryResult<()> {
    diesel::update(files::table.filter(files::id.eq(download.id.as_str())))
        .set((
            files::dl_state.eq(download.state.as_str()),
            files::local_path.eq(&download.local_path),
            files::dl_error.eq(&download.error),
            files::dl_attempts.eq(download.attempts as i32),
            files::sha256.eq(&download.sha256),
        ))
        .execute(conn)?;
    Ok(())
}

pub(crate) fn set_listed(
    conn: &mut SqliteConnection,
    channel: &ChannelId,
    at: i64,
) -> QueryResult<()> {
    diesel::insert_into(channel_file_sync::table)
        .values((
            channel_file_sync::channel_id.eq(channel.as_str()),
            channel_file_sync::fully_listed.eq(true),
            channel_file_sync::synced_at.eq(at),
        ))
        .on_conflict(channel_file_sync::channel_id)
        .do_update()
        .set((
            channel_file_sync::fully_listed.eq(true),
            channel_file_sync::synced_at.eq(at),
        ))
        .execute(conn)?;
    Ok(())
}

/// The chats whose whole file list is known.
pub(crate) fn listed_chats(conn: &mut SqliteConnection) -> Result<HashSet<ChannelId>, CacheError> {
    let ids: Vec<String> = channel_file_sync::table
        .filter(channel_file_sync::fully_listed.eq(true))
        .select(channel_file_sync::channel_id)
        .load(conn)?;
    Ok(ids.into_iter().map(ChannelId::new).collect())
}

pub(crate) fn forget(conn: &mut SqliteConnection, id: &FileId) -> QueryResult<()> {
    diesel::update(
        files::table
            .filter(files::id.eq(id.as_str()))
            .filter(files::dl_state.ne(DlState::Gone.as_str())),
    )
    .set((
        files::dl_state.eq(DlState::Evicted.as_str()),
        files::local_path.eq(None::<String>),
    ))
    .execute(conn)?;
    crate::file_texts::delete(conn, id.as_str())
}

pub(crate) fn touch(conn: &mut SqliteConnection, id: &FileId, at: i64) -> QueryResult<()> {
    diesel::update(files::table.filter(files::id.eq(id.as_str())))
        .set(files::last_access.eq(Some(at)))
        .execute(conn)?;
    Ok(())
}

/// A chat's files, newest first (`gone` ones and uploads not in a post yet left out).
pub(crate) fn channel_files(
    conn: &mut SqliteConnection,
    channel: &ChannelId,
) -> Result<Vec<StoredFile>, CacheError> {
    let rows: Vec<Row> = files::table
        .filter(files::channel_id.eq(channel.as_str()))
        .filter(files::dl_state.ne(DlState::Gone.as_str()))
        .filter(files::post_id.ne(""))
        .order((files::create_at.desc(), files::id))
        .select(columns())
        .load(conn)?;
    Ok(rows.into_iter().filter_map(stored).collect())
}

pub(crate) fn file(
    conn: &mut SqliteConnection,
    id: &FileId,
) -> Result<Option<StoredFile>, CacheError> {
    let row: Option<Row> = files::table
        .filter(files::id.eq(id.as_str()))
        .select(columns())
        .first(conn)
        .optional()?;
    Ok(row.and_then(stored))
}

/// Files in `states`, newest first, at most `limit`.
pub(crate) fn files_in(
    conn: &mut SqliteConnection,
    states: &[DlState],
    limit: i64,
) -> Result<Vec<StoredFile>, CacheError> {
    let states: Vec<&str> = states.iter().map(|state| state.as_str()).collect();
    let rows: Vec<Row> = files::table
        .filter(files::dl_state.eq_any(states))
        .order((files::create_at.desc(), files::id))
        .limit(limit)
        .select(columns())
        .load(conn)?;
    Ok(rows.into_iter().filter_map(stored).collect())
}

/// Downloaded files whose text is extracted, least recently opened (else oldest) first: what
/// eviction deletes. Files waiting for extraction keep their bytes until it has run.
pub(crate) fn done_by_access(
    conn: &mut SqliteConnection,
    limit: i64,
    with_text: bool,
) -> Result<Vec<StoredFile>, CacheError> {
    let text = if with_text {
        "EXISTS (SELECT 1 FROM file_texts t WHERE t.file_id = files.id)"
    } else {
        "1"
    };
    let rows: Vec<Row> = files::table
        .filter(files::dl_state.eq(DlState::Done.as_str()))
        .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(text))
        .order((
            diesel::dsl::sql::<BigInt>("COALESCE(last_access, create_at)").asc(),
            files::id,
        ))
        .limit(limit)
        .select(columns())
        .load(conn)?;
    Ok(rows.into_iter().filter_map(stored).collect())
}

/// The ids of every file that isn't `gone`: a folder for any other id can be deleted.
pub(crate) fn live_ids(conn: &mut SqliteConnection) -> Result<HashSet<String>, CacheError> {
    let ids: Vec<String> = files::table
        .filter(files::dl_state.ne(DlState::Gone.as_str()))
        .select(files::id)
        .load(conn)?;
    Ok(ids.into_iter().collect())
}

/// How many files are in each download state, and their sizes.
pub(crate) fn counts(conn: &mut SqliteConnection) -> Result<Vec<(DlState, FileCount)>, CacheError> {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = Text)]
        dl_state: String,
        #[diesel(sql_type = BigInt)]
        files: i64,
        #[diesel(sql_type = BigInt)]
        bytes: i64,
    }
    let rows: Vec<Count> = diesel::sql_query(
        "SELECT dl_state, COUNT(*) AS files, COALESCE(SUM(size), 0) AS bytes          FROM files GROUP BY dl_state",
    )
    .load(conn)?;
    Ok(rows
        .into_iter()
        .map(|row| {
            (
                DlState::parse(&row.dl_state),
                FileCount {
                    files: row.files,
                    bytes: row.bytes,
                },
            )
        })
        .collect())
}
