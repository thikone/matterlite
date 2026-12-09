// SPDX-License-Identifier: AGPL-3.0-only

//! The local content index of attachments (MatterLite.md §8.6): what text extraction made of
//! each file (`file_texts`) and the text itself (`file_text_fts`). Both stay when the bytes
//! are evicted, so search still covers the file; they go when the file is gone.

use diesel::dsl::sql;
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Bool, Integer, Nullable, Text};
use diesel::sqlite::SqliteConnection;
use mm_model::{ChannelId, FileId, PostId};

use crate::error::CacheError;
use crate::files::{DlState, StoredFile};
use crate::schema::{file_texts, files};

/// What extraction made of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextState {
    /// Its text is in the index (it may have none, like a scanned PDF).
    Indexed,
    /// No extractor for the format (images, binaries): only the name is searchable.
    Unsupported,
    TooLarge,
    /// Unreadable, or the extractor crashed or took too long. Tried again with the next
    /// extractor version.
    Failed,
}

impl TextState {
    pub const ALL: [TextState; 4] = [
        Self::Indexed,
        Self::Unsupported,
        Self::TooLarge,
        Self::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Indexed => "indexed",
            Self::Unsupported => "unsupported",
            Self::TooLarge => "too_large",
            Self::Failed => "failed",
        }
    }

    pub fn parse(text: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|state| state.as_str() == text)
            .unwrap_or(Self::Failed)
    }
}

/// A file's `file_texts` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileText {
    pub file_id: FileId,
    pub state: TextState,
    /// `text`, `pdf`, `docx`, …; empty when there was none.
    pub extractor: String,
    /// The extractor version (`ml_extract::VERSION`).
    pub version: i32,
    /// UTF-8 bytes of text indexed.
    pub text_len: i64,
    /// The text was cut at the limit.
    pub truncated: bool,
    pub error: Option<String>,
    /// When (ms).
    pub extracted_at: i64,
}

type Row = (String, String, String, i32, i64, bool, Option<String>, i64);

fn from_row(row: Row) -> FileText {
    let (file_id, state, extractor, version, text_len, truncated, error, extracted_at) = row;
    FileText {
        file_id: FileId::new(file_id),
        state: TextState::parse(&state),
        extractor,
        version,
        text_len,
        truncated,
        error,
        extracted_at,
    }
}

/// Records a file's text, replacing what it had. A file that is gone (or unknown) meanwhile
/// gets nothing.
pub(crate) fn put(conn: &mut SqliteConnection, text: &FileText, content: &str) -> QueryResult<()> {
    let live: Option<String> = files::table
        .filter(files::id.eq(text.file_id.as_str()))
        .filter(files::dl_state.ne(DlState::Gone.as_str()))
        .select(files::id)
        .first(conn)
        .optional()?;
    if live.is_none() {
        return Ok(());
    }
    let values = (
        file_texts::state.eq(text.state.as_str()),
        file_texts::extractor.eq(&text.extractor),
        file_texts::version.eq(text.version),
        file_texts::text_len.eq(text.text_len),
        file_texts::truncated.eq(text.truncated),
        file_texts::error.eq(&text.error),
        file_texts::extracted_at.eq(text.extracted_at),
    );
    diesel::insert_into(file_texts::table)
        .values((file_texts::file_id.eq(text.file_id.as_str()), values))
        .on_conflict(file_texts::file_id)
        .do_update()
        .set(values)
        .execute(conn)?;
    diesel::sql_query("DELETE FROM file_text_fts WHERE file_id = ?")
        .bind::<Text, _>(text.file_id.as_str())
        .execute(conn)?;
    // Every extracted file has a row, so its name matches even without text.
    diesel::sql_query(
        "INSERT INTO file_text_fts (file_id, channel_id, post_id, name, content)
         SELECT id, channel_id, post_id, name, ? FROM files WHERE id = ?",
    )
    .bind::<Text, _>(content)
    .bind::<Text, _>(text.file_id.as_str())
    .execute(conn)?;
    Ok(())
}

/// Removes files' text (they are gone).
pub(crate) fn delete(conn: &mut SqliteConnection, id: &str) -> QueryResult<()> {
    diesel::delete(file_texts::table.filter(file_texts::file_id.eq(id))).execute(conn)?;
    diesel::sql_query("DELETE FROM file_text_fts WHERE file_id = ?")
        .bind::<Text, _>(id)
        .execute(conn)?;
    Ok(())
}

