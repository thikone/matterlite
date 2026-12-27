// SPDX-License-Identifier: AGPL-3.0-only

//! Drafts synced with the server (M9 step 10a), as the webapp syncs them
//! (`actions/views/drafts.ts`, `handleUpsertDraftEvent`): when the server allows it
//! (`AllowSyncedDrafts`) and the account's `advanced_settings/sync_drafts` isn't off.
//!
//! The cache keeps every draft with `dirty` (changed here, not on the server yet). A save is
//! sent at once when online; what couldn't be sent goes at the next sync. At each start, full
//! sync and reconnection the server's drafts are compared with these ([`reconcile`]): the newer
//! of two changed drafts wins, as in the webapp. The server's events about drafts saved or
//! deleted in another app apply here unless this one is newer and not sent yet.
//!
//! A draft with files only isn't kept by the server (an empty message deletes it there), so it
//! stays here.

use std::collections::HashMap;

use mm_cache::Op;
use mm_model::{ChannelId, Draft, FileInfo, PostId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Engine, Internal, now_ms};
use crate::Event;

pub(crate) type Key = (ChannelId, PostId);

/// The server draft's fields besides the text, kept so they go back with it: another app's
/// files, its type, props and priority.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Extra {
    pub create_at: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub props: Map<String, Value>,
    pub priority: Option<Value>,
    pub files: Vec<FileInfo>,
}

impl Extra {
    pub fn parse(text: &str) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        serde_json::from_str(text).unwrap_or_else(|error| {
            log::warn!("draft fields: {error}");
            Self::default()
        })
    }

    fn to_json(&self) -> String {
        if *self == Self::default() {
            String::new()
        } else {
            serde_json::to_string(self).unwrap_or_default()
        }
    }
}

/// A draft as kept here.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Local {
    pub message: String,
    pub updated_at: i64,
    /// Changed here and not on the server yet.
    pub dirty: bool,
    pub extra: Extra,
}

impl Local {
    /// Nothing left: with `dirty`, a deletion to send.
    pub fn is_empty(&self) -> bool {
        self.message.is_empty() && self.extra.files.is_empty()
    }

    fn from_server(draft: &Draft) -> Self {
        Self {
            message: draft.message.clone(),
            updated_at: draft.update_at,
            dirty: false,
            extra: Extra {
                create_at: draft.create_at,
                kind: draft.kind.clone(),
                props: draft.props.clone(),
                priority: draft.priority.clone(),
                files: draft
                    .metadata
                    .as_ref()
                    .map(|metadata| metadata.files.clone())
                    .unwrap_or_default(),
            },
        }
    }

    /// The same text and files as the server's.
    fn matches(&self, draft: &Draft) -> bool {
        let files: Vec<_> = self.extra.files.iter().map(|file| &file.id).collect();
        self.message == draft.message && files == draft.file_ids.iter().collect::<Vec<_>>()
    }

    /// The draft to send to the server.
    fn to_server(&self, key: &Key) -> Draft {
        Draft {
            create_at: if self.extra.create_at > 0 {
                self.extra.create_at
            } else {
                self.updated_at
            },
            update_at: self.updated_at,
            channel_id: key.0.clone(),
            root_id: key.1.clone(),
            message: self.message.clone(),
            kind: self.extra.kind.clone(),
            props: self.extra.props.clone(),
            file_ids: self
                .extra
                .files
                .iter()
                .map(|file| file.id.clone())
                .collect(),
            priority: self.extra.priority.clone(),
            ..Draft::default()
        }
    }
}

/// The drafts in the cache, by chat and thread.
pub(crate) fn load(drafts: Vec<mm_cache::Draft>) -> HashMap<Key, Local> {
    drafts
        .into_iter()
        .map(|draft| {
            (
                (draft.channel, draft.root),
                Local {
                    // Whitespace alone is no draft (an older version kept some).
                    message: if draft.message.trim().is_empty() {
                        String::new()
                    } else {
                        draft.message
                    },
                    updated_at: draft.updated_at,
                    dirty: draft.dirty,
                    extra: Extra::parse(&draft.extra),
                },
            )
        })
        .collect()
}

/// What a sync does with one draft.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    /// The server's is newer, or new here.
    Take(Box<Draft>),
    /// This one is newer, or the server doesn't have it.
    Upload(Key),
    /// Deleted here: delete it on the server.
    SendDelete(Key),
    /// Deleted on the server (sent or emptied elsewhere).
    Drop(Key),
    /// A deletion the server needs no more: it doesn't have the draft.
    Forget(Key),
}

