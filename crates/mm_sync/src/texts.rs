// SPDX-License-Identifier: AGPL-3.0-only

//! Text extraction of downloaded attachments (MatterLite.md §8.6, M6 step 7): files just
//! downloaded or uploaded go first, then the backlog from the cache (files downloaded before,
//! or extracted by an older `ml_extract::VERSION`). A few run at a time, each in
//! `ml_extract`'s worker process; the text goes to the cache's content index.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

use mm_cache::{FileText, Op, StoredFile, TextState};
use mm_model::{FileId, FileInfo};

/// Extractions at a time.
pub(crate) const CONCURRENT: usize = 2;

/// Files taken from the cache per refill.
pub(crate) const REFILL: i64 = 100;

/// How often (ms) the backlog is looked for when nothing asked for it.
pub(crate) const REFILL_EVERY: i64 = 60_000;

#[derive(Default)]
pub(crate) struct Texts {
    queue: VecDeque<FileInfo>,
    running: HashMap<FileId, tokio::task::AbortHandle>,
    /// Sent to the writer this session: not taken again while the write may be pending.
    done: HashSet<FileId>,
    /// When the backlog was last read (ms); `None`: read it at the next chance.
    refilled_at: Option<i64>,
}

impl Texts {
    /// A file whose bytes just arrived: next in line.
    pub(crate) fn push(&mut self, info: FileInfo) {
        // Downloaded again (after eviction, or a newer extractor): extract again.
        self.done.remove(&info.id);
        if !self.running.contains_key(&info.id) && !self.queue.iter().any(|q| q.id == info.id) {
            self.queue.push_front(info);
        }
    }

    /// Whether the backlog should be read from the cache now.
    pub(crate) fn wants_refill(&self, now: i64) -> bool {
        self.queue.is_empty() && self.refilled_at.is_none_or(|at| now - at >= REFILL_EVERY)
    }

    /// The backlog from the cache, less what is running or was just done. A full page means
    /// more is waiting: read again as soon as the queue empties.
    pub(crate) fn refill(&mut self, files: Vec<StoredFile>, now: i64) {
        let full = files.len() as i64 >= REFILL;
        for file in files {
            let id = &file.info.id;
            if self.done.contains(id)
                || self.running.contains_key(id)
                || self.queue.iter().any(|q| &q.id == id)
            {
                continue;
            }
            self.queue.push_back(file.info);
        }
        self.refilled_at = (!full).then_some(now);
    }

    /// The next file to extract, when there is room.
    pub(crate) fn next(&mut self) -> Option<FileInfo> {
        if self.running.len() >= CONCURRENT {
            return None;
        }
        self.queue.pop_front()
    }

    pub(crate) fn start(&mut self, id: FileId, abort: tokio::task::AbortHandle) {
        self.running.insert(id, abort);
    }

    pub(crate) fn finish(&mut self, id: &FileId) {
        self.running.remove(id);
        self.done.insert(id.clone());
    }

    pub(crate) fn is_running(&self, id: &FileId) -> bool {
        self.running.contains_key(id)
    }

    /// Waiting and running.
    pub(crate) fn queued(&self) -> usize {
        self.queue.len() + self.running.len()
    }

    /// Stops the extractions (their worker processes are killed).
    pub(crate) fn stop(&mut self) {
        for (_, abort) in self.running.drain() {
            abort.abort();
        }
        self.queue.clear();
    }
}

/// The cache write for an extraction's result.
pub(crate) fn record(id: FileId, extracted: ml_extract::Extracted, now: i64) -> Op {
    let state = match extracted.status {
        ml_extract::Status::Indexed => TextState::Indexed,
        ml_extract::Status::Unsupported => TextState::Unsupported,
        ml_extract::Status::TooLarge => TextState::TooLarge,
        ml_extract::Status::Failed => TextState::Failed,
    };
    Op::PutFileText {
        text: FileText {
            file_id: id,
            state,
            extractor: extracted.extractor,
            version: ml_extract::VERSION,
            text_len: extracted.text.len() as i64,
            truncated: extracted.truncated,
            error: extracted.error,
            extracted_at: now,
        },
        content: extracted.text,
    }
}

/// Deletes result files that an earlier run of the app left behind (it stopped while a worker
/// ran); this run's (named with its process id) stay.
pub(crate) fn sweep_results(scratch: &Path) {
    let Ok(entries) = std::fs::read_dir(scratch) else {
        return;
    };
    let mine = format!("extract-{}-", std::process::id());
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("extract-") && name.ends_with(".tmp") && !name.starts_with(&mine) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
#[path = "texts_tests.rs"]
mod tests;