pub(crate) fn get(
    conn: &mut SqliteConnection,
    id: &FileId,
) -> Result<Option<FileText>, CacheError> {
    let row: Option<Row> = file_texts::table
        .filter(file_texts::file_id.eq(id.as_str()))
        .select((
            file_texts::file_id,
            file_texts::state,
            file_texts::extractor,
            file_texts::version,
            file_texts::text_len,
            file_texts::truncated,
            file_texts::error,
            file_texts::extracted_at,
        ))
        .first(conn)
        .optional()?;
    Ok(row.map(from_row))
}

/// Downloaded files to extract: never extracted, or by a version older than `version`.
/// Newest first, the open chat's (`first`) before the rest.
pub(crate) fn to_extract(
    conn: &mut SqliteConnection,
    version: i32,
    first: Option<&ChannelId>,
    limit: i64,
) -> Result<Vec<StoredFile>, CacheError> {
    let rows = files::table
        .filter(files::dl_state.eq(DlState::Done.as_str()))
        .filter(files::local_path.is_not_null())
        .filter(
            sql::<Bool>(
                "NOT EXISTS (SELECT 1 FROM file_texts t WHERE t.file_id = files.id AND t.version >= ",
            )
            .bind::<Integer, _>(version)
            .sql(")"),
        )
        .order((
            sql::<Bool>("files.channel_id = ")
                .bind::<Text, _>(first.map_or("", ChannelId::as_str))
                .desc(),
            files::create_at.desc(),
            files::id,
        ))
        .limit(limit)
        .select(crate::files::columns())
        .load(conn)?;
    Ok(rows.into_iter().filter_map(crate::files::stored).collect())
}

/// What a local search of file contents covered (§8.6, "Search coverage instead of silent
/// gaps"), over the files that aren't gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextCoverage {
    /// Text in the index: searched.
    pub indexed: i64,
    /// Downloaded, not extracted yet.
    pub waiting: i64,
    /// Not downloaded (yet): pending, failed and retried, or evicted before extraction.
    pub not_downloaded: i64,
    /// Over the size limit for automatic downloads.
    pub over_size: i64,
    /// Automatic downloads are off for them.
    pub not_wanted: i64,
    pub denied: i64,
    /// No extractor for the format.
    pub unsupported: i64,
    /// Over the extraction size limit.
    pub too_large: i64,
    pub failed: i64,
}

impl TextCoverage {
    /// Files in the scope.
    pub fn total(&self) -> i64 {
        self.indexed
            + self.waiting
            + self.not_downloaded
            + self.over_size
            + self.not_wanted
            + self.denied
            + self.unsupported
            + self.too_large
            + self.failed
    }
}

/// Coverage over one chat's files, or every file.
pub(crate) fn coverage(
    conn: &mut SqliteConnection,
    channel: Option<&ChannelId>,
) -> Result<TextCoverage, CacheError> {
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type = Text)]
        dl_state: String,
        #[diesel(sql_type = Nullable<Text>)]
        text_state: Option<String>,
        #[diesel(sql_type = BigInt)]
        files: i64,
    }
    let rows: Vec<Count> = diesel::sql_query(
        "SELECT f.dl_state AS dl_state, t.state AS text_state, COUNT(*) AS files
         FROM files f LEFT JOIN file_texts t ON t.file_id = f.id
         WHERE f.dl_state != 'gone' AND f.post_id != '' AND (? IS NULL OR f.channel_id = ?)
         GROUP BY f.dl_state, t.state",
    )
    .bind::<Nullable<Text>, _>(channel.map(ChannelId::as_str))
    .bind::<Nullable<Text>, _>(channel.map(ChannelId::as_str))
    .load(conn)?;
    let mut coverage = TextCoverage::default();
    for row in rows {
        let count = match row.text_state.as_deref().map(TextState::parse) {
            Some(TextState::Indexed) => &mut coverage.indexed,
            Some(TextState::Unsupported) => &mut coverage.unsupported,
            Some(TextState::TooLarge) => &mut coverage.too_large,
            Some(TextState::Failed) => &mut coverage.failed,
            None => match DlState::parse(&row.dl_state) {
                DlState::Done => &mut coverage.waiting,
                DlState::SkippedSize => &mut coverage.over_size,
                DlState::SkippedPolicy => &mut coverage.not_wanted,
                DlState::Denied => &mut coverage.denied,
                DlState::Pending | DlState::Failed | DlState::Evicted | DlState::Gone => {
                    &mut coverage.not_downloaded
                }
            },
        };
        *count += row.files;
    }
    Ok(coverage)
}