/// Compares the drafts here with the server's. `complete`: `server` holds all of them (every
/// team answered), so a synced draft missing there was deleted elsewhere.
pub(crate) fn reconcile(
    local: &HashMap<Key, Local>,
    server: &[Draft],
    complete: bool,
) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut on_server: HashMap<Key, &Draft> = HashMap::new();
    for draft in server {
        if draft.delete_at != 0 || draft.message.is_empty() {
            continue;
        }
        let key = (draft.channel_id.clone(), draft.root_id.clone());
        // DMs come with every team: the newest once.
        if on_server
            .get(&key)
            .is_none_or(|seen| seen.update_at < draft.update_at)
        {
            on_server.insert(key, draft);
        }
    }
    for (key, draft) in &on_server {
        match local.get(key) {
            None => steps.push(Step::Take(Box::new((*draft).clone()))),
            Some(mine) if mine.dirty && mine.updated_at >= draft.update_at => {
                steps.push(if mine.is_empty() {
                    Step::SendDelete(key.clone())
                } else {
                    Step::Upload(key.clone())
                });
            }
            Some(mine) if mine.dirty || !mine.matches(draft) => {
                steps.push(Step::Take(Box::new((*draft).clone())));
            }
            Some(_) => {}
        }
    }
    for (key, mine) in local {
        if on_server.contains_key(key) {
            continue;
        }
        if mine.dirty {
            if mine.is_empty() {
                steps.push(Step::Forget(key.clone()));
            } else if !mine.message.is_empty() {
                steps.push(Step::Upload(key.clone()));
            }
            // Files only: the server wouldn't keep it.
        } else if complete {
            steps.push(Step::Drop(key.clone()));
        }
    }
    // Stable order, for the cache and the tests.
    steps.sort_by_key(|step| match step {
        Step::Take(draft) => (draft.channel_id.clone(), draft.root_id.clone()),
        Step::Upload(key) | Step::SendDelete(key) | Step::Drop(key) | Step::Forget(key) => {
            key.clone()
        }
    });
    steps
}

impl Engine {
    /// Drafts are synced: the server allows it and I didn't turn it off.
    pub(super) fn syncs_drafts(&self) -> bool {
        self.store.read().expect("store lock").syncs_drafts()
    }

    pub(super) fn connection_id(&self) -> String {
        self.ws
            .as_ref()
            .map(|ws| ws.resume_state().connection_id)
            .unwrap_or_default()
    }

    fn write_draft(&self, key: &Key, draft: &Local) {
        let op = Op::PutDraft {
            channel: key.0.clone(),
            root: key.1.clone(),
            message: draft.message.clone(),
            updated_at: draft.updated_at,
            dirty: draft.dirty,
            extra: draft.extra.to_json(),
        };
        self.write(vec![op]);
    }

    fn delete_draft_row(&self, key: &Key) {
        self.write(vec![Op::DeleteDraft {
            channel: key.0.clone(),
            root: key.1.clone(),
        }]);
    }

    fn write(&self, ops: Vec<Op>) {
        if let Some(writer) = &self.writer
            && let Err(error) = writer.send(ops)
        {
            log::error!("cache: {error}");
        }
    }

    /// `Command::SaveDraft`: kept here, and sent when drafts are synced.
    pub(super) fn save_draft(
        &mut self,
        channel: ChannelId,
        root: PostId,
        message: String,
        files: Vec<FileInfo>,
    ) {
        let key = (channel, root);
        let syncs = self.syncs_drafts();
        let mut extra = self
            .drafts
            .get(&key)
            .map(|draft| draft.extra.clone())
            .unwrap_or_default();
        extra.files = files;
        let draft = Local {
            message,
            // After the server's time of the draft it replaces, should this clock be behind.
            updated_at: now_ms().max(self.drafts.get(&key).map_or(0, |d| d.updated_at + 1)),
            dirty: true,
            extra,
        };
        if draft.is_empty() && !syncs {
            self.drafts.remove(&key);
            self.delete_draft_row(&key);
            return;
        }
        self.write_draft(&key, &draft);
        self.drafts.insert(key.clone(), draft);
        // Not while the connection is lost: the sync once it's back sends it.
        if syncs && self.drafts_ready && !self.drafts_stale {
            self.send_draft(key);
        }
    }

