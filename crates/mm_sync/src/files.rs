// SPDX-License-Identifier: AGPL-3.0-only

//! The attachment pipeline (MatterLite.md §8.5 P4, §8.6): every file of a cached post is
//! downloaded into the account's folder, with an image's thumbnail and preview, so it opens
//! at once (and offline) later.
//!
//! ```text
//! <account dir>/files/<file id>/<sanitized name>     the file (`.part` while downloading)
//! <account dir>/files/<file id>/.thumb.jpg           an image's thumbnail
//! <account dir>/files/<file id>/.preview.jpg         and preview
//! ```
//!
//! Files the UI asks for come first (opening one, the thumbnails of visible cards), then the
//! files of new posts, then the rest from the cache, newest first, with the open chat's
//! before the others. Background downloads follow [`FileSettings`]; a file the user opens is
//! downloaded whatever they say. Mattermost files never change, so a downloaded file is
//! never fetched again. Over the quota, the least recently opened files lose their bytes
//! (`evicted`) but keep their row and text.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mm_api::{ApiError, Client};
use mm_cache::{DlState, FileDownload};
use mm_model::{FileId, FileInfo};

use crate::limiter::Limiter;

/// Downloads at once (§8.5).
pub(crate) const CONCURRENT: usize = 3;
/// Failed downloads are retried this often in the background.
pub(crate) const ATTEMPTS: u32 = 5;
/// Files read from the cache per refill.
pub(crate) const REFILL: i64 = 200;
/// Eviction stops below this share of the quota.
const EVICT_TO: f64 = 0.9;

/// Settings → Offline & sync: attachments (§8.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileSettings {
    pub auto: AutoDownload,
    /// Larger files aren't downloaded in the background (`skipped_size`).
    pub size_limit: Option<u64>,
    /// Downloaded bytes kept; `None` keeps everything.
    pub quota: Option<u64>,
}

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            auto: AutoDownload::All,
            size_limit: Some(100 << 20),
            quota: Some(10 << 30),
        }
    }
}

/// Which files download in the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoDownload {
    All,
    /// Images only; the others when opened.
    Images,
    /// Only when opened (thumbnails too, when cards ask for them).
    Off,
}

/// `<account dir>/files`.
pub fn files_dir(account_dir: &Path) -> PathBuf {
    account_dir.join("files")
}

/// The folder of one file.
pub fn file_dir(account_dir: &Path, id: &FileId) -> PathBuf {
    files_dir(account_dir).join(id.as_str())
}

/// Where the file is (or will be) once downloaded.
pub fn file_path(account_dir: &Path, info: &FileInfo) -> PathBuf {
    file_dir(account_dir, &info.id).join(sanitize(&info.name))
}

/// The file's path relative to [`files_dir`], as the cache stores it.
pub fn relative_path(info: &FileInfo) -> String {
    format!("{}/{}", info.id, sanitize(&info.name))
}

pub fn thumbnail_path(account_dir: &Path, id: &FileId) -> PathBuf {
    file_dir(account_dir, id).join(".thumb.jpg")
}

pub fn preview_path(account_dir: &Path, id: &FileId) -> PathBuf {
    file_dir(account_dir, id).join(".preview.jpg")
}

/// A file name that is safe on every OS (§14.3): no separators, reserved or control
/// characters, no leading dots (so it can't be the thumbnail), no trailing dots or spaces, no
/// reserved Windows names, at most 120 bytes with its extension kept.
pub fn sanitize(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    out = out
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' '])
        .to_owned();
    if out.is_empty() {
        return "file".to_owned();
    }
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        out.insert(0, '_');
    }
    const MAX: usize = 120;
    if out.len() > MAX {
        let extension = out
            .rfind('.')
            .map(|at| out[at..].to_owned())
            .filter(|extension| extension.len() <= 16)
            .unwrap_or_default();
        let mut cut = MAX - extension.len();
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out = format!("{}{extension}", &out[..cut]);
    }
    out
}

