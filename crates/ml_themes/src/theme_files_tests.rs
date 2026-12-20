// SPDX-License-Identifier: AGPL-3.0-only

use pathfinder_color::ColorU;
use warp_core::ui::theme::chat::ChatColorOverrides;

use super::*;
use crate::custom_themes::load_custom_themes;
use crate::default_themes::koi;

#[test]
fn file_stems_follow_the_name() {
    assert_eq!(file_stem_for("My Theme"), "my_theme");
    assert_eq!(file_stem_for("Koi 2"), "koi_2");
    assert_eq!(
        file_stem_for("Mattermost account: Denim"),
        "mattermost_account_denim"
    );
    assert_eq!(file_stem_for("  ** "), "theme");
    // Read back from a file without `name:`, the stem gives the name again.
    assert_eq!(
        crate::custom_themes::file_name_to_theme_name(&format!(
            "{}.yaml",
            file_stem_for("Night Owl")
        )),
        "Night Owl"
    );
}

#[test]
fn names_and_paths_are_unique() {
    let taken = vec!["Koi".to_owned(), "koi 2".to_owned()];
    assert_eq!(unique_name("Koi", &taken), "Koi 3");
    assert_eq!(unique_name("Leafy", &taken), "Leafy");
    assert_eq!(unique_name("  ", &taken), "My theme");

    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        unique_path(dir.path(), "a", "yaml"),
        dir.path().join("a.yaml")
    );
    fs::write(dir.path().join("a.yaml"), "").unwrap();
    assert_eq!(
        unique_path(dir.path(), "a", "yaml"),
        dir.path().join("a_2.yaml")
    );
}

#[test]
fn a_saved_theme_loads_back_with_its_chat_colours() {
    let dir = tempfile::tempdir().unwrap();
    let mut theme = crate::mattermost::builtin("onyx");
    theme.set_name("Night".to_owned());
    let mut chat = theme.chat_overrides().cloned().unwrap_or_default();
    chat.set("link", Some(ColorU::new(1, 2, 3, 255)));
    let theme = theme.with_chat(chat);
    let path = save_new_theme(&theme, dir.path(), |_| None).unwrap();
    assert_eq!(path, dir.path().join("night.yaml"));

    let loaded = load_custom_themes(dir.path());
    assert_eq!(loaded.len(), 1);
    let (kind, loaded) = &loaded[0];
    assert_eq!(kind.to_string(), "Night");
    assert_eq!(loaded.background(), theme.background());
    assert_eq!(loaded.accent(), theme.accent());
    assert_eq!(loaded.chat(), theme.chat());
    assert_eq!(loaded.chat().link, ColorU::new(1, 2, 3, 255));

    // A second save doesn't overwrite the first.
    let again = save_new_theme(&theme, dir.path(), |_| None).unwrap();
    assert_eq!(again, dir.path().join("night_2.yaml"));
}

#[test]
fn a_bundled_image_is_copied_next_to_the_theme() {
    let dir = tempfile::tempdir().unwrap();
    let path = save_new_theme(&koi(), dir.path(), |asset| {
        assert_eq!(asset, "async/jpg/koi_bg.jpg");
        Some(vec![1, 2, 3])
    })
    .unwrap();
    assert_eq!(fs::read(dir.path().join("koi.jpg")).unwrap(), vec![1, 2, 3]);
    let yaml = fs::read_to_string(&path).unwrap();
    assert!(yaml.contains("path: koi.jpg"), "{yaml}");

    // Without the bytes the copy has no image, rather than failing.
    let other = tempfile::tempdir().unwrap();
    let path = save_new_theme(&koi(), other.path(), |_| None).unwrap();
    assert!(
        !fs::read_to_string(path)
            .unwrap()
            .contains("background_image")
    );
}

#[test]
fn deleting_removes_the_image_in_the_themes_directory_only() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let image = outside.path().join("mine.png");
    fs::write(&image, [0u8]).unwrap();
    let copied = copy_image(&image, dir.path(), "sunset").unwrap();
    assert_eq!(copied, dir.path().join("sunset.png"));

    let mut theme = crate::mattermost::builtin("denim").with_chat(ChatColorOverrides::default());
    theme.set_name("Sunset".to_owned());
    theme.set_background_image(Some(Image {
        source: AssetSource::LocalFile {
            path: copied.to_string_lossy().into_owned(),
            content_version: None,
        },
        opacity: 30,
    }));
    let path = dir.path().join("sunset.yaml");
    write_theme(&theme, &path, dir.path()).unwrap();
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("path: sunset.png")
    );
    delete_theme_files(&path, dir.path()).unwrap();
    assert!(!path.exists());
    assert!(!copied.exists());

    // An image outside the themes directory is the user's: it stays.
    theme.set_background_image(Some(Image {
        source: AssetSource::LocalFile {
            path: image.to_string_lossy().into_owned(),
            content_version: None,
        },
        opacity: 30,
    }));
    write_theme(&theme, &path, dir.path()).unwrap();
    delete_theme_files(&path, dir.path()).unwrap();
    assert!(!path.exists());
    assert!(image.exists());
}