/// A file as the Files explorer lists it: its info, download state and text state.
#[derive(Clone, Debug, PartialEq)]
pub struct ExplorerFile {
    pub info: mm_model::FileInfo,
    pub dl_state: DlState,
    /// `None` until extracted.
    pub text: Option<TextState>,
}

/// Every file that isn't gone, newest first. Uploads not in a post yet (an attachment chip in
/// the composer, or one removed before sending) aren't listed.
pub(crate) fn explorer_files(conn: &mut SqliteConnection) -> Result<Vec<ExplorerFile>, CacheError> {
    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type = Text)]
        json: String,
        #[diesel(sql_type = Text)]
        dl_state: String,
        #[diesel(sql_type = Nullable<Text>)]
        text_state: Option<String>,
    }
    let rows: Vec<Row> = diesel::sql_query(
        "SELECT f.json AS json, f.dl_state AS dl_state, t.state AS text_state
         FROM files f LEFT JOIN file_texts t ON t.file_id = f.id
         WHERE f.dl_state != 'gone' AND f.post_id != ''
         ORDER BY f.create_at DESC, f.id",
    )
    .load(conn)?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            Some(ExplorerFile {
                info: serde_json::from_str(&row.json).ok()?,
                dl_state: DlState::parse(&row.dl_state),
                text: row.text_state.as_deref().map(TextState::parse),
            })
        })
        .collect())
}

/// Marks a match in [`FileTextHit::snippet`].
pub const MATCH_START: char = '\u{2}';
pub const MATCH_END: char = '\u{3}';

/// A file whose name or text matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileTextHit {
    pub file: FileId,
    pub channel: ChannelId,
    pub post: PostId,
    /// Words around the match in its text (or name), matches between [`MATCH_START`] and
    /// [`MATCH_END`].
    pub snippet: String,
}

/// Searches the files' names and text; best match first. The chat and post come from `files`
/// (an upload is indexed before its post exists); uploads not in a post are left out.
pub(crate) fn search(
    conn: &mut SqliteConnection,
    input: &str,
    channel: Option<&ChannelId>,
    limit: i64,
) -> Result<Vec<FileTextHit>, CacheError> {
    let Some(query) = crate::search::fts_query(input) else {
        return Ok(Vec::new());
    };
    #[derive(QueryableByName)]
    struct Hit {
        #[diesel(sql_type = Text)]
        file_id: String,
        #[diesel(sql_type = Text)]
        channel_id: String,
        #[diesel(sql_type = Text)]
        post_id: String,
        #[diesel(sql_type = Text)]
        snippet: String,
    }
    let hits: Vec<Hit> = diesel::sql_query(
        "SELECT file_text_fts.file_id AS file_id, f.channel_id AS channel_id,
                f.post_id AS post_id,
                snippet(file_text_fts, -1, char(2), char(3), '…', 16) AS snippet
         FROM file_text_fts JOIN files f ON f.id = file_text_fts.file_id
         WHERE file_text_fts MATCH ? AND f.post_id != '' AND (? IS NULL OR f.channel_id = ?)
         ORDER BY bm25(file_text_fts)
         LIMIT ?",
    )
    .bind::<Text, _>(&query)
    .bind::<Nullable<Text>, _>(channel.map(ChannelId::as_str))
    .bind::<Nullable<Text>, _>(channel.map(ChannelId::as_str))
    .bind::<BigInt, _>(limit)
    .load(conn)?;
    Ok(hits
        .into_iter()
        .map(|hit| FileTextHit {
            file: FileId::new(hit.file_id),
            channel: ChannelId::new(hit.channel_id),
            post: PostId::new(hit.post_id),
            snippet: hit.snippet,
        })
        .collect())
}
