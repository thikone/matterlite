// SPDX-License-Identifier: AGPL-3.0-only

//! Local retention (MatterLite.md §8.3; M9 step 4b): history older than the window leaves
//! the store, and with it the cache (through the deltas).
//!
//! - A thread goes whole, when its newest post is older than the cutoff: an old root with new
//!   replies stays.
//! - Saved posts (`flagged_post`) and their threads stay, and so do posts a list of this
//!   session shows (pinned, mentions, saved, search results) and pending ones.
//! - Each chat keeps its newest page, however old, so a quiet chat isn't fetched again.
//! - A chat's cutoff moves back to its newest post older than the window. The ranges then
//!   still reach past the window, so the backfill doesn't fetch the pruned page again.

use std::collections::{HashMap, HashSet};

use mm_model::{ChannelId, PostId, preference::keys};

use crate::{Store, StoreDelta};

struct Thread<'a> {
    channel: &'a ChannelId,
    newest: i64,
    keep: bool,
    posts: Vec<&'a PostId>,
}

impl Store {
    /// The cutoff of one chat: the window's, moved back to the newest post before it and to
    /// the chat's newest `keep_newest` posts.
    fn prune_cutoff(&self, channel: &ChannelId, before: i64, keep_newest: usize) -> i64 {
        let Some(timeline) = self.timelines.get(channel) else {
            return before;
        };
        let mut cutoff = timeline.newest_before(before).unwrap_or(before);
        if let Some(floor) = timeline.recent_floor(keep_newest) {
            cutoff = cutoff.min(floor);
        }
        cutoff
    }

    /// The posts kept whatever their age.
    fn kept_posts(&self) -> HashSet<&PostId> {
        let mut keep: HashSet<&PostId> = self
            .posts
            .keys()
            .filter(|id| self.preference(keys::FLAGGED_POST, id.as_str()) == Some("true"))
            .collect();
        keep.extend(self.pinned.values().flatten());
        keep.extend(self.mentions.iter().flatten());
        keep.extend(self.saved.iter().flatten());
        keep.extend(self.search.iter().flat_map(|search| &search.posts));
        keep.extend(self.server_search.values().flatten().flatten());
        keep
    }

    /// Every loaded chat's cutoff.
    fn prune_cutoffs(&self, before: i64, keep_newest: usize) -> HashMap<ChannelId, i64> {
        self.timelines
            .keys()
            .map(|channel| {
                (
                    channel.clone(),
                    self.prune_cutoff(channel, before, keep_newest),
                )
            })
            .collect()
    }

    /// The posts [`Store::prune_history`] would remove (`before`: the window's start, ms;
    /// `keep_newest`: posts each chat keeps anyway), oldest id first.
    pub fn prune_plan(&self, before: i64, keep_newest: usize) -> Vec<PostId> {
        self.plan_with(&self.prune_cutoffs(before, keep_newest), before)
    }

    fn plan_with(&self, cutoffs: &HashMap<ChannelId, i64>, before: i64) -> Vec<PostId> {
        let keep = self.kept_posts();
        let mut threads: HashMap<&PostId, Thread> = HashMap::new();
        for post in self.posts.values() {
            let root = if post.is_root() {
                &post.id
            } else {
                &post.root_id
            };
            let thread = threads.entry(root).or_insert_with(|| Thread {
                channel: &post.channel_id,
                newest: i64::MIN,
                keep: false,
                posts: Vec::new(),
            });
            thread.newest = thread.newest.max(post.create_at);
            thread.keep |= keep.contains(&post.id)
                || self.pending.contains_key(post.id.as_str())
                || post.is_ephemeral();
            thread.posts.push(&post.id);
        }
        let mut pruned: Vec<PostId> = threads
            .into_values()
            .filter(|thread| !thread.keep)
            .filter(|thread| thread.newest < cutoffs.get(thread.channel).copied().unwrap_or(before))
            .flat_map(|thread| thread.posts.into_iter().cloned())
            .collect();
        pruned.sort();
        pruned
    }

    /// Removes the history older than `before` (see the module), trims the timelines' ranges
    /// to what stays, and says so: `PostsRemoved` (the cache deletes them with their files,
    /// text and vectors) and `TimelineChanged` for the chats whose ranges changed.
    pub fn prune_history(&mut self, before: i64, keep_newest: usize) -> Vec<StoreDelta> {
        let cutoffs = self.prune_cutoffs(before, keep_newest);
        let pruned = self.plan_with(&cutoffs, before);
        let mut touched: HashSet<ChannelId> = HashSet::new();
        for id in &pruned {
            let Some(post) = self.posts.remove(id) else {
                continue;
            };
            if let Some(timeline) = self.timelines.get_mut(&post.channel_id) {
                timeline.remove(id);
            }
            if post.is_root() {
                self.threads.remove(id);
            } else if let Some(thread) = self.threads.get_mut(&post.root_id) {
                thread.remove(id);
            }
            touched.insert(post.channel_id.clone());
        }
        let mut deltas = Vec::new();
        for (channel, cutoff) in cutoffs {
            let trimmed = self
                .timelines
                .get_mut(&channel)
                .is_some_and(|timeline| timeline.trim_ranges(cutoff));
            if trimmed || touched.contains(&channel) {
                deltas.push(StoreDelta::TimelineChanged(channel));
            }
        }
        if !pruned.is_empty() {
            deltas.push(StoreDelta::PostsRemoved(pruned));
        }
        deltas
    }
}

impl Store {
    /// Settings → Storage's "Clear history" (M9 step 4c): every cached message goes, with the
    /// timelines and threads; pending ones stay. The sync fetches them again.
    pub fn clear_history(&mut self) -> Vec<StoreDelta> {
        let mut removed: Vec<PostId> = self
            .posts
            .keys()
            .filter(|id| !self.pending.contains_key(id.as_str()))
            .cloned()
            .collect();
        removed.sort();
        for id in &removed {
            self.posts.remove(id);
        }
        self.threads.clear();
        let mut deltas: Vec<StoreDelta> = self
            .timelines
            .drain()
            .map(|(channel, _)| StoreDelta::TimelineChanged(channel))
            .collect();
        if !removed.is_empty() {
            deltas.push(StoreDelta::PostsRemoved(removed));
        }
        deltas
    }
}

#[cfg(test)]
#[path = "prune_tests.rs"]
mod tests;
