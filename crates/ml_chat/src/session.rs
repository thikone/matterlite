// SPDX-License-Identifier: AGPL-3.0-only

//! The signed-in account (MatterLite.md §6, §8.7, §9): a singleton model that owns the sync
//! engine and forwards its events on the UI thread.
//!
//! On start the most recently used account whose token is in secure storage opens straight
//! from its cache. Signing in stores the token (`token-<account id>`) and starts an engine.
//! When the engine reports `LoggedOut` (logout, or a revoked or expired session) the token is
//! removed and the session returns to the login screen, keeping the account's local data
//! unless the user asked to delete it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mm_api::{LoginResponse, ServerUrl};
use mm_cache::StoredAccount;
use mm_model::{ChannelId, PostId, User, UserId};
use mm_store::StoreDelta;
use mm_sync::{
    Auth, ChatMode, Command, ConnectionState, EngineConfig, EngineHandle, Event, SenseModes,
    ServerChange, SharedStore, SyncStatus,
};
use warpui::{Entity, ModelContext, SingletonEntity};

use crate::composer::TypingUsers;
use warpui_extras::secure_storage::AppContextExt as _;

/// The secure-storage key of an account's session token. No `:` in it: on Windows the key is
/// part of a file name.
pub fn token_key(account_id: &str) -> String {
    format!("token-{account_id}")
}

/// What the login screen shows when nobody is signed in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignedOut {
    /// Why the previous session ended, if it did on its own.
    pub notice: Option<String>,
    /// The server and login to fill in.
    pub server: Option<String>,
    pub login_id: Option<String>,
}

/// The running account.
pub struct Active {
    pub account_id: String,
    /// Which engine start this is: events of a replaced engine are ignored.
    generation: u64,
    pub server: ServerUrl,
    pub user: User,
    engine: EngineHandle,
    /// The UI can draw: hydrated from the cache, or bootstrapped.
    pub hydrated: bool,
    /// Online and in sync with the server.
    pub ready: bool,
    pub connection: ConnectionState,
    /// `ready` was reached once this session.
    was_ready: bool,
    pub sync: SyncStatus,
    /// The server was reset or reinstalled: the engine waits for
    /// [`Session::resolve_server_change`].
    pub server_changed: bool,
    pub logging_out: bool,
    /// Signed in with a personal access token (M8 step 1): logging out only forgets it.
    pub access_token: bool,
    /// Things to tell the user once (a damaged cache moved aside, a token that couldn't be
    /// saved).
    pub notices: Vec<String>,
    pub last_error: Option<String>,
    account_dir: PathBuf,
    /// Unsent composer texts by chat and thread root (saved in the cache, and synced with the
    /// server when it allows it).
    drafts: HashMap<(ChannelId, PostId), String>,
    /// The files uploaded for the unsent messages, by chat and thread root.
    draft_files: HashMap<(ChannelId, PostId), Vec<mm_model::FileInfo>>,
    /// Who is typing where (`typing` events, live only).
    typing: TypingUsers,
    /// An expiry check of `typing` is scheduled.
    typing_timer: bool,
    /// UI state saved in the account's cache (last team, collapsed groups, …).
    ui_state: std::collections::HashMap<String, String>,
    /// The language model for Sense, as set up (none in offline mode).
    llm: Option<mm_sync::LlmSetup>,
    /// Per chat: questions to the model still open, and why it was paused.
    llm_status: HashMap<ChannelId, (usize, Option<String>)>,
    /// Each chat's Sense mode, fixed when the chat is first seen (M9 step 2); kept in the UI
    /// state as `sense_mode.<channel>`.
    sense_modes: HashMap<ChannelId, ChatMode>,
}

impl Active {
    fn set_draft_here(
        &mut self,
        key: (ChannelId, PostId),
        message: String,
        files: Vec<mm_model::FileInfo>,
    ) {
        if message.is_empty() {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(key.clone(), message);
        }
        if files.is_empty() {
            self.draft_files.remove(&key);
        } else {
            self.draft_files.insert(key, files);
        }
    }

    /// The unsent text of a chat's composer (`root` empty) or a thread's.
    pub fn draft(&self, channel: &ChannelId, root: &PostId) -> Option<&str> {
        self.drafts
            .get(&(channel.clone(), root.clone()))
            .map(String::as_str)
    }

    /// The files uploaded for a composer's next message (kept with its draft).
    pub fn draft_files(&self, channel: &ChannelId, root: &PostId) -> &[mm_model::FileInfo] {
        self.draft_files
            .get(&(channel.clone(), root.clone()))
            .map_or(&[], Vec::as_slice)
    }

    /// Every unsent draft: (channel, thread root or empty) and its text.
    pub fn drafts(&self) -> impl Iterator<Item = (&(ChannelId, PostId), &String)> {
        self.drafts.iter()
    }

    /// Who is typing in a chat's composer (`root` empty) or a thread, oldest first.
    pub fn typing(&self, channel: &ChannelId, root: &PostId) -> Vec<UserId> {
        self.typing.users(channel, root)
    }

    /// The account's folder (cache, images).
    pub fn account_dir(&self) -> &Path {
        &self.account_dir
    }

    /// Saves a piece of UI state in the account's cache (`None` removes it).
    fn put_ui_state(&mut self, key: &str, value: Option<String>) {
        if self.ui_state.get(key) == value.as_ref() {
            return;
        }
        match &value {
            Some(value) => self.ui_state.insert(key.to_owned(), value.clone()),
            None => self.ui_state.remove(key),
        };
        self.engine.send(Command::SetUiState {
            key: key.to_owned(),
            value,
        });
    }

    /// Gives the chats not seen before the mode for new chats, and saves it; true if any
    /// were new. A chat kept from the language model before modes existed ("Not here") gets
    /// the embedding alone.
    fn note_chats(
        &mut self,
        channels: impl IntoIterator<Item = ChannelId>,
        default: ChatMode,
    ) -> bool {
        let new = first_modes(&self.sense_modes, &self.ui_state, channels, default);
        for (channel, mode) in &new {
            self.put_ui_state(&format!("{LLM_EXCLUDED}{channel}"), None);
            self.put_ui_state(
                &format!("{SENSE_MODE}{channel}"),
                Some(mode.as_str().to_owned()),
            );
            self.sense_modes.insert(channel.clone(), *mode);
        }
        !new.is_empty()
    }

    /// A chat's Sense mode (the mode for new chats until it is first seen).
    pub fn sense_mode(&self, channel: &ChannelId, app: &warpui::AppContext) -> ChatMode {
        self.sense_modes
            .get(channel)
            .copied()
            .unwrap_or_else(|| sense_settings(app).1)
    }

    /// Every chat's Sense mode, as fixed so far.
    pub fn sense_modes(&self) -> &HashMap<ChannelId, ChatMode> {
        &self.sense_modes
    }

    pub fn ui_state(&self, key: &str) -> Option<&str> {
        self.ui_state.get(key).map(String::as_str)
    }

    /// The account's store.
    pub fn store(&self) -> &SharedStore {
        self.engine.store()
    }

    /// The server without its scheme, as the account menu and notifications name it.
    pub fn server_name(&self) -> &str {
        let server = self.server.as_str();
        server
            .split_once("://")
            .map_or(server, |(_, rest)| rest)
            .trim_end_matches('/')
    }

    /// The account's unread mentions and messages (the account menu's mark).
    pub fn unread(&self) -> mm_store::AppUnread {
        self.engine
            .store()
            .read()
            .map(|store| store.app_unread())
            .unwrap_or_default()
    }
}

/// What the window shows: the login screen or the shown account.
pub enum SessionState<'a> {
    SignedOut(&'a SignedOut),
    Active(&'a Active),
}

/// An upload, by its client id ([`SessionEvent::Upload`]).
#[derive(Clone, Debug, PartialEq)]
pub enum UploadEvent {
    Progress {
        client_id: String,
        done: u64,
        total: u64,
    },
    Done {
        client_id: String,
        info: Box<mm_model::FileInfo>,
    },
    Failed {
        client_id: String,
        error: String,
    },
}

/// An attachment's download ([`SessionEvent::File`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FileEvent {
    Thumbnail(mm_model::FileId),
    Ready {
        id: mm_model::FileId,
        path: std::path::PathBuf,
    },
    Progress {
        id: mm_model::FileId,
        done: u64,
        total: Option<u64>,
    },
    Failed {
        id: mm_model::FileId,
        error: String,
    },
    /// Its text went into the content index (it may have none).
    Indexed(mm_model::FileId),
    /// A chat's whole file list is in the cache.
    ChatListed(mm_model::ChannelId),
    /// What a server file search found (`Command::SearchFiles`).
    Found {
        query: String,
        result: Result<Vec<mm_model::FileInfo>, String>,
    },
}

