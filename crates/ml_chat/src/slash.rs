// SPDX-License-Identifier: AGPL-3.0-only

//! Slash commands in the composer (M7 step 5), as the webapp's `executeCommand`
//! (`CS/actions/command.ts`): the commands the client handles itself, the text sent to
//! `commands/execute` for the others, and reading the `goto_location` a command answers
//! with.

/// What a message starting with `/` is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slash {
    /// Not a command: an ordinary message.
    NotCommand,
    /// For the server, as the webapp sends it: the trigger in lower case, a space, the
    /// arguments trimmed.
    Server(String),
    /// `/search …`: the Search tab with these words.
    Search(String),
    /// `/leave`: the webapp leaves open channels on the server, asks before leaving a
    /// private one and closes DMs and GMs itself.
    Leave,
    /// `/logout`: the account dialog (log out, keeping or deleting the local data).
    Logout,
    /// A webapp command MatterLite has nothing for (yet).
    Unavailable(&'static str),
}

/// What `message` asks for. Only text starting with `/` is a command (`/` after a space is
/// a message).
pub fn classify(message: &str) -> Slash {
    if !message.starts_with('/') {
        return Slash::NotCommand;
    }
    let length = message.find(char::is_whitespace).unwrap_or(message.len());
    let trigger = message[..length].to_lowercase();
    let rest = message[length..].trim();
    match trigger.as_str() {
        "/search" => Slash::Search(rest.to_owned()),
        "/leave" => Slash::Leave,
        "/logout" => Slash::Logout,
        "/settings" => Slash::Unavailable("Settings come with a later version of MatterLite."),
        "/shortcuts" => Slash::Unavailable("MatterLite has no keyboard shortcuts dialog yet."),
        "/marketplace" => Slash::Unavailable("The plugin marketplace is in the webapp only."),
        _ => Slash::Server(format!("{trigger} {rest}")),
    }
}

/// A place on the server's own site that a command's `goto_location` (or a link) points to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SiteLink {
    /// `{site}/{team}/channels/{name}`.
    Channel { team: String, name: String },
    /// `{site}/{team}/messages/@{username}`.
    Direct { team: String, username: String },
    /// `{site}/{team}/messages/{gm name}`.
    Group { team: String, name: String },
    /// `{site}/{team}/pl/{post id}`.
    Permalink { team: String, post: String },
}

/// Reads `url` as a link into the site at `site` (its `SiteURL` or the address MatterLite
/// uses); `None` for anything else, which opens in the browser.
pub fn site_link(url: &str, site: &str) -> Option<SiteLink> {
    let site = site.trim_end_matches('/');
    let path = if url.starts_with('/') {
        url
    } else {
        url.strip_prefix(site)?
    };
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    match parts.as_slice() {
        [team, "channels", name] => Some(SiteLink::Channel {
            team: (*team).to_owned(),
            name: (*name).to_owned(),
        }),
        [team, "messages", name] => Some(match name.strip_prefix('@') {
            Some(username) => SiteLink::Direct {
                team: (*team).to_owned(),
                username: username.to_owned(),
            },
            None => SiteLink::Group {
                team: (*team).to_owned(),
                name: (*name).to_owned(),
            },
        }),
        [team, "pl", post] => Some(SiteLink::Permalink {
            team: (*team).to_owned(),
            post: (*post).to_owned(),
        }),
        _ => None,
    }
}

/// A line of the command list under `/` (the webapp's `CommandProvider`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandItem {
    /// What the text before the cursor becomes (`/away`), followed by a space.
    pub complete: String,
    /// The word shown (`/away`).
    pub label: String,
    pub hint: String,
    pub description: String,
    /// "Execute Current Command": taking it runs what was typed.
    pub execute: bool,
}

/// What to ask the server for when the text before the cursor is `pretext`: the command
/// typed so far, its trigger in lower case (`handleWebapp`); none for text that isn't a
/// command or spans lines.
pub fn command_input(pretext: &str) -> Option<String> {
    if !pretext.starts_with('/') || pretext.contains('\n') {
        return None;
    }
    Some(match pretext.find(' ') {
        None => pretext.to_lowercase(),
        Some(space) => format!("{}{}", pretext[..space].to_lowercase(), &pretext[space..]),
    })
}

/// The list for `input` from the server's suggestions: each with its `/`, sorted while only
/// the trigger is typed, and "Execute Current Command" first once the input ends with a
/// space or the command takes free text (`shouldAddExecuteItem`).
pub fn command_items(input: &str, server: &[mm_model::AutocompleteSuggestion]) -> Vec<CommandItem> {
    let mut items: Vec<CommandItem> = Vec::new();
    for suggestion in server {
        let complete = format!("/{}", suggestion.complete);
        if items.iter().any(|item| item.complete == complete) {
            continue;
        }
        items.push(CommandItem {
            complete,
            label: format!("/{}", suggestion.suggestion),
            hint: suggestion.hint.clone(),
            description: suggestion.description.clone(),
            execute: false,
        });
    }
    if !input.contains(' ') {
        items.sort_by_key(|item| item.label.to_lowercase());
    }
    let free_text = server
        .iter()
        .any(|suggestion| suggestion.suggestion.is_empty());
    if !server.is_empty() && (input.ends_with(' ') || free_text) {
        items.insert(
            0,
            CommandItem {
                complete: input.to_owned(),
                label: "Execute current command".to_owned(),
                hint: String::new(),
                description: "Run the command as typed (Enter).".to_owned(),
                execute: true,
            },
        );
    }
    items
}

/// The text after taking `item` at `caret` (a byte offset): what was before the cursor
/// becomes the item's completion and a space (`handleCompleteWord`); the rest stays.
pub fn accept_item(text: &str, caret: usize, item: &CommandItem) -> String {
    let rest = text.get(caret..).unwrap_or("");
    format!("{} {}", item.complete.trim_end(), rest.trim_start())
        .trim_end_matches(' ')
        .to_owned()
        + if rest.trim().is_empty() { " " } else { "" }
}

#[cfg(test)]
#[path = "slash_tests.rs"]
mod tests;
