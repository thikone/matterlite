// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::json;

use super::*;
use crate::NoLookup;

fn post(value: Value) -> Post {
    serde_json::from_value(value).unwrap()
}

const GITHUB_IMAGE: &str = "https://repository-images.githubusercontent.com/1/e8";

fn opengraph(props: Value) -> Post {
    post(json!({
        "id": "p", "message": "https://github.com/mattermost/mattermost", "props": props,
        "metadata": {
            "embeds": [{"type": "opengraph", "url": "https://github.com/mattermost/mattermost",
                        "data": {"site_name": "GitHub", "title": "mattermost &amp; co",
                                 "description": "Open source", "url": "",
                                 "images": [{"url": GITHUB_IMAGE, "secure_url": "",
                                             "width": 0, "height": 0}]}}],
            "images": {GITHUB_IMAGE: {"width": 1280, "height": 640, "format": "png"}}
        }
    }))
}

#[test]
fn an_opengraph_embed_is_a_link_preview_with_its_measured_image() {
    let Some(Embed::Link(link)) = embed(&opengraph(json!({}))) else {
        panic!("no link preview");
    };
    assert_eq!(link.url, "https://github.com/mattermost/mattermost");
    assert_eq!(link.site_name.as_deref(), Some("GitHub"));
    assert_eq!(link.title, "mattermost & co");
    let image = link.image.unwrap();
    assert_eq!(
        (image.url.as_str(), image.width, image.height),
        (GITHUB_IMAGE, 1280, 640)
    );
    assert!(link.large);
    assert_eq!(
        image.fit(LARGE_IMAGE_WIDTH, LARGE_IMAGE_HEIGHT),
        Some((392., 196.))
    );
}

#[test]
fn a_removed_link_preview_is_not_shown() {
    assert_eq!(
        embed(&opengraph(json!({"remove_link_preview": "true"}))),
        None
    );
}

#[test]
fn the_image_nearest_the_thumbnail_size_is_chosen() {
    let post = post(json!({
        "id": "p",
        "metadata": {"embeds": [{"type": "opengraph", "url": "https://a.example",
            "data": {"title": "A", "images": [
                {"url": "https://a.example/unknown.png"},
                {"url": "https://a.example/big.png", "width": 1200, "height": 900},
                {"url": "https://a.example/small.png", "width": 100, "height": 100},
            ]}}]}
    }));
    let Some(Embed::Link(link)) = embed(&post) else {
        panic!()
    };
    let image = link.image.unwrap();
    assert_eq!(image.url, "https://a.example/small.png");
    assert!(!link.large);
}

#[test]
fn image_and_permalink_embeds() {
    let image = post(json!({
        "id": "p",
        "metadata": {"embeds": [{"type": "image", "url": "https://a.example/cat.gif"}],
                     "images": {"https://a.example/cat.gif": {"width": 800, "height": 600}}}
    }));
    assert_eq!(
        embed(&image),
        Some(Embed::Image(WebImage {
            url: "https://a.example/cat.gif".into(),
            width: 800,
            height: 600
        }))
    );
    let quoted = post(json!({
        "id": "p",
        "metadata": {"embeds": [{"type": "permalink", "url": "",
            "data": {"post_id": "q", "channel_id": "c", "channel_display_name": "Dev",
                     "team_name": "matterlite",
                     "post": {"id": "q", "user_id": "u", "message": "the quoted text"}}}]}
    }));
    let Some(Embed::Permalink(preview)) = embed(&quoted) else {
        panic!()
    };
    assert_eq!(preview.post.message, "the quoted text");
    assert_eq!(preview.channel_name, "Dev");
    // A system message shows no preview, and a message attachment isn't an embed.
    let mut system = image.clone();
    system.post_type = "system_header_change".into();
    assert_eq!(embed(&system), None);
    let attachment = post(json!({
        "id": "p", "metadata": {"embeds": [{"type": "message_attachment"}]}
    }));
    assert_eq!(embed(&attachment), None);
}

#[test]
fn message_attachments_are_parsed_and_their_markdown_rendered() {
    let post = post(json!({
        "id": "p",
        "props": {"attachments": [{
            "color": "#3DB887", "fallback": "Build passed", "pretext": "CI report",
            "title": "Build #42 passed", "title_link": "https://example.com/builds/42",
            "text": "All **312** tests passed.",
            "fields": [{"short": true, "title": "Branch", "value": "main"},
                       {"short": false, "title": "Count", "value": 3},
                       {"title": "", "value": ""}],
            "image_url": "javascript:alert(1)", "footer": "ci",
            "actions": [
                {"id": "ok", "name": "Approve", "type": "button", "style": "good",
                 "cookie": "c1"},
                {"id": "pick", "name": "Pick", "type": "select",
                 "options": [{"text": "One", "value": "1"}]},
                {"id": "", "name": "No id"}
            ]
        }, {"color": "danger", "text": "second"}]}
    }));
    let context = Context::new(&NoLookup, "me");
    let list = attachments(&post, &context);
    assert_eq!(list.len(), 2);
    let first = &list[0];
    assert_eq!(first.color, Some((0x3d, 0xb8, 0x87)));
    assert_eq!(first.title.as_deref(), Some("Build #42 passed"));
    assert!(first.text.is_some() && first.pretext.is_some());
    assert_eq!(first.fields.len(), 2);
    assert!(first.fields[0].short && !first.fields[1].short);
    // Not a web address: no image.
    assert_eq!(first.image, None);
    assert_eq!(first.actions.len(), 2);
    assert_eq!(first.actions[0].cookie, "c1");
    assert_eq!(
        first.actions[1].kind,
        ActionKind::Select {
            options: vec![("One".into(), "1".into())],
            data_source: None
        }
    );
    assert_eq!(list[1].color, Some((0xe4, 0x03, 0x03)));
}

#[test]
fn colours() {
    assert_eq!(parse_color("#fff"), Some((255, 255, 255)));
    assert_eq!(parse_color("good"), Some((0, 0xc1, 0)));
    assert_eq!(parse_color("#12345"), None);
    assert_eq!(parse_color("blue"), None);
}
