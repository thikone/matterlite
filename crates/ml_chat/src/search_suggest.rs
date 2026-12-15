// SPDX-License-Identifier: AGPL-3.0-only

//! Suggestions for the Search tab's modifiers (M7 step 4b), as the webapp's search box
//! offers them (`components/suggestion/search_*_provider.tsx`): users after `from:`, chats
//! after `in:` (or `channel:`), dates after `on:`, `before:` and `after:`, and the modifiers
//! themselves while one is being typed or the field is empty. The server parses the
//! modifiers; these only help to write them.

use chrono::{Days, Months, NaiveDate};
use mm_model::{ChannelType, TeamId};
use mm_store::{Store, dm_partner, full_name};

/// At most this many users or chats are suggested.
const LIMIT: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A modifier to start (`from:`), with what it does.
    Modifier,
    User,
    Chat,
    Date,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub kind: Kind,
    /// What goes into the query (`from:` or `bob` or `town-square` or `2026-12-15`).
    pub term: String,
    /// The line shown (`@bob`, `Town Square`, `Today`).
    pub label: String,
    /// Shown after the label, muted (the full name, the chat kind, the date).
    pub detail: String,
}

/// The modifiers, as the webapp's search hints list them.
const MODIFIERS: [(&str, &str); 6] = [
    ("from:", "messages from a person"),
    ("in:", "messages in a chat"),
    ("on:", "messages on a date"),
    ("before:", "messages before a date"),
    ("after:", "messages after a date"),
    ("-", "leave out messages with a word"),
];

/// The word being typed: the query's last word, or empty after a space.
fn current_word(query: &str) -> &str {
    if query.ends_with(char::is_whitespace) {
        return "";
    }
    query.rsplit(char::is_whitespace).next().unwrap_or("")
}

/// What to suggest for `query` (the cursor at its end) in `team` (`None`: all teams).
pub fn suggestions(
    query: &str,
    store: &Store,
    team: Option<&TeamId>,
    today: NaiveDate,
) -> Vec<Suggestion> {
    let word = current_word(query);
    let lower = word.to_lowercase();
    if let Some((modifier, value)) = lower.split_once(':') {
        return match modifier {
            "from" => users(store, value),
            "in" | "channel" => chats(store, team, value),
            "on" | "before" | "after" => dates(today, value),
            _ => Vec::new(),
        };
    }
    // The empty field lists every modifier; a word lists those it starts (at least two
    // letters, so ordinary words rarely trigger it).
    if query.trim().is_empty() || lower.len() >= 2 {
        return MODIFIERS
            .iter()
            .filter(|(modifier, _)| {
                query.trim().is_empty() || (modifier.starts_with(&lower) && **modifier != lower)
            })
            .map(|(modifier, hint)| Suggestion {
                kind: Kind::Modifier,
                term: (*modifier).to_owned(),
                label: (*modifier).to_owned(),
                detail: (*hint).to_owned(),
            })
            .collect();
    }
    Vec::new()
}

/// The query with the word being typed completed by `suggestion`: a modifier replaces the
/// word; a value replaces what follows the colon and ends with a space.
pub fn accept(query: &str, suggestion: &Suggestion) -> String {
    let word = current_word(query);
    let head = &query[..query.len() - word.len()];
    match suggestion.kind {
        Kind::Modifier => format!("{head}{}", suggestion.term),
        _ => {
            let modifier = word.split_once(':').map_or("", |(modifier, _)| modifier);
            format!("{head}{modifier}:{} ", suggestion.term)
        }
    }
}

/// Users whose username, names or nickname start with `prefix` (`@` ignored), by username.
fn users(store: &Store, prefix: &str) -> Vec<Suggestion> {
    let prefix = prefix.trim_start_matches('@');
    let mut found: Vec<Suggestion> = store
        .users
        .values()
        .filter(|user| user.delete_at == 0)
        .filter(|user| {
            [
                &user.username,
                &user.first_name,
                &user.last_name,
                &user.nickname,
            ]
            .iter()
            .any(|name| name.to_lowercase().starts_with(prefix))
        })
        .map(|user| Suggestion {
            kind: Kind::User,
            term: user.username.clone(),
            label: format!("@{}", user.username),
            // The webapp's description: the full name, the nickname in brackets.
            detail: match (full_name(user), user.nickname.trim()) {
                (name, "") => name,
                (name, nickname) if name.is_empty() => format!("({nickname})"),
                (name, nickname) => format!("{name} ({nickname})"),
            },
        })
        .collect();
    found.sort_by(|a, b| a.term.cmp(&b.term));
    found.truncate(LIMIT);
    found
}

