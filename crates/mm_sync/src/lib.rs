// SPDX-License-Identifier: AGPL-3.0-only

//! The sync engine of one account (MatterLite.md §6, §8.2, §8.7).
//!
//! [`start`] runs the engine on its own thread with a Tokio runtime. It owns the REST client,
//! the WebSocket and the cache writer, and keeps the shared [`Store`] current. The UI sends
//! [`Command`]s and receives [`Event`]s; it reads the state through [`EngineHandle::store`].
//!
//! Startup: the cache is hydrated first (when the account is known), so the UI can draw at
//! once. The token is checked with `GET /users/me`. Then the saved WebSocket session is
//! resumed if the server still has it (nothing to fetch), else the P0 bootstrap runs and the
//! loaded timelines catch up with `since`. From then on events go through
//! [`Store::apply`] into the cache, and a lost event stream (`MissedEvents`) triggers the same
//! bootstrap and catch-up.

pub mod auth;
mod bootstrap;
mod engine;
pub mod files;
pub mod images;
mod limiter;
mod scheduler;
mod sense;
mod sense_llm;
mod span;
pub mod sso;
mod texts;

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use mm_api::ServerUrl;
use mm_model::{CategoryId, ChannelId, PostId, SessionToken, TeamId, UserId};

pub use engine::draft_files;
pub use mm_cache::UI_STATE_PREFIX;
use mm_store::{Store, StoreDelta};

pub use auth::{Auth, AuthError, ServerInfo, SignInOptions};
pub use bootstrap::{SINCE_CAP, SINCE_MARGIN};
pub use files::{AutoDownload, FileSettings};
pub use images::ImageKey;
pub use limiter::{Limiter, Rate};
pub use scheduler::Priority;
pub use sense::{
    ChatMode, EmbedderLoader, LlmSetup, LlmTasks, SenseChange, SenseModes, SharedSense,
};
pub use sso::{SsoProvider, SsoService};

/// The state the UI reads. The engine holds the write lock only while applying one change.
pub type SharedStore = Arc<RwLock<Store>>;

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub server: ServerUrl,
    pub token: SessionToken,
    /// The account's user, when known from the stored accounts: the cache is then read
    /// before the first request.
    pub user_id: Option<UserId>,
    /// `state/servers/`; the cache goes to `<servers_dir>/<account_id>/cache.sqlite`.
    pub servers_dir: PathBuf,
    pub user_agent: String,
    /// How often statuses of visible users are polled (`status_change` covers only mine).
    pub status_interval: Duration,
    /// How often the WebSocket resume state and the sync time are saved.
    pub save_interval: Duration,
    pub sync: SyncSettings,
    /// Analyse chats into topic segments (`sense.enabled`, MatterLite-Sense.md).
    pub sense: bool,
    /// The embedding model's folder (`script/fetch-models`); none analyses without a model.
    /// It is loaded only when a chat's mode first needs it.
    pub sense_models: Option<PathBuf>,
    /// Every chat's mode at start ([`Command::SenseModes`] changes them).
    pub sense_modes: SenseModes,
    /// The language model at start ([`Command::SenseLlm`] changes it).
    pub sense_llm: Option<LlmSetup>,
    /// Never contact the server: show the cached account (`user_id`) as it is, with Sense,
    /// and drop every command that needs the server (`MATTERLITE_OFFLINE=1`, for trying a
    /// copy of real data without touching its server).
    pub offline: bool,
    /// `token` is a personal access token: logging out forgets it without `/users/logout`,
    /// which would only end the session the token made on its last use (M8 step 1).
    pub access_token: bool,
}