#[derive(Clone, Debug)]
pub enum SessionEvent {
    /// Signed in or out.
    StateChanged,
    /// The shown account's disk use was measured ([`Session::storage`]).
    StorageMeasured,
    /// The shown account's sessions, tokens or MFA setup changed ([`Session::security`]).
    SecurityChanged,
    /// The shown account's cache is about to be deleted: views close their readers of it.
    CacheClosing,
    /// A new post gives me a desktop notification (`RootView` shows it), in this account,
    /// shown or not (M8 step 2c).
    Notify {
        account: String,
        notification: Box<mm_store::Notification>,
    },
    /// A background account's unread counts may have changed: the app's badge adds up all
    /// accounts.
    BackgroundUnread,
    /// A message was scheduled for this time, or why not (`mm_sync::Event::Scheduled`).
    Scheduled {
        channel: mm_model::ChannelId,
        root: mm_model::PostId,
        result: Result<i64, String>,
    },
    /// A slash command ran, or why not (`mm_sync::Event::CommandDone`).
    CommandDone {
        channel: mm_model::ChannelId,
        root: mm_model::PostId,
        command: String,
        result: Result<mm_model::CommandResponse, mm_sync::CommandError>,
    },
    /// An integration's dialog to show (`mm_sync::Event::OpenDialog`).
    OpenDialog(Box<mm_model::OpenDialogRequest>),
    /// The answer to a dialog's submission.
    DialogSubmitted {
        callback_id: String,
        result: Result<mm_model::SubmitDialogResponse, String>,
    },
    /// Suggestions for a command being typed.
    CommandSuggestions {
        channel: mm_model::ChannelId,
        input: String,
        suggestions: Vec<mm_model::AutocompleteSuggestion>,
    },
    /// A notification was clicked: open its chat or thread.
    NotificationClicked(crate::notifications::Target),
    /// A message attachment's button or menu ran (`mm_sync::Command::PostAction`).
    PostActionDone {
        post: mm_model::PostId,
        action: String,
        result: Result<(), String>,
    },
    /// Connection, sync progress, readiness, notices or a pending question changed.
    StatusChanged,
    /// The store changed.
    Changed(Vec<StoreDelta>),
    /// The whole state was reloaded (bootstrap or resync): redraw everything.
    Reloaded,
    ChannelOpened {
        channel: mm_model::ChannelId,
        last_viewed_at: i64,
    },
    /// An image asked for with `Command::FetchImage` is on disk.
    ImageReady(mm_sync::ImageKey),
    /// An attachment's download moved on (thumbnails, progress, ready or failed).
    File(FileEvent),
    /// An upload for the composer moved on.
    Upload(UploadEvent),
    /// Someone started or stopped typing somewhere.
    TypingChanged,
    /// A composer's draft was saved or cleared.
    DraftsChanged,
    /// A chat's topic analysis changed ([`Session::sense`]).
    SenseUpdated(mm_model::ChannelId),
    /// A chat's messages are being embedded: done, total (equal when finished).
    SenseProgress(mm_model::ChannelId, usize, usize),
    /// Chats' Sense modes changed, or `sense.enabled` or the mode for new chats.
    SenseModes,
    /// The language model's state changed for a chat ([`Session::llm_status`]) or in all.
    SenseLlm(Option<mm_model::ChannelId>),
    /// Labels the language model proposes for a chat's catch-all, or why there are none.
    SenseSuggestions(
        mm_model::ChannelId,
        Result<Vec<mm_sense::llm::Suggestion>, String>,
    ),
    /// A chat's topic focus changed ([`Session::focus`]).
    FocusChanged(mm_model::ChannelId),
    /// An `mmauth://` link arrived from the OS (M8 step 3a). It carries a session token:
    /// never logged.
    Link(ml_links::Link),
    Error(String),
}

/// The secure-storage key of the language model's API key (one for the app).
const LLM_KEY: &str = "sense-llm-key";
/// UI state: the endpoint the user allowed chat text to go to (`Endpoint::consent_id`).
const LLM_CONSENT: &str = "sense_llm_consent";
/// UI state before M9: `sense_llm_excluded.<channel>` kept a chat from the model ("Not
/// here"). Read once, when the chat gets its mode.
const LLM_EXCLUDED: &str = "sense_llm_excluded.";
/// UI state: `sense_mode.<channel>` is the chat's Sense mode ([`ChatMode::as_str`]).
const SENSE_MODE: &str = "sense_mode.";

/// `sense.enabled` and the mode for new chats (on and the embedding without settings, in
/// tests).
fn sense_settings(ctx: &warpui::AppContext) -> (bool, ChatMode) {
    use crate::settings::SenseSettings;
    use settings::Setting as _;
    if !ctx.has_singleton_model::<SenseSettings>() {
        return (true, ChatMode::default());
    }
    let settings = SenseSettings::as_ref(ctx);
    (
        *settings.enabled.value(),
        settings.new_chats.value().chat_mode(),
    )
}

/// The chats' modes saved in an account's UI state.
fn saved_modes(ui_state: &HashMap<String, String>) -> HashMap<ChannelId, ChatMode> {
    ui_state
        .iter()
        .filter_map(|(key, value)| {
            let channel = key.strip_prefix(SENSE_MODE)?;
            Some((ChannelId::from(channel), ChatMode::parse(value)?))
        })
        .collect()
}

/// The modes of the chats in `channels` not seen before: the mode for new chats, but the
/// embedding alone for a chat kept from the language model before modes existed.
fn first_modes(
    modes: &HashMap<ChannelId, ChatMode>,
    ui_state: &HashMap<String, String>,
    channels: impl IntoIterator<Item = ChannelId>,
    default: ChatMode,
) -> Vec<(ChannelId, ChatMode)> {
    let mut new: Vec<(ChannelId, ChatMode)> = Vec::new();
    for channel in channels {
        if modes.contains_key(&channel) || new.iter().any(|(seen, _)| *seen == channel) {
            continue;
        }
        let excluded = ui_state.contains_key(&format!("{LLM_EXCLUDED}{channel}"));
        let mode = match default {
            ChatMode::Llm if excluded => ChatMode::Embedding,
            mode => mode,
        };
        new.push((channel, mode));
    }
    new
}

/// What the engine needs of an account's modes.
fn engine_modes(active: &Active, ctx: &warpui::AppContext) -> SenseModes {
    let (enabled, default) = sense_settings(ctx);
    SenseModes {
        enabled,
        default,
        chats: active.sense_modes.clone(),
    }
}

/// The language model as the settings, the stored key and the account's UI state set it up;
/// none without one (or without settings, in tests).
fn llm_setup(
    ctx: &warpui::AppContext,
    ui_state: &HashMap<String, String>,
) -> Option<mm_sync::LlmSetup> {
    use crate::settings::{LlmProtocol, LlmTask, SenseSettings};
    use settings::Setting as _;
    if !ctx.has_singleton_model::<SenseSettings>() {
        return None;
    }
    let settings = SenseSettings::as_ref(ctx);
    let protocol = match settings.llm_protocol.value() {
        LlmProtocol::None => return None,
        LlmProtocol::Openai => mm_sense::llm::Protocol::OpenAi,
        LlmProtocol::Anthropic => mm_sense::llm::Protocol::Anthropic,
    };
    let api_key = ctx
        .secure_storage()
        .read_value(LLM_KEY)
        .ok()
        .filter(|key| !key.is_empty());
    let endpoint = mm_sense::llm::Endpoint {
        protocol,
        url: settings.llm_url.value().clone(),
        model: settings.llm_model.value().clone(),
        api_key,
    };
    let tasks = settings.llm_tasks.value();
    Some(mm_sync::LlmSetup {
        consented: ui_state.get(LLM_CONSENT) == Some(&endpoint.consent_id()),
        tasks: mm_sync::LlmTasks {
            titles: tasks.contains(&LlmTask::Titles),
            labels: tasks.contains(&LlmTask::Labels),
            segments: tasks.contains(&LlmTask::Segments),
        },
        endpoint,
    })
}