/// The name a chat has in `in:`: its URL name, `@username` for a DM, `@a,b,c` for a GM
/// (`getChannelNameForSearch`).
pub fn search_name(store: &Store, channel: &mm_model::Channel) -> Option<String> {
    Some(match channel.channel_type {
        ChannelType::Direct => {
            let partner = dm_partner(&channel.name, &store.me)?;
            format!("@{}", store.users.get(&partner)?.username)
        }
        ChannelType::Group => format!("@{}", channel.display_name.replace(char::is_whitespace, "")),
        _ => channel.name.clone(),
    })
}

/// My chats in the team (DMs and GMs always) whose name, display name or `in:` name starts
/// with `prefix` (`@` or `~` ignored; with `@`, only DMs and GMs): channels first, then
/// private ones, then DMs and GMs, each by name.
fn chats(store: &Store, team: Option<&TeamId>, prefix: &str) -> Vec<Suggestion> {
    let direct_only = prefix.starts_with('@');
    let prefix = prefix.trim_start_matches(['@', '~']);
    let mut found: Vec<(u8, Suggestion)> = store
        .channels
        .values()
        .filter(|channel| store.channel_members.contains_key(&channel.id))
        .filter(|channel| {
            channel.team_id.is_empty() || team.is_none_or(|team| channel.team_id == *team)
        })
        .filter_map(|channel| {
            let order = match channel.channel_type {
                ChannelType::Open => 0,
                ChannelType::Private => 1,
                ChannelType::Direct => 2,
                ChannelType::Group => 3,
                ChannelType::Other(_) => return None,
            };
            if direct_only && order < 2 {
                return None;
            }
            let term = search_name(store, channel)?;
            let label = store
                .channel_name(&channel.id)
                .unwrap_or_else(|| channel.display_name.clone());
            let matches = [&term, &label, &channel.name].iter().any(|name| {
                name.trim_start_matches('@')
                    .to_lowercase()
                    .starts_with(prefix)
            });
            matches.then(|| {
                (
                    order,
                    Suggestion {
                        kind: Kind::Chat,
                        detail: match order {
                            0 => "channel",
                            1 => "private channel",
                            2 => "direct message",
                            _ => "group message",
                        }
                        .to_owned(),
                        term,
                        label,
                    },
                )
            })
        })
        .collect();
    found.sort_by(|(a_order, a), (b_order, b)| {
        a_order
            .cmp(b_order)
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
    });
    found.truncate(LIMIT);
    found
        .into_iter()
        .map(|(_, suggestion)| suggestion)
        .collect()
}

/// Dates for `on:`, `before:` and `after:`: a typed date when it's complete, else today,
/// yesterday, a week and a month ago, as far as they start with what was typed.
fn dates(today: NaiveDate, typed: &str) -> Vec<Suggestion> {
    if typed.len() == 10
        && let Ok(date) = NaiveDate::parse_from_str(typed, "%Y-%m-%d")
    {
        return vec![date_suggestion(date, "Selected date")];
    }
    [
        (Some(today), "Today"),
        (today.checked_sub_days(Days::new(1)), "Yesterday"),
        (today.checked_sub_days(Days::new(7)), "A week ago"),
        (today.checked_sub_months(Months::new(1)), "A month ago"),
    ]
    .into_iter()
    .filter_map(|(date, label)| Some(date_suggestion(date?, label)))
    .filter(|suggestion| suggestion.term.starts_with(typed))
    .collect()
}

fn date_suggestion(date: NaiveDate, label: &str) -> Suggestion {
    Suggestion {
        kind: Kind::Date,
        term: date.format("%Y-%m-%d").to_string(),
        label: label.to_owned(),
        detail: date.format("%A, %B %-d, %Y").to_string(),
    }
}

#[cfg(test)]
#[path = "search_suggest_tests.rs"]
mod tests;