/// The eager sync (MatterLite.md §8.5, Settings → Offline & sync).
#[derive(Clone, Debug, PartialEq)]
pub struct SyncSettings {
    pub rate: Rate,
    /// Requests running at once.
    pub concurrency: usize,
    /// How far back history is fetched (and kept, §8.3).
    pub history: History,
    /// Whose history is fetched back to the window.
    pub backfill: Backfill,
    /// Profiles of everyone I share a channel with, and all custom emoji (P1).
    pub people: bool,
    /// How often quiet channels are checked for edits and deletes (`since`).
    pub sweep_interval: Duration,
    /// How long former chats (left, removed, archived) stay cached; `None` keeps them,
    /// `Some(ZERO)` deletes them at once.
    pub former_retention: Option<Duration>,
    /// Attachments (P4, §8.6).
    pub files: FileSettings,
    /// Extract the text of downloaded attachments for search (§8.6).
    pub extract_text: bool,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            rate: Rate::NORMAL,
            concurrency: 4,
            history: History::Days(180),
            backfill: Backfill::All,
            people: true,
            sweep_interval: Duration::from_secs(30 * 60),
            former_retention: Some(Duration::from_secs(90 * 24 * 60 * 60)),
            files: FileSettings::default(),
            extract_text: true,
        }
    }
}

/// Which chats' history is fetched back to the window (§8.5 "Channels to backfill"). The
/// newest page of every chat is fetched either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backfill {
    #[default]
    All,
    /// Favourites, direct and group messages, and the chat on screen.
    FavoritesAndDirect,
}

/// What to do with the cache of a server that was reset or reinstalled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerChange {
    /// Move the old data aside (`<dir>.archived-<unix seconds>`) and start an empty cache.
    ArchiveAndStartFresh,
    /// Merge into the old data (the server was restored from a backup, say).
    KeepCache,
}

/// The history backfill window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    /// The newest page of each channel only.
    Off,
    Days(u32),
    All,
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Where local history starts for a window (ms, at `now`): what is older is pruned
/// (MatterLite.md §8.3). None for all history; `now` for the newest messages only (each chat
/// keeps its newest page whatever the window).
pub fn history_cutoff(history: History, now: i64) -> Option<i64> {
    match history {
        History::Off => Some(now),
        History::Days(days) => Some(now - i64::from(days) * DAY_MS),
        History::All => None,
    }
}

/// How many cached messages a window would remove ([`Store::prune_plan`]): the count the
/// Offline & sync page asks about before shrinking the window.
pub fn prune_count(store: &Store, history: History, now: i64) -> usize {
    history_cutoff(history, now).map_or(0, |before| {
        store.prune_plan(before, bootstrap::PAGE as usize).len()
    })
}

/// Progress of the eager sync, for the status indicator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncStatus {
    pub queued: usize,
    pub running: usize,
    /// Jobs finished this session.
    pub done: usize,
    /// Channels whose history doesn't cover the window yet.
    pub backfilling: usize,
    pub paused: bool,
    /// Attachments waiting to download, and downloading.
    pub files_queued: usize,
    pub files_running: usize,
    /// Downloaded attachments waiting for text extraction, and being extracted.
    pub texts_queued: usize,
}

impl EngineConfig {
    pub fn new(server: ServerUrl, token: SessionToken, servers_dir: PathBuf) -> Self {
        Self {
            server,
            token,
            user_id: None,
            servers_dir,
            user_agent: mm_api::default_user_agent(),
            status_interval: Duration::from_secs(60),
            save_interval: Duration::from_secs(30),
            sync: SyncSettings::default(),
            sense: true,
            sense_models: None,
            sense_modes: SenseModes::default(),
            sense_llm: None,
            offline: false,
            access_token: false,
        }
    }
}

