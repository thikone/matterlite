// SPDX-License-Identifier: AGPL-3.0-only

//! The Sense jobs (MatterLite-Sense.md §11.3): one thread analyses one chat at a time, the open
//! chat first, then the others by their last activity. A job copies the chat's messages out
//! of the store and releases the read lock before it computes. Results go to the shared
//! [`SharedSense`] map and the cache, and the UI hears of them as [`Event::SenseUpdated`].
//!
//! After a restart the stored results are shown at once; a chat whose messages changed
//! meanwhile is brought up to date from its stored result ([`ChatModel::restore`]) and from
//! then on updated in place ([`ChatModel::update`]).
//!
//! The user's corrections and label sets are the only user data among the results; besides
//! the cache they go to `sense.json` in the account's directory after each change, and a
//! cache that has none (a fresh one after the old one was moved aside) gets them back from it
//! (MatterLite-Sense.md §12). A changed label set relabels its chat: the segments stay.
//!
//! With the embedding model (MatterLite-Sense.md §8, §11.3), a chat's messages get their
//! vectors once, stored in the cache by the hash of their text. A chat with many messages
//! still to embed shows the no-model result meanwhile and is embedded in slices of
//! [`EMBED_SLICE`], so corrections, label sets and other chats aren't held up; its progress
//! goes out as [`Event::SenseProgress`]. When every message has its vector, the embedding
//! result replaces the no-model one. A model that fails to load or run leaves the worker
//! analysing without one.
//!
//! Each chat has a mode ([`ChatMode`], M9 step 2): off, words, embedding, or embedding with
//! the language model. A chat that is off is neither analysed nor shown; words never use the
//! embedding model.
//!
//! With a language model (MatterLite-Sense.md §10), once the user has allowed sending chat
//! text to its endpoint and for chats whose mode includes it: each chat's local result is
//! shown with the model's answers there are (titles and topic names, `llm::apply_names`),
//! and the questions still open are asked one at a time on a thread of their own
//! ([`crate::sense_llm`]), the open chat's first. Answers are cached by their question's
//! hash, in memory and in the cache. Three failures in a row pause the model until its
//! setup changes.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use async_channel::Sender as EventSender;
use mm_cache::{Op, Writer};
use mm_model::{ChannelId, PostId};
use mm_sense::embedding::{EmbedError, TextEmbedder, from_f16, text_hash, to_f16};
use mm_sense::llm::{self, Answer, Endpoint, Prompt};
use mm_sense::{
    ChatModel, ChatSense, Correction, CorrectionKind, Corrections, Label, LabelChoice, LabelSet,
    Level, LlmSegments, LlmTopics, Message, Params, Rows, Source, StoredChat,
};
use mm_store::Store;
use serde_json::{Value, json};

use crate::{Event, SharedStore};

/// Every chat's analysis, as the UI reads it.
pub type SharedSense = Arc<RwLock<HashMap<ChannelId, Arc<ChatSense>>>>;

/// A change to a chat's corrections ([`crate::Command::SenseCorrect`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SenseChange {
    Set(Correction),
    /// "Remove my correction".
    Remove {
        post: PostId,
        kind: CorrectionKind,
    },
}

/// Loads the embedding model, on the Sense thread when it is first needed.
pub type EmbedderLoader = Box<dyn FnOnce() -> Result<Box<dyn TextEmbedder>, EmbedError> + Send>;

/// Stored message vectors: by post, the hash of the text embedded and the half floats.
pub type StoredVectors = HashMap<PostId, (i64, Vec<u8>)>;

/// Which language-model tasks run (`sense.llm_tasks`, MatterLite-Sense.md §8).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LlmTasks {
    /// Segment titles and topic names.
    pub titles: bool,
    pub labels: bool,
    pub segments: bool,
}

/// The language model, as the user set it up ([`crate::Command::SenseLlm`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LlmSetup {
    pub endpoint: Endpoint,
    pub tasks: LlmTasks,
    /// The user allowed sending chat text to this endpoint (MatterLite-Sense.md §8,
    /// "Privacy"): nothing is sent before.
    pub consented: bool,
}

/// How Sense treats one chat (M9 step 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ChatMode {
    /// Not analysed.
    Off,
    /// No model: TF-IDF over the chat's words.
    Words,
    /// The bundled embedding model (words while it is missing).
    #[default]
    Embedding,
    /// The embedding model, and the language model once its endpoint is allowed.
    Llm,
}

impl ChatMode {
    pub const ALL: [ChatMode; 4] = [
        ChatMode::Off,
        ChatMode::Words,
        ChatMode::Embedding,
        ChatMode::Llm,
    ];

    /// How it is kept in the account's UI state.
    pub fn as_str(self) -> &'static str {
        match self {
            ChatMode::Off => "off",
            ChatMode::Words => "words",
            ChatMode::Embedding => "embedding",
            ChatMode::Llm => "embedding_llm",
        }
    }

    pub fn parse(text: &str) -> Option<ChatMode> {
        ChatMode::ALL.into_iter().find(|mode| mode.as_str() == text)
    }

    /// Uses the embedding model when it is there.
    pub fn embeds(self) -> bool {
        matches!(self, ChatMode::Embedding | ChatMode::Llm)
    }
}

/// Every chat's mode ([`crate::Command::SenseModes`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SenseModes {
    /// `sense.enabled`: off turns every chat off.
    pub enabled: bool,
    /// The mode of a chat not in `chats` (the session gives each chat one when it first sees
    /// it, so this covers only the moment before).
    pub default: ChatMode,
    pub chats: HashMap<ChannelId, ChatMode>,
}

impl Default for SenseModes {
    fn default() -> Self {
        SenseModes {
            enabled: true,
            default: ChatMode::default(),
            chats: HashMap::new(),
        }
    }
}

impl SenseModes {
    pub fn of(&self, channel: &ChannelId) -> ChatMode {
        if !self.enabled {
            return ChatMode::Off;
        }
        self.chats.get(channel).copied().unwrap_or(self.default)
    }
}

