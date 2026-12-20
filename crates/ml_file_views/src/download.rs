// SPDX-License-Identifier: AGPL-3.0-only

//! Saving into the download folder (`files.download_folder`, M9 step 7b), as the Mattermost
//! desktop app's download location: Save as… puts the file there under its own name without
//! asking, numbered when the name is taken.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use settings::Setting as _;
use warpui::{AppContext, SingletonEntity as _};

use crate::settings::FileViewSettings;

/// How many numbered names are tried before giving up.
const MAX_TRIES: usize = 1000;

/// The download folder, when one is set: an absolute path, made if it is missing. `None`:
/// ask every time.
pub fn download_folder(app: &AppContext) -> Option<PathBuf> {
    let folder = FileViewSettings::as_ref(app)
        .download_folder
        .value()
        .trim()
        .to_owned();
    folder_from_setting(&folder)
}

pub(crate) fn folder_from_setting(folder: &str) -> Option<PathBuf> {
    let folder = PathBuf::from(folder);
    if !folder.is_absolute() {
        return None;
    }
    match std::fs::create_dir_all(&folder) {
        Ok(()) => Some(folder),
        Err(error) => {
            log::warn!("Download folder {}: {error}", folder.display());
            None
        }
    }
}

/// `name`, then `name (1).ext`, `name (2).ext`…: the names tried in turn.
pub fn candidate(name: &str, number: usize) -> String {
    if number == 0 {
        return name.to_owned();
    }
    let path = Path::new(name);
    match (
        path.file_stem().and_then(|stem| stem.to_str()),
        path.extension().and_then(|ext| ext.to_str()),
    ) {
        (Some(stem), Some(ext)) if !stem.is_empty() => format!("{stem} ({number}).{ext}"),
        _ => format!("{name} ({number})"),
    }
}

/// Creates a new file for `name` in `folder` (never over an existing one) and lets `write`
/// fill it. The file's path, or the error; a file left half written is removed.
pub fn save_into(
    folder: &Path,
    name: &str,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    // Only the name: a name with folders in it stays in the download folder.
    let name = Path::new(name)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("file");
    for number in 0..MAX_TRIES {
        let path = folder.join(candidate(name, number));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        return match write(&mut file) {
            Ok(()) => Ok(path),
            Err(error) => {
                drop(file);
                let _ = std::fs::remove_file(&path);
                Err(error)
            }
        };
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("{name}: every numbered name is taken"),
    ))
}

/// Copies `source` into `folder` under `name` (see [`save_into`]).
pub fn copy_into(folder: &Path, name: &str, source: &Path) -> io::Result<PathBuf> {
    save_into(folder, name, |file| {
        io::copy(&mut File::open(source)?, file).map(drop)
    })
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
