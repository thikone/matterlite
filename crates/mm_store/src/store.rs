// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use mm_model::preference::keys;
use mm_model::{
    Channel, ChannelBookmark, ChannelId, ChannelMember, ChannelStats, ChannelType, ClientConfig,
    CollapsedThreads, Emoji, OrderedSidebarCategories, Post, PostId, PostList, Preference, Role,
    SidebarCategory, Status, Team, TeamId, TeamMember, ThreadList, ThreadResponse, User, UserId,
};

use crate::delta::StoreDelta;
use crate::names::{NameFormat, dm_partner};
use crate::timeline::{Key, Page, Timeline};
use crate::unread::{AppUnread, ChannelUnread, TeamUnread};

/// Followed-thread counts of a team (`/users/me/teams/unread`, thread events).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreadCounts {
    /// Threads with unread replies.
    pub unread_threads: i64,
    pub mentions: i64,
    pub urgent_mentions: i64,
}

/// What a posts request asked for, so the page joins the right timeline range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageRequest {
    /// The newest page (`GET /channels/{id}/posts`).
    Newest,
    /// `before=<id>`: older than a loaded post.
    Before(PostId),
    /// `after=<id>`: newer than a loaded post.
    After(PostId),
    /// The window around the first unread post (`/posts/unread`).
    AroundUnread,
    /// A post with the pages before and after it (showing a post not loaded yet).
    Around,
    /// `since=<ms>`: everything created or changed since then. `complete` is false when the
    /// reply hit the server's cap of 1000 posts (MatterLite.md §8.7), so the posts can't be
    /// assumed contiguous with what's loaded.
    Since { complete: bool },
}

/// A post being sent (WebApp.md §9.3).
/// What may be done to a chat's bookmarks ([`Store::bookmark_permission`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookmarkAction {
    Add,
    Edit,
    Delete,
    Order,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPost {
    pub channel: ChannelId,
    pub root: PostId,
    pub failed: bool,
}

/// The normalized state of one account on one server (MatterLite.md §8.1). The sync engine
/// owns it; events go through [`Store::apply`](crate::Store::apply) and each change is
/// reported as [`StoreDelta`]s.
#[derive(Clone, Debug, Default)]
pub struct Store {
    pub me: UserId,
    pub config: ClientConfig,
    pub license: ClientConfig,
    pub users: HashMap<UserId, Arc<User>>,
    pub statuses: HashMap<UserId, Status>,
    pub teams: HashMap<TeamId, Arc<Team>>,
    pub team_members: HashMap<TeamId, TeamMember>,
    pub thread_counts: HashMap<TeamId, ThreadCounts>,
    pub channels: HashMap<ChannelId, Arc<Channel>>,
    /// Member and pinned counts of channels opened this session.
    pub channel_stats: HashMap<ChannelId, ChannelStats>,
    /// Members of channels whose member list was loaded this session (not cached).
    pub channel_users: HashMap<ChannelId, Vec<UserId>>,
    /// Pinned posts as last loaded, newest first (the posts are in `posts`; a post pinned or
    /// unpinned since shows by its `is_pinned`).
    pub pinned: HashMap<ChannelId, Vec<PostId>>,
    /// Channel bookmarks of chats whose list was loaded this session, in their order (not
    /// cached; events keep them current).
    pub bookmarks: HashMap<ChannelId, Vec<ChannelBookmark>>,
    /// The server's matches for a chat's History search, by chat and query (newest first);
    /// `Err` with why the search failed.
    pub server_search: HashMap<(ChannelId, String), Result<Vec<PostId>, String>>,
    /// The Search tab's server-wide search, while there is one.
    pub search: Option<crate::search::SearchResults>,
    /// The Search tab's file search, while there is one.
    pub file_search: Option<crate::search::FileSearchResults>,
    /// My recent mentions (the search for my mention keys), newest first, as last loaded.
    pub mentions: Option<Vec<PostId>>,
    /// My saved posts, newest first, as last loaded.
    pub saved: Option<Vec<PostId>>,
    /// My scheduled posts by team (with DMs and GMs), as last loaded.
    pub scheduled: HashMap<TeamId, Vec<mm_model::ScheduledPost>>,
    /// The earlier versions of my posts, newest first, as last loaded
    /// (`GET /posts/{id}/edit_history`); `None` when loading failed.
    pub edit_history: HashMap<PostId, Option<Vec<Post>>>,
    /// My memberships.
    pub channel_members: HashMap<ChannelId, ChannelMember>,
    pub posts: HashMap<PostId, Arc<Post>>,
    /// Per channel; under CRT root posts only.
    pub timelines: HashMap<ChannelId, Timeline>,
    /// Replies per root post.
    pub threads: HashMap<PostId, Timeline>,
    /// Followed threads (CRT), by root post id.
    pub thread_states: HashMap<PostId, ThreadResponse>,
    pub preferences: HashMap<(String, String), String>,
    /// Sidebar categories per team, in display order.
    pub categories: HashMap<TeamId, Vec<SidebarCategory>>,
    pub roles: HashMap<String, Role>,
    /// Custom emoji by name.
    pub emoji: HashMap<String, Emoji>,
    /// Pending posts by `pending_post_id` (also their id in `posts` until confirmed).
    pub pending: HashMap<String, PendingPost>,
    /// The channel on screen in a focused window: new posts there mark it read.
    pub viewing: Option<ChannelId>,
    /// Channels marked unread by hand: viewing them doesn't mark them read again until they
    /// are left (`manuallyUnread`).
    pub manually_unread: HashSet<ChannelId>,
}

