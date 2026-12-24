// SPDX-License-Identifier: AGPL-3.0-only

//! The composer's attachments (MatterLite.md §14.2, "Sending"): files picked, dropped or
//! pasted are uploaded at once, each shown as a chip with its progress; the post goes when
//! all are up. Kept per chat and thread, so switching chats doesn't lose them.

use std::collections::HashMap;

use mm_model::{ChannelId, FileInfo, PostId};

/// Files per post (the webapp's `MAX_UPLOAD_FILES`, the server's limit).
pub const MAX_FILES: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Upload {
    Uploading { done: u64, total: u64 },
    Done(Box<FileInfo>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub client_id: String,
    pub name: String,
    pub size: u64,
    pub upload: Upload,
}

impl Attachment {
    /// "34 KB", "45%" or why it failed.
    pub fn detail(&self) -> String {
        match &self.upload {
            Upload::Uploading { done, total } if *total > 0 => {
                format!("{}%", (done * 100 / total).min(100))
            }
            Upload::Uploading { .. } => "Uploading…".to_owned(),
            Upload::Done(_) => crate::file_cards::human_size(self.size as i64),
            Upload::Failed(error) => error.clone(),
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.upload, Upload::Failed(_))
    }
}

/// Why a post can't go yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotReady {
    Uploading,
    Failed,
}

impl NotReady {
    pub fn message(&self) -> &'static str {
        match self {
            Self::Uploading => "Wait for the files to finish uploading.",
            Self::Failed => "Remove the files that couldn't be uploaded.",
        }
    }
}

type Target = (ChannelId, PostId);

#[derive(Default)]
pub struct Attachments {
    lists: HashMap<Target, Vec<Attachment>>,
    next: u64,
}

impl Attachments {
    pub fn list(&self, channel: &ChannelId, root: &PostId) -> &[Attachment] {
        self.lists
            .get(&(channel.clone(), root.clone()))
            .map_or(&[], Vec::as_slice)
    }

    /// Room for `adding` more files, or why not.
    pub fn check_room(
        &self,
        channel: &ChannelId,
        root: &PostId,
        adding: usize,
    ) -> Result<(), String> {
        if self.list(channel, root).len() + adding > MAX_FILES {
            Err(format!(
                "You can attach up to {MAX_FILES} files to a message."
            ))
        } else {
            Ok(())
        }
    }

    /// Adds a file being uploaded; its client id (`<prefix>:<n>`) names the upload.
    pub fn add(
        &mut self,
        channel: &ChannelId,
        root: &PostId,
        prefix: &str,
        name: String,
        size: u64,
    ) -> String {
        self.next += 1;
        let client_id = format!("{prefix}:{}", self.next);
        self.lists
            .entry((channel.clone(), root.clone()))
            .or_default()
            .push(Attachment {
                client_id: client_id.clone(),
                name,
                size,
                upload: Upload::Uploading {
                    done: 0,
                    total: size,
                },
            });
        client_id
    }

    /// Updates an upload; false when no attachment has that client id (removed meanwhile).
    pub fn update(&mut self, client_id: &str, upload: Upload) -> bool {
        for list in self.lists.values_mut() {
            if let Some(attachment) = list.iter_mut().find(|a| a.client_id == client_id) {
                // Progress never moves a finished upload back.
                if matches!(upload, Upload::Uploading { .. })
                    && !matches!(attachment.upload, Upload::Uploading { .. })
                {
                    return true;
                }
                if let Upload::Done(info) = &upload {
                    attachment.size = info.size.max(0) as u64;
                }
                attachment.upload = upload;
                return true;
            }
        }
        false
    }

    /// Removes an attachment; true when it was still uploading (to cancel).
    pub fn remove(&mut self, client_id: &str) -> bool {
        for list in self.lists.values_mut() {
            if let Some(at) = list.iter().position(|a| a.client_id == client_id) {
                let attachment = list.remove(at);
                return matches!(attachment.upload, Upload::Uploading { .. });
            }
        }
        false
    }

    /// The uploaded files, in order, or why the post can't go yet.
    pub fn ready(&self, channel: &ChannelId, root: &PostId) -> Result<Vec<FileInfo>, NotReady> {
        let list = self.list(channel, root);
        if list.iter().any(Attachment::failed) {
            return Err(NotReady::Failed);
        }
        list.iter()
            .map(|attachment| match &attachment.upload {
                Upload::Done(info) => Ok(info.as_ref().clone()),
                _ => Err(NotReady::Uploading),
            })
            .collect()
    }

    /// The files of a draft (from the cache or another app), shown as uploaded. Nothing when
    /// the composer has attachments for it already.
    pub fn restore(
        &mut self,
        channel: &ChannelId,
        root: &PostId,
        prefix: &str,
        files: &[FileInfo],
    ) {
        let list = self
            .lists
            .entry((channel.clone(), root.clone()))
            .or_default();
        if !list.is_empty() {
            return;
        }
        for info in files.iter().take(MAX_FILES) {
            self.next += 1;
            list.push(Attachment {
                client_id: format!("{prefix}:{}", self.next),
                name: info.name.clone(),
                size: info.size.max(0) as u64,
                upload: Upload::Done(Box::new(info.clone())),
            });
        }
    }

    /// The files uploaded so far, in order (kept with the draft).
    pub fn uploaded(&self, channel: &ChannelId, root: &PostId) -> Vec<FileInfo> {
        self.list(channel, root)
            .iter()
            .filter_map(|attachment| match &attachment.upload {
                Upload::Done(info) => Some(info.as_ref().clone()),
                _ => None,
            })
            .collect()
    }

    /// The chat and thread an attachment is for.
    pub fn target_of(&self, client_id: &str) -> Option<(ChannelId, PostId)> {
        self.lists
            .iter()
            .find(|(_, list)| list.iter().any(|a| a.client_id == client_id))
            .map(|(target, _)| target.clone())
    }

    /// The post went: its attachments go too.
    pub fn clear(&mut self, channel: &ChannelId, root: &PostId) {
        self.lists.remove(&(channel.clone(), root.clone()));
    }
}

/// A pasted image's file name: its own, else `image-<n>.<ext>` from its MIME type.
pub fn pasted_image_name(filename: Option<&str>, mime_type: &str, n: usize) -> String {
    if let Some(name) = filename.filter(|name| !name.trim().is_empty()) {
        return name.to_owned();
    }
    let extension = match mime_type {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        _ => "png",
    };
    format!("image-{n}.{extension}")
}

/// Whether another file of the message has this name, compared ignoring case (as Windows and
/// macOS file systems do).
pub fn is_taken(name: &str, taken: &[String]) -> bool {
    taken
        .iter()
        .any(|other| other.to_lowercase() == name.to_lowercase())
}

/// `name`, or else the first of `stem-2.ext`, `stem-3.ext`, … no other file of the message has
/// (ReportedIssues.md COMP-005: every new text file was `snippet.txt`).
pub fn unique_name(name: &str, taken: &[String]) -> String {
    if !is_taken(name, taken) {
        return name.to_owned();
    }
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{stem}-{n}{extension}"))
        .find(|candidate| !is_taken(candidate, taken))
        .expect("a free number")
}

#[cfg(test)]
#[path = "attachments_tests.rs"]
mod tests;
