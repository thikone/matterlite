// SPDX-License-Identifier: AGPL-3.0-only

use mm_cache::StoredFile;
use mm_model::ChannelId;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn info(id: &str, channel: &str, size: i64, mime: &str) -> FileInfo {
    FileInfo {
        id: id.into(),
        channel_id: channel.into(),
        name: format!("{id}.bin"),
        size,
        mime_type: mime.into(),
        ..FileInfo::default()
    }
}

fn stored(info: FileInfo, state: DlState, attempts: u32) -> StoredFile {
    StoredFile {
        info,
        local_path: None,
        dl_state: state,
        dl_error: None,
        dl_attempts: attempts,
        sha256: None,
        last_access: None,
    }
}

fn abort_handle() -> tokio::task::AbortHandle {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async { tokio::spawn(async {}).abort_handle() })
}

#[test]
fn names_are_safe_on_every_os() {
    assert_eq!(sanitize("report.pdf"), "report.pdf");
    assert_eq!(sanitize("../../etc/passwd"), "_.._etc_passwd");
    assert_eq!(sanitize("a:b*c?.txt"), "a_b_c_.txt");
    assert_eq!(sanitize(".thumb.jpg"), "thumb.jpg");
    assert_eq!(sanitize("name. . "), "name");
    assert_eq!(sanitize("CON.txt"), "_CON.txt");
    assert_eq!(sanitize("com7"), "_com7");
    assert_eq!(sanitize("console.log"), "console.log");
    assert_eq!(sanitize("..."), "file");
    let long = format!("{}.tar.gz", "ä".repeat(100));
    let short = sanitize(&long);
    assert!(short.len() <= 120 && short.ends_with(".gz"), "{short}");
}

#[test]
fn background_downloads_follow_the_settings() {
    let settings = FileSettings::default();
    assert_eq!(skip(&info("a", "c", 10, "text/plain"), &settings), None);
    assert_eq!(
        skip(&info("a", "c", 200 << 20, "text/plain"), &settings),
        Some(DlState::SkippedSize)
    );
    let images = FileSettings {
        auto: AutoDownload::Images,
        ..settings
    };
    assert_eq!(
        skip(&info("a", "c", 10, "text/plain"), &images),
        Some(DlState::SkippedPolicy)
    );
    assert_eq!(skip(&info("a", "c", 10, "image/png"), &images), None);
    let off = FileSettings {
        auto: AutoDownload::Off,
        ..settings
    };
    assert_eq!(
        skip(&info("a", "c", 10, "image/png"), &off),
        Some(DlState::SkippedPolicy)
    );
}

#[test]
fn the_ui_comes_first_then_new_posts_then_the_open_chat() {
    let mut queue = Queue::default();
    queue.refill(
        vec![
            stored(info("old1", "other", 1, ""), DlState::Pending, 0),
            stored(info("open1", "open", 1, ""), DlState::Pending, 0),
            // Failed too often, or not yet due.
            stored(info("bad", "open", 1, ""), DlState::Failed, ATTEMPTS),
        ],
        Some(&ChannelId::from("open")),
        0,
    );
    queue.push_new([info("new1", "x", 1, ""), info("new2", "x", 1, "")]);
    queue.want(info("asked", "x", 1, ""), Kind::Full);
    // Already queued: not twice.
    queue.push_new([info("open1", "open", 1, "")]);
    let order: Vec<_> = std::iter::from_fn(|| queue.next(true))
        .map(|task| (task.info.id.to_string(), task.interactive))
        .collect();
    assert_eq!(
        order,
        [
            ("asked".to_owned(), true),
            ("new1".to_owned(), false),
            ("new2".to_owned(), false),
            ("open1".to_owned(), false),
            ("old1".to_owned(), false),
        ]
    );
}

#[test]
fn paused_background_still_serves_the_ui() {
    let mut queue = Queue::default();
    queue.push_new([info("new1", "x", 1, "")]);
    queue.want(info("asked", "x", 1, ""), Kind::Thumbnails);
    // Asking for the whole file upgrades the queued task.
    queue.want(info("asked", "x", 1, ""), Kind::Full);
    let task = queue.next(false).unwrap();
    assert_eq!((task.info.id.as_str(), task.kind), ("asked", Kind::Full));
    assert!(queue.next(false).is_none());
    assert_eq!(queue.queued(), 1);
}

