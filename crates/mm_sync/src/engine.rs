// SPDX-License-Identifier: AGPL-3.0-only

//! The engine loop: startup, then commands, WebSocket outputs and timers.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_channel::{Receiver, Sender};
use mm_api::{ApiError, Client, ClientOptions, NewPost, PostsQuery};
use mm_cache::{Cache, Op, OutboxEntry, Writer, account_id, kv, metadata_ops, ops_for};
use mm_model::ws::{Broadcast, WsEvent};
use mm_model::{
    CategoryId, ChannelId, ChannelType, Post, PostId, Preference, ServerVersion, TeamId, User,
    UserId,
};
use mm_store::{PageRequest, StoreDelta, dm_partner};
use mm_ws::{ResumeState, WsConfig, WsHandle, WsOutput};
use serde_json::json;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep, timeout};

use crate::bootstrap::{self, PAGE};
use crate::files::{self, Kind};
use crate::images::{self, ImageKey};
use crate::limiter::Limiter;
use crate::scheduler::{self, Context, Job, Outcome, Priority, Queue, USER_BATCH};
use crate::sense::{self, SenseWorker};
use crate::{
    Command, ConnectionState, EngineConfig, Event, History, ServerChange, SharedSense, SharedStore,
    SyncSettings, SyncStatus, UI_STATE_PREFIX,
};

/// Pruning this many messages or more vacuums the cache file (MatterLite.md §8.3).
const VACUUM_AFTER: usize = 2000;

/// Posts per page of the Activity lists (the webapp asks for 20 mentions, 60 saved).
const ACTIVITY_PAGE: u32 = 60;
/// Results of History's server search.
const SEARCH_PAGE: u32 = 100;
/// The Search tab's page (the webapp's `WEBAPP_SEARCH_PER_PAGE`).
const SEARCH_TAB_PAGE: u32 = 20;
/// Messages fetched for the files a chat's server search found (History's 📎 scope).
const FILE_POSTS: usize = 200;
/// How long a resumed connection may take to be confirmed before the engine bootstraps anyway.
const RESUME_WAIT: Duration = Duration::from_secs(10);
/// Unconfirmed WebSocket connections in a row before the token is checked over REST (the
/// server accepts any token on the upgrade and drops the socket later, WebApp.md §7.2).
const UNCONFIRMED_BEFORE_CHECK: u32 = 3;
/// Members listed in the Channel tab (the first page of `GET /users?in_channel`).
const MEMBERS_PAGE: u32 = 200;
/// The most posts the server sends in one page (`per_page`).
const MAX_PER_PAGE: u32 = 200;
/// A failing job is tried this often before it's dropped.
const JOB_ATTEMPTS: u32 = 3;
/// `Event::Sync` at most this often (and when the sync goes idle).
const STATUS_EVERY: Duration = Duration::from_millis(500);
/// How often the attachment queue is topped up from the cache.
const FILES_EVERY: Duration = Duration::from_secs(2);
/// Progress of an interactive download at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(200);
/// The server recognises a resend by `pending_post_id` only this long
/// (`pendingPostIDsCacheTTL` in `server/channels/app/post.go`).
const PENDING_DEDUPE_MS: i64 = 30_000;

/// Results of work done off the loop.
enum Internal {
    /// A file bookmark was made (its file uploaded first), or why not.
    BookmarkMade(Result<Box<mm_model::ChannelBookmark>, String>),
    PostSent {
        pending: String,
        result: Result<Box<Post>, ApiError>,
    },
    JobDone {
        priority: Priority,
        job: Job,
        result: Result<Outcome, ApiError>,
    },
    ImageSaved {
        key: ImageKey,
        result: Result<(), String>,
    },
    Stats(Result<mm_model::ChannelStats, ApiError>),
    FileDone(Box<files::Finished>),
    FileProgress {
        id: mm_model::FileId,
        done: u64,
        total: Option<u64>,
    },
    /// The folders the sweep deleted.
    FilesSwept(usize),
    /// Collapsed Reply Threads was turned on or off: the timelines are loaded again.
    CrtChanged,
    /// A file's text extraction ended.
    Extracted {
        id: mm_model::FileId,
        extracted: Box<ml_extract::Extracted>,
    },
    UploadProgress {
        client_id: String,
        done: u64,
        total: u64,
    },
    UploadDone {
        client_id: String,
        result: Result<Box<mm_model::FileInfo>, String>,
    },
    /// A draft (or its deletion) went to the server as saved at `updated_at`, or why not.
    DraftSent {
        key: drafts::Key,
        updated_at: i64,
        synced: bool,
        error: Option<ApiError>,
    },
}

struct Engine {
    config: EngineConfig,
    client: Client,
    store: SharedStore,
    events: Sender<Event>,
    writer: Option<Writer>,
    ws: Option<WsHandle>,
    internal_tx: Sender<Internal>,
    /// The channel on screen and whether the window has focus.
    open_channel: Option<ChannelId>,
    focused: bool,
    online: bool,
    unconfirmed: u32,
    config_hash: Option<String>,
    /// DM/GM show preferences already sent this session.
    show_preferences_sent: HashSet<(String, String)>,
    /// The trigger a command or message button answered with last: only a dialog for it opens.
    dialog_trigger: Option<String>,
    /// A dialog that came before its trigger (the event can beat the REST answer).
    early_dialog: Option<Box<mm_model::OpenDialogRequest>>,
    /// Posts being sent or failed, as in the cache's outbox.
    unsent: HashMap<String, OutboxEntry>,
    /// `<servers_dir>/<account_id>`, once the cache is open.
    account_dir: Option<PathBuf>,
    /// `Some(delete_data)` after a logout command.
    logout: Option<bool>,
    /// The last saved `synced_through` (ms).
    last_saved_sync: i64,
    /// The `seq` of the last event the engine applied (or dropped as covered by a sync), so
    /// the saved resume state never skips an event that was received but not yet applied.
    applied_seq: Option<i64>,
    // The eager sync.
    limiter: Limiter,
    queue: Queue,
    running: usize,
    /// The spans of history being loaded, by chat (`Command::LoadSpan`).
    spans: HashMap<ChannelId, crate::span::SpanLoad>,
    jobs_done: usize,
    job_attempts: HashMap<String, u32>,
    sync_paused: bool,
    last_status: Instant,
    /// When the last `since` sweep (or the catch-up) ran.
    last_sweep: i64,
    /// When profiles were last refreshed (`POST /users/ids?since=`).
    users_synced_at: Option<i64>,
    /// Images asked for this session (downloading, saved or failed): each is fetched once.
    images: HashSet<ImageKey>,
    /// Fetches web images when the server has no image proxy: no token, no cookies.
    web: reqwest::Client,
    /// Attachments to download (§8.6).
    files: files::Queue,
    /// Reads the files table, once the cache is open.
    files_reader: Option<mm_cache::Reader>,
    /// Pending files in the cache at the last refill.
    files_pending: usize,
    /// Text extraction of downloaded files.
    texts: crate::texts::Texts,
    /// Uploads running, by client id.
    uploads: HashMap<String, tokio::task::AbortHandle>,
    /// The files of posts being sent, by pending id, for their pending copies.
    pending_files: HashMap<String, Vec<mm_model::FileInfo>>,
    /// Topic analysis (MatterLite-Sense.md §11.3), once the cache is open.
    sense: Option<SenseWorker>,
    sense_results: SharedSense,
    stopping: bool,
    /// Commands that came before the server first answered ([`Engine::check_token`]).
    deferred: Vec<Command>,
    /// The drafts in the cache (M9 step 10a).
    drafts: HashMap<drafts::Key, drafts::Local>,
    /// Drafts are compared with the server's from the end of the start on.
    drafts_ready: bool,
    /// Drafts were synced at the last check (to sync them when that turns on).
    drafts_on: bool,
    /// The connection was lost: drafts are compared again once it's back.
    drafts_stale: bool,
}

#[path = "drafts.rs"]
mod drafts;

