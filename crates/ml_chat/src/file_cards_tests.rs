// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::hash_map::DefaultHasher;

use super::*;

fn file(name: &str, mime: &str) -> FileInfo {
    FileInfo {
        id: "f".into(),
        name: name.into(),
        extension: name.rsplit_once('.').map_or("", |(_, e)| e).into(),
        mime_type: mime.into(),
        ..FileInfo::default()
    }
}

#[test]
fn files_are_sorted_by_kind() {
    assert_eq!(kind_of(&file("a.png", "image/png")), FileKind::Image);
    assert_eq!(kind_of(&file("a.svg", "image/svg+xml")), FileKind::Text);
    assert_eq!(kind_of(&file("main.RS", "")), FileKind::Text);
    assert_eq!(kind_of(&file("notes", "text/plain")), FileKind::Text);
    assert_eq!(kind_of(&file("q3.xlsx", "")), FileKind::Document);
    assert_eq!(kind_of(&file("logs.tar.gz", "")), FileKind::Archive);
    assert_eq!(kind_of(&file("call.mp4", "video/mp4")), FileKind::Media);
    assert_eq!(kind_of(&file("blob", "")), FileKind::Other);
}

#[test]
fn executables_need_a_confirmation() {
    assert!(is_executable("setup.EXE"));
    assert!(is_executable("deploy.sh"));
    assert!(is_executable("tool.app"));
    assert!(!is_executable("report.pdf"));
    assert!(!is_executable("exe"));
}

#[test]
fn sizes_read_like_the_webapps() {
    assert_eq!(human_size(812), "812 B");
    assert_eq!(human_size(2150), "2.1 KB");
    assert_eq!(human_size(35 << 20), "35 MB");
    assert_eq!(human_size(1288490188), "1.2 GB");
}

#[test]
fn images_keep_their_aspect_within_the_maximum() {
    let mut info = file("a.png", "image/png");
    info.width = 1920;
    info.height = 1080;
    assert_eq!(image_size(&info), (360., 203.));
    info.width = 100;
    info.height = 400;
    assert_eq!(image_size(&info), (60., 240.));
    info.width = 50;
    info.height = 40;
    assert_eq!(image_size(&info), (50., 40.));
    info.width = 0;
    assert_eq!(image_size(&info), (160., 160.));
}

#[test]
fn the_mini_preview_is_base64() {
    assert_eq!(decode_mini("/9j/"), Some(vec![0xff, 0xd8, 0xff]));
    assert_eq!(decode_mini("not base64!"), None);
    assert_eq!(decode_mini(""), None);
}

#[test]
fn progress_redraws_by_the_percent() {
    let hash = |done| {
        let card = FileCard {
            info: file("a.zip", ""),
            kind: FileKind::Archive,
            image: CardImage::None,
            transfer: Some(Transfer::Downloading {
                done,
                total: Some(1000),
            }),
        };
        let mut hasher = DefaultHasher::new();
        card.hash(&mut hasher);
        hasher.finish()
    };
    assert_eq!(hash(500), hash(509));
    assert_ne!(hash(500), hash(510));
}
