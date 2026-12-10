// SPDX-License-Identifier: AGPL-3.0-only

//! What the Channel tab's Bookmarks section shows and checks (M6 step 11, the webapp's
//! channel bookmarks bar): a row per bookmark, the address a link bookmark gets, the name
//! rules and what "Copy link" copies. No UI.

use mm_model::bookmark::{MAX_BOOKMARK_NAME, MAX_BOOKMARKS};
use mm_model::{ChannelBookmark, FileInfo};

use crate::file_cards::{self, FileKind};

/// The longest address the server takes (`LinkMaxRunes`).
pub const MAX_URL: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum RowIcon {
    /// A system emoji's name (custom emoji show the kind's icon).
    Emoji(String),
    File(FileKind),
    Link,
}

/// What a click on a bookmark does.
#[derive(Clone, Debug, PartialEq)]
pub enum Open {
    Url(String),
    File(Box<FileInfo>),
    /// A file I may not see (the server leaves it out).
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    /// The link's site, or the file's name and size.
    pub detail: String,
    pub icon: RowIcon,
    pub open: Open,
    pub is_link: bool,
}

pub fn rows(list: &[ChannelBookmark]) -> Vec<Row> {
    list.iter().map(row).collect()
}

fn row(bookmark: &ChannelBookmark) -> Row {
    let emoji = Some(bookmark.emoji.trim_matches(':'))
        .filter(|name| !name.is_empty() && mm_emoji::by_name(name).is_some())
        .map(|name| RowIcon::Emoji(name.to_owned()));
    let (detail, icon, open) = match (&bookmark.file, bookmark.url()) {
        (_, Some(url)) => (host(url), RowIcon::Link, Open::Url(url.to_owned())),
        (Some(file), None) => (
            format!("{} · {}", file.name, file_cards::human_size(file.size)),
            RowIcon::File(file_cards::kind_of(file)),
            Open::File(Box::new(bookmark_file(bookmark, file))),
        ),
        (None, None) => (
            "File not available".to_owned(),
            RowIcon::File(FileKind::Other),
            Open::Nothing,
        ),
    };
    Row {
        id: bookmark.id.clone(),
        name: bookmark.display_name.clone(),
        detail,
        icon: emoji.unwrap_or(icon),
        open,
        is_link: bookmark.url().is_some(),
    }
}

/// A file bookmark's file, with its chat: the server leaves the file's `channel_id` empty, and
/// a file tab follows its file's chat.
fn bookmark_file(bookmark: &ChannelBookmark, file: &FileInfo) -> FileInfo {
    let mut file = file.clone();
    if file.channel_id.as_str().is_empty() {
        file.channel_id = bookmark.channel_id.clone();
    }
    file
}

/// "github.com" of "https://github.com/a/b".
pub fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once('@')
        .map_or(host, |(_, host)| host)
        .to_owned()
}

/// A name for a bookmark: trimmed, not empty, at most [`MAX_BOOKMARK_NAME`] characters.
pub fn check_name(input: &str) -> Result<String, &'static str> {
    let name = input.trim();
    if name.is_empty() {
        return Err("Give the bookmark a name.");
    }
    if name.chars().count() > MAX_BOOKMARK_NAME {
        return Err("The name is too long (64 characters at most).");
    }
    Ok(name.to_owned())
}

/// An address for a link bookmark: trimmed, `https://` added when it has no scheme, and only
/// http(s) (the server's `IsValidHTTPURL`).
pub fn check_url(input: &str) -> Result<String, &'static str> {
    let url = input.trim();
    if url.is_empty() {
        return Err("Enter the link's address.");
    }
    let url = if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    };
    let lower = url.to_ascii_lowercase();
    let after = lower.split_once("://").map_or("", |(_, rest)| rest);
    if !(lower.starts_with("https://") || lower.starts_with("http://"))
        || after.is_empty()
        || url.contains(char::is_whitespace)
    {
        return Err("Enter a web address (http or https).");
    }
    if url.chars().count() > MAX_URL {
        return Err("The address is too long.");
    }
    Ok(url)
}

/// What "Copy link" copies (`copyBookmarkLink`): a link's address, or a file's download
/// address on the server.
pub fn copy_text(bookmark: &ChannelBookmark, server: &str) -> Option<String> {
    if let Some(url) = bookmark.url() {
        return Some(url.to_owned());
    }
    (bookmark.is_file() && !bookmark.file_id.is_empty()).then(|| {
        format!(
            "{}/api/v4/files/{}?download=1",
            server.trim_end_matches('/'),
            bookmark.file_id
        )
    })
}

/// Another bookmark may be added ([`MAX_BOOKMARKS`] per channel).
pub fn has_room(list: &[ChannelBookmark]) -> bool {
    list.len() < MAX_BOOKMARKS
}

#[cfg(test)]
#[path = "bookmarks_tests.rs"]
mod tests;
