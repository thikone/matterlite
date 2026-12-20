// SPDX-License-Identifier: AGPL-3.0-only

//! The SQLite cache of one account on one server (MatterLite.md §8.3, §8.7).
//!
//! One file per account (`state/servers/<account_id>/cache.sqlite`), diesel over a bundled
//! SQLite with FTS5. On start the sync engine opens it, hydrates a `mm_store::Store` from it to
//! draw the first frame without the network, then hands the connection to the writer thread.
//! From then on every store change goes through [`ops_for`] into the [`Writer`], which commits
//! batches. Reads during the session (search) use [`open_reader`]. A broken file is moved
//! aside and rebuilt by the next sync ([`OpenReport`]).

mod account;
mod accounts;
mod db;
mod error;
mod file_texts;
mod files;
mod hydrate;
mod lifecycle;
mod ops;
mod schema;
mod search;
mod sense;
mod usage;
mod writer;

use std::collections::HashMap;
use std::path::Path;

use diesel::sqlite::SqliteConnection;
use mm_model::ChannelId;
use mm_store::Store;

pub use account::account_id;
pub use accounts::{
    Draft, StoredAccount, UI_STATE_PREFIX, delete_account, delete_unused_accounts, drafts,
    stored_accounts, ui_state,
};
pub use db::{OpenReport, open_reader};
pub use error::CacheError;
pub use file_texts::{
    ExplorerFile, FileText, FileTextHit, MATCH_END, MATCH_START, TextCoverage, TextState,
};
pub use files::{DlState, FileCount, FileDownload, StoredFile};
pub use lifecycle::{FormerChat, OutboxEntry};
pub use ops::{Op, Owner, kv, metadata_ops, ops_for, snapshot_ops};
pub use search::{SearchHit, fts_query};
pub use usage::{ChatUsage, StorageUsage, storage_usage};
pub use writer::{BATCH_OPS, BATCH_WINDOW, Writer};

/// A read-only connection ([`open_reader`]).
pub type Reader = SqliteConnection;

/// An open cache before the session starts: read it, then turn it into the [`Writer`].
pub struct Cache {
    conn: SqliteConnection,
}

impl Cache {
    /// Opens or creates the cache at `path` (MatterLite.md §8.3: WAL, migrations, broken files
    /// moved aside).
    pub fn open(path: &Path) -> Result<(Self, OpenReport), CacheError> {
        let (conn, report) = db::open(path)?;
        Ok((Self { conn }, report))
    }

    /// The cached state, or `None` if the cache was never filled.
    pub fn hydrate(&mut self) -> Result<Option<Store>, CacheError> {
        hydrate::hydrate(&mut self.conn)
    }

    pub fn get_kv(&mut self, key: &str) -> Result<Option<String>, CacheError> {
        hydrate::get_kv(&mut self.conn, key)
    }

    /// Writes ops at once, without the writer thread (setup and tests).
    pub fn apply(&mut self, ops: &[Op]) -> Result<(), CacheError> {
        db::apply(&mut self.conn, ops)
    }

    pub fn search(
        &mut self,
        query: &str,
        channel: Option<&ChannelId>,
        limit: i64,
    ) -> Result<Vec<SearchHit>, CacheError> {
        search::search(&mut self.conn, query, channel, limit)
    }

    /// Posts being sent when the app last stopped, oldest first.
    pub fn outbox(&mut self) -> Result<Vec<OutboxEntry>, CacheError> {
        lifecycle::outbox(&mut self.conn)
    }

    /// Chats I'm no longer a member of, most recently left first.
    pub fn former_chats(&mut self) -> Result<Vec<FormerChat>, CacheError> {
        lifecycle::former_chats(&mut self.conn)
    }

    /// Former chats left before `before` (ms), due for purging with [`Op::PurgeChannel`].
    pub fn expired_former_chats(&mut self, before: i64) -> Result<Vec<ChannelId>, CacheError> {
        lifecycle::expired_former_chats(&mut self.conn, before)
    }

    /// Every chat's stored Sense result.
    pub fn sense_chats(&mut self) -> Result<HashMap<ChannelId, mm_sense::StoredChat>, CacheError> {
        sense::chats(&mut self.conn)
    }

    /// Every chat's Sense corrections.
    pub fn sense_corrections(
        &mut self,
    ) -> Result<HashMap<ChannelId, mm_sense::Corrections>, CacheError> {
        sense::corrections(&mut self.conn)
    }

    /// Every stored message vector of the embedding model `model`.
    pub fn sense_vectors(
        &mut self,
        model: &str,
    ) -> Result<HashMap<mm_model::PostId, (i64, Vec<u8>)>, CacheError> {
        sense::vectors(&mut self.conn, model)
    }

    /// Every stored language-model answer of Sense, by key (its JSON as stored).
    pub fn sense_llm_answers(&mut self) -> Result<HashMap<String, String>, CacheError> {
        sense::llm_answers(&mut self.conn)
    }

    /// Every chat's Sense label set.
    pub fn sense_labels(&mut self) -> Result<HashMap<ChannelId, mm_sense::LabelSet>, CacheError> {
        sense::labels(&mut self.conn)
    }

    /// A chat's files, newest first.
    pub fn channel_files(&mut self, channel: &ChannelId) -> Result<Vec<StoredFile>, CacheError> {
        files::channel_files(&mut self.conn, channel)
    }

    pub fn file(&mut self, id: &mm_model::FileId) -> Result<Option<StoredFile>, CacheError> {
        files::file(&mut self.conn, id)
    }

    /// Files in `states`, newest first, at most `limit`.
    pub fn files_in(
        &mut self,
        states: &[DlState],
        limit: i64,
    ) -> Result<Vec<StoredFile>, CacheError> {
        files::files_in(&mut self.conn, states, limit)
    }

