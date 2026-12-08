// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn stored(id: &str) -> StoredFile {
    StoredFile {
        info: FileInfo {
            id: id.into(),
            ..FileInfo::default()
        },
        local_path: Some(format!("{id}/{id}.txt")),
        dl_state: mm_cache::DlState::Done,
        dl_error: None,
        dl_attempts: 1,
        sha256: None,
        last_access: None,
    }
}

fn abort_handle() -> tokio::task::AbortHandle {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async { tokio::spawn(async {}).abort_handle() })
}

#[test]
fn new_files_go_first_and_finished_ones_are_not_taken_again() {
    let mut texts = Texts::default();
    assert!(texts.wants_refill(0));
    texts.refill(vec![stored("old1"), stored("old2")], 0);
    texts.push(FileInfo {
        id: "new".into(),
        ..FileInfo::default()
    });
    let first = texts.next().unwrap();
    assert_eq!(first.id.as_str(), "new");
    texts.start(first.id.clone(), abort_handle());
    let second = texts.next().unwrap();
    texts.start(second.id.clone(), abort_handle());
    // Two at a time.
    assert!(texts.next().is_none());
    assert_eq!(texts.queued(), 3);
    texts.finish(&"new".into());
    // The write may not be committed: a refill that still lists it leaves it out.
    texts.refill(vec![stored("new"), stored("old1"), stored("old2")], 0);
    assert_eq!(texts.queued(), 2);
    assert_eq!(texts.next().unwrap().id.as_str(), "old2");
    // The backlog is looked at again a minute later.
    assert!(!texts.wants_refill(REFILL_EVERY - 1));
    assert!(texts.wants_refill(REFILL_EVERY));
}

#[test]
fn a_full_page_means_more_is_waiting() {
    let mut texts = Texts::default();
    texts.refill((0..REFILL).map(|n| stored(&n.to_string())).collect(), 5);
    while texts.next().is_some() {
        let _ = texts.queued();
        texts.running.clear();
    }
    assert!(texts.wants_refill(6));
}

#[test]
fn results_become_cache_writes() {
    let extracted = ml_extract::Extracted {
        status: ml_extract::Status::Indexed,
        extractor: "pdf".into(),
        truncated: true,
        error: None,
        text: "words".into(),
    };
    let Op::PutFileText { text, content } = record("f1".into(), extracted, 9) else {
        panic!("not a text write");
    };
    assert_eq!(text.state, TextState::Indexed);
    assert_eq!(text.extractor, "pdf");
    assert_eq!(text.version, ml_extract::VERSION);
    assert_eq!(text.text_len, 5);
    assert!(text.truncated);
    assert_eq!(text.extracted_at, 9);
    assert_eq!(content, "words");
}

#[test]
fn stale_result_files_are_swept() {
    let dir = tempfile::tempdir().unwrap();
    let mine = dir
        .path()
        .join(format!("extract-{}-3.tmp", std::process::id()));
    let stale = dir.path().join("extract-1-3.tmp");
    let other = dir.path().join("cache.sqlite");
    for path in [&mine, &stale, &other] {
        std::fs::write(path, "x").unwrap();
    }
    sweep_results(dir.path());
    assert!(mine.exists());
    assert!(!stale.exists());
    assert!(other.exists());
}