/// The embedding model's folder (`script/fetch-models`): `MATTERLITE_MODELS`, else `models`
/// next to the executable (the portable archive), else in a folder above it (a build in
/// `target/`, from the repository's `models`; a macOS app's `Contents/models`). None when it has no model.
fn models_dir() -> Option<PathBuf> {
    let has_model = |dir: &Path| dir.join(mm_sense::embedding::MODEL_FILE).is_file();
    if let Some(dir) = std::env::var_os("MATTERLITE_MODELS").map(PathBuf::from) {
        return has_model(&dir).then_some(dir);
    }
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .take(4)
        .map(|dir| dir.join("models"))
        .find(|dir| has_model(dir))
}

/// `MATTERLITE_OFFLINE=1`: the cached account only, nothing sent to its server
/// ([`mm_sync::EngineConfig::offline`]).
impl Session {
    /// How many cached messages a history window would remove, in every running account
    /// (none offline, where nothing is pruned).
    pub fn prune_count(&self, history: mm_sync::History) -> usize {
        if offline() {
            return 0;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        self.running
            .iter()
            .filter_map(|active| {
                let store = active.engine.store().read().ok()?;
                Some(mm_sync::prune_count(&store, history, now))
            })
            .sum()
    }
}

/// The engines' sync settings from Settings → Offline & sync (the defaults without them).
fn offline_sync_settings(app: &warpui::AppContext) -> mm_sync::SyncSettings {
    use crate::settings::OfflineSettings;
    if app.has_singleton_model::<OfflineSettings>() {
        crate::settings::offline::sync_settings(OfflineSettings::as_ref(app))
    } else {
        mm_sync::SyncSettings::default()
    }
}

pub(crate) fn offline() -> bool {
    std::env::var("MATTERLITE_OFFLINE").is_ok_and(|value| value == "1")
}

/// What an engine starts with: the server, the user and the token.
struct Login {
    server: ServerUrl,
    user: User,
    token: mm_model::SessionToken,
    /// `token` is a personal access token.
    access_token: bool,
}

pub struct Session {
    auth: Auth,
    servers_dir: PathBuf,
    /// The signed-in accounts, each with its engine running (M8 step 2): the shown one first,
    /// then the others by when they were last shown.
    running: Vec<Active>,
    /// The login screen's prefill and notice while no account runs.
    signed_out: SignedOut,
    /// The window has the focus: the shown account's engine marks chats read only then.
    window_focused: bool,
    /// The login screen is up to add an account while others run (M8 step 2b): none is shown.
    adding: bool,
    accounts: Vec<StoredAccount>,
    /// Counts engines started, so events of a replaced engine are ignored.
    generation: u64,
    /// Each chat's topic focus (MatterLite-Sense.md §6), shared by the Outline, the timeline
    /// and MapWrap.
    focus: HashMap<ChannelId, crate::outline::TopicFocus>,
    /// The last measured disk use, by account (Settings → Storage).
    storage: Option<(String, mm_cache::StorageUsage)>,
    /// The Security page's data, by account (M9 step 7d).
    security: Option<(String, Security)>,
    /// When to tell the servers I'm active (ReportedIssues.md CHAT-001).
    activity: crate::activity::ActivityReporter,
}

/// What the Security page shows of an account (M9 step 7d), as the engine last reported it.
#[derive(Clone, Debug, Default)]
pub struct Security {
    /// My sessions; `None` until listed.
    pub sessions: Option<Vec<mm_model::UserSession>>,
    /// My personal access tokens: `None` until listed, `Some(None)` when not allowed.
    pub tokens: Option<Option<Vec<mm_model::UserAccessToken>>>,
    /// A new MFA secret waiting for its code.
    pub mfa_secret: Option<mm_model::MfaSecret>,
    /// A token just created, shown once.
    pub created: Option<mm_model::CreatedAccessToken>,
    /// What the last change did ("Your password was changed.").
    pub notice: Option<String>,
}

impl Session {
    pub fn new(servers_dir: PathBuf) -> Self {
        Self {
            auth: Auth::new(mm_api::default_user_agent()),
            servers_dir,
            running: Vec::new(),
            signed_out: SignedOut::default(),
            window_focused: true,
            adding: false,
            accounts: Vec::new(),
            generation: 0,
            focus: HashMap::new(),
            storage: None,
            security: None,
            activity: Default::default(),
        }
    }

    /// Reads the idle time every second and tells every signed-in account's server I'm
    /// active when the reporter says so (call once, from the singleton's constructor).
    pub fn watch_activity(&mut self, ctx: &mut ModelContext<Self>) {
        let _ = ctx.spawn(
            async {
                warpui::r#async::Timer::after(crate::activity::CHECK_EVERY).await;
                // off the main thread: it may wait for a D-Bus call on Linux
                warpui::idle::idle_time()
            },
            |me, idle, ctx| {
                let away_after = crate::settings_pages::away_after(ctx);
                if me.activity.check(idle, away_after, Instant::now()) {
                    for active in &me.running {
                        active.engine.send(Command::ReportActive);
                    }
                }
                me.watch_activity(ctx);
            },
        );
    }

    /// The shown account's Security page data ([`Session::load_security`]).
    pub fn security(&self) -> Option<&Security> {
        let active = self.active()?;
        self.security
            .as_ref()
            .filter(|(account, _)| *account == active.account_id)
            .map(|(_, security)| security)
    }

    /// Lists the shown account's sessions and tokens again; a secret or a new token shown
    /// before is forgotten. [`SessionEvent::SecurityChanged`] says when they arrive.
    pub fn load_security(&mut self, ctx: &mut ModelContext<Self>) {
        let Some(active) = self.active() else {
            return;
        };
        let account = active.account_id.clone();
        active.engine.send(Command::LoadSecurity);
        let keep = self
            .security
            .take()
            .filter(|(of, _)| *of == account)
            .map(|(_, security)| Security {
                sessions: security.sessions,
                tokens: security.tokens,
                ..Security::default()
            })
            .unwrap_or_default();
        self.security = Some((account, keep));
        ctx.emit(SessionEvent::SecurityChanged);
    }

    /// Forgets the MFA secret, the new token's text and the notice (the form closed).
    pub fn clear_security_secrets(&mut self, ctx: &mut ModelContext<Self>) {
        if let Some((_, security)) = &mut self.security {
            security.mfa_secret = None;
            security.created = None;
            security.notice = None;
            ctx.emit(SessionEvent::SecurityChanged);
        }
    }

    /// The shown account's security data, to change it.
    fn security_mut(&mut self) -> Option<&mut Security> {
        let account = self.active()?.account_id.clone();
        if self.security.as_ref().is_none_or(|(of, _)| *of != account) {
            self.security = Some((account, Security::default()));
        }
        self.security.as_mut().map(|(_, security)| security)
    }

    /// The shown account's disk use, as last measured ([`Session::measure_storage`]).
    pub fn storage(&self) -> Option<&mm_cache::StorageUsage> {
        let active = self.active()?;
        self.storage
            .as_ref()
            .filter(|(account, _)| *account == active.account_id)
            .map(|(_, usage)| usage)
    }

    /// Measures the shown account's disk use in the background (and the stored accounts'
    /// sizes); [`SessionEvent::StorageMeasured`] says when it is known.
    pub fn measure_storage(&mut self, ctx: &mut ModelContext<Self>) {
        self.refresh_accounts(ctx);
        let Some(active) = self.active() else {
            return;
        };
        let account = active.account_id.clone();
        let dir = active.account_dir.clone();
        let _ = ctx.spawn(
            async move { mm_cache::storage_usage(&dir) },
            move |me, usage, ctx| match usage {
                Ok(usage) => {
                    me.storage = Some((account, usage));
                    ctx.emit(SessionEvent::StorageMeasured);
                }
                Err(error) => log::warn!("measuring the local data: {error}"),
            },
        );
    }

    /// The shown account's messages not sent yet: drafts and pending posts. Deleting its data
    /// deletes them.
    pub fn unsent(&self) -> usize {
        let Some(active) = self.active() else {
            return 0;
        };
        let pending = active
            .engine
            .store()
            .read()
            .map_or(0, |store| store.pending.len());
        active.drafts.len() + pending
    }