    /// Sends a draft (or its deletion) to the server; [`Internal::DraftSent`] tells how it went.
    fn send_draft(&self, key: Key) {
        let Some(draft) = self.drafts.get(&key) else {
            return;
        };
        let client = self.client.clone();
        let limiter = self.limiter.clone();
        let internal = self.internal_tx.clone();
        let me = self.store.read().expect("store lock").me.clone();
        let connection = self.connection_id();
        let updated_at = draft.updated_at;
        let deletion = draft.message.is_empty();
        let sent = draft.to_server(&key);
        tokio::spawn(async move {
            limiter.acquire().await;
            let result = if deletion {
                client.delete_draft(&me, &key.0, &key.1, &connection).await
            } else {
                client.upsert_draft(&sent, &connection).await
            };
            let _ = internal
                .send(Internal::DraftSent {
                    key,
                    updated_at,
                    // A draft with files only is deleted on the server, but kept here.
                    synced: result.is_ok() && !(deletion && !sent.file_ids.is_empty()),
                    error: result.err(),
                })
                .await;
        });
    }

    pub(super) fn on_draft_sent(
        &mut self,
        key: Key,
        updated_at: i64,
        synced: bool,
        error: Option<mm_api::ApiError>,
    ) {
        if let Some(error) = error {
            // Still dirty: it goes at the next sync.
            log::info!("draft not synced: {error}");
            return;
        }
        if !synced {
            return;
        }
        let Some(draft) = self.drafts.get_mut(&key) else {
            return;
        };
        if draft.updated_at != updated_at {
            return;
        }
        if draft.is_empty() {
            self.drafts.remove(&key);
        } else {
            draft.dirty = false;
        }
        self.write(vec![Op::DraftSynced {
            channel: key.0,
            root: key.1,
            updated_at,
        }]);
    }

    /// Compares the drafts here with the server's in every team, and applies the result.
    pub(super) async fn sync_drafts(&mut self) {
        if !self.drafts_ready || !self.syncs_drafts() {
            return;
        }
        self.drafts_stale = false;
        let (me, teams) = {
            let store = self.store.read().expect("store lock");
            let mut teams: Vec<_> = store
                .teams
                .values()
                .filter(|team| team.delete_at == 0)
                .map(|team| team.id.clone())
                .collect();
            teams.sort();
            (store.me.clone(), teams)
        };
        let mut server = Vec::new();
        let mut complete = !teams.is_empty();
        for team in teams {
            self.limiter.acquire().await;
            match self.client.drafts(&me, &team).await {
                Ok(drafts) => server.extend(drafts),
                Err(error) => {
                    log::info!("drafts of {team}: {error}");
                    complete = false;
                    // Off on the server (501), or the session is gone: no use asking again.
                    if matches!(error.status(), Some(501 | 401 | 403)) {
                        return;
                    }
                }
            }
        }
        for step in reconcile(&self.drafts, &server, complete) {
            match step {
                Step::Take(draft) => self.take_draft(&draft).await,
                Step::Upload(key) | Step::SendDelete(key) => self.send_draft(key),
                Step::Drop(key) => self.drop_draft(key).await,
                Step::Forget(key) => {
                    self.drafts.remove(&key);
                    self.delete_draft_row(&key);
                }
            }
        }
    }

    async fn take_draft(&mut self, draft: &Draft) {
        let key = (draft.channel_id.clone(), draft.root_id.clone());
        let local = Local::from_server(draft);
        self.write_draft(&key, &local);
        let event = Event::DraftChanged {
            channel: key.0.clone(),
            root: key.1.clone(),
            message: local.message.clone(),
            files: local.extra.files.clone(),
        };
        self.drafts.insert(key, local);
        self.emit(event).await;
    }

    async fn drop_draft(&mut self, key: Key) {
        if self.drafts.remove(&key).is_none() {
            return;
        }
        self.delete_draft_row(&key);
        self.emit(Event::DraftChanged {
            channel: key.0,
            root: key.1,
            message: String::new(),
            files: Vec::new(),
        })
        .await;
    }

    /// `draft_created`, `draft_updated` and `draft_deleted` from another app: applied unless
    /// the draft here is newer and not sent yet.
    pub(super) async fn on_draft_event(&mut self, draft: &Draft, deleted: bool) {
        if !self.syncs_drafts() {
            return;
        }
        let key = (draft.channel_id.clone(), draft.root_id.clone());
        let mine = self.drafts.get(&key);
        if mine.is_some_and(|mine| mine.dirty && mine.updated_at > draft.update_at) {
            return;
        }
        if deleted || draft.message.is_empty() {
            self.drop_draft(key).await;
        } else if mine.is_none_or(|mine| mine.dirty || !mine.matches(draft)) {
            self.take_draft(draft).await;
        }
    }

    /// After a preference or config change: drafts that became synced are synced now.
    pub(super) async fn check_drafts_sync(&mut self) {
        let on = self.syncs_drafts();
        let was = std::mem::replace(&mut self.drafts_on, on);
        if on && !was {
            self.sync_drafts().await;
        }
    }
}

#[cfg(test)]
#[path = "drafts_tests.rs"]
mod tests;