#[test]
fn failures_back_off_and_finished_files_are_not_requeued() {
    let mut queue = Queue::default();
    let file = info("f", "c", 1, "");
    queue.push_new([file.clone()]);
    let task = queue.next(true).unwrap();
    queue.start(&task, abort_handle());
    assert!(queue.is_running(&file.id));
    let failed = |attempts| Finished {
        info: file.clone(),
        kind: Kind::Full,
        interactive: false,
        thumbnails: false,
        download: Some(FileDownload {
            id: file.id.clone(),
            state: DlState::Failed,
            local_path: None,
            error: Some("boom".into()),
            attempts,
            sha256: None,
        }),
        ready: None,
        error: Some("boom".into()),
    };
    queue.finish(&failed(2), 1_000);
    // Two failures: two minutes.
    let pending = vec![stored(file.clone(), DlState::Failed, 2)];
    queue.refill(pending.clone(), None, 1_000 + 119_000);
    assert!(queue.background_is_empty());
    queue.refill(pending, None, 1_000 + 120_000);
    let task = queue.next(true).unwrap();
    assert_eq!(task.attempts, 2);
    queue.start(&task, abort_handle());
    let mut done = failed(2);
    done.download.as_mut().unwrap().state = DlState::Done;
    queue.finish(&done, 2_000_000);
    // The cache may still say pending for a moment.
    queue.refill(vec![stored(file, DlState::Pending, 2)], None, 2_000_000);
    assert!(queue.background_is_empty());
}

#[test]
fn files_skipped_this_session_can_be_queued_again() {
    let mut queue = Queue::default();
    let file = info("big", "c", 500 << 20, "");
    queue.push_new([file.clone()]);
    let task = queue.next(true).unwrap();
    queue.start(&task, abort_handle());
    queue.finish(
        &Finished {
            info: file.clone(),
            kind: Kind::Full,
            interactive: false,
            thumbnails: false,
            download: Some(FileDownload {
                id: file.id.clone(),
                state: DlState::SkippedSize,
                local_path: None,
                error: None,
                attempts: 0,
                sha256: None,
            }),
            ready: None,
            error: None,
        },
        1_000,
    );
    queue.push_new([file.clone()]);
    assert!(queue.next(true).is_none());
    // A larger size limit: queued again, once.
    queue.requeue(vec![file.clone(), file.clone()]);
    assert_eq!(queue.next(true).unwrap().info.id, file.id);
    assert!(queue.next(true).is_none());
}

#[test]
fn eviction_takes_the_least_recently_opened_down_to_ninety_percent() {
    let candidates: Vec<_> = [("a", 40), ("b", 30), ("c", 20), ("d", 10)]
        .into_iter()
        .map(|(id, size)| stored(info(id, "c", size, ""), DlState::Done, 0))
        .collect();
    assert!(to_evict(100, 100, &candidates, &HashSet::new()).is_empty());
    // 130 of 100: down to 90, skipping the open file "a".
    let keep = HashSet::from([FileId::from("a")]);
    assert_eq!(
        to_evict(130, 100, &candidates, &keep),
        ["b", "c"].map(FileId::from)
    );
}

#[test]
fn the_sweep_deletes_folders_of_files_that_are_gone() {
    let dir = tempfile::tempdir().unwrap();
    for id in ["live", "gone"] {
        std::fs::create_dir_all(files_dir(dir.path()).join(id)).unwrap();
        std::fs::write(files_dir(dir.path()).join(id).join("x.part"), b"1").unwrap();
    }
    let live = HashSet::from(["live".to_owned()]);
    assert_eq!(sweep(dir.path(), &live), 1);
    assert!(files_dir(dir.path()).join("live").join("x.part").is_file());
    assert!(!files_dir(dir.path()).join("gone").exists());
}

async fn server() -> (MockServer, Client) {
    let mock = MockServer::start().await;
    let client = Client::new(
        mm_api::ServerUrl::parse(&mock.uri()).unwrap(),
        mm_api::ClientOptions::default(),
    )
    .unwrap();
    (mock, client)
}

