// SPDX-License-Identifier: AGPL-3.0-only
// Layout modelled on warp-terminal `app/src/workspace/view/session_history.rs` @ 5bb7bcc6a
// (search field and toggle bar over date groups of one-line rows); the code is new.

//! The tool panel's History tab (MatterLite.md §10.8, MatterLite-Sense.md §6): the active
//! chat's **Outline**, oldest at the top: its episodes grouped by month (a one-segment episode
//! by its title, a longer one by its topic with its segments below), or, before the chat is
//! analysed, its days. The newest month is open; what the user opens or closes is kept per
//! chat. The row holding the timeline's top message is highlighted and kept in view; a click
//! shows a row's first message in the chat.
//!
//! The search field matches messages (💬: text, file names and authors; plain queries through
//! the cache's word index plus a literal scan, regex and case-sensitive ones by scanning) and
//! topics and dates (◆: segment titles, topic names, typed dates). Topics and days with
//! matches show, with the matching messages as their children; "Filter the chat" makes the
//! chat show only the matching messages. "Search older on server" (or Enter with no local
//! match while older history isn't here) runs the query on the server, in the chat; its
//! matches join the Outline, marked "server". Regex and case-sensitive queries can't (the
//! server's search is word-based).
//!
//! The focus bar picks a topic focus (shared with the timeline and MapWrap through the
//! session) and steps through its segments; the footer says what part of the history is here
//! and what the analysis is.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use chrono::Datelike as _;
use diesel::sqlite::SqliteConnection;
use ml_editor::NavigationKey;
use ml_workspace::{
    Matcher, SearchBarEvent, SearchBarOptions, SearchBarView, ToggleGroup, ToggleSpec,
};
use mm_model::{ChannelId, PostId};
use mm_sense::ChatSense;
use mm_store::StoreDelta;
use mm_sync::Command;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::elements::{
    ChildAnchor, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Dismiss, Empty,
    Expanded, Flex, Hoverable, MainAxisSize, MouseStateHandle, OffsetPositioning, ParentElement,
    PositionedElementAnchor, PositionedElementOffsetBounds, Rect, SavePosition, ScrollStateHandle,
    Scrollable, ScrollableElement as _, Shrinkable, Stack, Text, UniformList, UniformListState,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::chats_view::{fade, icon};
use crate::history;
use crate::map_wrap::{is_dark, topic_color};
use crate::message::Palette;
use crate::outline::{self, Entry, Month, OpenMonths, TopicFocus};
use crate::session::{Session, SessionEvent};
use crate::timeline::{ChatLookup, Clock};

const LINE_HEIGHT: f32 = 26.;
const TIME_WIDTH: f32 = 64.;
const AUTHOR_WIDTH: f32 = 84.;
/// A topic row's day and time: "24 10:02".
const WHEN_WIDTH: f32 = 72.;
/// A segment row's title under its episode's: past the dot and a little more.
const TOPIC_INDENT: f32 = 26.;
/// Characters kept of a message for its line.
const EXCERPT_CHARS: usize = 200;
/// Word-index hits read per query.
const FTS_LIMIT: i64 = 2000;
const MESSAGES_TOGGLE: &str = "messages";
const TOPICS_TOGGLE: &str = "topics";
const FILTER_TOGGLE: &str = "filter_chat";
/// The saved position of the focus button (the focus menu opens under it).
const FOCUS_POSITION: &str = "ml_chat:history:focus";
const FOCUS_MENU_WIDTH: f32 = 300.;
const FOCUS_MENU_HEIGHT: f32 = 360.;

/// What the chat shows while "Filter the chat" is on.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatFilter {
    pub channel: ChannelId,
    pub ids: Arc<HashSet<PostId>>,
    pub query: String,
    /// Messages loaded in the chat.
    pub total: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HistoryEvent {
    ShowPost(PostId),
    Filter(Option<ChatFilter>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum HistoryAction {
    ToggleMonth(Month),
    /// A click on line `line`: shows its post in the chat, and the line is the current one.
    Show {
        post: PostId,
        line: usize,
    },
    LoadOlder,
    SearchServer,
    /// The focus menu.
    ToggleFocusMenu,
    CloseFocusMenu,
    SetFocus(Option<TopicFocus>),
    /// The previous or next segment of the focus.
    Step {
        forward: bool,
    },
    Reanalyse,
}

/// Where the server pass of a query stands.
#[derive(Clone, Debug, PartialEq)]
enum Server {
    /// "Search older on server".
    Offer,
    Searching,
    /// Matches found on the server (also those already here).
    Found(usize),
    Failed(String),
    /// Regex or case-sensitive matching.
    Unavailable,
}

#[derive(Clone, Debug)]
enum Line {
    Month {
        month: Month,
        count: usize,
        matches: Option<usize>,
        open: bool,
    },
    Topic(Box<TopicLine>),
    Day {
        post: PostId,
        label: String,
        count: usize,
        matches: Option<usize>,
    },
    Post(Box<PostLine>),
    LoadOlder,
    Note(String),
    Server(Server),
}

#[derive(Clone, Debug)]
struct TopicLine {
    post: PostId,
    /// "24 10:02".
    when: String,
    title: String,
    colour: usize,
    corrected: bool,
    child: bool,
    matches: Option<usize>,
}

#[derive(Clone, Debug)]
struct PostLine {
    id: PostId,
    time: String,
    author: String,
    excerpt: String,
    files: usize,
    pinned: bool,
    system: bool,
    /// Found by the server search, not in the loaded history.
    from_server: bool,
    /// Under a topic or day (1) or a segment of a longer episode (2).
    depth: u8,
}

impl Line {
    /// The post a click on the line shows.
    fn post(&self) -> Option<&PostId> {
        match self {
            Line::Topic(topic) => Some(&topic.post),
            Line::Day { post, .. } => Some(post),
            Line::Post(post) => Some(&post.id),
            _ => None,
        }
    }
}

/// An entry of the focus menu: the focus it sets and how it reads.
#[derive(Clone, Debug)]
struct FocusItem {
    focus: Option<TopicFocus>,
    label: String,
    /// Indented under its broad topic.
    child: bool,
    colour: Option<usize>,
}

pub struct HistoryPane {
    search: ViewHandle<SearchBarView>,
    channel: Option<ChannelId>,
    lines: Rc<Vec<Line>>,
    /// Each line's Outline entry (a placeholder for the other lines).
    entries: Vec<Entry>,
    /// Lines outside the topic focus, drawn faint.
    dim: Rc<Vec<bool>>,
    footer: String,
    /// "Sense: no model · 37 segments".
    sense_footer: String,
    open: HashMap<ChannelId, OpenMonths>,
    /// Matches of the current message query in the current chat; `None` without one.
    matches: Option<Arc<HashSet<PostId>>>,
    /// Messages loaded in the current chat.
    total: usize,
    selected: Option<PostId>,
    /// The timeline's top message, and the line holding it.
    current_post: Option<PostId>,
    current: Option<usize>,
    /// The line clicked for `current_post`: it stays the current line (a topic's heading and
    /// its first segment, or a matching message, share their post with other lines).
    chosen: Option<usize>,
    /// The chat's analysis, focus and what the focus bar says.
    sense: Option<Arc<ChatSense>>,
    focus: Option<TopicFocus>,
    focus_summary: String,
    focus_items: Rc<Vec<FocusItem>>,
    focus_menu: bool,
    /// Scroll to the end at the next refresh (a chat just opened).
    to_bottom: bool,
    excerpts: RefCell<HashMap<PostId, (i64, String)>>,
    reader: Option<SqliteConnection>,
    sent_filter: Option<ChatFilter>,
    /// The (chat, query) whose server search is running.
    searching: Option<(ChannelId, String)>,
    list_state: UniformListState,
    scroll_state: ScrollStateHandle,
    mouse_states: Vec<MouseStateHandle>,
    focus_list_state: UniformListState,
    focus_scroll_state: ScrollStateHandle,
    focus_states: Vec<MouseStateHandle>,
    bar_states: [MouseStateHandle; 4],
}

impl HistoryPane {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let search = ctx.add_typed_action_view(|ctx| {
            SearchBarView::new(
                SearchBarOptions {
                    placeholder: "Search messages, topics and dates".into(),
                    query_options: true,
                    toggle_groups: vec![
                        ToggleGroup {
                            toggles: vec![
                                ToggleSpec {
                                    id: MESSAGES_TOGGLE,
                                    icon: Icon::MessageChatSquare,
                                    tooltip: "Match message text, authors and file names",
                                    on: true,
                                },
                                ToggleSpec {
                                    id: TOPICS_TOGGLE,
                                    icon: Icon::Hash,
                                    tooltip: "Match topic titles, topic names and dates",
                                    on: true,
                                },
                            ],
                            keep_one_on: true,
                        },
                        ToggleGroup {
                            toggles: vec![ToggleSpec {
                                id: FILTER_TOGGLE,
                                icon: Icon::FilterFunnel,
                                tooltip: "Show only matching messages in the chat",
                                on: false,
                            }],
                            keep_one_on: false,
                        },
                    ],
                },
                ctx,
            )
        });
        ctx.subscribe_to_view(&search, |me, _, event, ctx| match event {
            SearchBarEvent::QueryChanged | SearchBarEvent::Cleared => {
                me.selected = None;
                me.refresh(ctx);
            }
            SearchBarEvent::ToggleChanged { .. } => me.refresh(ctx),
            SearchBarEvent::Submit => {
                match me.selected.clone().or_else(|| me.first_post()) {
                    Some(post) => ctx.emit(HistoryEvent::ShowPost(post)),
                    // Nothing here: ask the server, when older history isn't here.
                    None if me
                        .lines
                        .iter()
                        .any(|line| matches!(line, Line::Server(Server::Offer)))
                        && me.lines.iter().any(|line| matches!(line, Line::LoadOlder)) =>
                    {
                        me.handle_action(&HistoryAction::SearchServer, ctx)
                    }
                    None => {}
                }
            }
            SearchBarEvent::Navigate(NavigationKey::Up) => me.step_selection(-1, ctx),
            SearchBarEvent::Navigate(NavigationKey::Down) => me.step_selection(1, ctx),
            _ => {}
        });
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&Session::handle(ctx), |me, _, event, ctx| match event {
            SessionEvent::Changed(deltas) => {
                if deltas.iter().any(|delta| me.affected_by(delta)) {
                    me.refresh(ctx);
                }
            }
            SessionEvent::Reloaded => me.refresh(ctx),
            SessionEvent::SenseUpdated(channel) | SessionEvent::FocusChanged(channel)
                if me.channel.as_ref() == Some(channel) =>
            {
                me.refresh(ctx)
            }
            _ => {}
        });
        Self {
            search,
            channel: None,
            lines: Rc::default(),
            entries: Vec::new(),
            dim: Rc::default(),
            footer: String::new(),
            sense_footer: String::new(),
            open: HashMap::new(),
            matches: None,
            total: 0,
            selected: None,
            current_post: None,
            current: None,
            chosen: None,
            sense: None,
            focus: None,
            focus_summary: String::new(),
            focus_items: Rc::default(),
            focus_menu: false,
            to_bottom: false,
            excerpts: RefCell::default(),
            reader: None,
            sent_filter: None,
            searching: None,
            list_state: UniformListState::new(),
            scroll_state: ScrollStateHandle::default(),
            mouse_states: Vec::new(),
            focus_list_state: UniformListState::new(),
            focus_scroll_state: ScrollStateHandle::default(),
            focus_states: Vec::new(),
            bar_states: Default::default(),
        }
    }

    pub fn set_channel(&mut self, channel: Option<ChannelId>, ctx: &mut ViewContext<Self>) {
        if channel != self.channel {
            self.channel = channel;
            self.selected = None;
            self.current_post = None;
            self.current = None;
            self.focus_menu = false;
            self.list_state = UniformListState::new();
            // The Outline opens at its end: the newest messages.
            self.to_bottom = true;
            self.refresh(ctx);
        }
    }

    /// The timeline's top message (`reveal`: "Open in History", which also opens its month
    /// and shows its row).
    pub fn set_current(&mut self, post: PostId, reveal: bool, ctx: &mut ViewContext<Self>) {
        if reveal {
            self.open_month_of(&post, ctx);
        }
        if self.current_post.as_ref() == Some(&post) && !reveal {
            return;
        }
        self.current_post = Some(post);
        self.chosen = None;
        let before = self.current;
        self.update_current(ctx);
        if (reveal || self.current != before)
            && let Some(line) = self.current
        {
            self.list_state.scroll_to(line);
        }
        ctx.notify();
    }

    /// "Show all" in the chat's filter banner.
    pub fn clear_filter(&mut self, ctx: &mut ViewContext<Self>) {
        self.search.update(ctx, |search, ctx| {
            search.set_toggle(FILTER_TOGGLE, false, ctx)
        });
        self.refresh(ctx);
    }

    fn affected_by(&self, delta: &StoreDelta) -> bool {
        match delta {
            StoreDelta::TimelineChanged(channel)
            | StoreDelta::ChannelChanged(channel)
            | StoreDelta::ServerSearchChanged(channel) => self.channel.as_ref() == Some(channel),
            StoreDelta::PostsChanged(_)
            | StoreDelta::PostsRemoved(_)
            | StoreDelta::UserChanged(_)
            | StoreDelta::NamesChanged
            | StoreDelta::PreferencesChanged => true,
            _ => false,
        }
    }

    fn first_post(&self) -> Option<PostId> {
        self.lines.iter().find_map(|line| line.post().cloned())
    }

    /// Up/Down in the search field move the selection through the lines that show a post.
    fn step_selection(&mut self, delta: isize, ctx: &mut ViewContext<Self>) {
        let posts: Vec<(usize, &PostId)> = self
            .lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| line.post().map(|post| (index, post)))
            .collect();
        if posts.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|selected| posts.iter().position(|(_, id)| *id == selected));
        let next = match current {
            None if delta > 0 => 0,
            None => posts.len() - 1,
            Some(current) => (current as isize + delta).clamp(0, posts.len() as isize - 1) as usize,
        };
        let (line, id) = posts[next];
        self.selected = Some(id.clone());
        self.list_state.scroll_to(line);
        ctx.notify();
    }

    /// The posts matching the query in the chat: the cache's word index for plain queries,
    /// and a scan of the loaded messages (literal substrings, authors, regex, case).
    fn find(
        &mut self,
        store: &mm_store::Store,
        channel: &ChannelId,
        posts: &[Arc<mm_model::Post>],
        matcher: &Matcher,
        query: &str,
        dir: Option<std::path::PathBuf>,
    ) -> HashSet<PostId> {
        let mut found = history::scan(store, posts, matcher);
        if matches!(matcher, Matcher::LiteralInsensitive(_)) {
            if self.reader.is_none()
                && let Some(dir) = dir
            {
                self.reader = mm_cache::open_reader(&dir.join("cache.sqlite"))
                    .map_err(|error| log::warn!("history search: {error}"))
                    .ok();
            }
            if let Some(reader) = &mut self.reader {
                match mm_cache::search(reader, query, Some(channel), FTS_LIMIT) {
                    Ok(hits) => {
                        let shown: HashSet<&PostId> = posts.iter().map(|post| &post.id).collect();
                        found.extend(
                            hits.into_iter()
                                .map(|hit| hit.post)
                                .filter(|id| shown.contains(id)),
                        );
                    }
                    Err(error) => log::warn!("history search: {error}"),
                }
            }
        }
        found
    }

    fn open_months(&mut self, channel: &ChannelId, ctx: &ViewContext<Self>) -> OpenMonths {
        if !self.open.contains_key(channel) {
            let saved = Session::as_ref(ctx)
                .active()
                .and_then(|active| active.ui_state(&open_key(channel)))
                .map(OpenMonths::from_json)
                .unwrap_or_default();
            self.open.insert(channel.clone(), saved);
        }
        self.open[channel].clone()
    }

    fn save_open(&mut self, channel: &ChannelId, open: OpenMonths, ctx: &mut ViewContext<Self>) {
        let json = open.to_json();
        self.open.insert(channel.clone(), open);
        let key = open_key(channel);
        Session::handle(ctx).update(ctx, |session, _| session.set_ui_state(&key, Some(json)));
    }

    /// Opens the month of `post` if it is closed ("Open in History").
    fn open_month_of(&mut self, post: &PostId, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let Some(month) = self.month_of(post, ctx) else {
            return;
        };
        let mut open = self.open_months(&channel, ctx);
        let newest = outline::newest_month(&self.entries);
        if !open.is_open(month, newest) {
            open.toggle(month, newest);
            self.save_open(&channel, open, ctx);
            self.refresh(ctx);
        }
    }

    fn month_of(&self, post: &PostId, ctx: &ViewContext<Self>) -> Option<Month> {
        let store = Session::as_ref(ctx).store()?.read().ok()?;
        let at = store.posts.get(post)?.create_at;
        Some(Month::of(Clock::of(&store).zone.date(at)))
    }

    /// The line holding the timeline's top message.
    fn update_current(&mut self, ctx: &ViewContext<Self>) {
        if let Some(line) = self.chosen
            && self.lines.get(line).and_then(Line::post) == self.current_post.as_ref()
        {
            self.current = Some(line);
            return;
        }
        self.chosen = None;
        self.current = None;
        let Some(post) = &self.current_post else {
            return;
        };
        let Some(store) = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
        else {
            return;
        };
        let Some(at) = store.posts.get(post).map(|post| post.create_at) else {
            return;
        };
        let clock = Clock::of(&store);
        drop(store);
        self.current =
            outline::current_line(&self.entries, self.sense.as_deref(), post, at, &clock);
    }

    fn refresh(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            self.lines = Rc::default();
            self.entries.clear();
            self.dim = Rc::default();
            self.footer.clear();
            self.sense_footer.clear();
            self.sense = None;
            self.update_filter(ctx);
            ctx.notify();
            return;
        };
        let open = self.open_months(&channel, ctx);
        let session = Session::as_ref(ctx);
        let dir = session
            .active()
            .map(|active| active.account_dir().to_owned());
        let sense = session
            .sense()
            .and_then(|sense| sense.read().ok()?.get(&channel).cloned());
        let focus = session
            .focus(&channel)
            .filter(|focus| sense.as_deref().is_some_and(|sense| focus.exists(sense)));
        let Some(shared) = session.store().cloned() else {
            return;
        };
        let Ok(store) = shared.read() else {
            return;
        };
        let search = self.search.as_ref(ctx);
        let matcher = search.matcher(ctx);
        let query = search.query(ctx);
        let messages_on = search.is_toggle_on(MESSAGES_TOGGLE);
        let topics_on = search.is_toggle_on(TOPICS_TOGGLE);
        let mut posts = history::messages(&store, &channel);
        self.total = posts.len();
        self.matches = match &matcher {
            Some(matcher) if messages_on => Some(Arc::new(
                self.find(&store, &channel, &posts, matcher, &query, dir),
            )),
            _ => None,
        };
        // The server pass: its matches join the local ones.
        let query_key = (channel.clone(), query.trim().to_owned());
        let plain = matches!(matcher, Some(Matcher::LiteralInsensitive(_)));
        let mut from_server: HashSet<PostId> = HashSet::new();
        let server = match (&self.matches, store.server_search.get(&query_key)) {
            (None, _) => None,
            (Some(_), _) if !plain => Some(Server::Unavailable),
            (Some(_), Some(Ok(ids))) => {
                if self.searching.as_ref() == Some(&query_key) {
                    self.searching = None;
                }
                let local: HashSet<PostId> = posts.iter().map(|post| post.id.clone()).collect();
                for id in ids {
                    if let Some(post) = store.posts.get(id) {
                        if !local.contains(id) {
                            from_server.insert(id.clone());
                            posts.push(post.clone());
                        }
                        if let Some(matches) = &mut self.matches {
                            Arc::make_mut(matches).insert(id.clone());
                        }
                    }
                }
                Some(Server::Found(ids.len()))
            }
            (Some(_), Some(Err(error))) => {
                if self.searching.as_ref() == Some(&query_key) {
                    self.searching = None;
                }
                Some(Server::Failed(error.clone()))
            }
            (Some(_), None) if self.searching.as_ref() == Some(&query_key) => {
                Some(Server::Searching)
            }
            (Some(_), None) => Some(Server::Offer),
        };
        // Oldest first.
        posts.sort_by_key(|post| (post.create_at, post.id.clone()));
        let clock = Clock::of(&store);
        let topic_fn;
        let topic_match: Option<&dyn Fn(&str) -> bool> = match &matcher {
            Some(matcher) if topics_on => {
                topic_fn = move |text: &str| matcher.is_match(text);
                Some(&topic_fn)
            }
            _ => None,
        };
        let entries = outline::outline(&outline::Input {
            posts: &posts,
            sense: sense.as_deref(),
            clock: &clock,
            matches: self.matches.as_deref(),
            topic_match,
            open: &open,
        });
        let by_id: HashMap<&PostId, &Arc<mm_model::Post>> =
            posts.iter().map(|post| (&post.id, post)).collect();
        let lookup = ChatLookup::new(&store, &channel, None);
        let mut lines = Vec::with_capacity(entries.len() + 3);
        let mut line_entries = Vec::with_capacity(entries.len() + 3);
        let placeholder = || Entry::Message {
            post: PostId::default(),
            depth: 0,
        };
        let timeline = store.timelines.get(&channel);
        let more_older = timeline.is_some_and(|timeline| {
            !timeline.is_known_empty()
                && !timeline.ranges().first().is_some_and(|range| range.start)
        });
        // Older history first: the Outline runs oldest to newest.
        if more_older {
            lines.push(Line::LoadOlder);
            line_entries.push(placeholder());
        }
        if let Some(server) = server {
            lines.push(Line::Server(server));
            line_entries.push(placeholder());
        }
        let searching = matcher.is_some();
        for entry in entries {
            let kept = entry.clone();
            lines.push(match entry {
                Entry::Month {
                    month,
                    count,
                    matches,
                    open,
                } => Line::Month {
                    month,
                    count,
                    matches,
                    open,
                },
                Entry::Topic {
                    post,
                    at,
                    title,
                    colour,
                    corrected,
                    child,
                    matches,
                    ..
                } => Line::Topic(Box::new(TopicLine {
                    post,
                    when: format!("{} {}", clock.zone.date(at).day(), clock.time(at)),
                    title,
                    colour,
                    corrected,
                    child,
                    matches,
                })),
                Entry::Day {
                    post,
                    label,
                    count,
                    matches,
                    ..
                } => Line::Day {
                    post,
                    label,
                    count,
                    matches,
                },
                Entry::Message { post, depth } => {
                    let Some(post) = by_id.get(&post) else {
                        continue;
                    };
                    let excerpt = {
                        let mut excerpts = self.excerpts.borrow_mut();
                        match excerpts.get(&post.id) {
                            Some((update_at, text)) if *update_at == post.update_at => text.clone(),
                            _ => {
                                let text = history::excerpt(
                                    &mm_render::render_post(post, &lookup.context()).plain_text(),
                                    EXCERPT_CHARS,
                                );
                                excerpts.insert(post.id.clone(), (post.update_at, text.clone()));
                                text
                            }
                        }
                    };
                    Line::Post(Box::new(PostLine {
                        id: post.id.clone(),
                        time: clock.time(post.create_at),
                        author: crate::timeline::author(&store, post).name,
                        excerpt,
                        files: post
                            .metadata
                            .as_ref()
                            .map_or(0, |metadata| metadata.files.len()),
                        pinned: post.is_pinned,
                        system: post.is_system(),
                        from_server: from_server.contains(&post.id),
                        depth,
                    }))
                }
            });
            line_entries.push(kept);
        }
        if !lines.iter().any(|line| line.post().is_some()) {
            line_entries.push(placeholder());
            lines.push(Line::Note(match (searching, timeline) {
                (true, _) => "No matches in the local history.".to_owned(),
                (false, None) => "Loading…".to_owned(),
                (false, Some(_)) => "No messages yet.".to_owned(),
            }));
        }
        let mut footer = history::coverage(&store, &channel, &clock).unwrap_or_default();
        match &self.matches {
            Some(ids) => footer.push_str(&format!(
                " · {} match{}",
                ids.len(),
                if ids.len() == 1 { "" } else { "es" }
            )),
            None => footer.push_str(&format!(
                " · {} message{}",
                self.total,
                if self.total == 1 { "" } else { "s" }
            )),
        }
        drop(store);
        self.sense_footer = match &sense {
            Some(sense) => format!(
                "Sense: {} · {} segment{}",
                level_name(sense.level),
                sense.segments.len(),
                if sense.segments.len() == 1 { "" } else { "s" }
            ),
            None if self.total > 0 => "Sense: not analysed yet".to_owned(),
            None => String::new(),
        };
        // Faint: rows outside the focus.
        let dim: Vec<bool> = lines
            .iter()
            .map(|line| match (line, &sense, focus) {
                (Line::Topic(topic), Some(sense), Some(focus)) => sense
                    .segment_of(&topic.post)
                    .is_some_and(|k| !focus_holds(sense, focus, k, topic.child)),
                (Line::Post(post), Some(sense), Some(focus)) => sense
                    .segment_of(&post.id)
                    .is_some_and(|k| !focus.contains(sense, k)),
                _ => false,
            })
            .collect();
        self.focus_summary = sense
            .as_deref()
            .map(|sense| outline::summary(sense, focus))
            .unwrap_or_default();
        self.focus_items = Rc::new(sense.as_deref().map(focus_items).unwrap_or_default());
        while self.focus_states.len() < self.focus_items.len() {
            self.focus_states.push(MouseStateHandle::default());
        }
        self.sense = sense;
        self.focus = focus;
        self.footer = footer;
        while self.mouse_states.len() < lines.len() {
            self.mouse_states.push(MouseStateHandle::default());
        }
        self.lines = Rc::new(lines);
        self.entries = line_entries;
        self.dim = Rc::new(dim);
        self.update_current(ctx);
        if std::mem::take(&mut self.to_bottom) {
            self.list_state
                .scroll_to(self.current.unwrap_or(self.lines.len().saturating_sub(1)));
        }
        self.update_filter(ctx);
        ctx.notify();
    }

    /// Tells the chat what to show when "Filter the chat" is on (only on changes).
    fn update_filter(&mut self, ctx: &mut ViewContext<Self>) {
        let on = self.search.as_ref(ctx).is_toggle_on(FILTER_TOGGLE);
        let filter = match (&self.channel, &self.matches) {
            (Some(channel), Some(ids)) if on => Some(ChatFilter {
                channel: channel.clone(),
                ids: ids.clone(),
                query: self.search.as_ref(ctx).query(ctx),
                total: self.total,
            }),
            _ => None,
        };
        if filter != self.sent_filter {
            self.sent_filter = filter.clone();
            ctx.emit(HistoryEvent::Filter(filter));
        }
    }

    fn render_list(&self, appearance: &Appearance) -> Box<dyn Element> {
        let lines = self.lines.clone();
        let dim = self.dim.clone();
        let mouse_states = self.mouse_states.clone();
        let selected = self.selected.clone();
        let current = self.current;
        let palette = Palette::of(appearance);
        let accent = appearance.theme().accent().into_solid();
        let dark = is_dark(appearance);
        let list = UniformList::new(self.list_state.clone(), lines.len(), move |range, _| {
            let lines = lines.clone();
            let dim = dim.clone();
            let mouse_states = mouse_states.clone();
            let selected = selected.clone();
            let palette = palette.clone();
            range.map(move |index| {
                render_line(
                    &lines[index],
                    mouse_states[index].clone(),
                    LineState {
                        index,
                        selected: selected.as_ref(),
                        current: current == Some(index),
                        dim: dim.get(index).copied().unwrap_or(false),
                        dark,
                    },
                    &palette,
                    accent,
                )
            })
        });
        let text = appearance
            .theme()
            .main_text_color(appearance.theme().background());
        Scrollable::vertical(
            self.scroll_state.clone(),
            list.finish_scrollable(),
            warpui::elements::ScrollbarWidth::Auto,
            fade(text.into_solid(), 0.25).into(),
            fade(text.into_solid(), 0.45).into(),
            warpui::elements::Fill::None,
        )
        .finish()
    }

    /// "Focus: All topics ▾   ◀ ▶   12 segments, 340 messages", for an analysed chat.
    fn render_focus_bar(&self, palette: &Palette) -> Option<Box<dyn Element>> {
        let sense = self.sense.as_deref()?;
        if sense.segments.is_empty() {
            return None;
        }
        let font = palette.font;
        let size = palette.size - 2.;
        let name = self
            .focus
            .map_or_else(|| "All topics".to_owned(), |focus| focus.name(sense));
        let button = |state: &MouseStateHandle, text: String, action: HistoryAction| {
            let palette = palette.clone();
            Hoverable::new(state.clone(), move |mouse| {
                let mut container = Container::new(
                    Text::new_inline(text.clone(), font, size)
                        .with_color(palette.text)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .with_horizontal_padding(6.)
                .with_vertical_padding(2.)
                .with_corner_radius(warpui::elements::CornerRadius::with_all(
                    warpui::elements::Radius::Pixels(4.),
                ));
                if mouse.is_hovered() {
                    container = container.with_background_color(fade(palette.text, 0.08));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
            .finish()
        };
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Text::new_inline("Focus:", font, size)
                    .with_color(palette.muted)
                    .finish(),
            )
            .with_child(
                Shrinkable::new(
                    1.,
                    SavePosition::new(
                        button(
                            &self.bar_states[0],
                            format!("{} ▾", shorten(&name, 36)),
                            HistoryAction::ToggleFocusMenu,
                        ),
                        FOCUS_POSITION,
                    )
                    .finish(),
                )
                .finish(),
            )
            .with_child(button(
                &self.bar_states[1],
                "◀".to_owned(),
                HistoryAction::Step { forward: false },
            ))
            .with_child(button(
                &self.bar_states[2],
                "▶".to_owned(),
                HistoryAction::Step { forward: true },
            ))
            .with_child(
                Expanded::new(
                    1.,
                    Text::new_inline(self.focus_summary.clone(), font, size - 1.)
                        .with_color(palette.muted)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            )
            .finish();
        Some(
            Container::new(row)
                .with_horizontal_padding(10.)
                .with_vertical_padding(3.)
                .with_border(warpui::elements::Border::bottom(1.).with_border_color(palette.border))
                .finish(),
        )
    }

    /// The focus menu: all topics, low confidence, each broad topic with its topics.
    fn render_focus_menu(&self, appearance: &Appearance) -> Box<dyn Element> {
        let items = self.focus_items.clone();
        let states = self.focus_states.clone();
        let current = self.focus;
        let palette = Palette::of(appearance);
        let dark = is_dark(appearance);
        let count = items.len();
        let list = UniformList::new(self.focus_list_state.clone(), count, move |range, _| {
            let items = items.clone();
            let states = states.clone();
            let palette = palette.clone();
            range.map(move |index| {
                let item = items[index].clone();
                let palette = palette.clone();
                let chosen = item.focus == current;
                Hoverable::new(states[index].clone(), move |mouse| {
                    let font = palette.font;
                    let size = palette.size - 2.;
                    let mut row = Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.);
                    if let Some(colour) = item.colour {
                        row.add_child(dot(topic_color(colour, dark)));
                    }
                    row.add_child(
                        Shrinkable::new(
                            1.,
                            Text::new_inline(item.label.clone(), font, size)
                                .with_color(palette.text)
                                .with_style(if item.child || item.focus.is_none() {
                                    Properties::default()
                                } else {
                                    Properties::default().weight(Weight::Semibold)
                                })
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                    );
                    let mut container = Container::new(row.finish())
                        .with_padding_left(if item.child { 28. } else { 10. })
                        .with_padding_right(10.)
                        .with_vertical_padding(4.);
                    if mouse.is_hovered() {
                        container = container.with_background_color(fade(palette.text, 0.08));
                    } else if chosen {
                        container = container.with_background_color(fade(palette.text, 0.05));
                    }
                    ConstrainedBox::new(container.finish())
                        .with_height(LINE_HEIGHT)
                        .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(HistoryAction::SetFocus(item.focus))
                })
                .finish()
            })
        });
        let theme = appearance.theme();
        let height = (count as f32 * LINE_HEIGHT).min(FOCUS_MENU_HEIGHT);
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let menu = Container::new(
            ConstrainedBox::new(
                Scrollable::vertical(
                    self.focus_scroll_state.clone(),
                    list.finish_scrollable(),
                    warpui::elements::ScrollbarWidth::Auto,
                    fade(text, 0.25).into(),
                    fade(text, 0.45).into(),
                    warpui::elements::Fill::None,
                )
                .finish(),
            )
            .with_width(FOCUS_MENU_WIDTH)
            .with_height(height)
            .finish(),
        )
        .with_vertical_padding(4.)
        .with_background(theme.surface_1())
        .with_border(warpui::elements::Border::all(1.).with_border_fill(theme.surface_3()))
        .with_corner_radius(warpui::elements::CornerRadius::with_all(
            warpui::elements::Radius::Pixels(6.),
        ))
        .finish();
        Dismiss::new(menu)
            .on_dismiss(|ctx, _| ctx.dispatch_typed_action(HistoryAction::CloseFocusMenu))
            .finish()
    }
}

/// Whether a topic line is in the focus: a segment row by its segment, a longer episode's
/// heading when any of its segments is.
fn focus_holds(sense: &ChatSense, focus: TopicFocus, k: usize, child: bool) -> bool {
    if child {
        return focus.contains(sense, k);
    }
    let episode = sense.episodes.iter().find(|e| e.first == k);
    match episode {
        Some(e) => (e.first..=e.last).any(|k| focus.contains(sense, k)),
        None => focus.contains(sense, k),
    }
}

/// The focus menu's entries: all topics, the low third (with lanes), then each broad topic
/// with segments, largest first, with its specific topics.
fn focus_items(sense: &ChatSense) -> Vec<FocusItem> {
    let mut items = vec![FocusItem {
        focus: None,
        label: "All topics".to_owned(),
        child: false,
        colour: None,
    }];
    if sense.has_lanes() {
        items.push(FocusItem {
            focus: Some(TopicFocus::LowConfidence),
            label: TopicFocus::LowConfidence.name(sense),
            child: false,
            colour: None,
        });
    }
    let mut broad: Vec<usize> = (0..sense.broad.len())
        .filter(|&b| !sense.broad[b].segments.is_empty())
        .collect();
    broad.sort_by_key(|&b| std::cmp::Reverse(sense.broad[b].messages));
    for b in broad {
        let focus = TopicFocus::Broad(b);
        items.push(FocusItem {
            focus: Some(focus),
            label: format!("{} ({})", focus.name(sense), sense.broad[b].segments.len()),
            child: false,
            colour: Some(b),
        });
        let mut specific: Vec<usize> = (0..sense.specific.len())
            .filter(|&t| {
                !sense.specific[t].segments.is_empty() && sense.specific[t].parent == Some(b)
            })
            .collect();
        specific.sort_by_key(|&t| std::cmp::Reverse(sense.specific[t].messages));
        for t in specific {
            let focus = TopicFocus::Specific(t);
            items.push(FocusItem {
                focus: Some(focus),
                label: format!(
                    "{} ({})",
                    focus.name(sense),
                    sense.specific[t].segments.len()
                ),
                child: true,
                colour: None,
            });
        }
    }
    items
}

fn level_name(level: mm_sense::Level) -> &'static str {
    match level {
        mm_sense::Level::Words => "no model",
        mm_sense::Level::Embedding => "embedding model",
    }
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

fn open_key(channel: &ChannelId) -> String {
    format!("outline_open.{channel}")
}

/// A lane-coloured dot.
fn dot(color: warpui::color::ColorU) -> Box<dyn Element> {
    Container::new(
        ConstrainedBox::new(Rect::new().with_background_color(color).finish())
            .with_width(8.)
            .with_height(8.)
            .finish(),
    )
    .with_corner_radius(warpui::elements::CornerRadius::with_all(
        warpui::elements::Radius::Pixels(4.),
    ))
    .finish()
}

/// How a line is drawn beyond its content.
#[derive(Clone, Copy)]
struct LineState<'a> {
    index: usize,
    selected: Option<&'a PostId>,
    /// Holds the timeline's top message.
    current: bool,
    /// Outside the topic focus.
    dim: bool,
    dark: bool,
}

fn render_line(
    line: &Line,
    mouse_state: MouseStateHandle,
    state: LineState,
    palette: &Palette,
    accent: warpui::color::ColorU,
) -> Box<dyn Element> {
    let font = palette.font;
    let size = palette.size - 2.;
    let index = state.index;
    let faint = |color: warpui::color::ColorU| {
        if state.dim { fade(color, 0.35) } else { color }
    };
    let current = state.current;
    let count_text = |count: usize, matches: Option<usize>| match matches {
        Some(matches) => format!(" ({matches})"),
        None if count > 0 => format!(" ({count})"),
        None => String::new(),
    };
    let element: Box<dyn Element> = match line {
        Line::Month {
            month,
            count,
            matches,
            open,
        } => {
            let month = *month;
            let title = format!("{}{}", month.label(), count_text(*count, *matches));
            let open = *open;
            let palette = palette.clone();
            Hoverable::new(mouse_state, move |mouse| {
                let chevron = if open { "▾" } else { "▸" };
                let mut container = Container::new(
                    Flex::row()
                        .with_spacing(6.)
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_child(
                            Text::new_inline(chevron, font, size)
                                .with_color(palette.muted)
                                .finish(),
                        )
                        .with_child(
                            Text::new_inline(title.clone(), font, size)
                                .with_color(palette.text)
                                .with_style(Properties::default().weight(Weight::Bold))
                                .finish(),
                        )
                        .finish(),
                )
                .with_horizontal_padding(12.)
                .with_vertical_padding(4.);
                if current {
                    container = container.with_background_color(fade(accent, 0.18));
                } else if mouse.is_hovered() {
                    container = container.with_background_color(fade(palette.text, 0.05));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(HistoryAction::ToggleMonth(month)))
            .finish()
        }
        Line::Topic(topic) => {
            let topic = topic.clone();
            let palette = palette.clone();
            let colour = faint(topic_color(topic.colour, state.dark));
            let post = topic.post.clone();
            let text_color = faint(palette.text);
            let muted = faint(palette.muted);
            Hoverable::new(mouse_state, move |mouse| {
                let mut row = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center);
                row.add_child(fixed(
                    WHEN_WIDTH,
                    Text::new_inline(topic.when.clone(), font, size - 1.)
                        .with_color(muted)
                        .finish(),
                ));
                // A segment of a longer episode is indented under its topic's title.
                if topic.child {
                    row.add_child(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_width(TOPIC_INDENT)
                            .finish(),
                    );
                } else {
                    row.add_child(Container::new(dot(colour)).with_margin_right(6.).finish());
                }
                let mut title = topic.title.clone();
                if let Some(matches) = topic.matches.filter(|&m| m > 0) {
                    title.push_str(&format!(" ({matches})"));
                }
                row.add_child(
                    Shrinkable::new(
                        1.,
                        Text::new_inline(title, font, size)
                            .with_color(text_color)
                            .with_style(if topic.child {
                                Properties::default()
                            } else {
                                Properties::default().weight(Weight::Semibold)
                            })
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                );
                if topic.corrected {
                    // ✎: the edit icon (the font may lack the glyph).
                    row.add_child(
                        Container::new(icon(Icon::PaintBrush, muted, size - 2.))
                            .with_margin_left(4.)
                            .finish(),
                    );
                }
                let mut container = Container::new(row.finish())
                    .with_padding_left(12.)
                    .with_padding_right(12.)
                    .with_vertical_padding(4.);
                if current {
                    container = container.with_background_color(fade(accent, 0.18));
                } else if mouse.is_hovered() {
                    container = container.with_background_color(fade(palette.text, 0.05));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(HistoryAction::Show {
                    post: post.clone(),
                    line: index,
                })
            })
            .finish()
        }
        Line::Day {
            post,
            label,
            count,
            matches,
        } => {
            let palette = palette.clone();
            let title = format!(
                "{label} · {}",
                matches.map_or_else(|| count.to_string(), |m| m.to_string())
            );
            let post = post.clone();
            Hoverable::new(mouse_state, move |mouse| {
                let mut container = Container::new(
                    Text::new_inline(title.clone(), font, size)
                        .with_color(palette.text)
                        .finish(),
                )
                .with_padding_left(24.)
                .with_padding_right(12.)
                .with_vertical_padding(4.);
                if current {
                    container = container.with_background_color(fade(accent, 0.18));
                } else if mouse.is_hovered() {
                    container = container.with_background_color(fade(palette.text, 0.05));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(HistoryAction::Show {
                    post: post.clone(),
                    line: index,
                })
            })
            .finish()
        }
        Line::Post(post) => {
            let is_selected = state.selected == Some(&post.id);
            let post = post.clone();
            let palette = palette.clone();
            let id = post.id.clone();
            let dim = state.dim;
            Hoverable::new(mouse_state, move |mouse| {
                let base = if post.system {
                    palette.muted
                } else {
                    palette.text
                };
                let text_color = if dim { fade(base, 0.35) } else { base };
                let muted = if dim {
                    fade(palette.muted, 0.35)
                } else {
                    palette.muted
                };
                let mut row = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(fixed(
                        TIME_WIDTH,
                        Text::new_inline(post.time.clone(), font, size - 1.)
                            .with_color(muted)
                            .finish(),
                    ))
                    .with_child(fixed(
                        AUTHOR_WIDTH,
                        Text::new_inline(post.author.clone(), font, size)
                            .with_color(text_color)
                            .with_style(Properties::default().weight(Weight::Semibold))
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    ))
                    .with_child(
                        Shrinkable::new(
                            1.,
                            Text::new_inline(post.excerpt.clone(), font, size)
                                .with_color(text_color)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                    );
                if post.files > 0 {
                    row.add_child(
                        Container::new(icon(Icon::Paperclip, muted, size))
                            .with_margin_left(4.)
                            .finish(),
                    );
                }
                if post.pinned {
                    row.add_child(
                        Container::new(icon(Icon::Pin, muted, size))
                            .with_margin_left(4.)
                            .finish(),
                    );
                }
                if post.from_server {
                    row.add_child(
                        Container::new(
                            Text::new_inline("server", font, size - 2.)
                                .with_color(palette.link)
                                .finish(),
                        )
                        .with_margin_left(6.)
                        .with_horizontal_padding(4.)
                        .with_background_color(fade(palette.link, 0.1))
                        .with_corner_radius(warpui::elements::CornerRadius::with_all(
                            warpui::elements::Radius::Pixels(3.),
                        ))
                        .finish(),
                    );
                }
                let mut container = Container::new(row.finish())
                    .with_padding_left(12. + 14. * f32::from(post.depth))
                    .with_padding_right(12.)
                    .with_vertical_padding(4.);
                if is_selected {
                    container = container.with_background_color(fade(accent, 0.18));
                } else if mouse.is_hovered() {
                    container = container.with_background_color(fade(palette.text, 0.05));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(HistoryAction::Show {
                    post: id.clone(),
                    line: index,
                })
            })
            .finish()
        }
        Line::LoadOlder => Hoverable::new(mouse_state, {
            let palette = palette.clone();
            move |_| {
                Container::new(
                    Text::new_inline("Load older messages", font, size)
                        .with_color(palette.link)
                        .finish(),
                )
                .with_horizontal_padding(12.)
                .with_vertical_padding(4.)
                .finish()
            }
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| ctx.dispatch_typed_action(HistoryAction::LoadOlder))
        .finish(),
        Line::Server(Server::Offer) => Hoverable::new(mouse_state, {
            let palette = palette.clone();
            move |_| {
                Container::new(
                    Text::new_inline("Search older on server", font, size)
                        .with_color(palette.link)
                        .finish(),
                )
                .with_horizontal_padding(12.)
                .with_vertical_padding(4.)
                .finish()
            }
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| ctx.dispatch_typed_action(HistoryAction::SearchServer))
        .finish(),
        Line::Server(server) => {
            let note = match server {
                Server::Searching => "Searching the server…".to_owned(),
                Server::Found(0) => "Nothing more on the server.".to_owned(),
                Server::Found(1) => "1 match on the server.".to_owned(),
                Server::Found(count) => format!("{count} matches on the server."),
                Server::Failed(error) => format!("Server search failed: {error}"),
                Server::Unavailable => "Regex and case-sensitive searches stay local.".to_owned(),
                Server::Offer => String::new(),
            };
            Container::new(
                Text::new_inline(note, font, size)
                    .with_color(palette.muted)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            )
            .with_horizontal_padding(12.)
            .with_vertical_padding(4.)
            .finish()
        }
        Line::Note(note) => Container::new(
            Text::new_inline(note.clone(), font, size)
                .with_color(palette.muted)
                .finish(),
        )
        .with_horizontal_padding(12.)
        .with_vertical_padding(4.)
        .finish(),
    };
    ConstrainedBox::new(element)
        .with_height(LINE_HEIGHT)
        .finish()
}

/// A column exactly `width` wide (see `message::fixed_width`), clipping its text.
fn fixed(width: f32, child: Box<dyn Element>) -> Box<dyn Element> {
    ConstrainedBox::new(crate::message::fixed_width(width, child))
        .with_max_width(width)
        .finish()
}

impl Entity for HistoryPane {
    type Event = HistoryEvent;
}

impl View for HistoryPane {
    fn ui_name() -> &'static str {
        "HistoryPane"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            self.search.update(ctx, |search, ctx| search.focus(ctx));
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let body = if self.channel.is_some() {
            self.render_list(appearance)
        } else {
            Container::new(
                Text::new(
                    "Open a chat to see its history.",
                    palette.font,
                    palette.size - 1.,
                )
                .with_color(palette.muted)
                .finish(),
            )
            .with_uniform_padding(16.)
            .finish()
        };
        let footer = if self.footer.is_empty() {
            Empty::new().finish()
        } else {
            let line = |text: &str| {
                Text::new_inline(text.to_owned(), palette.font, palette.size - 3.)
                    .with_color(palette.muted)
                    .with_clip(ClipConfig::ellipsis())
                    .finish()
            };
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Expanded::new(1., line(&self.sense_footer)).finish());
            if self.total > 0 {
                let link = palette.link;
                let (font, size) = (palette.font, palette.size - 3.);
                row.add_child(
                    Hoverable::new(self.bar_states[3].clone(), move |_| {
                        Container::new(
                            Text::new_inline("Re-analyse", font, size)
                                .with_color(link)
                                .finish(),
                        )
                        .with_margin_left(8.)
                        .finish()
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click(|ctx, _, _| ctx.dispatch_typed_action(HistoryAction::Reanalyse))
                    .finish(),
                );
            }
            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(3.)
                    .with_child(line(&self.footer))
                    .with_child(row.finish())
                    .finish(),
            )
            .with_horizontal_padding(12.)
            .with_vertical_padding(6.)
            .with_border(warpui::elements::Border::top(1.).with_border_color(palette.border))
            .finish()
        };
        let mut column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(ChildView::new(&self.search).finish());
        if self.channel.is_some()
            && let Some(bar) = self.render_focus_bar(&palette)
        {
            column.add_child(bar);
        }
        column.add_child(Shrinkable::new(1., body).finish());
        column.add_child(footer);
        let mut stack = Stack::new().with_child(column.finish());
        if self.focus_menu && self.sense.is_some() {
            stack.add_positioned_overlay_child(
                self.render_focus_menu(appearance),
                OffsetPositioning::offset_from_save_position_element(
                    FOCUS_POSITION,
                    pathfinder_geometry::vector::vec2f(0., 4.),
                    PositionedElementOffsetBounds::WindowByPosition,
                    PositionedElementAnchor::BottomLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
        stack.finish()
    }
}

impl TypedActionView for HistoryPane {
    type Action = HistoryAction;

    fn handle_action(&mut self, action: &HistoryAction, ctx: &mut ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        match action {
            HistoryAction::ToggleMonth(month) => {
                if self.search.as_ref(ctx).matcher(ctx).is_some() {
                    // While searching, months open by their matches.
                    return;
                }
                let mut open = self.open_months(&channel, ctx);
                let newest = outline::newest_month(&self.entries);
                open.toggle(*month, newest);
                self.save_open(&channel, open, ctx);
                self.refresh(ctx);
            }
            HistoryAction::Show { post, line } => {
                self.selected = Some(post.clone());
                self.current_post = Some(post.clone());
                self.chosen = Some(*line);
                self.current = Some(*line);
                ctx.emit(HistoryEvent::ShowPost(post.clone()));
                ctx.notify();
            }
            HistoryAction::LoadOlder => Session::as_ref(ctx).send(Command::LoadOlder(channel)),
            HistoryAction::SearchServer => {
                let query = self.search.as_ref(ctx).query(ctx).trim().to_owned();
                if query.is_empty() {
                    return;
                }
                self.searching = Some((channel.clone(), query.clone()));
                Session::as_ref(ctx).send(Command::SearchChannel { channel, query });
                self.refresh(ctx);
            }
            HistoryAction::ToggleFocusMenu => {
                self.focus_menu = !self.focus_menu;
                ctx.notify();
            }
            HistoryAction::CloseFocusMenu => {
                self.focus_menu = false;
                ctx.notify();
            }
            HistoryAction::SetFocus(focus) => {
                self.focus_menu = false;
                let focus = *focus;
                Session::handle(ctx)
                    .update(ctx, |session, ctx| session.set_focus(&channel, focus, ctx));
                ctx.notify();
            }
            HistoryAction::Step { forward } => {
                let Some(sense) = self.sense.clone() else {
                    return;
                };
                let from = self
                    .current_post
                    .as_ref()
                    .and_then(|post| sense.segment_of(post));
                if let Some(k) = outline::step(&sense, self.focus, from, *forward) {
                    ctx.emit(HistoryEvent::ShowPost(sense.segments[k].first_post.clone()));
                }
            }
            HistoryAction::Reanalyse => {
                Session::as_ref(ctx).send(Command::SenseReanalyse(channel));
            }
        }
    }
}
