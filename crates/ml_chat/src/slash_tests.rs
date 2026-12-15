// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn messages_starting_with_a_slash_are_commands() {
    assert_eq!(classify("hello /away"), Slash::NotCommand);
    assert_eq!(classify(" /away"), Slash::NotCommand);
    assert_eq!(classify("/away"), Slash::Server("/away ".into()));
    assert_eq!(
        classify("/ECHO   hello  world "),
        Slash::Server("/echo hello  world".into()),
        "the trigger in lower case, the arguments trimmed"
    );
    assert_eq!(
        classify("/search release notes"),
        Slash::Search("release notes".into())
    );
    assert_eq!(classify("/Leave"), Slash::Leave);
    assert_eq!(classify("/logout"), Slash::Logout);
    assert!(matches!(classify("/settings"), Slash::Unavailable(_)));
    assert_eq!(classify("/collapse"), Slash::Server("/collapse ".into()));
}

#[test]
fn site_links_point_into_chats_and_posts() {
    let site = "https://chat.example.com/";
    assert_eq!(
        site_link(
            "https://chat.example.com/dev-team/channels/town-square",
            site
        ),
        Some(SiteLink::Channel {
            team: "dev-team".into(),
            name: "town-square".into()
        })
    );
    assert_eq!(
        site_link("/dev-team/messages/@bob", site),
        Some(SiteLink::Direct {
            team: "dev-team".into(),
            username: "bob".into()
        })
    );
    assert_eq!(
        site_link("https://chat.example.com/t/messages/abc123", site),
        Some(SiteLink::Group {
            team: "t".into(),
            name: "abc123".into()
        })
    );
    assert_eq!(
        site_link("https://chat.example.com/t/pl/p1?x=1", site),
        Some(SiteLink::Permalink {
            team: "t".into(),
            post: "p1".into()
        })
    );
    assert_eq!(site_link("https://example.org/t/channels/x", site), None);
    assert_eq!(
        site_link("https://chat.example.com/admin_console", site),
        None
    );
}
