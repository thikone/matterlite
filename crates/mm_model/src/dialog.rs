// SPDX-License-Identifier: AGPL-3.0-only

//! Interactive dialogs (`server/public/model/integration_action.go`): what an integration
//! asks the client to show (`open_dialog`), and the server's answer to a submission.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// An `open_dialog` event: the dialog, the trigger it answers, and where to submit it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenDialogRequest {
    pub trigger_id: String,
    /// The integration's URL; the server sends the submission there.
    pub url: String,
    pub dialog: Dialog,
    /// Set by the server from the trigger; sent back with the submission.
    pub channel_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dialog {
    pub callback_id: String,
    pub title: String,
    pub introduction_text: String,
    pub icon_url: String,
    pub elements: Vec<DialogElement>,
    pub submit_label: String,
    pub notify_on_cancel: bool,
    pub state: String,
}

/// A field: `text` (subtypes `email`, `number`, `password`, `tel`, `url`), `textarea`,
/// `select` (static `options`, or `data_source` `users` / `channels`), `bool` or `radio`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DialogElement {
    pub display_name: String,
    pub name: String,
    #[serde(rename = "type")]
    pub element_type: String,
    pub subtype: String,
    pub default: String,
    pub placeholder: String,
    pub help_text: String,
    pub optional: bool,
    pub min_length: usize,
    pub max_length: usize,
    pub data_source: String,
    #[serde(deserialize_with = "crate::de::null_default")]
    pub options: Vec<DialogOption>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DialogOption {
    pub text: String,
    pub value: String,
}

/// The answer to `POST /actions/dialogs/submit`: a message for the whole form, or one per
/// field (by name); empty when the integration took it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubmitDialogResponse {
    pub error: String,
    pub errors: HashMap<String, String>,
}
