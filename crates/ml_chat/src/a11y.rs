// SPDX-License-Identifier: AGPL-3.0-only

//! What MatterLite reads out to screen readers (M9 step 10c). WarpUI sends announcements to
//! VoiceOver on macOS and, through AccessKit, to UI Automation on Windows and AT-SPI on Linux.
//! Views announce what changes on screen without a focus change: the chat shown, a new message
//! in it, the tool panel's tab, a page of Settings, a dialog. Nothing is computed while no screen
//! reader listens.

use mm_model::{ChannelId, ChannelType};

use crate::settings_pages::{Change, Control, Row};
use mm_store::Store;
use warpui::accessibility::{AccessibilityContent, WarpA11yRole};
use warpui::{AppContext, View, ViewContext};

/// The longest message read out; the rest is cut.
const MAX_MESSAGE: usize = 300;

/// A screen reader listens.
pub(crate) fn listening(app: &AppContext) -> bool {
    app.is_screen_reader_enabled().unwrap_or(false)
}

/// Reads `text` out (when a screen reader listens).
pub(crate) fn announce<V: View>(ctx: &mut ViewContext<V>, text: impl Into<String>) {
    if listening(ctx) {
        ctx.emit_a11y_content(AccessibilityContent::new_without_help(
            text,
            WarpA11yRole::UserAction,
        ));
    }
}

/// A chat as it is read out when shown: "Dev, channel, 3 unread, 1 mention".
pub(crate) fn chat(store: &Store, channel: &ChannelId) -> String {
    let name = store
        .channel_name(channel)
        .unwrap_or_else(|| "A chat".to_owned());
    let kind = match store.channels.get(channel).map(|c| &c.channel_type) {
        Some(ChannelType::Open) => "channel",
        Some(ChannelType::Private) => "private channel",
        Some(ChannelType::Direct) => "direct message",
        Some(ChannelType::Group) => "group message",
        _ => "chat",
    };
    let mut text = format!("{name}, {kind}");
    if let Some(unread) = store.channel_unread(channel) {
        if unread.messages > 0 && !unread.muted {
            text.push_str(&format!(", {} unread", unread.messages));
        }
        match unread.mentions {
            0 => {}
            1 => text.push_str(", 1 mention"),
            n => text.push_str(&format!(", {n} mentions")),
        }
    }
    text
}

/// A new message as it is read out: "bob: text", or "bob in Dev: text" when more than one
/// chat shows. Long messages are cut.
pub(crate) fn message(author: &str, text: &str, chat: Option<&str>) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = match text.char_indices().nth(MAX_MESSAGE) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    };
    match chat {
        Some(chat) => format!("{author} in {chat}: {text}"),
        None => format!("{author}: {text}"),
    }
}

/// A setting as it is read out after a change: "Vim mode, on", "Theme, Dark". `row` is the
/// row as it was before the change.
pub(crate) fn setting(row: &Row, change: Change) -> Option<String> {
    let value = match (&row.control, change) {
        (Control::Toggle(on), Change::Toggle) => if *on { "off" } else { "on" }.to_owned(),
        (Control::Choice { options, .. }, Change::Choose(index)) => options.get(index)?.clone(),
        (
            Control::Number {
                value,
                min,
                max,
                step,
            },
            Change::Step(up),
        ) => if up {
            (value + step).min(*max)
        } else {
            value.saturating_sub(*step).max(*min)
        }
        .to_string(),
        _ => return None,
    };
    Some(format!("{}, {value}", row.label))
}

#[cfg(test)]
#[path = "a11y_tests.rs"]
mod tests;
