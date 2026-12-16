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

fn suggestion(complete: &str, suggestion: &str, hint: &str) -> mm_model::AutocompleteSuggestion {
    mm_model::AutocompleteSuggestion {
        complete: complete.into(),
        suggestion: suggestion.into(),
        hint: hint.into(),
        description: format!("about {suggestion}"),
    }
}

#[test]
fn the_input_is_the_command_typed_so_far() {
    assert_eq!(command_input("/AW"), Some("/aw".into()));
    assert_eq!(command_input("/Echo Hi"), Some("/echo Hi".into()));
    assert_eq!(command_input("hi /aw"), None);
    assert_eq!(command_input("/code\nline"), None);
}

#[test]
fn items_get_their_slash_sorted_and_an_execute_line_when_ready() {
    let server = [
        suggestion("away", "away", ""),
        suggestion("ava", "ava", "[x]"),
    ];
    let items = command_items("/a", &server);
    assert_eq!(
        items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["/ava", "/away"]
    );
    assert!(items.iter().all(|item| !item.execute));

    // After a space (or for free text) the command can run as typed.
    let items = command_items("/echo ", &[suggestion("echo ", "", "[text]")]);
    assert!(items[0].execute);
    assert_eq!(items[0].complete, "/echo ");
    assert!(command_items("/nothing ", &[]).is_empty());
}

#[test]
fn accepting_replaces_what_is_before_the_cursor() {
    let item = CommandItem {
        complete: "/away".into(),
        label: "/away".into(),
        hint: String::new(),
        description: String::new(),
        execute: false,
    };
    assert_eq!(accept_item("/aw", 3, &item), "/away ");
    assert_eq!(accept_item("/aw later", 3, &item), "/away later");
}