    /// Settings → Storage's "Delete everything" (M9 step 4c): the shown account's engine stops,
    /// its folder is deleted, and it starts again with the same login, as on a first sign-in.
    /// False when there is no account, no saved login, or offline (which changes nothing).
    pub fn start_fresh(&mut self, ctx: &mut ModelContext<Self>) -> bool {
        if offline() || self.adding || self.running.is_empty() {
            return false;
        }
        let active = &self.running[0];
        let id = active.account_id.clone();
        let token = match ctx.secure_storage().read_value(&token_key(&id)) {
            Ok(token) if !token.is_empty() => token,
            _ => return false,
        };
        let login = Login {
            server: active.server.clone(),
            user: active.user.clone(),
            token: mm_model::SessionToken::new(token),
            access_token: active.access_token,
        };
        let ended = self.running.remove(0);
        let dir = ended.account_dir.clone();
        let engine = ended.engine;
        self.storage = None;
        log::info!("deleting the local data of account {id} and starting again");
        ctx.emit(SessionEvent::CacheClosing);
        let _ = ctx.spawn(
            async move {
                engine.shutdown();
                // Windows refuses to delete a file still open: readers close as the event
                // reaches their views.
                let mut tries = 0;
                loop {
                    match mm_cache::delete_account(&dir) {
                        Err(_) if tries < 30 => {
                            tries += 1;
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                        result => break result,
                    }
                }
            },
            move |me, deleted, ctx| {
                if let Err(error) = deleted {
                    log::warn!("deleting the local data: {error}");
                }
                me.start(id, login, Vec::new(), true, ctx);
            },
        );
        true
    }

    /// At start: the local data of accounts signed out and not opened for the days set in
    /// Settings → Storage goes (never offline). Signed-in accounts stay, used or not.
    fn delete_unused(&mut self, ctx: &mut ModelContext<Self>) {
        use crate::settings::OfflineSettings;
        if offline() || !ctx.has_singleton_model::<OfflineSettings>() {
            return;
        }
        let days = *settings::Setting::value(&OfflineSettings::as_ref(ctx).delete_unused_days);
        if days == 0 {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        let cutoff = now - days as i64 * 24 * 60 * 60 * 1000;
        for account in self.accounts.clone() {
            let id = account_id_of(&account.dir);
            let signed_in = matches!(
                ctx.secure_storage().read_value(&token_key(&id)),
                Ok(token) if !token.is_empty()
            );
            if signed_in || account.last_used.is_none_or(|used| used >= cutoff) {
                continue;
            }
            match mm_cache::delete_account(&account.dir) {
                Ok(()) => log::info!("deleted account {id}, unused for {days} days"),
                Err(error) => log::warn!("deleting unused account {id}: {error}"),
            }
        }
        self.accounts = mm_cache::stored_accounts(&self.servers_dir);
    }

    /// A chat's topic focus.
    pub fn focus(&self, channel: &ChannelId) -> Option<crate::outline::TopicFocus> {
        self.focus.get(channel).copied()
    }

    /// Sets or clears a chat's topic focus; announced as [`SessionEvent::FocusChanged`].
    pub fn set_focus(
        &mut self,
        channel: &ChannelId,
        focus: Option<crate::outline::TopicFocus>,
        ctx: &mut ModelContext<Self>,
    ) {
        let before = match focus {
            Some(focus) => self.focus.insert(channel.clone(), focus),
            None => self.focus.remove(channel),
        };
        if before != focus {
            ctx.emit(SessionEvent::FocusChanged(channel.clone()));
        }
    }

    pub fn state(&self) -> SessionState<'_> {
        match self.active() {
            Some(active) => SessionState::Active(active),
            None => SessionState::SignedOut(&self.signed_out),
        }
    }

    /// The shown account (none while the login screen is up).
    pub fn active(&self) -> Option<&Active> {
        self.running.first().filter(|_| !self.adding)
    }

    fn active_mut(&mut self) -> Option<&mut Active> {
        if self.adding {
            return None;
        }
        self.running.first_mut()
    }

    /// The signed-in accounts in a fixed order, by server and then user: the account menu's
    /// order and its Ctrl+Alt+1…9 numbers.
    pub fn ordered(&self) -> Vec<&Active> {
        let mut accounts: Vec<&Active> = self.running.iter().collect();
        accounts.sort_by(|a, b| {
            (a.server.as_str(), a.user.username.as_str())
                .cmp(&(b.server.as_str(), b.user.username.as_str()))
        });
        accounts
    }

    /// The login screen is up to add an account while others run.
    pub fn adding(&self) -> bool {
        self.adding
    }

    /// Shows the login screen to add an account; the running ones keep going in the
    /// background. [`Session::cancel_adding`] goes back.
    pub fn add_account(&mut self, ctx: &mut ModelContext<Self>) {
        if self.running.is_empty() || self.adding {
            return;
        }
        self.hide_shown();
        self.adding = true;
        self.signed_out = SignedOut::default();
        self.accounts = mm_cache::stored_accounts(&self.servers_dir);
        ctx.emit(SessionEvent::StateChanged);
    }

    /// Back from the login screen to the account shown before.
    pub fn cancel_adding(&mut self, ctx: &mut ModelContext<Self>) {
        if self.adding {
            self.on_shown(ctx);
        }
    }

    /// Every signed-in account, the shown one first.
    pub fn running(&self) -> impl Iterator<Item = &Active> {
        self.running.iter()
    }

    /// Shows a running account instead of the current one. False when it isn't running.
    pub fn show(&mut self, account_id: &str, ctx: &mut ModelContext<Self>) -> bool {
        let Some(index) = self
            .running
            .iter()
            .position(|active| active.account_id == account_id)
        else {
            return false;
        };
        if index > 0 || self.adding {
            self.hide_shown();
            let active = self.running.remove(index);
            self.running.insert(0, active);
            self.on_shown(ctx);
        }
        true
    }

    /// An `mmauth://` link from the OS: passed on to whoever waits for one (the SSO login,
    /// step 3b).
    pub fn on_link(&mut self, link: ml_links::Link, ctx: &mut ModelContext<Self>) {
        ctx.emit(SessionEvent::Link(link));
    }

    /// The window gained or lost the focus: the shown account's engine is told.
    pub fn set_window_focused(&mut self, focused: bool) {
        self.window_focused = focused;
        self.send(Command::SetFocused(focused));
    }

    /// The shown account goes to the background: its engine marks nothing read and has no
    /// chat open.
    fn hide_shown(&mut self) {
        if let Some(active) = self.running.first_mut() {
            active.engine.send(Command::CloseChannel);
            active.engine.send(Command::SetFocused(false));
            active.typing = TypingUsers::default();
            active.typing_timer = false;
        }
    }

    /// The first running account was just shown: its engine learns the window's focus, the
    /// UI rebuilds for it.
    fn on_shown(&mut self, ctx: &mut ModelContext<Self>) {
        self.adding = false;
        let focused = self.window_focused;
        if let Some(active) = self.running.first() {
            log::info!("showing account {}", active.account_id);
            active.engine.send(Command::SetFocused(focused));
            active.engine.send(Command::MarkShown);
        }
        self.focus.clear();
        ctx.emit(SessionEvent::StateChanged);
    }

    /// The shared store of the running account.
    pub fn store(&self) -> Option<&SharedStore> {
        self.active().map(|active| active.engine.store())
    }

    /// Every chat's topic analysis (MatterLite-Sense.md), of the running account.
    pub fn sense(&self) -> Option<&mm_sync::SharedSense> {
        self.active().map(|active| active.engine.sense())
    }

    pub fn send(&self, command: Command) {
        if let Some(active) = self.active() {
            active.engine.send(command);
        }
    }

    /// The language model for Sense, as set up.
    pub fn llm(&self) -> Option<&mm_sync::LlmSetup> {
        self.active().and_then(|active| active.llm.as_ref())
    }

    /// A chat's questions to the language model still open, and why the model was paused.
    pub fn llm_status(&self, channel: &ChannelId) -> (usize, Option<&str>) {
        self.active()
            .and_then(|active| active.llm_status.get(channel))
            .map_or((0, None), |(open, error)| (*open, error.as_deref()))
    }

    /// Allows sending chat text to the set-up endpoint, or withdraws that.
    pub fn allow_llm(&mut self, allowed: bool, ctx: &mut ModelContext<Self>) {
        let Some(id) = self.llm().map(|setup| setup.endpoint.consent_id()) else {
            return;
        };
        self.set_ui_state(LLM_CONSENT, allowed.then_some(id));
        self.change_llm(|setup| setup.consented = allowed, ctx);
    }

    /// A chat's Sense mode in the shown account (the mode for new chats until it is first
    /// seen).
    pub fn sense_mode(&self, channel: &ChannelId, app: &warpui::AppContext) -> ChatMode {
        match self.active() {
            Some(active) => active.sense_mode(channel, app),
            None => sense_settings(app).1,
        }
    }

    /// Whether Sense is on (`sense.enabled`).
    pub fn sense_enabled(app: &warpui::AppContext) -> bool {
        sense_settings(app).0
    }

    /// Whether `channel`'s text may go to the language model: one is set up and allowed,
    /// Sense is on, and the chat's mode includes it.
    pub fn llm_allowed(&self, channel: &ChannelId, app: &warpui::AppContext) -> bool {
        self.llm().is_some_and(|setup| setup.consented)
            && sense_settings(app).0
            && self.sense_mode(channel, app) == ChatMode::Llm
    }

    /// Sets a chat's Sense mode in the shown account.
    pub fn set_sense_mode(
        &mut self,
        channel: &ChannelId,
        mode: ChatMode,
        ctx: &mut ModelContext<Self>,
    ) {
        let Some(active) = self.active_mut() else {
            return;
        };
        if active.sense_modes.get(channel) == Some(&mode) {
            return;
        }
        log::info!("sense of {channel}: set to {}", mode.as_str());
        active.sense_modes.insert(channel.clone(), mode);
        active.put_ui_state(
            &format!("{SENSE_MODE}{channel}"),
            Some(mode.as_str().to_owned()),
        );
        let modes = engine_modes(active, ctx);
        active.engine.send(Command::SenseModes(modes));
        ctx.emit(SessionEvent::SenseModes);
    }

    /// Gives every chat of the shown account the mode for new chats ("Apply to all chats").
    pub fn apply_sense_default(&mut self, ctx: &mut ModelContext<Self>) {
        let default = sense_settings(ctx).1;
        let Some(active) = self.active_mut() else {
            return;
        };
        let channels: Vec<ChannelId> = active
            .engine
            .store()
            .read()
            .map(|store| store.channels.keys().cloned().collect())
            .unwrap_or_default();
        log::info!(
            "sense: {} chats set to {}",
            channels.len(),
            default.as_str()
        );
        for channel in channels {
            active.put_ui_state(
                &format!("{SENSE_MODE}{channel}"),
                Some(default.as_str().to_owned()),
            );
            active.sense_modes.insert(channel, default);
        }
        let modes = engine_modes(active, ctx);
        active.engine.send(Command::SenseModes(modes));
        ctx.emit(SessionEvent::SenseModes);
    }

    /// `sense.enabled` or the mode for new chats changed: every engine hears of it.
    fn sense_settings_changed(&mut self, ctx: &mut ModelContext<Self>) {
        for active in &self.running {
            active
                .engine
                .send(Command::SenseModes(engine_modes(active, ctx)));
        }
        ctx.emit(SessionEvent::SenseModes);
    }

    /// Follows the Sense settings (call once, from the singleton's constructor).
    pub fn watch_settings(&mut self, ctx: &mut ModelContext<Self>) {
        use crate::settings::{OfflineSettings, SenseSettings};
        if ctx.has_singleton_model::<OfflineSettings>() {
            let mut last = offline_sync_settings(ctx);
            ctx.subscribe_to_model(&OfflineSettings::handle(ctx), move |me, _, _, ctx| {
                let now = offline_sync_settings(ctx);
                if now != last {
                    last = now.clone();
                    for active in &me.running {
                        active.engine.send(Command::SetSync(now.clone()));
                    }
                }
            });
        }
        if !ctx.has_singleton_model::<SenseSettings>() {
            return;
        }
        let mut last = sense_settings(ctx);
        ctx.subscribe_to_model(&SenseSettings::handle(ctx), move |me, _, _, ctx| {
            let now = sense_settings(ctx);
            if now != last {
                last = now;
                me.sense_settings_changed(ctx);
            }
        });
    }

    /// The chats an engine event shows were seen: new ones get their mode.
    fn note_seen(&mut self, index: usize, event: &Event, ctx: &mut ModelContext<Self>) {
        let channels: Vec<ChannelId> = match event {
            Event::Hydrated | Event::Ready { .. } | Event::Resynced => self.running[index]
                .engine
                .store()
                .read()
                .map(|store| store.channels.keys().cloned().collect())
                .unwrap_or_default(),
            Event::Changed(deltas) => deltas
                .iter()
                .filter_map(|delta| match delta {
                    StoreDelta::ChannelChanged(channel)
                    | StoreDelta::MemberChanged(channel)
                    | StoreDelta::TimelineChanged(channel) => Some(channel.clone()),
                    _ => None,
                })
                .collect(),
            _ => return,
        };
        let default = sense_settings(ctx).1;
        let active = &mut self.running[index];
        if active.note_chats(channels, default) {
            let modes = engine_modes(active, ctx);
            active.engine.send(Command::SenseModes(modes));
            ctx.emit(SessionEvent::SenseModes);
        }
    }

    /// Sets up the language model (none: off): the settings, and the API key in secure
    /// storage when one is given (`Some("")` removes it). A new endpoint asks for consent
    /// again.
    pub fn configure_llm(
        &mut self,
        endpoint: Option<mm_sense::llm::Endpoint>,
        tasks: mm_sync::LlmTasks,
        key: Option<String>,
        ctx: &mut ModelContext<Self>,
    ) {
        use crate::settings::{LlmProtocol, LlmTask, SenseSettings};
        use settings::Setting as _;
        if let Some(key) = &key {
            let stored = if key.is_empty() {
                ctx.secure_storage().remove_value(LLM_KEY)
            } else {
                ctx.secure_storage().write_value(LLM_KEY, key)
            };
            match stored {
                Ok(()) | Err(warpui_extras::secure_storage::Error::NotFound) => {}
                Err(error) => log::warn!("saving the language model's key: {error}"),
            }
        }
        if ctx.has_singleton_model::<SenseSettings>() {
            let protocol = match endpoint.as_ref().map(|e| e.protocol) {
                None => LlmProtocol::None,
                Some(mm_sense::llm::Protocol::OpenAi) => LlmProtocol::Openai,
                Some(mm_sense::llm::Protocol::Anthropic) => LlmProtocol::Anthropic,
            };
            let (url, model) = endpoint
                .as_ref()
                .map(|e| (e.url.clone(), e.model.clone()))
                .unwrap_or_default();
            let list: Vec<LlmTask> = [
                (tasks.titles, LlmTask::Titles),
                (tasks.labels, LlmTask::Labels),
                (tasks.segments, LlmTask::Segments),
            ]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, task)| task)
            .collect();
            SenseSettings::handle(ctx).update(ctx, |settings, ctx| {
                let results = [
                    settings.llm_protocol.set_value(protocol, ctx),
                    settings.llm_url.set_value(url, ctx),
                    settings.llm_model.set_value(model, ctx),
                    settings.llm_tasks.set_value(list, ctx),
                ];
                for error in results.into_iter().filter_map(Result::err) {
                    log::warn!("saving the language model's settings: {error}");
                }
            });
        }
        let offline = offline();
        let Some(active) = self.active_mut() else {
            return;
        };
        let ui_state = active.ui_state.clone();
        let setup = (!offline).then(|| llm_setup(ctx, &ui_state)).flatten();
        if let Some(active) = self.active_mut() {
            active.llm = setup.clone();
            active.llm_status.clear();
            active.engine.send(Command::SenseLlm(setup));
        }
        ctx.emit(SessionEvent::SenseLlm(None));
    }

