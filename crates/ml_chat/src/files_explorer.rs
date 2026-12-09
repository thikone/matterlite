// SPDX-License-Identifier: AGPL-3.0-only

//! What the Files tab lists (MatterLite.md §10.9), apart from drawing it: the cached files
//! grouped by chat (the chat with the newest file first), each with its type, sender, size,
//! date and a badge saying why its content may not be searchable; filtered by name, by
//! content (the cache's index), by type and to the active chat; and the coverage line
//! (§8.6, "Search coverage instead of silent gaps").

use std::collections::{HashMap, HashSet};

use chrono::Datelike as _;
use mm_cache::{DlState, ExplorerFile, MATCH_END, MATCH_START, TextCoverage, TextState};
use mm_model::{ChannelId, FileId, FileInfo, UserId};

use crate::chats::ChannelIcon;
use crate::file_cards::{self, FileKind};
use crate::timeline::Clock;

/// The snippet line of a file only the server's search matched.
pub const SERVER_MATCH: &str = "Found by the server's search";

/// Files shown per chat before "Show more".
pub const GROUP_LIMIT: usize = 100;

/// The type chips (the webapp's file filter menu).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TypeFilter {
    #[default]
    All,
    Documents,
    Images,
    Text,
    Archives,
    Media,
}

impl TypeFilter {
    pub const ALL: [TypeFilter; 6] = [
        Self::All,
        Self::Documents,
        Self::Images,
        Self::Text,
        Self::Archives,
        Self::Media,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Documents => "Documents",
            Self::Images => "Images",
            Self::Text => "Code & text",
            Self::Archives => "Archives",
            Self::Media => "Media",
        }
    }

    pub fn matches(self, info: &FileInfo) -> bool {
        let kind = file_cards::kind_of(info);
        match self {
            Self::All => true,
            Self::Documents => kind == FileKind::Document,
            Self::Images => kind == FileKind::Image,
            Self::Text => kind == FileKind::Text,
            Self::Archives => kind == FileKind::Archive,
            Self::Media => kind == FileKind::Media,
        }
    }
}

/// Why a file's content isn't (yet) searchable; none when its text is indexed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// Downloaded, waiting for extraction.
    Indexing,
    Queued,
    /// The download failed; it is retried.
    Retrying,
    /// Over the size limit for automatic downloads.
    OverLimit,
    /// Automatic downloads are off for it.
    NotDownloaded,
    Denied,
    /// Its bytes were deleted for the quota (its text is kept).
    Evicted,
    /// No text could be got out of it.
    NoText,
    TooLarge,
}

impl Badge {
    pub fn label(self) -> &'static str {
        match self {
            Self::Indexing => "indexing",
            Self::Queued => "queued",
            Self::Retrying => "retrying",
            Self::OverLimit => "over limit",
            Self::NotDownloaded => "not downloaded",
            Self::Denied => "denied",
            Self::Evicted => "not on disk",
            Self::NoText => "no text",
            Self::TooLarge => "too large",
        }
    }

    /// Shown in the warning colour.
    pub fn warning(self) -> bool {
        matches!(self, Self::Denied | Self::NoText | Self::TooLarge)
    }
}

pub fn badge(file: &ExplorerFile) -> Option<Badge> {
    if file.dl_state == DlState::Denied {
        return Some(Badge::Denied);
    }
    if file.dl_state == DlState::Evicted {
        return Some(Badge::Evicted);
    }
    match file.text {
        Some(TextState::Indexed) => None,
        // Images and media have no text to search: not worth a badge.
        Some(TextState::Unsupported)
            if matches!(
                file_cards::kind_of(&file.info),
                FileKind::Image | FileKind::Media
            ) =>
        {
            None
        }
        Some(TextState::Unsupported | TextState::Failed) => Some(Badge::NoText),
        Some(TextState::TooLarge) => Some(Badge::TooLarge),
        None => match file.dl_state {
            DlState::Done => Some(Badge::Indexing),
            DlState::Pending => Some(Badge::Queued),
            DlState::Failed => Some(Badge::Retrying),
            DlState::SkippedSize => Some(Badge::OverLimit),
            DlState::SkippedPolicy => Some(Badge::NotDownloaded),
            DlState::Denied | DlState::Evicted | DlState::Gone => None,
        },
    }
}

