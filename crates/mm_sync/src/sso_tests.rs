// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn config(pairs: &[(&str, &str)]) -> ClientConfig {
    ClientConfig(
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
    )
}

fn server() -> ServerUrl {
    ServerUrl::parse("https://chat.example.com").unwrap()
}

#[test]
fn providers_come_in_the_webapps_order_with_the_servers_labels() {
    let providers = SsoProvider::from_config(&config(&[
        ("EnableSaml", "true"),
        ("SamlLoginButtonText", "Company login"),
        ("EnableSignUpWithGitLab", "true"),
        ("GitLabButtonText", ""),
        ("EnableSignUpWithGoogle", "false"),
    ]));
    let labels: Vec<_> = providers.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(labels, ["GitLab", "Company login"]);
}

#[test]
fn the_browser_opens_the_mobile_login() {
    let gitlab = SsoProvider {
        service: SsoService::GitLab,
        label: "GitLab".into(),
    };
    assert_eq!(
        gitlab.login_url(&server()),
        "https://chat.example.com/oauth/gitlab/mobile_login?redirect_to=mmauth%3A%2F%2Fcallback"
    );
    let saml = SsoProvider {
        service: SsoService::Saml,
        label: "SAML".into(),
    };
    assert_eq!(
        saml.login_url(&server()),
        "https://chat.example.com/login/sso/saml?action=mobile&redirect_to=mmauth%3A%2F%2Fcallback"
    );
}

#[test]
fn the_callback_gives_the_token() {
    let link = "mmauth://callback/?MMAUTHTOKEN=abc123&MMCSRF=x&srv=https%3A%2F%2Fchat.example.com";
    assert_eq!(callback_token(link, &server()).unwrap().expose(), "abc123");
    // The same host reached another way, and an older server without `srv`.
    let plain = ServerUrl::parse("http://chat.example.com:8065").unwrap();
    assert!(callback_token(link, &plain).is_ok());
    assert!(callback_token("mmauth://callback?MMAUTHTOKEN=abc", &server()).is_ok());
}

#[test]
fn wrong_callbacks_are_explained() {
    let other = "mmauth://callback?MMAUTHTOKEN=abc&srv=https%3A%2F%2Fevil.example.org";
    let error = callback_token(other, &server()).unwrap_err();
    assert!(
        error.message.contains("another server"),
        "{}",
        error.message
    );
    let failed = callback_token("mmauth://callback", &server()).unwrap_err();
    assert!(failed.message.starts_with("The login didn't finish"));
    let wrong = callback_token("https://chat.example.com/?MMAUTHTOKEN=abc", &server()).unwrap_err();
    assert_eq!(wrong.message, "That isn't a login link.");
    assert!(callback_token("not a link", &server()).is_err());
}