impl Store {
    pub fn new(me: User) -> Self {
        let mut store = Self {
            me: me.id.clone(),
            ..Self::default()
        };
        store.users.insert(me.id.clone(), Arc::new(me));
        store
    }

    // ---- loading (bootstrap and REST responses) ----

    pub fn set_config(&mut self, config: ClientConfig) {
        self.config = config;
    }

    pub fn set_license(&mut self, license: ClientConfig) {
        self.license = license;
    }

    /// Replaces all preferences (bootstrap).
    pub fn set_preferences(&mut self, preferences: Vec<Preference>) {
        self.preferences = preferences
            .into_iter()
            .map(|preference| ((preference.category, preference.name), preference.value))
            .collect();
    }

    pub fn set_teams(&mut self, teams: Vec<Team>, members: Vec<TeamMember>) {
        self.teams = teams
            .into_iter()
            .map(|team| (team.id.clone(), Arc::new(team)))
            .collect();
        self.team_members = members
            .into_iter()
            .filter(|member| member.delete_at == 0)
            .map(|member| (member.team_id.clone(), member))
            .collect();
    }

    /// Takes the thread counts of `/users/me/teams/unread?include_collapsed_threads=true`.
    /// The channel counts there are sums the store computes itself.
    pub fn set_team_unreads(&mut self, unreads: Vec<mm_model::TeamUnread>) {
        for unread in unreads {
            self.thread_counts.insert(
                unread.team_id,
                ThreadCounts {
                    unread_threads: unread.thread_count,
                    mentions: unread.thread_mention_count,
                    urgent_mentions: unread.thread_urgent_mention_count,
                },
            );
        }
    }

    /// Replaces my channels and memberships (bootstrap, resync). Timelines of channels that
    /// are gone are dropped; the engine keeps their cached data as "former chats".
    pub fn set_channels(&mut self, channels: Vec<Channel>, members: Vec<ChannelMember>) {
        let members: HashMap<ChannelId, ChannelMember> = members
            .into_iter()
            .filter(|member| member.user_id == self.me)
            .map(|member| (member.channel_id.clone(), member))
            .collect();
        self.channels = channels
            .into_iter()
            .filter(|channel| members.contains_key(&channel.id))
            .map(|channel| (channel.id.clone(), Arc::new(channel)))
            .collect();
        self.channel_members = members;
        self.timelines
            .retain(|channel, _| self.channel_members.contains_key(channel));
    }

    /// Adds or replaces one channel and my membership (a new DM, a channel I was added to).
    pub fn upsert_channel(&mut self, channel: Channel, member: ChannelMember) -> Vec<StoreDelta> {
        let id = channel.id.clone();
        self.channels.insert(id.clone(), Arc::new(channel));
        self.channel_members.insert(id.clone(), member);
        vec![
            StoreDelta::ChannelChanged(id.clone()),
            StoreDelta::MemberChanged(id),
        ]
    }

    pub fn set_categories(&mut self, team: TeamId, ordered: OrderedSidebarCategories) {
        let mut by_id: HashMap<_, _> = ordered
            .categories
            .into_iter()
            .map(|category| (category.id.clone(), category))
            .collect();
        let mut categories: Vec<SidebarCategory> = ordered
            .order
            .iter()
            .filter_map(|id| by_id.remove(id))
            .collect();
        // Categories missing from `order` go last, by sort order.
        let mut rest: Vec<_> = by_id.into_values().collect();
        rest.sort_by_key(|category| category.sort_order);
        categories.extend(rest);
        self.categories.insert(team, categories);
    }

    pub fn set_roles(&mut self, roles: Vec<Role>) {
        self.roles = roles
            .into_iter()
            .map(|role| (role.name.clone(), role))
            .collect();
    }