/// A file's date: the time today, the weekday this week, else the date (with the year when it
/// isn't this one).
pub fn when_label(clock: &Clock, at_ms: i64, now_ms: i64) -> String {
    let date = clock.zone.date(at_ms);
    let today = clock.today(now_ms);
    if date == today {
        clock.time(at_ms)
    } else if date < today && (today - date).num_days() < 7 {
        date.format("%a").to_string()
    } else if date.year() == today.year() {
        date.format("%-d %b").to_string()
    } else {
        date.format("%-d %b %Y").to_string()
    }
}

/// A file's row.
#[derive(Clone, Debug, PartialEq)]
pub struct FileLine {
    pub info: FileInfo,
    pub kind: FileKind,
    /// I sent it.
    pub sent: bool,
    pub sender: String,
    pub size: String,
    pub when: String,
    pub badge: Option<Badge>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Group {
        channel: ChannelId,
        name: String,
        icon: ChannelIcon,
        /// Files listed (matching ones while filtering).
        count: usize,
        /// The chat's whole file list is known (else the count is "so far").
        complete: bool,
        open: bool,
    },
    File(Box<FileLine>),
    /// The words around a content match, under its file; matches between
    /// [`mm_cache::MATCH_START`] and [`mm_cache::MATCH_END`].
    Snippet {
        file: FileId,
        text: String,
    },
    /// "Show N more" in a long group.
    More {
        channel: ChannelId,
        hidden: usize,
    },
    Note(String),
}

/// What the list is filtered by.
#[derive(Default)]
pub struct Filter<'a> {
    /// The name matcher, when matching names.
    pub names: Option<&'a dyn Fn(&str) -> bool>,
    /// Content matches (snippets by file), when matching content.
    pub content: Option<&'a HashMap<FileId, String>>,
    /// Files the server's search found for the query.
    pub server: Option<&'a HashSet<FileId>>,
    pub types: TypeFilter,
    /// Only this chat's files.
    pub chat: Option<&'a ChannelId>,
}

impl Filter<'_> {
    fn query(&self) -> bool {
        self.names.is_some() || self.content.is_some()
    }

    fn active(&self) -> bool {
        self.query() || self.types != TypeFilter::All || self.chat.is_some()
    }

    fn matches(&self, info: &FileInfo) -> bool {
        if self.chat.is_some_and(|chat| *chat != info.channel_id) || !self.types.matches(info) {
            return false;
        }
        if !self.query() {
            return true;
        }
        self.names.is_some_and(|matches| matches(&info.name))
            || self
                .content
                .is_some_and(|content| content.contains_key(&info.id))
            || self.server.is_some_and(|server| server.contains(&info.id))
    }
}

/// What the lines need to know besides the files.
pub struct Context<'a> {
    pub me: &'a UserId,
    /// A chat's name and icon, as in the sidebar.
    pub chat: &'a dyn Fn(&ChannelId) -> (String, ChannelIcon),
    /// A user's name in the display format.
    pub user: &'a dyn Fn(&UserId) -> String,
    pub clock: &'a Clock,
    pub now_ms: i64,
    /// Chats the user opened (without a query).
    pub open: &'a HashSet<ChannelId>,
    /// Chats whose whole file list is known.
    pub listed: &'a HashSet<ChannelId>,
    /// Files shown per chat, when more than [`GROUP_LIMIT`] was asked for.
    pub limits: &'a HashMap<ChannelId, usize>,
}

/// The lines: a group per chat with files (matching ones while filtering), newest file first;
/// an open group's files under it, each with its content snippet while content matches.
/// `files` are newest first.
pub fn lines(files: &[ExplorerFile], filter: &Filter, context: &Context) -> Vec<Line> {
    let mut order: Vec<&ChannelId> = Vec::new();
    let mut groups: HashMap<&ChannelId, Vec<&ExplorerFile>> = HashMap::new();
    for file in files {
        if !filter.matches(&file.info) {
            continue;
        }
        let group = groups.entry(&file.info.channel_id).or_insert_with(|| {
            order.push(&file.info.channel_id);
            Vec::new()
        });
        group.push(file);
    }
    let mut lines = Vec::new();
    for channel in order {
        let members = &groups[channel];
        let (name, icon) = (context.chat)(channel);
        let open = filter.query() || filter.chat.is_some() || context.open.contains(channel);
        lines.push(Line::Group {
            channel: channel.clone(),
            name,
            icon,
            count: members.len(),
            complete: context.listed.contains(channel),
            open,
        });
        if !open {
            continue;
        }
        let limit = context.limits.get(channel).copied().unwrap_or(GROUP_LIMIT);
        for file in members.iter().take(limit) {
            lines.push(Line::File(Box::new(file_line(file, context))));
            if let Some(snippet) = filter
                .content
                .and_then(|content| content.get(&file.info.id))
                && !snippet.trim().is_empty()
            {
                lines.push(Line::Snippet {
                    file: file.info.id.clone(),
                    text: snippet.clone(),
                });
            } else if filter
                .server
                .is_some_and(|server| server.contains(&file.info.id))
                // Only for files that didn't match here.
                && !filter.names.is_some_and(|matches| matches(&file.info.name))
            {
                lines.push(Line::Snippet {
                    file: file.info.id.clone(),
                    text: SERVER_MATCH.to_owned(),
                });
            }
        }
        if members.len() > limit {
            lines.push(Line::More {
                channel: channel.clone(),
                hidden: members.len() - limit,
            });
        }
    }
    if lines.is_empty() {
        lines.push(Line::Note(
            if filter.active() {
                "No files match."
            } else {
                "No files yet. Files sent and received in your chats appear here."
            }
            .to_owned(),
        ));
    }
    lines
}

