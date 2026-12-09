// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::json;

use super::*;

fn post(value: serde_json::Value) -> Post {
    serde_json::from_value(value).unwrap()
}

#[test]
fn a_posts_web_images_are_collected_without_rendering() {
    let link = post(json!({
        "id": "p",
        "metadata": {"embeds": [{"type": "opengraph", "url": "https://a.example",
            "data": {"title": "A", "images": [{"url": "https://a.example/i.png"}]}}]}
    }));
    assert!(may_have_extras(&link));
    assert_eq!(image_urls(&link, true), ["https://a.example/i.png"]);
    // Link previews off: not its image.
    assert!(image_urls(&link, false).is_empty());
    let attachment = post(json!({
        "id": "p",
        "props": {"attachments": [{"author_icon": " https://a.example/a.png ",
                                   "image_url": "ftp://a.example/x.png",
                                   "thumb_url": "https://a.example/t.png"}]}
    }));
    assert_eq!(
        image_urls(&attachment, true),
        ["https://a.example/a.png", "https://a.example/t.png"]
    );
    assert!(!may_have_extras(&post(json!({"id": "p", "message": "hi"}))));
}

#[test]
fn a_long_quoted_post_is_cut() {
    let message: String = (0..10).map(|i| format!("paragraph {i}\n\n")).collect();
    let quoting = post(json!({
        "id": "p",
        "metadata": {"embeds": [{"type": "permalink", "url": "",
            "data": {"post_id": "q", "channel_id": "c", "channel_display_name": "Dev",
                     "post": {"id": "q", "user_id": "u", "message": message}}}]}
    }));
    let lookup = mm_render::NoLookup;
    let extras = parse(&quoting, &mm_render::Context::new(&lookup, "me"));
    let quoted = extras.quoted.as_ref().unwrap();
    assert_eq!(quoted.blocks.len(), QUOTE_BLOCKS + 1);
    assert!(extras.attachments.is_empty());
}