/// Failures in a row after which the model is paused until its setup changes.
const LLM_FAILURES: u32 = 3;

/// A chat with more messages than this to embed shows the no-model result meanwhile (at
/// about 3 ms a message, these take well under a second).
const EMBED_AT_ONCE: usize = 200;
/// How long one slice of embedding runs before the worker looks at its requests again.
const EMBED_SLICE: Duration = Duration::from_millis(1500);

/// How long changes to the open chat wait for more before it is analysed again.
const OPEN_DELAY: Duration = Duration::from_millis(400);
/// The same for other chats (eager sync fills them page by page).
const BACKGROUND_DELAY: Duration = Duration::from_secs(3);

pub(crate) enum Request {
    /// The stored results, corrections, label sets, message vectors and language-model
    /// answers, once the cache is open.
    Load {
        stored: HashMap<ChannelId, StoredChat>,
        corrections: HashMap<ChannelId, Corrections>,
        labels: HashMap<ChannelId, LabelSet>,
        vectors: StoredVectors,
        answers: HashMap<String, String>,
    },
    /// The language model's setup (none: off).
    Llm(Option<LlmSetup>),
    /// Every chat's mode.
    Modes(SenseModes),
    /// Asks for labels for a chat's catch-all segments.
    Suggest(ChannelId),
    /// A question's answer from the language-model thread.
    LlmAnswer {
        key: String,
        model: String,
        result: Result<Answer, String>,
    },
    /// Posts of these chats were added or changed.
    Changed(Vec<ChannelId>),
    /// Posts left the store; their chats are found by the results.
    Removed(Vec<PostId>),
    /// The chat on screen.
    Active(Option<ChannelId>),
    Reanalyse(ChannelId),
    Correct {
        channel: ChannelId,
        change: SenseChange,
    },
    /// A chat's new label set (none: removed).
    Labels {
        channel: ChannelId,
        labels: Option<LabelSet>,
    },
    Stop,
}

/// The worker thread.
pub(crate) struct SenseWorker {
    requests: Sender<Request>,
    thread: Option<JoinHandle<()>>,
}

impl SenseWorker {
    pub(crate) fn start(
        store: SharedStore,
        results: SharedSense,
        writer: Option<Writer>,
        events: EventSender<Event>,
        export: Option<PathBuf>,
        embedder: Option<EmbedderLoader>,
        modes: SenseModes,
    ) -> SenseWorker {
        let (requests, receiver) = mpsc::channel();
        let replies = requests.clone();
        let thread = std::thread::Builder::new()
            .name("sense".into())
            .spawn(move || {
                Worker {
                    replies,
                    modes,
                    llm: None,
                    llm_client: None,
                    answers: HashMap::new(),
                    locals: HashMap::new(),
                    asking: Vec::new(),
                    waiting: HashMap::new(),
                    in_flight: None,
                    paused: false,
                    failed: HashSet::new(),
                    failures: 0,
                    open: HashMap::new(),
                    suggesting: HashMap::new(),
                    store,
                    results,
                    writer,
                    events,
                    export,
                    params: Params::default(),
                    models: HashMap::new(),
                    stored: HashMap::new(),
                    corrections: HashMap::new(),
                    labels: HashMap::new(),
                    embedding: match embedder {
                        Some(load) => Embedding::Pending(load),
                        None => Embedding::Off,
                    },
                    vectors: HashMap::new(),
                    due: HashMap::new(),
                    full: HashSet::new(),
                    active: None,
                }
                .run(&receiver)
            })
            .map_err(|error| log::error!("sense thread: {error}"))
            .ok();
        SenseWorker { requests, thread }
    }