    /// Adds or replaces users; one that is already known as it is changes nothing (opening a
    /// channel fetches its members, mostly known).
    pub fn add_users(&mut self, users: Vec<User>) -> Vec<StoreDelta> {
        users
            .into_iter()
            .filter_map(|user| {
                if self
                    .users
                    .get(&user.id)
                    .is_some_and(|known| **known == user)
                {
                    return None;
                }
                let id = user.id.clone();
                self.users.insert(id.clone(), Arc::new(user));
                Some(StoreDelta::UserChanged(id))
            })
            .collect()
    }

    pub fn set_statuses(&mut self, statuses: Vec<Status>) -> Vec<StoreDelta> {
        statuses
            .into_iter()
            .map(|status| {
                let id = status.user_id.clone();
                self.statuses.insert(id.clone(), status);
                StoreDelta::StatusChanged(id)
            })
            .collect()
    }

    /// A channel's member and pinned counts, fetched when it is opened (not cached).
    pub fn set_channel_stats(&mut self, stats: ChannelStats) -> Vec<StoreDelta> {
        let id = stats.channel_id.clone();
        if self.channel_stats.get(&id) == Some(&stats) {
            return Vec::new();
        }
        self.channel_stats.insert(id.clone(), stats);
        vec![StoreDelta::ChannelChanged(id)]
    }

    /// A channel's members (the first page of them).
    pub fn set_channel_users(&mut self, channel: ChannelId, users: Vec<User>) -> Vec<StoreDelta> {
        let ids = users.iter().map(|user| user.id.clone()).collect();
        let mut deltas = self.add_users(users);
        self.channel_users.insert(channel.clone(), ids);
        deltas.push(StoreDelta::ChannelChanged(channel));
        deltas
    }

    /// A channel's pinned posts. They are stored without joining the timeline's ranges (they
    /// may be far older than what is loaded).
    /// Recent mentions or saved posts from the server: the posts are stored (newer copies
    /// win), the list keeps their order.
    pub fn set_post_list(&mut self, mentions: bool, list: &PostList) -> Vec<StoreDelta> {
        let mut changed = Vec::new();
        for post in list.ordered() {
            if self
                .posts
                .get(&post.id)
                .is_none_or(|old| old.update_at < post.update_at)
            {
                self.posts.insert(post.id.clone(), Arc::new(post.clone()));
                changed.push(post.id.clone());
            }
        }
        let ids = list.ordered().map(|post| post.id.clone()).collect();
        if mentions {
            self.mentions = Some(ids);
        } else {
            self.saved = Some(ids);
        }
        let mut deltas = vec![StoreDelta::ActivityChanged];
        if !changed.is_empty() {
            deltas.insert(0, StoreDelta::PostsChanged(changed));
        }
        deltas
    }

    /// The server's matches of a History search (only the chat's posts are kept; their posts
    /// are stored, newer copies winning). Earlier queries of the chat are forgotten.
    pub fn set_server_search(
        &mut self,
        channel: ChannelId,
        query: String,
        result: Result<PostList, String>,
    ) -> Vec<StoreDelta> {
        let mut deltas = Vec::new();
        let result = result.map(|list| {
            let mut changed = Vec::new();
            let mut ids = Vec::new();
            for post in list
                .ordered()
                .filter(|post| post.channel_id == channel && !post.is_deleted())
            {
                ids.push(post.id.clone());
                if self
                    .posts
                    .get(&post.id)
                    .is_none_or(|old| old.update_at < post.update_at)
                {
                    self.posts.insert(post.id.clone(), Arc::new(post.clone()));
                    changed.push(post.id.clone());
                }
            }
            if !changed.is_empty() {
                deltas.push(StoreDelta::PostsChanged(changed));
            }
            ids
        });
        self.server_search.retain(|(known, _), _| *known != channel);
        self.server_search.insert((channel.clone(), query), result);
        deltas.push(StoreDelta::ServerSearchChanged(channel));
        deltas
    }

    pub fn set_scheduled(
        &mut self,
        team: TeamId,
        mut posts: Vec<mm_model::ScheduledPost>,
    ) -> Vec<StoreDelta> {
        posts.sort_by_key(|post| post.scheduled_at);
        self.scheduled.insert(team, posts);
        vec![StoreDelta::ActivityChanged]
    }