fn task(info: FileInfo, kind: Kind, interactive: bool) -> Task {
    Task {
        info,
        kind,
        interactive,
        attempts: 0,
    }
}

async fn run_task(
    client: &Client,
    dir: &Path,
    settings: FileSettings,
    task: Task,
) -> (Finished, Vec<u64>) {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let interactive = Arc::new(AtomicBool::new(task.interactive));
    let finished = run(
        client.clone(),
        Limiter::new(crate::Rate::FAST),
        dir.to_owned(),
        settings,
        task,
        interactive,
        Box::new(move |done, _| sink.lock().unwrap().push(done)),
    )
    .await;
    let seen = seen.lock().unwrap().clone();
    (finished, seen)
}

#[tokio::test]
async fn an_image_brings_its_thumbnails_and_then_itself() {
    let (mock, client) = server().await;
    for (route, body) in [
        ("/api/v4/files/img/thumbnail", "thumb"),
        ("/api/v4/files/img/preview", "preview"),
        ("/api/v4/files/img", "the image"),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.as_bytes().to_vec()))
            .expect(1)
            .mount(&mock)
            .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut image = info("img", "c", 9, "image/png");
    image.name = "photo.png".into();
    image.has_preview_image = true;
    let (finished, progress) = run_task(
        &client,
        dir.path(),
        FileSettings::default(),
        task(image.clone(), Kind::Full, true),
    )
    .await;
    assert!(finished.thumbnails);
    let download = finished.download.unwrap();
    assert_eq!(download.state, DlState::Done);
    assert_eq!(download.local_path.as_deref(), Some("img/photo.png"));
    assert_eq!(download.sha256.as_deref().map(str::len), Some(64));
    let path = finished.ready.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"the image");
    assert_eq!(
        std::fs::read(thumbnail_path(dir.path(), &image.id)).unwrap(),
        b"thumb"
    );
    assert_eq!(progress.last(), Some(&9));
    // On disk: nothing is fetched again (each route expects one request).
    let (again, _) = run_task(
        &client,
        dir.path(),
        FileSettings::default(),
        task(image, Kind::Full, false),
    )
    .await;
    assert!(!again.thumbnails);
    assert_eq!(again.ready, Some(path));
}

#[tokio::test]
async fn background_skips_what_the_user_may_still_open() {
    let (mock, client) = server().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/files/big"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"0123456789".to_vec()))
        .expect(1)
        .mount(&mock)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let settings = FileSettings {
        size_limit: Some(5),
        ..FileSettings::default()
    };
    let big = info("big", "c", 10, "application/zip");
    let (skipped, _) = run_task(
        &client,
        dir.path(),
        settings,
        task(big.clone(), Kind::Full, false),
    )
    .await;
    assert_eq!(skipped.download.unwrap().state, DlState::SkippedSize);
    assert!(skipped.ready.is_none());
    // Opened: downloaded anyway, without progress reports in the background.
    let (opened, progress) =
        run_task(&client, dir.path(), settings, task(big, Kind::Full, true)).await;
    assert_eq!(opened.download.unwrap().state, DlState::Done);
    assert!(!progress.is_empty());
}

#[tokio::test]
async fn denied_gone_and_failed_downloads_are_told_apart() {
    let (mock, client) = server().await;
    for (id, status) in [("denied", 403), ("gone", 410), ("broken", 500)] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v4/files/{id}")))
            .respond_with(ResponseTemplate::new(status))
            .mount(&mock)
            .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut states = Vec::new();
    for id in ["denied", "gone", "broken"] {
        let mut task = task(info(id, "c", 1, ""), Kind::Full, false);
        task.attempts = 1;
        let (finished, _) = run_task(&client, dir.path(), FileSettings::default(), task).await;
        let download = finished.download.unwrap();
        states.push((download.state, download.attempts));
        assert!(finished.error.is_some());
    }
    assert_eq!(
        states,
        [
            (DlState::Denied, 1),
            (DlState::Gone, 1),
            (DlState::Failed, 2)
        ]
    );
}
