// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn link(id: &str, url: &str, emoji: &str) -> ChannelBookmark {
    ChannelBookmark {
        id: id.into(),
        display_name: id.to_uppercase(),
        kind: "link".into(),
        link_url: url.into(),
        emoji: emoji.into(),
        ..ChannelBookmark::default()
    }
}

#[test]
fn rows_show_the_site_or_the_file() {
    let file = ChannelBookmark {
        id: "f".into(),
        display_name: "Plan".into(),
        channel_id: "dev".into(),
        kind: "file".into(),
        file_id: "file1".into(),
        file: Some(FileInfo {
            id: "file1".into(),
            name: "plan.pdf".into(),
            size: 2048,
            extension: "pdf".into(),
            ..FileInfo::default()
        }),
        ..ChannelBookmark::default()
    };
    let hidden = ChannelBookmark {
        file: None,
        ..file.clone()
    };
    let rows = rows(&[
        link("a", "https://user@docs.example.com:8443/x?y#z", ":smile:"),
        link("b", "https://example.com", "not_an_emoji"),
        file,
        hidden,
    ]);
    assert_eq!(rows[0].detail, "docs.example.com:8443");
    assert_eq!(rows[0].icon, RowIcon::Emoji("smile".into()));
    assert!(rows[0].is_link);
    assert_eq!(rows[1].icon, RowIcon::Link);
    assert_eq!(rows[2].detail, "plan.pdf · 2.0 KB");
    // The server sends the file without its chat; the bookmark's chat is filled in.
    let Open::File(opened) = &rows[2].open else {
        panic!("{:?}", rows[2].open);
    };
    assert_eq!(opened.channel_id.as_str(), "dev");
    assert_eq!(rows[3].open, Open::Nothing);
}

#[test]
fn names_and_addresses_are_checked() {
    assert_eq!(check_name("  Docs "), Ok("Docs".to_owned()));
    assert!(check_name("   ").is_err());
    assert!(check_name(&"x".repeat(65)).is_err());
    assert_eq!(
        check_url(" example.com/a "),
        Ok("https://example.com/a".to_owned())
    );
    assert_eq!(check_url("http://x.y"), Ok("http://x.y".to_owned()));
    assert!(check_url("ftp://x.y").is_err());
    assert!(check_url("javascript://x").is_err());
    assert!(check_url("https://").is_err());
    assert!(check_url("https://a b").is_err());
    assert!(check_url("").is_err());
}

#[test]
fn copy_gives_the_address_or_the_files_download_link() {
    assert_eq!(
        copy_text(&link("a", "https://a.example", ""), "https://chat.example/"),
        Some("https://a.example".to_owned())
    );
    let file = ChannelBookmark {
        kind: "file".into(),
        file_id: "f1".into(),
        ..ChannelBookmark::default()
    };
    assert_eq!(
        copy_text(&file, "https://chat.example/"),
        Some("https://chat.example/api/v4/files/f1?download=1".to_owned())
    );
}
