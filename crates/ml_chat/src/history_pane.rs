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
//! topics and dates (◆: segment titles, topic names, typed dates). 📎 files (off by default)
//! also matches the content of the chat's downloaded attachments through the content index
//! (word search: regex queries leave it out), each match a line with its file's name and
//! words under its message; a coverage line says how many files were searched and what
//! wasn't, with "Download & search remaining". Topics and days with
//! matches show, with the matching messages as their children; "Filter the chat" makes the
//! chat show only the matching messages. "Search older on server" (or Enter with no local
//! match while older history isn't here) runs the query on the server, in the chat; its
//! matches join the Outline, marked "server". Regex and case-sensitive queries can't (the
//! server's search is word-based).
//!
//! The focus bar picks a topic focus (shared with the timeline and MapWrap through the
//! session) and steps through its segments; the footer says what part of the history is here
//! and what the analysis is.
//!
//! The **Calendar** mode (MatterLite-Calendar.md) shows the chat's days at four levels
//! ([`crate::calendar_view`]); a click on a day or a segment shows its first message while the
//! Calendar stays, and both modes share the selection. "Show:" filters both modes by mine,
//! mentions, files, pinned or an author; a drag across days sets a range that limits the
//! Outline and the search (the server's too, with `after:`/`before:`). The mode and the
//! Calendar's level are kept per chat.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use chrono::{Datelike as _, Days, Months, NaiveDate};
use diesel::sqlite::SqliteConnection;
use ml_editor::NavigationKey;
use ml_workspace::search_bar::{BarToggle, QueryShortcuts, shortcut_bindings};
use ml_workspace::tooltips::{shortcut_tooltip, tooltip_button};
use ml_workspace::{
    Matcher, SearchBarEvent, SearchBarOptions, SearchBarView, ToggleGroup, ToggleSpec,
};
use mm_model::{ChannelId, PostId, UserId};
use mm_sense::ChatSense;
use mm_store::StoreDelta;
use mm_sync::{ChatMode, Command};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::menu::{MenuColors, MenuItem, MenuRow, menu_card, render_menu};
use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Dismiss, Empty,
    Expanded, Flex, Highlight, HighlightedRange, Hoverable, MainAxisSize, MouseStateHandle,
    OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds, Rect,
    SavePosition, ScrollStateHandle, Scrollable, ScrollableElement as _, Shrinkable, Stack, Text,
    UniformList, UniformListState,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::calendar::{self, CalPost, CalendarModel, DateSpan, Level, Marks, Show};
use crate::calendar_view::{
    Calendar, CalendarAction, CalendarColors, CalendarInput, CalendarState, Marking, TipDue,
};
use crate::chats_view::{fade, icon};
use crate::files_explorer;
use crate::history;
use crate::label_editor::{LabelEditor, LabelEditorEvent};
use crate::llm_editor::{LlmEditor, LlmEditorEvent};
use crate::map_wrap::{is_dark, topic_color};
use crate::message::Palette;
use crate::outline::{self, Entry, Month, OpenMonths, TopicFocus};
use crate::session::{FileEvent, Session, SessionEvent};
use crate::settings::HistorySettings;
use crate::timeline::{ChatLookup, Clock};
use settings::Setting as _;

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
const FILES_TOGGLE: &str = "files";
/// Characters of a file snippet kept before its first match.
const SNIPPET_LEAD: usize = 12;
/// Indexed files gathered this long before a file search runs again.
const FILES_DELAY: std::time::Duration = std::time::Duration::from_millis(800);
const FILTER_TOGGLE: &str = "filter_chat";
/// The saved position of the focus button (the focus menu opens under it).
const FOCUS_POSITION: &str = "ml_chat:history:focus";
const FOCUS_MENU_WIDTH: f32 = 300.;
const FOCUS_MENU_HEIGHT: f32 = 360.;
/// The saved positions of the Calendar (its segment menu opens at a point of it) and of the
/// Show button.
const CALENDAR_POSITION: &str = "ml_chat:history:calendar";
const SHOW_POSITION: &str = "ml_chat:history:show";
const MENU_WIDTH: f32 = 240.;
/// Authors offered by "Show: From…".
const AUTHORS: usize = 12;
/// Keymap flags: the Calendar is shown; a range is set.
const CALENDAR_SHOWN: &str = "HistoryCalendar";
const RANGE_SET: &str = "HistoryRange";

/// What the chat shows while "Filter the chat" is on.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatFilter {
    pub channel: ChannelId,
    pub ids: Arc<HashSet<PostId>>,
    pub query: String,
    /// Messages loaded in the chat.
    pub total: usize,
}

/// A chat's message matches (time and post, in order), for MapWrap's search strip.
pub type SearchMatches = (ChannelId, Rc<Vec<(i64, PostId)>>);

#[derive(Clone, Debug, PartialEq)]
pub enum HistoryEvent {
    ShowPost(PostId),
    Filter(Option<ChatFilter>),
    /// The message matches of the chat's search (time and post, in order), for MapWrap's
    /// search strip.
    Matches(Option<SearchMatches>),
}

/// The History pane's mode (MatterLite-Calendar.md §4.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Outline,
    Calendar,
}

/// A chat's History state besides the Outline's open months: the mode and the Calendar's
/// level (kept in the UI state), the filter and the range (for this run).
#[derive(Clone, Debug, Default, PartialEq)]
struct ChatHistory {
    mode: Mode,
    level: Level,
    show: Show,
    range: Option<(NaiveDate, NaiveDate)>,
}

/// The History page's search bar: messages, topics and attachments, and the chat filter,
/// with shortcuts (ReportedIssues.md UI-002).
fn search_options() -> SearchBarOptions {
    let toggle = |id, icon, tooltip, on, shortcut| ToggleSpec {
        id,
        icon,
        tooltip,
        on,
        shortcut: Some(shortcut),
    };
    SearchBarOptions {
        placeholder: "Search messages, topics and dates".into(),
        query_options: true,
        query_shortcuts: Some(QueryShortcuts {
            regex: "history_page:regex",
            case_sensitive: "history_page:case_sensitive",
        }),
        toggle_groups: vec![
            ToggleGroup {
                toggles: vec![
                    toggle(
                        MESSAGES_TOGGLE,
                        Icon::MessageChatSquare,
                        "Match message text, authors and file names",
                        true,
                        "history_page:match_messages",
                    ),
                    toggle(
                        TOPICS_TOGGLE,
                        Icon::Hash,
                        "Match topic titles, topic names and dates",
                        true,
                        "history_page:match_topics",
                    ),
                    toggle(
                        FILES_TOGGLE,
                        Icon::Paperclip,
                        "Match the content of downloaded attachments",
                        false,
                        "history_page:match_attachments",
                    ),
                ],
                keep_one_on: true,
            },
            ToggleGroup {
                toggles: vec![toggle(
                    FILTER_TOGGLE,
                    Icon::FilterFunnel,
                    "Show only matching messages in the chat",
                    false,
                    "history_page:filter_chat",
                )],
                keep_one_on: false,
            },
        ],
    }
}

/// A button of the History page with a shortcut (ReportedIssues.md UI-002); the shortcut does
/// what a click does while the button is shown. The Calendar's level buttons are the
/// Calendar's (UI-002 step 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryButton {
    Outline,
    Calendar,
    ShowMenu,
    ClearRange,
    FocusMenu,
    PreviousFocus,
    NextFocus,
    DownloadRemaining,
    LoadOlder,
    SearchServer,
    Reanalyse,
    Labels,
    /// The language model's line: Sense on in this chat, the model used or not, allowed,
    /// set up.
    TurnOnSense,
    UseModel,
    AllowModel,
    SetUpModel,
    NoModelHere,
}

impl HistoryButton {
    const ALL: [HistoryButton; 17] = [
        HistoryButton::Outline,
        HistoryButton::Calendar,
        HistoryButton::ShowMenu,
        HistoryButton::ClearRange,
        HistoryButton::FocusMenu,
        HistoryButton::PreviousFocus,
        HistoryButton::NextFocus,
        HistoryButton::DownloadRemaining,
        HistoryButton::LoadOlder,
        HistoryButton::SearchServer,
        HistoryButton::Reanalyse,
        HistoryButton::Labels,
        HistoryButton::TurnOnSense,
        HistoryButton::UseModel,
        HistoryButton::AllowModel,
        HistoryButton::SetUpModel,
        HistoryButton::NoModelHere,
    ];

