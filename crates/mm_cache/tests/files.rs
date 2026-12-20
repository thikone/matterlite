// SPDX-License-Identifier: AGPL-3.0-only

//! Attachments in the cache (MatterLite.md §8.3, §8.6).

use mm_cache::{Cache, DlState, FileCount, FileDownload, FileText, Op, TextState};
use mm_model::{ChannelId, FileInfo, Post};
use serde_json::json;

fn post(id: &str, files: &[(&str, i64)], deleted: &[&str]) -> Post {
    let infos: Vec<_> = files
        .iter()
        .map(|(file, size)| {
            json!({"id": file, "name": format!("{file}.txt"), "size": size,
                                  "extension": "txt", "mime_type": "text/plain"})
        })
        .chain(
            deleted
                .iter()
                .map(|file| json!({"id": file, "name": "old.txt", "delete_at": 9})),
        )
        .collect();
    serde_json::from_value(json!({
        "id": id, "channel_id": "ch", "user_id": "bob", "create_at": id.len() as i64 * 10,
        "message": "files", "file_ids": files.iter().map(|(file, _)| file).collect::<Vec<_>>(),
        "metadata": {"files": infos}
    }))
    .unwrap()
}

fn open() -> (tempfile::TempDir, Cache) {
    let dir = tempfile::tempdir().unwrap();
    let (cache, _) = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    (dir, cache)
}

fn names(cache: &mut Cache) -> Vec<String> {
    cache
        .channel_files(&ChannelId::from("ch"))
        .unwrap()
        .into_iter()
        .map(|file| file.info.name)
        .collect()
}

#[test]
fn a_posts_files_are_recorded_with_its_ids() {
    let (_dir, mut cache) = open();
    cache
        .apply(&[
            Op::PutPost(post("p1", &[("f1", 10), ("f2", 20)], &[])),
            Op::PutPost(post("p22", &[("f3", 5)], &[])),
        ])
        .unwrap();
    // Newest first.
    assert_eq!(names(&mut cache), ["f3.txt", "f1.txt", "f2.txt"]);
    let f1 = cache.file(&"f1".into()).unwrap().unwrap();
    assert_eq!(f1.info.post_id.as_str(), "p1");
    assert_eq!(f1.info.channel_id.as_str(), "ch");
    assert_eq!(f1.info.user_id.as_str(), "bob");
    assert_eq!(f1.info.create_at, 20);
    assert_eq!(f1.info.mime_type, "text/plain");
    assert_eq!(f1.dl_state, DlState::Pending);
    assert!(cache.file_text(&"f1".into()).unwrap().is_none());
}

#[test]
fn files_an_edit_removed_or_a_deletion_took_are_gone() {
    let (_dir, mut cache) = open();
    cache
        .apply(&[
            Op::PutPost(post("p1", &[("f1", 10), ("f2", 20)], &[])),
            Op::PutPost(post("p22", &[("f3", 5)], &[])),
        ])
        .unwrap();
    // The edit leaves f2 out; a deleted file in the metadata is gone too.
    cache
        .apply(&[Op::PutPost(post("p1", &[("f1", 10)], &["f9"]))])
        .unwrap();
    assert_eq!(names(&mut cache), ["f3.txt", "f1.txt"]);
    let f2 = cache.file(&"f2".into()).unwrap().unwrap();
    assert_eq!(f2.dl_state, DlState::Gone);
    assert!(cache.file(&"f9".into()).unwrap().is_none());

    cache.apply(&[Op::DeletePost("p22".into())]).unwrap();
    assert_eq!(names(&mut cache), ["f1.txt"]);
    assert_eq!(
        cache.file(&"f3".into()).unwrap().unwrap().dl_state,
        DlState::Gone
    );
}

#[test]
fn downloads_and_searches_keep_their_states() {
    let (_dir, mut cache) = open();
    cache
        .apply(&[Op::PutPost(post("p1", &[("f1", 10), ("f2", 20)], &[]))])
        .unwrap();
    cache
        .apply(&[
            Op::SetFileDownload(FileDownload {
                id: "f1".into(),
                state: DlState::Done,
                local_path: Some("f1/f1.txt".into()),
                error: None,
                attempts: 1,
                sha256: Some("abc".into()),
            }),
            Op::TouchFile {
                id: "f1".into(),
                at: 77,
            },
            // A file search finds f1 again and an older file of the chat.
            Op::PutFiles(vec![
                FileInfo {
                    id: "f1".into(),
                    post_id: "p1".into(),
                    channel_id: "ch".into(),
                    name: "f1.txt".into(),
                    size: 10,
                    create_at: 20,
                    ..FileInfo::default()
                },
                FileInfo {
                    id: "f0".into(),
                    post_id: "p0".into(),
                    channel_id: "ch".into(),
                    name: "f0.txt".into(),
                    size: 3,
                    create_at: 1,
                    ..FileInfo::default()
                },
            ]),
        ])
        .unwrap();
    let f1 = cache.file(&"f1".into()).unwrap().unwrap();
    assert_eq!(f1.dl_state, DlState::Done);
    assert_eq!(f1.local_path.as_deref(), Some("f1/f1.txt"));
    assert_eq!(f1.sha256.as_deref(), Some("abc"));
    assert_eq!(f1.dl_attempts, 1);
    assert_eq!(f1.last_access, Some(77));
    assert_eq!(names(&mut cache), ["f1.txt", "f2.txt", "f0.txt"]);

    let pending: Vec<_> = cache
        .files_in(&[DlState::Pending], 10)
        .unwrap()
        .into_iter()
        .map(|file| file.info.id.to_string())
        .collect();
    assert_eq!(pending, ["f2", "f0"]);
    let mut counts = cache.file_counts().unwrap();
    counts.sort_by_key(|(state, _)| *state);
    assert_eq!(
        counts,
        [
            (
                DlState::Pending,
                FileCount {
                    files: 2,
                    bytes: 23
                }
            ),
            (
                DlState::Done,
                FileCount {
                    files: 1,
                    bytes: 10
                }
            )
        ]
    );
}