/// Why a background download leaves the file alone, if it does.
pub(crate) fn skip(info: &FileInfo, settings: &FileSettings) -> Option<DlState> {
    match settings.auto {
        AutoDownload::Off => return Some(DlState::SkippedPolicy),
        AutoDownload::Images if !info.is_image() => return Some(DlState::SkippedPolicy),
        _ => {}
    }
    settings
        .size_limit
        .filter(|limit| info.size.max(0) as u64 > *limit)
        .map(|_| DlState::SkippedSize)
}

/// What a task fetches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// An image's thumbnail and preview only.
    Thumbnails,
    /// The file, after the thumbnails of an image.
    Full,
}

#[derive(Clone, Debug)]
pub(crate) struct Task {
    pub info: FileInfo,
    pub kind: Kind,
    /// Asked for by the user: no policy or size limit, progress reported.
    pub interactive: bool,
    /// Failed attempts so far.
    pub attempts: u32,
}

/// A task's result, applied by the engine.
#[derive(Debug)]
pub(crate) struct Finished {
    pub info: FileInfo,
    pub kind: Kind,
    pub interactive: bool,
    /// New thumbnails are on disk.
    pub thumbnails: bool,
    /// The state to record.
    pub download: Option<FileDownload>,
    /// The file is on disk here.
    pub ready: Option<PathBuf>,
    pub error: Option<String>,
}

struct Running {
    kind: Kind,
    /// Report progress (the user is waiting for it).
    interactive: Arc<AtomicBool>,
    abort: tokio::task::AbortHandle,
}

/// What to download next.
#[derive(Default)]
pub(crate) struct Queue {
    /// Asked for by the UI.
    front: VecDeque<Task>,
    /// New posts' files and the cache's pending ones.
    background: VecDeque<FileInfo>,
    in_background: HashSet<FileId>,
    running: HashMap<FileId, Running>,
    /// Finished this session (until the cache has the new state).
    settled: HashSet<FileId>,
    /// Failed in the background: attempts and when to try again (ms).
    failed: HashMap<FileId, (u32, i64)>,
}

impl Queue {
    /// The user opened the file: first in line.
    pub fn want(&mut self, info: FileInfo, kind: Kind) {
        if let Some(running) = self.running.get(&info.id)
            && (running.kind == Kind::Full || kind == Kind::Thumbnails)
        {
            running.interactive.store(true, Ordering::Relaxed);
            return;
        }
        if let Some(task) = self.front.iter_mut().find(|task| task.info.id == info.id) {
            if kind == Kind::Full {
                task.kind = Kind::Full;
            }
            return;
        }
        let attempts = self
            .failed
            .get(&info.id)
            .map_or(0, |(attempts, _)| *attempts);
        self.front.push_back(Task {
            info,
            kind,
            interactive: true,
            attempts,
        });
    }

    /// New posts' files, ahead of the cache's.
    pub fn push_new(&mut self, files: impl IntoIterator<Item = FileInfo>) {
        let files: Vec<FileInfo> = files
            .into_iter()
            .filter(|file| !self.known(&file.id))
            .collect();
        for file in files.into_iter().rev() {
            self.in_background.insert(file.id.clone());
            self.background.push_front(file);
        }
    }

