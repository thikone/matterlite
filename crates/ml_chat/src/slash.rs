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

#[cfg(test)]
#[path = "slash_tests.rs"]
mod tests;