/// What the UI asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// The channel on screen: loads its posts if needed and marks it read while the window is
    /// focused. Answered with [`Event::ChannelOpened`].
    OpenChannel(ChannelId),
    /// No channel on screen.
    CloseChannel,
    /// The window gained or lost focus; posts in the open channel mark it read only while
    /// focused.
    SetFocused(bool),
    /// The account is shown (M8 step 2): its `last_used` time becomes now, which orders the
    /// stored accounts and picks the one shown at the next start.
    MarkShown,
    /// Marks the channel read now, also after it was marked unread by hand (`Esc`).
    MarkRead(ChannelId),
    /// Downloads a profile picture or custom emoji image into the account's folder unless it
    /// is there; answered with [`Event::ImageReady`] (nothing if it fails). Once per session.
    FetchImage(ImageKey),
    /// Downloads a file now (the user opened it), whatever the download settings; answered
    /// with [`Event::FileReady`] (at once when it is on disk) or [`Event::FileFailed`], with
    /// [`Event::FileProgress`] meanwhile.
    OpenFile(Box<mm_model::FileInfo>),
    /// Downloads these files at the user's request ("Download & search remaining"), over
    /// the size limit and automatic-download policy too; then they are indexed.
    DownloadFiles(Vec<mm_model::FileInfo>),
    /// Completes a chat's file list from the server (`files/search`), now.
    ListChatFiles(ChannelId),
    /// Searches files on the server (`files/search`) in one chat or everywhere; answered
    /// with [`Event::FilesFound`]. Found files join the cache.
    SearchFiles {
        query: String,
        channel: Option<ChannelId>,
    },
    /// "Remove from local cache": deletes a file's bytes and its text.
    ForgetFile(Box<mm_model::FileInfo>),
    /// Fetches the thumbnails of these images first (cards on screen); answered with
    /// [`Event::FileThumbnail`].
    FileThumbnails(Vec<mm_model::FileInfo>),
    /// Stops a download the user started; it resumes when opened again.
    CancelFile(mm_model::FileId),
    /// Loads the page before the oldest loaded post of the open stretch.
    LoadOlder(ChannelId),
    /// Loads the page after the newest loaded post, when the loaded stretch doesn't reach the
    /// newest post (after opening at the first unread post).
    LoadNewer(ChannelId),
    /// Loads a chat's history between two times in ms, `from` up to `to` (a day or month of
    /// the History Calendar, ReportedIssues.md CAL-001): pages from the loaded stretch nearest
    /// it, towards it, until none of it is left not loaded. A new one replaces the chat's last.
    LoadSpan {
        channel: ChannelId,
        from: i64,
        to: i64,
    },
    /// Loads the page before a loaded post: a "not loaded" row above it, reached from below.
    LoadBefore {
        channel: ChannelId,
        post: PostId,
    },
    /// Loads `count` posts (at most the server's 200) after a loaded post: a "not loaded" row
    /// below it, reached from above (ReportedIssues.md MAP-001).
    LoadAfter {
        channel: ChannelId,
        post: PostId,
        count: u32,
    },
    /// Loads a whole thread.
    OpenThread(PostId),
    /// Marks a followed thread read now (CRT), as the webapp does while it is on screen.
    MarkThreadRead(PostId),
    /// Pins or unpins a post: shown at once, undone if the server refuses.
    PinPost {
        post: PostId,
        pinned: bool,
    },
    /// Saves a post, or removes it from Saved (the `flagged_post` preference).
    SavePost {
        post: PostId,
        saved: bool,
    },
    /// Marks the chat unread from a post on; with `in_thread` under CRT, the post's thread
    /// instead (the webapp's `markPostAsUnread` by location).
    MarkUnread {
        post: PostId,
        in_thread: bool,
    },
    /// Follows or unfollows a thread (CRT).
    FollowThread {
        root: PostId,
        follow: bool,
    },
    /// Deletes a post; the server's `post_deleted` removes it (with its replies for a root).
    DeletePost(PostId),
    /// Adds or removes my reaction; adding also moves the emoji up in my recently used
    /// ones (`recent_emojis`), as the webapp's `addReaction`.
    React {
        post: PostId,
        emoji: String,
        add: bool,
    },
    /// Loads a post of a chat with the posts around it, so the chat can show it.
    LoadAround {
        channel: ChannelId,
        post: PostId,
    },
    /// Searches a chat's messages on the server (History's "Search older on server"):
    /// `{query} in:{channel}` (`in:@user` for a DM) in the chat's team
    /// (`Store::server_search`). With `files`, the chat's files too (`files/search`): the
    /// messages of the files found join the matches, and the files the cache.
    SearchChannel {
        channel: ChannelId,
        query: String,
        files: bool,
    },
    /// The Search tab: a page of the server-wide message search (`Store::search`), in a
    /// team or (`None`) all my teams. Page 0 starts the search; later pages add to it.
    SearchPosts {
        terms: String,
        team: Option<TeamId>,
        page: u32,
    },
    /// The Search tab's Files: a page of `files/search` (`Store::file_search`), in a team or
    /// all teams; `terms` already carry the type filter's `ext:` terms.
    SearchTabFiles {
        terms: String,
        team: Option<TeamId>,
        page: u32,
    },
    /// Forgets the Search tab's searches.
    ClearSearch,
    /// Runs a slash command (`POST /commands/execute`) in a chat or thread, in the chat's
    /// team (for a DM or GM, my first team); answered with [`Event::CommandDone`].
    ExecuteCommand {
        channel: ChannelId,
        root: PostId,
        command: String,
    },
    /// Sends an interactive dialog's values (`POST /actions/dialogs/submit`), or that it was
    /// cancelled; answered with [`Event::DialogSubmitted`].
    SubmitDialog {
        /// The dialog as it was opened (its url, callback id, state and chat).
        dialog: Box<mm_model::OpenDialogRequest>,
        /// Values by element name: strings, numbers or booleans.
        submission: serde_json::Map<String, serde_json::Value>,
        cancelled: bool,
    },
    /// Closes a DM or GM in the sidebar (`direct_channel_show` / `group_channel_show` set to
    /// false), as the webapp's `/leave` does for them.
    CloseDirectChat(ChannelId),
    /// Asks what to suggest for a command being typed; answered with
    /// [`Event::CommandSuggestions`].
    CommandSuggestions {
        channel: ChannelId,
        root: PostId,
        input: String,
    },
    /// Searches my recent mentions (`Store::mentions`), as the webapp's Recent mentions.
    LoadMentions,
    /// Loads my saved posts (`Store::saved`).
    LoadSaved,
    /// Loads my scheduled posts of a team (`Store::scheduled`).
    LoadScheduled(TeamId),
    /// Schedules a post (`POST /posts/schedule`): the server sends it at `scheduled_at`.
    /// Its text isn't run as a slash command, as in the webapp.
    /// Answered with [`Event::Scheduled`].
    SchedulePost {
        channel: ChannelId,
        /// Empty for a root post.
        root: PostId,
        message: String,
        /// Uploaded with [`Command::UploadFile`].
        files: Vec<mm_model::FileId>,
        scheduled_at: i64,
        /// Sent again every week, keeping its local time in this IANA zone.
        weekly_in: Option<String>,
    },
    /// Deletes a scheduled post, then reloads the team's list.
    DeleteScheduled {
        team: TeamId,
        id: String,
    },
    /// Marks all followed threads of a team read (CRT).
    MarkAllThreadsRead(TeamId),
    /// Loads the earlier versions of my post (`Store::edit_history`).
    LoadEditHistory(PostId),
    /// Gives my post an earlier version's message; the response updates the store.
    RestorePostVersion {
        post: PostId,
        version: PostId,
    },
    /// Changes a post's message (`PUT /posts/{id}/patch`); the response updates the store.
    EditPost {
        post: PostId,
        message: String,
    },
    /// Loads a chat's bookmarks (`Store::bookmarks`; licensed servers).
    LoadBookmarks(ChannelId),
    /// A new link bookmark (`emoji`: a name without colons, or empty).
    AddLinkBookmark {
        channel: ChannelId,
        name: String,
        url: String,
        emoji: String,
    },
    /// A new file bookmark: the file is uploaded for it, then bookmarked under its name.
    AddFileBookmark {
        channel: ChannelId,
        path: PathBuf,
    },
    /// A bookmark's new name, emoji and (for a link) address.
    EditBookmark {
        channel: ChannelId,
        id: String,
        name: String,
        url: Option<String>,
        emoji: String,
    },
    DeleteBookmark {
        channel: ChannelId,
        id: String,
    },
    /// Moves a bookmark to `order`, its new place in the list.
    MoveBookmark {
        channel: ChannelId,
        id: String,
        order: i64,
    },
    /// "Remove link preview" on my post: sets its `remove_link_preview` prop.
    RemoveLinkPreview(PostId),
    /// A button or menu option of a message attachment (`selected` for a menu); answered
    /// with [`Event::PostActionDone`]. The integration updates the post itself.
    PostAction {
        post: PostId,
        action: String,
        cookie: String,
        selected: String,
    },
    SendPost {
        channel: ChannelId,
        /// Empty for a root post.
        root: PostId,
        message: String,
        /// Uploaded with [`Command::UploadFile`]; the pending post shows them.
        files: Vec<mm_model::FileInfo>,
    },
    /// Uploads a file to a chat for a post (`POST /files`); answered with
    /// [`Event::UploadProgress`], then [`Event::Uploaded`] or [`Event::UploadFailed`].
    /// `client_id` names the upload in those events.
    UploadFile {
        channel: ChannelId,
        client_id: String,
        name: String,
        source: UploadSource,
    },
    /// Stops an upload.
    CancelUpload(String),
    /// Moves a channel into a sidebar category of a team (Favorites, or back to Channels or
    /// Direct Messages), saved on the server as the webapp's `addChannelToCategory`.
    MoveToCategory {
        team: TeamId,
        channel: ChannelId,
        category: CategoryId,
    },
    /// Changes some of my notification settings (M9 step 3b): shown at once, saved with
    /// `PUT /users/me/patch`, put back if the server refuses.
    SetNotifyProps(Vec<(String, String)>),
    /// Changes my profile (M9 step 7c): the fields given, saved with `PUT /users/me/patch`
    /// (an email change carries the current `password`); the store has the user as saved.
    PatchProfile(serde_json::Value),
    /// My profile picture from this image file.
    SetProfileImage(std::path::PathBuf),
    /// My profile picture back to the one with my initials.
    RemoveProfileImage,
    /// My sessions and personal access tokens, for the Security page (M9 step 7d); answered
    /// with [`Event::Sessions`] and [`Event::AccessTokens`].
    LoadSecurity,
    /// Changes my password; [`Event::SecurityDone`] when it is changed.
    ChangePassword {
        current: String,
        new: String,
    },
    /// A new MFA secret: [`Event::MfaSecret`].
    GenerateMfa,
    /// Turns MFA on with a code from the new secret, or off (`code` unused).
    SetMfa {
        activate: bool,
        code: String,
    },
    /// Signs one of my sessions out.
    RevokeSession(String),
    /// A new personal access token: [`Event::AccessTokenCreated`], with its text.
    CreateAccessToken(String),
    RevokeAccessToken(String),
    /// Changes some of my notification settings for a channel, the same way.
    SetChannelNotifyProps {
        channel: ChannelId,
        props: Vec<(String, String)>,
    },
    /// Sets my timezone (M9 step 3c), the same way: `PUT /users/me/patch`.
    SetTimezone(std::collections::HashMap<String, String>),
    /// Asks the server for a test notification (`POST /notifications/test`).
    SendTestNotification,
    /// Mutes or unmutes a channel for me (`mark_unread`).
    SetMuted {
        channel: ChannelId,
        muted: bool,
    },
    /// Leaves a channel; the server's events remove it.
    LeaveChannel(ChannelId),
    /// Loads a channel's members (`Store::channel_users`) and their statuses.
    LoadMembers(ChannelId),
    /// Loads a channel's pinned posts (`Store::pinned`).
    LoadPinned(ChannelId),
    /// Saves the unsent text of a composer and its uploaded files in the cache (both empty:
    /// deletes it), and on the server when drafts are synced (M9 step 10a).
    SaveDraft {
        channel: ChannelId,
        /// Empty for the channel's composer.
        root: PostId,
        message: String,
        files: Vec<mm_model::FileInfo>,
    },
    /// Tells the server I'm at the computer (WebSocket `user_update_active_status`, as the
    /// Desktop App does): it sets me Online again after an automatic Away. Dropped while
    /// offline (ReportedIssues.md CHAT-001).
    ReportActive,
    /// Tells the server I'm typing (WebSocket `user_typing`); the caller throttles it to
    /// `TimeBetweenUserTypingUpdatesMilliseconds`. Dropped while offline.
    Typing {
        channel: ChannelId,
        root: PostId,
    },
    /// Sends a failed post again with the same `pending_post_id`.
    RetryPost(String),
    DiscardPost(String),
    /// Pauses the eager sync (user actions still run).
    PauseSync,
    ResumeSync,
    /// Plans the eager sync again now ("Sync now").
    SyncNow,
    /// Settings → Storage (M9 step 4c): deletes the downloaded attachments of a chat, or of
    /// every chat, from this computer. They stay listed and searchable (`evicted`) and are
    /// downloaded again when opened. Answered with [`Event::StorageChanged`].
    ClearAttachments(Option<ChannelId>),
    /// Settings → Storage: deletes every cached message (pending ones stay) and fetches the
    /// history again as the sync settings say. Answered with [`Event::StorageChanged`].
    ClearHistory,
    /// New Offline & sync settings (M9 step 4a), applied at once: a wider window or looser
    /// download limits fetch what they now allow, a smaller quota evicts files.
    SetSync(SyncSettings),
    /// Reconnects the WebSocket at once instead of waiting for the next retry ("Retry now").
    ReconnectNow,
    /// The answer to [`Event::ServerChanged`].
    ResolveServerChange(ServerChange),
    /// Collapses or expands a sidebar category; saved to the server as the webapp does, so
    /// other devices follow.
    SetCategoryCollapsed {
        team: TeamId,
        category: CategoryId,
        collapsed: bool,
    },
    /// Saves my preferences (M9 step 3): shown at once, put back if the server refuses. The
    /// user id is filled in.
    SavePreferences(Vec<mm_model::Preference>),
    /// An emoji picked for a message: it moves up in my recently used ones (`recent_emojis`),
    /// as a reaction's does (ReportedIssues.md COMP-003).
    UseEmoji(String),
    /// Saves a piece of UI state in the account's cache (`kv`, key prefixed with
    /// [`UI_STATE_PREFIX`]); read back with [`mm_cache::ui_state`].
    SetUiState {
        key: String,
        value: Option<String>,
    },
    /// Analyses a chat again from scratch (MatterLite-Sense.md §11.2); answered with
    /// [`Event::SenseUpdated`].
    SenseReanalyse(ChannelId),
    /// Changes the user's corrections of a chat's topics (MatterLite-Sense.md §5.2); the chat
    /// is analysed again with them.
    SenseCorrect {
        channel: ChannelId,
        change: SenseChange,
    },
    /// Asks the language model for labels for a chat's catch-all segments; answered with
    /// [`Event::SenseSuggestions`] (MatterLite-Sense.md §7).
    SenseSuggest(ChannelId),
    /// Sets up the language model for Sense (none: off); the chats are shown with its answers
    /// and the open questions asked (MatterLite-Sense.md §10).
    SenseLlm(Option<LlmSetup>),
    /// Sets every chat's mode (M9 step 2): chats turned off lose their analysis, the others
    /// are analysed again where the level changed.
    SenseModes(SenseModes),
    /// Replaces a chat's label set (none: discovered topics again); the chat is relabelled,
    /// its segments stay (MatterLite-Sense.md §7).
    SenseLabels {
        channel: ChannelId,
        labels: Option<mm_sense::LabelSet>,
    },
    /// Logs out (`POST /users/logout`) and stops. The local data stays unless `delete_data`
    /// (MatterLite.md §8.7); the token is the caller's to forget.
    Logout {
        delete_data: bool,
    },
    /// Saves state, closes the WebSocket and the cache, and ends the engine.
    Shutdown,
}