    fn change_llm(
        &mut self,
        change: impl FnOnce(&mut mm_sync::LlmSetup),
        ctx: &mut ModelContext<Self>,
    ) {
        let Some(active) = self.active_mut() else {
            return;
        };
        let Some(setup) = active.llm.as_mut() else {
            return;
        };
        change(setup);
        let setup = setup.clone();
        active.engine.send(Command::SenseLlm(Some(setup)));
        ctx.emit(SessionEvent::SenseLlm(None));
    }

    /// Saves a piece of UI state in the account's cache (`None` removes it).
    pub fn set_ui_state(&mut self, key: &str, value: Option<String>) {
        if let Some(active) = self.active_mut() {
            active.put_ui_state(key, value);
        }
    }

    /// Saves the unsent text of a composer (empty: deletes it); the cache write is the
    /// engine's.
    /// Saves a composer's unsent text and uploaded files (both empty: none).
    pub fn set_draft(
        &mut self,
        channel: &ChannelId,
        root: &PostId,
        message: String,
        files: Vec<mm_model::FileInfo>,
        ctx: &mut ModelContext<Self>,
    ) {
        let Some(active) = self.active_mut() else {
            return;
        };
        let key = (channel.clone(), root.clone());
        let same_text = active
            .drafts
            .get(&key)
            .map_or(message.is_empty(), |old| *old == message);
        let same_files = active
            .draft_files
            .get(&key)
            .map_or(files.is_empty(), |old| *old == files);
        if same_text && same_files {
            return;
        }
        active.set_draft_here(key, message.clone(), files.clone());
        active.engine.send(Command::SaveDraft {
            channel: channel.clone(),
            root: root.clone(),
            message,
            files,
        });
        ctx.emit(SessionEvent::DraftsChanged);
    }

