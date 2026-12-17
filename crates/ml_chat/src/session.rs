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
    Auth, Command, ConnectionState, EngineConfig, EngineHandle, Event, ServerChange, SharedStore,
    SyncStatus,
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
    /// Unsent composer texts by chat and thread root (saved in the cache).
    drafts: HashMap<(ChannelId, PostId), String>,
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
}

impl Active {
    /// The unsent text of a chat's composer (`root` empty) or a thread's.
    pub fn draft(&self, channel: &ChannelId, root: &PostId) -> Option<&str> {
        self.drafts
            .get(&(channel.clone(), root.clone()))
            .map(String::as_str)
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

    pub fn ui_state(&self, key: &str) -> Option<&str> {
        self.ui_state.get(key).map(String::as_str)
    }
}

pub enum SessionState {
    SignedOut(SignedOut),
    Active(Box<Active>),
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
    /// A new post gives me a desktop notification (`RootView` shows it).
    Notify(Box<mm_store::Notification>),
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
    /// The language model's state changed for a chat ([`Session::llm_status`]) or in all.
    SenseLlm(Option<mm_model::ChannelId>),
    /// Labels the language model proposes for a chat's catch-all, or why there are none.
    SenseSuggestions(
        mm_model::ChannelId,
        Result<Vec<mm_sense::llm::Suggestion>, String>,
    ),
    /// A chat's topic focus changed ([`Session::focus`]).
    FocusChanged(mm_model::ChannelId),
    Error(String),
}

/// The secure-storage key of the language model's API key (one for the app).
const LLM_KEY: &str = "sense-llm-key";
/// UI state: the endpoint the user allowed chat text to go to (`Endpoint::consent_id`).
const LLM_CONSENT: &str = "sense_llm_consent";
/// UI state: `sense_llm_excluded.<channel>` keeps a chat from the model.
const LLM_EXCLUDED: &str = "sense_llm_excluded.";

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
        excluded: ui_state
            .iter()
            .filter(|(key, value)| key.starts_with(LLM_EXCLUDED) && value.as_str() == "1")
            .map(|(key, _)| ChannelId::from(&key[LLM_EXCLUDED.len()..]))
            .collect(),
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
/// `target/`, from the repository's `models`). None when it has no model.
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
fn offline() -> bool {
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
    state: SessionState,
    accounts: Vec<StoredAccount>,
    /// Counts engines started, so events of a replaced engine are ignored.
    generation: u64,
    /// Each chat's topic focus (MatterLite-Sense.md §6), shared by the Outline, the timeline
    /// and MapWrap.
    focus: HashMap<ChannelId, crate::outline::TopicFocus>,
}

impl Session {
    pub fn new(servers_dir: PathBuf) -> Self {
        Self {
            auth: Auth::new(mm_api::default_user_agent()),
            servers_dir,
            state: SessionState::SignedOut(SignedOut::default()),
            accounts: Vec::new(),
            generation: 0,
            focus: HashMap::new(),
        }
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

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn active(&self) -> Option<&Active> {
        match &self.state {
            SessionState::Active(active) => Some(active),
            SessionState::SignedOut(_) => None,
        }
    }

    fn active_mut(&mut self) -> Option<&mut Active> {
        match &mut self.state {
            SessionState::Active(active) => Some(active),
            SessionState::SignedOut(_) => None,
        }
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

    /// Keeps a chat from the language model, or lets it go there again.
    pub fn exclude_from_llm(
        &mut self,
        channel: &ChannelId,
        excluded: bool,
        ctx: &mut ModelContext<Self>,
    ) {
        self.set_ui_state(
            &format!("{LLM_EXCLUDED}{channel}"),
            excluded.then(|| "1".to_owned()),
        );
        self.change_llm(
            |setup| {
                if excluded {
                    setup.excluded.insert(channel.clone());
                } else {
                    setup.excluded.remove(channel);
                }
            },
            ctx,
        );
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
            if active.ui_state.get(key) == value.as_ref() {
                return;
            }
            match &value {
                Some(value) => active.ui_state.insert(key.to_owned(), value.clone()),
                None => active.ui_state.remove(key),
            };
            active.engine.send(Command::SetUiState {
                key: key.to_owned(),
                value,
            });
        }
    }

    /// Saves the unsent text of a composer (empty: deletes it); the cache write is the
    /// engine's.
    pub fn set_draft(
        &mut self,
        channel: &ChannelId,
        root: &PostId,
        message: String,
        ctx: &mut ModelContext<Self>,
    ) {
        let Some(active) = self.active_mut() else {
            return;
        };
        let key = (channel.clone(), root.clone());
        if active
            .drafts
            .get(&key)
            .map_or(message.is_empty(), |old| *old == message)
        {
            return;
        }
        if message.is_empty() {
            active.drafts.remove(&key);
        } else {
            active.drafts.insert(key, message.clone());
        }
        active.engine.send(Command::SaveDraft {
            channel: channel.clone(),
            root: root.clone(),
            message,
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

    /// At launch: opens the most recently used account if its token is stored, otherwise
    /// shows the login with that account filled in.
    pub fn restore(&mut self, ctx: &mut ModelContext<Self>) {
        self.accounts = mm_cache::stored_accounts(&self.servers_dir);
        let Some(account) = self.accounts.first().cloned() else {
            return;
        };
        if !self.continue_account(&account, ctx) {
            self.state = SessionState::SignedOut(prefill(&account, None));
            ctx.emit(SessionEvent::StateChanged);
        }
    }

    /// Opens a stored account with its saved token. False when there is no token (or no
    /// server URL), so the user must log in.
    pub fn continue_account(
        &mut self,
        account: &StoredAccount,
        ctx: &mut ModelContext<Self>,
    ) -> bool {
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
        self.start(
            id,
            Login {
                server,
                user: response.user,
                token: response.token,
                access_token,
            },
            notices,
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
        match &mut self.state {
            SessionState::Active(active) => {
                if active.notices.is_empty() {
                    return;
                }
                active.notices.remove(0);
            }
            SessionState::SignedOut(signed_out) => {
                if signed_out.notice.take().is_none() {
                    return;
                }
            }
        }
        ctx.emit(SessionEvent::StatusChanged);
    }

    /// Deletes a stored account's local data and its saved token (login screen).
    pub fn delete_account(&mut self, dir: &Path, ctx: &mut ModelContext<Self>) {
        if self
            .active()
            .is_some_and(|active| self.servers_dir.join(&active.account_id) == dir)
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

    /// At quit: stops the engine, saving its state and flushing the cache.
    pub fn shutdown(&mut self) {
        if let SessionState::Active(active) = std::mem::replace(
            &mut self.state,
            SessionState::SignedOut(SignedOut::default()),
        ) {
            active.engine.shutdown();
        }
    }

    fn start(
        &mut self,
        account_id: String,
        login: Login,
        notices: Vec<String>,
        ctx: &mut ModelContext<Self>,
    ) {
        let Login {
            server,
            user,
            token,
            access_token,
        } = login;
        self.stop_engine();
        let mut config = EngineConfig::new(server.clone(), token, self.servers_dir.clone());
        config.offline = offline();
        config.access_token = access_token;
        // Settings aren't registered in every app (tests): the default then.
        let method = if ctx.has_singleton_model::<crate::settings::SenseSettings>() {
            *settings::Setting::value(&crate::settings::SenseSettings::as_ref(ctx).method)
        } else {
            crate::settings::SenseMethod::default()
        };
        config.sense_models = match method {
            crate::settings::SenseMethod::Embedding => {
                let dir = models_dir();
                if dir.is_none() {
                    log::info!("sense: no models folder (script/fetch-models); words only");
                }
                dir
            }
            crate::settings::SenseMethod::Words => None,
        };
        let account_dir = self.servers_dir.join(&account_id);
        let ui_state = mm_cache::ui_state(&account_dir);
        // Offline sends nothing anywhere, chat text to a model included.
        let llm = (!config.offline)
            .then(|| llm_setup(ctx, &ui_state))
            .flatten();
        config.sense_llm = llm.clone();
        let drafts = mm_cache::drafts(&account_dir)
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
        self.state = SessionState::Active(Box::new(Active {
            account_id,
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
            typing: TypingUsers::default(),
            typing_timer: false,
            ui_state,
            llm,
            llm_status: HashMap::new(),
        }));
        ctx.emit(SessionEvent::StateChanged);
    }

    /// Stops the running engine without waiting on the UI thread.
    fn stop_engine(&mut self) {
        if let SessionState::Active(active) = std::mem::replace(
            &mut self.state,
            SessionState::SignedOut(SignedOut::default()),
        ) {
            let engine = active.engine;
            let _ = std::thread::Builder::new()
                .name("engine shutdown".into())
                .spawn(move || engine.shutdown());
        }
    }

    /// Back to the login screen.
    fn end(&mut self, signed_out: SignedOut, ctx: &mut ModelContext<Self>) {
        self.stop_engine();
        self.accounts = mm_cache::stored_accounts(&self.servers_dir);
        self.state = SessionState::SignedOut(signed_out);
        ctx.emit(SessionEvent::StateChanged);
    }

    fn on_engine_event(&mut self, generation: u64, event: Event, ctx: &mut ModelContext<Self>) {
        if generation != self.generation {
            return;
        }
        let Some(active) = self.active_mut() else {
            return;
        };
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
                ctx.emit(SessionEvent::Notify(notification));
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
                self.end(signed_out, ctx);
            }
            Event::Error(message) => {
                log::warn!("engine: {message}");
                active.last_error = Some(message.clone());
                ctx.emit(SessionEvent::Error(message));
            }
            Event::Stopped => self.on_engine_gone(generation, ctx),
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
        let generation = self.generation;
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(TYPING_CHECK).await },
            move |me, _, ctx| {
                if generation != me.generation {
                    return;
                }
                let Some(active) = me.active_mut() else {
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

    /// The engine stopped without a logout (a fatal error).
    fn on_engine_gone(&mut self, generation: u64, ctx: &mut ModelContext<Self>) {
        if generation != self.generation {
            return;
        }
        let Some(active) = self.active() else {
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
        // A later engine must not be confused with this one.
        self.generation += 1;
        self.end(signed_out, ctx);
    }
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