    /// Files and bytes by download state.
    pub fn file_counts(&mut self) -> Result<Vec<(DlState, FileCount)>, CacheError> {
        files::counts(&mut self.conn)
    }

    /// What extraction made of a file, once it ran.
    pub fn file_text(&mut self, id: &mm_model::FileId) -> Result<Option<FileText>, CacheError> {
        file_texts::get(&mut self.conn, id)
    }

    /// Downloaded files without text from extractor `version` (or later).
    pub fn files_to_extract(
        &mut self,
        version: i32,
        first: Option<&ChannelId>,
        limit: i64,
    ) -> Result<Vec<StoredFile>, CacheError> {
        file_texts::to_extract(&mut self.conn, version, first, limit)
    }

    /// What a search of file contents covers, in one chat or everywhere.
    pub fn text_coverage(
        &mut self,
        channel: Option<&ChannelId>,
    ) -> Result<TextCoverage, CacheError> {
        file_texts::coverage(&mut self.conn, channel)
    }

    /// Searches file names and contents.
    pub fn search_file_texts(
        &mut self,
        input: &str,
        channel: Option<&ChannelId>,
        limit: i64,
    ) -> Result<Vec<FileTextHit>, CacheError> {
        file_texts::search(&mut self.conn, input, channel, limit)
    }

    /// Moves the connection to the writer thread.
    pub fn into_writer(self) -> Result<Writer, CacheError> {
        Writer::start(self.conn)
    }
}

/// Searches through a reader connection ([`open_reader`]).
pub fn search(
    reader: &mut SqliteConnection,
    query: &str,
    channel: Option<&ChannelId>,
    limit: i64,
) -> Result<Vec<SearchHit>, CacheError> {
    search::search(reader, query, channel, limit)
}

/// Every chat's stored Sense result, through a reader connection.
pub fn sense_chats(
    reader: &mut SqliteConnection,
) -> Result<HashMap<ChannelId, mm_sense::StoredChat>, CacheError> {
    sense::chats(reader)
}

/// Every chat's Sense corrections, through a reader connection.
pub fn sense_corrections(
    reader: &mut SqliteConnection,
) -> Result<HashMap<ChannelId, mm_sense::Corrections>, CacheError> {
    sense::corrections(reader)
}

/// A chat's files, newest first, through a reader connection.
pub fn channel_files(
    reader: &mut SqliteConnection,
    channel: &ChannelId,
) -> Result<Vec<StoredFile>, CacheError> {
    files::channel_files(reader, channel)
}

/// Files in `states`, newest first, through a reader connection.
pub fn files_in(
    reader: &mut SqliteConnection,
    states: &[DlState],
    limit: i64,
) -> Result<Vec<StoredFile>, CacheError> {
    files::files_in(reader, states, limit)
}

/// Downloaded files, least recently opened first, through a reader connection. With
/// `with_text`, only those whose text extraction ran (eviction keeps the others until it has,
/// so search still covers them); without, all (text extraction is off).
pub fn files_by_access(
    reader: &mut SqliteConnection,
    limit: i64,
    with_text: bool,
) -> Result<Vec<StoredFile>, CacheError> {
    files::done_by_access(reader, limit, with_text)
}

/// The ids of the files that aren't `gone`, through a reader connection.
pub fn live_file_ids(
    reader: &mut SqliteConnection,
) -> Result<std::collections::HashSet<String>, CacheError> {
    files::live_ids(reader)
}

/// Former chats left before `before` (ms), through a reader connection.
pub fn expired_former_chats(
    reader: &mut SqliteConnection,
    before: i64,
) -> Result<Vec<ChannelId>, CacheError> {
    lifecycle::expired_former_chats(reader, before)
}

/// Files and bytes by download state, through a reader connection.
pub fn file_counts(reader: &mut SqliteConnection) -> Result<Vec<(DlState, FileCount)>, CacheError> {
    files::counts(reader)
}

/// The chats whose whole file list is known (`files/search`), through a reader connection.
pub fn listed_chats(
    reader: &mut SqliteConnection,
) -> Result<std::collections::HashSet<ChannelId>, CacheError> {
    files::listed_chats(reader)
}

/// Every file that isn't gone with its states, newest first, through a reader connection.
pub fn explorer_files(reader: &mut SqliteConnection) -> Result<Vec<ExplorerFile>, CacheError> {
    file_texts::explorer_files(reader)
}

/// Downloaded files to extract, through a reader connection.
pub fn files_to_extract(
    reader: &mut SqliteConnection,
    version: i32,
    first: Option<&ChannelId>,
    limit: i64,
) -> Result<Vec<StoredFile>, CacheError> {
    file_texts::to_extract(reader, version, first, limit)
}

/// What a search of file contents covers, through a reader connection.
pub fn text_coverage(
    reader: &mut SqliteConnection,
    channel: Option<&ChannelId>,
) -> Result<TextCoverage, CacheError> {
    file_texts::coverage(reader, channel)
}

/// Searches file names and contents through a reader connection.
pub fn search_file_texts(
    reader: &mut SqliteConnection,
    input: &str,
    channel: Option<&ChannelId>,
    limit: i64,
) -> Result<Vec<FileTextHit>, CacheError> {
    file_texts::search(reader, input, channel, limit)
}

/// Former chats through a reader connection.
pub fn former_chats(reader: &mut SqliteConnection) -> Result<Vec<FormerChat>, CacheError> {
    lifecycle::former_chats(reader)
}

/// A former chat's posts, newest first, through a reader connection.
pub fn former_posts(
    reader: &mut SqliteConnection,
    channel: &ChannelId,
    limit: i64,
) -> Result<Vec<mm_model::Post>, CacheError> {
    lifecycle::former_posts(reader, channel, limit)
}