    pub fn auth(&self) -> &Auth {
        &self.auth
    }

    /// Accounts with local data, most recently used first (as of the last sign-out).
    pub fn accounts(&self) -> &[StoredAccount] {
        &self.accounts
    }

    pub fn refresh_accounts(&mut self, ctx: &mut ModelContext<Self>) {
        self.accounts = mm_cache::stored_accounts(&self.servers_dir);
        ctx.emit(SessionEvent::StatusChanged);
    }

    /// At launch: opens every account whose token is stored, showing the most recently used
    /// of them; without any, shows the login with the most recent account filled in.
    pub fn restore(&mut self, ctx: &mut ModelContext<Self>) {
        self.accounts = mm_cache::stored_accounts(&self.servers_dir);
        self.delete_unused(ctx);
        let Some(first) = self.accounts.first().cloned() else {
            return;
        };
        let mut shown = false;
        for account in self.accounts.clone() {
            shown |= self.open(&account, !shown, ctx);
        }
        if !shown {
            self.signed_out = prefill(&first, None);
            ctx.emit(SessionEvent::StateChanged);
        }
    }

    /// Shows a stored account: the running one, else opened with its saved token. False when
    /// there is no token (or no server URL), so the user must log in.
    pub fn continue_account(
        &mut self,
        account: &StoredAccount,
        ctx: &mut ModelContext<Self>,
    ) -> bool {
        self.show(&account_id_of(&account.dir), ctx) || self.open(account, true, ctx)
    }

    /// Starts a stored account's engine with its saved token, shown or in the background.
    fn open(&mut self, account: &StoredAccount, show: bool, ctx: &mut ModelContext<Self>) -> bool {
        let Some(server) = account
            .server_url
            .as_deref()
            .and_then(|url| ServerUrl::parse(url).ok())
        else {
            return false;
        };
        let id = account_id_of(&account.dir);
        let token = match ctx.secure_storage().read_value(&token_key(&id)) {
            Ok(token) if !token.is_empty() => token,
            // Offline the token is never sent: a copy of another computer's data opens without
            // one (its token is sealed to that computer's user).
            _ if offline() => {
                log::info!("offline: opening account {id} without its login");
                String::new()
            }
            Ok(_) | Err(warpui_extras::secure_storage::Error::NotFound) => return false,
            Err(error) => {
                log::warn!("reading the stored login of {id}: {error}");
                return false;
            }
        };
        log::info!("opening account {id} on {}", server.as_str());
        self.start(
            id,
            Login {
                server,
                user: account.user.clone(),
                token: mm_model::SessionToken::new(token),
                access_token: account.access_token,
            },
            Vec::new(),
            show,
            ctx,
        );
        true
    }

    /// After a successful login: stores the token and starts the engine. `access_token`: the
    /// token is a personal access token, not a session's.
    pub fn sign_in(
        &mut self,
        server: ServerUrl,
        response: LoginResponse,
        access_token: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let id = mm_cache::account_id(server.as_str(), &response.user.id);
        let mut notices = Vec::new();
        if let Err(error) = ctx
            .secure_storage()
            .write_value(&token_key(&id), response.token.expose())
        {
            log::warn!("saving the login of {id}: {error}");
            notices.push(
                "The login couldn't be saved in the system's secure storage, so you'll have to \
                 log in again next time."
                    .to_owned(),
            );
        }
        log::info!("signed in as account {id} on {}", server.as_str());
        // Signing in again to a running account replaces its engine (and token).
        if let Some(index) = self
            .running
            .iter()
            .position(|active| active.account_id == id)
        {
            stop(self.running.remove(index));
        }
        self.hide_shown();
        self.start(
            id,
            Login {
                server,
                user: response.user,
                token: response.token,
                access_token,
            },
            notices,
            true,
            ctx,
        );
    }

    /// Logs out (the engine revokes the session); the local data stays unless `delete_data`.
    pub fn log_out(&mut self, delete_data: bool, ctx: &mut ModelContext<Self>) {
        if let Some(active) = self.active_mut() {
            active.logging_out = true;
            active.engine.send(Command::Logout { delete_data });
            ctx.emit(SessionEvent::StatusChanged);
        }
    }

    pub fn resolve_server_change(&mut self, answer: ServerChange, ctx: &mut ModelContext<Self>) {
        if let Some(active) = self.active_mut()
            && active.server_changed
        {
            active.server_changed = false;
            active.engine.send(Command::ResolveServerChange(answer));
            ctx.emit(SessionEvent::StatusChanged);
        }
    }

    pub fn dismiss_notice(&mut self, ctx: &mut ModelContext<Self>) {
        match self.active_mut() {
            Some(active) => {
                if active.notices.is_empty() {
                    return;
                }
                active.notices.remove(0);
            }
            None => {
                if self.signed_out.notice.take().is_none() {
                    return;
                }
            }
        }
        ctx.emit(SessionEvent::StatusChanged);
    }

    /// Deletes a stored account's local data and its saved token (login screen).
    pub fn delete_account(&mut self, dir: &Path, ctx: &mut ModelContext<Self>) {
        if self
            .running
            .iter()
            .any(|active| self.servers_dir.join(&active.account_id) == dir)
        {
            return;
        }
        let id = account_id_of(dir);
        let _ = ctx.secure_storage().remove_value(&token_key(&id));
        if let Err(error) = mm_cache::delete_account(dir) {
            log::warn!("deleting {}: {error}", dir.display());
        }
        self.refresh_accounts(ctx);
    }

    /// At quit: stops every engine, saving its state and flushing its cache.
    pub fn shutdown(&mut self) {
        let running = std::mem::take(&mut self.running);
        // Each shutdown waits for its engine; they stop together.
        let threads: Vec<_> = running
            .into_iter()
            .map(|active| std::thread::spawn(move || active.engine.shutdown()))
            .collect();
        for thread in threads {
            let _ = thread.join();
        }
    }

    /// Starts an account's engine: shown (the current account goes to the background) or in
    /// the background.
    fn start(
        &mut self,
        account_id: String,
        login: Login,
        notices: Vec<String>,
        show: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        let Login {
            server,
            user,
            token,
            access_token,
        } = login;
        let mut config = EngineConfig::new(server.clone(), token, self.servers_dir.clone());
        config.offline = offline();
        config.sync = offline_sync_settings(ctx);
        config.access_token = access_token;
        // Loaded only when a chat's mode first needs it.
        config.sense_models = models_dir();
        if config.sense_models.is_none() {
            log::info!("sense: no models folder (script/fetch-models); words only");
        }
        let account_dir = self.servers_dir.join(&account_id);
        let ui_state = mm_cache::ui_state(&account_dir);
        let sense_modes = saved_modes(&ui_state);
        let (enabled, default) = sense_settings(ctx);
        config.sense_modes = SenseModes {
            enabled,
            default,
            chats: sense_modes.clone(),
        };
        // Offline sends nothing anywhere, chat text to a model included.
        let llm = (!config.offline)
            .then(|| llm_setup(ctx, &ui_state))
            .flatten();
        config.sense_llm = llm.clone();
        let saved = mm_cache::drafts(&account_dir);
        let draft_files = saved
            .iter()
            .map(|draft| {
                (
                    (draft.channel.clone(), draft.root.clone()),
                    mm_sync::draft_files(&draft.extra),
                )
            })
            .filter(|(_, files)| !files.is_empty())
            .collect();
        let drafts = saved
            .into_iter()
            .filter(|draft| !draft.message.trim().is_empty())
            .map(|draft| ((draft.channel, draft.root), draft.message))
            .collect();
        if account_dir.is_dir() {
            config.user_id = Some(user.id.clone());
        }
        let engine = mm_sync::start(config);
        self.generation += 1;
        let generation = self.generation;
        ctx.spawn_stream_local(
            engine.events().clone(),
            move |me, event, ctx| me.on_engine_event(generation, event, ctx),
            move |me, ctx| me.on_engine_gone(generation, ctx),
        );
        let active = Active {
            account_id,
            generation,
            server,
            user,
            engine,
            hydrated: false,
            ready: false,
            connection: ConnectionState::Connecting,
            was_ready: false,
            sync: SyncStatus::default(),
            server_changed: false,
            logging_out: false,
            access_token,
            notices,
            last_error: None,
            account_dir,
            drafts,
            draft_files,
            typing: TypingUsers::default(),
            typing_timer: false,
            ui_state,
            llm,
            llm_status: HashMap::new(),
            sense_modes,
        };
        if show {
            self.hide_shown();
            self.running.insert(0, active);
            self.on_shown(ctx);
        } else {
            active.engine.send(Command::SetFocused(false));
            self.running.push(active);
            ctx.emit(SessionEvent::StatusChanged);
        }
    }

