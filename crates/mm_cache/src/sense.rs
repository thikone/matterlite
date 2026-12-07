// SPDX-License-Identifier: AGPL-3.0-only

//! Sense results and the user's corrections (MatterLite-Sense.md §12).

use std::collections::HashMap;

use diesel::prelude::*;
use diesel::sql_types::Text;
use diesel::sqlite::SqliteConnection;
use mm_model::{ChannelId, PostId};
use mm_sense::{
    Correction, CorrectionKind, Corrections, Label, LabelChoice, LabelSet, Level, StoredChat,
    StoredSegment, StoredTopic, TitleSource,
};

use crate::error::CacheError;
use crate::schema::{
    sense_chats, sense_corrections, sense_labels, sense_llm, sense_segments, sense_topics,
    sense_vectors,
};

/// Rows per insert statement (SQLite's bound-variable limit).
const CHUNK: usize = 500;

pub(crate) fn put_chat(
    conn: &mut SqliteConnection,
    channel: &ChannelId,
    chat: &StoredChat,
) -> QueryResult<()> {
    delete_chat(conn, channel)?;
    let id = channel.as_str();
    let segments: Vec<_> = chat
        .segments
        .iter()
        .map(|s| {
            (
                sense_segments::channel_id.eq(id),
                sense_segments::first_post.eq(s.first_post.as_str()),
                sense_segments::last_post.eq(s.last_post.as_str()),
                sense_segments::first_at.eq(s.first_at),
                sense_segments::messages.eq(s.messages as i32),
                sense_segments::title.eq(&s.title),
                sense_segments::title_source.eq(s.title_source.as_str()),
                sense_segments::broad.eq(s.broad as i32),
                sense_segments::specific.eq(s.specific as i32),
                sense_segments::label.eq(s.label.as_deref()),
                sense_segments::confidence.eq(s.confidence),
                sense_segments::provisional.eq(s.provisional),
            )
        })
        .collect();
    for chunk in segments.chunks(CHUNK) {
        diesel::insert_or_ignore_into(sense_segments::table)
            .values(chunk)
            .execute(conn)?;
    }
    let topics: Vec<_> = [("broad", &chat.broad), ("specific", &chat.specific)]
        .into_iter()
        .flat_map(|(level, list)| {
            list.iter().map(move |t| {
                (
                    sense_topics::channel_id.eq(id),
                    sense_topics::level.eq(level),
                    sense_topics::idx.eq(t.idx as i32),
                    sense_topics::parent.eq(t.parent.map(|p| p as i32)),
                    sense_topics::name.eq(&t.name),
                    sense_topics::colour.eq(t.colour as i32),
                )
            })
        })
        .collect();
    for chunk in topics.chunks(CHUNK) {
        diesel::insert_into(sense_topics::table)
            .values(chunk)
            .execute(conn)?;
    }
    let state = serde_json::json!({
        "since_full": chat.since_full,
        "segments_at_full": chat.segments_at_full,
    });
    diesel::replace_into(sense_chats::table)
        .values((
            sense_chats::channel_id.eq(id),
            sense_chats::level.eq(chat.level.as_str()),
            sense_chats::params_version.eq(chat.params_version as i32),
            sense_chats::analysed_to.eq(chat.analysed_to.as_ref().map(PostId::as_str)),
            sense_chats::updated_at.eq(chat.updated_at),
            sense_chats::json.eq(state.to_string()),
        ))
        .execute(conn)?;
    Ok(())
}

/// The chat's result, not its corrections.
pub(crate) fn delete_chat(conn: &mut SqliteConnection, channel: &ChannelId) -> QueryResult<()> {
    let id = channel.as_str();
    diesel::delete(sense_segments::table.filter(sense_segments::channel_id.eq(id)))
        .execute(conn)?;
    diesel::delete(sense_topics::table.filter(sense_topics::channel_id.eq(id))).execute(conn)?;
    diesel::delete(sense_chats::table.find(id)).execute(conn)?;
    Ok(())
}

pub(crate) fn put_correction(
    conn: &mut SqliteConnection,
    channel: &ChannelId,
    correction: &Correction,
    created_at: i64,
) -> QueryResult<()> {
    let (label, topic, title) = match correction {
        Correction::Label(_, choice) => {
            (Some(choice.label.as_str()), choice.topic.as_deref(), None)
        }
        Correction::Title(_, title) => (None, None, Some(title.as_str())),
        Correction::Start(_) | Correction::Join(_) => (None, None, None),
    };
    diesel::replace_into(sense_corrections::table)
        .values((
            sense_corrections::channel_id.eq(channel.as_str()),
            sense_corrections::post_id.eq(correction.post().as_str()),
            sense_corrections::kind.eq(correction.kind().as_str()),
            sense_corrections::label.eq(label),
            sense_corrections::topic.eq(topic),
            sense_corrections::title.eq(title),
            sense_corrections::created_at.eq(created_at),
        ))
        .execute(conn)?;
    Ok(())
}

