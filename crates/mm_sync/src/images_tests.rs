// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn a_new_picture_replaces_the_old_ones() {
    let dir = tempfile::tempdir().unwrap();
    let old = ImageKey::Avatar {
        user: UserId::new("u1"),
        updated: 1,
    };
    let new = ImageKey::Avatar {
        user: UserId::new("u1"),
        updated: 2,
    };
    let other = ImageKey::Avatar {
        user: UserId::new("u2"),
        updated: 1,
    };
    save(dir.path(), &old, b"old").unwrap();
    save(dir.path(), &other, b"other").unwrap();
    save(dir.path(), &new, b"new").unwrap();
    assert!(!old.path(dir.path()).exists());
    assert_eq!(std::fs::read(new.path(dir.path())).unwrap(), b"new");
    assert!(other.path(dir.path()).exists());

    let emoji = ImageKey::Emoji(EmojiId::new("e1"));
    save(dir.path(), &emoji, b"gif").unwrap();
    assert!(emoji.path(dir.path()).ends_with("images/emoji/e1"));
}

#[test]
fn web_images_are_named_by_their_address_hash() {
    let dir = Path::new("acct");
    let a = ImageKey::Web("https://a.example/1.png".into()).path(dir);
    let b = ImageKey::Web("https://a.example/2.png".into()).path(dir);
    assert_ne!(a, b);
    assert_eq!(a.parent().unwrap(), dir.join("images").join("web"));
    assert_eq!(a.file_name().unwrap().len(), 32);
}

#[test]
fn only_raster_images_of_a_sane_size_are_kept() {
    assert!(check_web_response(Some("image/png"), Some(10)).is_ok());
    assert!(check_web_response(Some("IMAGE/JPEG; charset=x"), None).is_ok());
    assert!(check_web_response(Some("image/svg+xml"), None).is_err());
    assert!(check_web_response(Some("text/html"), None).is_err());
    assert!(check_web_response(None, None).is_err());
    assert!(check_web_response(Some("image/png"), Some(WEB_IMAGE_MAX as u64 + 1)).is_err());
}