    /// An account's session ended (logout, a revoked session, a stopped engine): its engine
    /// stops. The next running account is shown when it was the shown one, else the login
    /// screen; `signed_out.notice` goes to whichever is shown.
    fn end(&mut self, generation: u64, signed_out: SignedOut, ctx: &mut ModelContext<Self>) {
        let Some(index) = self
            .running
            .iter()
            .position(|active| active.generation == generation)
        else {
            return;
        };
        let ended = self.running.remove(index);
        let label = format!("@{} on {}", ended.user.username, ended.server.as_str());
        stop(ended);
        self.accounts = mm_cache::stored_accounts(&self.servers_dir);
        let notice = signed_out
            .notice
            .clone()
            .map(|notice| format!("{label}: {notice}"));
        match self.running.first_mut() {
            Some(next) => {
                next.notices.extend(notice);
                if index == 0 && !self.adding {
                    self.on_shown(ctx);
                } else {
                    ctx.emit(SessionEvent::StatusChanged);
                }
            }
            None => {
                self.adding = false;
                self.signed_out = signed_out;
                ctx.emit(SessionEvent::StateChanged);
            }
        }
    }

    fn on_engine_event(&mut self, generation: u64, event: Event, ctx: &mut ModelContext<Self>) {
        let Some(index) = self
            .running
            .iter()
            .position(|active| active.generation == generation)
        else {
            if event == Event::Stopped {
                self.on_engine_gone(generation, ctx);
            }
            return;
        };
        self.note_seen(index, &event, ctx);
        // The automatic timezone is this computer's, as the webapp keeps it the browser's.
        if matches!(event, Event::Ready { .. }) {
            let active = &self.running[index];
            let update = active
                .engine
                .store()
                .read()
                .ok()
                .and_then(|store| crate::settings_account::automatic_timezone_update(&store));
            if let Some(timezone) = update {
                log::info!("timezone: the automatic one is set to this computer's");
                active.engine.send(Command::SetTimezone(timezone));
            }
        }
        if index > 0 || self.adding {
            self.on_background_event(index, event, ctx);
            return;
        }
        let active = &mut self.running[0];
        match event {
            Event::Hydrated => {
                active.hydrated = true;
                ctx.emit(SessionEvent::Reloaded);
                ctx.emit(SessionEvent::StatusChanged);
            }
            Event::CacheMovedAside(path) => {
                active.notices.push(format!(
                    "The local cache was damaged and has been moved aside ({}). It is being \
                     rebuilt from the server.",
                    path.display()
                ));
                ctx.emit(SessionEvent::StatusChanged);
            }
            Event::CacheOpened(path) => log::info!("cache {}", path.display()),
            Event::DraftChanged {
                channel,
                root,
                message,
                files,
            } => {
                active.set_draft_here((channel, root), message, files);
                ctx.emit(SessionEvent::DraftsChanged);
            }
            Event::Ready { resumed } => {
                log::info!(
                    "ready ({})",
                    if resumed { "resumed" } else { "bootstrapped" }
                );
                active.hydrated = true;
                active.ready = true;
                active.was_ready = true;
                if let Ok(store) = active.engine.store().read()
                    && let Some(me) = store.users.get(&store.me)
                {
                    active.user = User::clone(me);
                }
                if !resumed {
                    ctx.emit(SessionEvent::Reloaded);
                }
                ctx.emit(SessionEvent::StatusChanged);
            }
            Event::Resynced => {
                active.ready = true;
                ctx.emit(SessionEvent::Reloaded);
                ctx.emit(SessionEvent::StatusChanged);
            }
            Event::ServerChanged => {
                active.server_changed = true;
                ctx.emit(SessionEvent::StatusChanged);
            }
            Event::Changed(deltas) => {
                if update_typing(active, &deltas) {
                    ctx.emit(SessionEvent::TypingChanged);
                    self.schedule_typing_expiry(ctx);
                }
                ctx.emit(SessionEvent::Changed(deltas));
            }
            Event::ChannelOpened {
                channel,
                last_viewed_at,
            } => ctx.emit(SessionEvent::ChannelOpened {
                channel,
                last_viewed_at,
            }),
            Event::ImageReady(key) => ctx.emit(SessionEvent::ImageReady(key)),
            Event::FileThumbnail(id) => ctx.emit(SessionEvent::File(FileEvent::Thumbnail(id))),
            Event::FileReady { id, path } => {
                ctx.emit(SessionEvent::File(FileEvent::Ready { id, path }))
            }
            Event::FileProgress { id, done, total } => {
                ctx.emit(SessionEvent::File(FileEvent::Progress { id, done, total }))
            }
            Event::FileIndexed(id) => ctx.emit(SessionEvent::File(FileEvent::Indexed(id))),
            Event::ChatFilesListed(channel) => {
                ctx.emit(SessionEvent::File(FileEvent::ChatListed(channel)))
            }
            Event::Scheduled {
                channel,
                root,
                result,
            } => ctx.emit(SessionEvent::Scheduled {
                channel,
                root,
                result,
            }),
            Event::CommandDone {
                channel,
                root,
                command,
                result,
            } => ctx.emit(SessionEvent::CommandDone {
                channel,
                root,
                command,
                result,
            }),
            Event::CommandSuggestions {
                channel,
                input,
                suggestions,
            } => ctx.emit(SessionEvent::CommandSuggestions {
                channel,
                input,
                suggestions,
            }),
            Event::OpenDialog(dialog) => ctx.emit(SessionEvent::OpenDialog(dialog)),
            Event::DialogSubmitted {
                callback_id,
                result,
            } => ctx.emit(SessionEvent::DialogSubmitted {
                callback_id,
                result,
            }),
            Event::Notify(notification) => {
                let account = active.account_id.clone();
                ctx.emit(SessionEvent::Notify {
                    account,
                    notification,
                });
            }
            Event::PostActionDone {
                post,
                action,
                result,
            } => ctx.emit(SessionEvent::PostActionDone {
                post,
                action,
                result,
            }),
            Event::FilesFound { query, result } => {
                ctx.emit(SessionEvent::File(FileEvent::Found { query, result }))
            }
            Event::FileFailed { id, error } => {
                ctx.emit(SessionEvent::File(FileEvent::Failed { id, error }))
            }
            Event::UploadProgress {
                client_id,
                done,
                total,
            } => ctx.emit(SessionEvent::Upload(UploadEvent::Progress {
                client_id,
                done,
                total,
            })),
            Event::Uploaded { client_id, info } => {
                ctx.emit(SessionEvent::Upload(UploadEvent::Done { client_id, info }))
            }
            Event::UploadFailed { client_id, error } => {
                ctx.emit(SessionEvent::Upload(UploadEvent::Failed {
                    client_id,
                    error,
                }))
            }
            Event::SenseUpdated { channel } => ctx.emit(SessionEvent::SenseUpdated(channel)),
            Event::SenseProgress {
                channel,
                done,
                total,
            } => ctx.emit(SessionEvent::SenseProgress(channel, done, total)),
            Event::SenseSuggestions { channel, result } => {
                ctx.emit(SessionEvent::SenseSuggestions(channel, result))
            }
            Event::SenseLlm {
                channel,
                open,
                error,
            } => {
                active.llm_status.insert(channel.clone(), (open, error));
                ctx.emit(SessionEvent::SenseLlm(Some(channel)));
            }
            Event::Connection(connection) => {
                active.connection = connection;
                // Back online after a drop: the WebSocket session resumes with the missed
                // events (or the engine resyncs and says so), so the store is current again.
                // At start, `Ready` says it.
                active.ready = connection == ConnectionState::Online && active.was_ready;
                ctx.emit(SessionEvent::StatusChanged);
            }
            Event::Sync(status) => {
                active.sync = status;
                ctx.emit(SessionEvent::StatusChanged);
            }
            Event::LoggedOut => {
                let _ = ctx
                    .secure_storage()
                    .remove_value(&token_key(&active.account_id));
                let notice = (!active.logging_out).then(|| {
                    if active.access_token {
                        "The server no longer accepts your access token (it was revoked or \
                         expired). Log in again."
                            .to_owned()
                    } else {
                        "Your session ended (it expired or was revoked). Log in again.".to_owned()
                    }
                });
                let signed_out = SignedOut {
                    notice,
                    server: Some(active.server.as_str().to_owned()),
                    login_id: Some(active.user.username.clone()),
                };
                log::info!("logged out of account {}", active.account_id);
                self.end(generation, signed_out, ctx);
            }
            Event::StorageChanged => self.measure_storage(ctx),
            Event::Sessions(sessions) => {
                if let Some(security) = self.security_mut() {
                    security.sessions = Some(sessions);
                }
                ctx.emit(SessionEvent::SecurityChanged);
            }
            Event::AccessTokens(tokens) => {
                if let Some(security) = self.security_mut() {
                    security.tokens = Some(tokens);
                }
                ctx.emit(SessionEvent::SecurityChanged);
            }
            Event::MfaSecret(secret) => {
                if let Some(security) = self.security_mut() {
                    security.mfa_secret = Some(secret);
                }
                ctx.emit(SessionEvent::SecurityChanged);
            }
            Event::AccessTokenCreated(token) => {
                if let Some(security) = self.security_mut() {
                    security.created = Some(token);
                }
                ctx.emit(SessionEvent::SecurityChanged);
            }
            Event::SecurityDone(notice) => {
                if let Some(security) = self.security_mut() {
                    security.notice = Some(notice);
                    security.mfa_secret = None;
                }
                ctx.emit(SessionEvent::SecurityChanged);
            }
            Event::Error(message) => {
                log::warn!("engine: {message}");
                active.last_error = Some(message.clone());
                ctx.emit(SessionEvent::Error(message));
            }
            Event::Stopped => self.on_engine_gone(generation, ctx),
        }
    }

