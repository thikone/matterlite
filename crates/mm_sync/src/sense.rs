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

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use async_channel::Sender as EventSender;
use mm_cache::{Op, Writer};
use mm_model::{ChannelId, PostId};
use mm_sense::{
    ChatModel, ChatSense, Correction, CorrectionKind, Corrections, Label, LabelChoice, LabelSet,
    Message, Params, StoredChat,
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

/// How long changes to the open chat wait for more before it is analysed again.
const OPEN_DELAY: Duration = Duration::from_millis(400);
/// The same for other chats (eager sync fills them page by page).
const BACKGROUND_DELAY: Duration = Duration::from_secs(3);

pub(crate) enum Request {
    /// The stored results, corrections and label sets, once the cache is open.
    Load {
        stored: HashMap<ChannelId, StoredChat>,
        corrections: HashMap<ChannelId, Corrections>,
        labels: HashMap<ChannelId, LabelSet>,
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
    ) -> SenseWorker {
        let (requests, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("sense".into())
            .spawn(move || {
                Worker {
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

struct Worker {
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
            } => self.load(stored, corrections, labels),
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
                        && chat.labelled_by(labels);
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
        let mut results = self.results.write().expect("sense lock");
        for (channel, sense) in shown {
            results.insert(channel.clone(), Arc::new(sense));
            let _ = self.events.try_send(Event::SenseUpdated { channel });
        }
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
        let messages = {
            let store = self.store.read().expect("store lock");
            messages_of(&store, channel)
        };
        if messages.is_empty() {
            return;
        }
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
        let sense = match self.models.get_mut(channel) {
            Some(model) if !full => {
                // A changed label set relabels: the segments stay.
                if model.labels() != labels {
                    model.relabel(labels.cloned(), &corrections, now);
                }
                model.update(messages, &corrections, now)
            }
            _ => {
                let (model, sense) = match self.stored.remove(channel) {
                    Some(stored) if !full => ChatModel::restore_labelled(
                        &stored,
                        messages,
                        &corrections,
                        labels,
                        &self.params,
                        now,
                    ),
                    _ => ChatModel::analyse_labelled(
                        messages,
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
            "sense of {channel}: {} segments in {:?}",
            sense.segments.len(),
            started.elapsed()
        );
        if previous.as_deref() == Some(&sense) {
            return;
        }
        if let Some(model) = self.models.get(channel) {
            let stored = model.stored(&sense, now);
            self.write(vec![Op::PutSense {
                channel: channel.clone(),
                chat: Box::new(stored),
            }]);
        }
        self.results
            .write()
            .expect("sense lock")
            .insert(channel.clone(), Arc::new(sense));
        let _ = self.events.try_send(Event::SenseUpdated {
            channel: channel.clone(),
        });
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
