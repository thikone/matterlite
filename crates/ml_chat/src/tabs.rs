// SPDX-License-Identifier: AGPL-3.0-only

//! The open chat tabs (MatterLite.md §10.7), independent of the view. A tab holds a chat, a
//! thread ("Open in tab" in the right panel) or a file from a chat (§14.2). Opening one focuses
//! its tab or opens one next to the active tab; at most `cap` unpinned tabs stay open (the
//! least recently used one closes); pinned tabs stay together on the left and never close on
//! their own; closed tabs can be reopened; the list is saved per account. A tab can be split
//! into panes, each showing a chat, a thread or a file (M9 step 9).

use std::fmt;

use ml_workspace::pane_tree::{Direction, PaneNode};
use mm_model::{ChannelId, FileId, PostId};
use serde::{Deserialize, Serialize};

/// Characters of a thread's root post in its tab's title.
const THREAD_TITLE_CHARS: usize = 30;

/// A thread tab's title: the first line of its root post (whitespace collapsed), cut with an
/// ellipsis; "Thread" for an empty post.
pub fn thread_title(message: &str) -> String {
    let line = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return "Thread".to_owned();
    }
    if line.chars().count() <= THREAD_TITLE_CHARS {
        return line;
    }
    let cut: String = line.chars().take(THREAD_TITLE_CHARS).collect();
    format!("{}…", cut.trim_end())
}

/// The default LRU cap (Settings → Chats).
pub const DEFAULT_MAX_TABS: usize = 12;
/// How many closed tabs Reopen remembers.
const CLOSED_KEPT: usize = 20;

/// What a chat view or tab shows: a channel, a thread by its root post, or a file. Saved as
/// `{"channel": id}` (the form of tab lists saved before threads), `{"thread": id}` or
/// `{"file": {…}}`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatKey {
    Channel(ChannelId),
    Thread(PostId),
    File(FileTab),
}

/// A file's tab: what finds it on disk (its id and name) and where it came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FileTab {
    pub id: FileId,
    pub name: String,
    pub channel: ChannelId,
    /// Empty for a file not posted yet (a snippet, an attachment before sending).
    pub post: PostId,
    /// For a new text file (a snippet): the thread whose reply it is attached to; empty: the
    /// chat's next message.
    #[serde(default, skip_serializing_if = "PostId::is_empty")]
    pub root: PostId,
    /// What the tab is for, when it isn't a file from a message.
    #[serde(default, skip_serializing_if = "FileRole::is_posted")]
    pub role: FileRole,
}

/// What a file tab is for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileRole {
    /// A file from a message: edits go out as a new version.
    #[default]
    Posted,
    /// A new snippet at this path: it goes out as an attachment.
    Snippet(std::path::PathBuf),
    /// A file attached to the composer, not sent yet: edits replace it.
    Attachment,
}

impl FileRole {
    pub fn is_posted(&self) -> bool {
        *self == Self::Posted
    }
}

impl ChatKey {
    pub fn channel(&self) -> Option<&ChannelId> {
        match self {
            Self::Channel(channel) => Some(channel),
            Self::Thread(_) | Self::File(_) => None,
        }
    }

    pub fn thread(&self) -> Option<&PostId> {
        match self {
            Self::Thread(root) => Some(root),
            Self::Channel(_) | Self::File(_) => None,
        }
    }

    pub fn file(&self) -> Option<&FileTab> {
        match self {
            Self::File(file) => Some(file),
            Self::Channel(_) | Self::Thread(_) => None,
        }
    }

    /// A chat or a thread (shown by the chat view), not a file.
    pub fn is_chat(&self) -> bool {
        !matches!(self, Self::File(_))
    }
}