/// The files kept with a draft in the cache (`mm_cache::Draft::extra`).
pub fn draft_files(extra: &str) -> Vec<mm_model::FileInfo> {
    drafts::Extra::parse(extra).files
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

pub(crate) async fn run(
    config: EngineConfig,
    store: SharedStore,
    sense_results: SharedSense,
    commands: Receiver<Command>,
    events: Sender<Event>,
) {
    let client = match Client::new(
        config.server.clone(),
        ClientOptions {
            user_agent: config.user_agent.clone(),
            ..ClientOptions::default()
        },
    ) {
        Ok(client) => client.with_token(config.token.clone()),
        Err(error) => {
            let _ = events.send(Event::Error(error.to_string())).await;
            return;
        }
    };
    let (internal_tx, internal_rx) = async_channel::unbounded();
    let limiter = Limiter::new(config.sync.rate);
    let mut engine = Engine {
        config,
        client,
        store,
        events,
        writer: None,
        ws: None,
        internal_tx,
        open_channel: None,
        focused: true,
        online: false,
        unconfirmed: 0,
        config_hash: None,
        show_preferences_sent: HashSet::new(),
        dialog_trigger: None,
        early_dialog: None,
        unsent: HashMap::new(),
        account_dir: None,
        logout: None,
        last_saved_sync: 0,
        applied_seq: None,
        limiter,
        queue: Queue::default(),
        running: 0,
        spans: HashMap::new(),
        jobs_done: 0,
        job_attempts: HashMap::new(),
        sync_paused: false,
        last_status: Instant::now(),
        last_sweep: now_ms(),
        users_synced_at: None,
        images: HashSet::new(),
        web: reqwest::Client::builder()
            .user_agent("MatterLite")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default(),
        files: files::Queue::default(),
        files_reader: None,
        files_pending: 0,
        texts: crate::texts::Texts::default(),
        uploads: HashMap::new(),
        pending_files: HashMap::new(),
        sense: None,
        sense_results,
        stopping: false,
        deferred: Vec::new(),
        drafts: HashMap::new(),
        drafts_ready: false,
        drafts_on: false,
        drafts_stale: false,
    };
    if engine.config.offline {
        engine.run_offline(&commands).await;
        engine.stop().await;
        return;
    }
    let Some(ws_output) = engine.start(&commands).await else {
        engine.stop().await;
        return;
    };
    engine.main_loop(&commands, &ws_output, &internal_rx).await;
    engine.stop().await;
}

/// Waits for `future` while watching the commands: a shutdown (or the handle gone) ends the
/// wait at once with `None`, dropping `future`. The other commands that come meanwhile are
/// kept in `deferred`, in order, for when the engine can run them; typing notices, which are
/// only worth sending at once, are dropped.
async fn unless_shutdown<T>(
    commands: &Receiver<Command>,
    deferred: &mut Vec<Command>,
    future: impl Future<Output = T>,
) -> Option<T> {
    tokio::pin!(future);
    loop {
        tokio::select! {
            result = &mut future => return Some(result),
            command = commands.recv() => match command {
                Ok(Command::Shutdown) | Err(_) => return None,
                Ok(Command::Typing { .. }) => {}
                Ok(command) => deferred.push(command),
            },
        }
    }
}

impl Engine {
    async fn emit(&self, event: Event) {
        let _ = self.events.send(event).await;
    }

    async fn emit_changes(&mut self, deltas: Vec<StoreDelta>) {
        if deltas.is_empty() {
            return;
        }
        if deltas.contains(&StoreDelta::CrtChanged) {
            let _ = self.internal_tx.try_send(Internal::CrtChanged);
        }
        if let Some(sense) = &self.sense {
            let (changed, removed) =
                sense_changes(&self.store.read().expect("store lock"), &deltas);
            if !changed.is_empty() {
                sense.send(sense::Request::Changed(changed));
            }
            if !removed.is_empty() {
                sense.send(sense::Request::Removed(removed));
            }
        }
        if self.files_reader.is_some() && !self.config.offline {
            let store = self.store.read().expect("store lock");
            let new: Vec<mm_model::FileInfo> = deltas
                .iter()
                .filter_map(|delta| match delta {
                    StoreDelta::PostsChanged(ids) => Some(ids),
                    _ => None,
                })
                .flatten()
                .filter(|id| !store.pending.contains_key(id.as_str()))
                .filter_map(|id| store.posts.get(id))
                .filter_map(|post| post.metadata.as_ref())
                .flat_map(|metadata| metadata.files.iter().cloned())
                .filter(|file| file.delete_at == 0)
                .collect();
            drop(store);
            self.files.push_new(new);
        }
        if let Some(writer) = &self.writer {
            let mut ops = ops_for(&self.store.read().expect("store lock"), &deltas);
            if self.config.sync.former_retention == Some(Duration::ZERO) {
                ops.extend(deltas.iter().filter_map(|delta| match delta {
                    StoreDelta::ChannelRemoved(channel) => Some(Op::PurgeChannel(channel.clone())),
                    _ => None,
                }));
            }
            if let Err(error) = writer.send(ops) {
                log::error!("cache: {error}");
            }
        }
        self.emit(Event::Changed(deltas)).await;
    }

    /// Startup up to `Ready`. Returns the WebSocket outputs, or `None` when the engine must
    /// stop (logged out, shut down).
    async fn start(&mut self, commands: &Receiver<Command>) -> Option<Receiver<WsOutput>> {
        // 1. The cache, if the account is known: draw before any request.
        let mut cache = None;
        if let Some(user) = self.config.user_id.clone() {
            cache = self.open_cache(&user).await;
        }

        // 2. The token, retried while the network is down.
        let Some(me) = self.check_token(commands).await else {
            self.save_deferred_ui_state(cache.as_mut());
            return None;
        };
        if self.store.read().expect("store lock").me != me.id {
            // Another user than the cached one, or no cache yet.
            *self.store.write().expect("store lock") = mm_store::Store::new(me.clone());
            cache = None;
        }
        if cache.is_none() {
            cache = self.open_cache(&me.id).await;
        }
        let mut resume = None;
        let mut synced_through = None;
        let mut diagnostic_id = None;
        if let Some(cache) = cache.as_mut() {
            resume = cache
                .get_kv(kv::WS_RESUME)
                .ok()
                .flatten()
                .and_then(|text| parse_resume(&text));
            synced_through = cache
                .get_kv(kv::SYNCED_THROUGH)
                .ok()
                .flatten()
                .and_then(|text| text.parse::<i64>().ok());
            diagnostic_id = cache.get_kv(kv::DIAGNOSTIC_ID).ok().flatten();
            self.users_synced_at = cache
                .get_kv(kv::USERS_SYNCED_AT)
                .ok()
                .flatten()
                .and_then(|text| text.parse::<i64>().ok());
        }

        // 3. A reset server: ask before syncing into the old data.
        let mut cache_kept = true;
        let diagnostic_id = match self.server_identity_changed(diagnostic_id.as_deref()).await {
            Some(true) => match self.ask_server_change(commands).await? {
                ServerChange::KeepCache => None,
                ServerChange::ArchiveAndStartFresh => {
                    drop(cache.take());
                    self.archive_account().await;
                    *self.store.write().expect("store lock") = mm_store::Store::new(me.clone());
                    cache = self.open_cache(&me.id).await;
                    cache_kept = false;
                    None
                }
            },
            _ => diagnostic_id,
        };
        if !cache_kept {
            resume = None;
            synced_through = None;
        }

        self.last_saved_sync = synced_through.unwrap_or(0);
        let mut outbox = Vec::new();
        let mut expired = Vec::new();
        if let Some(cache) = cache.as_mut() {
            outbox = cache.outbox().unwrap_or_else(|error| {
                log::error!("outbox: {error}");
                Vec::new()
            });
            if let Some(retention) = self.config.sync.former_retention {
                let before = now_ms() - retention.as_millis() as i64;
                expired = cache.expired_former_chats(before).unwrap_or_default();
            }
        }
        self.use_cache(cache);
        if let Some(writer) = &self.writer {
            let mut ops: Vec<Op> = expired.into_iter().map(Op::PurgeChannel).collect();
            ops.push(Op::Kv(
                kv::LOGIN.into(),
                self.config
                    .access_token
                    .then(|| kv::LOGIN_ACCESS_TOKEN.to_owned()),
            ));
            let _ = writer.send(ops);
        }
        // History older than the window goes, with what was loaded beyond it last time.
        self.prune_history().await;
        self.restore_outbox(outbox).await;

        // 3. Resume the saved event stream, or bootstrap.
        let has_cache = !self.store.read().expect("store lock").channels.is_empty();
        let (ws, output) = self.connect_ws(resume.filter(|_| has_cache));
        self.ws = Some(ws);
        self.emit(Event::Connection(ConnectionState::Connecting))
            .await;
        let mut resumed = false;
        if has_cache
            && cache_kept
            && self
                .ws
                .as_ref()
                .is_some_and(|ws| !ws.resume_state().connection_id.is_empty())
        {
            resumed = self.wait_for_resume(&output).await?;
        }
        if !resumed {
            self.full_sync(commands, &output, synced_through).await?;
            self.check_server_identity(diagnostic_id).await;
        }
        self.emit(Event::Ready { resumed }).await;
        self.last_sweep = if resumed {
            self.last_saved_sync
        } else {
            now_ms()
        };
        self.plan_eager();
        self.resend_outbox().await;
        self.drafts_ready = true;
        self.drafts_on = self.syncs_drafts();
        self.sync_drafts().await;
        self.sync_scheduled().await;
        Some(output)
    }

    /// The cache's writer, and the Sense worker with the stored results (after the cache is
    /// open and hydrated).
    fn use_cache(&mut self, mut cache: Option<Cache>) {
        let mut sense_load = (
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        );
        if self.config.sense
            && let Some(cache) = cache.as_mut()
        {
            sense_load = (
                cache.sense_chats().unwrap_or_else(|error| {
                    log::error!("sense results: {error}");
                    HashMap::new()
                }),
                cache.sense_corrections().unwrap_or_else(|error| {
                    log::error!("sense corrections: {error}");
                    HashMap::new()
                }),
                cache.sense_labels().unwrap_or_else(|error| {
                    log::error!("sense labels: {error}");
                    HashMap::new()
                }),
                match &self.config.sense_models {
                    Some(_) => cache
                        .sense_vectors(mm_sense::embedding::MODEL_ID)
                        .unwrap_or_else(|error| {
                            log::error!("sense vectors: {error}");
                            HashMap::new()
                        }),
                    None => HashMap::new(),
                },
                cache.sense_llm_answers().unwrap_or_else(|error| {
                    log::error!("sense answers: {error}");
                    HashMap::new()
                }),
            );
        }
        if cache.is_some()
            && let Some(dir) = &self.account_dir
        {
            self.drafts = drafts::load(mm_cache::drafts(dir));
        }
        if let Some(cache) = cache {
            match cache.into_writer() {
                Ok(writer) => self.writer = Some(writer),
                Err(error) => log::error!("cache writer: {error}"),
            }
            if let Some(dir) = &self.account_dir {
                match mm_cache::open_reader(&dir.join("cache.sqlite")) {
                    Ok(reader) => self.files_reader = Some(reader),
                    Err(error) => log::error!("files reader: {error}"),
                }
            }
            self.sweep_files();
            self.pump_texts();
        }
        if self.config.sense {
            let worker = SenseWorker::start(
                self.store.clone(),
                self.sense_results.clone(),
                self.writer.clone(),
                self.events.clone(),
                self.account_dir.as_ref().map(|dir| dir.join("sense.json")),
                self.config
                    .sense_models
                    .clone()
                    .map(|dir| -> sense::EmbedderLoader {
                        Box::new(move || {
                            // Half the cores at most; more threads don't help one message at a
                            // time (M5 step 8).
                            let threads = std::thread::available_parallelism()
                                .map_or(1, |n| (n.get() / 2).clamp(1, 2));
                            mm_sense::embedding::Embedder::load(&dir, threads)
                                .map(|e| Box::new(e) as Box<dyn mm_sense::embedding::TextEmbedder>)
                        })
                    }),
                self.config.sense_modes.clone(),
            );
            let (stored, corrections, labels, vectors, answers) = sense_load;
            worker.send(sense::Request::Load {
                stored,
                corrections,
                labels,
                vectors,
                answers,
            });
            // Never in offline mode: it sends nothing anywhere.
            if !self.config.offline {
                worker.send(sense::Request::Llm(self.config.sense_llm.clone()));
            }
            if let Some(open) = &self.open_channel {
                worker.send(sense::Request::Active(Some(open.clone())));
            }
            self.sense = Some(worker);
        }
    }

    /// Offline ([`EngineConfig::offline`]): the cached account as it is, no requests. Local
    /// commands work (opening chats, Sense, UI state); the others are dropped.
    async fn run_offline(&mut self, commands: &Receiver<Command>) {
        let Some(user) = self.config.user_id.clone() else {
            log::error!("offline: the account isn't known, so there is no cache to show");
            self.emit(Event::Error(
                "Offline: no cached data for this account".into(),
            ))
            .await;
            return;
        };
        log::info!("offline: showing the cache only; nothing is sent to the server");
        let cache = self.open_cache(&user).await;
        self.use_cache(cache);
        self.emit(Event::Connection(ConnectionState::Offline {
            retry_in: Duration::from_secs(24 * 3600),
        }))
        .await;
        while let Ok(command) = commands.recv().await {
            match command {
                Command::Shutdown => break,
                Command::Logout { delete_data } => {
                    self.logout = Some(delete_data);
                    self.emit(Event::LoggedOut).await;
                    break;
                }
                Command::OpenChannel(channel) => {
                    self.open_channel = Some(channel.clone());
                    if let Some(sense) = &self.sense {
                        sense.send(sense::Request::Active(Some(channel.clone())));
                    }
                    let last_viewed_at = self
                        .store
                        .read()
                        .expect("store lock")
                        .channel_members
                        .get(&channel)
                        .map_or(0, |member| member.last_viewed_at);
                    self.emit(Event::ChannelOpened {
                        channel,
                        last_viewed_at,
                    })
                    .await;
                }
                command @ (Command::CloseChannel
                | Command::SenseReanalyse(_)
                | Command::SenseCorrect { .. }
                | Command::SenseLabels { .. }
                | Command::SenseModes(_)
                | Command::SetUiState { .. }
                | Command::SetSync(_)
                | Command::SaveDraft { .. }
                | Command::MarkShown) => self.on_command(command).await,
                // Downloaded files open; the others are refused.
                Command::OpenFile(info) => self.open_file(*info).await,
                _ => log::debug!("offline: a command for the server was dropped"),
            }
        }
    }

    /// Compares the server's `DiagnosticId` with the cached one. `None` if either is unknown.
    async fn server_identity_changed(&self, cached: Option<&str>) -> Option<bool> {
        let cached = cached.filter(|id| !id.is_empty())?;
        self.limiter.acquire().await;
        let config = self.client.client_config().await.ok()?;
        let current = config.get("DiagnosticId").filter(|id| !id.is_empty())?;
        Some(current != cached)
    }

    /// Reports `ServerChanged` and waits for the answer (or a shutdown).
    async fn ask_server_change(&mut self, commands: &Receiver<Command>) -> Option<ServerChange> {
        self.emit(Event::ServerChanged).await;
        loop {
            match commands.recv().await {
                Ok(Command::ResolveServerChange(answer)) => return Some(answer),
                Ok(Command::Shutdown) | Err(_) => return None,
                Ok(Command::Logout { delete_data }) => {
                    self.logout = Some(delete_data);
                    if !self.config.access_token {
                        let _ = self.client.logout().await;
                    }
                    self.emit(Event::LoggedOut).await;
                    return None;
                }
                // Nothing else can run before the cache question is settled.
                Ok(_) => {}
            }
        }
    }

    /// Moves the account directory aside as an archive.
    async fn archive_account(&mut self) {
        let Some(dir) = self.account_dir.take() else {
            return;
        };
        let seconds = now_ms() / 1000;
        let archive = PathBuf::from(format!("{}.archived-{seconds}", dir.display()));
        match std::fs::rename(&dir, &archive) {
            Ok(()) => log::info!("archived {} to {}", dir.display(), archive.display()),
            Err(error) => {
                log::error!("archiving {}: {error}", dir.display());
                self.emit(Event::Error(format!(
                    "could not archive the old data: {error}"
                )))
                .await;
            }
        }
    }

    /// Shows the posts that were being sent when the app stopped.
    async fn restore_outbox(&mut self, entries: Vec<OutboxEntry>) {
        let mut deltas = Vec::new();
        for entry in entries {
            let pending = pending_post(&entry, entry.first_attempt_at);
            let mut store = self.store.write().expect("store lock");
            deltas.extend(store.add_pending(pending));
            if entry.failed {
                deltas.extend(store.fail_pending(&entry.pending_post_id));
            }
            drop(store);
            self.unsent.insert(entry.pending_post_id.clone(), entry);
        }
        // Only to the UI: the posts are in the outbox, not the cache.
        if !deltas.is_empty() {
            self.emit(Event::Changed(deltas)).await;
        }
    }

    /// After a restart: a post tried less than 30 s ago is sent again with the same
    /// `pending_post_id` (the server drops the duplicate); an older one is looked up first,
    /// and if it isn't on the server it's shown as failed, never re-sent blindly (§8.7).
    async fn resend_outbox(&mut self) {
        let entries: Vec<OutboxEntry> = self
            .unsent
            .values()
            .filter(|entry| !entry.failed)
            .cloned()
            .collect();
        let now = now_ms();
        for mut entry in entries {
            if now - entry.last_attempt_at < PENDING_DEDUPE_MS {
                entry.last_attempt_at = now;
                self.save_outbox(&entry);
                self.unsent
                    .insert(entry.pending_post_id.clone(), entry.clone());
                self.spawn_send(&entry);
                continue;
            }
            match self.find_sent(&entry).await {
                Ok(Some(mut post)) => {
                    post.pending_post_id = entry.pending_post_id.clone();
                    self.unsent.remove(&entry.pending_post_id);
                    self.delete_outbox(&entry.pending_post_id);
                    let deltas = self.store.write().expect("store lock").confirm_post(&post);
                    self.emit_changes(deltas).await;
                }
                Ok(None) => self.mark_failed(entry).await,
                Err(error) => {
                    log::warn!("checking {}: {error}", entry.pending_post_id);
                    self.mark_failed(entry).await;
                }
            }
        }
    }

    /// The server's copy of an outbox post, matched by author, channel, thread and text.
    async fn find_sent(&self, entry: &OutboxEntry) -> Result<Option<Post>, ApiError> {
        let me = self.store.read().expect("store lock").me.clone();
        self.limiter.acquire().await;
        let list = self
            .client
            .channel_posts(
                &entry.channel_id,
                &PostsQuery {
                    since: Some(entry.first_attempt_at - 60_000),
                    ..PostsQuery::default()
                },
            )
            .await?;
        Ok(list.posts.into_values().find(|post| {
            post.user_id == me
                && post.root_id == entry.root_id
                && post.message == entry.message
                && post.file_ids == entry.file_ids
                && !post.is_deleted()
        }))
    }

    async fn mark_failed(&mut self, mut entry: OutboxEntry) {
        entry.failed = true;
        self.save_outbox(&entry);
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .fail_pending(&entry.pending_post_id);
        self.unsent.insert(entry.pending_post_id.clone(), entry);
        self.emit(Event::Changed(deltas)).await;
    }

    fn save_outbox(&self, entry: &OutboxEntry) {
        if let Some(writer) = &self.writer {
            let _ = writer.send(vec![Op::PutOutbox(entry.clone())]);
        }
    }

    fn delete_outbox(&self, pending: &str) {
        if let Some(writer) = &self.writer {
            let _ = writer.send(vec![Op::DeleteOutbox(pending.to_owned())]);
        }
    }

    async fn open_cache(&mut self, user: &UserId) -> Option<Cache> {
        let path = self
            .config
            .servers_dir
            .join(account_id(self.config.server.as_str(), user))
            .join("cache.sqlite");
        match Cache::open(&path) {
            Ok((mut cache, report)) => {
                if let Some(aside) = report.moved_aside {
                    self.emit(Event::CacheMovedAside(aside)).await;
                }
                if let Some(dir) = path.parent() {
                    self.account_dir = Some(dir.to_owned());
                    self.emit(Event::CacheOpened(dir.to_owned())).await;
                }
                match cache.hydrate() {
                    Ok(Some(hydrated)) if hydrated.me == *user => {
                        *self.store.write().expect("store lock") = hydrated;
                        self.emit(Event::Hydrated).await;
                    }
                    Ok(_) => {}
                    Err(error) => log::error!("cache hydration: {error}"),
                }
                Some(cache)
            }
            Err(error) => {
                log::error!("cache {}: {error}", path.display());
                self.emit(Event::Error(format!("local cache unavailable: {error}")))
                    .await;
                None
            }
        }
    }

    /// `GET /users/me` until it answers. 401: logged out.
    ///
    /// Commands that come meanwhile wait in [`Engine::deferred`] for the main loop (the UI
    /// reads the hydrated store meanwhile); a shutdown stops at once, also during a request
    /// ([`unless_shutdown`]).
    async fn check_token(&mut self, commands: &Receiver<Command>) -> Option<User> {
        let mut delay = Duration::from_secs(3);
        loop {
            let request = self.client.me();
            match unless_shutdown(commands, &mut self.deferred, request).await? {
                Ok(me) => return Some(me),
                Err(error) if error.is_session_expired() => {
                    self.emit(Event::LoggedOut).await;
                    return None;
                }
                Err(error) => {
                    log::warn!("server unreachable: {error}");
                    self.emit(Event::Connection(ConnectionState::Offline {
                        retry_in: delay,
                    }))
                    .await;
                    unless_shutdown(commands, &mut self.deferred, sleep(delay)).await?;
                    delay = (delay * 2).min(Duration::from_secs(60));
                }
            }
        }
    }

    /// Runs the commands that waited in [`Engine::deferred`], in the order they came.
    async fn run_deferred(&mut self) {
        for command in std::mem::take(&mut self.deferred) {
            if self.stopping {
                break;
            }
            self.on_command(command).await;
        }
    }

    /// The engine stopped before the server first answered: the UI state sent meanwhile
    /// (tabs, panes, the right panel) is written to the cache all the same, as it is in
    /// offline mode. The other commands need the server and are dropped.
    fn save_deferred_ui_state(&mut self, cache: Option<&mut Cache>) {
        let ops: Vec<Op> = std::mem::take(&mut self.deferred)
            .into_iter()
            .filter_map(|command| match command {
                Command::SetUiState { key, value } => {
                    Some(Op::Kv(format!("{UI_STATE_PREFIX}{key}"), value))
                }
                _ => None,
            })
            .collect();
        if let Some(cache) = cache
            && !ops.is_empty()
            && let Err(error) = cache.apply(&ops)
        {
            log::error!("cache: {error}");
        }
    }

    fn connect_ws(&self, resume: Option<ResumeState>) -> (WsHandle, Receiver<WsOutput>) {
        let url = {
            let store = self.store.read().expect("store lock");
            self.config
                .server
                .websocket_url(store.config.websocket_url())
        };
        let url = url.unwrap_or_else(|_| {
            self.config
                .server
                .websocket_url(None)
                .expect("a valid server URL has a WebSocket URL")
        });
        let mut ws_config = WsConfig::new(
            url,
            self.config.token.clone(),
            self.config.user_agent.clone(),
        );
        ws_config.resume = resume;
        mm_ws::connect(ws_config)
    }

    /// After a restart with a saved session: waits for the server to confirm it. `true` if
    /// it resumed with nothing lost.
    async fn wait_for_resume(&mut self, output: &Receiver<WsOutput>) -> Option<bool> {
        let deadline = Instant::now() + RESUME_WAIT;
        loop {
            let next = timeout(
                deadline.saturating_duration_since(Instant::now()),
                output.recv(),
            )
            .await;
            match next {
                Ok(Ok(WsOutput::Confirmed { resumed })) => {
                    self.set_online(true).await;
                    return Some(resumed);
                }
                Ok(Ok(WsOutput::MissedEvents)) => return Some(false),
                Ok(Ok(WsOutput::AuthFailed)) => {
                    self.emit(Event::LoggedOut).await;
                    return None;
                }
                Ok(Ok(WsOutput::Closed)) | Ok(Err(_)) => return None,
                Ok(Ok(WsOutput::Disconnected { .. })) | Err(_) => return Some(false),
                Ok(Ok(_)) => {}
            }
        }
    }

    /// The P0 bootstrap and the catch-up of loaded timelines. WebSocket events that arrive
    /// meanwhile are dropped: the fetched data already contains them, and applying them on
    /// top would count new posts twice. The catch-up covers posts in that window.
    ///
    /// A bootstrap that fails is tried again every 5 s, for as long as it takes. Commands that
    /// come during the bootstrap and between its attempts wait in [`Engine::deferred`]; a
    /// shutdown stops at once ([`unless_shutdown`]), with `None`.
    async fn full_sync(
        &mut self,
        commands: &Receiver<Command>,
        output: &Receiver<WsOutput>,
        synced_through: Option<i64>,
    ) -> Option<()> {
        let started = now_ms();
        loop {
            let attempt = bootstrap::bootstrap(&self.client, &self.limiter, &self.store);
            match unless_shutdown(commands, &mut self.deferred, attempt).await? {
                Ok(()) => break,
                Err(error) if error.is_session_expired() => {
                    self.emit(Event::LoggedOut).await;
                    return None;
                }
                Err(error) => {
                    log::warn!("bootstrap failed: {error}");
                    self.emit(Event::Error(format!("sync failed: {error}")))
                        .await;
                    let wait = sleep(Duration::from_secs(5));
                    unless_shutdown(commands, &mut self.deferred, wait).await?;
                }
            }
        }
        self.config_hash = self.client.version().map(|version| version.config_hash);
        if let Some(writer) = &self.writer {
            let ops = metadata_ops(&self.store.read().expect("store lock"));
            if let Err(error) = writer.send(ops) {
                log::error!("cache: {error}");
            }
        }
        let since = synced_through.unwrap_or(started);
        match bootstrap::catch_up(&self.client, &self.limiter, &self.store, since).await {
            Ok(deltas) => self.emit_changes(deltas).await,
            Err(error) => log::warn!("catch-up failed: {error}"),
        }
        let dropped = self.drop_queued_events(output).await?;
        if dropped > 0 {
            log::info!("dropped {dropped} events received during the sync");
            // Posts among them: covered by a second, short catch-up.
            if let Ok(deltas) =
                bootstrap::catch_up(&self.client, &self.limiter, &self.store, started).await
            {
                self.emit_changes(deltas).await;
            }
        }
        self.save_show_preferences().await;
        self.save_sync_time(started);
        self.emit_changes(vec![StoreDelta::PreferencesChanged])
            .await;
        Some(())
    }

    /// Discards queued events, handling the connection outputs among them.
    async fn drop_queued_events(&mut self, output: &Receiver<WsOutput>) -> Option<usize> {
        let mut dropped = 0;
        while let Ok(next) = output.try_recv() {
            match next {
                WsOutput::Event { seq, .. } | WsOutput::Undecodable { seq, .. } => {
                    dropped += 1;
                    self.applied_seq = Some(seq);
                }
                other => {
                    if !self.on_connection_output(other).await {
                        return None;
                    }
                }
            }
        }
        Some(dropped)
    }

    async fn main_loop(
        &mut self,
        commands: &Receiver<Command>,
        output: &Receiver<WsOutput>,
        internal: &Receiver<Internal>,
    ) {
        // The first poll right away: statuses aren't cached, and a resumed session brings none.
        let mut statuses = interval_at(Instant::now(), self.config.status_interval);
        statuses.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut save = interval_at(
            Instant::now() + self.config.save_interval,
            self.config.save_interval,
        );
        save.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut sweep = interval_at(
            Instant::now() + self.config.sync.sweep_interval,
            self.config.sync.sweep_interval,
        );
        sweep.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut files_tick = interval_at(Instant::now() + FILES_EVERY, FILES_EVERY);
        files_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        // what came before the first sync was done
        self.run_deferred().await;
        while !self.stopping {
            tokio::select! {
                command = commands.recv() => match command {
                    Ok(command) => self.on_command(command).await,
                    Err(_) => break,
                },
                next = output.recv() => match next {
                    Ok(WsOutput::Event { seq, broadcast, event }) => {
                        self.on_event(event, broadcast).await;
                        self.applied_seq = Some(seq);
                    }
                    Ok(WsOutput::Undecodable { seq, error }) => {
                        log::warn!("event {seq} not decoded: {error}");
                        self.applied_seq = Some(seq);
                    }
                    Ok(WsOutput::MissedEvents) => {
                        // The server lost our session: refetch, as at startup. The new
                        // connection's numbering starts over.
                        self.applied_seq = None;
                        let synced = self.synced_through();
                        if self.full_sync(commands, output, Some(synced)).await.is_none() {
                            break;
                        }
                        self.emit(Event::Resynced).await;
                        self.sync_drafts().await;
                        self.sync_scheduled().await;
                        // Edits in quiet channels during the outage, and anything the eager
                        // sync still lacks.
                        self.plan_sweep();
                        self.plan_eager();
                        // what came during the resync
                        self.run_deferred().await;
                    }
                    Ok(other) => {
                        if !self.on_connection_output(other).await {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                Ok(message) = internal.recv() => self.on_internal(message).await,
                _ = statuses.tick() => {
                    self.poll_statuses().await;
                    self.check_config_hash(None).await;
                }
                _ = save.tick() => {
                    if self.online {
                        self.save_sync_time(now_ms());
                    }
                }
                _ = sweep.tick() => {
                    if !self.sync_paused {
                        self.plan_sweep();
                    }
                    self.sweep_files();
                }
                _ = files_tick.tick() => {
                    self.pump_files();
                    self.pump_texts();
                }
            }
        }
    }

    /// Connection outputs (not events). Returns `false` when the engine must stop.
    async fn on_connection_output(&mut self, output: WsOutput) -> bool {
        match output {
            WsOutput::Connected { .. } => {
                self.emit(Event::Connection(ConnectionState::Connecting))
                    .await;
            }
            WsOutput::Confirmed { .. } => {
                self.set_online(true).await;
                if self.drafts_stale {
                    self.sync_drafts().await;
                }
            }
            WsOutput::Disconnected {
                retry_in,
                session_confirmed,
                ..
            } => {
                if self.online {
                    self.save_sync_time(now_ms());
                }
                self.online = false;
                self.drafts_stale = true;
                self.emit(Event::Connection(ConnectionState::Offline { retry_in }))
                    .await;
                if session_confirmed {
                    self.unconfirmed = 0;
                } else {
                    self.unconfirmed += 1;
                    if self.unconfirmed >= UNCONFIRMED_BEFORE_CHECK {
                        self.unconfirmed = 0;
                        if let Err(error) = self.client.me().await
                            && error.is_session_expired()
                        {
                            self.emit(Event::LoggedOut).await;
                            return false;
                        }
                    }
                }
            }
            WsOutput::AuthFailed => {
                self.emit(Event::LoggedOut).await;
                return false;
            }
            WsOutput::Closed => return false,
            WsOutput::MissedEvents
            | WsOutput::Event { .. }
            | WsOutput::Undecodable { .. }
            | WsOutput::Response(_) => {}
        }
        true
    }

    async fn set_online(&mut self, online: bool) {
        if self.online != online {
            self.online = online;
            if online {
                self.unconfirmed = 0;
                self.emit(Event::Connection(ConnectionState::Online)).await;
            }
        }
    }

    async fn on_event(&mut self, event: WsEvent, broadcast: Broadcast) {
        if let WsEvent::OpenDialog(dialog) = event {
            self.on_open_dialog(dialog).await;
            return;
        }
        match &event {
            WsEvent::DraftSaved(draft) => return self.on_draft_event(draft, false).await,
            WsEvent::DraftDeleted(draft) => return self.on_draft_event(draft, true).await,
            _ => {}
        }
        if let WsEvent::Hello(hello) = &event {
            let hash =
                ServerVersion::parse(&hello.server_version).map(|version| version.config_hash);
            self.check_config_hash(hash).await;
        }
        let (deltas, notification) = {
            let mut store = self.store.write().expect("store lock");
            let deltas = store.apply(&event, &broadcast);
            let notification = match &event {
                WsEvent::Posted(posted) => match store.notification(posted) {
                    Ok(notification) => Some(notification),
                    Err(skip) => {
                        log::trace!("No notification: {skip:?}");
                        None
                    }
                },
                _ => None,
            };
            (deltas, notification)
        };
        let mut fetches = Vec::new();
        for delta in &deltas {
            match delta {
                StoreDelta::Fetch(fetch) => fetches.push(fetch.clone()),
                StoreDelta::MarkedRead {
                    channel,
                    notify_server: true,
                } => self.view_on_server(channel.clone()),
                _ => {}
            }
        }
        if let WsEvent::Posted(posted) = &event {
            let author = &posted.post.user_id;
            if !self
                .store
                .read()
                .expect("store lock")
                .users
                .contains_key(author)
            {
                fetches.push(mm_store::Fetch::Users(vec![author.clone()]));
            }
        }
        self.emit_changes(deltas).await;
        for fetch in fetches {
            self.fetch(fetch).await;
        }
        if let Some(notification) = notification {
            self.emit(Event::Notify(Box::new(notification))).await;
        }
        if matches!(event, WsEvent::Posted(_)) {
            self.save_show_preferences().await;
        }
        if matches!(
            event,
            WsEvent::PreferencesChanged(_)
                | WsEvent::PreferencesDeleted(_)
                | WsEvent::ConfigChanged(_)
        ) {
            self.check_drafts_sync().await;
        }
    }

    async fn fetch(&mut self, fetch: mm_store::Fetch) {
        let result: Result<Vec<StoreDelta>, ApiError> = async {
            Ok(match fetch {
                mm_store::Fetch::Channel(id) => {
                    let (channel, member) = tokio::try_join!(
                        self.client.channel(&id),
                        self.client.my_channel_member(&id)
                    )?;
                    let partner = (channel.channel_type == ChannelType::Direct)
                        .then(|| {
                            let me = self.store.read().expect("store lock").me.clone();
                            dm_partner(&channel.name, &me)
                        })
                        .flatten();
                    let mut deltas = self
                        .store
                        .write()
                        .expect("store lock")
                        .upsert_channel(channel, member);
                    // Decide first: no store guard may live across an await.
                    let unknown = partner.filter(|partner| {
                        !self
                            .store
                            .read()
                            .expect("store lock")
                            .users
                            .contains_key(partner)
                    });
                    if let Some(partner) = unknown {
                        let users = self.client.users_by_ids(&[partner]).await?;
                        deltas.extend(self.store.write().expect("store lock").add_users(users));
                    }
                    deltas
                }
                mm_store::Fetch::Team(_)
                | mm_store::Fetch::Categories(_)
                | mm_store::Fetch::Roles => {
                    // Rare: a full bootstrap brings teams, channels, categories and roles
                    // consistently.
                    bootstrap::bootstrap(&self.client, &self.limiter, &self.store).await?;
                    let mut deltas = vec![StoreDelta::RolesChanged, StoreDelta::PreferencesChanged];
                    let store = self.store.read().expect("store lock");
                    deltas.extend(store.teams.keys().cloned().map(StoreDelta::TeamChanged));
                    deltas.extend(
                        store
                            .categories
                            .keys()
                            .cloned()
                            .map(StoreDelta::CategoriesChanged),
                    );
                    deltas.extend(
                        store
                            .channels
                            .keys()
                            .cloned()
                            .map(StoreDelta::ChannelChanged),
                    );
                    deltas.extend(
                        store
                            .channel_members
                            .keys()
                            .cloned()
                            .map(StoreDelta::MemberChanged),
                    );
                    deltas
                }
                mm_store::Fetch::Users(ids) => {
                    for batch in ids.chunks(USER_BATCH) {
                        self.enqueue(Priority::Interactive, Job::Users(batch.to_vec()));
                    }
                    Vec::new()
                }
                mm_store::Fetch::Thread { team, root } => {
                    let me = self.store.read().expect("store lock").me.clone();
                    let thread = self.client.user_thread(&me, &team, &root).await?;
                    let mut store = self.store.write().expect("store lock");
                    // Unfollowed or gone meanwhile: keep it out of the list.
                    if store.thread_states.contains_key(&root) {
                        store.put_thread_state(thread)
                    } else {
                        Vec::new()
                    }
                }
            })
        }
        .await;
        match result {
            Ok(deltas) => self.emit_changes(deltas).await,
            Err(error) => log::warn!("fetch failed: {error}"),
        }
    }

    async fn on_command(&mut self, command: Command) {
        match command {
            Command::OpenChannel(channel) => self.open_channel(channel).await,
            Command::CloseChannel => {
                self.open_channel = None;
                self.store.write().expect("store lock").viewing = None;
                if let Some(sense) = &self.sense {
                    sense.send(sense::Request::Active(None));
                }
            }
            Command::SenseReanalyse(channel) => {
                if let Some(sense) = &self.sense {
                    sense.send(sense::Request::Reanalyse(channel));
                }
            }
            Command::SenseCorrect { channel, change } => {
                if let Some(sense) = &self.sense {
                    sense.send(sense::Request::Correct { channel, change });
                }
            }
            Command::SenseSuggest(channel) => {
                if let Some(sense) = &self.sense {
                    sense.send(sense::Request::Suggest(channel));
                }
            }
            Command::SenseLlm(setup) => {
                if let Some(sense) = &self.sense {
                    sense.send(sense::Request::Llm(setup));
                }
            }
            Command::SenseModes(modes) => {
                self.config.sense_modes = modes.clone();
                if let Some(sense) = &self.sense {
                    sense.send(sense::Request::Modes(modes));
                }
            }
            Command::SenseLabels { channel, labels } => {
                if let Some(sense) = &self.sense {
                    sense.send(sense::Request::Labels { channel, labels });
                }
            }
            Command::MarkShown => {
                if let Some(writer) = &self.writer {
                    let _ = writer.send(vec![Op::Kv(
                        kv::LAST_USED.into(),
                        Some(now_ms().to_string()),
                    )]);
                }
            }
            Command::SetFocused(focused) => {
                self.focused = focused;
                let open = self.open_channel.clone();
                self.store.write().expect("store lock").viewing = open.clone().filter(|_| focused);
                if focused && let Some(channel) = open {
                    self.mark_viewed(&channel).await;
                }
            }
            Command::MarkRead(channel) => {
                self.store
                    .write()
                    .expect("store lock")
                    .manually_unread
                    .remove(&channel);
                self.mark_viewed(&channel).await;
            }
            Command::FetchImage(key) => self.fetch_image(key).await,
            Command::OpenFile(info) => self.open_file(*info).await,
            Command::ListChatFiles(channel) => {
                if let Some(job) = self.chat_files_job(&channel, 0) {
                    self.enqueue(Priority::Interactive, job);
                }
            }
            Command::SearchFiles { query, channel } => self.search_files(query, channel).await,
            Command::ForgetFile(info) => {
                if let Some(dir) = &self.account_dir
                    && !self.files.is_running(&info.id)
                {
                    let _ = std::fs::remove_file(files::file_path(dir, &info));
                    if let Some(writer) = &self.writer {
                        let _ = writer.send(vec![Op::ForgetFile(info.id.clone())]);
                    }
                }
            }
            Command::DownloadFiles(list) => {
                if !self.config.offline {
                    for info in list {
                        self.files.want(info, Kind::Full);
                    }
                    self.pump_files();
                }
            }
            Command::FileThumbnails(list) => {
                if let Some(dir) = &self.account_dir {
                    for info in list {
                        if info.is_image()
                            && info.has_preview_image
                            && !files::thumbnail_path(dir, &info.id).is_file()
                        {
                            self.files.want(info, Kind::Thumbnails);
                        }
                    }
                }
                self.pump_files();
            }
            Command::CancelFile(id) => {
                self.files.cancel(&id);
            }
            Command::LoadOlder(channel) => self.load_older(channel),
            Command::LoadNewer(channel) => self.load_newer(channel),
            Command::LoadSpan { channel, from, to } => {
                self.spans.remove(&channel);
                self.continue_span(channel, from, to, None);
            }
            Command::LoadBefore { channel, post } => self.enqueue(
                Priority::Interactive,
                Job::Older {
                    channel,
                    anchor: post,
                    count: crate::bootstrap::PAGE,
                },
            ),
            Command::LoadAfter {
                channel,
                post,
                count,
            } => self.enqueue(
                Priority::Interactive,
                Job::Newer {
                    channel,
                    anchor: post,
                    count: count.clamp(1, MAX_PER_PAGE),
                },
            ),
            Command::OpenThread(root) => self.enqueue(Priority::Interactive, Job::Thread(root)),
            Command::MarkThreadRead(root) => {
                if let Some((me, team, root)) = self.thread_team(&root) {
                    self.limiter.acquire().await;
                    if let Err(error) = self
                        .client
                        .mark_thread_read(&me, &team, &root, now_ms())
                        .await
                    {
                        log::warn!("marking thread {root} read: {error}");
                    }
                }
            }
            Command::PauseSync => {
                self.sync_paused = true;
                self.emit_sync_status(true).await;
            }
            Command::ResumeSync => {
                self.sync_paused = false;
                self.pump();
                self.emit_sync_status(true).await;
            }
            Command::SyncNow => {
                self.plan_sweep();
                self.plan_eager();
                self.emit_sync_status(true).await;
            }
            Command::SetSync(settings) => self.set_sync(settings).await,
            Command::ClearAttachments(channel) => {
                self.clear_attachments(channel.as_ref());
                self.storage_changed().await;
            }
            Command::ClearHistory => {
                let deltas = self.store.write().expect("store lock").clear_history();
                let removed = deltas
                    .iter()
                    .map(|delta| match delta {
                        StoreDelta::PostsRemoved(posts) => posts.len(),
                        _ => 0,
                    })
                    .sum::<usize>();
                log::info!("cache: history cleared ({removed} messages)");
                self.emit_changes(deltas).await;
                if let Some(writer) = &self.writer {
                    let _ = writer.vacuum();
                }
                // The chat on screen first, then everything as the settings say.
                if let Some(channel) = self.open_channel.clone() {
                    self.enqueue(
                        Priority::Interactive,
                        Job::Open {
                            channel,
                            unread: false,
                        },
                    );
                }
                self.plan_eager();
                self.storage_changed().await;
            }
            Command::ReconnectNow => {
                if let Some(ws) = &self.ws {
                    ws.reconnect_now();
                }
            }
            Command::SendPost {
                channel,
                root,
                message,
                files,
            } => {
                let me = self.store.read().expect("store lock").me.clone();
                let now = now_ms();
                let entry = OutboxEntry {
                    pending_post_id: format!("{me}:{now}"),
                    channel_id: channel,
                    root_id: root,
                    message,
                    props: Default::default(),
                    file_ids: files.iter().map(|file| file.id.clone()).collect(),
                    first_attempt_at: now,
                    last_attempt_at: now,
                    failed: false,
                };
                self.pending_files
                    .insert(entry.pending_post_id.clone(), files);
                self.send_post(entry).await;
            }
            Command::UploadFile {
                channel,
                client_id,
                name,
                source,
            } => self.upload(channel, client_id, name, source),
            Command::CancelUpload(client_id) => {
                if let Some(upload) = self.uploads.remove(&client_id) {
                    upload.abort();
                }
            }
            Command::RetryPost(pending) => {
                if let Some(mut entry) = self.unsent.get(&pending).cloned() {
                    entry.failed = false;
                    entry.last_attempt_at = now_ms();
                    self.save_outbox(&entry);
                    self.unsent.insert(pending.clone(), entry.clone());
                    if let Some(state) = self
                        .store
                        .write()
                        .expect("store lock")
                        .pending
                        .get_mut(&pending)
                    {
                        state.failed = false;
                    }
                    self.emit_changes(vec![StoreDelta::PendingChanged(pending.clone())])
                        .await;
                    self.spawn_send(&entry);
                }
            }
            Command::DiscardPost(pending) => {
                self.pending_files.remove(&pending);
                self.unsent.remove(&pending);
                self.delete_outbox(&pending);
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .discard_pending(&pending);
                self.emit_changes(deltas).await;
            }
            Command::ResolveServerChange(_) => {}
            Command::SetCategoryCollapsed {
                team,
                category,
                collapsed,
            } => self.set_category_collapsed(team, category, collapsed).await,
            Command::MoveToCategory {
                team,
                channel,
                category,
            } => self.move_to_category(team, channel, category).await,
            Command::SetMuted { channel, muted } => self.set_muted(channel, muted).await,
            Command::PinPost { post, pinned } => self.pin_post(post, pinned).await,
            Command::SavePost { post, saved } => self.save_post(post, saved).await,
            Command::MarkUnread { post, in_thread } => self.mark_unread(post, in_thread).await,
            Command::FollowThread { root, follow } => self.follow_thread(root, follow).await,
            Command::DeletePost(post) => {
                self.limiter.acquire().await;
                if let Err(error) = self.client.delete_post(&post).await {
                    self.request_failed("Deleting the message", &error).await;
                }
            }
            Command::React { post, emoji, add } => self.react(post, emoji, add).await,
            Command::LoadAround { channel, post } => {
                self.enqueue(Priority::Interactive, Job::Around { channel, post })
            }
            Command::SearchChannel {
                channel,
                query,
                files,
            } => self.search_channel(channel, query, files).await,
            Command::SearchPosts { terms, team, page } => {
                self.search_posts(terms, team, page).await
            }
            Command::SearchTabFiles { terms, team, page } => {
                self.search_tab_files(terms, team, page).await
            }
            Command::ExecuteCommand {
                channel,
                root,
                command,
            } => self.execute_command(channel, root, command).await,
            Command::CommandSuggestions {
                channel,
                root,
                input,
            } => self.command_suggestions(channel, root, input).await,
            Command::CloseDirectChat(channel) => self.close_direct_chat(channel).await,
            Command::SubmitDialog {
                dialog,
                submission,
                cancelled,
            } => self.submit_dialog(dialog, submission, cancelled).await,
            Command::ClearSearch => {
                let deltas = self.store.write().expect("store lock").clear_search();
                self.emit_changes(deltas).await;
            }
            Command::LoadMentions => self.load_mentions().await,
            Command::LoadSaved => {
                let me = self.store.read().expect("store lock").me.clone();
                self.limiter.acquire().await;
                match self.client.flagged_posts(&me, 0, ACTIVITY_PAGE).await {
                    Ok(list) => {
                        self.fetch_missing_authors(&list, Priority::Interactive);
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .set_post_list(false, &list);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => self.request_failed("Loading saved messages", &error).await,
                }
            }
            Command::LoadScheduled(team) => self.load_scheduled(team).await,
            Command::SchedulePost {
                channel,
                root,
                message,
                files,
                scheduled_at,
                weekly_in,
            } => {
                let post = mm_model::ScheduledPost {
                    channel_id: channel.clone(),
                    root_id: root.clone(),
                    message,
                    file_ids: files,
                    scheduled_at,
                    repeat_type: match &weekly_in {
                        Some(_) => mm_model::ScheduledPost::WEEKLY.to_owned(),
                        None => String::new(),
                    },
                    repeat_timezone: weekly_in.unwrap_or_default(),
                    ..Default::default()
                };
                self.schedule_post(post).await;
            }
            Command::DeleteScheduled { team, id } => {
                self.limiter.acquire().await;
                match self.client.delete_scheduled_post(&id).await {
                    Ok(()) => self.load_scheduled(team).await,
                    Err(error) => {
                        self.request_failed("Deleting the scheduled message", &error)
                            .await
                    }
                }
            }
            Command::MarkAllThreadsRead(team) => {
                let me = self.store.read().expect("store lock").me.clone();
                self.limiter.acquire().await;
                if let Err(error) = self.client.mark_all_threads_read(&me, &team).await {
                    self.request_failed("Marking the threads read", &error)
                        .await;
                }
            }
            Command::LoadEditHistory(post) => {
                self.limiter.acquire().await;
                let versions = match self.client.edit_history(&post).await {
                    Ok(versions) => Some(versions),
                    Err(error) => {
                        log::warn!("edit history of {post}: {error}");
                        None
                    }
                };
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_edit_history(post, versions);
                self.emit_changes(deltas).await;
            }
            Command::RestorePostVersion { post, version } => {
                self.limiter.acquire().await;
                match self.client.restore_post_version(&post, &version).await {
                    Ok(restored) => {
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .put_edited_post(&restored);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => self.request_failed("Restoring the message", &error).await,
                }
            }
            Command::EditPost { post, message } => {
                self.limiter.acquire().await;
                match self.client.patch_post(&post, &message).await {
                    Ok(edited) => {
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .put_edited_post(&edited);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => self.request_failed("Editing the message", &error).await,
                }
            }
            Command::LoadBookmarks(channel) => {
                self.limiter.acquire().await;
                match self.client.channel_bookmarks(&channel).await {
                    Ok(list) => {
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .set_bookmarks(channel, list);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => {
                        // Shown as an empty list, with the reason in a notice.
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .set_bookmarks(channel, Vec::new());
                        self.emit_changes(deltas).await;
                        self.request_failed("Loading the bookmarks", &error).await;
                    }
                }
            }
            Command::AddLinkBookmark {
                channel,
                name,
                url,
                emoji,
            } => {
                let mut body = json!({"display_name": name, "link_url": url, "type": "link"});
                if !emoji.is_empty() {
                    body["emoji"] = json!(emoji);
                }
                self.limiter.acquire().await;
                match self.client.create_bookmark(&channel, &body).await {
                    Ok(bookmark) => {
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .put_bookmark(&bookmark);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => self.request_failed("Adding the bookmark", &error).await,
                }
            }
            Command::AddFileBookmark { channel, path } => self.add_file_bookmark(channel, path),
            Command::EditBookmark {
                channel,
                id,
                name,
                url,
                emoji,
            } => {
                let mut patch = json!({"display_name": name, "emoji": emoji});
                if let Some(url) = url {
                    patch["link_url"] = json!(url);
                }
                self.limiter.acquire().await;
                match self.client.patch_bookmark(&channel, &id, &patch).await {
                    Ok(update) => {
                        let deltas = {
                            let mut store = self.store.write().expect("store lock");
                            let mut deltas = Vec::new();
                            if let Some(deleted) = &update.deleted {
                                deltas.extend(
                                    store.remove_bookmark(&deleted.channel_id, &deleted.id),
                                );
                            }
                            if let Some(updated) = &update.updated {
                                deltas.extend(store.put_bookmark(updated));
                            }
                            deltas
                        };
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => self.request_failed("Changing the bookmark", &error).await,
                }
            }
            Command::DeleteBookmark { channel, id } => {
                self.limiter.acquire().await;
                match self.client.delete_bookmark(&channel, &id).await {
                    Ok(_) => {
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .remove_bookmark(&channel, &id);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => self.request_failed("Deleting the bookmark", &error).await,
                }
            }
            Command::MoveBookmark { channel, id, order } => {
                self.limiter.acquire().await;
                match self.client.sort_bookmark(&channel, &id, order).await {
                    Ok(list) => {
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .set_bookmarks(channel, list);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => self.request_failed("Moving the bookmark", &error).await,
                }
            }
            Command::RemoveLinkPreview(post) => {
                let props = self
                    .store
                    .read()
                    .expect("store lock")
                    .posts
                    .get(&post)
                    .map(|known| {
                        let mut props = known.props.clone();
                        props.insert("remove_link_preview".into(), json!("true"));
                        props
                    });
                let Some(props) = props else {
                    return;
                };
                self.limiter.acquire().await;
                match self.client.patch_post_props(&post, &props).await {
                    Ok(edited) => {
                        let deltas = self
                            .store
                            .write()
                            .expect("store lock")
                            .put_edited_post(&edited);
                        self.emit_changes(deltas).await;
                    }
                    Err(error) => {
                        self.request_failed("Removing the link preview", &error)
                            .await
                    }
                }
            }
            Command::PostAction {
                post,
                action,
                cookie,
                selected,
            } => {
                self.limiter.acquire().await;
                let result = self
                    .client
                    .post_action(&post, &action, &cookie, &selected)
                    .await
                    .map(|answer| {
                        answer
                            .get("trigger_id")
                            .and_then(|id| id.as_str())
                            .unwrap_or_default()
                            .to_owned()
                    })
                    .map_err(|error| crate::auth::describe(&error));
                let result = match result {
                    Ok(trigger) => {
                        self.set_dialog_trigger(trigger).await;
                        Ok(())
                    }
                    Err(error) => Err(error),
                };
                self.emit(Event::PostActionDone {
                    post,
                    action,
                    result,
                })
                .await;
            }
            Command::LeaveChannel(channel) => {
                let me = self.store.read().expect("store lock").me.clone();
                self.limiter.acquire().await;
                if let Err(error) = self.client.remove_channel_member(&channel, &me).await {
                    self.emit(Event::Error(format!(
                        "Leaving the channel failed: {}",
                        crate::auth::describe(&error)
                    )))
                    .await;
                }
            }
            Command::LoadMembers(channel) => self.load_members(channel).await,
            Command::LoadPinned(channel) => self.load_pinned(channel).await,
            Command::SaveDraft {
                channel,
                root,
                message,
                files,
            } => self.save_draft(channel, root, message, files),
            Command::Typing { channel, root } => {
                if self.online
                    && let Some(ws) = &self.ws
                {
                    ws.send(mm_model::ws::ClientAction::UserTyping {
                        channel_id: channel,
                        parent_id: root,
                    });
                }
            }
            Command::ReportActive => {
                if self.online
                    && let Some(ws) = &self.ws
                {
                    ws.send(mm_model::ws::ClientAction::UserUpdateActiveStatus {
                        user_is_active: true,
                        manual: false,
                    });
                }
            }
            Command::SavePreferences(preferences) => self.save_preferences(preferences).await,
            Command::UseEmoji(emoji) => self.use_emoji(&emoji).await,
            Command::SetNotifyProps(props) => self.set_notify_props(props).await,
            Command::PatchProfile(patch) => {
                self.limiter.acquire().await;
                match self.client.patch_me(&patch).await {
                    Ok(user) => self.update_me(user).await,
                    Err(error) => self.request_failed("Saving your profile", &error).await,
                }
            }
            Command::SetProfileImage(path) => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "image".to_owned());
                match tokio::fs::read(&path).await {
                    Ok(bytes) => {
                        self.limiter.acquire().await;
                        match self.client.set_my_image(bytes, name).await {
                            Ok(()) => self.refresh_me().await,
                            Err(error) => {
                                self.request_failed("Changing your picture", &error).await
                            }
                        }
                    }
                    Err(error) => {
                        self.emit(Event::Error(format!("Couldn't read {name}: {error}")))
                            .await
                    }
                }
            }
            Command::LoadSecurity => self.load_security().await,
            Command::ChangePassword { current, new } => {
                self.limiter.acquire().await;
                match self.client.update_password(&current, &new).await {
                    Ok(()) => {
                        self.emit(Event::SecurityDone("Your password was changed.".into()))
                            .await;
                        self.load_security().await;
                    }
                    Err(error) => self.request_failed("Changing your password", &error).await,
                }
            }
            Command::GenerateMfa => {
                self.limiter.acquire().await;
                match self.client.generate_mfa_secret().await {
                    Ok(secret) => self.emit(Event::MfaSecret(secret)).await,
                    Err(error) => self.request_failed("Setting up MFA", &error).await,
                }
            }
            Command::SetMfa { activate, code } => {
                self.limiter.acquire().await;
                match self.client.set_mfa(activate, code.trim()).await {
                    Ok(()) => {
                        self.refresh_me().await;
                        let done = if activate {
                            "Multi-factor authentication is on."
                        } else {
                            "Multi-factor authentication is off."
                        };
                        self.emit(Event::SecurityDone(done.into())).await;
                    }
                    Err(error) if activate => self.request_failed("Turning MFA on", &error).await,
                    Err(error) => self.request_failed("Turning MFA off", &error).await,
                }
            }
            Command::RevokeSession(id) => {
                self.limiter.acquire().await;
                match self.client.revoke_session(&id).await {
                    Ok(()) => self.load_security().await,
                    Err(error) => self.request_failed("Signing the session out", &error).await,
                }
            }
            Command::CreateAccessToken(description) => {
                self.limiter.acquire().await;
                match self.client.create_access_token(description.trim()).await {
                    Ok(token) => {
                        self.emit(Event::AccessTokenCreated(token)).await;
                        self.load_security().await;
                    }
                    Err(error) => self.request_failed("Creating the token", &error).await,
                }
            }
            Command::RevokeAccessToken(id) => {
                self.limiter.acquire().await;
                match self.client.revoke_access_token(&id).await {
                    Ok(()) => self.load_security().await,
                    Err(error) => self.request_failed("Revoking the token", &error).await,
                }
            }
            Command::RemoveProfileImage => {
                self.limiter.acquire().await;
                match self.client.delete_my_image().await {
                    Ok(()) => self.refresh_me().await,
                    Err(error) => self.request_failed("Removing your picture", &error).await,
                }
            }
            Command::SetTimezone(timezone) => self.set_timezone(timezone).await,
            Command::SetChannelNotifyProps { channel, props } => {
                self.set_channel_notify_props(channel, props).await
            }
            Command::SendTestNotification => {
                self.limiter.acquire().await;
                if let Err(error) = self.client.send_test_notification().await {
                    self.request_failed("Sending a test notification", &error)
                        .await;
                }
            }
            Command::SetUiState { key, value } => {
                if let Some(writer) = &self.writer
                    && let Err(error) =
                        writer.send(vec![Op::Kv(format!("{UI_STATE_PREFIX}{key}"), value)])
                {
                    log::error!("cache: {error}");
                }
            }
            Command::Logout { delete_data } => {
                // An access token stays valid: it is revoked in the webapp, not here.
                if !self.config.access_token {
                    self.limiter.acquire().await;
                    if let Err(error) = self.client.logout().await {
                        log::warn!("logout: {error}");
                    }
                }
                self.logout = Some(delete_data);
                self.emit(Event::LoggedOut).await;
                self.stopping = true;
            }
            Command::Shutdown => self.stopping = true,
        }
    }

    /// Collapses or expands a category at once, then saves it. If the server refuses, its
    /// categories are fetched again so the sidebar shows what it has.
    async fn move_to_category(&mut self, team: TeamId, channel: ChannelId, category: CategoryId) {
        let changed = self
            .store
            .write()
            .expect("store lock")
            .move_to_category(&team, &channel, &category);
        if changed.is_empty() {
            return;
        }
        self.emit_changes(vec![StoreDelta::CategoriesChanged(team.clone())])
            .await;
        for updated in changed {
            self.limiter.acquire().await;
            if let Err(error) = self.client.update_sidebar_category(&updated).await {
                log::warn!("saving category {}: {error}", updated.id);
                self.emit(Event::Error(format!(
                    "The category couldn't be saved on the server: {}",
                    crate::auth::describe(&error)
                )))
                .await;
                self.refetch_categories(team).await;
                return;
            }
        }
    }

    async fn refetch_categories(&mut self, team: TeamId) {
        let me = self.store.read().expect("store lock").me.clone();
        self.limiter.acquire().await;
        match self.client.sidebar_categories(&me, &team).await {
            Ok(categories) => {
                self.store
                    .write()
                    .expect("store lock")
                    .set_categories(team.clone(), categories);
                self.emit_changes(vec![StoreDelta::CategoriesChanged(team)])
                    .await;
            }
            Err(error) => log::warn!("categories of {team}: {error}"),
        }
    }

    async fn set_muted(&mut self, channel: ChannelId, muted: bool) {
        let (me, before) = {
            let store = self.store.read().expect("store lock");
            let before = store
                .channel_members
                .get(&channel)
                .and_then(|member| member.notify_props.get("mark_unread").cloned());
            (store.me.clone(), before)
        };
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_muted(&channel, muted);
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        let value = if muted { "mention" } else { "all" };
        if let Err(error) = self
            .client
            .update_channel_notify_props(&channel, &me, &[("mark_unread", value)])
            .await
        {
            log::warn!("muting {channel}: {error}");
            // Back to what the server has.
            let deltas = self
                .store
                .write()
                .expect("store lock")
                .set_muted(&channel, before.as_deref() == Some("mention"));
            self.emit_changes(deltas).await;
            self.emit(Event::Error(format!(
                "Muting the channel failed: {}",
                crate::auth::describe(&error)
            )))
            .await;
        }
    }

    /// Reports a request the user made that failed.
    async fn request_failed(&self, what: &str, error: &mm_api::ApiError) {
        log::warn!("{what}: {error}");
        self.emit(Event::Error(format!(
            "{what} failed: {}",
            crate::auth::describe(error)
        )))
        .await;
    }

    /// The webapp's Recent mentions: my mention keys, quoted, any of them, in all my teams.
    async fn load_mentions(&mut self) {
        let (keys, offset) = {
            let store = self.store.read().expect("store lock");
            let zone = store
                .users
                .get(&store.me)
                .map_or(mm_store::Zone::Local, |me| mm_store::Zone::of(me));
            (store.mention_search_keys(), zone.offset_seconds(now_ms()))
        };
        let terms = keys
            .iter()
            .map(|key| format!("\"{key}\""))
            .collect::<Vec<_>>()
            .join(" ");
        self.limiter.acquire().await;
        match self
            .client
            .search_posts(None, &terms, true, offset, 0, ACTIVITY_PAGE)
            .await
        {
            Ok(list) => {
                self.fetch_missing_authors(&list, Priority::Interactive);
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_post_list(true, &list);
                self.emit_changes(deltas).await;
            }
            Err(error) => self.request_failed("Searching mentions", &error).await,
        }
    }

    /// A page of the Search tab's search (`searchPostsWithParams`): the posts, their authors,
    /// and the names of chats in them that I'm not a member of.
    async fn search_posts(&mut self, terms: String, team: Option<TeamId>, page: u32) {
        let (deltas, offset) = {
            let mut store = self.store.write().expect("store lock");
            let zone = store
                .users
                .get(&store.me)
                .map_or(mm_store::Zone::Local, |me| mm_store::Zone::of(me));
            (
                store.start_search(&terms, team.as_ref()),
                zone.offset_seconds(now_ms()),
            )
        };
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        let result = self
            .client
            .search_posts(team.as_ref(), &terms, false, offset, page, SEARCH_TAB_PAGE)
            .await;
        let unknown: Vec<ChannelId> = match &result {
            Ok(list) => {
                self.fetch_missing_authors(list, Priority::Interactive);
                let store = self.store.read().expect("store lock");
                let mut unknown: Vec<ChannelId> = list
                    .ordered()
                    .map(|post| post.channel_id.clone())
                    .filter(|channel| !store.channels.contains_key(channel))
                    .collect();
                unknown.sort();
                unknown.dedup();
                unknown
            }
            Err(_) => Vec::new(),
        };
        let result = result.map_err(|error| {
            log::warn!("search: {error}");
            crate::auth::describe(&error)
        });
        let deltas = self.store.write().expect("store lock").set_search_page(
            &terms,
            team.as_ref(),
            page,
            SEARCH_TAB_PAGE,
            result,
        );
        self.emit_changes(deltas).await;
        let mut names = HashMap::new();
        for channel in unknown {
            self.limiter.acquire().await;
            match self.client.channel(&channel).await {
                Ok(info) => {
                    let name = if info.display_name.is_empty() {
                        info.name
                    } else {
                        info.display_name
                    };
                    names.insert(channel, name);
                }
                Err(error) => log::info!("search result chat {channel}: {error}"),
            }
        }
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_search_chat_names(names);
        self.emit_changes(deltas).await;
    }

    /// The team a command runs in: the chat's, or for a DM or GM my first team (the webapp
    /// uses the team being looked at).
    fn command_team(&self, channel: &ChannelId) -> Option<TeamId> {
        let store = self.store.read().expect("store lock");
        store
            .channels
            .get(channel)
            .map(|info| info.team_id.clone())
            .filter(|team| !team.is_empty())
            .or_else(|| store.team_members.keys().min().cloned())
    }

    /// A command or message button answered with this trigger: a dialog for it may open
    /// (also one that arrived first).
    async fn set_dialog_trigger(&mut self, trigger: String) {
        if trigger.is_empty() {
            return;
        }
        if let Some(dialog) = self
            .early_dialog
            .take_if(|dialog| dialog.trigger_id == trigger)
        {
            self.dialog_trigger = None;
            self.emit(Event::OpenDialog(dialog)).await;
        } else {
            self.dialog_trigger = Some(trigger);
        }
    }

    /// `open_dialog`: shown when it answers my last trigger, else kept until that arrives.
    async fn on_open_dialog(&mut self, dialog: Box<mm_model::OpenDialogRequest>) {
        if self.dialog_trigger.as_deref() == Some(dialog.trigger_id.as_str()) {
            self.dialog_trigger = None;
            self.emit(Event::OpenDialog(dialog)).await;
        } else {
            self.early_dialog = Some(dialog);
        }
    }

    async fn submit_dialog(
        &mut self,
        dialog: Box<mm_model::OpenDialogRequest>,
        submission: serde_json::Map<String, serde_json::Value>,
        cancelled: bool,
    ) {
        let team = if dialog.channel_id.is_empty() {
            let store = self.store.read().expect("store lock");
            store.team_members.keys().min().cloned()
        } else {
            self.command_team(&ChannelId::from(dialog.channel_id.as_str()))
        };
        let me = self.store.read().expect("store lock").me.clone();
        let request = serde_json::json!({
            "url": dialog.url,
            "callback_id": dialog.dialog.callback_id,
            "state": dialog.dialog.state,
            "user_id": me,
            "channel_id": dialog.channel_id,
            "team_id": team.map(|team| team.to_string()).unwrap_or_default(),
            "submission": submission,
            "cancelled": cancelled,
        });
        self.limiter.acquire().await;
        let result = self.client.submit_dialog(&request).await.map_err(|error| {
            error
                .app_error()
                .map(|app| app.message.clone())
                .unwrap_or_else(|| crate::auth::describe(&error))
        });
        self.emit(Event::DialogSubmitted {
            callback_id: dialog.dialog.callback_id.clone(),
            result,
        })
        .await;
    }

    async fn execute_command(&mut self, channel: ChannelId, root: PostId, command: String) {
        let result = match self.command_team(&channel) {
            None => Err(crate::CommandError {
                message: "Commands need a team.".to_owned(),
                not_found: false,
            }),
            Some(team) => {
                self.limiter.acquire().await;
                self.client
                    .execute_command(&channel, &team, &root, &command)
                    .await
                    .map_err(|error| crate::CommandError {
                        not_found: error
                            .app_error()
                            .is_some_and(|app| app.id == mm_model::error::ids::COMMAND_NOT_FOUND),
                        message: error
                            .app_error()
                            .map(|app| app.message.clone())
                            .unwrap_or_else(|| crate::auth::describe(&error)),
                    })
            }
        };
        if let Err(error) = &result {
            log::info!("command failed: {}", error.message);
        }
        if let Ok(response) = &result {
            self.set_dialog_trigger(response.trigger_id.clone()).await;
        }
        self.emit(Event::CommandDone {
            channel,
            root,
            command,
            result,
        })
        .await;
    }

    /// My preferences, shown at once and saved; put back as they were if the server refuses.
    async fn save_preferences(&mut self, mut preferences: Vec<mm_model::Preference>) {
        let (me, before) = {
            let store = self.store.read().expect("store lock");
            let before: Vec<Option<String>> = preferences
                .iter()
                .map(|p| store.preference(&p.category, &p.name).map(str::to_owned))
                .collect();
            (store.me.clone(), before)
        };
        for preference in &mut preferences {
            preference.user_id = me.clone();
        }
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .put_preferences(&preferences);
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        if let Err(error) = self.client.save_preferences(&me, &preferences).await {
            let (restore, remove): (Vec<_>, Vec<_>) = preferences
                .into_iter()
                .zip(before)
                .partition(|(_, old)| old.is_some());
            let restore: Vec<mm_model::Preference> = restore
                .into_iter()
                .map(|(p, old)| mm_model::Preference {
                    value: old.unwrap_or_default(),
                    ..p
                })
                .collect();
            let remove: Vec<mm_model::Preference> = remove.into_iter().map(|(p, _)| p).collect();
            let deltas = {
                let mut store = self.store.write().expect("store lock");
                let mut deltas = store.put_preferences(&restore);
                deltas.extend(store.remove_preferences(&remove));
                deltas
            };
            self.emit_changes(deltas).await;
            self.request_failed("Saving your settings", &error).await;
        }
    }

    /// My notification settings, shown at once and saved (the server replaces the whole set,
    /// so all of them go); put back as they were if the server refuses.
    /// My sessions and, where the server allows them, my personal access tokens.
    async fn load_security(&mut self) {
        self.limiter.acquire().await;
        match self.client.my_sessions().await {
            Ok(sessions) => {
                let sessions = sessions
                    .into_iter()
                    .filter(|session| !session.is_access_token())
                    .collect();
                self.emit(Event::Sessions(sessions)).await;
            }
            Err(error) => self.request_failed("Listing your sessions", &error).await,
        }
        let enabled = self
            .store
            .read()
            .expect("store lock")
            .config
            .get("EnableUserAccessTokens")
            == Some("true");
        if !enabled {
            self.emit(Event::AccessTokens(None)).await;
            return;
        }
        self.limiter.acquire().await;
        match self.client.my_access_tokens().await {
            Ok(tokens) => self.emit(Event::AccessTokens(Some(tokens))).await,
            // Without the permission to make tokens the list is refused: not offered.
            Err(error) if error.status() == Some(403) => self.emit(Event::AccessTokens(None)).await,
            Err(error) => {
                self.request_failed("Listing your access tokens", &error)
                    .await
            }
        }
    }

    /// The store takes my user as the server has it now.
    async fn update_me(&mut self, user: mm_model::User) {
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .add_users(vec![user]);
        self.emit_changes(deltas).await;
    }

    async fn refresh_me(&mut self) {
        self.limiter.acquire().await;
        match self.client.me().await {
            Ok(user) => self.update_me(user).await,
            Err(error) => log::warn!("me: {error}"),
        }
    }

    async fn set_notify_props(&mut self, props: Vec<(String, String)>) {
        let before = {
            let store = self.store.read().expect("store lock");
            let Some(me) = store.users.get(&store.me) else {
                return;
            };
            me.notify_props.clone()
        };
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_my_notify_props(&props);
        self.emit_changes(deltas).await;
        let all = {
            let store = self.store.read().expect("store lock");
            store
                .users
                .get(&store.me)
                .map(|me| me.notify_props.clone())
                .unwrap_or_default()
        };
        self.limiter.acquire().await;
        match self
            .client
            .patch_me(&serde_json::json!({ "notify_props": all }))
            .await
        {
            Ok(user) => {
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_my_notify_props(&user.notify_props.into_iter().collect::<Vec<_>>());
                self.emit_changes(deltas).await;
            }
            Err(error) => {
                let restore: Vec<(String, String)> = props
                    .iter()
                    .map(|(key, _)| (key.clone(), before.get(key).cloned().unwrap_or_default()))
                    .collect();
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_my_notify_props(&restore);
                self.emit_changes(deltas).await;
                self.request_failed("Saving your notification settings", &error)
                    .await;
            }
        }
    }

    /// My timezone, shown at once and saved; put back if the server refuses.
    async fn set_timezone(&mut self, timezone: HashMap<String, String>) {
        let before = {
            let store = self.store.read().expect("store lock");
            let Some(me) = store.users.get(&store.me) else {
                return;
            };
            me.timezone.clone()
        };
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_my_timezone(timezone.clone());
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        if let Err(error) = self
            .client
            .patch_me(&serde_json::json!({ "timezone": timezone }))
            .await
        {
            let deltas = self
                .store
                .write()
                .expect("store lock")
                .set_my_timezone(before);
            self.emit_changes(deltas).await;
            self.request_failed("Saving your timezone", &error).await;
        }
    }

    /// My notification settings for a channel, shown at once and saved; put back if the
    /// server refuses.
    async fn set_channel_notify_props(&mut self, channel: ChannelId, props: Vec<(String, String)>) {
        let (me, before) = {
            let store = self.store.read().expect("store lock");
            let before: Vec<(String, String)> = store
                .channel_members
                .get(&channel)
                .map(|member| {
                    props
                        .iter()
                        .map(|(key, _)| {
                            let old = member.notify_props.get(key).cloned().unwrap_or_default();
                            (key.clone(), old)
                        })
                        .collect()
                })
                .unwrap_or_default();
            (store.me.clone(), before)
        };
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_channel_notify_props(&channel, &props);
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        let pairs: Vec<(&str, &str)> = props
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        if let Err(error) = self
            .client
            .update_channel_notify_props(&channel, &me, &pairs)
            .await
        {
            let deltas = self
                .store
                .write()
                .expect("store lock")
                .set_channel_notify_props(&channel, &before);
            self.emit_changes(deltas).await;
            self.request_failed("Saving the channel's notification settings", &error)
                .await;
        }
    }

    /// Collapsed Reply Threads was turned on or off (here, in the webapp, or by the server's
    /// config): the timelines are loaded again, the open chat's first.
    async fn reload_timelines(&mut self) {
        log::info!("collapsed reply threads changed: loading the chats again");
        let deltas = self.store.write().expect("store lock").reset_timelines();
        self.emit_changes(deltas).await;
        if let Some(channel) = self.open_channel.clone() {
            self.open_channel(channel).await;
        }
        self.plan_eager();
    }

    async fn close_direct_chat(&mut self, channel: ChannelId) {
        let preference = {
            let store = self.store.read().expect("store lock");
            store
                .channels
                .get(&channel)
                .and_then(|info| store.show_preference_key(info))
                .map(|(category, name)| mm_model::Preference {
                    user_id: store.me.clone(),
                    category: category.to_owned(),
                    name,
                    value: "false".to_owned(),
                })
        };
        let Some(preference) = preference else {
            return;
        };
        self.limiter.acquire().await;
        match self
            .client
            .save_preferences(&preference.user_id, std::slice::from_ref(&preference))
            .await
        {
            Ok(()) => {
                self.show_preferences_sent
                    .remove(&(preference.category.clone(), preference.name.clone()));
                self.store
                    .write()
                    .expect("store lock")
                    .preferences
                    .insert((preference.category, preference.name), preference.value);
                self.emit_changes(vec![StoreDelta::PreferencesChanged])
                    .await;
            }
            Err(error) => self.request_failed("Closing the chat", &error).await,
        }
    }

    async fn command_suggestions(&mut self, channel: ChannelId, root: PostId, input: String) {
        let Some(team) = self.command_team(&channel) else {
            return;
        };
        self.limiter.acquire().await;
        let suggestions = self
            .client
            .command_suggestions(&team, &channel, &root, &input)
            .await
            .unwrap_or_else(|error| {
                log::info!("command suggestions: {error}");
                Vec::new()
            });
        self.emit(Event::CommandSuggestions {
            channel,
            input,
            suggestions,
        })
        .await;
    }

    /// A page of the Search tab's file search (`searchFilesWithParams`). Files of my chats
    /// join the cache and the download queue, as the Files explorer's server search does;
    /// files of chats I'm not in don't.
    async fn search_tab_files(&mut self, terms: String, team: Option<TeamId>, page: u32) {
        let (deltas, offset) = {
            let mut store = self.store.write().expect("store lock");
            let zone = store
                .users
                .get(&store.me)
                .map_or(mm_store::Zone::Local, |me| mm_store::Zone::of(me));
            (
                store.start_file_search(&terms, team.as_ref()),
                zone.offset_seconds(now_ms()),
            )
        };
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        let result = self
            .client
            .search_files(team.as_ref(), &terms, offset, page, SEARCH_TAB_PAGE)
            .await
            .map(|list| list.ordered().cloned().collect::<Vec<_>>())
            .map_err(|error| {
                log::warn!("file search: {error}");
                crate::auth::describe(&error)
            });
        if let Ok(found) = &result {
            let mine: Vec<mm_model::FileInfo> = {
                let store = self.store.read().expect("store lock");
                found
                    .iter()
                    .filter(|info| info.delete_at == 0)
                    .filter(|info| store.channels.contains_key(&info.channel_id))
                    .cloned()
                    .collect()
            };
            if !mine.is_empty() {
                if let Some(writer) = &self.writer {
                    let _ = writer.send(vec![Op::PutFiles(mine.clone())]);
                }
                self.files.push_new(mine);
                self.pump_files();
            }
            let authors: Vec<UserId> = {
                let store = self.store.read().expect("store lock");
                let mut authors: Vec<UserId> = found
                    .iter()
                    .map(|info| info.user_id.clone())
                    .filter(|user| !user.as_str().is_empty() && !store.users.contains_key(user))
                    .collect();
                authors.sort();
                authors.dedup();
                authors
            };
            if !authors.is_empty() {
                self.fetch(mm_store::Fetch::Users(authors)).await;
            }
        }
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_file_search_page(&terms, team.as_ref(), page, SEARCH_TAB_PAGE, result);
        self.emit_changes(deltas).await;
    }

    /// History's server pass: the webapp's search with `in:` the chat, in its team.
    /// The first (or a later) page of a chat's file list; `None` for unknown chats.
    fn chat_files_job(&self, channel: &ChannelId, page: u32) -> Option<Job> {
        let store = self.store.read().expect("store lock");
        let info = store.channels.get(channel)?;
        Some(Job::ChatFiles {
            channel: channel.clone(),
            team: Some(info.team_id.clone()).filter(|team| !team.is_empty()),
            page,
        })
    }

    /// Lists the files of chats whose list isn't complete yet, at the lowest priority
    /// (§10.9). Not when automatic downloads are off: the list is for them.
    fn plan_chat_files(&mut self) {
        if self.config.sync.files.auto == files::AutoDownload::Off {
            return;
        }
        let Some(reader) = self.files_reader.as_mut() else {
            return;
        };
        let listed = match mm_cache::listed_chats(reader) {
            Ok(listed) => listed,
            Err(error) => {
                log::error!("chat file lists: {error}");
                return;
            }
        };
        let channels: Vec<ChannelId> = {
            let store = self.store.read().expect("store lock");
            scheduler::channel_order(&store)
                .into_iter()
                .filter(|channel| !listed.contains(channel))
                .collect()
        };
        for channel in channels {
            if let Some(job) = self.chat_files_job(&channel, 0) {
                self.queue.push(Priority::Sweep, job);
            }
        }
    }

    /// Searches files on the server for the Files tab: in a chat (its team, or across teams
    /// for a DM or GM), or everywhere.
    async fn search_files(&mut self, query: String, channel: Option<ChannelId>) {
        let result = self.find_files(&query, channel.as_ref()).await;
        self.emit(Event::FilesFound { query, result }).await;
    }

    /// Files matching `query` on the server, in one chat or everywhere; they go into the
    /// cache and the download queue.
    async fn find_files(
        &mut self,
        query: &str,
        channel: Option<&ChannelId>,
    ) -> Result<Vec<mm_model::FileInfo>, String> {
        let (team, terms) = {
            let store = self.store.read().expect("store lock");
            match channel {
                Some(channel) => (
                    store
                        .channels
                        .get(channel)
                        .map(|info| info.team_id.clone())
                        .filter(|team| !team.is_empty()),
                    format!("{query} channel:{channel}"),
                ),
                None => (None, query.to_owned()),
            }
        };
        self.limiter.acquire().await;
        let result = self
            .client
            .search_files(team.as_ref(), &terms, 0, 0, scheduler::FILES_PAGE)
            .await
            .map(|list| {
                list.ordered()
                    .filter(|info| info.delete_at == 0)
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .map_err(|error| error.to_string());
        if let Ok(found) = &result {
            if let Some(writer) = &self.writer {
                let _ = writer.send(vec![Op::PutFiles(found.clone())]);
            }
            self.files.push_new(found.iter().cloned());
        }
        result
    }

    /// Adds the messages of the chat's files matching `query` on the server to a search's
    /// posts (History's 📎 scope): those not loaded are fetched by id.
    async fn add_file_posts(
        &mut self,
        channel: &ChannelId,
        query: &str,
        list: &mut mm_model::PostList,
    ) {
        let found = match self.find_files(query, Some(channel)).await {
            Ok(found) => found,
            Err(error) => {
                log::warn!("server file search in {channel}: {error}");
                return;
            }
        };
        let mut wanted: Vec<PostId> = Vec::new();
        for info in found {
            let post = info.post_id;
            if post.is_empty() || list.posts.contains_key(&post) || wanted.contains(&post) {
                continue;
            }
            wanted.push(post);
        }
        let mut missing = Vec::new();
        {
            let store = self.store.read().expect("store lock");
            for id in wanted {
                match store.posts.get(&id) {
                    Some(post) => {
                        list.order.push(id.clone());
                        list.posts.insert(id, (**post).clone());
                    }
                    None => missing.push(id),
                }
            }
        }
        if missing.is_empty() {
            return;
        }
        missing.truncate(FILE_POSTS);
        self.limiter.acquire().await;
        match self.client.posts_by_ids(&missing).await {
            Ok(posts) => {
                for post in posts {
                    if post.channel_id == *channel && !post.is_deleted() {
                        list.order.push(post.id.clone());
                        list.posts.insert(post.id.clone(), post);
                    }
                }
            }
            Err(error) => log::warn!("posts of the files found in {channel}: {error}"),
        }
    }

    async fn search_channel(&mut self, channel: ChannelId, query: String, files: bool) {
        let scope = {
            let store = self.store.read().expect("store lock");
            store.channels.get(&channel).and_then(|info| {
                let team = Some(info.team_id.clone())
                    .filter(|team| !team.is_empty())
                    .or_else(|| store.team_members.keys().min().cloned())?;
                let name = match info.channel_type {
                    ChannelType::Direct => {
                        let partner = mm_store::dm_partner(&info.name, &store.me)?;
                        format!("@{}", store.users.get(&partner)?.username)
                    }
                    _ => info.name.clone(),
                };
                let zone = store
                    .users
                    .get(&store.me)
                    .map_or(mm_store::Zone::Local, |me| mm_store::Zone::of(me));
                Some((team, name, zone.offset_seconds(now_ms())))
            })
        };
        let Some((team, name, offset)) = scope else {
            return;
        };
        let terms = format!("{query} in:{name}");
        self.limiter.acquire().await;
        let mut result = self
            .client
            .search_posts(Some(&team), &terms, false, offset, 0, SEARCH_PAGE)
            .await;
        if files && let Ok(list) = &mut result {
            self.add_file_posts(&channel, &query, list).await;
        }
        if let Ok(list) = &result {
            self.fetch_missing_authors(list, Priority::Interactive);
        }
        let result = result.map_err(|error| {
            log::warn!("server search in {channel}: {error}");
            crate::auth::describe(&error)
        });
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_server_search(channel, query, result);
        self.emit_changes(deltas).await;
    }

    /// Saves a scheduled post on the server and lists it here (my own WebSocket isn't told).
    async fn schedule_post(&mut self, post: mm_model::ScheduledPost) {
        let (channel, root) = (post.channel_id.clone(), post.root_id.clone());
        let connection = self.connection_id();
        self.limiter.acquire().await;
        let result = match self.client.create_scheduled_post(&post, &connection).await {
            Ok(saved) => {
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .upsert_scheduled(&saved);
                self.emit_changes(deltas).await;
                Ok(saved.scheduled_at)
            }
            Err(error) => {
                log::info!("scheduling a post: {error}");
                Err(error
                    .app_error()
                    .map(|app| app.message.clone())
                    .unwrap_or_else(|| crate::auth::describe(&error)))
            }
        };
        self.emit(Event::Scheduled {
            channel,
            root,
            result,
        })
        .await;
    }

    /// My scheduled posts of every team, where the server has them: the composers' lines
    /// count them (ReportedIssues.md COMP-003), and the server's events keep them current.
    async fn sync_scheduled(&mut self) {
        let teams = {
            let store = self.store.read().expect("store lock");
            if !store.scheduled_posts_enabled() {
                return;
            }
            let mut teams: Vec<_> = store
                .teams
                .values()
                .filter(|team| team.delete_at == 0)
                .map(|team| team.id.clone())
                .collect();
            teams.sort();
            teams
        };
        for team in teams {
            self.load_scheduled(team).await;
        }
    }

    async fn load_scheduled(&mut self, team: TeamId) {
        self.limiter.acquire().await;
        match self.client.scheduled_posts(&team).await {
            Ok(posts) => {
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_scheduled(team, posts);
                self.emit_changes(deltas).await;
            }
            // Servers before scheduled posts (or with them off) answer 404/501: an empty list.
            Err(error) => {
                log::info!("scheduled posts of {team}: {error}");
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_scheduled(team, Vec::new());
                self.emit_changes(deltas).await;
            }
        }
    }

    /// Moves `emoji` up in my recently used ones (`recent_emojis`), here and on the server.
    async fn use_emoji(&mut self, emoji: &str) {
        let me = self.store.read().expect("store lock").me.clone();
        let preference = self
            .store
            .read()
            .expect("store lock")
            .recent_emojis_after(emoji);
        let preferences = std::slice::from_ref(&preference);
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .put_preferences(preferences);
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        if let Err(error) = self.client.save_preferences(&me, preferences).await {
            log::warn!("saving the recent emoji: {error}");
        }
    }

    async fn react(&mut self, post: PostId, emoji: String, add: bool) {
        let me = self.store.read().expect("store lock").me.clone();
        if add {
            self.use_emoji(&emoji).await;
            self.limiter.acquire().await;
            match self.client.add_reaction(&me, &post, &emoji).await {
                Ok(reaction) => {
                    let deltas = self
                        .store
                        .write()
                        .expect("store lock")
                        .put_reaction(&reaction, true);
                    self.emit_changes(deltas).await;
                }
                Err(error) => self.request_failed("Adding the reaction", &error).await,
            }
        } else {
            self.limiter.acquire().await;
            match self.client.remove_reaction(&me, &post, &emoji).await {
                Ok(()) => {
                    let reaction = mm_model::Reaction {
                        user_id: me,
                        post_id: post,
                        emoji_name: emoji,
                        ..mm_model::Reaction::default()
                    };
                    let deltas = self
                        .store
                        .write()
                        .expect("store lock")
                        .put_reaction(&reaction, false);
                    self.emit_changes(deltas).await;
                }
                Err(error) => self.request_failed("Removing the reaction", &error).await,
            }
        }
    }

    async fn pin_post(&mut self, post: PostId, pinned: bool) {
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_post_pinned(&post, pinned);
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        if let Err(error) = self.client.pin_post(&post, pinned).await {
            let deltas = self
                .store
                .write()
                .expect("store lock")
                .set_post_pinned(&post, !pinned);
            self.emit_changes(deltas).await;
            let what = if pinned {
                "Pinning the message"
            } else {
                "Unpinning the message"
            };
            self.request_failed(what, &error).await;
        }
    }

    async fn save_post(&mut self, post: PostId, saved: bool) {
        let me = self.store.read().expect("store lock").me.clone();
        let preference = Preference {
            user_id: me.clone(),
            category: mm_model::preference::keys::FLAGGED_POST.to_owned(),
            name: post.to_string(),
            value: "true".to_owned(),
        };
        let preferences = std::slice::from_ref(&preference);
        let deltas = {
            let mut store = self.store.write().expect("store lock");
            if saved {
                store.put_preferences(preferences)
            } else {
                store.remove_preferences(preferences)
            }
        };
        self.emit_changes(deltas).await;
        self.limiter.acquire().await;
        let result = if saved {
            self.client.save_preferences(&me, preferences).await
        } else {
            self.client.delete_preferences(&me, preferences).await
        };
        if let Err(error) = result {
            let deltas = {
                let mut store = self.store.write().expect("store lock");
                if saved {
                    store.remove_preferences(preferences)
                } else {
                    store.put_preferences(preferences)
                }
            };
            self.emit_changes(deltas).await;
            let what = if saved {
                "Saving the message"
            } else {
                "Removing the message from Saved"
            };
            self.request_failed(what, &error).await;
        }
    }

    /// The team for a thread request: the channel's, or for a DM or GM one of mine (the
    /// webapp uses the current team; the server only checks the channel).
    fn thread_team(&self, post: &PostId) -> Option<(UserId, TeamId, PostId)> {
        let store = self.store.read().expect("store lock");
        let post = store.posts.get(post)?;
        let root = if post.is_root() {
            post.id.clone()
        } else {
            post.root_id.clone()
        };
        let team = store
            .channels
            .get(&post.channel_id)
            .map(|channel| channel.team_id.clone())
            .filter(|team| !team.is_empty())
            .or_else(|| store.team_members.keys().min().cloned())?;
        Some((store.me.clone(), team, root))
    }

    async fn mark_unread(&mut self, post: PostId, in_thread: bool) {
        let (me, crt) = {
            let store = self.store.read().expect("store lock");
            (store.me.clone(), store.crt_enabled())
        };
        self.limiter.acquire().await;
        let result = if in_thread && crt {
            let Some((me, team, root)) = self.thread_team(&post) else {
                return;
            };
            self.client
                .set_thread_unread(&me, &team, &root, &post)
                .await
        } else {
            self.client.set_post_unread(&me, &post, crt).await
        };
        if let Err(error) = result {
            self.request_failed("Marking as unread", &error).await;
        }
    }

    async fn follow_thread(&mut self, root: PostId, follow: bool) {
        let Some((me, team, root)) = self.thread_team(&root) else {
            return;
        };
        self.limiter.acquire().await;
        if let Err(error) = self.client.follow_thread(&me, &team, &root, follow).await {
            let what = if follow {
                "Following the thread"
            } else {
                "Unfollowing the thread"
            };
            self.request_failed(what, &error).await;
        }
    }

    async fn load_members(&mut self, channel: ChannelId) {
        self.limiter.acquire().await;
        let users = match self
            .client
            .users_in_channel(&channel, 0, MEMBERS_PAGE)
            .await
        {
            Ok(users) => users,
            Err(error) => {
                log::warn!("members of {channel}: {error}");
                return;
            }
        };
        let ids: Vec<UserId> = users.iter().map(|user| user.id.clone()).collect();
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .set_channel_users(channel, users);
        self.emit_changes(deltas).await;
        for batch in ids.chunks(USER_BATCH) {
            self.limiter.acquire().await;
            match self.client.statuses_by_ids(batch).await {
                Ok(statuses) => {
                    let deltas = self
                        .store
                        .write()
                        .expect("store lock")
                        .set_statuses(statuses);
                    self.emit_changes(deltas).await;
                }
                Err(error) => log::warn!("statuses: {error}"),
            }
        }
    }

    async fn load_pinned(&mut self, channel: ChannelId) {
        self.limiter.acquire().await;
        match self.client.pinned_posts(&channel).await {
            Ok(list) => {
                self.fetch_missing_authors(&list, Priority::Interactive);
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_pinned(channel, &list);
                self.emit_changes(deltas).await;
            }
            Err(error) => log::warn!("pinned posts of {channel}: {error}"),
        }
    }

    async fn set_category_collapsed(
        &mut self,
        team: TeamId,
        category: CategoryId,
        collapsed: bool,
    ) {
        let updated = {
            let mut store = self.store.write().expect("store lock");
            let Some(entry) = store
                .categories
                .get_mut(&team)
                .and_then(|categories| categories.iter_mut().find(|c| c.id == category))
            else {
                return;
            };
            if entry.collapsed == collapsed {
                return;
            }
            entry.collapsed = collapsed;
            entry.clone()
        };
        self.emit_changes(vec![StoreDelta::CategoriesChanged(team.clone())])
            .await;
        self.limiter.acquire().await;
        if let Err(error) = self.client.update_sidebar_category(&updated).await {
            log::warn!("saving category {category}: {error}");
            self.emit(Event::Error(format!(
                "The category couldn't be saved on the server: {}",
                crate::auth::describe(&error)
            )))
            .await;
            let me = self.store.read().expect("store lock").me.clone();
            self.limiter.acquire().await;
            match self.client.sidebar_categories(&me, &team).await {
                Ok(categories) => {
                    self.store
                        .write()
                        .expect("store lock")
                        .set_categories(team.clone(), categories);
                    self.emit_changes(vec![StoreDelta::CategoriesChanged(team)])
                        .await;
                }
                Err(error) => log::warn!("categories of {team}: {error}"),
            }
        }
    }

    async fn open_channel(&mut self, channel: ChannelId) {
        let previous = self.open_channel.replace(channel.clone());
        if let Some(sense) = &self.sense {
            sense.send(sense::Request::Active(Some(channel.clone())));
        }
        let (needs_posts, unread, last_viewed_at) = {
            let mut store = self.store.write().expect("store lock");
            if let Some(previous) = &previous
                && *previous != channel
            {
                store.manually_unread.remove(previous);
            }
            store.viewing = self.focused.then(|| channel.clone());
            let needs_posts = store
                .timelines
                .get(&channel)
                .is_none_or(|timeline| !timeline.has_recent());
            let unread = store
                .channel_unread(&channel)
                .is_some_and(|unread| unread.messages > 0);
            let last_viewed_at = store
                .channel_members
                .get(&channel)
                .map_or(0, |member| member.last_viewed_at);
            (needs_posts, unread, last_viewed_at)
        };
        self.emit(Event::ChannelOpened {
            channel: channel.clone(),
            last_viewed_at,
        })
        .await;
        if needs_posts {
            self.enqueue(
                Priority::Interactive,
                Job::Open {
                    channel: channel.clone(),
                    unread,
                },
            );
        } else if self.config.sync.backfill != crate::Backfill::All {
            // Not backfilled with the others: its history comes while it is on screen.
            let anchor = scheduler::backfill_anchor(
                &self.store.read().expect("store lock"),
                &channel,
                self.config.sync.history,
                now_ms(),
            );
            if let Some(anchor) = anchor {
                self.enqueue(
                    Priority::Backfill,
                    Job::Backfill {
                        channel: channel.clone(),
                        anchor,
                    },
                );
            }
        }
        if self.focused {
            self.mark_viewed(&channel).await;
        }
        self.fetch_stats(channel);
    }

    /// The member count for the channel header.
    fn fetch_stats(&self, channel: ChannelId) {
        let client = self.client.clone();
        let limiter = self.limiter.clone();
        let internal = self.internal_tx.clone();
        tokio::spawn(async move {
            limiter.acquire().await;
            let result = client.channel_stats(&channel).await;
            let _ = internal.send(Internal::Stats(result)).await;
        });
    }

    /// A file the user opened: [`Event::FileReady`] at once when it is on disk, else it is
    /// downloaded first in line.
    async fn open_file(&mut self, info: mm_model::FileInfo) {
        let Some(dir) = self.account_dir.clone() else {
            return;
        };
        let path = files::file_path(&dir, &info);
        if path.is_file() {
            if let Some(writer) = &self.writer {
                let _ = writer.send(vec![Op::TouchFile {
                    id: info.id.clone(),
                    at: now_ms(),
                }]);
            }
            self.emit(Event::FileReady { id: info.id, path }).await;
            return;
        }
        let refusal = if self.config.offline {
            Some("Offline: the file isn't downloaded")
        } else if !attachments_enabled(&self.store.read().expect("store lock").config) {
            Some("File attachments are turned off on this server")
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.emit(Event::FileFailed {
                id: info.id,
                error: refusal.to_owned(),
            })
            .await;
            return;
        }
        self.files.want(info, Kind::Full);
        self.pump_files();
    }

    /// Starts downloads while there is room: the user's first; the background's when online,
    /// not paused and allowed.
    fn pump_files(&mut self) {
        let Some(dir) = self.account_dir.clone() else {
            return;
        };
        if self.config.offline {
            return;
        }
        let background = self.online
            && !self.sync_paused
            && attachments_enabled(&self.store.read().expect("store lock").config);
        if background && self.files.background_is_empty() {
            self.refill_files();
        }
        while self.files.running() < files::CONCURRENT {
            let Some(task) = self.files.next(background) else {
                break;
            };
            let client = self.client.clone();
            let limiter = self.limiter.clone();
            let internal = self.internal_tx.clone();
            let settings = self.config.sync.files;
            let id = task.info.id.clone();
            let progress_tx = internal.clone();
            let mut last = None::<Instant>;
            let progress: files::Progress = Box::new(move |done, total| {
                let now = Instant::now();
                let finished = total == Some(done);
                if !finished && last.is_some_and(|last| now - last < PROGRESS_EVERY) {
                    return;
                }
                last = Some(now);
                let _ = progress_tx.try_send(Internal::FileProgress {
                    id: id.clone(),
                    done,
                    total,
                });
            });
            let (start_tx, start_rx) = tokio::sync::oneshot::channel();
            let run_task = task.clone();
            let dir = dir.clone();
            let handle = tokio::spawn(async move {
                let Ok(interactive) = start_rx.await else {
                    return;
                };
                let finished = files::run(
                    client,
                    limiter,
                    dir,
                    settings,
                    run_task,
                    interactive,
                    progress,
                )
                .await;
                let _ = internal.send(Internal::FileDone(Box::new(finished))).await;
            });
            let interactive = self.files.start(&task, handle.abort_handle());
            let _ = start_tx.send(interactive);
        }
    }

    /// Tops the background queue up from the cache: pending and failed files, newest first,
    /// the open chat's first.
    fn refill_files(&mut self) {
        let Some(reader) = self.files_reader.as_mut() else {
            return;
        };
        let wanted = [mm_cache::DlState::Pending, mm_cache::DlState::Failed];
        let mut list = match self.open_channel.as_ref() {
            Some(open) => mm_cache::channel_files(reader, open)
                .map(|files| {
                    files
                        .into_iter()
                        .filter(|file| wanted.contains(&file.dl_state))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
            None => Vec::new(),
        };
        match mm_cache::files_in(reader, &wanted, files::REFILL) {
            Ok(more) => list.extend(more),
            Err(error) => log::error!("files queue: {error}"),
        }
        self.files_pending = mm_cache::file_counts(reader)
            .map(|counts| {
                counts
                    .iter()
                    .filter(|(state, _)| *state == mm_cache::DlState::Pending)
                    .map(|(_, count)| count.files.max(0) as usize)
                    .sum()
            })
            .unwrap_or(0);
        self.files
            .refill(list, self.open_channel.as_ref(), now_ms());
    }

    async fn on_file_done(&mut self, finished: files::Finished) {
        self.files.finish(&finished, now_ms());
        let id = finished.info.id.clone();
        if finished.thumbnails {
            self.emit(Event::FileThumbnail(id.clone())).await;
        }
        if let Some(download) = finished.download.clone()
            && let Some(writer) = &self.writer
        {
            let mut ops = vec![Op::SetFileDownload(download)];
            if finished.interactive && finished.ready.is_some() {
                ops.push(Op::TouchFile {
                    id: id.clone(),
                    at: now_ms(),
                });
            }
            let _ = writer.send(ops);
        }
        if let Some(path) = finished.ready {
            self.emit(Event::FileReady {
                id: id.clone(),
                path,
            })
            .await;
            self.texts.push(finished.info.clone());
            self.pump_texts();
            self.evict_files(&id);
        } else if finished.interactive
            && finished.kind == Kind::Full
            && let Some(error) = finished.error
        {
            self.emit(Event::FileFailed { id, error }).await;
        }
        self.pump_files();
        self.emit_sync_status(false).await;
    }

    /// New Offline & sync settings, applied at once.
    async fn set_sync(&mut self, settings: SyncSettings) {
        let old = std::mem::replace(&mut self.config.sync, settings.clone());
        if old == settings {
            return;
        }
        log::info!("sync: new settings {settings:?}");
        if old.rate != settings.rate {
            self.limiter.set_rate(settings.rate).await;
        }
        if self.config.offline {
            return;
        }
        if old.files != settings.files {
            self.requeue_skipped();
            let smaller = match (old.files.quota, settings.files.quota) {
                (_, None) => false,
                (None, Some(_)) => true,
                (Some(old), Some(new)) => new < old,
            };
            if smaller {
                self.evict_files(&mm_model::FileId::from(""));
            }
            self.pump_files();
        }
        if old.extract_text != settings.extract_text {
            self.pump_texts();
        }
        if old.former_retention != settings.former_retention {
            self.purge_former_chats();
        }
        if old.history != settings.history {
            self.prune_history().await;
        }
        if old.history != settings.history || old.backfill != settings.backfill {
            self.plan_eager();
        }
        self.emit_sync_status(true).await;
    }

    /// Local retention (MatterLite.md §8.3; M9 step 4b): history older than the window leaves
    /// the store and the cache ([`mm_store::Store::prune_history`]); after much, the cache file
    /// is vacuumed. Not offline, which leaves the cache as it is.
    async fn prune_history(&mut self) {
        if self.config.offline {
            return;
        }
        let Some(before) = crate::history_cutoff(self.config.sync.history, now_ms()) else {
            return;
        };
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .prune_history(before, PAGE as usize);
        let removed: usize = deltas
            .iter()
            .map(|delta| match delta {
                StoreDelta::PostsRemoved(posts) => posts.len(),
                _ => 0,
            })
            .sum();
        if removed > 0 {
            log::info!("cache: {removed} messages older than the history window removed");
        }
        self.emit_changes(deltas).await;
        if removed >= VACUUM_AFTER
            && let Some(writer) = &self.writer
        {
            let _ = writer.vacuum();
        }
    }

    /// Deletes downloaded attachments (of one chat, or all) from the disk; they become
    /// `evicted`, keeping their row and text. Thumbnails stay, and so do files downloading now.
    fn clear_attachments(&mut self, channel: Option<&ChannelId>) {
        let (Some(dir), Some(reader)) = (self.account_dir.clone(), self.files_reader.as_mut())
        else {
            return;
        };
        // Uploads without a post (a file bookmark) count too.
        let files: Vec<mm_cache::StoredFile> =
            mm_cache::files_in(reader, &[mm_cache::DlState::Done], i64::from(u32::MAX))
                .unwrap_or_else(|error| {
                    log::error!("clearing attachments: {error}");
                    Vec::new()
                })
                .into_iter()
                .filter(|file| channel.is_none_or(|channel| file.info.channel_id == *channel))
                .collect();
        let mut ops = Vec::new();
        for file in files.iter().filter(|file| {
            !self.files.is_running(&file.info.id) && !self.texts.is_running(&file.info.id)
        }) {
            let _ = std::fs::remove_file(files::file_path(&dir, &file.info));
            ops.push(Op::SetFileDownload(mm_cache::FileDownload {
                id: file.info.id.clone(),
                state: mm_cache::DlState::Evicted,
                local_path: None,
                error: None,
                attempts: file.dl_attempts,
                sha256: file.sha256.clone(),
            }));
        }
        log::info!("files: {} attachments cleared", ops.len());
        if let Some(writer) = &self.writer {
            let _ = writer.send(ops);
        }
    }

    /// Tells the UI once the writes are committed.
    async fn storage_changed(&mut self) {
        if let Some(writer) = &self.writer
            && let Err(error) = writer.flush()
        {
            log::error!("cache: {error}");
        }
        self.emit(Event::StorageChanged).await;
    }

    /// Files skipped for the old download settings that the new ones take: pending again.
    fn requeue_skipped(&mut self) {
        let Some(reader) = self.files_reader.as_mut() else {
            return;
        };
        let skipped = [
            mm_cache::DlState::SkippedSize,
            mm_cache::DlState::SkippedPolicy,
        ];
        let files: Vec<mm_cache::StoredFile> =
            match mm_cache::files_in(reader, &skipped, i64::from(u32::MAX)) {
                Ok(files) => files,
                Err(error) => {
                    log::error!("skipped files: {error}");
                    return;
                }
            };
        let settings = self.config.sync.files;
        let wanted: Vec<mm_cache::StoredFile> = files
            .into_iter()
            .filter(|file| files::skip(&file.info, &settings).is_none())
            .collect();
        if wanted.is_empty() {
            return;
        }
        log::info!("files: {} skipped files to download now", wanted.len());
        let ops = wanted
            .iter()
            .map(|file| {
                Op::SetFileDownload(mm_cache::FileDownload {
                    id: file.info.id.clone(),
                    state: mm_cache::DlState::Pending,
                    local_path: None,
                    error: None,
                    attempts: file.dl_attempts,
                    sha256: None,
                })
            })
            .collect();
        if let Some(writer) = &self.writer {
            let _ = writer.send(ops);
        }
        self.files_pending += wanted.len();
        self.files
            .requeue(wanted.into_iter().map(|file| file.info).collect());
    }

    /// Former chats past the (new) retention leave the cache.
    fn purge_former_chats(&mut self) {
        let (Some(retention), Some(reader)) = (
            self.config.sync.former_retention,
            self.files_reader.as_mut(),
        ) else {
            return;
        };
        let before = now_ms() - retention.as_millis() as i64;
        let expired = mm_cache::expired_former_chats(reader, before).unwrap_or_else(|error| {
            log::error!("former chats: {error}");
            Vec::new()
        });
        if !expired.is_empty()
            && let Some(writer) = &self.writer
        {
            log::info!("cache: {} former chats past their retention", expired.len());
            let _ = writer.send(expired.into_iter().map(Op::PurgeChannel).collect());
        }
    }

    /// Over the quota: the least recently opened files lose their bytes (not `keep`, just
    /// downloaded, nor any being downloaded).
    fn evict_files(&mut self, keep: &mm_model::FileId) {
        let (Some(quota), Some(dir)) = (self.config.sync.files.quota, self.account_dir.clone())
        else {
            return;
        };
        let Some(reader) = self.files_reader.as_mut() else {
            return;
        };
        // The writer may not have committed the newest downloads yet; the next one catches up.
        let used: i64 = mm_cache::file_counts(reader)
            .map(|counts| {
                counts
                    .iter()
                    .filter(|(state, _)| *state == mm_cache::DlState::Done)
                    .map(|(_, count)| count.bytes)
                    .sum()
            })
            .unwrap_or(0);
        if (used.max(0) as u64) <= quota {
            return;
        }
        // Without text extraction no file gets text: all are candidates.
        let with_text = self.config.sync.extract_text;
        let candidates = mm_cache::files_by_access(reader, 1000, with_text).unwrap_or_default();
        let keep = HashSet::from([keep.clone()]);
        let evict = files::to_evict(used.max(0) as u64, quota, &candidates, &keep);
        let mut ops = Vec::new();
        for file in candidates.iter().filter(|file| {
            evict.contains(&file.info.id)
                && !self.files.is_running(&file.info.id)
                && !self.texts.is_running(&file.info.id)
        }) {
            let _ = std::fs::remove_file(files::file_path(&dir, &file.info));
            ops.push(Op::SetFileDownload(mm_cache::FileDownload {
                id: file.info.id.clone(),
                state: mm_cache::DlState::Evicted,
                local_path: None,
                error: None,
                attempts: file.dl_attempts,
                sha256: file.sha256.clone(),
            }));
        }
        log::info!("files: evicted {} for the quota", ops.len());
        if let Some(writer) = &self.writer {
            let _ = writer.send(ops);
        }
    }

    /// Starts text extractions while there is room: files just downloaded first, then the
    /// backlog in the cache (§8.6). Not offline: its loop only serves the cache as it is.
    fn pump_texts(&mut self) {
        let (Some(dir), Some(_)) = (self.account_dir.clone(), self.writer.as_ref()) else {
            return;
        };
        if self.config.offline || !self.config.sync.extract_text {
            return;
        }
        let now = now_ms();
        if self.texts.wants_refill(now)
            && let Some(reader) = self.files_reader.as_mut()
        {
            match mm_cache::files_to_extract(
                reader,
                ml_extract::VERSION,
                self.open_channel.as_ref(),
                crate::texts::REFILL,
            ) {
                Ok(files) => self.texts.refill(files, now),
                Err(error) => {
                    log::error!("text extraction queue: {error}");
                    self.texts.refill(Vec::new(), now);
                }
            }
        }
        while let Some(info) = self.texts.next() {
            let internal = self.internal_tx.clone();
            let path = files::file_path(&dir, &info);
            let scratch = dir.clone();
            let id = info.id.clone();
            let handle = tokio::spawn(async move {
                let extracted = ml_extract::extract(path, info.name, &scratch).await;
                let _ = internal
                    .send(Internal::Extracted {
                        id: info.id,
                        extracted: Box::new(extracted),
                    })
                    .await;
            });
            self.texts.start(id, handle.abort_handle());
        }
    }

    async fn on_extracted(&mut self, id: mm_model::FileId, extracted: ml_extract::Extracted) {
        self.texts.finish(&id);
        if let Some(error) = &extracted.error {
            log::info!("files: no text from {id}: {error}");
        }
        if let Some(writer) = &self.writer {
            let _ = writer.send(vec![crate::texts::record(id.clone(), extracted, now_ms())]);
        }
        self.emit(Event::FileIndexed(id)).await;
        self.pump_texts();
    }

    /// Deletes the folders of files that are gone, off the loop.
    fn sweep_files(&mut self) {
        let (Some(dir), Some(reader)) = (self.account_dir.clone(), self.files_reader.as_mut())
        else {
            return;
        };
        let mut live = match mm_cache::live_file_ids(reader) {
            Ok(live) => live,
            Err(error) => {
                log::error!("files sweep: {error}");
                return;
            }
        };
        // A file being downloaded may not be in the cache yet.
        live.extend(self.files.running_ids().map(ToString::to_string));
        let internal = self.internal_tx.clone();
        tokio::task::spawn_blocking(move || {
            crate::texts::sweep_results(&dir);
            let removed = files::sweep(&dir, &live);
            let _ = internal.send_blocking(Internal::FilesSwept(removed));
        });
    }

    /// Uploads a file off the loop. The bytes are also kept as the file's local copy, so it
    /// opens at once and is never downloaded.
    fn upload(
        &mut self,
        channel: ChannelId,
        client_id: String,
        name: String,
        source: crate::UploadSource,
    ) {
        let internal = self.internal_tx.clone();
        let refusal = if self.config.offline {
            Some("Offline: nothing can be uploaded".to_owned())
        } else if !attachments_enabled(&self.store.read().expect("store lock").config) {
            Some("File attachments are turned off on this server".to_owned())
        } else {
            None
        };
        if let Some(error) = refusal {
            let _ = internal.try_send(Internal::UploadDone {
                client_id: client_id.clone(),
                result: Err(error),
            });
            self.uploads
                .insert(client_id, tokio::spawn(async {}).abort_handle());
            return;
        }
        let max = self
            .store
            .read()
            .expect("store lock")
            .config
            .int("MaxFileSize")
            .filter(|max| *max > 0);
        let client = self.client.clone();
        let limiter = self.limiter.clone();
        let dir = self.account_dir.clone();
        let id = client_id.clone();
        let handle = tokio::spawn(async move {
            let result = async {
                let bytes = match source {
                    crate::UploadSource::Bytes(bytes) => bytes,
                    crate::UploadSource::Path(path) => {
                        tokio::task::spawn_blocking(move || std::fs::read(path))
                            .await
                            .map_err(|error| error.to_string())?
                            .map_err(|error| format!("Couldn't read the file: {error}"))?
                    }
                };
                if let Some(max) = max
                    && bytes.len() as i64 > max
                {
                    return Err(format!(
                        "The file is larger than the server allows ({} MB)",
                        max >> 20
                    ));
                }
                limiter.acquire().await;
                let progress_tx = internal.clone();
                let progress_id = id.clone();
                let upload = mm_api::UploadFile {
                    client_id: id.clone(),
                    name,
                    bytes: bytes.clone(),
                };
                let response = client
                    .upload_files(&channel, vec![upload], move |done, total| {
                        let _ = progress_tx.try_send(Internal::UploadProgress {
                            client_id: progress_id.clone(),
                            done,
                            total,
                        });
                    })
                    .await
                    .map_err(|error| match error.status() {
                        Some(413) => "The file is larger than the server allows".to_owned(),
                        _ => error.to_string(),
                    })?;
                let info = response
                    .file_infos
                    .into_iter()
                    .next()
                    .ok_or("The server didn't return the file")?;
                if let Some(dir) = dir {
                    let path = files::file_path(&dir, &info);
                    let saved = path
                        .parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| std::fs::write(&path, &bytes));
                    if let Err(error) = saved {
                        log::warn!("keeping the upload {}: {error}", info.id);
                    }
                }
                Ok(Box::new(info))
            }
            .await;
            let _ = internal
                .send(Internal::UploadDone {
                    client_id: id,
                    result,
                })
                .await;
        });
        self.uploads.insert(client_id, handle.abort_handle());
    }

    /// Uploads a file for a bookmark, then makes the bookmark (in the background: a large
    /// file doesn't hold up the sync); [`Internal::BookmarkMade`] when done.
    fn add_file_bookmark(&mut self, channel: ChannelId, path: PathBuf) {
        let max = self
            .store
            .read()
            .expect("store lock")
            .config
            .int("MaxFileSize")
            .filter(|max| *max > 0);
        let client = self.client.clone();
        let limiter = self.limiter.clone();
        let internal = self.internal_tx.clone();
        tokio::spawn(async move {
            let result = async {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file".to_owned());
                let reading = path.clone();
                let bytes = tokio::task::spawn_blocking(move || std::fs::read(reading))
                    .await
                    .map_err(|error| error.to_string())?
                    .map_err(|error| format!("Couldn't read the file: {error}"))?;
                if bytes.is_empty() {
                    return Err("The file is empty".to_owned());
                }
                if let Some(max) = max
                    && bytes.len() as i64 > max
                {
                    return Err(format!(
                        "The file is larger than the server allows ({} MB)",
                        max >> 20
                    ));
                }
                limiter.acquire().await;
                let upload = mm_api::UploadFile {
                    client_id: format!("bookmark-{}", now_ms()),
                    name: name.clone(),
                    bytes,
                };
                let info = client
                    .upload_bookmark_file(&channel, upload)
                    .await
                    .map_err(|error| crate::auth::describe(&error))?
                    .file_infos
                    .into_iter()
                    .next()
                    .ok_or("The server didn't return the file")?;
                let display: String = name
                    .chars()
                    .take(mm_model::bookmark::MAX_BOOKMARK_NAME)
                    .collect();
                limiter.acquire().await;
                client
                    .create_bookmark(
                        &channel,
                        &json!({"display_name": display, "file_id": info.id, "type": "file"}),
                    )
                    .await
                    .map(Box::new)
                    .map_err(|error| crate::auth::describe(&error))
            }
            .await;
            let _ = internal.send(Internal::BookmarkMade(result)).await;
        });
    }

    /// Downloads an image once per session; [`Event::ImageReady`] when it is on disk.
    async fn fetch_image(&mut self, key: ImageKey) {
        let Some(dir) = self.account_dir.clone() else {
            return;
        };
        if key.path(&dir).is_file() {
            self.emit(Event::ImageReady(key)).await;
            return;
        }
        if matches!(key, ImageKey::Web(_)) && self.config.offline {
            return;
        }
        if !self.images.insert(key.clone()) {
            return;
        }
        let client = self.client.clone();
        let limiter = self.limiter.clone();
        let internal = self.internal_tx.clone();
        let proxy = self
            .store
            .read()
            .expect("store lock")
            .config
            .get("HasImageProxy")
            == Some("true");
        let web = self.web.clone();
        tokio::spawn(async move {
            let bytes = match &key {
                ImageKey::Avatar { user, updated } => {
                    limiter.acquire().await;
                    client
                        .user_image(user, *updated)
                        .await
                        .map_err(|error| error.to_string())
                }
                ImageKey::Emoji(id) => {
                    limiter.acquire().await;
                    client
                        .emoji_image(id)
                        .await
                        .map_err(|error| error.to_string())
                }
                ImageKey::Web(url) if proxy => {
                    limiter.acquire().await;
                    client
                        .proxied_image(url)
                        .await
                        .map_err(|error| error.to_string())
                }
                // Other sites: not the server's rate limit.
                ImageKey::Web(url) => images::fetch_web(&web, url).await,
            };
            let result = bytes.and_then(|bytes| {
                images::save(&dir, &key, &bytes).map_err(|error| error.to_string())
            });
            let _ = internal.send(Internal::ImageSaved { key, result }).await;
        });
    }

    async fn mark_viewed(&mut self, channel: &ChannelId) {
        if self
            .store
            .read()
            .expect("store lock")
            .manually_unread
            .contains(channel)
        {
            return;
        }
        let deltas = self
            .store
            .write()
            .expect("store lock")
            .mark_viewed(channel, now_ms());
        self.emit_changes(deltas).await;
        self.view_on_server(channel.clone());
    }

    fn view_on_server(&self, channel: ChannelId) {
        let client = self.client.clone();
        let limiter = self.limiter.clone();
        tokio::spawn(async move {
            limiter.acquire().await;
            if let Err(error) = client.view_channel(&channel, None).await {
                log::warn!("marking {channel} read: {error}");
            }
        });
    }

    fn load_older(&mut self, channel: ChannelId) {
        let anchor = self
            .store
            .read()
            .expect("store lock")
            .timelines
            .get(&channel)
            .and_then(|timeline| timeline.oldest_of_recent().cloned());
        if let Some((_, anchor)) = anchor {
            self.enqueue(
                Priority::Interactive,
                Job::Older {
                    channel,
                    anchor,
                    count: crate::bootstrap::PAGE,
                },
            );
        }
    }

    /// Asks for the next page towards a span of history being loaded; done once none of it is
    /// left not loaded, or when the page would be the last one again (it brought nothing).
    fn continue_span(&mut self, channel: ChannelId, from: i64, to: i64, last: Option<Job>) {
        let next = self
            .store
            .read()
            .expect("store lock")
            .timelines
            .get(&channel)
            .and_then(|timeline| crate::span::span_job(&channel, timeline, from, to));
        match next {
            Some(job) if Some(&job) != last.as_ref() => {
                self.spans.insert(
                    channel,
                    crate::span::SpanLoad {
                        from,
                        to,
                        job: job.clone(),
                    },
                );
                self.enqueue(Priority::Interactive, job);
            }
            _ => {
                self.spans.remove(&channel);
            }
        }
    }

    fn load_newer(&mut self, channel: ChannelId) {
        let anchor = self
            .store
            .read()
            .expect("store lock")
            .timelines
            .get(&channel)
            .filter(|timeline| !timeline.has_recent())
            .and_then(|timeline| timeline.ranges().last().map(|range| range.newest.clone()));
        if let Some((_, anchor)) = anchor {
            self.enqueue(
                Priority::Interactive,
                Job::Newer {
                    channel,
                    anchor,
                    count: crate::bootstrap::PAGE,
                },
            );
        }
    }

    /// Profiles of a page's authors that aren't loaded yet.
    fn fetch_missing_authors(&mut self, list: &mm_model::PostList, priority: Priority) {
        let missing: Vec<UserId> = {
            let store = self.store.read().expect("store lock");
            list.posts
                .values()
                .map(|post| post.user_id.clone())
                .filter(|id| !id.is_empty() && !store.users.contains_key(id))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        };
        for batch in missing.chunks(USER_BATCH) {
            self.enqueue(priority.min(Priority::People), Job::Users(batch.to_vec()));
        }
    }

    // ---- the eager sync (MatterLite.md §8.5) ----

    fn enqueue(&mut self, priority: Priority, job: Job) {
        self.queue.push(priority, job);
        self.pump();
    }

    /// Starts queued jobs up to the concurrency limit; while paused, only interactive ones.
    fn pump(&mut self) {
        while self.running < self.config.sync.concurrency.max(1) {
            let next = if self.sync_paused {
                self.queue.pop_interactive()
            } else {
                self.queue.pop()
            };
            let Some((priority, job)) = next else {
                break;
            };
            self.running += 1;
            let context = {
                let store = self.store.read().expect("store lock");
                Context {
                    client: self.client.clone(),
                    limiter: self.limiter.clone(),
                    me: store.me.clone(),
                    crt: store.crt_enabled(),
                }
            };
            let internal = self.internal_tx.clone();
            tokio::spawn(async move {
                let result = scheduler::run(context, job.clone()).await;
                let _ = internal
                    .send(Internal::JobDone {
                        priority,
                        job,
                        result,
                    })
                    .await;
            });
        }
    }

    /// Queues everything the eager sync does from the current state: P1 people and emoji,
    /// P2 newest pages, P3 followed threads, P5 backfill. Progress is in the store's
    /// timelines (cached), so after a restart this continues where it stopped.
    fn plan_eager(&mut self) {
        let now = now_ms();
        let settings = self.config.sync.clone();
        let open = self.open_channel.clone();
        let (recent, backfill, teams, crt) = {
            let store = self.store.read().expect("store lock");
            (
                scheduler::plan_recent(&store),
                scheduler::plan_backfill(&store, settings.history, now, |channel| {
                    scheduler::backfills(&store, settings.backfill, open.as_ref(), channel)
                }),
                store.team_members.keys().cloned().collect::<Vec<_>>(),
                store.crt_enabled(),
            )
        };
        if settings.people {
            self.queue.push(Priority::People, Job::KnownUsers);
            if let Some(since) = self.users_synced_at {
                self.queue.push(
                    Priority::People,
                    Job::ModifiedUsers {
                        since: since - bootstrap::SINCE_MARGIN,
                    },
                );
            }
            self.queue.push(Priority::People, Job::Emoji { page: 0 });
        }
        for channel in recent {
            self.queue.push(Priority::Recent, Job::Newest(channel));
        }
        if crt && settings.history != History::Off {
            for team in teams {
                self.queue
                    .push(Priority::Threads, Job::Threads { team, before: None });
            }
        }
        for (channel, anchor) in backfill {
            self.queue
                .push(Priority::Backfill, Job::Backfill { channel, anchor });
        }
        self.plan_chat_files();
        self.pump();
    }

    /// Queues a `since` request for every loaded channel: edits, deletes and reactions in
    /// quiet channels don't move `last_post_at`, so the catch-up after a resync misses them.
    fn plan_sweep(&mut self) {
        let since = self.last_sweep - bootstrap::SINCE_MARGIN;
        self.last_sweep = now_ms();
        let channels: Vec<ChannelId> = {
            let store = self.store.read().expect("store lock");
            scheduler::channel_order(&store)
                .into_iter()
                .filter(|channel| {
                    store
                        .timelines
                        .get(channel)
                        .is_some_and(|timeline| timeline.has_recent())
                })
                .collect()
        };
        for channel in channels {
            self.queue
                .push(Priority::Sweep, Job::Sweep { channel, since });
        }
        self.pump();
    }

    async fn on_job_done(
        &mut self,
        priority: Priority,
        job: Job,
        result: Result<Outcome, ApiError>,
    ) {
        self.running -= 1;
        self.queue.finished(&job);
        match result {
            Ok(outcome) => {
                self.jobs_done += 1;
                self.job_attempts.remove(&format!("{job:?}"));
                if matches!(job, Job::KnownUsers | Job::ModifiedUsers { .. }) {
                    let now = now_ms();
                    self.users_synced_at = Some(now);
                    if let Some(writer) = &self.writer {
                        let _ = writer.send(vec![Op::Kv(
                            kv::USERS_SYNCED_AT.into(),
                            Some(now.to_string()),
                        )]);
                    }
                }
                self.apply_outcome(priority, &job, outcome).await;
            }
            Err(ApiError::RateLimited { retry_after }) => {
                log::warn!("rate limited; pausing requests for {retry_after:?}");
                self.limiter.pause(retry_after).await;
                self.queue.retry(priority, job);
            }
            Err(error) if error.is_session_expired() => {
                self.emit(Event::LoggedOut).await;
                self.stopping = true;
            }
            Err(error) => {
                let status = match &error {
                    ApiError::App(app) => Some(app.status_code),
                    ApiError::Status { status, .. } => Some(*status),
                    _ => None,
                };
                // 4xx: the request itself is wrong for this channel (no permission, gone);
                // anything else (network, 5xx): try again later, a few times.
                let permanent = status.is_some_and(|status| (400..500).contains(&status));
                let key = format!("{job:?}");
                let attempts = self.job_attempts.entry(key.clone()).or_default();
                *attempts += 1;
                if permanent || *attempts >= JOB_ATTEMPTS {
                    self.job_attempts.remove(&key);
                    log::warn!("giving up on {job:?}: {error}");
                    // A chat's file list is best effort (file search may be off).
                    if priority == Priority::Interactive && !matches!(job, Job::ChatFiles { .. }) {
                        self.emit(Event::Error(format!("loading failed: {error}")))
                            .await;
                    }
                } else {
                    log::info!("{job:?} failed ({error}); queued again");
                    self.queue.push(priority, job);
                }
            }
        }
        self.pump();
        let idle = self.running == 0 && self.queue.len() == 0;
        self.emit_sync_status(idle).await;
    }

    async fn apply_outcome(&mut self, priority: Priority, job: &Job, outcome: Outcome) {
        let now = now_ms();
        let history = self.config.sync.history;
        match outcome {
            Outcome::Page {
                channel,
                list,
                request,
            } => {
                let member = self
                    .store
                    .read()
                    .expect("store lock")
                    .channel_members
                    .contains_key(&channel);
                if !member {
                    return; // Left the channel meanwhile.
                }
                let since_incomplete = matches!(request, PageRequest::Since { complete: false });
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .add_posts(&channel, &list, request);
                self.emit_changes(deltas).await;
                self.fetch_missing_authors(&list, priority);
                // the walk towards a span goes on after its own page only
                if let Some(span) = self.spans.get(&channel).filter(|span| span.job == *job) {
                    let (from, to, last) = (span.from, span.to, span.job.clone());
                    self.continue_span(channel.clone(), from, to, Some(last));
                }
                if since_incomplete {
                    self.enqueue(Priority::Recent, Job::Newest(channel.clone()));
                }
                // After the newest page, and after each backfill page: the next backfill
                // page, queued at the back so channels take turns.
                if matches!(
                    job,
                    Job::Newest(_) | Job::Open { .. } | Job::Backfill { .. }
                ) {
                    let anchor = {
                        let store = self.store.read().expect("store lock");
                        scheduler::backfills(
                            &store,
                            self.config.sync.backfill,
                            self.open_channel.as_ref(),
                            &channel,
                        )
                        .then(|| scheduler::backfill_anchor(&store, &channel, history, now))
                        .flatten()
                    };
                    if let Some(anchor) = anchor {
                        self.queue
                            .push(Priority::Backfill, Job::Backfill { channel, anchor });
                    }
                }
            }
            Outcome::Thread { root, list } => {
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .add_thread(&root, &list);
                self.emit_changes(deltas).await;
                self.fetch_missing_authors(&list, priority);
            }
            Outcome::Threads { team, list } => {
                let to_load = scheduler::threads_to_load(
                    &self.store.read().expect("store lock"),
                    &list,
                    history,
                    now,
                );
                let next = (list.threads.len() as u32 >= scheduler::THREAD_PAGE)
                    .then(|| list.threads.last().map(|thread| thread.id.clone()))
                    .flatten();
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_threads(&team, list);
                self.emit_changes(deltas).await;
                for root in to_load {
                    self.queue.push(Priority::Threads, Job::Thread(root));
                }
                if let Some(before) = next {
                    self.queue.push(
                        Priority::Threads,
                        Job::Threads {
                            team,
                            before: Some(before),
                        },
                    );
                }
            }
            Outcome::KnownUsers(ids) => {
                let missing: Vec<UserId> = {
                    let store = self.store.read().expect("store lock");
                    ids.into_iter()
                        .filter(|id| !store.users.contains_key(id))
                        .collect()
                };
                for batch in missing.chunks(USER_BATCH) {
                    self.queue
                        .push(Priority::People, Job::Users(batch.to_vec()));
                }
            }
            Outcome::Users(users) => {
                let deltas = self.store.write().expect("store lock").add_users(users);
                self.emit_changes(deltas).await;
            }
            Outcome::Files {
                channel,
                team,
                page,
                list,
            } => {
                let found: Vec<mm_model::FileInfo> = list
                    .ordered()
                    .filter(|info| info.delete_at == 0)
                    .map(|info| {
                        let mut info = info.clone();
                        if info.channel_id.is_empty() {
                            info.channel_id = channel.clone();
                        }
                        info
                    })
                    .collect();
                let more = list.has_next.unwrap_or(false) && page + 1 < scheduler::FILES_PAGES;
                if let Some(writer) = &self.writer {
                    let mut ops = vec![Op::PutFiles(found.clone())];
                    if !more {
                        ops.push(Op::SetChatFilesListed {
                            channel: channel.clone(),
                            at: now,
                        });
                    }
                    let _ = writer.send(ops);
                }
                // Into the download and text pipeline.
                self.files.push_new(found);
                if more {
                    self.enqueue(
                        priority,
                        Job::ChatFiles {
                            channel,
                            team,
                            page: page + 1,
                        },
                    );
                } else {
                    self.emit(Event::ChatFilesListed(channel)).await;
                }
                self.pump_files();
            }
            Outcome::Emoji { page, list } => {
                let full = list.len() as u32 >= scheduler::EMOJI_PAGE;
                self.store.write().expect("store lock").add_emoji(list);
                self.emit_changes(vec![StoreDelta::EmojiChanged]).await;
                if full {
                    self.queue
                        .push(Priority::People, Job::Emoji { page: page + 1 });
                }
            }
        }
    }

    async fn emit_sync_status(&mut self, force: bool) {
        if !force && self.last_status.elapsed() < STATUS_EVERY {
            return;
        }
        self.last_status = Instant::now();
        let backfilling = {
            let store = self.store.read().expect("store lock");
            let now = now_ms();
            let sync = &self.config.sync;
            scheduler::channel_order(&store)
                .iter()
                .filter(|channel| {
                    scheduler::backfills(&store, sync.backfill, self.open_channel.as_ref(), channel)
                        && scheduler::backfill_anchor(&store, channel, sync.history, now).is_some()
                })
                .count()
        };
        self.emit(Event::Sync(SyncStatus {
            queued: self.queue.len(),
            running: self.running,
            done: self.jobs_done,
            backfilling,
            paused: self.sync_paused,
            files_queued: self.files_pending.max(self.files.queued()),
            files_running: self.files.running(),
            texts_queued: self.texts.queued(),
        }))
        .await;
    }

    async fn send_post(&mut self, entry: OutboxEntry) {
        let mut pending = pending_post(&entry, entry.first_attempt_at);
        // Its files show while it is sent.
        if let Some(files) = self.pending_files.get(&entry.pending_post_id) {
            pending.metadata.get_or_insert_with(Default::default).files = files.clone();
        }
        let deltas = self.store.write().expect("store lock").add_pending(pending);
        self.emit_changes(deltas).await;
        // Saved before the request, so a crash in between can't lose the post.
        self.save_outbox(&entry);
        self.unsent
            .insert(entry.pending_post_id.clone(), entry.clone());
        self.spawn_send(&entry);
    }

    fn spawn_send(&self, entry: &OutboxEntry) {
        let client = self.client.clone();
        let limiter = self.limiter.clone();
        let internal = self.internal_tx.clone();
        let post = NewPost {
            channel_id: entry.channel_id.clone(),
            root_id: entry.root_id.clone(),
            message: entry.message.clone(),
            pending_post_id: entry.pending_post_id.clone(),
            file_ids: entry.file_ids.clone(),
            props: entry.props.clone(),
        };
        tokio::spawn(async move {
            limiter.acquire().await;
            let result = client.create_post(&post).await.map(Box::new);
            let _ = internal
                .send(Internal::PostSent {
                    pending: post.pending_post_id,
                    result,
                })
                .await;
        });
    }

    async fn on_internal(&mut self, message: Internal) {
        match message {
            Internal::JobDone {
                priority,
                job,
                result,
            } => self.on_job_done(priority, job, result).await,
            Internal::FileDone(finished) => self.on_file_done(*finished).await,
            Internal::DraftSent {
                key,
                updated_at,
                synced,
                error,
            } => self.on_draft_sent(key, updated_at, synced, error),
            Internal::CrtChanged => self.reload_timelines().await,
            Internal::UploadProgress {
                client_id,
                done,
                total,
            } => {
                if self.uploads.contains_key(&client_id) {
                    self.emit(Event::UploadProgress {
                        client_id,
                        done,
                        total,
                    })
                    .await;
                }
            }
            Internal::BookmarkMade(result) => match result {
                Ok(bookmark) => {
                    let deltas = self
                        .store
                        .write()
                        .expect("store lock")
                        .put_bookmark(&bookmark);
                    self.emit_changes(deltas).await;
                }
                Err(error) => {
                    log::warn!("file bookmark: {error}");
                    self.emit(Event::Error(format!(
                        "Adding the file bookmark failed: {error}"
                    )))
                    .await;
                }
            },
            Internal::UploadDone { client_id, result } => {
                // A cancelled upload says nothing more.
                if self.uploads.remove(&client_id).is_none() {
                    return;
                }
                match result {
                    Ok(info) => {
                        if let Some(writer) = &self.writer {
                            let _ = writer.send(vec![
                                Op::PutFiles(vec![info.as_ref().clone()]),
                                Op::SetFileDownload(mm_cache::FileDownload {
                                    id: info.id.clone(),
                                    state: mm_cache::DlState::Done,
                                    local_path: Some(files::relative_path(&info)),
                                    error: None,
                                    attempts: 0,
                                    sha256: None,
                                }),
                            ]);
                        }
                        // Its bytes are the local copy: index them.
                        self.texts.push(info.as_ref().clone());
                        self.pump_texts();
                        self.emit(Event::Uploaded { client_id, info }).await;
                    }
                    Err(error) => self.emit(Event::UploadFailed { client_id, error }).await,
                }
            }
            Internal::FileProgress { id, done, total } => {
                self.emit(Event::FileProgress { id, done, total }).await;
            }
            Internal::Extracted { id, extracted } => self.on_extracted(id, *extracted).await,
            Internal::FilesSwept(removed) => {
                if removed > 0 {
                    log::info!("files: deleted {removed} folders of files that are gone");
                }
            }
            Internal::ImageSaved { key, result } => match result {
                Ok(()) => self.emit(Event::ImageReady(key)).await,
                Err(error) => log::debug!("image {key:?}: {error}"),
            },
            Internal::Stats(result) => match result {
                Ok(stats) => {
                    let deltas = self
                        .store
                        .write()
                        .expect("store lock")
                        .set_channel_stats(stats);
                    self.emit_changes(deltas).await;
                }
                Err(error) => log::debug!("channel stats: {error}"),
            },
            Internal::PostSent { pending, result } => match result {
                Ok(post) => {
                    self.pending_files.remove(&pending);
                    self.unsent.remove(&pending);
                    self.delete_outbox(&pending);
                    let deltas = self.store.write().expect("store lock").confirm_post(&post);
                    self.emit_changes(deltas).await;
                }
                Err(error) => {
                    log::warn!("sending {pending}: {error}");
                    if let Some(entry) = self.unsent.get_mut(&pending) {
                        entry.failed = true;
                        let entry = entry.clone();
                        self.save_outbox(&entry);
                    }
                    let deltas = self
                        .store
                        .write()
                        .expect("store lock")
                        .fail_pending(&pending);
                    self.emit_changes(deltas).await;
                    self.emit(Event::Error(format!(
                        "Your message wasn't sent ({}). Use Retry under it to send it again.",
                        crate::auth::describe(&error).trim_end_matches('.')
                    )))
                    .await;
                }
            },
        }
    }

    /// Statuses of the users on screen: DM partners and the authors of the open channel's
    /// recent posts (`status_change` arrives only for my own status).
    async fn poll_statuses(&mut self) {
        let ids: Vec<UserId> = {
            let store = self.store.read().expect("store lock");
            let mut ids: BTreeSet<UserId> = store
                .channels
                .values()
                .filter(|channel| channel.channel_type == ChannelType::Direct)
                .filter_map(|channel| dm_partner(&channel.name, &store.me))
                .collect();
            if let Some(open) = &self.open_channel {
                for post in store
                    .timeline_posts(open)
                    .into_iter()
                    .flatten()
                    .take(PAGE as usize)
                {
                    ids.insert(post.user_id.clone());
                }
            }
            ids.insert(store.me.clone());
            ids.into_iter().filter(|id| !id.is_empty()).collect()
        };
        match self.client.statuses_by_ids(&ids).await {
            Ok(statuses) => {
                let deltas = self
                    .store
                    .write()
                    .expect("store lock")
                    .set_statuses(statuses);
                // Only to the UI: statuses aren't cached.
                self.emit(Event::Changed(deltas)).await;
            }
            Err(error) if error.is_session_expired() => {
                self.emit(Event::LoggedOut).await;
                self.stopping = true;
            }
            Err(error) => log::debug!("status poll: {error}"),
        }
    }

    /// Refetches the client config when the server's config hash changed (from `hello` or the
    /// last response's `X-Version-Id`).
    async fn check_config_hash(&mut self, from_hello: Option<String>) {
        let current =
            from_hello.or_else(|| self.client.version().map(|version| version.config_hash));
        let Some(current) = current.filter(|hash| !hash.is_empty()) else {
            return;
        };
        if self.config_hash.as_ref() == Some(&current) {
            return;
        }
        let first = self.config_hash.is_none();
        self.config_hash = Some(current);
        if first {
            return;
        }
        match tokio::try_join!(self.client.client_config(), self.client.client_license()) {
            Ok((config, license)) => {
                let crt_before = self.store.read().expect("store lock").crt_enabled();
                let mut deltas = vec![StoreDelta::ConfigChanged, StoreDelta::LicenseChanged];
                {
                    let mut store = self.store.write().expect("store lock");
                    store.set_config(config);
                    store.set_license(license);
                    if store.crt_enabled() != crt_before {
                        deltas.push(StoreDelta::CrtChanged);
                    }
                }
                self.emit_changes(deltas).await;
            }
            Err(error) => log::warn!("refetching the config: {error}"),
        }
    }

    /// Saves the `direct_channel_show`/`group_channel_show` preferences the webapp writes for
    /// unread DMs/GMs, so they stay in the sidebar once read (WebApp.md §14).
    async fn save_show_preferences(&mut self) {
        let (me, preferences) = {
            let store = self.store.read().expect("store lock");
            let preferences: Vec<_> = store
                .dm_gm_show_preferences_to_save()
                .into_iter()
                .filter(|p| {
                    !self
                        .show_preferences_sent
                        .contains(&(p.category.clone(), p.name.clone()))
                })
                .collect();
            (store.me.clone(), preferences)
        };
        if preferences.is_empty() {
            return;
        }
        match self.client.save_preferences(&me, &preferences).await {
            Ok(()) => {
                let mut store = self.store.write().expect("store lock");
                for preference in preferences {
                    self.show_preferences_sent
                        .insert((preference.category.clone(), preference.name.clone()));
                    store
                        .preferences
                        .insert((preference.category, preference.name), preference.value);
                }
            }
            Err(error) => log::warn!("saving DM visibility: {error}"),
        }
    }

    async fn check_server_identity(&mut self, cached: Option<String>) {
        let current = self
            .store
            .read()
            .expect("store lock")
            .config
            .get("DiagnosticId")
            .map(str::to_owned);
        if let (Some(cached), Some(current)) = (&cached, &current)
            && cached != current
        {
            self.emit(Event::ServerChanged).await;
        }
        if let (Some(writer), Some(current)) = (&self.writer, current) {
            let _ = writer.send(vec![
                Op::Kv(kv::DIAGNOSTIC_ID.into(), Some(current)),
                Op::Kv(
                    kv::SERVER_URL.into(),
                    Some(self.config.server.as_str().to_owned()),
                ),
            ]);
        }
    }

    /// Saved every `save_interval` while online and at each disconnect.
    fn synced_through(&self) -> i64 {
        self.last_saved_sync
    }

    fn save_sync_time(&mut self, at: i64) {
        self.last_saved_sync = at;
        if let Some(writer) = &self.writer {
            let mut ops = vec![Op::Kv(kv::SYNCED_THROUGH.into(), Some(at.to_string()))];
            if let Some(ws) = &self.ws {
                let mut resume = ws.resume_state();
                if let Some(seq) = self.applied_seq {
                    resume.sequence_number = seq + 1;
                }
                if !resume.connection_id.is_empty() {
                    ops.push(Op::Kv(
                        kv::WS_RESUME.into(),
                        Some(
                            json!({
                                "connection_id": resume.connection_id,
                                "sequence_number": resume.sequence_number,
                            })
                            .to_string(),
                        ),
                    ));
                }
            }
            let _ = writer.send(ops);
        }
    }

    async fn stop(&mut self) {
        if self.ws.is_some() {
            // The resume state too, also when offline: the server may still hold the session.
            let at = if self.online {
                now_ms()
            } else {
                self.last_saved_sync
            };
            self.save_sync_time(at);
        }
        if let Some(ws) = self.ws.take() {
            ws.close();
        }
        // Before the writer closes: their results would be lost anyway.
        self.texts.stop();
        // The reader keeps the cache file open (deleting the data needs it closed).
        self.files_reader = None;
        // Before the cache: the worker holds a handle to its writer.
        if let Some(sense) = self.sense.take() {
            sense.stop();
        }
        if let Some(writer) = self.writer.take()
            && let Err(error) = writer.close()
        {
            log::error!("closing the cache: {error}");
        }
        if self.logout == Some(true)
            && let Some(dir) = self.account_dir.take()
        {
            match mm_cache::delete_account(&dir) {
                Ok(()) => log::info!("deleted the local data in {}", dir.display()),
                Err(error) => {
                    self.emit(Event::Error(format!(
                        "could not delete the local data: {error}"
                    )))
                    .await;
                }
            }
        }
    }
}

/// The chats whose messages the deltas changed, and the posts that left the store.
fn sense_changes(store: &mm_store::Store, deltas: &[StoreDelta]) -> (Vec<ChannelId>, Vec<PostId>) {
    let mut channels: BTreeSet<ChannelId> = BTreeSet::new();
    let mut removed = Vec::new();
    for delta in deltas {
        match delta {
            StoreDelta::PostsChanged(posts) => channels.extend(
                posts
                    .iter()
                    .filter_map(|post| store.posts.get(post))
                    .map(|post| post.channel_id.clone()),
            ),
            StoreDelta::PostsRemoved(posts) => removed.extend(posts.iter().cloned()),
            StoreDelta::TimelineChanged(channel) => {
                channels.insert(channel.clone());
            }
            _ => {}
        }
    }
    (channels.into_iter().collect(), removed)
}

fn parse_resume(text: &str) -> Option<ResumeState> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(ResumeState {
        connection_id: value.get("connection_id")?.as_str()?.to_owned(),
        sequence_number: value.get("sequence_number")?.as_i64()?,
    })
}

/// The pending post shown for an outbox entry.
fn pending_post(entry: &OutboxEntry, at: i64) -> Post {
    serde_json::from_value(json!({
        "channel_id": entry.channel_id,
        "root_id": entry.root_id,
        "message": entry.message,
        "props": entry.props,
        "file_ids": entry.file_ids,
        "pending_post_id": entry.pending_post_id,
        "create_at": at,
        "update_at": at,
    }))
    .expect("a post from known fields")
}

/// The server allows attachments (`EnableFileAttachments`; missing counts as allowed).
fn attachments_enabled(config: &mm_model::ClientConfig) -> bool {
    config.get("EnableFileAttachments") != Some("false")
}