    /// What a background account's engine reports: only its state is kept (connection, sync,
    /// readiness, notices); what would change the screen waits until it is shown, which
    /// redraws everything.
    fn on_background_event(&mut self, index: usize, event: Event, ctx: &mut ModelContext<Self>) {
        let active = &mut self.running[index];
        match event {
            Event::Hydrated => {
                active.hydrated = true;
                ctx.emit(SessionEvent::BackgroundUnread);
            }
            // Shown once the account is.
            Event::DraftChanged {
                channel,
                root,
                message,
                files,
            } => active.set_draft_here((channel, root), message, files),
            Event::Notify(notification) => {
                let account = active.account_id.clone();
                ctx.emit(SessionEvent::Notify {
                    account,
                    notification,
                });
            }
            Event::Changed(deltas) => {
                if deltas.iter().any(affects_unread) {
                    ctx.emit(SessionEvent::BackgroundUnread);
                }
            }
            Event::Ready { .. } => {
                active.hydrated = true;
                active.ready = true;
                active.was_ready = true;
                if let Ok(store) = active.engine.store().read()
                    && let Some(me) = store.users.get(&store.me)
                {
                    active.user = User::clone(me);
                }
                ctx.emit(SessionEvent::BackgroundUnread);
            }
            Event::Resynced => {
                active.ready = true;
                ctx.emit(SessionEvent::BackgroundUnread);
            }
            Event::ServerChanged => active.server_changed = true,
            Event::CacheMovedAside(path) => active.notices.push(format!(
                "The local cache was damaged and has been moved aside ({}). It is being rebuilt \
                 from the server.",
                path.display()
            )),
            Event::Connection(connection) => {
                active.connection = connection;
                active.ready = connection == ConnectionState::Online && active.was_ready;
            }
            Event::Sync(status) => active.sync = status,
            Event::SenseLlm {
                channel,
                open,
                error,
            } => {
                active.llm_status.insert(channel, (open, error));
            }
            Event::LoggedOut => {
                let _ = ctx
                    .secure_storage()
                    .remove_value(&token_key(&active.account_id));
                log::info!("logged out of background account {}", active.account_id);
                let notice = (!active.logging_out)
                    .then(|| "The session ended (it expired or was revoked).".to_owned());
                let generation = active.generation;
                self.end(
                    generation,
                    SignedOut {
                        notice,
                        ..SignedOut::default()
                    },
                    ctx,
                );
            }
            Event::Error(message) => {
                log::warn!(
                    "engine of background account {}: {message}",
                    active.account_id
                );
                active.last_error = Some(message);
            }
            Event::Stopped => {
                let generation = active.generation;
                self.on_engine_gone(generation, ctx);
            }
            _ => {}
        }
    }

    /// Drops typing entries once they are an interval old, checking again while any are left.
    fn schedule_typing_expiry(&mut self, ctx: &mut ModelContext<Self>) {
        let Some(active) = self.active_mut() else {
            return;
        };
        if active.typing_timer || active.typing.is_empty() {
            return;
        }
        active.typing_timer = true;
        let generation = active.generation;
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(TYPING_CHECK).await },
            move |me, _, ctx| {
                let Some(active) = me
                    .active_mut()
                    .filter(|active| active.generation == generation)
                else {
                    return;
                };
                active.typing_timer = false;
                let interval = active
                    .engine
                    .store()
                    .read()
                    .map_or(crate::composer::DEFAULT_TYPING_INTERVAL, |store| {
                        crate::composer::typing_interval(&store)
                    });
                if active.typing.expire(Instant::now(), interval) {
                    ctx.emit(SessionEvent::TypingChanged);
                }
                me.schedule_typing_expiry(ctx);
            },
        );
    }

    /// An engine stopped without a logout (a fatal error).
    fn on_engine_gone(&mut self, generation: u64, ctx: &mut ModelContext<Self>) {
        let Some(active) = self
            .running
            .iter()
            .find(|active| active.generation == generation)
        else {
            // After a logout: the engine has now deleted the data if asked.
            self.refresh_accounts(ctx);
            return;
        };
        let mut notice = "The connection to the server stopped.".to_owned();
        if let Some(error) = &active.last_error {
            notice.push(' ');
            notice.push_str(error);
        }
        let signed_out = SignedOut {
            notice: Some(notice),
            server: Some(active.server.as_str().to_owned()),
            login_id: Some(active.user.username.clone()),
        };
        self.end(generation, signed_out, ctx);
    }
}

/// Stops an account's engine without waiting on the UI thread.
fn stop(active: Active) {
    let engine = active.engine;
    let _ = std::thread::Builder::new()
        .name("engine shutdown".into())
        .spawn(move || engine.shutdown());
}

/// A store change that can change unread counts (the app's badge, the account menu's marks).
pub(crate) fn affects_unread(delta: &StoreDelta) -> bool {
    matches!(
        delta,
        StoreDelta::ChannelChanged(_)
            | StoreDelta::MemberChanged(_)
            | StoreDelta::ChannelRemoved(_)
            | StoreDelta::MarkedRead { .. }
            | StoreDelta::ThreadCountsChanged(_)
            | StoreDelta::CrtChanged
            | StoreDelta::UserChanged(_)
    )
}

/// How often typing entries are checked for expiry.
const TYPING_CHECK: Duration = Duration::from_millis(500);

/// Typing events add entries; a post by someone typing ends theirs. Whether anything changed.
fn update_typing(active: &mut Active, deltas: &[StoreDelta]) -> bool {
    let mut changed = false;
    let now = Instant::now();
    let Ok(store) = active.engine.store().read() else {
        return false;
    };
    for delta in deltas {
        match delta {
            StoreDelta::Typing {
                channel,
                root,
                user,
            } if *user != store.me => {
                active
                    .typing
                    .add(channel.clone(), root.clone(), user.clone(), now);
                changed = true;
            }
            StoreDelta::PostsChanged(ids) if !active.typing.is_empty() => {
                for post in ids.iter().filter_map(|id| store.posts.get(id)) {
                    changed |= active.typing.posted(&post.channel_id, &post.user_id);
                }
            }
            _ => {}
        }
    }
    changed
}

/// The login fields for a stored account.
pub fn prefill(account: &StoredAccount, notice: Option<String>) -> SignedOut {
    SignedOut {
        notice,
        server: account.server_url.clone(),
        login_id: Some(account.user.username.clone()),
    }
}

/// An account directory is named after its account id.
fn account_id_of(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Entity for Session {
    type Event = SessionEvent;
}

impl SingletonEntity for Session {}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
