// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/themes/theme_creator_body.rs` (`write_theme`) and
// `app/src/themes/theme_deletion_body.rs` (`delete_theme`) @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! Theme files in the themes directory (M9 step 6): writing a theme as Warp-format YAML (the
//! creator, the colour editor and "Save current theme as YAML"), and deleting a custom theme
//! with its background image.
//!
//! A background image in the themes directory is written as a path relative to it, so the
//! directory can move (relative paths are read against the themes directory).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use warp_core::paths::themes_dir;
use warp_core::ui::theme::{Image, WarpTheme};
use warpui::assets::asset_cache::{AssetCache, AssetSource};
use warpui::{AppContext, SingletonEntity as _};

use crate::appearance::AppearanceManager;
use crate::settings::{ThemeSettings, active_theme_kind};
use crate::theme::ThemeKind;

/// The file name (without extension) for a theme called `name`: lower case, words joined by
/// `_` ("My Theme" → `my_theme`), so the name read back from a file without `name:` matches.
pub fn file_stem_for(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        "theme".to_owned()
    } else {
        words.join("_")
    }
}

/// `dir/stem.extension`, or `dir/stem_2.extension`, `_3`, … if that is taken.
pub fn unique_path(dir: &Path, stem: &str, extension: &str) -> PathBuf {
    let mut path = dir.join(format!("{stem}.{extension}"));
    let mut number = 2;
    while path.exists() {
        path = dir.join(format!("{stem}_{number}.{extension}"));
        number += 1;
    }
    path
}

/// `name`, or `name 2`, `name 3`, … if a theme in `taken` already has it (case ignored).
pub fn unique_name(name: &str, taken: &[String]) -> String {
    let name = name.trim();
    let name = if name.is_empty() { "My theme" } else { name };
    let is_taken = |candidate: &str| {
        taken
            .iter()
            .any(|other| other.trim().eq_ignore_ascii_case(candidate))
    };
    if !is_taken(name) {
        return name.to_owned();
    }
    (2..)
        .map(|number| format!("{name} {number}"))
        .find(|candidate| !is_taken(candidate))
        .expect("an unused number")
}

/// The name a copy of `kind`'s theme starts from: the theme's name, the type alone for the
/// account's theme ("Mattermost account: Denim" → "Denim").
pub fn base_name(kind: &ThemeKind, theme: &WarpTheme) -> String {
    match kind {
        ThemeKind::MattermostAccount => {
            let name = theme.name().unwrap_or_default();
            name.rsplit(": ").next().unwrap_or_default().to_owned()
        }
        ThemeKind::Custom(custom) | ThemeKind::CustomBase16(custom) => custom.name(),
        kind => kind.to_string(),
    }
}

/// "Save current theme as YAML" (M9 step 6c): the active theme as it shows (the account's
/// theme with its chat colours, say) as a new file in the themes folder, named after it. The
/// themes are read again; the active theme doesn't change. Returns the file.
pub fn save_active_theme(app: &mut AppContext) -> Result<PathBuf> {
    let kind = active_theme_kind(ThemeSettings::as_ref(app), app);
    let manager = AppearanceManager::as_ref(app);
    let mut theme = manager.themes().theme(&kind);
    theme.set_name(unique_name(
        &base_name(&kind, &theme),
        &manager.theme_names(),
    ));
    let assets = AssetCache::as_ref(app);
    let path = save_new_theme(&theme, &themes_dir(), |asset| assets.bundled_bytes(asset))?;
    AppearanceManager::handle(app).update(app, |manager, ctx| manager.reload_themes(ctx));
    Ok(path)
}

/// The local file of a theme's background image.
pub fn image_path(image: &Image) -> Option<PathBuf> {
    match &image.source {
        AssetSource::LocalFile { path, .. } => Some(PathBuf::from(path)),
        _ => None,
    }
}