#[test]
fn purging_a_chat_drops_its_files() {
    let (_dir, mut cache) = open();
    cache
        .apply(&[Op::PutPost(post("p1", &[("f1", 10)], &[]))])
        .unwrap();
    cache.apply(&[Op::PurgeChannel("ch".into())]).unwrap();
    assert!(cache.file(&"f1".into()).unwrap().is_none());
}

#[test]
fn eviction_takes_the_least_recently_opened_and_the_sweep_keeps_live_ids() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache.sqlite");
    let (mut cache, _) = Cache::open(&path).unwrap();
    cache
        .apply(&[
            Op::PutPost(post("p1", &[("f1", 10), ("f2", 20), ("f4", 1)], &[])),
            Op::PutPost(post("p22", &[("f3", 5)], &[])),
        ])
        .unwrap();
    let done = |id: &str| {
        Op::SetFileDownload(FileDownload {
            id: id.into(),
            state: DlState::Done,
            local_path: Some(format!("{id}/{id}.txt")),
            error: None,
            attempts: 1,
            sha256: None,
        })
    };
    let extracted = |id: &str| Op::PutFileText {
        text: FileText {
            file_id: id.into(),
            state: TextState::Indexed,
            extractor: "text".into(),
            version: 1,
            text_len: 0,
            truncated: false,
            error: None,
            extracted_at: 1,
        },
        content: String::new(),
    };
    cache
        .apply(&[
            done("f1"),
            done("f2"),
            done("f3"),
            done("f4"),
            // f4 isn't extracted yet: it keeps its bytes.
            extracted("f1"),
            extracted("f2"),
            extracted("f3"),
            // f3 (created at 30) opened at 25 is older than f1 and f2 (created at 20) by use.
            Op::TouchFile {
                id: "f1".into(),
                at: 100,
            },
            Op::TouchFile {
                id: "f3".into(),
                at: 25,
            },
        ])
        .unwrap();
    cache.apply(&[Op::DeletePost("p22".into())]).unwrap();
    drop(cache);
    let mut reader = mm_cache::open_reader(&path).unwrap();
    let order = |with_text| -> Vec<String> {
        mm_cache::files_by_access(&mut mm_cache::open_reader(&path).unwrap(), 10, with_text)
            .unwrap()
            .into_iter()
            .map(|file| file.info.id.to_string())
            .collect()
    };
    assert_eq!(order(true), ["f2", "f1"]);
    // Without text extraction, f4 can go too.
    assert_eq!(order(false), ["f2", "f4", "f1"]);
    let mut live: Vec<_> = mm_cache::live_file_ids(&mut reader)
        .unwrap()
        .into_iter()
        .collect();
    live.sort();
    assert_eq!(live, ["f1", "f2", "f4"]);
}

#[test]
fn storage_usage_counts_each_chats_messages_and_downloaded_files() {
    let (dir, mut cache) = open();
    let mut other = post("p333", &[("f9", 1000)], &[]);
    other.channel_id = "other".into();
    cache
        .apply(&[
            Op::PutPost(post("p1", &[("f1", 10), ("f2", 20)], &[])),
            Op::PutPost(post("p22", &[], &[])),
            Op::PutPost(other),
            Op::SetFileDownload(FileDownload {
                id: "f1".into(),
                state: DlState::Done,
                local_path: Some("f1/f1.txt".into()),
                error: None,
                attempts: 1,
                sha256: None,
            }),
        ])
        .unwrap();
    drop(cache);
    std::fs::create_dir_all(dir.path().join("files/f1")).unwrap();
    std::fs::write(dir.path().join("files/f1/f1.txt"), [0u8; 10]).unwrap();
    std::fs::create_dir_all(dir.path().join("images/avatars")).unwrap();
    std::fs::write(dir.path().join("images/avatars/bob"), [0u8; 7]).unwrap();

    let usage = mm_cache::storage_usage(dir.path()).unwrap();
    assert_eq!(usage.messages, 3);
    assert_eq!(usage.downloaded, 1);
    assert_eq!(usage.downloaded_bytes, 10);
    assert_eq!(usage.files, 10);
    assert_eq!(usage.images, 7);
    assert!(usage.database > 0);
    assert!(usage.total >= usage.database + usage.files + usage.images);
    // `ch` has the downloaded file: first. `other`'s file isn't downloaded.
    let chats: Vec<_> = usage
        .chats
        .iter()
        .map(|chat| {
            (
                chat.channel.as_str(),
                chat.messages,
                chat.files,
                chat.file_bytes,
            )
        })
        .collect();
    assert_eq!(chats, [("ch", 2, 1, 10), ("other", 1, 0, 0)]);
}
