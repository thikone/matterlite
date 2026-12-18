// SPDX-License-Identifier: AGPL-3.0-only

//! Single sign-on through the system browser (M8 step 3b, M8.md "Decisions"): the server's
//! mobile flow, which ends by opening `mmauth://callback?MMAUTHTOKEN=…&MMCSRF=…&srv=…`.

use mm_api::ServerUrl;
use mm_model::{ClientConfig, SessionToken};
use url::Url;

use crate::auth::AuthError;

/// Where the server sends the browser back. A scheme in every server's default
/// `NativeAppSettings.AppCustomURLSchemes`.
pub const CALLBACK: &str = "mmauth://callback";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SsoService {
    GitLab,
    Google,
    Office365,
    OpenId,
    Saml,
}

impl SsoService {
    /// The service's name in the server's OAuth routes.
    fn oauth_name(self) -> Option<&'static str> {
        match self {
            Self::GitLab => Some("gitlab"),
            Self::Google => Some("google"),
            Self::Office365 => Some("office365"),
            Self::OpenId => Some("openid"),
            Self::Saml => None,
        }
    }
}

/// A sign-in button the server offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SsoProvider {
    pub service: SsoService,
    /// The button's text: the server's own for GitLab, OpenID and SAML, else the webapp's.
    pub label: String,
}

impl SsoProvider {
    /// The enabled providers, in the webapp's order (`login.tsx`).
    pub fn from_config(config: &ClientConfig) -> Vec<Self> {
        let text = |key: &str, default: &str| {
            config
                .get(key)
                .filter(|text| !text.trim().is_empty())
                .unwrap_or(default)
                .to_owned()
        };
        [
            (
                "EnableSignUpWithGitLab",
                SsoService::GitLab,
                text("GitLabButtonText", "GitLab"),
            ),
            (
                "EnableSignUpWithGoogle",
                SsoService::Google,
                "Google".to_owned(),
            ),
            (
                "EnableSignUpWithOffice365",
                SsoService::Office365,
                "Entra ID".to_owned(),
            ),
            (
                "EnableSignUpWithOpenId",
                SsoService::OpenId,
                text("OpenIdButtonText", "OpenID"),
            ),
            (
                "EnableSaml",
                SsoService::Saml,
                text("SamlLoginButtonText", "SAML"),
            ),
        ]
        .into_iter()
        .filter(|(key, _, _)| config.bool(key))
        .map(|(_, service, label)| Self { service, label })
        .collect()
    }

    /// The page to open in the browser: the server's mobile login for this provider, which
    /// ends at [`CALLBACK`].
    pub fn login_url(&self, server: &ServerUrl) -> String {
        let redirect: String = url::form_urlencoded::byte_serialize(CALLBACK.as_bytes()).collect();
        match self.service.oauth_name() {
            Some(name) => format!(
                "{}/oauth/{name}/mobile_login?redirect_to={redirect}",
                server.as_str()
            ),
            None => format!(
                "{}/login/sso/saml?action=mobile&redirect_to={redirect}",
                server.as_str()
            ),
        }
    }
}

/// The session token in the link the browser handed back for a login on `server`.
///
/// A link without a token is the server's error page's "back to the app": the browser shows
/// why. A link naming another host in `srv` (the server's Site URL) belongs to another server;
/// the same host on another scheme or port is the same server reached another way.
pub fn callback_token(link: &str, server: &ServerUrl) -> Result<SessionToken, AuthError> {
    let error = |message: &str| AuthError {
        message: message.to_owned(),
        needs_mfa: false,
    };
    let url = Url::parse(link.trim()).map_err(|_| error("That isn't a login link."))?;
    if !ml_scheme(url.scheme()) {
        return Err(error("That isn't a login link."));
    }
    let mut token = None;
    let mut site = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "MMAUTHTOKEN" => token = Some(value.into_owned()),
            "srv" => site = Some(value.into_owned()),
            _ => {}
        }
    }
    if let Some(site) = site.filter(|site| !site.is_empty()) {
        let site_host = Url::parse(&site)
            .ok()
            .and_then(|site| site.host_str().map(str::to_ascii_lowercase));
        let server_host = Url::parse(server.as_str())
            .ok()
            .and_then(|server| server.host_str().map(str::to_ascii_lowercase));
        if site_host != server_host {
            return Err(error(&format!(
                "This login is for another server ({site}), not {}.",
                server.as_str()
            )));
        }
    }
    token
        .filter(|token| !token.is_empty())
        .map(SessionToken::new)
        .ok_or_else(|| {
            error("The login didn't finish: the browser's page says why. Try again or use another way to log in.")
        })
}

fn ml_scheme(scheme: &str) -> bool {
    ["mmauth", "mmauthbeta"]
        .iter()
        .any(|known| scheme.eq_ignore_ascii_case(known))
}

#[cfg(test)]
#[path = "sso_tests.rs"]
mod tests;