/// The theme as YAML. A background image in `dir` is written relative to it.
pub fn theme_yaml(theme: &WarpTheme, dir: &Path) -> Result<String> {
    let mut theme = theme.clone();
    if let Some(image) = theme.background_image() {
        match image_path(&image) {
            Some(path) => {
                if let Ok(relative) = path.strip_prefix(dir) {
                    let relative = relative.to_string_lossy().replace('\\', "/");
                    theme.set_background_image(Some(Image {
                        source: AssetSource::LocalFile {
                            path: relative,
                            content_version: None,
                        },
                        opacity: image.opacity,
                    }));
                }
            }
            // A bundled image can't be written as a path: [`save_new_theme`] copies it first.
            None => theme.set_background_image(None),
        }
    }
    serde_yaml::to_string(&theme).context("the theme as YAML")
}

/// Writes `theme` to `path` (its directory is made if needed); `dir` is the themes directory.
pub fn write_theme(theme: &WarpTheme, path: &Path, dir: &Path) -> Result<()> {
    let yaml = theme_yaml(theme, dir)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::write(path, yaml).with_context(|| format!("writing {}", path.display()))
}

/// Writes `theme` as a new file in `dir`, named after the theme, and returns its path. A
/// bundled background image (a built-in theme's) is copied next to it with the bytes
/// `bundled` gives for its asset path, so the copy keeps it.
pub fn save_new_theme(
    theme: &WarpTheme,
    dir: &Path,
    bundled: impl Fn(&str) -> Option<Vec<u8>>,
) -> Result<PathBuf> {
    let stem = file_stem_for(&theme.name().unwrap_or_default());
    let path = unique_path(dir, &stem, "yaml");
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or(stem);
    let mut theme = theme.clone();
    if let Some(image) = theme.background_image()
        && let AssetSource::Bundled { path: asset } = image.source
    {
        let copied = bundled(asset).and_then(|bytes| {
            let extension = Path::new(asset)
                .extension()
                .map(|extension| extension.to_string_lossy().into_owned())
                .unwrap_or_else(|| "jpg".to_owned());
            let image_path = unique_path(dir, &stem, &extension);
            fs::create_dir_all(dir).ok()?;
            fs::write(&image_path, bytes).ok()?;
            Some(image_path)
        });
        theme.set_background_image(copied.map(|path| Image {
            source: AssetSource::LocalFile {
                path: path.to_string_lossy().into_owned(),
                content_version: None,
            },
            opacity: image.opacity,
        }));
    }
    write_theme(&theme, &path, dir)?;
    Ok(path)
}

/// Copies the image at `image` into `dir` as `<stem>.<extension>` (Warp's creator keeps its
/// image next to the theme) and returns the copy's path.
pub fn copy_image(image: &Path, dir: &Path, stem: &str) -> Result<PathBuf> {
    let Some(extension) = image.extension().and_then(|extension| extension.to_str()) else {
        bail!("the image has no file extension");
    };
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let target = unique_path(dir, stem, &extension.to_lowercase());
    fs::copy(image, &target).with_context(|| format!("copying {}", image.display()))?;
    Ok(target)
}

/// Deletes a custom theme's file, and its background image when that lies in `dir` (an image
/// elsewhere is the user's own and stays).
pub fn delete_theme_files(path: &Path, dir: &Path) -> Result<()> {
    if let Some(image) = theme_file_image(path, dir)
        && image.starts_with(dir)
        && let Err(error) = fs::remove_file(&image)
    {
        log::warn!(
            "Couldn't delete the theme image {}: {error}",
            image.display()
        );
    }
    fs::remove_file(path).with_context(|| format!("deleting {}", path.display()))
}

/// The background image a theme file names: a relative path is read against `dir`.
fn theme_file_image(path: &Path, dir: &Path) -> Option<PathBuf> {
    let contents = fs::read_to_string(path).ok()?;
    let value: serde_yaml::Value = serde_yaml::from_str(&contents).ok()?;
    let image = value.get("background_image")?.get("path")?.as_str()?;
    let image = PathBuf::from(image);
    Some(if image.is_absolute() {
        image
    } else {
        dir.join(image)
    })
}

#[cfg(test)]
#[path = "theme_files_tests.rs"]
mod tests;