pub(crate) fn delete_correction(
    conn: &mut SqliteConnection,
    channel: &ChannelId,
    post: &PostId,
    kind: CorrectionKind,
) -> QueryResult<()> {
    diesel::delete(sense_corrections::table.find((channel.as_str(), post.as_str(), kind.as_str())))
        .execute(conn)?;
    Ok(())
}

/// A chat's label set in place of the stored one (none: removed).
pub(crate) fn put_labels(
    conn: &mut SqliteConnection,
    channel: &ChannelId,
    labels: Option<&LabelSet>,
) -> QueryResult<()> {
    let id = channel.as_str();
    diesel::delete(sense_labels::table.filter(sense_labels::channel_id.eq(id))).execute(conn)?;
    let rows: Vec<_> = labels
        .into_iter()
        .flat_map(|set| set.labels.iter().enumerate())
        .map(|(position, label)| {
            (
                sense_labels::channel_id.eq(id),
                sense_labels::position.eq(position as i32),
                sense_labels::name.eq(&label.name),
                sense_labels::description.eq(&label.description),
                sense_labels::catch_all.eq(label.catch_all),
            )
        })
        .collect();
    if !rows.is_empty() {
        diesel::insert_or_ignore_into(sense_labels::table)
            .values(&rows)
            .execute(conn)?;
    }
    Ok(())
}

/// Every chat's label set.
pub(crate) fn labels(
    conn: &mut SqliteConnection,
) -> Result<HashMap<ChannelId, LabelSet>, CacheError> {
    let rows: Vec<(String, String, String, bool)> = sense_labels::table
        .select((
            sense_labels::channel_id,
            sense_labels::name,
            sense_labels::description,
            sense_labels::catch_all,
        ))
        .order((sense_labels::channel_id, sense_labels::position))
        .load(conn)?;
    let mut out: HashMap<ChannelId, LabelSet> = HashMap::new();
    for (channel, name, description, catch_all) in rows {
        out.entry(ChannelId::new(channel))
            .or_default()
            .labels
            .push(Label {
                name,
                description,
                catch_all,
            });
    }
    Ok(out)
}

/// Message vectors of `model`, replacing those of the same posts.
pub(crate) fn put_vectors(
    conn: &mut SqliteConnection,
    model: &str,
    vectors: &[(PostId, i64, Vec<u8>)],
) -> QueryResult<()> {
    let rows: Vec<_> = vectors
        .iter()
        .map(|(post, hash, vec)| {
            (
                sense_vectors::post_id.eq(post.as_str()),
                sense_vectors::model.eq(model),
                sense_vectors::update_at.eq(hash),
                sense_vectors::vec.eq(vec),
            )
        })
        .collect();
    for chunk in rows.chunks(CHUNK) {
        diesel::replace_into(sense_vectors::table)
            .values(chunk)
            .execute(conn)?;
    }
    Ok(())
}

/// Every stored vector of `model`: by post, the hash of its text and the half floats.
pub(crate) fn vectors(
    conn: &mut SqliteConnection,
    model: &str,
) -> Result<HashMap<PostId, (i64, Vec<u8>)>, CacheError> {
    let rows: Vec<(String, i64, Vec<u8>)> = sense_vectors::table
        .filter(sense_vectors::model.eq(model))
        .select((
            sense_vectors::post_id,
            sense_vectors::update_at,
            sense_vectors::vec,
        ))
        .load(conn)?;
    Ok(rows
        .into_iter()
        .map(|(post, hash, vec)| (PostId::new(post), (hash, vec)))
        .collect())
}

/// Every stored language-model answer, by key: its JSON as stored.
pub(crate) fn llm_answers(
    conn: &mut SqliteConnection,
) -> Result<HashMap<String, String>, CacheError> {
    Ok(sense_llm::table
        .select((sense_llm::key, sense_llm::json))
        .load::<(String, String)>(conn)?
        .into_iter()
        .collect())
}

/// Everything Sense keeps of a purged chat, its corrections and its posts' vectors too.
pub(crate) fn purge(conn: &mut SqliteConnection, channel: &ChannelId) -> QueryResult<()> {
    delete_chat(conn, channel)?;
    for statement in [
        "DELETE FROM sense_corrections WHERE channel_id = ?",
        "DELETE FROM sense_labels WHERE channel_id = ?",
        "DELETE FROM sense_vectors WHERE post_id IN (SELECT id FROM posts WHERE channel_id = ?)",
    ] {
        diesel::sql_query(statement)
            .bind::<Text, _>(channel.as_str())
            .execute(conn)?;
    }
    Ok(())
}

/// A `sense_chats` row: channel, level, parameter version, analysed to, updated at, json.
type ChatRow = (String, String, i32, Option<String>, i64, Option<String>);

