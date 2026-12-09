// SPDX-License-Identifier: AGPL-3.0-only

//! What the History pane shows besides the Outline ([`crate::outline`]), independent of the
//! view (MatterLite.md §10.8): the active chat's loaded messages, matching a query against
//! message text, file names and authors, excerpts, and the covered range.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ml_workspace::Matcher;
use mm_cache::FileTextHit;
use mm_model::{ChannelId, FileId, Post, PostId};
use mm_store::{JOIN_LEAVE_POST_TYPES, Store};

use crate::timeline::Clock;

/// The loaded messages of a chat, newest first: what the timeline shows, without ephemeral
/// posts and, unless the chat shows them, join/leave messages.
pub fn messages(store: &Store, channel: &ChannelId) -> Vec<Arc<Post>> {
    let Some(timeline) = store.timelines.get(channel) else {
        return Vec::new();
    };
    let show_join_leave = store.show_join_leave();
    timeline
        .post_ids()
        .filter_map(|id| store.posts.get(id))
        .filter(|post| post.post_type != "system_ephemeral_add_to_channel")
        .filter(|post| show_join_leave || !JOIN_LEAVE_POST_TYPES.contains(&post.post_type.as_str()))
        .cloned()
        .collect()
}

/// Whether a post matches: its message, its file names or its author's name.
pub fn post_matches(post: &Post, author: &str, matcher: &Matcher) -> bool {
    matcher.is_match(&post.message)
        || matcher.is_match(author)
        || post
            .metadata
            .iter()
            .flat_map(|metadata| &metadata.files)
            .any(|file| matcher.is_match(&file.name))
}

/// The posts among `posts` that match, by scanning them (regex and case-sensitive queries,
/// and the literal pass that complements the cache's word search).
pub fn scan(store: &Store, posts: &[Arc<Post>], matcher: &Matcher) -> HashSet<PostId> {
    posts
        .iter()
        .filter(|post| {
            let author = store.user_name(&post.user_id).unwrap_or_default();
            post_matches(post, &author, matcher)
        })
        .map(|post| post.id.clone())
        .collect()
}

/// An attached file whose name or content matched in the content index (the 📎 scope).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMatch {
    pub file: FileId,
    pub name: String,
    /// Words around the match, marked as in [`FileTextHit::snippet`].
    pub snippet: String,
}

/// The content index's hits among `posts`, by message, in the order of each message's files.
/// `keep` sees a hit's snippet without its marks (case-sensitive queries keep only the hits
/// whose snippet has the exact text).
pub fn file_matches(
    hits: Vec<FileTextHit>,
    posts: &[Arc<Post>],
    keep: impl Fn(&str) -> bool,
) -> HashMap<PostId, Vec<FileMatch>> {
    let by_id: HashMap<&PostId, &Arc<Post>> = posts.iter().map(|post| (&post.id, post)).collect();
    let mut out: HashMap<PostId, Vec<(usize, FileMatch)>> = HashMap::new();
    for hit in hits {
        let Some(post) = by_id.get(&hit.post) else {
            continue;
        };
        if !keep(&crate::files_explorer::snippet_text(&hit.snippet).0) {
            continue;
        }
        let files = post.metadata.iter().flat_map(|metadata| &metadata.files);
        let (position, name) = files
            .enumerate()
            .find(|(_, file)| file.id == hit.file)
            .map_or((usize::MAX, String::new()), |(k, file)| {
                (k, file.name.clone())
            });
        let found = out.entry(hit.post.clone()).or_default();
        if found.iter().any(|(_, known)| known.file == hit.file) {
            continue;
        }
        found.push((
            position,
            FileMatch {
                file: hit.file,
                name,
                snippet: hit.snippet,
            },
        ));
    }
    out.into_iter()
        .map(|(post, mut found)| {
            found.sort_by_key(|(position, _)| *position);
            (post, found.into_iter().map(|(_, found)| found).collect())
        })
        .collect()
}

/// A snippet's text cut to start shortly before its first match (`lead` characters, at a
/// word's start, after "…"), so a narrow line shows it; the highlighted characters move with
/// it.
pub fn lead_to_match(text: &str, highlighted: &[usize], lead: usize) -> (String, Vec<usize>) {
    let Some(&first) = highlighted.first() else {
        return (text.to_owned(), Vec::new());
    };
    if first <= lead {
        return (text.to_owned(), highlighted.to_vec());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut start = first - lead;
    // The start of the next word, unless the match is the next word.
    if let Some(space) = chars[start..first].iter().position(|c| *c == ' ') {
        start += space + 1;
    }
    let mut out = String::from("…");
    out.extend(&chars[start..]);
    let moved = highlighted
        .iter()
        .filter(|&&i| i >= start)
        .map(|&i| i - start + 1)
        .collect();
    (out, moved)
}

/// A message as one line: Markdown removed, whitespace folded, cut at `max` characters.
pub fn excerpt(plain_text: &str, max: usize) -> String {
    let folded = plain_text.split_whitespace().collect::<Vec<_>>().join(" ");
    if folded.chars().count() <= max {
        return folded;
    }
    let mut cut: String = folded.chars().take(max).collect();
    cut.push('…');
    cut
}

/// The chat's history that isn't on this computer, as spans of time (ms), oldest first:
/// before the oldest loaded message (from the channel's creation), between loaded stretches,
/// and after the newest when the newest messages aren't loaded (up to `now`).
pub fn gaps(store: &Store, channel: &ChannelId, now: i64) -> Vec<(i64, i64)> {
    let Some(timeline) = store.timelines.get(channel) else {
        return Vec::new();
    };
    let created = store
        .channels
        .get(channel)
        .map(|channel| channel.create_at)
        .filter(|&at| at > 0)
        .unwrap_or(0);
    let ranges = timeline.ranges();
    let (Some(first), Some(last)) = (ranges.first(), ranges.last()) else {
        return if timeline.is_known_empty() {
            Vec::new()
        } else {
            vec![(created, now)]
        };
    };
    let mut gaps = Vec::new();
    if !first.start {
        gaps.push((created, first.oldest.0));
    }
    for pair in ranges.windows(2) {
        gaps.push((pair[0].newest.0, pair[1].oldest.0));
    }
    if !last.recent {
        gaps.push((last.newest.0, now));
    }
    gaps
}

/// The footer: what part of the chat's history is on this computer.
pub fn coverage(store: &Store, channel: &ChannelId, clock: &Clock) -> Option<String> {
    let timeline = store.timelines.get(channel)?;
    if timeline.is_known_empty() {
        return Some("No messages yet".to_owned());
    }
    let oldest = timeline
        .post_ids()
        .filter_map(|id| store.posts.get(id))
        .map(|post| post.create_at)
        .min()?;
    let date = clock.zone.date(oldest).format("%-d %b %Y");
    let from_start = timeline.ranges().first().is_some_and(|range| range.start);
    Some(if from_start {
        format!("Local history: all of it, since {date}")
    } else {
        format!("Local history: {date} → now")
    })
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
