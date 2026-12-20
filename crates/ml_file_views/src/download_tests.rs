// SPDX-License-Identifier: AGPL-3.0-only

use std::io::Write as _;

use super::*;

#[test]
fn taken_names_are_numbered() {
    assert_eq!(candidate("notes.md", 0), "notes.md");
    assert_eq!(candidate("notes.md", 2), "notes (2).md");
    assert_eq!(candidate("Makefile", 1), "Makefile (1)");
    assert_eq!(candidate(".env", 1), ".env (1)");
    assert_eq!(candidate("archive.tar.gz", 1), "archive.tar (1).gz");
}

#[test]
fn saving_never_replaces_a_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("notes.md"), "old").unwrap();
    let source = dir.path().join("source.txt");
    std::fs::write(&source, "new").unwrap();
    let saved = copy_into(dir.path(), "notes.md", &source).unwrap();
    assert_eq!(saved, dir.path().join("notes (1).md"));
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "new");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        "old"
    );
    let again = save_into(dir.path(), "notes.md", |file| file.write_all(b"edited")).unwrap();
    assert_eq!(again, dir.path().join("notes (2).md"));
}

#[test]
fn a_name_with_folders_stays_in_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let saved = save_into(dir.path(), "../../escape.txt", |file| file.write_all(b"x")).unwrap();
    assert_eq!(saved, dir.path().join("escape.txt"));
}

#[test]
fn a_failed_write_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.txt");
    assert!(copy_into(dir.path(), "copy.txt", &missing).is_err());
    assert!(!dir.path().join("copy.txt").exists());
}

#[test]
fn only_an_absolute_folder_is_used() {
    assert_eq!(folder_from_setting(""), None);
    assert_eq!(folder_from_setting("Downloads"), None);
    let dir = tempfile::tempdir().unwrap();
    let new = dir.path().join("made");
    let folder = folder_from_setting(new.to_str().unwrap()).unwrap();
    assert!(folder.is_dir());
}
