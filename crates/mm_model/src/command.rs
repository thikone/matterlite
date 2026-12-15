// SPDX-License-Identifier: AGPL-3.0-only

//! Slash commands (`server/public/model/command_response.go`, `command_autocomplete.go`).

use serde::{Deserialize, Serialize};

/// What `POST /commands/execute` answers. The text of an ephemeral or in-channel response
/// arrives as a post over the WebSocket; the client acts on `goto_location` and keeps
/// `trigger_id` for the dialog the command may open.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandResponse {
    pub response_type: String,
    pub text: String,
    pub goto_location: String,
    pub trigger_id: String,
}

/// One of `GET /teams/{id}/commands/autocomplete_suggestions`: what the input becomes
/// (`Complete`), the word suggested, a hint for its arguments and a description. The
/// server spells these fields with capitals.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AutocompleteSuggestion {
    pub complete: String,
    pub suggestion: String,
    pub hint: String,
    pub description: String,
}