impl fmt::Display for ChatKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Channel(channel) => write!(f, "{channel}"),
            Self::Thread(root) => write!(f, "thread:{root}"),
            Self::File(file) => write!(f, "file:{}", file.id),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tab {
    /// What the tab shows; in a split tab, the focused pane's.
    #[serde(flatten)]
    pub key: ChatKey,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// A name given to the tab (M9 step 8b), shown instead of the chat's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The panes of a split tab (M9 step 9), `key` among them; `None`: `key` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panes: Option<PaneNode<ChatKey>>,
    /// When the tab was last active (a counter; larger is more recent).
    #[serde(skip)]
    used: u64,
}

impl Tab {
    fn new(key: ChatKey, pinned: bool) -> Self {
        Self {
            key,
            pinned,
            title: None,
            panes: None,
            used: 0,
        }
    }

    /// Whether the tab shows this chat, in a pane or alone.
    pub fn holds(&self, key: &ChatKey) -> bool {
        match &self.panes {
            Some(panes) => panes.contains(key),
            None => self.key == *key,
        }
    }

    /// What the tab's panes show, from left to right and top to bottom.
    pub fn keys(&self) -> Vec<&ChatKey> {
        match &self.panes {
            Some(panes) => panes.leaves(),
            None => vec![&self.key],
        }
    }

    /// The tab's panes: the split, or `key` alone.
    pub fn layout(&self) -> PaneNode<ChatKey> {
        self.panes
            .clone()
            .unwrap_or_else(|| PaneNode::Leaf(self.key.clone()))
    }

    /// Keeps the panes `keep` holds on to; false when none is left. A gone focused pane's
    /// focus goes where closing it would put it.
    fn retain_panes(&mut self, keep: &mut impl FnMut(&ChatKey) -> bool) -> bool {
        let heir = self
            .panes
            .as_ref()
            .and_then(|panes| panes.heir(&self.key).cloned());
        let layout = self.layout().retain(keep);
        if let (Some(heir), Some(layout)) = (heir, &layout)
            && !layout.contains(&self.key)
            && layout.contains(&heir)
        {
            self.key = heir;
        }
        self.set_layout(layout)
    }

    /// Takes these panes (`None`: none left, false returned); a single pane is no split, and
    /// the focus stays where it was if it can.
    fn set_layout(&mut self, layout: Option<PaneNode<ChatKey>>) -> bool {
        match layout {
            None => false,
            Some(PaneNode::Leaf(key)) => {
                self.key = key;
                self.panes = None;
                true
            }
            Some(panes) => {
                if !panes.contains(&self.key)
                    && let Some(first) = panes.leaves().first()
                {
                    self.key = (*first).clone();
                }
                self.panes = Some(panes);
                true
            }
        }
    }
}

/// What [`ChatTabs::open`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
    Focused,
    /// A new tab; the listed chats' tabs were closed to stay within the cap.
    New {
        closed: Vec<ChatKey>,
    },
}

#[derive(Clone, Debug, Default)]
pub struct ChatTabs {
    tabs: Vec<Tab>,
    active: Option<usize>,
    closed: Vec<Tab>,
    clock: u64,
    cap: usize,
    /// New tabs go after all the tabs instead of after the active one (`tabs.new_tab_placement`).
    new_at_end: bool,
}

/// The saved form.
#[derive(Serialize, Deserialize)]
struct Saved {
    tabs: Vec<Tab>,
    active: Option<SavedKey>,
}

/// The active tab as saved: a key, or a channel id alone (before threads).
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SavedKey {
    Key(ChatKey),
    Channel(ChannelId),
}

impl From<SavedKey> for ChatKey {
    fn from(saved: SavedKey) -> Self {
        match saved {
            SavedKey::Key(key) => key,
            SavedKey::Channel(channel) => Self::Channel(channel),
        }
    }
}