    /// Pending files from the cache (newest first), `first` channel's before the rest.
    pub fn refill(
        &mut self,
        files: Vec<mm_cache::StoredFile>,
        first: Option<&mm_model::ChannelId>,
        now: i64,
    ) {
        let (mut open, rest): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|file| Some(&file.info.channel_id) == first);
        open.extend(rest);
        for file in open {
            let id = &file.info.id;
            if self.known(id) {
                continue;
            }
            if file.dl_state == DlState::Failed {
                let (attempts, at) = self
                    .failed
                    .get(id)
                    .copied()
                    .unwrap_or((file.dl_attempts, 0));
                if attempts >= ATTEMPTS || at > now {
                    continue;
                }
            }
            self.in_background.insert(id.clone());
            self.background.push_back(file.info);
        }
    }

    /// Files skipped earlier that the download settings now take, after the others.
    pub fn requeue(&mut self, files: Vec<FileInfo>) {
        for file in files {
            self.settled.remove(&file.id);
            if self.known(&file.id) {
                continue;
            }
            self.in_background.insert(file.id.clone());
            self.background.push_back(file);
        }
    }

    fn known(&self, id: &FileId) -> bool {
        self.in_background.contains(id)
            || self.running.contains_key(id)
            || self.settled.contains(id)
    }

    pub fn background_is_empty(&self) -> bool {
        self.background.is_empty()
    }

    /// The next task: the UI's first, then the background (`background`: allowed now).
    pub fn next(&mut self, background: bool) -> Option<Task> {
        if let Some(at) = self
            .front
            .iter()
            .position(|task| !self.running.contains_key(&task.info.id))
        {
            return self.front.remove(at);
        }
        if !background {
            return None;
        }
        while let Some(info) = self.background.pop_front() {
            self.in_background.remove(&info.id);
            if self.running.contains_key(&info.id) || self.settled.contains(&info.id) {
                continue;
            }
            let attempts = self
                .failed
                .get(&info.id)
                .map_or(0, |(attempts, _)| *attempts);
            return Some(Task {
                info,
                kind: Kind::Full,
                interactive: false,
                attempts,
            });
        }
        None
    }

    pub fn start(&mut self, task: &Task, abort: tokio::task::AbortHandle) -> Arc<AtomicBool> {
        let interactive = Arc::new(AtomicBool::new(task.interactive));
        self.running.insert(
            task.info.id.clone(),
            Running {
                kind: task.kind,
                interactive: interactive.clone(),
                abort,
            },
        );
        interactive
    }

    /// A task ended; `retry_at` is set when it failed in the background.
    pub fn finish(&mut self, finished: &Finished, now: i64) {
        let id = &finished.info.id;
        self.running.remove(id);
        if finished.kind == Kind::Thumbnails {
            return;
        }
        match &finished.download {
            Some(download) if download.state == DlState::Failed => {
                // 1, 2, 4, 8… minutes.
                let wait = 60_000i64 << download.attempts.saturating_sub(1).min(10);
                self.failed
                    .insert(id.clone(), (download.attempts, now + wait));
            }
            Some(_) => {
                self.failed.remove(id);
                self.settled.insert(id.clone());
            }
            None => {}
        }
    }

    /// Stops a download (its `.part` stays for a resume); true when one was running.
    pub fn cancel(&mut self, id: &FileId) -> bool {
        self.front.retain(|task| task.info.id != *id);
        match self.running.remove(id) {
            Some(running) => {
                running.abort.abort();
                true
            }
            None => false,
        }
    }

    pub fn running(&self) -> usize {
        self.running.len()
    }

    pub fn running_ids(&self) -> impl Iterator<Item = &FileId> {
        self.running.keys()
    }

    pub fn is_running(&self, id: &FileId) -> bool {
        self.running.contains_key(id)
    }

    pub fn queued(&self) -> usize {
        self.front.len() + self.background.len()
    }
}

/// Progress of an interactive download.
pub(crate) type Progress = Box<dyn FnMut(u64, Option<u64>) + Send>;

