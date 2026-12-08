// SPDX-License-Identifier: AGPL-3.0-only

//! The worker process: results come back from it, and a crash or a hang costs only the file.

use std::ffi::OsString;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ml_extract::{Status, Worker};

fn worker(args: &[&str], timeout: Duration) -> Worker {
    Worker {
        program: PathBuf::from(env!("CARGO_BIN_EXE_ml-extract")),
        args: args.iter().map(OsString::from).collect(),
        timeout,
    }
}

fn docx(dir: &Path) -> PathBuf {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer
        .write_all(br#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>From the worker</w:t></w:r></w:p></w:body></w:document>"#)
        .unwrap();
    let path = dir.join("report.docx");
    std::fs::write(&path, writer.finish().unwrap().into_inner()).unwrap();
    path
}

/// Only the input is left: the result file is removed.
fn assert_clean(dir: &Path) {
    let left: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name != "report.docx")
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn the_worker_returns_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = docx(dir.path());
    let extracted = ml_extract::worker::run_worker(
        &worker(&[], Duration::from_secs(60)),
        &path,
        "Report (final).docx",
        dir.path(),
    )
    .await;
    assert_eq!(extracted.status, Status::Indexed, "{:?}", extracted.error);
    assert_eq!(extracted.extractor, "docx");
    assert_eq!(extracted.text, "From the worker\n");
    assert_clean(dir.path());
}

#[tokio::test]
async fn a_crash_fails_only_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = docx(dir.path());
    let extracted = ml_extract::worker::run_worker(
        &worker(&["--test-crash"], Duration::from_secs(60)),
        &path,
        "report.docx",
        dir.path(),
    )
    .await;
    assert_eq!(extracted.status, Status::Failed);
    assert!(
        extracted
            .error
            .as_deref()
            .unwrap()
            .starts_with("The extractor stopped"),
        "{:?}",
        extracted.error
    );
    assert_clean(dir.path());
}

#[tokio::test]
async fn a_hang_is_killed_after_the_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let path = docx(dir.path());
    let started = std::time::Instant::now();
    let extracted = ml_extract::worker::run_worker(
        &worker(&["--test-hang"], Duration::from_secs(1)),
        &path,
        "report.docx",
        dir.path(),
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(20));
    assert_eq!(extracted.status, Status::Failed);
    assert_eq!(extracted.error.as_deref(), Some("Took longer than 1 s"));
    assert_clean(dir.path());
}

#[tokio::test]
async fn without_a_worker_text_is_read_here() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, "local words").unwrap();
    let extracted = ml_extract::extract(path, "notes.txt".into(), dir.path()).await;
    assert_eq!(extracted.status, Status::Indexed);
    assert_eq!(extracted.text, "local words");
    let image = ml_extract::extract(dir.path().join("x.png"), "x.png".into(), dir.path()).await;
    assert_eq!(image.status, Status::Unsupported);
}