    fn shortcut(self) -> &'static str {
        match self {
            HistoryButton::Outline => "history_page:outline",
            HistoryButton::Calendar => "history_page:calendar",
            HistoryButton::ShowMenu => "history_page:show_menu",
            HistoryButton::ClearRange => "history_page:clear_dates",
            HistoryButton::FocusMenu => "history_page:focus_menu",
            HistoryButton::PreviousFocus => "history_page:previous_in_focus",
            HistoryButton::NextFocus => "history_page:next_in_focus",
            HistoryButton::DownloadRemaining => "history_page:download_remaining",
            HistoryButton::LoadOlder => "history_page:load_older",
            HistoryButton::SearchServer => "history_page:search_server",
            HistoryButton::Reanalyse => "history_page:reanalyse",
            HistoryButton::Labels => "history_page:labels",
            HistoryButton::TurnOnSense => "history_page:turn_on_sense",
            HistoryButton::UseModel => "history_page:use_model",
            HistoryButton::AllowModel => "history_page:allow_model",
            HistoryButton::SetUpModel => "history_page:set_up_model",
            HistoryButton::NoModelHere => "history_page:no_model_here",
        }
    }

    /// What a click does, for its tooltip and the Shortcuts page.
    fn description(self) -> &'static str {
        match self {
            HistoryButton::Outline => "Show the chat's topics as an outline",
            HistoryButton::Calendar => "Show the chat's days in a calendar",
            HistoryButton::ShowMenu => "Choose which messages to show",
            HistoryButton::ClearRange => "Show every date again",
            HistoryButton::FocusMenu => "Choose the topics to focus on",
            HistoryButton::PreviousFocus => "Go to the previous segment in the focus",
            HistoryButton::NextFocus => "Go to the next segment in the focus",
            HistoryButton::DownloadRemaining => {
                "Download the attachments not on this computer yet and search their content"
            }
            HistoryButton::LoadOlder => "Load the chat's older messages",
            HistoryButton::SearchServer => "Search the chat's older messages on the server",
            HistoryButton::Reanalyse => "Analyse the chat's topics again",
            HistoryButton::Labels => "Change the topics' labels",
            HistoryButton::TurnOnSense => "Turn on Sense in this chat",
            HistoryButton::UseModel => "Use the language model in this chat, for topic titles",
            HistoryButton::AllowModel => {
                "Allow sending the chat's text to the language model, for topic titles"
            }
            HistoryButton::SetUpModel => "Set up the language model",
            HistoryButton::NoModelHere => "Stop using the language model in this chat",
        }
    }

    fn action(self) -> HistoryAction {
        match self {
            HistoryButton::Outline => HistoryAction::SetMode(Mode::Outline),
            HistoryButton::Calendar => HistoryAction::SetMode(Mode::Calendar),
            HistoryButton::ShowMenu => HistoryAction::ToggleShowMenu,
            HistoryButton::ClearRange => HistoryAction::ClearRange,
            HistoryButton::FocusMenu => HistoryAction::ToggleFocusMenu,
            HistoryButton::PreviousFocus => HistoryAction::Step { forward: false },
            HistoryButton::NextFocus => HistoryAction::Step { forward: true },
            HistoryButton::DownloadRemaining => HistoryAction::DownloadRemaining,
            HistoryButton::LoadOlder => HistoryAction::LoadOlder,
            HistoryButton::SearchServer => HistoryAction::SearchServer,
            HistoryButton::Reanalyse => HistoryAction::Reanalyse,
            HistoryButton::Labels => HistoryAction::Labels,
            HistoryButton::TurnOnSense | HistoryButton::NoModelHere => {
                HistoryAction::SenseMode(ChatMode::Embedding)
            }
            HistoryButton::UseModel => HistoryAction::SenseMode(ChatMode::Llm),
            HistoryButton::AllowModel => HistoryAction::LlmAllow(true),
            HistoryButton::SetUpModel => HistoryAction::LlmSetup,
        }
    }

    /// The button's tooltip, with its keys.
    fn tooltip(self, app: &AppContext) -> Box<dyn Element> {
        shortcut_tooltip(app, self.description(), self.shortcut())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum HistoryAction {
    /// A button with a shortcut, clicked or by its keys: what it does, while it is shown.
    Press(HistoryButton),
    /// A search bar toggle's shortcut, passed on to the bar.
    SearchToggle(BarToggle),
    ToggleMonth(Month),
    /// A click on line `line`: shows its post in the chat, and the line is the current one.
    Show {
        post: PostId,
        line: usize,
    },
    LoadOlder,
    SearchServer,
    /// Downloads the chat's files whose content isn't searchable for want of their bytes.
    DownloadRemaining,
    /// The focus menu.
    ToggleFocusMenu,
    CloseFocusMenu,
    SetFocus(Option<TopicFocus>),
    /// The previous or next segment of the focus.
    Step {
        forward: bool,
    },
    Reanalyse,
    /// Opens the label set editor of the chat (MatterLite-Sense.md §7).
    Labels,
    /// The language model (MatterLite-Sense.md §10): its setup, the consent to send chat
    /// text.
    LlmSetup,
    LlmAllow(bool),
    /// The chat's Sense mode (M9 step 2): "Use it", "Not here", "Turn on".
    SenseMode(mm_sync::ChatMode),
    SetMode(Mode),
    SetLevel(Level),
    Calendar(CalendarAction),
    ToggleShowMenu,
    CloseShowMenu,
    SetShow(Show),
    ClearRange,
    /// The Calendar's keys (§8.2).
    Zoom {
        out: bool,
    },
    MoveDay(i64),
    MovePage {
        forward: bool,
    },
    Today,
    OpenSelected,
    /// The previous or next day with a search match or the focused topic.
    StepMarked {
        forward: bool,
    },
    GoToDate,
    CloseSegmentMenu,
    /// From the segment menu.
    SegmentFocus(Option<TopicFocus>),
    ShowSegment(usize),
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
    /// A file of the message above whose name or content matches (📎).
    File(Box<FileLine>),
    LoadOlder,
    Note(String),
    Server(Server),
    /// What the 📎 search covered (§8.6).
    Coverage(String),
    /// "Download & search remaining"; `true` once asked.
    DownloadRemaining(bool),
}

#[derive(Clone, Debug)]
struct FileLine {
    post: PostId,
    /// The line of its message: a click shows the message.
    owner: usize,
    name: String,
    /// Marked as in `mm_cache::FileTextHit::snippet`.
    snippet: String,
    depth: u8,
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
    /// Chats being embedded: done, total.
    embedding: HashMap<ChannelId, (usize, usize)>,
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
    sent_matches: Option<SearchMatches>,
    /// The (chat, query) whose server search is running.
    searching: Option<(ChannelId, String)>,
    /// 📎: the files matching the query, by message.
    file_matches: HashMap<PostId, Vec<history::FileMatch>>,
    /// The chat whose remaining files were asked for.
    downloading: Option<ChannelId>,
    /// A refresh waits for more files to be indexed.
    refresh_queued: bool,
    list_state: UniformListState,
    scroll_state: ScrollStateHandle,
    mouse_states: Vec<MouseStateHandle>,
    focus_list_state: UniformListState,
    focus_scroll_state: ScrollStateHandle,
    focus_states: Vec<MouseStateHandle>,
    bar_states: [MouseStateHandle; 8],
    histories: HashMap<ChannelId, ChatHistory>,
    /// The label set editor, in place of the Outline or Calendar while open.
    label_editor: Option<ViewHandle<LabelEditor>>,
    /// The language model's setup, likewise.
    llm_editor: Option<ViewHandle<LlmEditor>>,
    /// The Calendar of the chat, while it is shown.
    calendar: Option<Rc<CalendarModel>>,
    calendar_state: CalendarState,
    /// What marks the Calendar's days besides the selection (search, focus).
    marking: Marking,
    /// Each message's marks, kept while it isn't edited.
    marks: RefCell<HashMap<PostId, (i64, Marks)>>,
    /// The Calendar's selected day (the arrows move it) and the segment a click chose.
    selected_day: Option<NaiveDate>,
    selected_segment: Option<usize>,
    today: Option<NaiveDate>,
    clock: Option<Clock>,
    /// The date the query names, and what it says when the chat doesn't reach it.
    date_query: Option<DateSpan>,
    date_note: Option<String>,
    /// The chat's authors for "Show: From…", most messages first.
    authors: Rc<Vec<(UserId, String)>>,
    show_menu: bool,
    show_states: Vec<MouseStateHandle>,
    segment_menu: Option<(usize, pathfinder_geometry::vector::Vector2F)>,
    segment_menu_states: Vec<MouseStateHandle>,
    mode_states: Vec<MouseStateHandle>,
}

impl HistoryPane {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let search = ctx.add_typed_action_view(|ctx| SearchBarView::new(search_options(), ctx));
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
            SessionEvent::Reloaded | SessionEvent::SenseModes => me.refresh(ctx),
            // The account's folder is about to go (Settings → Storage, Delete everything).
            SessionEvent::CacheClosing | SessionEvent::StateChanged => me.reader = None,
            SessionEvent::SenseUpdated(channel) | SessionEvent::FocusChanged(channel)
                if me.channel.as_ref() == Some(channel) =>
            {
                me.refresh(ctx)
            }
            SessionEvent::SenseLlm(channel)
                if channel.is_none() || channel.as_ref() == me.channel.as_ref() =>
            {
                ctx.notify()
            }
            SessionEvent::SenseSuggestions(channel, result) => {
                if let Some(editor) = &me.label_editor
                    && editor.as_ref(ctx).channel == *channel
                {
                    let result = result.clone();
                    editor.update(ctx, |editor, ctx| editor.set_suggestions(result, ctx));
                }
            }
            SessionEvent::File(FileEvent::Indexed(_) | FileEvent::ChatListed(_))
                if me.searches_files(ctx) =>
            {
                me.refresh_soon(ctx)
            }
            SessionEvent::SenseProgress(channel, done, total) => {
                if done < total {
                    me.embedding.insert(channel.clone(), (*done, *total));
                } else {
                    me.embedding.remove(channel);
                }
                if me.channel.as_ref() == Some(channel) {
                    me.refresh(ctx);
                }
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
            embedding: HashMap::new(),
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
            sent_matches: None,
            searching: None,
            file_matches: HashMap::new(),
            downloading: None,
            refresh_queued: false,
            list_state: UniformListState::new(),
            scroll_state: ScrollStateHandle::default(),
            mouse_states: Vec::new(),
            focus_list_state: UniformListState::new(),
            focus_scroll_state: ScrollStateHandle::default(),
            focus_states: Vec::new(),
            bar_states: Default::default(),
            histories: HashMap::new(),
            label_editor: None,
            llm_editor: None,
            calendar: None,
            calendar_state: CalendarState::default(),
            marking: Marking::default(),
            marks: RefCell::default(),
            selected_day: None,
            selected_segment: None,
            today: None,
            clock: None,
            date_query: None,
            date_note: None,
            authors: Rc::default(),
            show_menu: false,
            show_states: (0..5 + AUTHORS)
                .map(|_| MouseStateHandle::default())
                .collect(),
            segment_menu: None,
            segment_menu_states: (0..4).map(|_| MouseStateHandle::default()).collect(),
            mode_states: (0..8).map(|_| MouseStateHandle::default()).collect(),
        }
    }

    pub fn set_channel(&mut self, channel: Option<ChannelId>, ctx: &mut ViewContext<Self>) {
        if channel != self.channel {
            self.channel = channel;
            self.label_editor = None;
            self.llm_editor = None;
            self.selected = None;
            self.current_post = None;
            self.current = None;
            self.focus_menu = false;
            self.show_menu = false;
            self.segment_menu = None;
            self.selected_day = None;
            self.selected_segment = None;
            self.date_query = None;
            self.calendar_state = CalendarState::default();
            self.calendar_state.to_end();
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
        if let Some(day) = self.day_of(&post, ctx)
            && self.selected_day != Some(day)
        {
            self.selected_day = Some(day);
            self.selected_segment = None;
            if self.mode() == Mode::Calendar {
                self.calendar_state.ensure_visible(day);
            }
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

    /// The search field focused, with `term` in it when given (Vim's `*` and `#` in the
    /// composer; `/` and `?` just focus it).
    pub fn search_for(&mut self, term: Option<String>, ctx: &mut ViewContext<Self>) {
        self.search.update(ctx, |search, ctx| {
            if let Some(term) = &term {
                search.set_query(term, ctx);
            }
            search.focus(ctx);
        });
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

    /// Whether a query runs with 📎 on.
    fn searches_files(&self, app: &AppContext) -> bool {
        let search = self.search.as_ref(app);
        search.is_toggle_on(FILES_TOGGLE) && !search.query(app).trim().is_empty()
    }

    /// A refresh after more files are indexed (they come in bursts).
    fn refresh_soon(&mut self, ctx: &mut ViewContext<Self>) {
        if std::mem::replace(&mut self.refresh_queued, true) {
            return;
        }
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(FILES_DELAY).await },
            |me, _, ctx| {
                me.refresh_queued = false;
                me.refresh(ctx);
            },
        );
    }

    /// The cache's reader, opened at first use.
    fn reader(&mut self, dir: Option<&std::path::Path>) -> Option<&mut SqliteConnection> {
        if self.reader.is_none()
            && let Some(dir) = dir
        {
            self.reader = mm_cache::open_reader(&dir.join("cache.sqlite"))
                .map_err(|error| log::warn!("history search: {error}"))
                .ok();
        }
        self.reader.as_mut()
    }

    /// 📎: the content index's hits in the chat, and what it covers. Regex queries can't use
    /// the word index (no hits); case-sensitive ones keep the hits with the exact text.
    fn search_files(
        &mut self,
        channel: &ChannelId,
        matcher: &Matcher,
        query: &str,
        dir: Option<&std::path::Path>,
    ) -> (Vec<mm_cache::FileTextHit>, mm_cache::TextCoverage) {
        let Some(reader) = self.reader(dir) else {
            return Default::default();
        };
        let coverage = mm_cache::text_coverage(reader, Some(channel))
            .map_err(|error| log::warn!("history file coverage: {error}"))
            .unwrap_or_default();
        if matches!(matcher, Matcher::Regex(_)) {
            return (Vec::new(), coverage);
        }
        let hits = mm_cache::search_file_texts(reader, query, Some(channel), FTS_LIMIT)
            .map_err(|error| log::warn!("history file search: {error}"))
            .unwrap_or_default();
        (hits, coverage)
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
        dir: Option<&std::path::Path>,
    ) -> HashSet<PostId> {
        let mut found = history::scan(store, posts, matcher);
        if matches!(matcher, Matcher::LiteralInsensitive(_))
            && let Some(reader) = self.reader(dir)
        {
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

    /// The open chat's History state (read from the UI state the first time).
    fn chat_history(&mut self, channel: &ChannelId, ctx: &ViewContext<Self>) -> ChatHistory {
        if !self.histories.contains_key(channel) {
            let active = Session::as_ref(ctx).active();
            let saved = |key: String| {
                active
                    .and_then(|active| active.ui_state(&key))
                    .map(str::to_owned)
            };
            let history = ChatHistory {
                mode: match saved(mode_key(channel)).as_deref() {
                    Some("calendar") => Mode::Calendar,
                    _ => Mode::Outline,
                },
                level: saved(level_key(channel))
                    .and_then(|key| Level::parse(&key))
                    .unwrap_or_default(),
                ..ChatHistory::default()
            };
            self.histories.insert(channel.clone(), history);
        }
        self.histories[channel].clone()
    }

    fn save_history(
        &mut self,
        channel: &ChannelId,
        history: ChatHistory,
        ctx: &mut ViewContext<Self>,
    ) {
        let before = self.histories.insert(channel.clone(), history.clone());
        let mut saves = Vec::new();
        if before.as_ref().map(|b| b.mode) != Some(history.mode) {
            let mode = match history.mode {
                Mode::Outline => "outline",
                Mode::Calendar => "calendar",
            };
            saves.push((mode_key(channel), mode.to_owned()));
        }
        if before.as_ref().map(|b| b.level) != Some(history.level) {
            saves.push((level_key(channel), history.level.key().to_owned()));
        }
        if !saves.is_empty() {
            Session::handle(ctx).update(ctx, |session, _| {
                for (key, value) in saves {
                    session.set_ui_state(&key, Some(value));
                }
            });
        }
    }

    /// The open chat's mode.
    fn mode(&self) -> Mode {
        self.channel
            .as_ref()
            .and_then(|channel| self.histories.get(channel))
            .map_or(Mode::Outline, |history| history.mode)
    }

    fn day_of(&self, post: &PostId, ctx: &ViewContext<Self>) -> Option<NaiveDate> {
        let store = Session::as_ref(ctx).store()?.read().ok()?;
        let at = store.posts.get(post)?.create_at;
        Some(Clock::of(&store).zone.date(at))
    }

    /// The label set editor of `channel`, from its set; other chats' sets to copy from.
    fn open_label_editor(&mut self, channel: ChannelId, ctx: &mut ViewContext<Self>) {
        let session = Session::as_ref(ctx);
        let (title, others) = {
            let store = session.store().and_then(|store| store.read().ok());
            let name = |id: &ChannelId| {
                store
                    .as_ref()
                    .and_then(|store| store.channel_name(id))
                    .unwrap_or_else(|| id.to_string())
            };
            let mut others: Vec<(String, mm_sense::LabelSet)> = session
                .sense()
                .and_then(|sense| sense.read().ok())
                .map(|sense| {
                    sense
                        .iter()
                        .filter(|(id, _)| **id != channel)
                        .filter_map(|(id, chat)| chat.labels.clone().map(|set| (name(id), set)))
                        .collect()
                })
                .unwrap_or_default();
            others.sort_by_key(|(name, _)| name.to_lowercase());
            (name(&channel), others)
        };
        let set = self.sense.as_ref().and_then(|sense| sense.labels.clone());
        // Suggestions where the model may read this chat.
        let model = Session::as_ref(ctx)
            .llm()
            .filter(|_| session.llm_allowed(&channel, ctx))
            .map(|setup| setup.endpoint.model_name());
        let editor = ctx.add_typed_action_view(|ctx| {
            LabelEditor::new(channel.clone(), title, set, others, model, ctx)
        });
        ctx.subscribe_to_view(&editor, |me, editor, event, ctx| {
            let channel = editor.as_ref(ctx).channel.clone();
            if let LabelEditorEvent::Suggest = event {
                Session::as_ref(ctx).send(Command::SenseSuggest(channel));
                return;
            }
            if let LabelEditorEvent::Save(labels) = event {
                log::info!(
                    "sense: label set of {channel} saved ({} labels)",
                    labels.as_ref().map_or(0, |set| set.len())
                );
                Session::as_ref(ctx).send(Command::SenseLabels {
                    channel,
                    labels: labels.clone(),
                });
            }
            me.label_editor = None;
            ctx.focus_self();
            ctx.notify();
        });
        self.label_editor = Some(editor);
        self.focus_menu = false;
        self.show_menu = false;
        self.segment_menu = None;
        ctx.notify();
    }

    /// The page's buttons with shortcuts shown now (ReportedIssues.md UI-002).
    pub fn shown_buttons(&self, app: &AppContext) -> Vec<HistoryButton> {
        let Some(channel) = &self.channel else {
            return Vec::new();
        };
        // an editor stands in for the page
        if self.label_editor.is_some() || self.llm_editor.is_some() {
            return Vec::new();
        }
        let history = self.histories.get(channel).cloned().unwrap_or_default();
        let mut shown = vec![
            HistoryButton::Outline,
            HistoryButton::Calendar,
            HistoryButton::ShowMenu,
        ];
        if history.range.is_some() {
            shown.push(HistoryButton::ClearRange);
        }
        if self
            .sense
            .as_deref()
            .is_some_and(|sense| !sense.segments.is_empty())
        {
            shown.extend([
                HistoryButton::FocusMenu,
                HistoryButton::PreviousFocus,
                HistoryButton::NextFocus,
            ]);
        }
        // the Outline's lines
        if history.mode == Mode::Outline {
            for line in self.lines.iter() {
                match line {
                    Line::DownloadRemaining(false) => shown.push(HistoryButton::DownloadRemaining),
                    Line::LoadOlder => shown.push(HistoryButton::LoadOlder),
                    Line::Server(Server::Offer) => shown.push(HistoryButton::SearchServer),
                    _ => {}
                }
            }
        }
        if !self.footer.is_empty() {
            if self.total > 0 {
                shown.extend([HistoryButton::Reanalyse, HistoryButton::Labels]);
            }
            if let Some((_, buttons)) = self.model_line(app) {
                shown.extend(buttons);
            }
        }
        shown
    }

    /// The language model's line in the footer: what it says and its buttons. It asks to allow
    /// the model, says its state in this chat, or (without one) offers to set one up.
    fn model_line(&self, app: &AppContext) -> Option<(String, Vec<HistoryButton>)> {
        let channel = self.channel.as_ref()?;
        let session = Session::as_ref(app);
        // the line above says Sense is off
        if !Session::sense_enabled(app) {
            return None;
        }
        if session.sense_mode(channel, app) == ChatMode::Off {
            return Some((String::new(), vec![HistoryButton::TurnOnSense]));
        }
        let mode = session.sense_mode(channel, app);
        Some(match session.llm() {
            None => (String::new(), vec![HistoryButton::SetUpModel]),
            Some(_) if mode != ChatMode::Llm => (
                "Language model: not used in this chat".to_owned(),
                vec![HistoryButton::UseModel],
            ),
            Some(setup) if !setup.consented => {
                let host = setup.endpoint.base();
                let host = host
                    .trim_start_matches("https://")
                    .trim_start_matches("http://");
                (
                    format!("Send chat text to {host} for topic titles?"),
                    vec![HistoryButton::AllowModel, HistoryButton::SetUpModel],
                )
            }
            Some(setup) => {
                let (open, error) = session.llm_status(channel);
                let mut state = format!("Language model: {}", setup.endpoint.model_name());
                if let Some(error) = error {
                    state.push_str(&format!(" · paused ({error})"));
                } else if open > 0 {
                    state.push_str(&format!(" · {open} to ask"));
                }
                (
                    state,
                    vec![HistoryButton::NoModelHere, HistoryButton::SetUpModel],
                )
            }
        })
    }

    /// The language model's line in the footer, from [`Self::model_line`].
    fn render_llm_line(&self, palette: &Palette, app: &AppContext) -> Option<Box<dyn Element>> {
        let (text, buttons) = self.model_line(app)?;
        let (font, size, link, muted) =
            (palette.font, palette.size - 3., palette.link, palette.muted);
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.,
                    Text::new_inline(text, font, size)
                        .with_color(muted)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            );
        let no_model = Session::as_ref(app).llm().is_none();
        for item in buttons {
            let (state, label) = match item {
                HistoryButton::TurnOnSense => (&self.bar_states[7], "Turn on"),
                HistoryButton::UseModel => (&self.bar_states[7], "Use it"),
                HistoryButton::NoModelHere => (&self.bar_states[7], "Not here"),
                HistoryButton::AllowModel => (&self.bar_states[6], "Allow"),
                _ if no_model => (&self.bar_states[5], "Language model…"),
                _ => (&self.bar_states[5], "Set up…"),
            };
            row.add_child(
                tooltip_button(
                    state.clone(),
                    item.tooltip(app),
                    ButtonTooltipPosition::AboveRight,
                    move |_| {
                        Container::new(
                            Text::new_inline(label, font, size)
                                .with_color(link)
                                .finish(),
                        )
                        .with_margin_left(8.)
                        .finish()
                    },
                )
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(HistoryAction::Press(item)))
                .finish(),
            );
        }
        Some(row.finish())
    }

    /// The language model's setup, in place of the Outline or Calendar.
    fn open_llm_editor(&mut self, ctx: &mut ViewContext<Self>) {
        let setup = Session::as_ref(ctx).llm().cloned();
        let editor = ctx.add_typed_action_view(|ctx| LlmEditor::new(setup.as_ref(), ctx));
        ctx.subscribe_to_view(&editor, |me, _, event, ctx| {
            if let LlmEditorEvent::Save {
                endpoint,
                tasks,
                key,
            } = event
            {
                let (endpoint, tasks, key) = (endpoint.clone(), *tasks, key.clone());
                Session::handle(ctx).update(ctx, |session, ctx| {
                    session.configure_llm(endpoint, tasks, key, ctx)
                });
            }
            me.llm_editor = None;
            ctx.focus_self();
            ctx.notify();
        });
        self.llm_editor = Some(editor);
        self.label_editor = None;
        ctx.notify();
    }

    /// Shows the Calendar's tooltip once the pointer has rested long enough.
    fn schedule_tip(&mut self, delay: std::time::Duration, ctx: &mut ViewContext<Self>) {
        let _ = ctx.spawn(
            async move { warpui::r#async::Timer::after(delay).await },
            |me, _, ctx| match me.calendar_state.tip_due() {
                TipDue::Show => ctx.notify(),
                TipDue::Later(delay) => me.schedule_tip(delay, ctx),
                TipDue::No => {}
            },
        );
    }

    /// Shows a post chosen in the Calendar: it is the current one in both modes; the
    /// Calendar doesn't scroll.
    fn show_from_calendar(&mut self, post: PostId, ctx: &mut ViewContext<Self>) {
        self.selected = Some(post.clone());
        self.current_post = Some(post.clone());
        self.chosen = None;
        self.update_current(ctx);
        ctx.emit(HistoryEvent::ShowPost(post));
        ctx.notify();
    }

    /// Opens the selected day (Enter, a click): shows its first message in the chat, and
    /// loads it where it isn't loaded, all of it or part of it (ReportedIssues.md CAL-001).
    fn open_day(&mut self, day: NaiveDate, ctx: &mut ViewContext<Self>) {
        let Some(model) = self.calendar.clone() else {
            return;
        };
        self.selected_day = Some(day);
        self.selected_segment = None;
        if model.gap(day).is_some() {
            self.load_days(day, day, ctx);
        }
        match model.first_post(day).cloned() {
            Some(post) => self.show_from_calendar(post, ctx),
            None => ctx.notify(),
        }
    }

    /// Opens a month (a click at All): shows its first day's first message in the chat, and
    /// loads its days not loaded (ReportedIssues.md CAL-001).
    fn open_month(&mut self, month: Month, ctx: &mut ViewContext<Self>) {
        let Some(model) = self.calendar.clone() else {
            return;
        };
        if model.month_gap(month).is_some() {
            let from = calendar::month_first(month).max(model.start);
            let to = calendar::month_last(month).min(model.end);
            self.load_days(from, to, ctx);
        }
        match model.first_day_of(month) {
            Some(day) => {
                self.selected_day = Some(day);
                self.selected_segment = None;
                if let Some(post) = model.first_post(day).cloned() {
                    self.show_from_calendar(post, ctx);
                }
            }
            None => self.selected_day = Some(calendar::month_first(month).max(model.start)),
        }
        ctx.notify();
    }

    /// Loads the chat's days `from` to `to`: the engine pages from the nearest loaded history
    /// towards them, and the Calendar shows their messages as they come.
    fn load_days(&self, from: NaiveDate, to: NaiveDate, ctx: &ViewContext<Self>) {
        let Some(channel) = self.channel.clone() else {
            return;
        };
        let session = Session::as_ref(ctx);
        let Some(zone) = session
            .store()
            .and_then(|store| store.read().ok())
            .map(|store| Clock::of(&store).zone)
        else {
            return;
        };
        let end = to.succ_opt().unwrap_or(to);
        session.send(Command::LoadSpan {
            channel,
            from: zone.day_start_ms(from),
            to: zone.day_start_ms(end),
        });
    }

    /// Moves the Calendar's selection to `day` (within the chat) and keeps it in view.
    fn select_day(&mut self, day: NaiveDate, ctx: &mut ViewContext<Self>) {
        let Some(model) = &self.calendar else {
            return;
        };
        let day = day.clamp(model.start, model.end);
        self.selected_day = Some(day);
        self.selected_segment = None;
        self.calendar_state.ensure_visible(day);
        ctx.notify();
    }

    /// Whether a day has a search match or a segment of the focus (Alt+PageUp/PageDown).
    fn marked(&self, day: NaiveDate) -> bool {
        let Some(model) = &self.calendar else {
            return false;
        };
        if !model.is_active(day) {
            return false;
        }
        if self.marking.matches.is_some() {
            return self
                .marking
                .matches
                .as_ref()
                .is_some_and(|matches| matches.get(&day).is_some_and(|&n| n > 0))
                || self
                    .marking
                    .date_span
                    .is_some_and(|span| span.contains(day));
        }
        match (self.focus, &self.sense) {
            (Some(focus), Some(sense)) => model.day(day).is_some_and(|info| {
                info.entries
                    .iter()
                    .any(|&(k, _)| k.is_some_and(|k| focus.contains(sense, k)))
            }),
            _ => true,
        }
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
        let history_state = self.chat_history(&channel, ctx);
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
        let files_on = search.is_toggle_on(FILES_TOGGLE);
        let mut posts = history::messages(&store, &channel);
        self.total = posts.len();
        let clock = Clock::of(&store);
        let calendar_mode = history_state.mode == Mode::Calendar;
        let filtered = history_state.show != Show::All || history_state.range.is_some();
        // The messages as the Calendar and the filter see them, oldest first.
        let cal_posts: Vec<CalPost> = if calendar_mode || filtered {
            let me = store.me.clone();
            let keys: Vec<String> = store
                .mention_search_keys()
                .iter()
                .map(|key| key.to_lowercase())
                .collect();
            let mut cache = self.marks.borrow_mut();
            let mut out: Vec<CalPost> = posts
                .iter()
                .map(|post| {
                    let marks = match cache.get(&post.id) {
                        Some((update_at, marks)) if *update_at == post.update_at => *marks,
                        _ => {
                            let marks = calendar::marks_of(post, &me, &keys);
                            cache.insert(post.id.clone(), (post.update_at, marks));
                            marks
                        }
                    };
                    CalPost {
                        id: post.id.clone(),
                        at: post.create_at,
                        user: post.user_id.clone(),
                        marks,
                    }
                })
                .collect();
            out.sort_by_key(|post| post.at);
            out
        } else {
            Vec::new()
        };
        let only: Option<HashSet<PostId>> = filtered.then(|| {
            cal_posts
                .iter()
                .filter(|post| history_state.show.passes(post))
                .filter(|post| {
                    history_state
                        .range
                        .is_none_or(|(from, to)| (from..=to).contains(&clock.zone.date(post.at)))
                })
                .map(|post| post.id.clone())
                .collect()
        });
        self.matches = match &matcher {
            Some(matcher) if messages_on => Some(Arc::new(self.find(
                &store,
                &channel,
                &posts,
                matcher,
                &query,
                dir.as_deref(),
            ))),
            Some(_) if files_on => Some(Arc::default()),
            _ => None,
        };
        let file_search = match &matcher {
            Some(matcher) if files_on => {
                Some(self.search_files(&channel, matcher, query.trim(), dir.as_deref()))
            }
            _ => None,
        };
        if let (Some(matches), Some(only)) = (&mut self.matches, &only) {
            Arc::make_mut(matches).retain(|id| only.contains(id));
        }
        // "Show: From…": the chat's authors, most messages first.
        let mut counts: HashMap<&UserId, usize> = HashMap::new();
        for post in &posts {
            if post.user_id != store.me && !post.is_system() {
                *counts.entry(&post.user_id).or_default() += 1;
            }
        }
        let mut authors: Vec<(&UserId, usize)> = counts.into_iter().collect();
        authors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        self.authors = Rc::new(
            authors
                .into_iter()
                .take(AUTHORS)
                .map(|(id, _)| {
                    (
                        id.clone(),
                        store.user_name(id).unwrap_or_else(|| id.to_string()),
                    )
                })
                .collect(),
        );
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
        // 📎: messages with matching files match too.
        let mut coverage = None;
        self.file_matches = match (file_search, &matcher) {
            (Some((hits, covered)), Some(matcher)) => {
                coverage = Some(covered);
                let mut found = history::file_matches(hits, &posts, |text| matcher.is_match(text));
                if let Some(only) = &only {
                    found.retain(|id, _| only.contains(id) || from_server.contains(id));
                }
                if let Some(matches) = &mut self.matches {
                    Arc::make_mut(matches).extend(found.keys().cloned());
                }
                found
            }
            _ => HashMap::new(),
        };
        // Oldest first.
        posts.sort_by_key(|post| (post.create_at, post.id.clone()));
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
            only: only.as_ref(),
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
        if let Some(coverage) = &coverage {
            if self.downloading.as_ref() == Some(&channel)
                && !files_explorer::has_remaining(coverage)
            {
                self.downloading = None;
            }
            let files: usize = self.file_matches.values().map(Vec::len).sum();
            let (searched, gaps) = files_explorer::coverage_lines(coverage, Some(files), 0);
            lines.push(Line::Coverage(format!("Files: {searched}")));
            line_entries.push(placeholder());
            if matches!(matcher, Some(Matcher::Regex(_))) {
                lines.push(Line::Coverage(
                    "File contents are searched by words: turn off regex".to_owned(),
                ));
                line_entries.push(placeholder());
            }
            if !gaps.is_empty() {
                lines.push(Line::Coverage(gaps));
                line_entries.push(placeholder());
            }
            if files_explorer::has_remaining(coverage) {
                lines.push(Line::DownloadRemaining(
                    self.downloading.as_ref() == Some(&channel),
                ));
                line_entries.push(placeholder());
            }
        }
        let searching = matcher.is_some();
        for entry in entries {
            let kept = entry.clone();
            let message = match &entry {
                Entry::Message { post, depth } => Some((post.clone(), *depth)),
                _ => None,
            };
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
            if let Some((post, depth)) = message
                && let Some(files) = self.file_matches.get(&post)
            {
                let owner = lines.len() - 1;
                for file in files {
                    lines.push(Line::File(Box::new(FileLine {
                        post: post.clone(),
                        owner,
                        name: file.name.clone(),
                        snippet: file.snippet.clone(),
                        depth: depth + 1,
                    })));
                    line_entries.push(placeholder());
                }
            }
        }
        if !lines.iter().any(|line| line.post().is_some()) {
            line_entries.push(placeholder());
            lines.push(Line::Note(match (searching, timeline) {
                (true, _) => "No matches in the local history.".to_owned(),
                (false, None) => "Loading…".to_owned(),
                (false, Some(_)) => "No messages yet.".to_owned(),
            }));
        }
        // The strip on MapWrap: the matches loaded in the chat, by time.
        let strip = self.matches.as_ref().map(|matches| {
            let mut times: Vec<(i64, PostId)> = posts
                .iter()
                .filter(|post| matches.contains(&post.id) && !from_server.contains(&post.id))
                .map(|post| (post.create_at, post.id.clone()))
                .collect();
            times.sort();
            (channel.clone(), Rc::new(times))
        });
        if strip != self.sent_matches {
            self.sent_matches = strip.clone();
            ctx.emit(HistoryEvent::Matches(strip));
        }
        let now = chrono::Utc::now().timestamp_millis();
        let today = clock.today(now);
        self.today = Some(today);
        self.clock = Some(clock);
        let date_query = matcher
            .as_ref()
            .filter(|_| topics_on)
            .and_then(|_| calendar::parse_date(&query, today));
        if calendar_mode {
            let gaps = history::gaps(&store, &channel, now);
            let model = CalendarModel::build(&calendar::Source {
                posts: &cal_posts,
                sense: sense.as_deref(),
                clock: &clock,
                last_viewed_at: store
                    .channel_members
                    .get(&channel)
                    .map(|member| member.last_viewed_at),
                gaps: &gaps,
                created_at: store
                    .channels
                    .get(&channel)
                    .map(|channel| channel.create_at),
                today,
                show: &history_state.show,
            });
            // Matches per day: matching messages, and segments whose title or topic matches.
            let mut day_matches: HashMap<NaiveDate, usize> = HashMap::new();
            let mut hit_segments: HashSet<usize> = HashSet::new();
            if let Some(matches) = &self.matches {
                for post in &cal_posts {
                    if matches.contains(&post.id) {
                        *day_matches.entry(clock.zone.date(post.at)).or_default() += 1;
                        if let Some(k) = sense
                            .as_deref()
                            .and_then(|sense| sense.segment_of(&post.id))
                        {
                            hit_segments.insert(k);
                        }
                    }
                }
            }
            if let (Some(matcher), true, Some(sense)) = (&matcher, topics_on, sense.as_deref()) {
                let name = |topic: Option<&mm_sense::Topic>| {
                    topic.is_some_and(|topic| {
                        !topic.name.is_empty() && matcher.is_match(&topic.name)
                    })
                };
                let hits: HashSet<usize> = sense
                    .segments
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| {
                        matcher.is_match(&s.title)
                            || name(sense.specific.get(s.specific))
                            || name(sense.broad.get(s.broad))
                    })
                    .map(|(k, _)| k)
                    .collect();
                for (date, day) in &model.days {
                    let n = day
                        .entries
                        .iter()
                        .filter(|(k, n)| *n > 0 && k.is_some_and(|k| hits.contains(&k)))
                        .count();
                    if n > 0 {
                        *day_matches.entry(*date).or_default() += n;
                    }
                }
                hit_segments.extend(hits);
            }
            self.marking = Marking {
                matches: matcher.is_some().then_some(day_matches),
                hit_segments,
                date_span: date_query,
                ..Marking::default()
            };
            self.date_note = date_query.and_then(|span| calendar::out_of_range(&span, &model));
            if date_query != self.date_query
                && let Some(span) = date_query
            {
                self.calendar_state
                    .reveal(span.from.max(model.start).min(model.end), None);
            }
            self.calendar = Some(Rc::new(model));
        } else {
            self.calendar = None;
            self.marking = Marking::default();
            self.date_note = None;
        }
        self.date_query = date_query;
        if self.selected_day.is_none()
            && let Some(post) = &self.current_post
            && let Some(at) = store.posts.get(post).map(|post| post.create_at)
        {
            self.selected_day = Some(clock.zone.date(at));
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
        let enabled = Session::sense_enabled(ctx);
        let chat_off = Session::as_ref(ctx).sense_mode(&channel, ctx) == ChatMode::Off;
        self.sense_footer = match &sense {
            Some(sense) => format!(
                "Sense: {} · {} segment{}",
                level_name(sense.level),
                sense.segments.len(),
                if sense.segments.len() == 1 { "" } else { "s" }
            ),
            None if !enabled => "Sense: off (Settings › Sense)".to_owned(),
            None if chat_off => "Sense: off for this chat".to_owned(),
            None if self.total > 0 => "Sense: not analysed yet".to_owned(),
            None => String::new(),
        };
        // While the model reads the chat (MatterLite-Sense.md §6, footer progress).
        if let Some((done, total)) = self.embedding.get(&channel) {
            self.sense_footer
                .push_str(&format!(" · embedding {done} of {total}"));
        }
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
        let list = UniformList::new(self.list_state.clone(), lines.len(), move |range, app| {
            // collected: the lines' tooltips need the app, which the list's iterator can't keep
            range
                .map(|index| {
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
                        app,
                    )
                })
                .collect::<Vec<_>>()
                .into_iter()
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

    /// "◆ Outline ▦ Calendar   Week Month Year All", then "Show: All messages ▾", the range
    /// chip and what a date query says.
    fn render_mode_bar(
        &self,
        history: &ChatHistory,
        palette: &Palette,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let accent = appearance.theme().accent().into_solid();
        let font = palette.font;
        let size = palette.size - 2.;
        let (text, muted) = (palette.text, palette.muted);
        // the page's buttons and the Calendar's levels have a shortcut and a tooltip
        let button = |state: &MouseStateHandle, label: String, on: bool, action: HistoryAction| {
            let item = HistoryButton::ALL
                .into_iter()
                .find(|item| item.action() == action);
            let draw = move |over: bool| {
                let color = if on {
                    ColorU::white()
                } else if over {
                    text
                } else {
                    muted
                };
                let mut container = Container::new(
                    Text::new_inline(label.clone(), font, size)
                        .with_color(color)
                        .finish(),
                )
                .with_horizontal_padding(7.)
                .with_vertical_padding(2.)
                .with_corner_radius(warpui::elements::CornerRadius::with_all(
                    warpui::elements::Radius::Pixels(4.),
                ));
                if on {
                    container = container.with_background_color(accent);
                } else if over {
                    container = container.with_background_color(fade(text, 0.08));
                }
                container.finish()
            };
            let tip = match (item, &action) {
                (Some(item), _) => Some(item.tooltip(app)),
                (None, HistoryAction::SetLevel(level)) => Some(shortcut_tooltip(
                    app,
                    level_description(*level),
                    level_shortcut(*level),
                )),
                _ => None,
            };
            let action = item.map_or(action, HistoryAction::Press);
            let hoverable = match tip {
                Some(tip) => tooltip_button(state.clone(), tip, ButtonTooltipPosition::Below, draw),
                None => Hoverable::new(state.clone(), move |mouse| {
                    draw(mouse.is_mouse_over_element())
                }),
            };
            hoverable
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .finish()
        };
        let calendar = history.mode == Mode::Calendar;
        let mut modes = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.)
            .with_child(button(
                &self.mode_states[0],
                "◆ Outline".to_owned(),
                !calendar,
                HistoryAction::SetMode(Mode::Outline),
            ))
            .with_child(button(
                &self.mode_states[1],
                "▦ Calendar".to_owned(),
                calendar,
                HistoryAction::SetMode(Mode::Calendar),
            ));
        if calendar {
            modes.add_child(Expanded::new(1., Empty::new().finish()).finish());
            for (index, level) in Level::ALL.into_iter().enumerate() {
                modes.add_child(button(
                    &self.mode_states[2 + index],
                    level.name().to_owned(),
                    history.level == level,
                    HistoryAction::SetLevel(level),
                ));
            }
        }
        let show_name = match &history.show {
            Show::From(user) => format!(
                "From {}",
                self.authors
                    .iter()
                    .find(|(id, _)| id == user)
                    .map_or("…", |(_, name)| name.as_str())
            ),
            show => show.name().to_owned(),
        };
        let mut filters = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.)
            .with_child(
                SavePosition::new(
                    button(
                        &self.mode_states[6],
                        format!("Show: {show_name} ▾"),
                        false,
                        HistoryAction::ToggleShowMenu,
                    ),
                    SHOW_POSITION,
                )
                .finish(),
            );
        if let Some((from, to)) = history.range {
            let label = if from == to {
                format!("{} ×", from.format("%-d %b %Y"))
            } else if from.year() == to.year() {
                format!("{} – {} ×", from.format("%-d %b"), to.format("%-d %b %Y"))
            } else {
                format!(
                    "{} – {} ×",
                    from.format("%-d %b %Y"),
                    to.format("%-d %b %Y")
                )
            };
            filters.add_child(button(
                &self.mode_states[7],
                label,
                true,
                HistoryAction::ClearRange,
            ));
        }
        if let Some(note) = &self.date_note {
            filters.add_child(
                Shrinkable::new(
                    1.,
                    Text::new_inline(note.clone(), font, size)
                        .with_color(muted)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            );
        }
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(4.)
                .with_child(modes.finish())
                .with_child(filters.finish())
                .finish(),
        )
        .with_horizontal_padding(10.)
        .with_vertical_padding(4.)
        .finish()
    }

    fn render_calendar(
        &self,
        history: &ChatHistory,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let (Some(model), Some(today), Some(clock)) =
            (self.calendar.clone(), self.today, self.clock)
        else {
            return Empty::new().finish();
        };
        let palette = Palette::of(appearance);
        let settings = HistorySettings::as_ref(app);
        let input = CalendarInput {
            model,
            sense: self.sense.clone(),
            level: history.level,
            week_start: *settings.week_start.value(),
            weekends: *settings.calendar_weekends.value(),
            today,
            clock,
            marking: Rc::new(Marking {
                selected: self.selected_day,
                selected_segment: self.selected_segment,
                range: history.range,
                focus: self.focus,
                ..self.marking.clone()
            }),
            menu_open: self.segment_menu.is_some() || self.show_menu || self.focus_menu,
        };
        let calendar = Calendar::new(
            input,
            self.calendar_state.clone(),
            CalendarColors::of(appearance),
            palette.font,
            palette.size,
            |action, ctx| ctx.dispatch_typed_action(HistoryAction::Calendar(action)),
        )
        .finish();
        SavePosition::new(calendar, CALENDAR_POSITION).finish()
    }

    /// A menu of `items`, closed by `close`.
    /// `button`: the saved position of the button that opened the menu; a click on it only
    /// closes the menu.
    fn render_menu(
        items: Vec<MenuItem<HistoryAction>>,
        states: &[MouseStateHandle],
        close: HistoryAction,
        button: Option<&'static str>,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let items = items.into_iter().map(MenuRow::from).collect();
        let menu = render_menu(vec![items], states, MENU_WIDTH, appearance);
        let menu =
            Dismiss::new(menu).on_dismiss(move |ctx, _| ctx.dispatch_typed_action(close.clone()));
        match button {
            Some(button) => menu.with_anchor_position(button).finish(),
            None => menu.finish(),
        }
    }

    /// "Show:": all messages, mine, mentions, with files, pinned, from an author.
    fn render_show_menu(&self, history: &ChatHistory, appearance: &Appearance) -> Box<dyn Element> {
        let item = |label: String, show: Show| {
            let current = show == history.show;
            MenuItem::new(label, HistoryAction::SetShow(show)).current(current)
        };
        let mut items: Vec<MenuItem<HistoryAction>> = [
            Show::All,
            Show::Mine,
            Show::Mentions,
            Show::Files,
            Show::Pinned,
        ]
        .into_iter()
        .map(|show| item(show.name().to_owned(), show))
        .collect();
        for (user, name) in self.authors.iter() {
            items.push(item(format!("From {name}"), Show::From(user.clone())));
        }
        Self::render_menu(
            items,
            &self.show_states,
            HistoryAction::CloseShowMenu,
            Some(SHOW_POSITION),
            appearance,
        )
    }

    /// A right-click on a segment in the Calendar: focus its topic or broad topic, clear the
    /// focus, show it in the chat.
    fn render_segment_menu(
        &self,
        segment: usize,
        appearance: &Appearance,
    ) -> Option<Box<dyn Element>> {
        let sense = self.sense.as_deref()?;
        let s = sense.segments.get(segment)?;
        let dark = is_dark(appearance);
        let colour = || Some(dot(topic_color(s.broad, dark)));
        let mut items = Vec::new();
        let specific = TopicFocus::Specific(s.specific);
        items.push(
            MenuItem::new(
                format!("Focus on {}", specific.name(sense)),
                HistoryAction::SegmentFocus(Some(specific)),
            )
            .with_leading(colour()),
        );
        if sense.has_lanes() {
            let broad = TopicFocus::Broad(s.broad);
            items.push(
                MenuItem::new(
                    format!("Focus on {}", broad.name(sense)),
                    HistoryAction::SegmentFocus(Some(broad)),
                )
                .with_leading(colour()),
            );
        }
        if self.focus.is_some() {
            items.push(MenuItem::new(
                "Clear the focus",
                HistoryAction::SegmentFocus(None),
            ));
        }
        items.push(MenuItem::new(
            "Show in the chat",
            HistoryAction::ShowSegment(segment),
        ));
        Some(Self::render_menu(
            items,
            &self.segment_menu_states,
            HistoryAction::CloseSegmentMenu,
            None,
            appearance,
        ))
    }

    /// "Focus: All topics ▾   ◀ ▶   12 segments, 340 messages", for an analysed chat.
    fn render_focus_bar(&self, palette: &Palette, app: &AppContext) -> Option<Box<dyn Element>> {
        let sense = self.sense.as_deref()?;
        if sense.segments.is_empty() {
            return None;
        }
        let font = palette.font;
        let size = palette.size - 2.;
        let name = self
            .focus
            .map_or_else(|| "All topics".to_owned(), |focus| focus.name(sense));
        let button = |state: &MouseStateHandle, text: String, item: HistoryButton| {
            let palette = palette.clone();
            let tip = item.tooltip(app);
            tooltip_button(
                state.clone(),
                tip,
                ButtonTooltipPosition::Below,
                move |over| {
                    let mut container = Container::new(
                        Text::new_inline(text.clone(), font, size)
                            .with_color(palette.text)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .with_horizontal_padding(6.)
                    .with_vertical_padding(2.)
                    .with_corner_radius(
                        warpui::elements::CornerRadius::with_all(warpui::elements::Radius::Pixels(
                            4.,
                        )),
                    );
                    if over {
                        container = container.with_background_color(fade(palette.text, 0.08));
                    }
                    container.finish()
                },
            )
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(HistoryAction::Press(item)))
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
                            HistoryButton::FocusMenu,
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
                HistoryButton::PreviousFocus,
            ))
            .with_child(button(
                &self.bar_states[2],
                "▶".to_owned(),
                HistoryButton::NextFocus,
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
        let colors = MenuColors::of(appearance);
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
                    let hovered = mouse.is_hovered();
                    let indent = if item.child { 18. } else { 0. };
                    let mut container = Container::new(row.finish())
                        .with_padding_left(MenuColors::left_padding(indent))
                        .with_padding_right(12.)
                        .with_vertical_padding(4.)
                        .with_border(colors.current_bar(chosen, hovered));
                    if hovered {
                        container = container.with_background(colors.hover);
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
        let list = ConstrainedBox::new(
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
        .with_height(height)
        .finish();
        let menu = menu_card(list, FOCUS_MENU_WIDTH, appearance);
        Dismiss::new(menu)
            .on_dismiss(|ctx, _| ctx.dispatch_typed_action(HistoryAction::CloseFocusMenu))
            .with_anchor_position(FOCUS_POSITION)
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

fn mode_key(channel: &ChannelId) -> String {
    format!("history_mode.{channel}")
}

fn level_key(channel: &ChannelId) -> String {
    format!("calendar_level.{channel}")
}

/// The Calendar's keys (MatterLite-Calendar.md §14), while it is shown.
/// The name of the shortcut of a Calendar level's button (ReportedIssues.md UI-002).
fn level_shortcut(level: Level) -> &'static str {
    match level {
        Level::Week => "calendar:week_level",
        Level::Month => "calendar:month_level",
        Level::Year => "calendar:year_level",
        Level::All => "calendar:all_level",
    }
}

/// What a Calendar level's button shows, for its tooltip and the Shortcuts page.
fn level_description(level: Level) -> &'static str {
    match level {
        Level::Week => "Show the Calendar's days week by week",
        Level::Month => "Show the Calendar month by month",
        Level::Year => "Show the Calendar year by year",
        Level::All => "Show the Calendar's whole history",
    }
}

pub(crate) fn init(app: &mut AppContext) {
    use ml_workspace::keybindings::{self, group};
    use warpui::keymap::macros::*;
    use warpui::keymap::{EditableBinding, FixedBinding};
    // the page's buttons and search bar toggles (ReportedIssues.md UI-002), without keys but
    // Regex and Case sensitive (Alt+R, Alt+C)
    let mut buttons = shortcut_bindings(
        &search_options(),
        "HistoryPane",
        group::TOOL_PANEL,
        HistoryAction::SearchToggle,
    );
    buttons.extend(HistoryButton::ALL.map(|item| {
        EditableBinding::new(
            item.shortcut(),
            keybindings::described(item.description()),
            HistoryAction::Press(item),
        )
        .with_context_predicate(id!("HistoryPane"))
        .with_group(group::TOOL_PANEL)
    }));
    app.register_editable_bindings(buttons);
    let calendar = || id!("HistoryPane") & id!(CALENDAR_SHOWN);
    let binding = |name: &'static str, description: &str, action: HistoryAction, keys: &str| {
        EditableBinding::new(name, keybindings::described(description), action)
            .with_context_predicate(calendar())
            .with_group(group::CALENDAR)
            .with_key_binding(keys)
    };
    app.register_editable_bindings([
        binding(
            "calendar:previous_day",
            "Previous day",
            HistoryAction::MoveDay(-1),
            "left",
        ),
        binding(
            "calendar:next_day",
            "Next day",
            HistoryAction::MoveDay(1),
            "right",
        ),
        binding(
            "calendar:previous_week",
            "A week back",
            HistoryAction::MoveDay(-7),
            "up",
        ),
        binding(
            "calendar:next_week",
            "A week forward",
            HistoryAction::MoveDay(7),
            "down",
        ),
        binding(
            "calendar:previous_page",
            "A page back",
            HistoryAction::MovePage { forward: false },
            "pageup",
        ),
        binding(
            "calendar:next_page",
            "A page forward",
            HistoryAction::MovePage { forward: true },
            "pagedown",
        ),
        binding("calendar:today", "Today", HistoryAction::Today, "home"),
        binding(
            "calendar:open_day",
            "Open the selected day in the chat",
            HistoryAction::OpenSelected,
            "enter",
        ),
        binding(
            "calendar:zoom_in",
            "Zoom the Calendar in",
            HistoryAction::Zoom { out: false },
            "cmdorctrl-=",
        ),
        binding(
            "calendar:zoom_out",
            "Zoom the Calendar out",
            HistoryAction::Zoom { out: true },
            "cmdorctrl--",
        ),
        binding(
            level_shortcut(Level::Week),
            "Calendar week level",
            HistoryAction::SetLevel(Level::Week),
            "cmdorctrl-0",
        ),
        binding(
            "calendar:previous_marked",
            "Previous focused or matching day",
            HistoryAction::StepMarked { forward: false },
            "alt-pageup",
        ),
        binding(
            "calendar:next_marked",
            "Next focused or matching day",
            HistoryAction::StepMarked { forward: true },
            "alt-pagedown",
        ),
        EditableBinding::new(
            "calendar:go_to_date",
            keybindings::described("Go to date"),
            HistoryAction::GoToDate,
        )
        .with_context_predicate(id!("HistoryPane"))
        .with_group(group::CALENDAR)
        .with_key_binding("cmdorctrl-shift-G"),
    ]);
    // the other levels' buttons, without keys (ReportedIssues.md UI-002)
    app.register_editable_bindings([Level::Month, Level::Year, Level::All].map(|level| {
        EditableBinding::new(
            level_shortcut(level),
            keybindings::described(level_description(level)),
            HistoryAction::SetLevel(level),
        )
        .with_context_predicate(calendar())
        .with_group(group::CALENDAR)
    }));
    app.register_fixed_bindings([FixedBinding::new(
        "escape",
        HistoryAction::ClearRange,
        id!("HistoryPane") & id!(RANGE_SET),
    )]);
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
    app: &AppContext,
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
            // A matching message is the current line when it is the message being read.
            let is_selected = state.selected == Some(&post.id) || current;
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
        Line::File(file) => {
            let (text, highlighted) = files_explorer::snippet_text(&file.snippet);
            let (text, highlighted) = history::lead_to_match(&text, &highlighted, SNIPPET_LEAD);
            let name = if file.name.is_empty() {
                "attachment".to_owned()
            } else {
                file.name.clone()
            };
            let palette = palette.clone();
            let post = file.post.clone();
            let owner = file.owner;
            let depth = file.depth;
            let dim = state.dim;
            Hoverable::new(mouse_state, move |mouse| {
                let muted = if dim {
                    fade(palette.muted, 0.35)
                } else {
                    palette.muted
                };
                let text_color = if dim {
                    fade(palette.text, 0.35)
                } else {
                    palette.text
                };
                let mut words = Text::new_inline(text.clone(), font, size - 1.)
                    .with_color(muted)
                    .with_clip(ClipConfig::ellipsis());
                if !highlighted.is_empty() {
                    words = words.with_highlights([HighlightedRange {
                        highlight: Highlight::new()
                            .with_foreground_color(text_color)
                            .with_properties(Properties::default().weight(Weight::Bold)),
                        highlight_indices: highlighted.clone(),
                    }]);
                }
                let row = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Container::new(icon(Icon::Paperclip, muted, size - 1.))
                            .with_margin_right(4.)
                            .finish(),
                    )
                    .with_child(
                        Container::new(
                            Text::new_inline(name.clone(), font, size - 1.)
                                .with_color(text_color)
                                .finish(),
                        )
                        .with_margin_right(8.)
                        .finish(),
                    )
                    .with_child(Shrinkable::new(1., words.finish()).finish());
                let mut container = Container::new(row.finish())
                    .with_padding_left(12. + TIME_WIDTH + 14. * f32::from(depth.saturating_sub(1)))
                    .with_padding_right(12.)
                    .with_vertical_padding(4.);
                if mouse.is_hovered() {
                    container = container.with_background_color(fade(palette.text, 0.05));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(HistoryAction::Show {
                    post: post.clone(),
                    line: owner,
                })
            })
            .finish()
        }
        Line::Coverage(note) => Container::new(
            Text::new_inline(note.clone(), font, size - 1.)
                .with_color(palette.muted)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
        )
        .with_horizontal_padding(12.)
        .with_vertical_padding(4.)
        .finish(),
        Line::DownloadRemaining(true) => Container::new(
            Text::new_inline("Downloading the remaining files…", font, size - 1.)
                .with_color(palette.muted)
                .finish(),
        )
        .with_horizontal_padding(12.)
        .with_vertical_padding(4.)
        .finish(),
        Line::DownloadRemaining(false) => tooltip_button(
            mouse_state,
            HistoryButton::DownloadRemaining.tooltip(app),
            ButtonTooltipPosition::Above,
            {
                let palette = palette.clone();
                move |_| {
                    Container::new(
                        Text::new_inline("Download & search remaining", font, size - 1.)
                            .with_color(palette.link)
                            .finish(),
                    )
                    .with_horizontal_padding(12.)
                    .with_vertical_padding(4.)
                    .finish()
                }
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(HistoryAction::Press(HistoryButton::DownloadRemaining))
        })
        .finish(),
        Line::LoadOlder => tooltip_button(
            mouse_state,
            HistoryButton::LoadOlder.tooltip(app),
            ButtonTooltipPosition::Above,
            {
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
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(HistoryAction::Press(HistoryButton::LoadOlder))
        })
        .finish(),
        Line::Server(Server::Offer) => tooltip_button(
            mouse_state,
            HistoryButton::SearchServer.tooltip(app),
            ButtonTooltipPosition::Above,
            {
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
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(|ctx, _, _| {
            ctx.dispatch_typed_action(HistoryAction::Press(HistoryButton::SearchServer))
        })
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

    fn keymap_context(&self, _: &AppContext) -> warpui::keymap::Context {
        let mut context = Self::default_keymap_context();
        if self.mode() == Mode::Calendar && self.channel.is_some() {
            context.set.insert(CALENDAR_SHOWN);
        }
        if self
            .channel
            .as_ref()
            .and_then(|channel| self.histories.get(channel))
            .is_some_and(|history| history.range.is_some())
        {
            context.set.insert(RANGE_SET);
        }
        context
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        // In the Calendar the pane keeps the focus, for its keys.
        if focus_ctx.is_self_focused() && self.mode() != Mode::Calendar {
            self.search.update(ctx, |search, ctx| search.focus(ctx));
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let history = self
            .channel
            .as_ref()
            .and_then(|channel| self.histories.get(channel))
            .cloned()
            .unwrap_or_default();
        let body = if self.channel.is_some() && history.mode == Mode::Calendar {
            self.render_calendar(&history, appearance, app)
        } else if self.channel.is_some() {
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
                for (state, label, item) in [
                    (&self.bar_states[3], "Re-analyse", HistoryButton::Reanalyse),
                    (&self.bar_states[4], "Labels…", HistoryButton::Labels),
                ] {
                    row.add_child(
                        tooltip_button(
                            state.clone(),
                            item.tooltip(app),
                            ButtonTooltipPosition::AboveRight,
                            move |_| {
                                Container::new(
                                    Text::new_inline(label, font, size)
                                        .with_color(link)
                                        .finish(),
                                )
                                .with_margin_left(8.)
                                .finish()
                            },
                        )
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| {
                            ctx.dispatch_typed_action(HistoryAction::Press(item))
                        })
                        .finish(),
                    );
                }
            }
            let mut lines = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(3.)
                .with_child(line(&self.footer))
                .with_child(row.finish());
            if let Some(model_line) = self.render_llm_line(&palette, app) {
                lines.add_child(model_line);
            }
            Container::new(lines.finish())
                .with_horizontal_padding(12.)
                .with_vertical_padding(6.)
                .with_border(warpui::elements::Border::top(1.).with_border_color(palette.border))
                .finish()
        };
        let mut column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(ChildView::new(&self.search).finish());
        if let Some(editor) = &self.label_editor {
            column.add_child(Shrinkable::new(1., ChildView::new(editor).finish()).finish());
            return column.finish();
        }
        if let Some(editor) = &self.llm_editor {
            column.add_child(Shrinkable::new(1., ChildView::new(editor).finish()).finish());
            return column.finish();
        }
        if self.channel.is_some() {
            column.add_child(self.render_mode_bar(&history, &palette, app));
        }
        if self.channel.is_some()
            && let Some(bar) = self.render_focus_bar(&palette, app)
        {
            column.add_child(bar);
        }
        column.add_child(Shrinkable::new(1., body).finish());
        column.add_child(footer);
        let mut stack = Stack::new().with_child(column.finish());
        if self.show_menu {
            stack.add_positioned_overlay_child(
                self.render_show_menu(&history, appearance),
                OffsetPositioning::offset_from_save_position_element(
                    SHOW_POSITION,
                    pathfinder_geometry::vector::vec2f(0., 4.),
                    PositionedElementOffsetBounds::WindowByPosition,
                    PositionedElementAnchor::BottomLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
        if let Some((segment, at)) = self.segment_menu
            && history.mode == Mode::Calendar
            && let Some(menu) = self.render_segment_menu(segment, appearance)
        {
            stack.add_positioned_overlay_child(
                menu,
                OffsetPositioning::offset_from_save_position_element(
                    CALENDAR_POSITION,
                    at,
                    PositionedElementOffsetBounds::WindowByPosition,
                    PositionedElementAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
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
            HistoryAction::Press(item) => {
                if self.shown_buttons(ctx).contains(item) {
                    self.handle_action(&item.action(), ctx);
                }
            }
            HistoryAction::SearchToggle(toggle) => {
                let toggle = *toggle;
                self.search.update(ctx, |bar, ctx| bar.press(toggle, ctx));
            }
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
            HistoryAction::DownloadRemaining => {
                let Some(reader) = self.reader.as_mut() else {
                    return;
                };
                let files = match mm_cache::explorer_files(reader) {
                    Ok(files) => files_explorer::remaining(&files, Some(&channel)),
                    Err(error) => {
                        log::warn!("history: the chat's files: {error}");
                        return;
                    }
                };
                if !files.is_empty() {
                    Session::as_ref(ctx).send(Command::DownloadFiles(files));
                    self.downloading = Some(channel);
                    self.refresh(ctx);
                }
            }
            HistoryAction::SearchServer => {
                let query = self.search.as_ref(ctx).query(ctx).trim().to_owned();
                if query.is_empty() {
                    return;
                }
                self.searching = Some((channel.clone(), query.clone()));
                // The range limits the server's search too.
                let query = match self.histories.get(&channel).and_then(|h| h.range) {
                    Some((from, to)) => format!(
                        "{query} after:{} before:{}",
                        (from - Days::new(1)).format("%Y-%m-%d"),
                        (to + Days::new(1)).format("%Y-%m-%d")
                    ),
                    None => query,
                };
                let files = self.search.as_ref(ctx).is_toggle_on(FILES_TOGGLE);
                Session::as_ref(ctx).send(Command::SearchChannel {
                    channel,
                    query,
                    files,
                });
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
            HistoryAction::Labels => self.open_label_editor(channel, ctx),
            HistoryAction::LlmSetup => self.open_llm_editor(ctx),
            HistoryAction::LlmAllow(allowed) => {
                Session::handle(ctx).update(ctx, |session, ctx| session.allow_llm(*allowed, ctx));
            }
            HistoryAction::SenseMode(mode) => {
                Session::handle(ctx).update(ctx, |session, ctx| {
                    session.set_sense_mode(&channel, *mode, ctx)
                });
            }
            HistoryAction::SetMode(mode) => {
                let mut history = self.chat_history(&channel, ctx);
                if history.mode == *mode {
                    return;
                }
                history.mode = *mode;
                self.save_history(&channel, history, ctx);
                match mode {
                    Mode::Calendar => match self.selected_day {
                        Some(day) => self.calendar_state.reveal(day, None),
                        None => self.calendar_state.to_end(),
                    },
                    Mode::Outline => {
                        if let Some(post) = self.current_post.clone() {
                            self.open_month_of(&post, ctx);
                        }
                    }
                }
                self.refresh(ctx);
                if *mode == Mode::Outline
                    && let Some(line) = self.current
                {
                    self.list_state.scroll_to(line);
                }
                if *mode == Mode::Calendar {
                    ctx.focus_self();
                }
            }
            HistoryAction::SetLevel(level) => {
                let mut history = self.chat_history(&channel, ctx);
                history.level = *level;
                self.save_history(&channel, history, ctx);
                match self.selected_day {
                    Some(day) => self.calendar_state.reveal(day, None),
                    None => self.calendar_state.to_end(),
                }
                ctx.notify();
            }
            HistoryAction::Zoom { out } => {
                let level = self.chat_history(&channel, ctx).level;
                if let Some(level) = level.zoom(*out) {
                    self.handle_action(&HistoryAction::SetLevel(level), ctx);
                }
            }
            // The tooltip's timer: no focus change, no redraw until it shows.
            HistoryAction::Calendar(CalendarAction::Rest { delay }) => {
                self.schedule_tip(*delay, ctx);
            }
            HistoryAction::Calendar(action) => {
                ctx.focus_self();
                match action {
                    CalendarAction::Rest { .. } => {}
                    CalendarAction::OpenDay(day) => self.open_day(*day, ctx),
                    CalendarAction::OpenMonth(month) => self.open_month(*month, ctx),
                    CalendarAction::OpenSegment { segment, day } => {
                        let Some(post) = self
                            .sense
                            .as_ref()
                            .and_then(|sense| sense.segments.get(*segment))
                            .map(|s| s.first_post.clone())
                        else {
                            return;
                        };
                        self.selected_day = Some(*day);
                        self.selected_segment = Some(*segment);
                        self.show_from_calendar(post, ctx);
                    }
                    CalendarAction::Range(from, to) => {
                        let mut history = self.chat_history(&channel, ctx);
                        history.range = Some((*from.min(to), *from.max(to)));
                        self.save_history(&channel, history, ctx);
                        self.refresh(ctx);
                    }
                    CalendarAction::Zoom { out, anchor } => {
                        let mut history = self.chat_history(&channel, ctx);
                        let Some(level) = history.level.zoom(*out) else {
                            return;
                        };
                        history.level = level;
                        self.save_history(&channel, history, ctx);
                        match anchor {
                            Some((day, y)) => self.calendar_state.reveal(*day, Some(*y)),
                            None => match self.selected_day {
                                Some(day) => self.calendar_state.reveal(day, None),
                                None => self.calendar_state.to_end(),
                            },
                        }
                        ctx.notify();
                    }
                    CalendarAction::Menu { segment, at } => {
                        self.segment_menu = Some((*segment, *at));
                        ctx.notify();
                    }
                }
            }
            HistoryAction::ToggleShowMenu => {
                self.show_menu = !self.show_menu;
                ctx.notify();
            }
            HistoryAction::CloseShowMenu => {
                self.show_menu = false;
                ctx.notify();
            }
            HistoryAction::SetShow(show) => {
                self.show_menu = false;
                let mut history = self.chat_history(&channel, ctx);
                history.show = show.clone();
                self.save_history(&channel, history, ctx);
                self.refresh(ctx);
            }
            HistoryAction::ClearRange => {
                let mut history = self.chat_history(&channel, ctx);
                if history.range.take().is_some() {
                    self.save_history(&channel, history, ctx);
                    self.refresh(ctx);
                }
            }
            HistoryAction::MoveDay(days) => {
                let Some(today) = self.today else { return };
                let from = self.selected_day.unwrap_or(today);
                let day = if *days >= 0 {
                    from + Days::new(*days as u64)
                } else {
                    from - Days::new(days.unsigned_abs())
                };
                self.select_day(day, ctx);
            }
            HistoryAction::MovePage { forward } => {
                let Some(today) = self.today else { return };
                let from = self.selected_day.unwrap_or(today);
                let months = match self.chat_history(&channel, ctx).level {
                    Level::Week | Level::Month => 1,
                    Level::Year | Level::All => 12,
                };
                let day = if *forward {
                    from.checked_add_months(Months::new(months))
                } else {
                    from.checked_sub_months(Months::new(months))
                };
                if let Some(day) = day {
                    self.select_day(day, ctx);
                }
            }
            HistoryAction::Today => {
                if let Some(today) = self.today {
                    self.select_day(today, ctx);
                }
            }
            HistoryAction::OpenSelected => {
                if let Some(day) = self.selected_day {
                    self.open_day(day, ctx);
                }
            }
            HistoryAction::StepMarked { forward } => {
                let Some(model) = self.calendar.clone() else {
                    return;
                };
                let Some(today) = self.today else { return };
                let from = self.selected_day.unwrap_or(today);
                let mut days: Vec<NaiveDate> = model
                    .days
                    .keys()
                    .copied()
                    .filter(|&day| if *forward { day > from } else { day < from })
                    .filter(|&day| self.marked(day))
                    .collect();
                days.sort();
                let next = if *forward { days.first() } else { days.last() };
                if let Some(&day) = next {
                    self.calendar_state.ensure_visible(day);
                    self.open_day(day, ctx);
                }
            }
            HistoryAction::GoToDate => {
                // The search field takes dates (◆ on): typing one scrolls to it.
                self.search.update(ctx, |search, ctx| search.focus(ctx));
            }
            HistoryAction::CloseSegmentMenu => {
                self.segment_menu = None;
                ctx.notify();
            }
            HistoryAction::SegmentFocus(focus) => {
                self.segment_menu = None;
                let focus = *focus;
                Session::handle(ctx)
                    .update(ctx, |session, ctx| session.set_focus(&channel, focus, ctx));
                ctx.notify();
            }
            HistoryAction::ShowSegment(segment) => {
                self.segment_menu = None;
                let Some(sense) = self.sense.clone() else {
                    return;
                };
                let Some(s) = sense.segments.get(*segment) else {
                    return;
                };
                if let Some(clock) = &self.clock {
                    self.selected_day = Some(clock.zone.date(s.first_at));
                }
                self.selected_segment = Some(*segment);
                self.show_from_calendar(s.first_post.clone(), ctx);
            }
        }
    }
}
