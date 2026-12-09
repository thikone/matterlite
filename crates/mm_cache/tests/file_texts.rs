// SPDX-License-Identifier: AGPL-3.0-only

//! The local content index of attachments (MatterLite.md §8.6): `file_texts` and
//! `file_text_fts`.

use mm_cache::{
    Cache, DlState, FileDownload, FileText, MATCH_END, MATCH_START, Op, TextCoverage, TextState,
};
use mm_model::{ChannelId, Post};
use serde_json::json;

fn post(id: &str, channel: &str, files: &[&str]) -> Post {
    let infos: Vec<_> = files
        .iter()
        .map(|file| json!({"id": file, "name": format!("{file}.txt"), "size": 10}))
        .collect();
    serde_json::from_value(json!({
        "id": id, "channel_id": channel, "user_id": "bob", "create_at": 10,
        "message": "files", "file_ids": files, "metadata": {"files": infos}
    }))
    .unwrap()
}

fn done(id: &str) -> Op {
    Op::SetFileDownload(FileDownload {
        id: id.into(),
        state: DlState::Done,
        local_path: Some(format!("{id}/{id}.txt")),
        error: None,
        attempts: 1,
        sha256: None,
    })
}

fn text(id: &str, state: TextState, version: i32, content: &str) -> Op {
    Op::PutFileText {
        text: FileText {
            file_id: id.into(),
            state,
            extractor: "text".into(),
            version,
            text_len: content.len() as i64,
            truncated: false,
            error: None,
            extracted_at: 5,
        },
        content: content.into(),
    }
}

fn open() -> (tempfile::TempDir, Cache) {
    let dir = tempfile::tempdir().unwrap();
    let (cache, _) = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    (dir, cache)
}

fn ids(files: Vec<mm_cache::StoredFile>) -> Vec<String> {
    files
        .into_iter()
        .map(|file| file.info.id.to_string())
        .collect()
}

#[test]
fn downloaded_files_wait_for_extraction_and_new_versions_redo_them() {
    let (_dir, mut cache) = open();
    cache
        .apply(&[
            Op::PutPost(post("p1", "ch", &["f1", "f2", "f3"])),
            Op::PutPost(post("p2", "other", &["f4"])),
            done("f1"),
            done("f2"),
            done("f4"),
        ])
        .unwrap();
    // Not downloaded (f3) isn't listed; the open chat's files come first.
    let mut first = ids(cache
        .files_to_extract(1, Some(&"other".into()), 10)
        .unwrap());
    assert_eq!(first.remove(0), "f4");
    first.sort();
    assert_eq!(first, ["f1", "f2"]);
    cache
        .apply(&[
            text("f1", TextState::Indexed, 1, "hello"),
            text("f2", TextState::Unsupported, 1, ""),
        ])
        .unwrap();
    assert_eq!(ids(cache.files_to_extract(1, None, 10).unwrap()), ["f4"]);
    // A newer extractor does them again.
    let mut again = ids(cache.files_to_extract(2, None, 10).unwrap());
    again.sort();
    assert_eq!(again, ["f1", "f2", "f4"]);
    let f1 = cache.file_text(&"f1".into()).unwrap().unwrap();
    assert_eq!(f1.state, TextState::Indexed);
    assert_eq!(f1.text_len, 5);
    assert_eq!(f1.version, 1);
}

#[test]
fn names_and_text_are_searchable_and_outlive_eviction() {
    let (_dir, mut cache) = open();
    cache
        .apply(&[
            Op::PutPost(post("p1", "ch", &["f1", "f2"])),
            Op::PutPost(post("p2", "other", &["f3"])),
            done("f1"),
            done("f2"),
            done("f3"),
            text(
                "f1",
                TextState::Indexed,
                1,
                "the quarterly budget is attached",
            ),
            text("f2", TextState::Unsupported, 1, ""),
            text("f3", TextState::Indexed, 1, "budget for the other team"),
        ])
        .unwrap();
    let hits = cache.search_file_texts("budg", None, 10).unwrap();
    assert_eq!(hits.len(), 2);
    let in_chat = cache
        .search_file_texts("budget", Some(&"ch".into()), 10)
        .unwrap();
    assert_eq!(in_chat.len(), 1);
    assert_eq!(in_chat[0].file.as_str(), "f1");
    assert_eq!(in_chat[0].post.as_str(), "p1");
    assert!(
        in_chat[0]
            .snippet
            .contains(&format!("{MATCH_START}budget{MATCH_END}")),
        "{:?}",
        in_chat[0].snippet
    );
    // A file without text still matches by name.
    let by_name = cache.search_file_texts("f2.txt", None, 10).unwrap();
    assert_eq!(by_name.len(), 1);
    assert_eq!(by_name[0].file.as_str(), "f2");

    // Eviction keeps the text.
    cache
        .apply(&[Op::SetFileDownload(FileDownload {
            id: "f1".into(),
            state: DlState::Evicted,
            local_path: None,
            error: None,
            attempts: 1,
            sha256: None,
        })])
        .unwrap();
    assert_eq!(
        cache
            .search_file_texts("quarterly", None, 10)
            .unwrap()
            .len(),
        1
    );
    // A deleted post takes it.
    cache.apply(&[Op::DeletePost("p1".into())]).unwrap();
    assert!(
        cache
            .search_file_texts("quarterly", None, 10)
            .unwrap()
            .is_empty()
    );
    assert!(cache.file_text(&"f1".into()).unwrap().is_none());
    // Text arriving for a gone file is dropped.
    cache
        .apply(&[text("f2", TextState::Indexed, 1, "late words")])
        .unwrap();
    assert!(
        cache
            .search_file_texts("late", None, 10)
            .unwrap()
            .is_empty()
    );
    assert!(cache.file_text(&"f2".into()).unwrap().is_none());
    // Purging a chat takes its text.
    cache.apply(&[Op::PurgeChannel("other".into())]).unwrap();
    assert!(
        cache
            .search_file_texts("budget", None, 10)
            .unwrap()
            .is_empty()
    );
    assert!(cache.file_text(&"f3".into()).unwrap().is_none());
}