/// What an upload sends.
#[derive(Clone, PartialEq, Eq)]
pub enum UploadSource {
    /// A file on disk, read when the upload starts.
    Path(PathBuf),
    /// Bytes at hand (a pasted image, text sent as a file).
    Bytes(Vec<u8>),
}

impl std::fmt::Debug for UploadSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path(path) => f.debug_tuple("Path").field(path).finish(),
            Self::Bytes(bytes) => write!(f, "Bytes({} bytes)", bytes.len()),
        }
    }
}

/// What the engine reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The store was filled from the cache; it's shown as stale until [`Event::Ready`].
    Hydrated,
    /// A draft was saved or deleted in another app (synced drafts): `message` and `files`
    /// empty when it's gone.
    DraftChanged {
        channel: ChannelId,
        /// Empty for the channel's composer.
        root: PostId,
        message: String,
        files: Vec<mm_model::FileInfo>,
    },
    /// The cache file was damaged and moved aside; it is refilled from the server.
    CacheMovedAside(PathBuf),
    /// The store is current: after the bootstrap, or `resumed` from the saved WebSocket
    /// session without a bootstrap.
    Ready {
        resumed: bool,
    },
    /// The server lost the event stream mid-session (restart, long outage); the bootstrap and
    /// catch-up ran again and the store is current.
    Resynced,
    /// The server's `DiagnosticId` differs from the cached one: it was reinstalled or reset
    /// (MatterLite.md §8.7). The engine waits for [`Command::ResolveServerChange`] before it
    /// syncs anything into the cache.
    ServerChanged,
    /// The account's data directory (`<servers_dir>/<account_id>`), for reading its cache
    /// (`mm_cache::open_reader`: search, former chats).
    CacheOpened(PathBuf),
    Changed(Vec<StoreDelta>),
    /// `last_viewed_at` as it was when the channel was opened, for the "new messages" line.
    ChannelOpened {
        channel: ChannelId,
        last_viewed_at: i64,
    },
    /// An image asked for with [`Command::FetchImage`] is at [`ImageKey::path`].
    ImageReady(ImageKey),
    /// An image's thumbnail and preview are at `files::thumbnail_path` and `preview_path`.
    FileThumbnail(mm_model::FileId),
    /// A file is downloaded.
    FileReady {
        id: mm_model::FileId,
        path: PathBuf,
    },
    /// Bytes of a file the user is waiting for, and its size when known.
    FileProgress {
        id: mm_model::FileId,
        done: u64,
        total: Option<u64>,
    },
    /// A file the user opened can't be downloaded.
    /// A file's text went into the content index (or was found to have none).
    FileIndexed(mm_model::FileId),
    /// A chat's whole file list is in the cache.
    ChatFilesListed(ChannelId),
    /// A [`Command::PostAction`] ran, or why it failed.
    PostActionDone {
        post: PostId,
        action: String,
        result: Result<(), String>,
    },
    /// A [`Command::SchedulePost`] was saved for this time, or why not.
    Scheduled {
        channel: ChannelId,
        root: PostId,
        result: Result<i64, String>,
    },
    /// A [`Command::ExecuteCommand`] ran (its text, if any, arrives as a post), or why not.
    CommandDone {
        channel: ChannelId,
        root: PostId,
        command: String,
        result: Result<mm_model::CommandResponse, CommandError>,
    },
    /// An integration's dialog to show: its trigger is the one a command or a message button
    /// of mine answered with last (the webapp's `dialogTriggerId`).
    OpenDialog(Box<mm_model::OpenDialogRequest>),
    /// The server's answer to a [`Command::SubmitDialog`] (errors to show, or none: done), or
    /// why it failed.
    DialogSubmitted {
        callback_id: String,
        result: Result<mm_model::SubmitDialogResponse, String>,
    },
    /// The suggestions for `input` (empty when there are none or the request failed).
    CommandSuggestions {
        channel: ChannelId,
        input: String,
        suggestions: Vec<mm_model::AutocompleteSuggestion>,
    },
    /// What a [`Command::SearchFiles`] found.
    FilesFound {
        query: String,
        result: Result<Vec<mm_model::FileInfo>, String>,
    },
    FileFailed {
        id: mm_model::FileId,
        error: String,
    },
    /// Bytes of an upload sent so far, of its size.
    UploadProgress {
        client_id: String,
        done: u64,
        total: u64,
    },
    /// An upload is on the server: its `FileInfo` goes with the post.
    Uploaded {
        client_id: String,
        info: Box<mm_model::FileInfo>,
    },
    UploadFailed {
        client_id: String,
        error: String,
    },
    /// A new post gives me a desktop notification (`mm_store::Store::notification`); the UI
    /// still skips it when the window is focused on its chat or thread, unless it's forced.
    Notify(Box<mm_store::Notification>),
    /// A chat's topic analysis changed: read it with [`EngineHandle::sense`].
    SenseUpdated {
        channel: ChannelId,
    },
    /// Labels the language model proposes for a chat's catch-all segments
    /// ([`Command::SenseSuggest`]), or why there are none.
    SenseSuggestions {
        channel: ChannelId,
        result: Result<Vec<mm_sense::llm::Suggestion>, String>,
    },
    /// A chat's questions to the language model still open, or why the model was paused.
    SenseLlm {
        channel: ChannelId,
        open: usize,
        error: Option<String>,
    },
    /// A chat's messages are being embedded: `done` of its `total` messages have their
    /// vectors (`done == total` when it finished).
    SenseProgress {
        channel: ChannelId,
        done: usize,
        total: usize,
    },
    Connection(ConnectionState),
    /// The eager sync's progress (at most every half second, and when it goes idle).
    Sync(SyncStatus),
    /// The session expired or was revoked: log in again. The data stays.
    LoggedOut,
    /// A command or a request failed.
    Error(String),
    /// What the account keeps on disk changed ([`Command::ClearAttachments`],
    /// [`Command::ClearHistory`]): written, so it can be measured again.
    StorageChanged,
    /// My sessions (M9 step 7d), without personal access tokens' ones.
    Sessions(Vec<mm_model::UserSession>),
    /// My personal access tokens; `None`: not allowed (off on the server, or no permission).
    AccessTokens(Option<Vec<mm_model::UserAccessToken>>),
    /// A new MFA secret to confirm with a code.
    MfaSecret(mm_model::MfaSecret),
    /// A token just made: the one time its text is known.
    AccessTokenCreated(mm_model::CreatedAccessToken),
    /// A security change went through: what to say.
    SecurityDone(String),
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Online,
    Offline { retry_in: Duration },
}

