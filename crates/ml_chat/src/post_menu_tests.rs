// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn labels(actions: PostActions, replies: i64) -> Vec<Vec<&'static str>> {
    PostMenu::new(&Post::default(), None, false, actions, replies)
        .items()
        .into_iter()
        .map(|group| group.into_iter().map(|(_, label)| label).collect())
        .collect()
}

#[test]
fn entries_follow_the_actions_in_the_webapp_order() {
    let all = PostActions {
        reply: true,
        react: true,
        unreact: true,
        emoji_picker: true,
        follow: true,
        following: false,
        mark_unread: true,
        save: true,
        saved: false,
        pin: true,
        pinned: false,
        copy: true,
        edit: true,
        delete: true,
    };
    assert_eq!(
        labels(all, 3),
        [
            vec![
                "Reply",
                "Add reaction",
                "Follow thread",
                "Mark as unread",
                "Save",
                "Pin to channel"
            ],
            vec![
                "Copy link",
                "Copy text",
                "Copy HTML",
                "Copy Markdown",
                "Save as…",
                "Select all"
            ],
            vec!["Edit", "Delete"],
        ]
    );
    let toggled = PostActions {
        following: true,
        saved: true,
        pinned: true,
        ..all
    };
    assert_eq!(
        labels(toggled, 0)[0],
        [
            "Reply",
            "Add reaction",
            "Unfollow message",
            "Mark as unread",
            "Remove from saved",
            "Unpin from channel"
        ]
    );
}

#[test]
fn empty_groups_are_left_out() {
    let archived = PostActions {
        save: true,
        copy: true,
        ..PostActions::default()
    };
    assert_eq!(
        labels(archived, 0),
        [
            vec!["Save"],
            vec![
                "Copy link",
                "Copy text",
                "Copy HTML",
                "Copy Markdown",
                "Save as…",
                "Select all"
            ]
        ]
    );
}

#[test]
fn add_reaction_follows_the_emoji_picker() {
    let no_picker = PostActions {
        reply: true,
        react: true,
        ..PostActions::default()
    };
    assert_eq!(labels(no_picker, 0), [vec!["Reply"]]);
}

#[test]
fn only_the_post_with_the_open_menu_or_picker_shows_its_toolbar() {
    // ReportedIssues.md CHAT-003: hovering other posts moved the open menu
    let (a, b) = (PostId::from("a"), PostId::from("b"));
    // nothing open: the hovered post
    assert!(shows_actions(&a, true, None, None));
    assert!(!shows_actions(&a, false, None, None));
    // a's menu or picker open: a, hovered or not, and never b
    for (menu, picker) in [(Some(&a), None), (None, Some(&a))] {
        assert!(shows_actions(&a, false, menu, picker));
        assert!(!shows_actions(&b, true, menu, picker));
    }
}
