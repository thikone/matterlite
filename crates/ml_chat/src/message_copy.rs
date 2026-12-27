// SPDX-License-Identifier: AGPL-3.0-only

//! What a copy of a message puts on the clipboard (ReportedIssues.md CHAT-002): its text as
//! shown, HTML or Markdown, of the whole message or of its selected text, written as the
//! Chats page's "Copying messages" settings say.

use mm_render::{HtmlOptions, Links, MessageDoc};
use settings::Setting as _;
use warpui::clipboard::ClipboardContent;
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

#[cfg(test)]
#[path = "message_copy_tests.rs"]
mod tests;