type SegmentRow = (
    String,
    String,
    String,
    i64,
    i32,
    String,
    String,
    i32,
    i32,
    Option<String>,
    f64,
    bool,
);

/// Every chat's stored result.
pub(crate) fn chats(
    conn: &mut SqliteConnection,
) -> Result<HashMap<ChannelId, StoredChat>, CacheError> {
    let rows: Vec<ChatRow> = sense_chats::table
        .select((
            sense_chats::channel_id,
            sense_chats::level,
            sense_chats::params_version,
            sense_chats::analysed_to,
            sense_chats::updated_at,
            sense_chats::json,
        ))
        .load(conn)?;
    let mut out: HashMap<ChannelId, StoredChat> = HashMap::new();
    for (channel, level, version, analysed_to, updated_at, json) in rows {
        let state: serde_json::Value = json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default();
        let count = |key: &str| state.get(key).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let Some(level) = Level::parse(&level) else {
            continue;
        };
        out.insert(
            ChannelId::new(channel),
            StoredChat {
                level,
                params_version: version as u32,
                analysed_to: analysed_to.map(PostId::new),
                since_full: count("since_full"),
                segments_at_full: count("segments_at_full"),
                updated_at,
                segments: Vec::new(),
                broad: Vec::new(),
                specific: Vec::new(),
            },
        );
    }
    let segments: Vec<SegmentRow> = sense_segments::table
        .select((
            sense_segments::channel_id,
            sense_segments::first_post,
            sense_segments::last_post,
            sense_segments::first_at,
            sense_segments::messages,
            sense_segments::title,
            sense_segments::title_source,
            sense_segments::broad,
            sense_segments::specific,
            sense_segments::label,
            sense_segments::confidence,
            sense_segments::provisional,
        ))
        .order((
            sense_segments::channel_id,
            sense_segments::first_at,
            sense_segments::first_post,
        ))
        .load(conn)?;
    for (
        channel,
        first,
        last,
        first_at,
        messages,
        title,
        source,
        broad,
        specific,
        label,
        confidence,
        provisional,
    ) in segments
    {
        let Some(chat) = out.get_mut(channel.as_str()) else {
            continue;
        };
        chat.segments.push(StoredSegment {
            first_post: PostId::new(first),
            last_post: PostId::new(last),
            first_at,
            messages: messages.max(0) as usize,
            title,
            title_source: TitleSource::parse(&source).unwrap_or(TitleSource::Keyphrases),
            broad: broad.max(0) as usize,
            specific: specific.max(0) as usize,
            label,
            confidence,
            provisional,
        });
    }
    let topics: Vec<(String, String, i32, Option<i32>, String, i32)> = sense_topics::table
        .select((
            sense_topics::channel_id,
            sense_topics::level,
            sense_topics::idx,
            sense_topics::parent,
            sense_topics::name,
            sense_topics::colour,
        ))
        .order((
            sense_topics::channel_id,
            sense_topics::level,
            sense_topics::idx,
        ))
        .load(conn)?;
    for (channel, level, idx, parent, name, colour) in topics {
        let Some(chat) = out.get_mut(channel.as_str()) else {
            continue;
        };
        let topic = StoredTopic {
            idx: idx.max(0) as usize,
            parent: parent.map(|p| p.max(0) as usize),
            name,
            colour: colour.max(0) as usize,
        };
        match level.as_str() {
            "broad" => chat.broad.push(topic),
            _ => chat.specific.push(topic),
        }
    }
    Ok(out)
}

/// Every chat's corrections.
pub(crate) fn corrections(
    conn: &mut SqliteConnection,
) -> Result<HashMap<ChannelId, Corrections>, CacheError> {
    type Row = (
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<Row> = sense_corrections::table
        .select((
            sense_corrections::channel_id,
            sense_corrections::post_id,
            sense_corrections::kind,
            sense_corrections::label,
            sense_corrections::topic,
            sense_corrections::title,
        ))
        .order(sense_corrections::created_at)
        .load(conn)?;
    let mut out: HashMap<ChannelId, Corrections> = HashMap::new();
    for (channel, post, kind, label, topic, title) in rows {
        let post = PostId::new(post);
        let correction = match CorrectionKind::parse(&kind) {
            Some(CorrectionKind::Start) => Correction::Start(post),
            Some(CorrectionKind::Join) => Correction::Join(post),
            Some(CorrectionKind::Label) => Correction::Label(
                post,
                LabelChoice {
                    label: label.unwrap_or_default(),
                    topic,
                },
            ),
            Some(CorrectionKind::Title) => Correction::Title(post, title.unwrap_or_default()),
            None => continue,
        };
        out.entry(ChannelId::new(channel))
            .or_default()
            .set(correction);
    }
    Ok(out)
}