    /// A scheduled post created or changed (by me here, or as the server's event says): put in
    /// the loaded lists of the teams it belongs to, its channel's or, for a DM or GM, all.
    pub fn upsert_scheduled(&mut self, post: &mm_model::ScheduledPost) -> Vec<StoreDelta> {
        let team = self
            .channels
            .get(&post.channel_id)
            .map(|channel| channel.team_id.clone())
            .unwrap_or_default();
        let mut changed = false;
        for (list_team, posts) in &mut self.scheduled {
            if !team.is_empty() && *list_team != team {
                continue;
            }
            posts.retain(|known| known.id != post.id);
            posts.push(post.clone());
            posts.sort_by_key(|post| post.scheduled_at);
            changed = true;
        }
        if changed {
            vec![StoreDelta::ActivityChanged]
        } else {
            Vec::new()
        }
    }

    /// A scheduled post sent or deleted: out of the loaded lists.
    pub fn remove_scheduled(&mut self, id: &str) -> Vec<StoreDelta> {
        let mut changed = false;
        for posts in self.scheduled.values_mut() {
            let before = posts.len();
            posts.retain(|post| post.id != id);
            changed |= posts.len() != before;
        }
        if changed {
            vec![StoreDelta::ActivityChanged]
        } else {
            Vec::new()
        }
    }

    /// My scheduled posts waiting in a chat (`root` empty) or in a thread, the soonest first,
    /// without the ones that failed: what the composer's line counts
    /// (`showChannelOrThreadScheduledPostIndicator`).
    pub fn scheduled_in(
        &self,
        channel: &ChannelId,
        root: &PostId,
    ) -> Vec<&mm_model::ScheduledPost> {
        let mut posts: Vec<&mm_model::ScheduledPost> = Vec::new();
        for post in self.scheduled.values().flatten() {
            let here = post.channel_id == *channel && post.root_id == *root;
            // a DM's post is in every team's list
            if here && post.error_code.is_empty() && !posts.iter().any(|known| known.id == post.id)
            {
                posts.push(post);
            }
        }
        posts.sort_by_key(|post| post.scheduled_at);
        posts
    }

    /// Weekly scheduled posts are offered (`isRecurringScheduledPostsEnabled`): scheduled
    /// posts with the server's `RecurringScheduledPosts` feature flag.
    pub fn recurring_scheduled_posts_enabled(&self) -> bool {
        self.scheduled_posts_enabled()
            && self.config.get("FeatureFlagRecurringScheduledPosts") == Some("true")
    }

    /// Scheduled posts are offered (`isScheduledPostsEnabled`): on in the config and the
    /// server licensed (the API refuses them otherwise).
    pub fn scheduled_posts_enabled(&self) -> bool {
        self.config.get("ScheduledPosts") == Some("true")
            && self.license.get("IsLicensed") == Some("true")
    }

    /// Channel bookmarks are offered: the server is licensed (`getIsChannelBookmarksEnabled`;
    /// the API answers 501 otherwise).
    pub fn bookmarks_enabled(&self) -> bool {
        self.license.get("IsLicensed") == Some("true")
    }

    /// A chat's bookmarks as loaded: in their order, deleted ones left out.
    pub fn set_bookmarks(
        &mut self,
        channel: ChannelId,
        mut list: Vec<ChannelBookmark>,
    ) -> Vec<StoreDelta> {
        list.retain(|bookmark| bookmark.delete_at == 0);
        list.sort_by_key(|bookmark| (bookmark.sort_order, bookmark.create_at));
        self.bookmarks.insert(channel.clone(), list);
        vec![StoreDelta::BookmarksChanged(channel)]
    }

    /// A bookmark made or changed (a deleted one is removed), in a chat whose list is
    /// loaded; others are read when their list is.
    pub fn put_bookmark(&mut self, bookmark: &ChannelBookmark) -> Vec<StoreDelta> {
        let channel = bookmark.channel_id.clone();
        let Some(list) = self.bookmarks.get_mut(&channel) else {
            return Vec::new();
        };
        list.retain(|known| known.id != bookmark.id);
        if bookmark.delete_at == 0 {
            list.push(bookmark.clone());
            list.sort_by_key(|bookmark| (bookmark.sort_order, bookmark.create_at));
        }
        vec![StoreDelta::BookmarksChanged(channel)]
    }

    pub fn remove_bookmark(&mut self, channel: &ChannelId, id: &str) -> Vec<StoreDelta> {
        let Some(list) = self.bookmarks.get_mut(channel) else {
            return Vec::new();
        };
        let before = list.len();
        list.retain(|known| known.id != id);
        if list.len() == before {
            return Vec::new();
        }
        vec![StoreDelta::BookmarksChanged(channel.clone())]
    }