fn file_line(file: &ExplorerFile, context: &Context) -> FileLine {
    let info = &file.info;
    let sent = info.user_id == *context.me;
    FileLine {
        info: info.clone(),
        kind: file_cards::kind_of(info),
        sent,
        sender: if sent {
            "you".to_owned()
        } else {
            (context.user)(&info.user_id)
        },
        size: file_cards::human_size(info.size),
        when: when_label(context.clock, info.create_at, context.now_ms),
        badge: badge(file),
    }
}

/// The files of a scope (one chat, or all) whose content isn't searchable for want of their
/// bytes: "Download & search remaining" asks for them.
pub fn remaining(files: &[ExplorerFile], chat: Option<&ChannelId>) -> Vec<FileInfo> {
    files
        .iter()
        .filter(|file| chat.is_none_or(|chat| *chat == file.info.channel_id))
        .filter(|file| {
            file.text.is_none()
                && matches!(
                    file.dl_state,
                    DlState::Pending
                        | DlState::Failed
                        | DlState::SkippedSize
                        | DlState::SkippedPolicy
                        | DlState::Evicted
                )
        })
        .map(|file| file.info.clone())
        .collect()
}

/// "4,812".
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// The footer: what was covered, then what wasn't. With a content query (`matches`),
/// "3 matches in 1,208 files searched"; else the totals and the space used.
pub fn coverage_lines(
    coverage: &TextCoverage,
    matches: Option<usize>,
    bytes_on_disk: i64,
) -> (String, String) {
    let first = match matches {
        Some(matches) => format!(
            "{} {} in {} {} searched",
            thousands(matches as i64),
            if matches == 1 { "match" } else { "matches" },
            thousands(coverage.indexed),
            if coverage.indexed == 1 {
                "file"
            } else {
                "files"
            }
        ),
        None => format!(
            "{} {} · {} indexed · {} on disk",
            thousands(coverage.total()),
            if coverage.total() == 1 {
                "file"
            } else {
                "files"
            },
            thousands(coverage.indexed),
            file_cards::human_size(bytes_on_disk)
        ),
    };
    let gaps = [
        (coverage.not_downloaded, "not downloaded yet"),
        (coverage.waiting, "being indexed"),
        (coverage.over_size, "over the size limit"),
        (coverage.not_wanted, "not downloaded automatically"),
        (coverage.denied, "access denied"),
        (coverage.unsupported + coverage.failed, "without text"),
        (coverage.too_large, "too large to index"),
    ];
    let second = gaps
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{} {what}", thousands(*count)))
        .collect::<Vec<_>>()
        .join(" · ");
    (first, second)
}

/// Whether "Download & search remaining" has anything to do in this coverage.
pub fn has_remaining(coverage: &TextCoverage) -> bool {
    coverage.not_downloaded + coverage.over_size + coverage.not_wanted > 0
}

/// The snippet on one line (runs of white space as one space) without its match marks, and
/// the characters to highlight.
pub fn snippet_text(marked: &str) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut highlighted = Vec::new();
    let mut inside = false;
    let mut index = 0;
    for c in marked.chars() {
        match c {
            MATCH_START => inside = true,
            MATCH_END => inside = false,
            c if c.is_whitespace() => {
                if !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                    index += 1;
                }
            }
            _ => {
                if inside {
                    highlighted.push(index);
                }
                text.push(c);
                index += 1;
            }
        }
    }
    (text, highlighted)
}

#[cfg(test)]
#[path = "files_explorer_tests.rs"]
mod tests;
