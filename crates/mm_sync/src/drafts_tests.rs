// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn key(channel: &str) -> Key {
    (channel.into(), PostId::default())
}

fn local(message: &str, updated_at: i64, dirty: bool) -> Local {
    Local {
        message: message.into(),
        updated_at,
        dirty,
        extra: Extra::default(),
    }
}

fn server(channel: &str, message: &str, update_at: i64) -> Draft {
    Draft {
        channel_id: channel.into(),
        message: message.into(),
        update_at,
        create_at: 1,
        ..Draft::default()
    }
}

#[test]
fn the_newer_of_two_drafts_wins() {
    let mine: HashMap<_, _> = [
        // Typed here offline after the other app's change: sent.
        (key("newer_here"), local("mine", 20, true)),
        // Changed here, but the other app's change is newer: taken.
        (key("newer_there"), local("mine", 10, true)),
        // Synced before, and changed elsewhere since: taken.
        (key("changed_there"), local("old", 5, false)),
        // The same on both sides: nothing.
        (key("same"), local("same", 5, false)),
    ]
    .into();
    let theirs = [
        server("newer_here", "theirs", 15),
        server("newer_there", "theirs", 15),
        server("changed_there", "new", 6),
        server("same", "same", 5),
        server("new_there", "fresh", 7),
    ];
    let steps = reconcile(&mine, &theirs, true);
    assert_eq!(
        steps,
        [
            Step::Take(Box::new(theirs[2].clone())),
            Step::Take(Box::new(theirs[4].clone())),
            Step::Upload(key("newer_here")),
            Step::Take(Box::new(theirs[1].clone())),
        ]
    );
}

#[test]
fn drafts_missing_on_the_server() {
    let mut files_only = local("", 3, true);
    files_only.extra.files = vec![mm_model::FileInfo {
        id: "f".into(),
        ..Default::default()
    }];
    let mine: HashMap<_, _> = [
        // Written offline: sent.
        (key("written_here"), local("new", 1, true)),
        // Synced before: sent or emptied elsewhere, so it goes.
        (key("sent_elsewhere"), local("old", 1, false)),
        // Deleted here, and the server doesn't have it either: forgotten.
        (key("deleted_here"), local("", 2, true)),
        // Files only: the server wouldn't keep it, so it stays here.
        (key("files_only"), files_only),
    ]
    .into();
    assert_eq!(
        reconcile(&mine, &[], true),
        [
            Step::Forget(key("deleted_here")),
            Step::Drop(key("sent_elsewhere")),
            Step::Upload(key("written_here")),
        ]
    );
    // A team didn't answer: a synced draft might be in it, so it stays.
    assert_eq!(
        reconcile(&mine, &[], false),
        [
            Step::Forget(key("deleted_here")),
            Step::Upload(key("written_here")),
        ]
    );
}

#[test]
fn a_deletion_here_newer_than_the_server_draft_is_sent() {
    let mine: HashMap<_, _> = [(key("c"), local("", 9, true))].into();
    assert_eq!(
        reconcile(&mine, &[server("c", "theirs", 8)], true),
        [Step::SendDelete(key("c"))]
    );
}

#[test]
fn a_dm_draft_listed_by_every_team_counts_once() {
    let theirs = [server("dm", "older", 1), server("dm", "newer", 2)];
    assert_eq!(
        reconcile(&HashMap::new(), &theirs, true),
        [Step::Take(Box::new(theirs[1].clone()))]
    );
}

#[test]
fn a_server_draft_keeps_its_files_and_fields_both_ways() {
    let mut draft = server("c", "with a file", 4);
    draft.file_ids = vec!["f1".into()];
    draft.kind = "custom".into();
    draft.priority = Some(serde_json::json!({"priority": "urgent"}));
    draft.metadata = Some(mm_model::PostMetadata {
        files: vec![mm_model::FileInfo {
            id: "f1".into(),
            name: "a.txt".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    let mine = Local::from_server(&draft);
    assert!(mine.matches(&draft));
    assert_eq!(mine.extra.files[0].name, "a.txt");
    let extra = Extra::parse(&mine.extra.to_json());
    assert_eq!(extra, mine.extra, "kept in the cache as it came");
    let sent = mine.to_server(&key("c"));
    assert_eq!(sent.file_ids, draft.file_ids);
    assert_eq!(sent.kind, "custom");
    assert_eq!(sent.priority, draft.priority);
    assert_eq!(sent.create_at, 1);
    // A draft made here gets its time as its creation.
    assert_eq!(local("x", 7, true).to_server(&key("c")).create_at, 7);
    assert_eq!(Extra::default().to_json(), "", "nothing kept for nothing");
}

#[test]
fn whitespace_kept_by_an_older_version_is_no_draft() {
    let loaded = load(vec![mm_cache::Draft {
        channel: "c".into(),
        root: PostId::default(),
        message: "  ".into(),
        updated_at: 1,
        dirty: true,
        extra: String::new(),
    }]);
    assert!(loaded[&key("c")].is_empty());
    assert_eq!(reconcile(&loaded, &[], true), [Step::Forget(key("c"))]);
}