    /// Whether I may add, edit, delete or reorder a chat's bookmarks
    /// (`getHaveIChannelBookmarkPermission`): any member of a DM or GM; in a channel, the
    /// role permission (`add_bookmark_public_channel`, …); never in an archived channel.
    pub fn bookmark_permission(&self, channel: &ChannelId, action: BookmarkAction) -> bool {
        let Some(info) = self.channels.get(channel) else {
            return false;
        };
        if info.delete_at != 0 {
            return false;
        }
        let kind = match info.channel_type {
            ChannelType::Direct | ChannelType::Group => {
                return self.channel_members.contains_key(channel);
            }
            ChannelType::Open => "public",
            ChannelType::Private => "private",
            ChannelType::Other(_) => return false,
        };
        let verb = match action {
            BookmarkAction::Add => "add",
            BookmarkAction::Edit => "edit",
            BookmarkAction::Delete => "delete",
            BookmarkAction::Order => "order",
        };
        self.has_channel_permission(channel, &format!("{verb}_bookmark_{kind}_channel"))
    }

    /// The keys the recent mentions search looks for (`mentionKeysForTypes` over
    /// `getCurrentUserMentionKeys`): my custom keys, my first name if it counts, and
    /// `@username`; never `@channel`, `@all` or `@here`.
    pub fn mention_search_keys(&self) -> Vec<String> {
        let Some(me) = self.users.get(&self.me) else {
            return Vec::new();
        };
        let props = &me.notify_props;
        let mut keys: Vec<String> = props
            .get("mention_keys")
            .map(|keys| {
                keys.split(',')
                    .map(str::trim)
                    .filter(|key| !key.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if props.get("first_name").map(String::as_str) == Some("true") && !me.first_name.is_empty()
        {
            keys.push(me.first_name.clone());
        }
        let username = format!("@{}", me.username);
        if !keys.contains(&username) {
            keys.push(username.clone());
        }
        keys.retain(|key| !["@channel", "@all", "@here"].contains(&key.as_str()));
        // The username first, as the webapp's "direct" keys come first.
        keys.sort_by_key(|key| *key != username);
        keys.dedup();
        keys
    }

    /// A post's earlier versions (`None`: they couldn't be loaded).
    pub fn set_edit_history(
        &mut self,
        post: PostId,
        versions: Option<Vec<Post>>,
    ) -> Vec<StoreDelta> {
        self.edit_history.insert(post.clone(), versions);
        vec![StoreDelta::EditHistoryChanged(post)]
    }

    pub fn set_pinned(&mut self, channel: ChannelId, list: &PostList) -> Vec<StoreDelta> {
        let mut changed = Vec::new();
        for post in list.ordered() {
            let newer = self
                .posts
                .get(&post.id)
                .is_none_or(|old| old.update_at < post.update_at);
            if newer {
                self.posts.insert(post.id.clone(), Arc::new(post.clone()));
                changed.push(post.id.clone());
            }
        }
        self.pinned.insert(channel.clone(), list.order.clone());
        let mut deltas = Vec::new();
        if !changed.is_empty() {
            deltas.push(StoreDelta::PostsChanged(changed));
        }
        deltas.push(StoreDelta::ChannelChanged(channel));
        deltas
    }

    /// The channel's pinned posts, newest first: those loaded with [`Store::set_pinned`] that
    /// are still pinned, and any other loaded post pinned since.
    pub fn pinned_posts(&self, channel: &ChannelId) -> Vec<Arc<Post>> {
        let mut posts: Vec<Arc<Post>> = self
            .posts
            .values()
            .filter(|post| post.channel_id == *channel && post.is_pinned && !post.is_deleted())
            .cloned()
            .collect();
        posts.sort_by_key(|post| std::cmp::Reverse(post.create_at));
        posts
    }

    /// Sets some of my notification settings (`notify_props`); the others stay.
    pub fn set_my_notify_props(&mut self, props: &[(String, String)]) -> Vec<StoreDelta> {
        let me = self.me.clone();
        let Some(user) = self.users.get_mut(&me) else {
            return Vec::new();
        };
        let user = Arc::make_mut(user);
        for (key, value) in props {
            user.notify_props.insert(key.clone(), value.clone());
        }
        vec![StoreDelta::UserChanged(me)]
    }

    /// Sets my timezone (`useAutomaticTimezone`, `automaticTimezone`, `manualTimezone`).
    pub fn set_my_timezone(&mut self, timezone: HashMap<String, String>) -> Vec<StoreDelta> {
        let me = self.me.clone();
        let Some(user) = self.users.get_mut(&me) else {
            return Vec::new();
        };
        Arc::make_mut(user).timezone = timezone;
        vec![StoreDelta::UserChanged(me)]
    }

    /// Sets some of my notification settings for a channel; the others stay.
    pub fn set_channel_notify_props(
        &mut self,
        channel: &ChannelId,
        props: &[(String, String)],
    ) -> Vec<StoreDelta> {
        let Some(member) = self.channel_members.get_mut(channel) else {
            return Vec::new();
        };
        for (key, value) in props {
            member.notify_props.insert(key.clone(), value.clone());
        }
        vec![StoreDelta::MemberChanged(channel.clone())]
    }

    /// Mutes or unmutes a channel for me (`mark_unread`: `mention` or `all`).
    pub fn set_muted(&mut self, channel: &ChannelId, muted: bool) -> Vec<StoreDelta> {
        let Some(member) = self.channel_members.get_mut(channel) else {
            return Vec::new();
        };
        member.notify_props.insert(
            "mark_unread".to_owned(),
            if muted { "mention" } else { "all" }.to_owned(),
        );
        vec![StoreDelta::MemberChanged(channel.clone())]
    }

    /// Moves a channel into a category of a team, at its top, as the webapp's
    /// `addChannelToCategory`; the categories changed, to save on the server.
    pub fn move_to_category(
        &mut self,
        team: &TeamId,
        channel: &ChannelId,
        category: &mm_model::CategoryId,
    ) -> Vec<SidebarCategory> {
        let Some(categories) = self.categories.get_mut(team) else {
            return Vec::new();
        };
        if !categories.iter().any(|c| c.id == *category) {
            return Vec::new();
        }
        let mut changed = Vec::new();
        for entry in categories.iter_mut() {
            if entry.id == *category {
                if !entry.channel_ids.contains(channel) {
                    entry.channel_ids.insert(0, channel.clone());
                    changed.push(entry.clone());
                }
            } else if let Some(position) = entry.channel_ids.iter().position(|c| c == channel) {
                entry.channel_ids.remove(position);
                changed.push(entry.clone());
            }
        }
        changed
    }

    pub fn add_emoji(&mut self, emoji: Vec<Emoji>) {
        for emoji in emoji {
            self.emoji.insert(emoji.name.clone(), emoji);
        }
    }

    /// Adds a page of a channel's posts. Under CRT the server returns root posts only (and
    /// the roots of included replies in `posts`); replies found in the page also go to their
    /// thread.
    pub fn add_posts(
        &mut self,
        channel: &ChannelId,
        list: &PostList,
        request: PageRequest,
    ) -> Vec<StoreDelta> {
        let mut changed = Vec::new();
        for post in list.posts.values() {
            changed.push(post.id.clone());
            self.posts.insert(post.id.clone(), Arc::new(post.clone()));
        }
        let crt = self.crt_enabled();
        let keys: Vec<Key> = list
            .ordered()
            .filter(|post| post.channel_id == *channel && !post.is_deleted())
            .filter(|post| !crt || post.is_root())
            .map(|post| (post.create_at, post.id.clone()))
            .collect();
        for post in list.ordered().filter(|post| !post.is_root()) {
            self.threads
                .entry(post.root_id.clone())
                .or_default()
                .insert_live((post.create_at, post.id.clone()));
        }
        let timeline = self.timelines.entry(channel.clone()).or_default();
        let anchor = match &request {
            PageRequest::Before(id) | PageRequest::After(id) => Some(id),
            _ => None,
        };
        let adjacent: Vec<Key> = anchor
            .into_iter()
            .chain([&list.prev_post_id, &list.next_post_id])
            .filter_map(|id| timeline.key_of(id))
            .collect();
        match request {
            PageRequest::Since { complete } => {
                // Edits are already applied (the posts map). New posts join the timeline only
                // when the reply is complete; otherwise the engine loads the newest page next,
                // which leaves a hole to backfill.
                if complete {
                    timeline.insert_since(keys);
                }
                for post in list.posts.values().filter(|post| post.is_deleted()) {
                    timeline.remove(&post.id);
                }
            }
            PageRequest::Newest
            | PageRequest::Before(_)
            | PageRequest::After(_)
            | PageRequest::AroundUnread
            | PageRequest::Around => {
                timeline.insert_page(Page {
                    keys,
                    reaches_newest: list.next_post_id.is_empty()
                        && !matches!(request, PageRequest::Before(_)),
                    reaches_start: list.prev_post_id.is_empty()
                        && !matches!(request, PageRequest::After(_)),
                    adjacent,
                });
            }
        }
        vec![
            StoreDelta::PostsChanged(changed),
            StoreDelta::TimelineChanged(channel.clone()),
        ]
    }

    /// Adds a whole thread (`GET /posts/{root}/thread`).
    pub fn add_thread(&mut self, root: &PostId, list: &PostList) -> Vec<StoreDelta> {
        let mut changed = Vec::new();
        let mut replies = Timeline::new();
        let keys = list
            .posts
            .values()
            .filter(|post| post.root_id == *root && !post.is_deleted())
            .map(|post| (post.create_at, post.id.clone()))
            .collect();
        replies.insert_page(Page {
            keys,
            reaches_newest: true,
            reaches_start: true,
            adjacent: Vec::new(),
        });
        for post in list.posts.values() {
            changed.push(post.id.clone());
            self.posts.insert(post.id.clone(), Arc::new(post.clone()));
        }
        self.threads.insert(root.clone(), replies);
        vec![
            StoreDelta::PostsChanged(changed),
            StoreDelta::ThreadChanged(root.clone()),
        ]
    }

    /// Followed threads of a team (`GET /users/{id}/teams/{team}/threads`): their states and
    /// the team's totals.
    pub fn set_threads(&mut self, team: &TeamId, list: ThreadList) -> Vec<StoreDelta> {
        self.thread_counts.insert(
            team.clone(),
            ThreadCounts {
                unread_threads: list.total_unread_threads,
                mentions: list.total_unread_mentions,
                urgent_mentions: list.total_unread_urgent_mentions,
            },
        );
        let mut changed = Vec::new();
        for mut thread in list.threads {
            if let Some(root) = self.put_thread_root(&mut thread) {
                changed.push(root);
            }
            self.thread_states.insert(thread.id.clone(), thread);
        }
        vec![
            StoreDelta::PostsChanged(changed),
            StoreDelta::ThreadCountsChanged(team.clone()),
        ]
    }

    /// Takes a thread's copy of its root post (from the threads list or `thread_updated`).
    /// That copy has no reply count (the thread carries it) and may lack metadata, so a root
    /// already known only takes the thread's reply count, last reply and participants.
    pub(crate) fn put_thread_root(&mut self, thread: &mut ThreadResponse) -> Option<PostId> {
        let mut post = thread.post.take()?;
        match self.posts.get_mut(&post.id) {
            Some(known) => {
                let known = Arc::make_mut(known);
                known.reply_count = thread.reply_count;
                known.last_reply_at = thread.last_reply_at;
                if !thread.participants.is_empty() {
                    known.participants = thread.participants.clone();
                }
            }
            None => {
                post.reply_count = thread.reply_count;
                post.last_reply_at = thread.last_reply_at;
                post.participants = thread.participants.clone();
                self.posts.insert(post.id.clone(), Arc::new(post));
            }
        }
        Some(thread.id.clone())
    }

    // ---- derived views ----

    pub fn preference(&self, category: &str, name: &str) -> Option<&str> {
        self.preferences
            .get(&(category.to_owned(), name.to_owned()))
            .map(String::as_str)
    }

    /// Collapsed Reply Threads (WebApp.md §10.3).
    pub fn crt_enabled(&self) -> bool {
        self.config
            .collapsed_threads()
            .is_enabled(self.preference(keys::DISPLAY_SETTINGS, keys::COLLAPSED_REPLY_THREADS))
    }

    pub fn crt_setting(&self) -> CollapsedThreads {
        self.config.collapsed_threads()
    }

    pub fn channel_unread(&self, channel: &ChannelId) -> Option<ChannelUnread> {
        Some(ChannelUnread::compute(
            self.channels.get(channel)?,
            self.channel_members.get(channel)?,
            self.crt_enabled(),
        ))
    }

    /// A team's badge: its non-archived channels, plus followed threads under CRT.
    pub fn team_unread(&self, team: &TeamId) -> TeamUnread {
        let mut unread = self.sum_channels(|channel| channel.team_id == *team);
        if self.crt_enabled()
            && let Some(threads) = self.thread_counts.get(team)
        {
            unread.threads = threads.unread_threads;
            unread.thread_mentions = threads.mentions;
            unread.thread_urgent_mentions = threads.urgent_mentions;
        }
        unread
    }

    /// The app's unread mark (`getUnreadStatus`): mentions and unread messages of every chat
    /// that isn't muted or archived (or a DM with a deactivated user), in all teams; under CRT
    /// the channels' root counts plus every team's followed threads.
    pub fn app_unread(&self) -> AppUnread {
        let crt = self.crt_enabled();
        let mut app = AppUnread::default();
        for (id, member) in &self.channel_members {
            let Some(channel) = self.channels.get(id) else {
                continue;
            };
            let gone_partner = channel.channel_type == ChannelType::Direct
                && dm_partner(&channel.name, &self.me)
                    .and_then(|partner| self.users.get(&partner))
                    .is_some_and(|partner| partner.delete_at != 0);
            if channel.is_deleted() || gone_partner || member.is_muted() {
                continue;
            }
            let unread = ChannelUnread::compute(channel, member, crt);
            app.mentions += unread.mentions;
            app.unread |= unread.messages > 0;
        }
        if crt {
            for threads in self.thread_counts.values() {
                app.mentions += threads.mentions;
                app.unread |= threads.unread_threads > 0;
            }
        }
        app.unread |= app.mentions > 0;
        app
    }

    /// DMs and GMs (they belong to no team and count on every team's view).
    pub fn direct_unread(&self) -> TeamUnread {
        self.sum_channels(|channel| channel.channel_type.is_direct_or_group())
    }

    fn sum_channels(&self, filter: impl Fn(&Channel) -> bool) -> TeamUnread {
        let crt = self.crt_enabled();
        let mut sum = TeamUnread::default();
        for (id, member) in &self.channel_members {
            if let Some(channel) = self.channels.get(id)
                && !channel.is_deleted()
                && filter(channel)
            {
                sum.add_channel(ChannelUnread::compute(channel, member, crt));
            }
        }
        sum
    }

    /// My channels in a team (or DMs/GMs for an empty team id), archived ones included.
    pub fn channels_in_team<'a>(
        &'a self,
        team: &'a TeamId,
    ) -> impl Iterator<Item = &'a Arc<Channel>> + 'a {
        self.channels.values().filter(move |channel| {
            channel.team_id == *team && self.channel_members.contains_key(&channel.id)
        })
    }

    /// The name format for other users (`getTeammateNameDisplaySetting`).
    pub fn name_format(&self) -> NameFormat {
        let locked = self.license.bool("LockTeammateNameDisplay")
            && self.config.bool("LockTeammateNameDisplay");
        match self.preference(keys::DISPLAY_SETTINGS, keys::NAME_FORMAT) {
            Some(value) if !locked => NameFormat::parse(value),
            _ => NameFormat::parse(self.config.get("TeammateNameDisplay").unwrap_or("")),
        }
    }

    /// A user's display name, or `None` when the profile isn't loaded.
    pub fn user_name(&self, user: &UserId) -> Option<String> {
        Some(self.name_format().display(self.users.get(user)?))
    }

    /// A channel's name for the sidebar and tabs: the partner for a DM (the self-DM shows my
    /// name), the members other than me for a GM, else the channel's display name.
    pub fn channel_name(&self, channel: &ChannelId) -> Option<String> {
        let channel = self.channels.get(channel)?;
        Some(match channel.channel_type {
            ChannelType::Direct => {
                let partner = dm_partner(&channel.name, &self.me)?;
                self.user_name(&partner)
                    .unwrap_or_else(|| partner.to_string())
            }
            ChannelType::Group => {
                // The server's display name lists every member's username, sorted.
                let my_username = self.users.get(&self.me).map(|me| me.username.as_str());
                let by_username: HashMap<&str, &User> = self
                    .users
                    .values()
                    .map(|user| (user.username.as_str(), user.as_ref()))
                    .collect();
                let format = self.name_format();
                let mut names: Vec<String> = channel
                    .display_name
                    .split(',')
                    .map(str::trim)
                    .filter(|username| !username.is_empty() && Some(*username) != my_username)
                    .map(|username| {
                        by_username
                            .get(username)
                            .map_or_else(|| username.to_owned(), |user| format.display(user))
                    })
                    .collect();
                names.sort_by(|a, b| crate::sidebar::compare_names(a, b));
                names.join(", ")
            }
            _ => channel.display_name.clone(),
        })
    }

    /// The posts shown in a channel, newest first; `None` marks a hole.
    pub fn timeline_posts(&self, channel: &ChannelId) -> Vec<Option<&Arc<Post>>> {
        self.timelines
            .get(channel)
            .map_or_else(Vec::new, |timeline| {
                timeline
                    .items()
                    .into_iter()
                    .map(|id| id.and_then(|id| self.posts.get(id)))
                    .collect()
            })
    }

    /// Whether I may do something in a channel: system, team and channel roles together
    /// (`haveIChannelPermission`, WebApp.md §16). Roles must be loaded.
    pub fn has_channel_permission(&self, channel: &ChannelId, permission: &str) -> bool {
        let mut role_names: Vec<&str> = Vec::new();
        if let Some(me) = self.users.get(&self.me) {
            role_names.extend(me.role_names());
        }
        if let Some(channel) = self.channels.get(channel)
            && let Some(team) = self.team_members.get(&channel.team_id)
        {
            role_names.extend(team.roles.split_whitespace());
        }
        if let Some(member) = self.channel_members.get(channel) {
            role_names.extend(member.roles.split_whitespace());
        }
        role_names
            .iter()
            .filter_map(|name| self.roles.get(*name))
            .any(|role| role.has_permission(permission))
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