    pub(crate) fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    /// Stops after the job at hand; the worker's writer handle goes with it.
    pub(crate) fn stop(mut self) {
        let _ = self.requests.send(Request::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The embedding model's state.
enum Embedding {
    /// No model: off, missing, or it failed.
    Off,
    /// Loaded when first needed.
    Pending(EmbedderLoader),
    Ready(Box<dyn TextEmbedder>),
}

struct Worker {
    /// The worker's own requests: the language-model thread answers through them.
    replies: Sender<Request>,
    modes: SenseModes,
    llm: Option<LlmSetup>,
    llm_client: Option<crate::sense_llm::LlmClient>,
    /// Language-model answers by question key.
    answers: HashMap<String, serde_json::Value>,
    /// Each chat's result before the model's answers are put in (what the cache keeps).
    locals: HashMap<ChannelId, Arc<ChatSense>>,
    /// Questions to ask, in order, and the chats waiting for each.
    asking: Vec<(ChannelId, String, Prompt)>,
    waiting: HashMap<String, HashSet<ChannelId>>,
    in_flight: Option<String>,
    /// Paused after failures in a row, until the setup changes.
    paused: bool,
    /// Questions that got no answer this session, and the failures in a row.
    failed: HashSet<String>,
    failures: u32,
    /// Open questions per chat, as last announced.
    open: HashMap<ChannelId, usize>,
    /// Suggestion questions and the chat that asked.
    suggesting: HashMap<String, ChannelId>,
    store: SharedStore,
    results: SharedSense,
    writer: Option<Writer>,
    events: EventSender<Event>,
    /// `sense.json`: the corrections' copy outside the cache.
    export: Option<PathBuf>,
    params: Params,
    models: HashMap<ChannelId, ChatModel>,
    /// Stored results of chats without a model yet.
    stored: HashMap<ChannelId, StoredChat>,
    corrections: HashMap<ChannelId, Corrections>,
    labels: HashMap<ChannelId, LabelSet>,
    embedding: Embedding,
    /// Message vectors of the embedding model, as stored.
    vectors: StoredVectors,
    /// Chats to analyse, and from when.
    due: HashMap<ChannelId, Instant>,
    /// Chats to analyse from scratch.
    full: HashSet<ChannelId>,
    active: Option<ChannelId>,
}

impl Worker {
    fn run(mut self, requests: &Receiver<Request>) {
        loop {
            let next = self.due.values().min().copied();
            let request = match next {
                None => requests.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => requests.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            match request {
                Ok(Request::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(request) => {
                    self.on_request(request);
                    // Take everything queued before choosing what to analyse.
                    while let Ok(request) = requests.try_recv() {
                        if matches!(request, Request::Stop) {
                            return;
                        }
                        self.on_request(request);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Some(channel) = self.next_due() {
                self.due.remove(&channel);
                // A failing chat must not stop the others (the panic hook logs it).
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    self.analyse(&channel);
                }));
                if done.is_err() {
                    log::error!("sense of {channel} failed; it is left out until it changes");
                    self.models.remove(&channel);
                    self.stored.remove(&channel);
                }
            }
        }
    }

    fn on_request(&mut self, request: Request) {
        let now = Instant::now();
        match request {
            Request::Load {
                stored,
                corrections,
                labels,
                vectors,
                answers,
            } => {
                self.vectors = vectors;
                self.answers = answers
                    .into_iter()
                    .filter_map(|(key, json)| Some((key, serde_json::from_str(&json).ok()?)))
                    .collect();
                self.load(stored, corrections, labels);
            }
            Request::Llm(setup) => {
                if setup != self.llm {
                    log::info!(
                        "sense: language model {}",
                        match &setup {
                            Some(s) if s.consented => format!("{} allowed", s.endpoint.model_id()),
                            Some(s) => format!("{} set up, not allowed yet", s.endpoint.model_id()),
                            None => "off".to_owned(),
                        }
                    );
                    self.llm = setup;
                    self.asking.clear();
                    self.waiting.clear();
                    self.failed.clear();
                    self.failures = 0;
                    self.paused = false;
                    let channels: Vec<ChannelId> = self.locals.keys().cloned().collect();
                    for channel in channels {
                        self.show(&channel);
                    }
                    self.ask_next();
                }
            }
            Request::Modes(modes) => self.set_modes(modes),
            Request::LlmAnswer { key, model, result } => self.on_answer(key, model, result),
            Request::Suggest(channel) => self.suggest(channel),
            Request::Changed(channels) => {
                for channel in channels {
                    self.mark(channel, now);
                }
            }
            Request::Removed(posts) => {
                let channels: Vec<ChannelId> = {
                    let results = self.results.read().expect("sense lock");
                    results
                        .iter()
                        .filter(|(_, sense)| posts.iter().any(|p| sense.segment_of(p).is_some()))
                        .map(|(channel, _)| channel.clone())
                        .collect()
                };
                for channel in channels {
                    self.mark(channel, now);
                }
            }
            Request::Active(channel) => {
                self.active = channel;
                // The open chat's pending analysis comes forward.
                if let Some(channel) = &self.active
                    && let Some(at) = self.due.get_mut(channel)
                {
                    *at = (*at).min(now + OPEN_DELAY);
                }
            }
            Request::Reanalyse(channel) => {
                self.full.insert(channel.clone());
                self.due.insert(channel, now);
            }
            Request::Correct { channel, change } => {
                let corrections = self.corrections.entry(channel.clone()).or_default();
                let mut ops = Vec::new();
                match change {
                    SenseChange::Set(correction) => {
                        if let Some(replaced) = corrections.set(correction.clone()) {
                            ops.push(Op::DeleteSenseCorrection {
                                channel: channel.clone(),
                                post: correction.post().clone(),
                                kind: replaced,
                            });
                        }
                        ops.push(Op::PutSenseCorrection {
                            channel: channel.clone(),
                            correction,
                            created_at: crate::engine::now_ms(),
                        });
                    }
                    SenseChange::Remove { post, kind } => {
                        if corrections.remove(&post, kind) {
                            ops.push(Op::DeleteSenseCorrection {
                                channel: channel.clone(),
                                post,
                                kind,
                            });
                        }
                    }
                }
                self.write(ops);
                self.export();
                self.due.insert(channel, now);
            }
            Request::Labels { channel, labels } => {
                let labels = labels.filter(|set| !set.is_empty());
                match &labels {
                    Some(set) => self.labels.insert(channel.clone(), set.clone()),
                    None => self.labels.remove(&channel),
                };
                self.write(vec![Op::PutSenseLabels {
                    channel: channel.clone(),
                    labels,
                }]);
                self.export();
                self.due.insert(channel, now);
            }
            Request::Stop => {}
        }
    }

    fn mark(&mut self, channel: ChannelId, now: Instant) {
        if self.modes.of(&channel) == ChatMode::Off {
            return;
        }
        let delay = if self.active.as_ref() == Some(&channel) {
            OPEN_DELAY
        } else {
            BACKGROUND_DELAY
        };
        // A chat already waiting keeps its time, so a stream of changes can't hold it off.
        self.due.entry(channel).or_insert(now + delay);
    }

    /// The stored results are shown; chats that changed since, or never were analysed, are
    /// queued.
    fn load(
        &mut self,
        stored: HashMap<ChannelId, StoredChat>,
        mut corrections: HashMap<ChannelId, Corrections>,
        mut labels: HashMap<ChannelId, LabelSet>,
    ) {
        if corrections.values().all(Corrections::is_empty)
            && labels.is_empty()
            && let Some(path) = &self.export
            && let Some(saved) = read_export(path)
        {
            log::info!(
                "sense: corrections of {} chats and label sets of {} restored",
                saved.corrections.len(),
                saved.labels.len()
            );
            let created_at = crate::engine::now_ms();
            let mut ops: Vec<Op> = saved
                .corrections
                .iter()
                .flat_map(|(channel, list)| {
                    list.list()
                        .into_iter()
                        .map(move |correction| Op::PutSenseCorrection {
                            channel: channel.clone(),
                            correction,
                            created_at,
                        })
                })
                .collect();
            ops.extend(
                saved
                    .labels
                    .iter()
                    .map(|(channel, set)| Op::PutSenseLabels {
                        channel: channel.clone(),
                        labels: Some(set.clone()),
                    }),
            );
            self.write(ops);
            corrections = saved.corrections;
            labels = saved.labels;
        }
        self.corrections = corrections;
        self.labels = labels;
        let now = Instant::now();
        let chats = {
            let store = self.store.read().expect("store lock");
            all_messages(&store)
        };
        let mut shown = Vec::new();
        for (channel, messages) in chats {
            if self.modes.of(&channel) == ChatMode::Off {
                continue;
            }
            let level = self.level_of(&channel);
            match stored.get(&channel) {
                Some(chat) => {
                    let corrections = self.corrections.get(&channel).cloned().unwrap_or_default();
                    let labels = self.labels.get(&channel);
                    let sense = chat.snapshot(
                        &messages,
                        &corrections,
                        labels,
                        &self.params,
                        crate::engine::now_ms(),
                    );
                    let analysed: usize = chat.segments.iter().map(|s| s.messages).sum();
                    // A correction stored after the result (its analysis didn't finish)
                    // moved a boundary.
                    let same_bounds = sense
                        .segments
                        .iter()
                        .map(|s| &s.first_post)
                        .eq(chat.segments.iter().map(|s| &s.first_post));
                    let current = chat.params_version == Params::VERSION
                        && chat.analysed_to.as_ref() == messages.last().map(|m| &m.id)
                        && analysed == messages.len()
                        && same_bounds
                        && chat.labelled_by(labels)
                        && chat.level == level;
                    if !current {
                        self.due.insert(channel.clone(), now);
                    }
                    shown.push((channel, sense));
                }
                None => {
                    self.due.insert(channel, now);
                }
            }
        }
        self.stored = stored;
        for (channel, sense) in shown {
            self.locals.insert(channel.clone(), Arc::new(sense));
            self.show(&channel);
        }
        self.ask_next();
    }

    /// The open chat when it is due, else the most recently active due chat.
    fn next_due(&self) -> Option<ChannelId> {
        let now = Instant::now();
        if let Some(active) = &self.active
            && self.due.get(active).is_some_and(|&at| at <= now)
        {
            return Some(active.clone());
        }
        let store = self.store.read().expect("store lock");
        self.due
            .iter()
            .filter(|&(_, &at)| at <= now)
            .max_by_key(|&(channel, _)| store.channels.get(channel).map_or(0, |c| c.last_post_at))
            .map(|(channel, _)| channel.clone())
    }

    fn analyse(&mut self, channel: &ChannelId) {
        let mode = self.modes.of(channel);
        if mode == ChatMode::Off {
            return self.clear(channel);
        }
        let messages = {
            let store = self.store.read().expect("store lock");
            messages_of(&store, channel)
        };
        if messages.is_empty() {
            return;
        }
        if !mode.embeds() || !self.embedding_ready() {
            return self.analyse_with(channel, messages, Source::Words);
        }
        let missing: Vec<usize> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| {
                self.vectors
                    .get(&m.id)
                    .is_none_or(|(hash, _)| *hash != text_hash(&m.text))
            })
            .map(|(i, _)| i)
            .collect();
        let sliced = missing.len() > EMBED_AT_ONCE;
        if sliced
            && self
                .models
                .get(channel)
                .is_none_or(|model| model.level() != Level::Embedding)
        {
            // The no-model result meanwhile (MatterLite-Sense.md §11.3).
            self.analyse_with(channel, messages.clone(), Source::Words);
        }
        let started = Instant::now();
        let mut written = Vec::new();
        for &i in &missing {
            if sliced && started.elapsed() >= EMBED_SLICE {
                break;
            }
            let message = &messages[i];
            let Some(vector) = self.embed(&message.text) else {
                return self.analyse_with(channel, messages, Source::Words);
            };
            let entry = (text_hash(&message.text), to_f16(&vector));
            written.push((message.id.clone(), entry.0, entry.1.clone()));
            self.vectors.insert(message.id.clone(), entry);
        }
        let embedded = written.len();
        if let Embedding::Ready(embedder) = &self.embedding
            && !written.is_empty()
        {
            let model = embedder.model_id().to_owned();
            self.write(vec![Op::PutSenseVectors {
                model,
                vectors: written,
            }]);
        }
        let total = messages.len();
        if sliced {
            let done = total - missing.len() + embedded;
            log::debug!(
                "sense of {channel}: embedded {embedded} messages in {:?}, {done} of {total}",
                started.elapsed()
            );
            let _ = self.events.try_send(Event::SenseProgress {
                channel: channel.clone(),
                done,
                total,
            });
            if embedded < missing.len() {
                self.due.insert(channel.clone(), Instant::now());
                return;
            }
        }
        let rows: Vec<Vec<f32>> = messages
            .iter()
            .map(|m| from_f16(&self.vectors[&m.id].1))
            .collect();
        self.analyse_with(channel, messages, Source::Embedded(Rows::from_rows(&rows)));
    }

    /// The level a chat's result should have: embedding where its mode uses the model and
    /// the model hasn't failed (it loads when first needed).
    fn level_of(&self, channel: &ChannelId) -> Level {
        if self.modes.of(channel).embeds() && !matches!(self.embedding, Embedding::Off) {
            Level::Embedding
        } else {
            Level::Words
        }
    }

    /// Whether `channel`'s text may go to the language model now.
    fn llm_allowed(&self, channel: &ChannelId) -> bool {
        !self.paused
            && self.llm.as_ref().is_some_and(|setup| setup.consented)
            && self.modes.of(channel) == ChatMode::Llm
    }

    /// New modes: chats turned off are taken away, the others analysed again where their
    /// level changed, and shown again where the language model's say changed.
    fn set_modes(&mut self, modes: SenseModes) {
        if modes == self.modes {
            return;
        }
        let old = std::mem::replace(&mut self.modes, modes);
        let channels: Vec<ChannelId> = {
            let store = self.store.read().expect("store lock");
            store.channels.keys().cloned().collect()
        };
        let now = Instant::now();
        let mut llm_changed = false;
        for channel in channels {
            let (before, after) = (old.of(&channel), self.modes.of(&channel));
            if before == after {
                continue;
            }
            log::info!(
                "sense of {channel}: {} instead of {}",
                after.as_str(),
                before.as_str()
            );
            llm_changed |= (before == ChatMode::Llm) != (after == ChatMode::Llm);
            if after == ChatMode::Off {
                self.clear(&channel);
            } else if before == ChatMode::Off || before.embeds() != after.embeds() {
                self.due.insert(channel, now);
            }
        }
        if llm_changed {
            // As for a new setup: the questions are gathered again from the chats allowed.
            self.asking.clear();
            self.waiting.clear();
            let channels: Vec<ChannelId> = self.locals.keys().cloned().collect();
            for channel in channels {
                self.show(&channel);
            }
            self.ask_next();
        }
    }

    /// Takes a chat's analysis away (its mode is off); the cache keeps the stored result.
    fn clear(&mut self, channel: &ChannelId) {
        self.due.remove(channel);
        self.models.remove(channel);
        self.stored.remove(channel);
        self.full.remove(channel);
        self.locals.remove(channel);
        for waiting in self.waiting.values_mut() {
            waiting.remove(channel);
        }
        if self.open.remove(channel).is_some_and(|open| open > 0) {
            let _ = self.events.try_send(Event::SenseLlm {
                channel: channel.clone(),
                open: 0,
                error: None,
            });
        }
        let removed = self
            .results
            .write()
            .expect("sense lock")
            .remove(channel)
            .is_some();
        if removed {
            let _ = self.events.try_send(Event::SenseUpdated {
                channel: channel.clone(),
            });
        }
    }

    /// Whether the embedding model is there, loading it the first time.
    fn embedding_ready(&mut self) -> bool {
        if matches!(self.embedding, Embedding::Pending(_)) {
            let Embedding::Pending(load) = std::mem::replace(&mut self.embedding, Embedding::Off)
            else {
                unreachable!("checked above");
            };
            let started = Instant::now();
            match load() {
                Ok(embedder) => {
                    log::info!(
                        "sense: embedding model {} loaded in {:?}",
                        embedder.model_id(),
                        started.elapsed()
                    );
                    self.embedding = Embedding::Ready(embedder);
                }
                Err(error) => log::warn!("sense: no embedding model ({error}); words only"),
            }
        }
        matches!(self.embedding, Embedding::Ready(_))
    }

    /// The vector of `text`; a model that fails is switched off.
    fn embed(&mut self, text: &str) -> Option<Vec<f32>> {
        let Embedding::Ready(embedder) = &mut self.embedding else {
            return None;
        };
        match embedder.embed(text) {
            Ok(vector) => Some(vector),
            Err(error) => {
                log::error!("sense: embedding failed ({error}); words only from now on");
                self.embedding = Embedding::Off;
                None
            }
        }
    }

    /// The analysis of `messages` (the chat's, in order) with the vectors of `source`, shown
    /// and stored when it differs from the shown one.
    fn analyse_with(&mut self, channel: &ChannelId, messages: Vec<Message>, source: Source) {
        let started = Instant::now();
        let corrections = self.corrections.get(channel).cloned().unwrap_or_default();
        let now = crate::engine::now_ms();
        let full = self.full.remove(channel);
        let previous = self
            .results
            .read()
            .expect("sense lock")
            .get(channel)
            .cloned();
        let labels = self.labels.get(channel);
        let level = source.level();
        let sense = match self.models.get_mut(channel) {
            Some(model) if !full && model.level() == level => {
                // A changed label set relabels: the segments stay.
                if model.labels() != labels {
                    model.relabel(labels.cloned(), &corrections, now);
                }
                model.update_with(messages, source, &corrections, now)
            }
            _ => {
                let (model, sense) = match self.stored.remove(channel) {
                    Some(stored) if !full => ChatModel::restore_with(
                        &stored,
                        messages,
                        source,
                        &corrections,
                        labels,
                        &self.params,
                        now,
                    ),
                    _ => ChatModel::analyse_with(
                        messages,
                        source,
                        &corrections,
                        labels,
                        &self.params,
                        now,
                        previous.as_deref(),
                    ),
                };
                self.models.insert(channel.clone(), model);
                sense
            }
        };
        log::debug!(
            "sense of {channel} ({}): {} segments in {:?}",
            level.as_str(),
            sense.segments.len(),
            started.elapsed()
        );
        let _ = previous;
        if self.locals.get(channel).map(|local| local.as_ref()) != Some(&sense) {
            if let Some(model) = self.models.get(channel) {
                let stored = model.stored(&sense, now);
                self.write(vec![Op::PutSense {
                    channel: channel.clone(),
                    chat: Box::new(stored),
                }]);
            }
            self.locals.insert(channel.clone(), Arc::new(sense));
        }
        self.show(channel);
        self.ask_next();
    }

    /// Shows `channel`'s local result with the language model's answers put in, when that
    /// differs from what is shown; the questions still open join the queue.
    fn show(&mut self, channel: &ChannelId) {
        if !self.locals.contains_key(channel) {
            return;
        }
        let setup = self.llm.clone().filter(|_| self.llm_allowed(channel));
        let messages: Vec<Message> = match self.models.get(channel) {
            Some(model) => model.messages().to_vec(),
            None => {
                let store = self.store.read().expect("store lock");
                messages_of(&store, channel)
            }
        };
        let mut open: Vec<Prompt> = Vec::new();
        // The model's segmentation first: the labels and names are of its segments.
        let mut segments_open = false;
        let mut grouped = false;
        match setup.as_ref().filter(|s| s.tasks.segments) {
            Some(setup) if self.models.contains_key(channel) => {
                let answers = &self.answers;
                let (seg, prompts) = llm::segmentation(
                    &messages,
                    &setup.endpoint,
                    &|key| answers.get(key).cloned(),
                    crate::engine::now_ms(),
                );
                segments_open = !prompts.is_empty();
                grouped = seg.grouping.is_some();
                open.extend(prompts);
                self.set_llm_segments(channel, llm_segments_of(&seg, &messages));
            }
            // A chat shown from the cache gets a model to take it.
            Some(_) => {
                self.due.entry(channel.clone()).or_insert_with(Instant::now);
            }
            None => self.set_llm_segments(channel, None),
        }
        // Then the model's labels: they change the topics, which the names are made of.
        let labelling = setup
            .as_ref()
            .filter(|s| s.tasks.labels && !segments_open)
            .and_then(|s| Some((s, self.labels.get(channel)?.clone())));
        let mut labels_open = false;
        match (labelling, self.models.contains_key(channel)) {
            (Some((setup, set)), true) => {
                let local = self.locals[channel].clone();
                let mut chosen: HashMap<PostId, usize> = HashMap::new();
                if messages.len() == local.posts.len() {
                    for prompt in llm::label_prompts(&local, &messages, &set, &setup.endpoint) {
                        match self.answers.get(&prompt.key(&setup.endpoint)) {
                            Some(answer) => {
                                for (k, label) in
                                    llm::read_labels(answer, &set, local.segments.len())
                                {
                                    chosen.insert(local.segments[k].first_post.clone(), label);
                                }
                            }
                            None => {
                                labels_open = true;
                                open.push(prompt);
                            }
                        }
                    }
                }
                self.set_llm_labels(channel, chosen);
            }
            // A chat shown from the cache gets a model to take the labels.
            (Some(_), false) => {
                self.due.entry(channel.clone()).or_insert_with(Instant::now);
            }
            (None, _) => self.set_llm_labels(channel, HashMap::new()),
        }
        let Some(local) = self.locals.get(channel).cloned() else {
            return;
        };
        let mut sense = local.as_ref().clone();
        if let Some(setup) = setup.as_ref().filter(|s| s.tasks.titles)
            && messages.len() == sense.posts.len()
        {
            let answers = &self.answers;
            // Topics the model grouped keep its names.
            let name_topics = !(grouped && sense.labels.is_none());
            let names = llm::apply_names(
                &mut sense,
                &messages,
                &setup.endpoint,
                &|key| answers.get(key).cloned(),
                name_topics,
            );
            // Names wait for the segmentation (its segments replace these), and topic
            // names for the labels.
            if !segments_open {
                open.extend(
                    names
                        .into_iter()
                        .filter(|p| !labels_open || p.task == llm::Task::Title),
                );
            }
        }
        let mut count = 0;
        if let Some(setup) = &setup {
            for prompt in open {
                let key = prompt.key(&setup.endpoint);
                if self.failed.contains(&key) {
                    continue;
                }
                count += 1;
                self.queue(channel, key, prompt, false);
            }
        }
        if self.open.get(channel).copied().unwrap_or(0) != count {
            self.open.insert(channel.clone(), count);
            let _ = self.events.try_send(Event::SenseLlm {
                channel: channel.clone(),
                open: count,
                error: None,
            });
        }
        let shown = self
            .results
            .read()
            .expect("sense lock")
            .get(channel)
            .cloned();
        if shown.as_deref() == Some(&sense) {
            return;
        }
        self.results
            .write()
            .expect("sense lock")
            .insert(channel.clone(), Arc::new(sense));
        let _ = self.events.try_send(Event::SenseUpdated {
            channel: channel.clone(),
        });
    }

    /// A question `channel` waits for, asked once however many chats wait for it; `first`
    /// puts it at the front.
    fn queue(&mut self, channel: &ChannelId, key: String, prompt: Prompt, first: bool) {
        let waiting = self.waiting.entry(key.clone()).or_default();
        if waiting.is_empty() && self.in_flight.as_ref() != Some(&key) {
            let entry = (channel.clone(), key, prompt);
            if first {
                self.asking.insert(0, entry);
            } else {
                self.asking.push(entry);
            }
        }
        waiting.insert(channel.clone());
    }

    /// The model's segmentation into the chat's model; a changed result is stored and
    /// becomes the local one.
    fn set_llm_segments(&mut self, channel: &ChannelId, segments: Option<LlmSegments>) {
        let corrections = self.corrections.get(channel).cloned().unwrap_or_default();
        let now = crate::engine::now_ms();
        let Some(model) = self.models.get_mut(channel) else {
            return;
        };
        if let Some(sense) = model.set_llm_segments(segments, &corrections, now) {
            let stored = model.stored(&sense, now);
            self.write(vec![Op::PutSense {
                channel: channel.clone(),
                chat: Box::new(stored),
            }]);
            self.locals.insert(channel.clone(), Arc::new(sense));
        }
    }

    /// The model's labels into the chat's model; a changed result is stored and becomes the
    /// local one.
    fn set_llm_labels(&mut self, channel: &ChannelId, labels: HashMap<PostId, usize>) {
        let corrections = self.corrections.get(channel).cloned().unwrap_or_default();
        let now = crate::engine::now_ms();
        let Some(model) = self.models.get_mut(channel) else {
            return;
        };
        if let Some(sense) = model.set_llm_labels(labels, &corrections, now) {
            let stored = model.stored(&sense, now);
            self.write(vec![Op::PutSense {
                channel: channel.clone(),
                chat: Box::new(stored),
            }]);
            self.locals.insert(channel.clone(), Arc::new(sense));
        }
    }

    /// Asks for labels for the catch-all's segments ("Suggest labels"); the answer goes out
    /// as [`Event::SenseSuggestions`], at once when it is cached.
    fn suggest(&mut self, channel: ChannelId) {
        let reply = |me: &Self, result: Result<Vec<llm::Suggestion>, String>| {
            let _ = me.events.try_send(Event::SenseSuggestions {
                channel: channel.clone(),
                result,
            });
        };
        let Some(setup) = self.llm.clone().filter(|_| self.llm_allowed(&channel)) else {
            return reply(
                self,
                Err("the language model isn't allowed here".to_owned()),
            );
        };
        let (Some(local), Some(set)) = (self.locals.get(&channel), self.labels.get(&channel))
        else {
            return reply(self, Err("the chat has no label set".to_owned()));
        };
        let messages: Vec<Message> = match self.models.get(&channel) {
            Some(model) => model.messages().to_vec(),
            None => {
                let store = self.store.read().expect("store lock");
                messages_of(&store, &channel)
            }
        };
        let Some(prompt) = (messages.len() == local.posts.len())
            .then(|| llm::suggest_prompt(local, &messages, set))
            .flatten()
        else {
            return reply(self, Ok(Vec::new()));
        };
        let key = prompt.key(&setup.endpoint);
        if let Some(answer) = self.answers.get(&key) {
            let suggestions = llm::read_suggestions(answer, set);
            return reply(self, Ok(suggestions));
        }
        self.failed.remove(&key);
        self.suggesting.insert(key.clone(), channel.clone());
        self.queue(&channel, key, prompt, true);
        self.ask_next();
    }

    /// Sends the next question, the open chat's first, unless one is out.
    fn ask_next(&mut self) {
        if self.in_flight.is_some() {
            return;
        }
        let Some(setup) = self.llm.clone().filter(|_| !self.paused) else {
            return;
        };
        // Questions of chats that no longer want them (their segments changed) are dropped.
        self.asking
            .retain(|(_, key, _)| self.waiting.get(key).is_some_and(|w| !w.is_empty()));
        let next = self
            .asking
            .iter()
            .position(|(channel, _, _)| Some(channel) == self.active.as_ref())
            .or((!self.asking.is_empty()).then_some(0));
        let Some(next) = next else {
            return;
        };
        let (_, key, prompt) = self.asking.remove(next);
        let replies = self.replies.clone();
        let client = self
            .llm_client
            .get_or_insert_with(|| crate::sense_llm::LlmClient::start(replies));
        if client.send(crate::sense_llm::LlmJob {
            key: key.clone(),
            endpoint: setup.endpoint,
            prompt,
        }) {
            self.in_flight = Some(key);
        }
    }

    /// A question's answer: kept, written to the cache, and shown in the chats waiting for
    /// it; failures in a row pause the model.
    fn on_answer(&mut self, key: String, model: String, result: Result<Answer, String>) {
        if self.in_flight.as_ref() == Some(&key) {
            self.in_flight = None;
        }
        let channels = self.waiting.remove(&key).unwrap_or_default();
        if let Some(channel) = self.suggesting.remove(&key) {
            let result = match (&result, self.labels.get(&channel)) {
                (Ok(answer), Some(set)) => Ok(llm::read_suggestions(&answer.data, set)),
                (Ok(_), None) => Ok(Vec::new()),
                (Err(error), _) => Err(error.clone()),
            };
            let _ = self
                .events
                .try_send(Event::SenseSuggestions { channel, result });
        }
        match result {
            Ok(answer) => {
                self.failures = 0;
                self.write(vec![Op::PutSenseLlm {
                    key: key.clone(),
                    model,
                    created_at: crate::engine::now_ms(),
                    tokens_in: answer.tokens_in,
                    tokens_out: answer.tokens_out,
                    json: answer.data.to_string(),
                }]);
                self.answers.insert(key, answer.data);
            }
            Err(error) => {
                self.failed.insert(key);
                self.failures += 1;
                if self.failures >= LLM_FAILURES {
                    log::warn!("sense: the language model is paused after {LLM_FAILURES} failures");
                    self.asking.clear();
                    self.waiting.clear();
                    let channels: Vec<ChannelId> = self.open.keys().cloned().collect();
                    for channel in channels {
                        self.open.insert(channel.clone(), 0);
                        let _ = self.events.try_send(Event::SenseLlm {
                            channel,
                            open: 0,
                            error: Some(error.clone()),
                        });
                    }
                    self.paused = true;
                    return;
                }
            }
        }
        for channel in channels {
            self.show(&channel);
        }
        self.ask_next();
    }

    /// All chats' corrections and label sets to `sense.json` (written aside, then moved in
    /// place).
    fn export(&self) {
        let Some(path) = &self.export else { return };
        let text = export_text(&self.corrections, &self.labels);
        let temp = path.with_extension("json.tmp");
        let result = std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path));
        if let Err(error) = result {
            log::error!("sense: writing {}: {error}", path.display());
        }
    }

    fn write(&self, ops: Vec<Op>) {
        if let Some(writer) = &self.writer
            && let Err(error) = writer.send(ops)
        {
            log::error!("cache: {error}");
        }
    }
}

/// What `sense.json` keeps: the user's corrections and label sets.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Saved {
    pub corrections: HashMap<ChannelId, Corrections>,
    pub labels: HashMap<ChannelId, LabelSet>,
}

impl Saved {
    fn is_empty(&self) -> bool {
        self.corrections.is_empty() && self.labels.is_empty()
    }
}

/// A language model's segmentation of `messages` by post; none until a window is answered.
fn llm_segments_of(seg: &llm::Segmentation, messages: &[Message]) -> Option<LlmSegments> {
    if seg.covered == 0 || seg.covered > messages.len() {
        return None;
    }
    let ids: Vec<PostId> = seg
        .starts
        .iter()
        .filter_map(|&i| messages.get(i).map(|m| m.id.clone()))
        .collect();
    Some(LlmSegments {
        covered_to: Some(messages[seg.covered - 1].id.clone()),
        starts: ids.iter().cloned().collect(),
        titles: ids
            .iter()
            .cloned()
            .zip(seg.titles.iter().cloned())
            .collect(),
        topics: seg.grouping.as_ref().map(|g| LlmTopics {
            of: ids
                .iter()
                .enumerate()
                .map(|(k, id)| (id.clone(), (g.broad[k], g.specific[k])))
                .collect(),
            broad_names: g.broad_names.clone(),
            specific_names: g.specific_names.clone(),
        }),
    })
}

/// The corrections and label sets as `sense.json` keeps them: chats by id, each a list of
/// `{"post", "kind", …}`, and of `{"name", "description", "catch_all"}`.
pub(crate) fn export_text(
    corrections: &HashMap<ChannelId, Corrections>,
    labels: &HashMap<ChannelId, LabelSet>,
) -> String {
    let chats: BTreeMap<String, Vec<Value>> = corrections
        .iter()
        .filter(|(_, c)| !c.is_empty())
        .map(|(channel, c)| {
            let list = c
                .list()
                .into_iter()
                .map(|correction| {
                    let mut entry = json!({
                        "post": correction.post().as_str(),
                        "kind": correction.kind().as_str(),
                    });
                    match &correction {
                        Correction::Label(_, choice) => {
                            entry["label"] = json!(choice.label);
                            entry["topic"] = json!(choice.topic);
                        }
                        Correction::Title(_, title) => entry["title"] = json!(title),
                        Correction::Start(_) | Correction::Join(_) => {}
                    }
                    entry
                })
                .collect();
            (channel.to_string(), list)
        })
        .collect();
    let sets: BTreeMap<String, Vec<Value>> = labels
        .iter()
        .filter(|(_, set)| !set.is_empty())
        .map(|(channel, set)| {
            let list = set
                .labels
                .iter()
                .map(|l| {
                    json!({
                        "name": l.name,
                        "description": l.description,
                        "catch_all": l.catch_all,
                    })
                })
                .collect();
            (channel.to_string(), list)
        })
        .collect();
    let value = json!({ "version": 1, "corrections": chats, "labels": sets });
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// The corrections and label sets in `sense.json` text; entries it doesn't understand are
/// skipped.
pub(crate) fn parse_export(text: &str) -> Option<Saved> {
    let value: Value = serde_json::from_str(text).ok()?;
    let chats = value.get("corrections")?.as_object()?;
    let mut labels = HashMap::new();
    for (channel, list) in value
        .get("labels")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let set = LabelSet {
            labels: list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|entry| {
                    Some(Label {
                        name: entry.get("name")?.as_str()?.to_owned(),
                        description: entry
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        catch_all: entry
                            .get("catch_all")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    })
                })
                .collect(),
        };
        if !set.is_empty() {
            labels.insert(ChannelId::from(channel.as_str()), set);
        }
    }
    let mut out = HashMap::new();
    for (channel, list) in chats {
        let mut corrections = Corrections::default();
        for entry in list.as_array().into_iter().flatten() {
            let text = |key: &str| entry.get(key).and_then(Value::as_str);
            let (Some(post), Some(kind)) =
                (text("post"), text("kind").and_then(CorrectionKind::parse))
            else {
                continue;
            };
            let post = PostId::from(post);
            let correction = match kind {
                CorrectionKind::Start => Correction::Start(post),
                CorrectionKind::Join => Correction::Join(post),
                CorrectionKind::Label => Correction::Label(
                    post,
                    LabelChoice {
                        label: text("label").unwrap_or_default().to_owned(),
                        topic: text("topic").map(str::to_owned),
                    },
                ),
                CorrectionKind::Title => match text("title") {
                    Some(title) => Correction::Title(post, title.to_owned()),
                    None => continue,
                },
            };
            corrections.set(correction);
        }
        if !corrections.is_empty() {
            out.insert(ChannelId::from(channel.as_str()), corrections);
        }
    }
    Some(Saved {
        corrections: out,
        labels,
    })
}