/// Controls a running engine.
pub struct EngineHandle {
    commands: Sender<Command>,
    events: Receiver<Event>,
    store: SharedStore,
    sense: SharedSense,
    thread: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn send(&self, command: Command) {
        let _ = self.commands.try_send(command);
    }

    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    pub fn store(&self) -> &SharedStore {
        &self.store
    }

    /// Every chat's topic analysis (MatterLite-Sense.md), filled in the background.
    pub fn sense(&self) -> &SharedSense {
        &self.sense
    }

    /// Stops the engine and waits for it (state saved, cache flushed).
    pub fn shutdown(mut self) {
        let _ = self.commands.try_send(Command::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = self.commands.try_send(Command::Shutdown);
            let _ = thread.join();
        }
    }
}

/// Starts the engine on its own thread.
pub fn start(config: EngineConfig) -> EngineHandle {
    let (command_tx, command_rx) = async_channel::unbounded();
    let (event_tx, event_rx) = async_channel::unbounded();
    let store = SharedStore::default();
    let shared = store.clone();
    let sense = SharedSense::default();
    let sense_results = sense.clone();
    let thread = std::thread::Builder::new()
        .name("sync engine".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            runtime.block_on(engine::run(
                config,
                shared,
                sense_results,
                command_rx,
                event_tx.clone(),
            ));
            let _ = event_tx.try_send(Event::Stopped);
        })
        .expect("sync engine thread");
    EngineHandle {
        commands: command_tx,
        events: event_rx,
        store,
        sense,
        thread: Some(thread),
    }
}

/// Why a slash command didn't run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandError {
    /// What to tell the user (the server's message).
    pub message: String,
    /// No command has this trigger: the webapp then sends the text as a message if the user
    /// submits it again.
    pub not_found: bool,
}
