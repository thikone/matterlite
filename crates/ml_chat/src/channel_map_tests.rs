// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn not_loaded_rows_say_what_is_missing() {
    use timeline::HoleKind::*;
    // 2024-03-10 and 2024-06-20, UTC.
    let (march, june) = (1_710_072_000_000, 1_718_884_800_000);
    let utc: mm_model::User = serde_json::from_value(serde_json::json!({
        "id": "me", "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": "UTC"},
    }))
    .unwrap();
    let zone = mm_store::Zone::of(&utc);
    assert_eq!(
        hole_label(Older, None, Some(june), Some(march), zone),
        "Older history not loaded (the chat started March 2024)"
    );
    assert_eq!(
        hole_label(Older, None, None, None, zone),
        "Older history not loaded"
    );
    assert_eq!(
        hole_label(Gap, Some(march), Some(june), None, zone),
        "Messages not loaded between March 2024 and June 2024"
    );
    assert_eq!(
        hole_label(Gap, Some(march), Some(march + 1), None, zone),
        "Messages not loaded in March 2024"
    );
    assert_eq!(
        hole_label(Newer, Some(june), None, None, zone),
        "Newer messages not loaded"
    );
}

#[test]
fn a_hole_loads_on_the_side_of_the_message_kept_in_place() {
    // ReportedIssues.md MAP-001: a hole reached from above loaded older posts below it, so it
    // stayed in view and loaded on its own to the start of the history
    use super::super::HoleLoads;
    use timeline::HoleKind::*;
    let (a, b) = (Some(PostId::from("a")), Some(PostId::from("b")));
    let loads = |kind, anchored_above| {
        let mut loads = HoleLoads::default();
        loads.add(kind, anchored_above, &a, &b);
        loads
    };
    for kind in [Older, Gap] {
        assert_eq!(loads(kind, true).after, a, "{kind:?}");
        assert_eq!(loads(kind, true).before, None);
        assert_eq!(loads(kind, false).before, b, "{kind:?}");
        assert_eq!(loads(kind, false).after, None);
    }
    assert!(loads(Newer, true).newer);
    assert_eq!(loads(Replies, false), HoleLoads::default());
    // the hole above the oldest loaded post has nothing above it
    let mut top = HoleLoads::default();
    top.add(Gap, false, &None, &a);
    assert_eq!(top.before, a);
    // the first hole of each kind wins
    let mut both = loads(Older, true);
    both.add(Gap, true, &b, &None);
    assert_eq!(both.after, a);
}

#[test]
fn a_hole_knows_the_loaded_posts_on_both_sides() {
    // ReportedIssues.md MAP-001
    use mm_store::PageRequest;
    use serde_json::json;
    let me: mm_model::User = serde_json::from_value(json!({
        "id": "me", "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": "UTC"},
    }))
    .unwrap();
    let mut store = Store::new(me);
    store.set_channels(
        vec![mm_model::Channel {
            id: "c".into(),
            ..mm_model::Channel::default()
        }],
        vec![mm_model::ChannelMember {
            channel_id: "c".into(),
            user_id: "me".into(),
            ..mm_model::ChannelMember::default()
        }],
    );
    let page = |store: &mut Store, ids: &[(&str, i64)], request, prev: &str, next: &str| {
        let posts: serde_json::Map<String, serde_json::Value> = ids
            .iter()
            .map(|(id, at)| {
                let post = json!({"id": id, "user_id": "bob", "channel_id": "c", "create_at": at});
                (id.to_string(), post)
            })
            .collect();
        let order: Vec<&str> = ids.iter().rev().map(|(id, _)| *id).collect();
        let list: mm_model::PostList = serde_json::from_value(json!({
            "order": order, "posts": posts, "prev_post_id": prev, "next_post_id": next,
        }))
        .unwrap();
        store.add_posts(&"c".into(), &list, request);
    };
    let day = 86_400_000;
    let start = 1_768_046_400_000;
    // the newest stretch, and an older one with history before and after it
    page(
        &mut store,
        &[("y", start + 9 * day), ("z", start + 10 * day)],
        PageRequest::Newest,
        "x",
        "",
    );
    page(
        &mut store,
        &[("a", start), ("b", start + day)],
        PageRequest::Around,
        "p",
        "q",
    );
    let rows = timeline::rows(&store, &"c".into(), None);
    let holes: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| matches!(row, timeline::Row::Hole(_)))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(holes.len(), 2);
    let bounds = |index| {
        let (above, below) = super::super::hole_keys(&store, Some(&"c".into()), &rows, index);
        (
            above.map(|key| key.1.to_string()),
            below.map(|key| key.1.to_string()),
        )
    };
    assert_eq!(bounds(holes[0]), (None, Some("a".to_owned())));
    assert_eq!(
        bounds(holes[1]),
        (Some("b".to_owned()), Some("y".to_owned()))
    );
}

#[test]
fn keys_the_chat_doesnt_use_go_to_the_composer_but_enter_and_tab() {
    // ReportedIssues.md COMP-002
    use super::super::goes_to_composer;
    let key = |text: &str| warpui::keymap::Keystroke::parse(text).unwrap();
    for text in [
        "ctrl-v",
        "ctrl-a",
        "ctrl-x",
        "ctrl-z",
        "cmd-v",
        "backspace",
        "delete",
        "shift-left",
        "home",
        "end",
        "up",
    ] {
        assert!(goes_to_composer(&key(text)), "{text}");
    }
    // plain keys come as text; Enter would send the draft; Tab moves between controls
    for text in [
        "a",
        "shift-A",
        "space",
        "enter",
        "ctrl-enter",
        "tab",
        "shift-tab",
        "f5",
        "escape",
    ] {
        assert!(!goes_to_composer(&key(text)), "{text}");
    }
    // Ctrl+Alt is AltGr on Windows and Linux: what it types comes as text
    assert_eq!(
        goes_to_composer(&key("ctrl-alt-q")),
        cfg!(target_os = "macos")
    );
    assert_eq!(
        goes_to_composer(&key("alt-shift-X")),
        !cfg!(target_os = "macos")
    );
}
