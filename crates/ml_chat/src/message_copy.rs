// SPDX-License-Identifier: AGPL-3.0-only

//! What a copy of a message puts on the clipboard (ReportedIssues.md CHAT-002): its text as
//! shown, HTML or Markdown, of the whole message or of its selected text, written as the
//! Chats page's "Copying messages" settings say; and what "Save as…" writes to a file
//! ([`SavedMessage`]), in the format the file's extension names.

use std::path::Path;

use chrono::NaiveDateTime;
use mm_render::{Block, HtmlOptions, Links, MessageDoc, Span, Style, html_page};
use settings::Setting as _;
use warpui::clipboard::ClipboardContent;
use warpui::platform::file_picker::SaveFileType;
use warpui::{AppContext, SingletonEntity as _};

use crate::settings::{ChatSettings, CopiedHtmlStyle, CopiedMarkdown};

/// What a copy takes of a message.
#[derive(Clone, Debug, PartialEq)]
pub struct Copied {
    /// The message's document, cut down to the selected text when it has some.
    pub doc: MessageDoc,
    /// The Markdown the whole message was typed as; `None` for a selected part and for a
    /// message nobody typed (a system message).
    pub typed: Option<String>,
    /// `{site}/{team name}` of the message's chat, for the links of channels and people.
    pub team_url: Option<String>,
}

/// The "Copying messages" settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopySettings {
    pub html_style: CopiedHtmlStyle,
    pub html_links: bool,
    pub markdown: CopiedMarkdown,
}

impl CopySettings {
    pub fn read(app: &AppContext) -> Self {
        let chats = ChatSettings::as_ref(app);
        Self {
            html_style: *chats.copied_html_style.value(),
            html_links: *chats.copied_html_links.value(),
            markdown: *chats.copied_markdown.value(),
        }
    }
}

/// What a copy puts on the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyFormat {
    /// The text as shown, alone ("Copy text").
    Text,
    /// The text as shown with the HTML beside it, as a browser copies (Ctrl/Cmd+C): a plain
    /// editor pastes the text, a rich one the formatting.
    TextWithHtml,
    /// The HTML, and its markup as the text ("Copy HTML"): a rich editor pastes the
    /// formatting, a plain one the tags.
    Html,
    /// The Markdown as text ("Copy Markdown").
    Markdown,
}

impl Copied {
    pub fn text(&self) -> String {
        self.doc.text_as_shown()
    }

    pub fn html(&self, settings: CopySettings) -> String {
        let links = self
            .team_url
            .clone()
            .filter(|_| settings.html_links)
            .map(|team_url| Links { team_url });
        self.doc.to_html(&HtmlOptions {
            styled: settings.html_style == CopiedHtmlStyle::Styled,
            links,
        })
    }

    pub fn markdown(&self, settings: CopySettings) -> String {
        match (&self.typed, settings.markdown) {
            (Some(typed), CopiedMarkdown::AsTyped) => typed.clone(),
            _ => self.doc.to_markdown(),
        }
    }

    pub fn clipboard(&self, format: CopyFormat, settings: CopySettings) -> ClipboardContent {
        match format {
            CopyFormat::Text => ClipboardContent::plain_text(self.text()),
            CopyFormat::TextWithHtml => ClipboardContent {
                html: Some(self.html(settings)),
                ..ClipboardContent::plain_text(self.text())
            },
            CopyFormat::Html => {
                let html = self.html(settings);
                ClipboardContent {
                    html: Some(html.clone()),
                    ..ClipboardContent::plain_text(html)
                }
            }
            CopyFormat::Markdown => ClipboardContent::plain_text(self.markdown(settings)),
        }
    }
}

/// The format a message is saved in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveFormat {
    Text,
    Html,
    Markdown,
}

impl SaveFormat {
    /// The formats with their names in the save dialog and their file extensions; a file gets
    /// a format's first.
    const ALL: [(SaveFormat, &'static str, &'static [&'static str]); 3] = [
        (SaveFormat::Text, "Text", &["txt"]),
        (SaveFormat::Html, "HTML", &["html", "htm"]),
        (SaveFormat::Markdown, "Markdown", &["md", "markdown"]),
    ];

    /// The file types the save dialog offers, text first.
    pub fn file_types() -> Vec<SaveFileType> {
        Self::ALL
            .iter()
            .map(|(_, name, extensions)| SaveFileType::new(name, extensions))
            .collect()
    }

    /// The format a file's extension names (the type picked in the save dialog, or the
    /// extension typed); text for any other.
    pub fn of(path: &Path) -> Self {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        Self::ALL
            .iter()
            .find(|(_, _, extensions)| {
                extension
                    .as_deref()
                    .is_some_and(|extension| extensions.contains(&extension))
            })
            .map_or(SaveFormat::Text, |(format, ..)| *format)
    }
}

/// A message to save in a file: what a copy takes of it, under a line naming its author and
/// when it was posted (user decision).
#[derive(Clone, Debug, PartialEq)]
pub struct SavedMessage {
    pub copied: Copied,
    /// The author's name as the chat shows it.
    pub author: String,
    /// The chat's name as its tab shows it.
    pub chat: String,
    /// When the message was posted, in my time zone.
    pub posted: NaiveDateTime,
    /// The time of day as the chat shows it (`11:30 AM` or `11:30`).
    pub time: String,
}

impl SavedMessage {
    /// The chat's name with the message's date and time: the file's suggested name and an
    /// HTML page's title.
    pub fn title(&self) -> String {
        format!("{} {}", self.chat, self.posted.format("%Y-%m-%d %H%M"))
    }

    /// The name the save dialog suggests: the title as a text file, safe on every system.
    pub fn file_name(&self) -> String {
        mm_sync::files::sanitize(&format!("{}.txt", self.title()))
    }

    /// The line over the message: its author in bold, then its date and time.
    fn byline(&self) -> MessageDoc {
        let bold = Style {
            bold: true,
            ..Style::default()
        };
        let when = format!(" {} {}", self.posted.format("%Y-%m-%d"), self.time);
        MessageDoc {
            blocks: vec![Block::Paragraph(vec![
                Span::text(self.author.as_str(), bold),
                Span::text(when, Style::default()),
            ])],
            jumbo_emoji: false,
        }
    }

    /// The file's contents in `format`: UTF-8 text with `\n` line ends; HTML as a whole page.
    pub fn contents(&self, format: SaveFormat, settings: CopySettings) -> String {
        let byline = self.byline();
        match format {
            SaveFormat::Text => format!("{}\n{}\n", byline.text_as_shown(), self.copied.text()),
            SaveFormat::Markdown => format!(
                "{}\n\n{}\n",
                byline.to_markdown(),
                self.copied.markdown(settings)
            ),
            SaveFormat::Html => html_page(
                &self.title(),
                &format!(
                    "{}\n{}",
                    byline.to_html(&HtmlOptions::default()),
                    self.copied.html(settings)
                ),
            ),
        }
    }
}

#[cfg(test)]
#[path = "message_copy_tests.rs"]
mod tests;