impl ChatTabs {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            ..Self::default()
        }
    }

    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active(&self) -> Option<usize> {
        self.active
    }

    pub fn active_key(&self) -> Option<&ChatKey> {
        self.active.map(|index| &self.tabs[index].key)
    }

    /// The tab showing the chat, alone or in a pane.
    pub fn position(&self, key: &ChatKey) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.holds(key))
    }

    /// What every tab shows, panes included.
    pub fn all_keys(&self) -> Vec<ChatKey> {
        self.tabs
            .iter()
            .flat_map(|tab| tab.keys().into_iter().cloned())
            .collect()
    }

    /// Splits a tab's focused pane (M9 step 9): the new pane shows `key`, beside it in the
    /// direction, and takes the focus. A chat open elsewhere moves here (its tab closes, or
    /// its pane there); one in this tab already only gets the focus. False without the tab.
    pub fn split(&mut self, index: usize, key: ChatKey, direction: Direction) -> bool {
        let Some(tab) = self.tabs.get(index) else {
            return false;
        };
        if tab.holds(&key) {
            self.tabs[index].key = key;
            self.activate(index);
            return true;
        }
        let target = tab.key.clone();
        self.take_out(&key);
        let Some(index) = self.position(&target) else {
            return false;
        };
        let tab = &mut self.tabs[index];
        let mut layout = tab.layout();
        layout.split(&target, key.clone(), direction);
        tab.panes = Some(layout);
        tab.key = key;
        self.activate(index);
        true
    }

    /// Puts `new` in place of `old` (a file that was renamed): the tab keeps its place, title
    /// and panes. False when no tab holds `old`.
    pub fn replace_key(&mut self, old: &ChatKey, new: ChatKey) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.holds(old)) else {
            return false;
        };
        if let Some(panes) = &mut tab.panes {
            panes.replace(old, new.clone());
        }
        if tab.key == *old {
            tab.key = new;
        }
        true
    }

    /// Closes a split tab's focused pane; the pane that takes its place gets the focus.
    /// `None` (nothing done) when the tab isn't split.
    pub fn close_pane(&mut self, index: usize) -> Option<ChatKey> {
        let tab = self.tabs.get(index)?;
        tab.panes.as_ref()?;
        let key = tab.key.clone();
        self.remove_pane(index, &key);
        self.remember_closed(Tab::new(key.clone(), false));
        Some(key)
    }

    /// Gives the focus to a tab's pane (and the tab).
    pub fn focus_pane(&mut self, index: usize, key: &ChatKey) -> bool {
        match self.tabs.get_mut(index) {
            Some(tab) if tab.holds(key) => {
                tab.key = key.clone();
                self.activate(index);
                true
            }
            _ => false,
        }
    }

    /// Moves a split tab's pane to a tab of its own after it, and shows that.
    pub fn move_pane_out(&mut self, index: usize, key: &ChatKey) -> bool {
        match self.tabs.get(index) {
            Some(tab) if tab.panes.is_some() && tab.holds(key) => {}
            _ => return false,
        }
        self.remove_pane(index, key);
        self.active = Some(index);
        let at_end = std::mem::replace(&mut self.new_at_end, false);
        self.insert(Tab::new(key.clone(), false));
        self.new_at_end = at_end;
        self.enforce_cap();
        true
    }

    /// A split tab's panes were resized ([`PaneNode::set_flexes`]).
    pub fn set_flexes(&mut self, index: usize, flexes: &[f32]) {
        if let Some(panes) = self.tabs.get_mut(index).and_then(|tab| tab.panes.as_mut()) {
            panes.set_flexes(flexes);
        }
    }

    /// Takes a pane out of its split tab; the focus goes to the pane taking its place.
    fn remove_pane(&mut self, index: usize, key: &ChatKey) -> bool {
        let Some(tab) = self.tabs.get_mut(index) else {
            return false;
        };
        let Some(mut panes) = tab.panes.take() else {
            return false;
        };
        let heir = panes.heir(key).cloned();
        let removed = panes.remove(key);
        if removed
            && tab.key == *key
            && let Some(heir) = heir
        {
            tab.key = heir;
        }
        tab.set_layout(Some(panes));
        removed
    }

    /// Takes a chat out of the tabs, closing its tab or its pane (it is moving into a split).
    fn take_out(&mut self, key: &ChatKey) {
        let Some(index) = self.position(key) else {
            return;
        };
        if self.tabs[index].panes.is_some() {
            self.remove_pane(index, key);
            return;
        }
        let active = self.active;
        self.tabs.remove(index);
        self.active = match active {
            Some(active) if active == index => None,
            Some(active) if active > index => Some(active - 1),
            other => other,
        };
    }

    pub fn set_cap(&mut self, cap: usize) -> Vec<ChatKey> {
        self.cap = cap.max(1);
        self.enforce_cap()
    }

    /// Where [`ChatTabs::open`] puts a new tab: after all the tabs, or after the active one.
    pub fn set_new_at_end(&mut self, at_end: bool) {
        self.new_at_end = at_end;
    }

    /// Gives a tab a name of its own, or (`None`) the chat's again.
    pub fn rename(&mut self, index: usize, title: Option<String>) {
        if let Some(tab) = self.tabs.get_mut(index) {
            tab.title = title
                .map(|title| title.trim().to_owned())
                .filter(|title| !title.is_empty());
        }
    }

    /// The tabs' indices, the most recently active first (Ctrl+Tab's order); tabs not shown
    /// since the start keep their places after them.
    pub fn recent_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.tabs.len()).collect();
        order.sort_by_key(|&index| std::cmp::Reverse(self.tabs[index].used));
        order
    }

    /// Focuses the chat's tab, or opens one right after the active tab (after the pinned ones
    /// when the active tab is pinned), or after all of them (`set_new_at_end`).
    pub fn open(&mut self, key: ChatKey) -> Opened {
        if let Some(index) = self.position(&key) {
            // In a split tab: its pane gets the focus.
            self.tabs[index].key = key;
            self.activate(index);
            return Opened::Focused;
        }
        self.insert(Tab::new(key, false));
        Opened::New {
            closed: self.enforce_cap(),
        }
    }

    /// Puts a new tab where [`ChatTabs::open`] does and shows it.
    fn insert(&mut self, tab: Tab) {
        let pinned = self.pinned_count();
        let at = match self.active {
            Some(active) if !self.new_at_end => (active + 1).max(pinned),
            _ => self.tabs.len(),
        };
        self.tabs.insert(at, tab);
        self.activate(at);
    }

    /// Adds a pinned tab without showing it (a file with unsent edits that the right panel let
    /// go). A tab it has already stays as it is.
    pub fn keep(&mut self, key: ChatKey) {
        if self.position(&key).is_some() {
            return;
        }
        let at = self.pinned_count();
        self.tabs.insert(at, Tab::new(key, true));
        if let Some(active) = self.active
            && active >= at
        {
            self.active = Some(active + 1);
        }
    }

    pub fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.clock += 1;
            self.tabs[index].used = self.clock;
            self.active = Some(index);
        }
    }

    /// Closes a tab. When it was the active one, a file's chat is shown if a tab shows it
    /// (ReportedIssues.md TAB-001), or else the most recently used tab.
    pub fn close(
        &mut self,
        index: usize,
        channel_of: impl Fn(&ChatKey) -> Option<ChannelId>,
    ) -> Option<ChatKey> {
        // channel_of: the channel a chat or thread key shows (a thread's from the store)
        if index >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(index);
        self.remember_closed(tab.clone());
        match self.active {
            _ if self.tabs.is_empty() => self.active = None,
            Some(active) if active == index => {
                let chat = tab
                    .key
                    .file()
                    .and_then(|file| self.chat_of(file, &channel_of));
                match chat {
                    Some((at, key)) => {
                        self.focus_pane(at, &key);
                    }
                    None => {
                        let recent = self.recent_order()[0];
                        self.activate(recent);
                    }
                }
            }
            Some(active) if active > index => self.active = Some(active - 1),
            _ => {}
        }
        Some(tab.key)
    }

    /// The tab and pane showing a file's chat: the thread a new text file goes to, else its
    /// channel, else a thread of the channel; the most recently used tab first.
    fn chat_of(
        &self,
        file: &FileTab,
        channel_of: &impl Fn(&ChatKey) -> Option<ChannelId>,
    ) -> Option<(usize, ChatKey)> {
        let thread = ChatKey::Thread(file.root.clone());
        if !file.root.is_empty()
            && let Some(index) = self.position(&thread)
        {
            return Some((index, thread));
        }
        let channel = &file.channel;
        let shows = |want_thread: bool| {
            self.recent_order().into_iter().find_map(|index| {
                self.tabs[index]
                    .keys()
                    .into_iter()
                    .filter(|key| key.is_chat() && key.thread().is_some() == want_thread)
                    .find(|key| channel_of(key).as_ref() == Some(channel))
                    .map(|key| (index, key.clone()))
            })
        };
        shows(false).or_else(|| shows(true))
    }

    /// Closes every unpinned tab but this one.
    pub fn close_others(&mut self, index: usize) -> Vec<ChatKey> {
        let Some(keep) = self.tabs.get(index).map(|tab| tab.key.clone()) else {
            return Vec::new();
        };
        let mut closed = Vec::new();
        let mut at = 0;
        while at < self.tabs.len() {
            if self.tabs[at].key != keep && !self.tabs[at].pinned {
                let tab = self.tabs.remove(at);
                closed.push(tab.key.clone());
                self.remember_closed(tab);
            } else {
                at += 1;
            }
        }
        let index = self.position(&keep).expect("kept");
        self.activate(index);
        closed
    }

    /// Closes the unpinned tabs right of this one (Warp's "Close tabs to the right"); if the
    /// active tab was one of them, this one becomes active.
    pub fn close_right(&mut self, index: usize) -> Vec<ChatKey> {
        let Some(keep) = self.tabs.get(index).map(|tab| tab.key.clone()) else {
            return Vec::new();
        };
        let active = self.active_key().cloned();
        let mut closed = Vec::new();
        let mut at = index + 1;
        while at < self.tabs.len() {
            if self.tabs[at].pinned {
                at += 1;
            } else {
                let tab = self.tabs.remove(at);
                closed.push(tab.key.clone());
                self.remember_closed(tab);
            }
        }
        match active.and_then(|active| self.position(&active)) {
            Some(active) => self.active = Some(active),
            None => {
                let index = self.position(&keep).expect("kept");
                self.activate(index);
            }
        }
        closed
    }

    /// Moves a tab to `to` (dragged, or Move left/right), within its group: pinned tabs stay
    /// before the others (Warp's `clamp_to_unpinned_region`). The active tab stays active.
    /// Returns where it went, `None` if it can't move there.
    pub fn move_tab(&mut self, from: usize, to: usize) -> Option<usize> {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return None;
        }
        let pinned = self.pinned_count();
        let group = if self.tabs[from].pinned {
            0..pinned
        } else {
            pinned..self.tabs.len()
        };
        if !group.contains(&to) {
            return None;
        }
        let active = self.active_key().cloned();
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = active.and_then(|active| self.position(&active));
        Some(to)
    }

    /// Reopens the most recently closed tab whose chat isn't open already; a split tab with
    /// the panes whose chats aren't.
    pub fn reopen(&mut self) -> Option<ChatKey> {
        while let Some(mut closed) = self.closed.pop() {
            if !closed.retain_panes(&mut |key| self.position(key).is_none()) {
                continue;
            }
            let key = closed.key.clone();
            let pinned = closed.pinned;
            closed.pinned = false;
            self.insert(closed);
            self.enforce_cap();
            if pinned && let Some(index) = self.position(&key) {
                self.toggle_pin(index);
            }
            return Some(key);
        }
        None
    }

    /// Pins a tab (it moves to the end of the pinned group) or unpins it (to the start of the
    /// unpinned ones). Returns its new index.
    pub fn toggle_pin(&mut self, index: usize) -> usize {
        if index >= self.tabs.len() {
            return index;
        }
        let active = self.active_key().cloned();
        let mut tab = self.tabs.remove(index);
        tab.pinned = !tab.pinned;
        let at = self.pinned_count();
        let key = tab.key.clone();
        self.tabs.insert(at, tab);
        self.active = active.and_then(|active| self.position(&active));
        self.position(&key).expect("just inserted")
    }

    /// Drops the tabs and panes whose chat is gone (left, deleted for me). Returns them.
    pub fn retain(&mut self, mut keep: impl FnMut(&ChatKey) -> bool) -> Vec<ChatKey> {
        let active = self.active;
        let mut new_active = None;
        let mut removed = Vec::new();
        let mut kept_tabs = Vec::with_capacity(self.tabs.len());
        for (index, mut tab) in std::mem::take(&mut self.tabs).into_iter().enumerate() {
            let kept = tab.retain_panes(&mut |key| {
                let kept = keep(key);
                if !kept {
                    removed.push(key.clone());
                }
                kept
            });
            if kept {
                if Some(index) == active {
                    new_active = Some(kept_tabs.len());
                }
                kept_tabs.push(tab);
            }
        }
        self.tabs = kept_tabs;
        if !removed.is_empty() {
            self.active = match new_active {
                Some(index) => Some(index),
                // The most recently used remaining tab (none when no tab is left).
                None => self
                    .tabs
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, tab)| tab.used)
                    .map(|(index, _)| index),
            };
        }
        removed
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&Saved {
            tabs: self.tabs.clone(),
            active: self.active_key().cloned().map(SavedKey::Key),
        })
        .expect("tabs serialize")
    }

    /// The saved tabs whose chat still exists (`exists`), with the cap applied.
    pub fn from_json(json: &str, cap: usize, exists: impl Fn(&ChatKey) -> bool) -> Self {
        let mut tabs = Self::new(cap);
        let Ok(saved) = serde_json::from_str::<Saved>(json) else {
            return tabs;
        };
        // A chat in one tab or pane only.
        let mut seen = std::collections::HashSet::new();
        tabs.tabs = saved
            .tabs
            .into_iter()
            .filter_map(|mut tab| {
                tab.retain_panes(&mut |key| exists(key) && seen.insert(key.clone()))
                    .then_some(tab)
            })
            .collect();
        // Pinned first, keeping the order within each group.
        tabs.tabs.sort_by_key(|tab| !tab.pinned);
        if let Some(index) = saved
            .active
            .map(ChatKey::from)
            .and_then(|active| tabs.position(&active))
        {
            tabs.activate(index);
        } else if !tabs.tabs.is_empty() {
            tabs.activate(0);
        }
        tabs.enforce_cap();
        tabs
    }

    fn pinned_count(&self) -> usize {
        self.tabs.iter().take_while(|tab| tab.pinned).count()
    }

    fn remember_closed(&mut self, tab: Tab) {
        self.closed.retain(|closed| closed.key != tab.key);
        self.closed.push(tab);
        if self.closed.len() > CLOSED_KEPT {
            self.closed.remove(0);
        }
    }

    /// Closes least recently used unpinned tabs (never the active one) beyond the cap.
    fn enforce_cap(&mut self) -> Vec<ChatKey> {
        let mut closed = Vec::new();
        loop {
            let unpinned = self.tabs.iter().filter(|tab| !tab.pinned).count();
            if unpinned <= self.cap {
                return closed;
            }
            let victim = self
                .tabs
                .iter()
                .enumerate()
                .filter(|(index, tab)| !tab.pinned && Some(*index) != self.active)
                .min_by_key(|(_, tab)| tab.used)
                .map(|(index, _)| index);
            let Some(victim) = victim else {
                return closed;
            };
            let active = self.active_key().cloned();
            let tab = self.tabs.remove(victim);
            closed.push(tab.key.clone());
            self.remember_closed(tab);
            self.active = active.and_then(|active| self.position(&active));
        }
    }
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
