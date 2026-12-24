// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn info(id: &str, size: i64) -> Box<FileInfo> {
    Box::new(FileInfo {
        id: id.into(),
        size,
        ..FileInfo::default()
    })
}

#[test]
fn uploads_are_kept_per_chat_and_thread() {
    let mut attachments = Attachments::default();
    let (chat, other) = (ChannelId::from("a"), ChannelId::from("b"));
    let root = PostId::default();
    let first = attachments.add(&chat, &root, "me", "a.txt".into(), 10);
    attachments.add(&other, &root, "me", "b.txt".into(), 5);
    attachments.add(&chat, &"r1".into(), "me", "c.txt".into(), 5);
    assert_eq!(first, "me:1");
    assert_eq!(attachments.list(&chat, &root).len(), 1);
    assert_eq!(attachments.list(&other, &root)[0].name, "b.txt");
    assert_eq!(attachments.list(&chat, &"r1".into())[0].name, "c.txt");
}

#[test]
fn a_post_waits_for_its_uploads() {
    let mut attachments = Attachments::default();
    let (chat, root) = (ChannelId::from("a"), PostId::default());
    // No files: nothing to wait for.
    assert_eq!(attachments.ready(&chat, &root), Ok(Vec::new()));
    let a = attachments.add(&chat, &root, "me", "a.txt".into(), 10);
    let b = attachments.add(&chat, &root, "me", "b.txt".into(), 20);
    assert!(attachments.update(&a, Upload::Uploading { done: 5, total: 10 }));
    assert_eq!(attachments.list(&chat, &root)[0].detail(), "50%");
    assert_eq!(attachments.ready(&chat, &root), Err(NotReady::Uploading));
    attachments.update(&a, Upload::Done(info("f1", 10)));
    // Late progress doesn't undo it.
    attachments.update(&a, Upload::Uploading { done: 9, total: 10 });
    attachments.update(&b, Upload::Failed("too large".into()));
    assert_eq!(attachments.ready(&chat, &root), Err(NotReady::Failed));
    assert!(!attachments.remove(&b));
    let ready = attachments.ready(&chat, &root).unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].id.as_str(), "f1");
    assert_eq!(attachments.list(&chat, &root)[0].detail(), "10 B");
    attachments.clear(&chat, &root);
    assert!(attachments.list(&chat, &root).is_empty());
    // An update for a removed upload is ignored.
    assert!(!attachments.update(&b, Upload::Done(info("f2", 1))));
}

#[test]
fn removing_an_upload_in_progress_cancels_it() {
    let mut attachments = Attachments::default();
    let (chat, root) = (ChannelId::from("a"), PostId::default());
    let a = attachments.add(&chat, &root, "me", "a.txt".into(), 10);
    assert!(attachments.remove(&a));
}

#[test]
fn ten_files_at_most() {
    let mut attachments = Attachments::default();
    let (chat, root) = (ChannelId::from("a"), PostId::default());
    for n in 0..8 {
        attachments.add(&chat, &root, "me", format!("{n}.txt"), 1);
    }
    assert!(attachments.check_room(&chat, &root, 2).is_ok());
    assert!(attachments.check_room(&chat, &root, 3).is_err());
}

#[test]
fn pasted_images_get_names() {
    assert_eq!(
        pasted_image_name(Some("shot.png"), "image/png", 1),
        "shot.png"
    );
    assert_eq!(pasted_image_name(None, "image/jpeg", 2), "image-2.jpg");
    assert_eq!(
        pasted_image_name(Some(" "), "image/x-unknown", 3),
        "image-3.png"
    );
}

#[test]
fn a_drafts_files_come_back_as_uploaded() {
    let mut attachments = Attachments::default();
    let (chat, root) = (ChannelId::from("a"), PostId::default());
    let mut file = *info("f1", 2048);
    file.name = "notes.txt".into();
    attachments.restore(&chat, &root, "me", std::slice::from_ref(&file));
    let list = attachments.list(&chat, &root);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "notes.txt");
    assert_eq!(list[0].detail(), crate::file_cards::human_size(2048));
    assert_eq!(attachments.ready(&chat, &root), Ok(vec![file.clone()]));
    assert_eq!(
        attachments.target_of(&list[0].client_id),
        Some((chat.clone(), root.clone()))
    );
    // Restoring again doesn't add them twice.
    attachments.restore(&chat, &root, "me", std::slice::from_ref(&file));
    assert_eq!(attachments.list(&chat, &root).len(), 1);
    // Uploads still running aren't part of the draft.
    attachments.add(&chat, &root, "me", "b.txt".into(), 5);
    assert_eq!(attachments.uploaded(&chat, &root), [file]);
    assert_eq!(attachments.target_of("nope"), None);
}

#[test]
fn new_text_files_get_names_no_other_file_of_the_message_has() {
    // ReportedIssues.md COMP-005
    let taken = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(unique_name("snippet.txt", &[]), "snippet.txt");
    assert_eq!(
        unique_name("snippet.txt", &taken(&["snippet.txt"])),
        "snippet-2.txt"
    );
    assert_eq!(
        unique_name("snippet.txt", &taken(&["Snippet.TXT", "snippet-2.txt"])),
        "snippet-3.txt"
    );
    // a gap is used again
    assert_eq!(
        unique_name("snippet.txt", &taken(&["snippet.txt", "snippet-3.txt"])),
        "snippet-2.txt"
    );
    assert_eq!(unique_name("notes", &taken(&["notes"])), "notes-2");
    assert_eq!(unique_name(".env", &taken(&[".env"])), ".env-2");
    assert!(is_taken("NOTES.md", &taken(&["notes.md"])));
    assert!(!is_taken("notes.md", &taken(&["notes.txt"])));
}