fn read_export(path: &Path) -> Option<Saved> {
    let text = std::fs::read_to_string(path).ok()?;
    let saved = parse_export(&text);
    if saved.is_none() {
        log::warn!("sense: {} isn't readable", path.display());
    }
    saved.filter(|saved| !saved.is_empty())
}

/// The name Sense keeps out of titles: full name and username.
fn user_name(store: &Store, post: &mm_model::Post) -> String {
    match store.users.get(&post.user_id) {
        Some(user) => format!("{} {}", mm_store::full_name(user), user.username),
        None => post.user_id.to_string(),
    }
}

/// A chat's messages in chat order (MatterLite-Sense.md §9.1).
pub(crate) fn messages_of(store: &Store, channel: &ChannelId) -> Vec<Message> {
    let mut posts: Vec<_> = store
        .posts
        .values()
        .filter(|post| &post.channel_id == channel)
        .collect();
    posts.sort_by(|a, b| (a.create_at, &a.id).cmp(&(b.create_at, &b.id)));
    posts
        .into_iter()
        .filter_map(|post| Message::of(post, &user_name(store, post)))
        .collect()
}

/// Every chat's messages, in one pass over the store.
fn all_messages(store: &Store) -> HashMap<ChannelId, Vec<Message>> {
    let mut chats: HashMap<ChannelId, Vec<_>> = HashMap::new();
    for post in store.posts.values() {
        chats.entry(post.channel_id.clone()).or_default().push(post);
    }
    chats
        .into_iter()
        .map(|(channel, mut posts)| {
            posts.sort_by(|a, b| (a.create_at, &a.id).cmp(&(b.create_at, &b.id)));
            let messages: Vec<Message> = posts
                .into_iter()
                .filter_map(|post| Message::of(post, &user_name(store, post)))
                .collect();
            (channel, messages)
        })
        .filter(|(_, messages)| !messages.is_empty())
        .collect()
}

#[cfg(test)]
#[path = "sense_tests.rs"]
mod tests;
