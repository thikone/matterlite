// SPDX-License-Identifier: AGPL-3.0-only

//! Profile pictures, custom emoji images and images on the web (link previews and message
//! attachments, M6 step 10; MatterLite.md §12): downloaded when the UI asks for them and kept
//! in the account's folder, so they show at once (and offline) later.
//!
//! ```text
//! <account dir>/images/avatars/<user id>-<last_picture_update>
//! <account dir>/images/emoji/<emoji id>
//! <account dir>/images/web/<SHA-256 of the address, 32 hex digits>
//! ```
//!
//! A web image comes through the server's image proxy when it has one (`HasImageProxy`), as
//! the webapp's; else straight from its site, as the webapp's too, without the session's
//! token or cookies, at most [`WEB_IMAGE_MAX`] bytes, and only as a raster image.
//!
//! A new `last_picture_update` is a new file; the older pictures of that user are deleted when
//! it arrives. Custom emoji never change (a renamed or re-uploaded one gets a new id). The
//! files have no extension: the image loader reads the format from the content.

use std::path::{Path, PathBuf};

use mm_model::{EmojiId, UserId};
use sha2::{Digest as _, Sha256};

/// The largest image taken from the web.
pub const WEB_IMAGE_MAX: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ImageKey {
    Avatar {
        user: UserId,
        /// The user's `last_picture_update`.
        updated: i64,
    },
    Emoji(EmojiId),
    /// An image on the web, by its address.
    Web(String),
}

impl ImageKey {
    /// Where the image is (or will be) stored.
    pub fn path(&self, account_dir: &Path) -> PathBuf {
        match self {
            Self::Avatar { user, updated } => {
                avatars_dir(account_dir).join(format!("{user}-{updated}"))
            }
            Self::Emoji(id) => account_dir.join("images").join("emoji").join(id.as_str()),
            Self::Web(url) => account_dir.join("images").join("web").join(web_name(url)),
        }
    }
}

/// A web image's file name: its address hashed.
fn web_name(url: &str) -> String {
    let digest = Sha256::digest(url.as_bytes());
    digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Downloads an image from the web with `http` (a client without the server's token): a
/// raster image (not SVG) of at most [`WEB_IMAGE_MAX`] bytes.
pub(crate) async fn fetch_web(http: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return Err("not a web address".to_owned());
    }
    let mut response = http
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    check_web_response(
        response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
        response.content_length(),
    )?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if bytes.len() + chunk.len() > WEB_IMAGE_MAX {
            return Err("too large".to_owned());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Whether a web response may be an image to keep: its type and announced size.
pub(crate) fn check_web_response(
    content_type: Option<&str>,
    length: Option<u64>,
) -> Result<(), String> {
    let content_type = content_type.unwrap_or_default().to_ascii_lowercase();
    if !content_type.starts_with("image/") || content_type.starts_with("image/svg") {
        return Err(format!("not a raster image: {content_type:?}"));
    }
    if length.is_some_and(|length| length > WEB_IMAGE_MAX as u64) {
        return Err("too large".to_owned());
    }
    Ok(())
}

fn avatars_dir(account_dir: &Path) -> PathBuf {
    account_dir.join("images").join("avatars")
}

/// Writes the image atomically (a temporary file renamed into place) and removes the user's
/// older pictures.
pub(crate) fn save(account_dir: &Path, key: &ImageKey, bytes: &[u8]) -> std::io::Result<()> {
    let path = key.path(account_dir);
    let dir = path.parent().expect("image paths have a parent");
    std::fs::create_dir_all(dir)?;
    let temporary = path.with_extension("part");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, &path)?;
    if let ImageKey::Avatar { user, updated } = key {
        let prefix = format!("{user}-");
        let current = format!("{user}-{updated}");
        for entry in std::fs::read_dir(dir)?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&prefix) && name != current {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod tests;