/// Runs a task: thumbnails of an image, then (for [`Kind::Full`]) the file.
pub(crate) async fn run(
    client: Client,
    limiter: Limiter,
    account_dir: PathBuf,
    settings: FileSettings,
    task: Task,
    interactive: Arc<AtomicBool>,
    mut progress: Progress,
) -> Finished {
    let info = task.info;
    let mut finished = Finished {
        info: info.clone(),
        kind: task.kind,
        interactive: task.interactive,
        thumbnails: false,
        download: None,
        ready: None,
        error: None,
    };
    if info.is_image() && info.has_preview_image {
        for (path, preview) in [
            (thumbnail_path(&account_dir, &info.id), false),
            (preview_path(&account_dir, &info.id), true),
        ] {
            if path.is_file() {
                continue;
            }
            limiter.acquire().await;
            let bytes = match preview {
                false => client.file_thumbnail(&info.id).await,
                true => client.file_preview(&info.id).await,
            };
            match bytes.map(|bytes| save(&path, &bytes)) {
                Ok(Ok(())) => finished.thumbnails = true,
                Ok(Err(error)) => log::warn!("file {}: {error}", info.id),
                Err(error) => log::debug!("file {} thumbnail: {error}", info.id),
            }
        }
    }
    if task.kind == Kind::Thumbnails {
        return finished;
    }
    let interactive_now = interactive.load(Ordering::Relaxed);
    if !interactive_now && let Some(state) = skip(&info, &settings) {
        finished.download = Some(FileDownload {
            id: info.id.clone(),
            state,
            local_path: None,
            error: None,
            attempts: task.attempts,
            sha256: None,
        });
        return finished;
    }
    let path = file_path(&account_dir, &info);
    if !path.is_file() {
        let part = part_path(&path);
        let result = async {
            if let Some(dir) = part.parent() {
                std::fs::create_dir_all(dir)?;
            }
            limiter.acquire().await;
            client
                .download_file(&info.id, &part, |done, total| {
                    if interactive.load(Ordering::Relaxed) {
                        progress(done, total);
                    }
                })
                .await?;
            std::fs::rename(&part, &path)?;
            Ok::<(), ApiError>(())
        }
        .await;
        if let Err(error) = result {
            let state = match error.status() {
                Some(403) => DlState::Denied,
                Some(404 | 410) => DlState::Gone,
                _ => DlState::Failed,
            };
            let attempts = task.attempts + u32::from(state == DlState::Failed);
            finished.error = Some(error.to_string());
            finished.download = Some(FileDownload {
                id: info.id.clone(),
                state,
                local_path: None,
                error: Some(error.to_string()),
                attempts,
                sha256: None,
            });
            return finished;
        }
    }
    let hashed = path.clone();
    let sha256 = tokio::task::spawn_blocking(move || sha256_of(&hashed))
        .await
        .ok()
        .and_then(Result::ok);
    finished.download = Some(FileDownload {
        id: info.id.clone(),
        state: DlState::Done,
        local_path: Some(relative_path(&info)),
        error: None,
        attempts: task.attempts,
        sha256,
    });
    finished.ready = Some(path);
    finished
}

fn part_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".part");
    path.with_file_name(name)
}

/// Writes atomically (a temporary file renamed into place).
fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = part_path(path);
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, path)
}

fn sha256_of(path: &Path) -> std::io::Result<String> {
    use sha2::Digest as _;
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Deletes the folders of files the cache no longer has (or has as `gone`). Partial
/// downloads of live files stay for a resume.
pub(crate) fn sweep(account_dir: &Path, live: &HashSet<String>) -> usize {
    let Ok(entries) = std::fs::read_dir(files_dir(account_dir)) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if live.contains(name.to_string_lossy().as_ref()) {
            continue;
        }
        if std::fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Which downloaded files to evict so `used` bytes fit the quota: the least recently opened
/// first (`candidates` in that order), down to 90 % of it.
pub(crate) fn to_evict(
    used: u64,
    quota: u64,
    candidates: &[mm_cache::StoredFile],
    keep: &HashSet<FileId>,
) -> Vec<FileId> {
    if used <= quota {
        return Vec::new();
    }
    let target = (quota as f64 * EVICT_TO) as u64;
    let mut used = used;
    let mut out = Vec::new();
    for file in candidates {
        if used <= target {
            break;
        }
        if keep.contains(&file.info.id) {
            continue;
        }
        used = used.saturating_sub(file.info.size.max(0) as u64);
        out.push(file.info.id.clone());
    }
    out
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