#[test]
fn coverage_says_what_a_search_missed() {
    let (_dir, mut cache) = open();
    let skipped = |id: &str, state: DlState| {
        Op::SetFileDownload(FileDownload {
            id: id.into(),
            state,
            local_path: None,
            error: None,
            attempts: 0,
            sha256: None,
        })
    };
    cache
        .apply(&[
            Op::PutPost(post(
                "p1",
                "ch",
                &["a", "b", "c", "d", "e", "f", "g", "h", "i"],
            )),
            Op::PutPost(post("p2", "other", &["z"])),
            done("a"),
            done("b"),
            done("c"),
            done("d"),
            done("e"),
            text("a", TextState::Indexed, 1, "x"),
            text("b", TextState::Unsupported, 1, ""),
            text("c", TextState::TooLarge, 1, ""),
            text("d", TextState::Failed, 1, ""),
            // e: downloaded, waiting. f: pending.
            skipped("g", DlState::SkippedSize),
            skipped("h", DlState::Denied),
            skipped("i", DlState::SkippedPolicy),
        ])
        .unwrap();
    let coverage = cache.text_coverage(Some(&ChannelId::from("ch"))).unwrap();
    assert_eq!(
        coverage,
        TextCoverage {
            indexed: 1,
            waiting: 1,
            not_downloaded: 1,
            over_size: 1,
            not_wanted: 1,
            denied: 1,
            unsupported: 1,
            too_large: 1,
            failed: 1,
        }
    );
    assert_eq!(coverage.total(), 9);
    assert_eq!(cache.text_coverage(None).unwrap().total(), 10);
}

#[test]
fn listed_chats_and_forgotten_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    let (mut cache, _) = Cache::open(&path).unwrap();
    cache
        .apply(&[
            Op::PutPost(post("p1", "ch", &["f1"])),
            done("f1"),
            text("f1", TextState::Indexed, 1, "kept words"),
            Op::SetChatFilesListed {
                channel: "ch".into(),
                at: 7,
            },
            // Again: still listed.
            Op::SetChatFilesListed {
                channel: "ch".into(),
                at: 9,
            },
        ])
        .unwrap();
    assert_eq!(cache.search_file_texts("kept", None, 5).unwrap().len(), 1);
    cache.apply(&[Op::ForgetFile("f1".into())]).unwrap();
    let f1 = cache.file(&"f1".into()).unwrap().unwrap();
    assert_eq!(f1.dl_state, DlState::Evicted);
    assert_eq!(f1.local_path, None);
    assert!(cache.search_file_texts("kept", None, 5).unwrap().is_empty());
    assert!(cache.file_text(&"f1".into()).unwrap().is_none());
    drop(cache);
    let mut reader = mm_cache::open_reader(&path).unwrap();
    let listed = mm_cache::listed_chats(&mut reader).unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed.contains(&ChannelId::from("ch")));
    let explorer = mm_cache::explorer_files(&mut reader).unwrap();
    assert_eq!(explorer.len(), 1);
    assert_eq!(explorer[0].dl_state, DlState::Evicted);
    assert_eq!(explorer[0].text, None);
}

#[test]
fn uploads_show_once_they_are_in_a_post() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    let (mut cache, _) = Cache::open(&path).unwrap();
    // Uploaded from the composer: no post yet, the bytes are the local copy, and the text is
    // indexed at once.
    let upload: mm_model::FileInfo = serde_json::from_value(json!({
        "id": "up", "channel_id": "ch", "user_id": "alice", "name": "snippet.txt", "size": 10,
        "create_at": 20
    }))
    .unwrap();
    cache
        .apply(&[
            Op::PutFiles(vec![upload]),
            done("up"),
            text("up", TextState::Indexed, 1, "wombat notes"),
        ])
        .unwrap();
    let mut reader = mm_cache::open_reader(&path).unwrap();
    assert!(mm_cache::explorer_files(&mut reader).unwrap().is_empty());
    assert!(cache.channel_files(&"ch".into()).unwrap().is_empty());
    assert!(
        cache
            .search_file_texts("wombat", None, 10)
            .unwrap()
            .is_empty()
    );

    assert_eq!(
        mm_cache::text_coverage(&mut reader, None).unwrap().indexed,
        0
    );

    // Sent: the post claims it, and a search finds it under that post.
    cache
        .apply(&[Op::PutPost(post("p9", "ch", &["up"]))])
        .unwrap();
    assert_eq!(mm_cache::explorer_files(&mut reader).unwrap().len(), 1);
    assert_eq!(ids(cache.channel_files(&"ch".into()).unwrap()), ["up"]);
    let hits = cache.search_file_texts("wombat", None, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].post.as_str(), "p9");
    assert_eq!(hits[0].channel.as_str(), "ch");
    assert_eq!(
        mm_cache::text_coverage(&mut reader, None).unwrap().indexed,
        1
    );
}
