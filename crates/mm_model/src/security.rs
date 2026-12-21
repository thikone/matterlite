// SPDX-License-Identifier: AGPL-3.0-only

//! My sessions, personal access tokens and MFA secret (M9 step 7d, the Security page). The
//! server leaves the tokens out of the lists; a token's text is known only in the answer that
//! creates it, and neither it nor an MFA secret shows in `Debug`.

use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;

use crate::de::string_map;
use crate::token::SessionToken;

/// A signed-in session (`GET /users/{id}/sessions`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UserSession {
    pub id: String,
    pub create_at: i64,
    pub expires_at: i64,
    pub last_activity_at: i64,
    pub device_id: String,
    /// `platform`, `os`, `browser`, `type` ("UserAccessToken" for a token's session), …
    #[serde(deserialize_with = "string_map")]
    pub props: HashMap<String, String>,
}

impl UserSession {
    /// A personal access token's session: the token list shows those.
    pub fn is_access_token(&self) -> bool {
        self.props.get("type").map(String::as_str) == Some("UserAccessToken")
    }
}

/// A personal access token, without its text (`GET /users/{id}/tokens`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UserAccessToken {
    pub id: String,
    pub description: String,
    pub is_active: bool,
}

/// A token just created (`POST /users/{id}/tokens`): the one time its text is known.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct CreatedAccessToken {
    pub id: String,
    #[serde(default)]
    pub description: String,
    #[serde(deserialize_with = "token")]
    pub token: SessionToken,
}

impl fmt::Debug for CreatedAccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedAccessToken")
            .field("id", &self.id)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// A new MFA secret (`POST /users/{id}/mfa/generate`): the secret and a QR code of it, a
/// base64 PNG.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct MfaSecret {
    pub secret: String,
    pub qr_code: String,
}

impl fmt::Debug for MfaSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MfaSecret(…)")
    }
}

fn token<'de, D>(deserializer: D) -> Result<SessionToken, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(SessionToken::new)
}

#[cfg(test)]
#[path = "security_tests.rs"]
mod tests;
