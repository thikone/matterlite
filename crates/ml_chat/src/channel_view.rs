// SPDX-License-Identifier: AGPL-3.0-only

//! A chat's content (MatterLite.md §10.2, §10.4): a channel in a tab, or a reply thread in
//! the right panel (the root post, its replies and a composer that replies), with the same
//! rows and post actions. For a channel: the channel header and the timeline,
//! anchored at the bottom, with date separators, the "New messages" line, combined
//! membership messages, posts with avatars, holes that load older or newer posts when they
//! come near, pending and failed posts with Retry and Delete, and "Jump to newest". At the
//! top, buttons go to the start of the day and of the segment of the message there, while
//! that start's date line or divider isn't wholly on screen. A post is edited in place: an
//! editor takes the message's place until it is saved or cancelled.
//! Reaction chips add or remove mine; React and the `+` chip open the emoji picker.
//!
//! Each open tab keeps its own scroll position. Rows are prepared from the store when it
//! changes; messages are rendered (`mm_render`) only when they scroll into view and kept
//! until the post or what rendering depends on changes; row heights are kept by the list
//! until the row's content, the width or the theme changes.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ml_editor::{EditorView, Event as EditorEvent};
use ml_themes::ChatColors;
use ml_workspace::keybindings::{self, group};
use mm_model::{ChannelId, ChannelType, Post, PostId, TeamId};
use mm_render::MessageDoc;
use mm_store::{Key, PostActions, Span, Store, StoreDelta, dm_partner};
use mm_sync::{Command, ImageKey};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::assets::asset_cache::AssetSource;
use warpui::color::ColorU;
use warpui::elements::ChildView;
use warpui::elements::SelectableArea;
use warpui::elements::{
    Align, Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment,
    DispatchEventResult, Empty, EventHandler, Expanded, Flex, Highlight, HighlightedRange,
    Hoverable, Image, MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement,
    PartialClickableElement as _, Radius, Rect, ScrollStateHandle, Scrollable,
    ScrollableElement as _, Shrinkable, Stack, Text, Wrap,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::image_cache::CacheOption;
use warpui::keymap::{EditableBinding, FixedBinding, Keystroke};
use warpui::platform::Cursor;
use warpui::ui_components::components::UiComponent as _;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle, WeakViewHandle,
};

use crate::chats::{ChannelIcon, channel_icon as icon_kind};
use crate::chats_view::{channel_icon, fade, icon};
use crate::composer::{self, EnterKey, EnterPrefs, OnEnter};
use crate::composer_view::{
    ComposerAction, ComposerEvent, ComposerView, EmojiButton, editor_options,
};
use crate::embed_cards::{self, ActionState, EmbedAction, EmbedView, Extras};
use crate::emoji_picker::{EmojiPickerView, PickerEvent};
use crate::file_cards::{self, CardFiles, CardStyle, FileCard, Transfer};
use crate::formatting_bar::{BarInfo, FormattingAction, FormattingBar, Place};
use crate::history_pane::ChatFilter;
use crate::message::{
    CustomEmoji, MessageRenderer, OnClick, Palette, Target, emoji_image, fixed_width,
};
use crate::message_copy::{Copied, CopyFormat, CopySettings, Entry, Piece, SaveFormat, Transcript};
use crate::message_selection::MessageSelection;
use crate::modified_click::{Held, ModifiedClick};
use crate::selected_row::SelectedRow;
use crate::session::FileEvent;
use crate::text_selection::{Picked, TextSelections};
use ml_workspace::icon_button_with_color;
use ml_workspace::tooltips::{button_tooltip, esc_label, shortcut_tooltip, tooltip_button};
use warpui::ui_components::button::ButtonTooltipPosition;

use crate::post_menu::{
    ButtonKeys, PickerAnchor, PostAction, PostMenu, PostMenuHost, PostMenuItem, SelectionMenu,
    SelectionMenuItem, ToolbarState, ToolbarStates, render_toolbar, shows_actions,
};
use crate::session::{Session, SessionEvent};
use crate::tabs::ChatKey;
use crate::timeline::{self, Author, ChatLookup, Clock, HoleKind, Pending, ReactionChip, Row};
use crate::timeline_list::{TimelineList, TimelineState, Viewport};
use pathfinder_geometry::vector::Vector2F;

#[path = "channel_map.rs"]
mod map;
#[path = "channel_topics.rs"]
mod topics;
use mm_render::EmojiRef;
use warpui::text_layout::ClipConfig;

const HEADER_HEIGHT: f32 = 44.;
const AVATAR: f32 = 32.;
/// The avatar column of a post.
const GUTTER: f32 = AVATAR + 12.;
const SIDE_PADDING: f32 = 20.;
/// Rows from either end of the loaded posts at which the next page is asked for.
const LOAD_MARGIN: usize = 4;
/// The posts a hole reached from above loads, besides those to fill the screen (the engine's
/// page, `mm_sync`'s `PAGE`).
const LOAD_AFTER_PAGE: u32 = 60;
/// A long chat's rows hold part of it (`timeline::WINDOW_POSTS` when it opens): within this
/// many rows of either end of them, this many more posts come from the cache.
const EXTEND_MARGIN: usize = 40;
const EXTEND_POSTS: usize = 200;
/// Past this many rows, the rows far from the screen go, keeping this many posts on each side
/// of the visible ones: a refresh never builds more than about this many rows.
const MAX_ROWS: usize = 900;
const KEEP_POSTS: usize = 250;
/// A load that brought nothing back may be asked for again after this.
const LOAD_RETRY: Duration = Duration::from_secs(10);
/// The "New messages" line, this far below the top when a chat opens there.
const NEW_LINE_OFFSET: f32 = 80.;
/// A post shown from elsewhere: this far below the top, highlighted this long.
const SHOW_POST_OFFSET: f32 = 120.;
const FLASH: Duration = Duration::from_secs(3);
/// The buttons at the top of the timeline take this much of it: the message beneath them is
/// the one they are for, and a jump puts its row this far below the top, clear of them.
const TOP_JUMP_OFFSET: f32 = 40.;
/// The longest segment title on a button at the top.
const TOP_JUMP_TITLE: usize = 40;
/// The editor of a post being edited grows with its text up to this height, then scrolls.
const MAX_EDIT_HEIGHT: f32 = 320.;

/// Where the view is: a chat tab, or the right panel (a thread, with a close button; Esc
/// closes it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatMode {
    Tab,
    Panel,
}

const SCROLLBAR: warpui::elements::ScrollbarWidth = warpui::elements::ScrollbarWidth::Auto;

#[derive(Clone, Debug, PartialEq)]
pub enum ChannelAction {
    Click(Target),
    /// The edit's Save and Cancel buttons.
    SaveEdit,
    CancelEdit,
    /// The edit's formatting bar.
    EditFormatting(FormattingAction),
    /// The edit's emoji button.
    EditEmoji,
    /// A drag changed what is selected of a message's text (ReportedIssues.md CHAT-002):
    /// characters of its document's leaves, or none.
    TextSelected {
        post: PostId,
        ranges: Vec<mm_render::Selected>,
    },
    /// A press on a message's text: a selection starts there, the other messages' go, and
    /// the chat takes the keyboard as with [`Self::Focus`].
    TextPressed(PostId),
    /// A click with Ctrl/Cmd or Shift held on a row of messages (`keys`, oldest first): it is
    /// selected, unselected, or the end of a range (ReportedIssues.md CHAT-004).
    SelectMessages {
        keys: Vec<Key>,
        held: Held,
    },
    /// Ctrl/Cmd+C in the chat: the selected messages, the selected text of a message, or the
    /// composer's.
    Copy,
    /// Ctrl/Cmd+S in the chat: the selected messages, or the selected text of a message, to a
    /// file.
    Save,
    /// The shortcut of a button of a message's toolbar: as a click on it, for the one selected
    /// message, or without a selection for the message under the pointer.
    MessageButton(MessageButton),
    /// A shortcut of a composer button: the chat's composer does what the button does.
    Composer(ComposerAction),
    Load(HoleKind),
    /// "Load" in a gap between loaded stretches: the posts before the one below it.
    LoadGap(PostId),
    /// A press on MapWrap.
    Map(crate::map_wrap::MapAction),
    /// A topic divider, its menu or its drag.
    Topic(topics::TopicAction),
    JumpToNewest,
    /// The buttons at the top: the start of the day, or of the segment, of the message there.
    JumpToDay,
    JumpToSegment,
    /// `Esc`: mark the chat read now.
    MarkRead,
    /// A key the chat doesn't use, pressed while it had the keyboard: the composer takes it
    /// (ReportedIssues.md COMP-002).
    KeyToComposer(Keystroke),
    /// Text typed while the chat had the keyboard: the composer takes it, at its cursor.
    TextToComposer(String),
    /// "Show all" in the filter banner.
    ClearFilter,
    /// A click in the chat: it takes the keyboard (PageUp/PageDown, Esc).
    Focus,
    Retry(String),
    Discard(String),
    PageUp,
    PageDown,
    /// Alt+PageUp/PageDown: the previous or next segment (of the topic focus).
    Segment {
        forward: bool,
    },
    /// The post toolbar and menu.
    Post(PostAction),
    /// The thread header's Follow/Unfollow.
    ToggleFollow,
    /// The right panel's close button.
    Close,
    /// The right panel's "Open in tab".
    OpenInTab,
    /// The right panel's "Open beside the chat" (M9 step 9b).
    OpenBeside,
    /// The close button of a chat in a split pane (M9 step 9).
    ClosePane,
    /// A file card: open the file (downloading it first), or stop its download.
    OpenFile {
        post: PostId,
        file: mm_model::FileId,
    },
    CancelFile(mm_model::FileId),
    /// A link preview, quoted post or message attachment.
    Embed(EmbedAction),
    /// Files dropped on the chat: attach them.
    DropFiles(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChannelEvent {
    /// A `~channel` link was clicked.
    OpenChannel(ChannelId),
    /// "Jump" on a quoted post: show it in its chat (loading it if needed).
    GoToPost { channel: ChannelId, post: PostId },
    /// "Show all" in the filter banner: turn "Filter the chat" off.
    ClearFilter,
    /// Delete in the post menu: ask before deleting (a root post takes its replies).
    ConfirmDelete { post: PostId, replies: i64 },
    /// A new emoji on a post with `UniqueEmojiReactionLimitPerPost` distinct ones already.
    ReactionLimit,
    /// "Save as…" couldn't write the message's file: why, to show.
    SaveFailed(String),
    /// Reply on a post of a channel: show its thread (in the right panel).
    OpenThread(PostId),
    /// The right panel's thread view closes (its close button or Esc).
    Close,
    /// "Open in tab": the right panel's thread moves to a chat tab.
    OpenInTab(PostId),
    /// "Open beside the chat": the right panel's thread moves to a split pane.
    OpenBeside(PostId),
    /// The close button of a chat in a split pane: close the pane.
    ClosePane,
    /// "(edited)" on my post: show its edit history in the right panel.
    ShowEditHistory(PostId),
    /// The first post on screen in a channel's chat changed (the Outline's current row).
    TopPost(PostId),
    /// "Open in History" in MapWrap's menu: the segment starting at the post in the Outline.
    OpenHistory(PostId),
    /// Vim's search keys in the composer: History's search, with this text when given.
    SearchHistory(Option<String>),
    /// `/search …`: the Search tab with these words.
    SearchServer(String),
    /// `/leave` in a private channel (ask first), a DM or a GM (close it).
    LeaveChat(ChannelId),
    /// A message attachment's menu of users or channels: pick one, then run the action
    /// (`ChannelView::run_menu_choice`).
    PickOption {
        post: PostId,
        action: String,
        cookie: String,
        name: String,
        data_source: String,
    },
    /// `/logout`: the account dialog.
    Logout,
    /// "See all" of the composer's line about scheduled messages: the Activity tab's list.
    SeeScheduled,
    /// "Choose a custom time" of the composer's schedule menu: the root view's dialog, answered
    /// with [`ChannelView::schedule_message`].
    ChooseScheduleTime { channel: ChannelId, has_files: bool },
    /// An image card was clicked: the chat's images, oldest first, and the one clicked.
    OpenImages {
        images: Vec<mm_model::FileInfo>,
        index: usize,
    },
    /// "New snippet" in the composer of this chat, or of a thread in it (`root`).
    NewSnippet { channel: ChannelId, root: PostId },
    /// An attachment chip was clicked (before sending).
    OpenAttachment(Box<mm_model::FileInfo>),
    /// A file the user opened is on disk here.
    OpenFile {
        path: PathBuf,
        info: Box<mm_model::FileInfo>,
    },
}

pub(crate) fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;
    app.register_fixed_bindings([
        FixedBinding::new("escape", ChannelAction::MarkRead, id!("ChannelView")),
        FixedBinding::new("pageup", ChannelAction::PageUp, id!("ChannelView")),
        FixedBinding::new("pagedown", ChannelAction::PageDown, id!("ChannelView")),
    ]);
    let binding = |name: &'static str, description: &str, action: ChannelAction, keys: &str| {
        EditableBinding::new(name, keybindings::described(description), action)
            .with_context_predicate(id!("ChannelView"))
            .with_group(group::CHAT)
            .with_key_binding(keys)
    };
    let unbound = |name: &'static str, description: &str, action: ChannelAction| {
        EditableBinding::new(name, keybindings::described(description), action)
            .with_context_predicate(id!("ChannelView"))
            .with_group(group::CHAT)
    };
    app.register_editable_bindings([
        binding(
            "chat:previous_segment",
            "Previous segment (Sense)",
            ChannelAction::Segment { forward: false },
            "alt-pageup",
        ),
        binding(
            "chat:next_segment",
            "Next segment (Sense)",
            ChannelAction::Segment { forward: true },
            "alt-pagedown",
        ),
        binding(
            "chat:jump_to_newest",
            "Jump to the newest message",
            ChannelAction::JumpToNewest,
            "cmdorctrl-end",
        ),
        // the chat's buttons (ReportedIssues.md UI-002), without keys
        unbound(
            TOGGLE_FOLLOW,
            "Follow or stop following the thread",
            ChannelAction::ToggleFollow,
        ),
        unbound(
            OPEN_THREAD_BESIDE,
            "Open the right panel's thread beside the chat",
            ChannelAction::OpenBeside,
        ),
        unbound(
            OPEN_THREAD_IN_TAB,
            "Open the right panel's thread in a tab",
            ChannelAction::OpenInTab,
        ),
        unbound(
            JUMP_TO_DAY,
            "Go to the first message of the day at the top",
            ChannelAction::JumpToDay,
        ),
        unbound(
            JUMP_TO_SEGMENT,
            "Go to the first message of the segment at the top (Sense)",
            ChannelAction::JumpToSegment,
        ),
        // a message's own buttons, for the selected message or the one under the pointer
        unbound(
            MESSAGE_REACT,
            "Add a reaction to the selected message",
            ChannelAction::MessageButton(MessageButton::React),
        ),
        unbound(
            MESSAGE_REPLY,
            "Reply in the thread of the selected message",
            ChannelAction::MessageButton(MessageButton::Reply),
        ),
        unbound(
            MESSAGE_MORE,
            "More actions for the selected message",
            ChannelAction::MessageButton(MessageButton::More),
        ),
        unbound(
            MESSAGE_QUICK[0],
            "React to the selected message with the first quick reaction",
            ChannelAction::MessageButton(MessageButton::Quick(0)),
        ),
        unbound(
            MESSAGE_QUICK[1],
            "React to the selected message with the second quick reaction",
            ChannelAction::MessageButton(MessageButton::Quick(1)),
        ),
        unbound(
            MESSAGE_QUICK[2],
            "React to the selected message with the third quick reaction",
            ChannelAction::MessageButton(MessageButton::Quick(2)),
        ),
        // the composer's buttons (ReportedIssues.md COMP-004); Ctrl/Cmd+U as in the webapp
        EditableBinding::new(
            crate::composer_view::NEW_TEXT_FILE,
            keybindings::described("New text file, attached to the message"),
            ChannelAction::Composer(ComposerAction::NewSnippet),
        )
        .with_context_predicate(id!("ChannelView"))
        .with_group(group::CHAT),
        binding(
            crate::composer_view::ATTACH_FILES,
            "Attach files",
            ChannelAction::Composer(ComposerAction::Attach),
            "cmdorctrl-u",
        ),
        // the selected messages (ReportedIssues.md CHAT-004), or a message's selected text
        // (CHAT-002)
        binding(
            COPY,
            "Copy the selected messages, or the selected text of a message",
            ChannelAction::Copy,
            "cmdorctrl-c",
        ),
        binding(
            SAVE,
            "Save the selected messages, or the selected text of a message, to a file",
            ChannelAction::Save,
            "cmdorctrl-s",
        ),
        unbound(
            crate::composer_view::SCHEDULE_MESSAGE,
            "Schedule the message: open the send button's menu",
            ChannelAction::Composer(ComposerAction::ScheduleMenu(true)),
        ),
    ]);
}

/// The chat's copy and save shortcuts (ReportedIssues.md CHAT-002, CHAT-004).
pub(crate) const COPY: &str = "chat:copy";
pub(crate) const SAVE: &str = "chat:save";
/// The shortcuts of a message's own buttons (ReportedIssues.md UI-002, CHAT-004): they act on
/// the one selected message, or without a selection on the message under the pointer.
const MESSAGE_REACT: &str = "chat:message_react";
const MESSAGE_REPLY: &str = "chat:message_reply";
const MESSAGE_MORE: &str = "chat:message_more";
const MESSAGE_QUICK: [&str; crate::post_menu::MAX_QUICK_REACTIONS] = [
    "chat:message_quick_reaction_1",
    "chat:message_quick_reaction_2",
    "chat:message_quick_reaction_3",
];

/// A button of a message's toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageButton {
    React,
    Reply,
    More,
    /// A quick reaction, by its place in the toolbar.
    Quick(usize),
}

/// The keys of the message buttons' shortcuts as bound now.
fn button_keys(app: &AppContext) -> ButtonKeys {
    let label = |name| ml_workspace::keybindings::label(app, name);
    ButtonKeys {
        react: label(MESSAGE_REACT),
        reply: label(MESSAGE_REPLY),
        more: label(MESSAGE_MORE),
        quick: MESSAGE_QUICK.map(label),
    }
}

/// The names of the chat's button shortcuts (ReportedIssues.md UI-002).
const TOGGLE_FOLLOW: &str = "chat:toggle_follow";
const OPEN_THREAD_BESIDE: &str = "chat:open_thread_beside";
const OPEN_THREAD_IN_TAB: &str = "chat:open_thread_in_tab";
const JUMP_TO_DAY: &str = "chat:jump_to_day";
const JUMP_TO_SEGMENT: &str = "chat:jump_to_segment";

/// A chat open in a tab.
struct Chat {
    list: TimelineState,
    /// `last_viewed_at` when the chat was opened: where the "New messages" line goes.
    last_viewed_at: Option<i64>,
    /// Scroll to the "New messages" line as soon as it is there.
    jump_to_new: bool,
    viewport: Viewport,
    /// The times of the first and last post on screen and how many there are, taken when the
    /// list reports its viewport (its indices then match the rows; after a refresh replaces
    /// the rows they don't, until the next report). MapWrap's band comes from them.
    visible: Option<(i64, i64, usize)>,
    /// When older or newer posts were last asked for.
    loading_older: Option<Instant>,
    loading_newer: Option<Instant>,
    /// The part of a channel the rows are built for; `None`: the newest posts, worked out at
    /// the next refresh.
    span: Option<Span>,
    /// MapWrap's model (a channel's chat) and state.
    map: Option<map::ChatMap>,
    map_state: crate::map_wrap::MapState,
    /// The buttons at the top as last drawn: a viewport report that changes them redraws.
    top_jumps: TopJumps,
    /// The chat's selected messages (ReportedIssues.md CHAT-004); they stay while another
    /// chat is shown.
    selection: MessageSelection,
}

/// The buttons at the top of the timeline, for the message at the top (beneath them).
#[derive(Clone, Debug, Default, PartialEq)]
struct TopJumps {
    /// Its day, when the date line above it isn't wholly on screen: the line's label and row.
    day: Option<(String, timeline::RowKey)>,
    /// Its segment, when the segment's divider (or first message, without dividers) isn't
    /// wholly on screen: the title and first post.
    segment: Option<(String, PostId)>,
}

/// Whether a key the chat didn't use, pressed while it had the keyboard, goes on to its
/// composer (ReportedIssues.md COMP-002): Ctrl or Cmd combinations, Alt ones but on macOS,
/// and the editing keys. Not Enter, which would send the draft, nor Tab, which moves between
/// controls; not Ctrl+Alt on Windows and Linux, where it is AltGr and types characters, nor
/// plain keys: what they type comes as text, which goes on too.
fn goes_to_composer(keystroke: &Keystroke) -> bool {
    let mac = cfg!(target_os = "macos");
    if matches!(keystroke.key.as_str(), "enter" | "tab")
        || (keystroke.ctrl && keystroke.alt && !mac)
    {
        return false;
    }
    keystroke.cmd
        || keystroke.ctrl
        || (keystroke.alt && !mac)
        || matches!(
            keystroke.key.as_str(),
            "backspace" | "delete" | "left" | "right" | "up" | "down" | "home" | "end"
        )
}

/// The loads the holes near the screen ask for, the first of each.
#[derive(Debug, Default, PartialEq)]
struct HoleLoads {
    /// The posts before this one (a hole above the first message on screen).
    before: Option<PostId>,
    /// The posts after this one (a hole below the first message on screen).
    after: Option<PostId>,
    /// The posts after the newest loaded one.
    newer: bool,
}

impl HoleLoads {
    /// A hole near the screen; `anchored_above` when the message the list keeps in place is
    /// above it.
    fn add(
        &mut self,
        kind: HoleKind,
        anchored_above: bool,
        above: &Option<PostId>,
        below: &Option<PostId>,
    ) {
        // kind: every hole the timeline shows; Replies holes load with their thread
        match kind {
            HoleKind::Newer => self.newer = true,
            HoleKind::Replies => {}
            HoleKind::Older | HoleKind::Gap => match (anchored_above, above, below) {
                (true, Some(post), _) => {
                    self.after.get_or_insert_with(|| post.clone());
                }
                (false, _, Some(post)) => {
                    self.before.get_or_insert_with(|| post.clone());
                }
                _ => {}
            },
        }
    }
}

/// A row ready to draw.
enum RowData {
    Start {
        title: String,
        subtitle: String,
    },
    Date(String),
    NewMessages,
    Post(Box<PostData>),
    Activity {
        text: String,
        time: String,
        /// Its messages in the timeline, oldest first: they are selected together.
        keys: Vec<Key>,
    },
    Hole {
        kind: HoleKind,
        label: String,
        /// The newest loaded post above it and the oldest below it (in the channel's
        /// timeline), the posts a page is loaded after or before.
        above: Option<PostId>,
        below: Option<PostId>,
        /// The two as their places in the timeline: a selection running over both has the
        /// row's messages too (ReportedIssues.md CHAT-004).
        gap: (Option<Key>, Option<Key>),
    },
    ReplyCount(usize),
    Divider(Box<topics::DividerData>),
}

impl RowData {
    /// A row the list keeps in place when rows come in ([`timeline::RowKey::holds_place`]).
    fn holds_place(&self) -> bool {
        matches!(self, Self::Post(_) | Self::Activity { .. })
    }
}

struct PostData {
    /// Quick reactions in the toolbar (my recent emoji), when I may react.
    quick_reactions: Vec<String>,
    post: Arc<Post>,
    consecutive: bool,
    pending: Option<Pending>,
    author: Author,
    avatar: Option<PathBuf>,
    time: String,
    reactions: Vec<ReactionChip>,
    /// "(edited)": its tooltip, and whether a click shows the edit history (my post, while
    /// I may edit it, as the webapp's `PostEditedIndicator`).
    edited: Option<(String, bool)>,
    files: Vec<FileCard>,
    /// Replies of a root post under Collapsed Reply Threads.
    replies: i64,
    /// A reply shown in the channel (CRT off).
    is_reply: bool,
    /// What the post toolbar and menu offer.
    actions: PostActions,
    /// The web images of its previews on disk, by address.
    web_images: Rc<HashMap<String, PathBuf>>,
    /// Link previews are on (the server's `EnableLinkPreviews` and my display setting).
    link_previews: bool,
    /// Its image preview is shown (`collapse_previews`, or toggled by hand).
    image_open: bool,
    /// The quoted post's author and time.
    quoted_by: Option<(String, String)>,
    /// Its message attachments' buttons and menus after a click, and the open menu.
    post_actions: Option<HashMap<String, ActionState>>,
    menu: Option<String>,
}

/// Messages rendered so far, by post (and `update_at`).
#[derive(Default)]
struct Docs {
    posts: HashMap<PostId, (i64, Rc<MessageDoc>)>,
    activity: HashMap<String, Rc<MessageDoc>>,
    /// Posts' previews, parsed.
    extras: HashMap<PostId, (i64, Rc<Extras>)>,
}

/// The previews' state in a view: images shown or hidden by hand, the buttons clicked, the
/// open menu.
#[derive(Default)]
pub(crate) struct EmbedState {
    toggled: HashSet<PostId>,
    actions: HashMap<PostId, HashMap<String, ActionState>>,
    menu: Option<(PostId, String)>,
}

struct Shared {
    rows: Vec<RowData>,
    lookup: Rc<ChatLookup>,
    docs: Rc<RefCell<Docs>>,
    custom_emoji: Rc<CustomEmoji>,
    /// The keys of the message buttons' shortcuts, read when the view renders, for the
    /// buttons' tooltips.
    button_keys: RefCell<ButtonKeys>,
    /// Hover states of the posts (kept across refreshes) and of the toolbar's buttons.
    hover: Rc<RefCell<HashMap<PostId, MouseStateHandle>>>,
    toolbar: Rc<ToolbarStates>,
    /// Hover states of the reaction chips, by post and emoji (`+` for the add chip).
    chips: Rc<RefCell<HashMap<(PostId, String), MouseStateHandle>>>,
    /// Hover states of the file cards and their cancel buttons, by file.
    cards: Rc<RefCell<HashMap<(mm_model::FileId, bool), MouseStateHandle>>>,
    /// Hover states of the previews' links and buttons, by post and element.
    embed_states: Rc<RefCell<HashMap<(PostId, String), MouseStateHandle>>>,
    /// The saved positions and action wrapper of this view's post toolbar and menu.
    posts: PostMenuHost<ChannelAction>,
    /// The topic dividers' drag and button states.
    dividers: Rc<topics::DividerStates>,
    /// The edit's Cancel and Save buttons.
    edit_buttons: Rc<[MouseStateHandle; 2]>,
    /// The messages' text selections.
    selections: Rc<TextSelections>,
}

impl Shared {
    /// The saved position of the timeline's viewport (a dropped divider's place).
    fn timeline_position(&self) -> String {
        format!("{}:timeline", self.posts.prefix)
    }
}

/// What rows draw differently from one frame to the next.
struct RowState {
    /// A post shown from elsewhere, highlighted for a moment.
    flash: Option<PostId>,
    /// The post whose menu or emoji picker is open: it keeps its toolbar.
    menu: Option<PostId>,
    picker: Option<PostId>,
    /// A thread is shown: posts have no Reply button (the composer replies).
    thread: bool,
    /// The post being edited, and the editor that takes its message's place.
    editing: Option<Editing>,
    editor: ViewHandle<EditorView>,
    /// The divider whose menu is open, and the one being named in place with its field.
    topic_menu: Option<PostId>,
    naming: Option<topics::Naming>,
    name_editor: ViewHandle<EditorView>,
    /// The chat's topic focus: rows outside it are veiled.
    focus: Option<(Arc<mm_sense::ChatSense>, crate::outline::TopicFocus)>,
    /// The chat's selected messages.
    selection: MessageSelection,
}

/// A post being edited in place (the webapp's inline edit, `components/edit_post`).
#[derive(Clone)]
struct Editing {
    post: PostId,
    /// The message when editing started: saving it unchanged only closes the editor.
    original: String,
    /// "Enter to save · Esc to cancel", per the Enter preference.
    hint: &'static str,
    /// The text is too long to save.
    error: Option<String>,
    /// Its formatting bar (ReportedIssues.md COMP-003), and what drawing it needs from the app,
    /// read when the view renders.
    formatting: FormattingBar,
    bar: BarInfo,
    /// Its emoji button, and whether it shows and its keys, read when the view renders.
    emoji: EmojiButton,
    emoji_shown: bool,
    emoji_keys: Option<String>,
}

/// What the emoji picker is open for (ReportedIssues.md COMP-003).
#[derive(Clone, Debug, PartialEq)]
enum Picking {
    /// A reaction to a post, from React, the `+` chip or the post menu, and whether it opened
    /// upwards.
    Reaction(PostId, PickerAnchor, bool),
    /// The composer's message, from its emoji button or key.
    Composer,
    /// The message being edited, from its emoji button or key, and whether it opened upwards.
    Edit(bool),
}

pub struct ChannelView {
    mode: ChatMode,
    posts: PostMenuHost<ChannelAction>,
    /// What is shown, and its channel (a thread's, once its root post is known).
    key: Option<ChatKey>,
    channel: Option<ChannelId>,
    chats: HashMap<ChatKey, Chat>,
    /// A thread: whether I follow it (CRT), for the header's button.
    following: Option<bool>,
    /// The thread last marked read, and its last reply then.
    thread_read: Option<(PostId, i64)>,
    follow_state: MouseStateHandle,
    open_in_tab_state: MouseStateHandle,
    open_beside_state: MouseStateHandle,
    close_state: MouseStateHandle,
    /// The chat is one of a tab's split panes: its header has a close button (M9 step 9).
    in_split: bool,
    /// Messages up to this time were read out or there when the chat showed (M9 step 10c).
    heard_through: i64,
    shared: Rc<Shared>,
    /// The channel's name, icon and header line, and its member count.
    title: String,
    icon: Option<ChannelIcon>,
    header: String,
    members: Option<i64>,
    lookup: Rc<ChatLookup>,
    lookup_dirty: bool,
    docs: Rc<RefCell<Docs>>,
    /// Images on disk, and images asked for this session.
    images: HashSet<ImageKey>,
    requested: HashSet<ImageKey>,
    account_dir: Option<PathBuf>,
    custom_emoji: Rc<CustomEmoji>,
    /// The theme the row heights were measured in.
    theme_generation: u64,
    scroll_state: ScrollStateHandle,
    jump_mouse_state: MouseStateHandle,
    day_mouse_state: MouseStateHandle,
    segment_mouse_state: MouseStateHandle,
    composer: ViewHandle<ComposerView>,
    /// History's "Filter the chat": only these posts are shown.
    filter: Option<ChatFilter>,
    /// History search's matching messages (time and post, in order) in a chat: MapWrap's
    /// search strip.
    search_matches: Option<crate::history_pane::SearchMatches>,
    /// A post shown from elsewhere (History, Pinned), highlighted for a moment.
    flash: Option<PostId>,
    flashes: u64,
    /// A post to show once it is loaded (`LoadAround` was asked for).
    pending_show: Option<PostId>,
    /// The store changed in a way the rows show, and a refresh is queued for it: changes
    /// arriving together are shown with one refresh.
    stale: bool,
    refresh_queued: bool,
    /// The next focus of this view stays on the timeline (a click in it) instead of moving
    /// on to the composer.
    focus_timeline: bool,
    /// This view, for the root element's key handlers to see whether it has the keyboard.
    handle: WeakViewHandle<Self>,
    hover: Rc<RefCell<HashMap<PostId, MouseStateHandle>>>,
    /// The messages' text selections (ReportedIssues.md CHAT-002).
    selections: Rc<TextSelections>,
    toolbar: Rc<ToolbarStates>,
    menu: Option<PostMenu>,
    /// The open menu of the selected messages.
    selection_menu: Option<SelectionMenu>,
    /// The editor of the post being edited (one per view; one post is edited at a time).
    edit_editor: ViewHandle<EditorView>,
    editing: Option<Editing>,
    chips: Rc<RefCell<HashMap<(PostId, String), MouseStateHandle>>>,
    cards: Rc<RefCell<HashMap<(mm_model::FileId, bool), MouseStateHandle>>>,
    embed_states: Rc<RefCell<HashMap<(PostId, String), MouseStateHandle>>>,
    embeds: EmbedState,
    /// Images, previews and downloads of the file cards.
    files: CardFiles,
    /// The emoji picker, and what it is open for.
    picker: ViewHandle<EmojiPickerView>,
    picking: Option<Picking>,
    /// The topic dividers' states, the open divider menu, and the field naming a segment.
    dividers: Rc<topics::DividerStates>,
    /// The edit's Cancel and Save buttons (ReportedIssues.md COMP-003).
    edit_buttons: Rc<[MouseStateHandle; 2]>,
    topic_menu: Option<topics::TopicMenu>,
    naming: Option<topics::Naming>,
    name_editor: ViewHandle<EditorView>,
    /// The message being read, as last reported (`ChannelEvent::TopPost`).
    top_post: Option<PostId>,
    /// The post last shown by a jump (History, MapWrap, a link, scrubbing): it is the one
    /// being read while it stays on screen.
    shown: Option<PostId>,
    /// Viewport reports left to wait for `shown` to come on screen; nothing is reported to
    /// the Outline meanwhile (else what was read before the jump would be, for a moment).
    shown_wait: u8,
}

/// Viewport reports a shown post may take to come on screen.
const SHOWN_WAIT: u8 = 5;

impl ChannelView {
    /// The view of the chat tabs.
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        Self::with_mode(ChatMode::Tab, ctx)
    }

    /// The thread view of the right panel.
    pub fn new_panel(ctx: &mut ViewContext<Self>) -> Self {
        Self::with_mode(ChatMode::Panel, ctx)
    }

    fn with_mode(mode: ChatMode, ctx: &mut ViewContext<Self>) -> Self {
        let posts = PostMenuHost {
            prefix: match mode {
                ChatMode::Tab => "ml_chat:channel",
                ChatMode::Panel => "ml_chat:thread",
            },
            wrap: ChannelAction::Post,
        };
        ctx.subscribe_to_model(&Appearance::handle(ctx), |me, _, _, ctx| {
            me.theme_generation += 1;
            for chat in me.chats.values() {
                chat.list.clear_heights();
            }
            let appearance = Appearance::as_ref(ctx);
            let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size() + 1.);
            me.edit_editor.update(ctx, |editor, ctx| {
                editor.set_font_family(font, ctx);
                editor.set_font_size(size, ctx);
            });
            ctx.notify();
        });
        // MapWrap, its width and the topic dividers follow `[sense]` at once (Ctrl+Shift+M,
        // the Settings tab, `settings.toml`).
        ctx.subscribe_to_model(
            &crate::settings::SenseSettings::handle(ctx),
            |me, _, _, ctx| {
                me.refresh(ctx);
                ctx.notify();
            },
        );
        ctx.subscribe_to_model(&Session::handle(ctx), |me, _, event, ctx| match event {
            SessionEvent::Changed(deltas) => me.on_changes(deltas, ctx),
            SessionEvent::Reloaded => {
                me.lookup_dirty = true;
                me.refresh_soon(ctx);
            }
            SessionEvent::ChannelOpened {
                channel,
                last_viewed_at,
            } => {
                log::debug!("channel opened: {channel} last viewed {last_viewed_at}");
                let key = ChatKey::Channel(channel.clone());
                if let Some(chat) = me.chats.get_mut(&key) {
                    chat.last_viewed_at = Some(*last_viewed_at);
                    chat.jump_to_new = true;
                    if me.key.as_ref() == Some(&key) {
                        me.refresh(ctx);
                    }
                }
            }
            SessionEvent::ImageReady(key) => me.on_image_ready(key.clone(), ctx),
            SessionEvent::PostActionDone {
                post,
                action,
                result,
            } => me.on_post_action_done(post, action, result, ctx),
            SessionEvent::File(event) => me.on_file_event(event, ctx),
            SessionEvent::TypingChanged => ctx.notify(),
            SessionEvent::SenseUpdated(channel) => me.on_sense_updated(channel, ctx),
            SessionEvent::FocusChanged(channel)
                if me.key == Some(ChatKey::Channel(channel.clone())) =>
            {
                ctx.notify()
            }
            _ => {}
        });
        let account_dir = Session::as_ref(ctx)
            .active()
            .map(|active| active.account_dir().to_owned());
        let composer = ctx.add_typed_action_view(ComposerView::new);
        ctx.subscribe_to_view(&composer, |me, _, event, ctx| match event {
            ComposerEvent::Sent => {
                // My post shows at the bottom, as in the webapp.
                me.jump_to_bottom(ctx);
            }
            ComposerEvent::Escape => me.handle_action(&ChannelAction::MarkRead, ctx),
            ComposerEvent::EditLast => me.edit_last(ctx),
            ComposerEvent::NewSnippet => {
                if let Some(channel) = me.channel.clone() {
                    let root = me.composer.as_ref(ctx).root().clone();
                    ctx.emit(ChannelEvent::NewSnippet { channel, root });
                }
            }
            ComposerEvent::OpenAttachment(info) => {
                ctx.emit(ChannelEvent::OpenAttachment(info.clone()))
            }
            ComposerEvent::Search(term) => ctx.emit(ChannelEvent::SearchHistory(term.clone())),
            ComposerEvent::SearchServer(terms) => {
                ctx.emit(ChannelEvent::SearchServer(terms.clone()))
            }
            ComposerEvent::Leave(channel) => ctx.emit(ChannelEvent::LeaveChat(channel.clone())),
            ComposerEvent::Logout => ctx.emit(ChannelEvent::Logout),
            ComposerEvent::PickEmoji => me.open_message_picker(false, ctx),
            ComposerEvent::SeeScheduled => ctx.emit(ChannelEvent::SeeScheduled),
            ComposerEvent::ChooseScheduleTime { channel, has_files } => {
                ctx.emit(ChannelEvent::ChooseScheduleTime {
                    channel: channel.clone(),
                    has_files: *has_files,
                })
            }
        });
        let options = editor_options(Appearance::as_ref(ctx));
        let edit_editor = ctx.add_typed_action_view(|ctx| EditorView::new(options, ctx));
        ctx.subscribe_to_view(&edit_editor, |me, _, event, ctx| {
            me.on_edit_event(event, ctx)
        });
        let picker = ctx.add_typed_action_view(EmojiPickerView::new);
        ctx.subscribe_to_view(&picker, |me, _, event, ctx| match event {
            PickerEvent::Picked(emoji) => {
                match me.picking.clone() {
                    Some(Picking::Reaction(post, _, _)) => me.add_reaction(&post, &emoji.name, ctx),
                    Some(Picking::Composer) => {
                        let text = emoji.in_message();
                        me.composer
                            .update(ctx, |composer, ctx| composer.insert_emoji(&text, ctx));
                        Session::as_ref(ctx).send(Command::UseEmoji(emoji.name.clone()));
                    }
                    Some(Picking::Edit(_)) => {
                        let text = emoji.in_message();
                        me.edit_editor
                            .update(ctx, |editor, ctx| editor.insert_spaced(&text, ctx));
                        Session::as_ref(ctx).send(Command::UseEmoji(emoji.name.clone()));
                    }
                    None => {}
                }
                me.close_picker(true, ctx);
            }
            PickerEvent::Closed => me.close_picker(true, ctx),
        });
        let name_editor = topics::name_editor(ctx);
        let dividers = Rc::new(topics::DividerStates::default());
        let edit_buttons: Rc<[MouseStateHandle; 2]> = Rc::default();
        let chips = Rc::new(RefCell::new(HashMap::new()));
        let cards = Rc::new(RefCell::new(HashMap::new()));
        let embed_states = Rc::new(RefCell::new(HashMap::new()));
        let lookup = Rc::new(ChatLookup::default());
        let docs = Rc::new(RefCell::new(Docs::default()));
        let custom_emoji = Rc::new(CustomEmoji::new());
        let hover = Rc::new(RefCell::new(HashMap::new()));
        let selections = Rc::new(TextSelections::default());
        let toolbar = Rc::new(ToolbarStates::default());
        Self {
            mode,
            posts,
            key: None,
            channel: None,
            chats: HashMap::new(),
            following: None,
            thread_read: None,
            follow_state: MouseStateHandle::default(),
            open_in_tab_state: MouseStateHandle::default(),
            open_beside_state: MouseStateHandle::default(),
            close_state: MouseStateHandle::default(),
            in_split: false,
            heard_through: 0,
            shared: Rc::new(Shared {
                rows: Vec::new(),
                lookup: lookup.clone(),
                docs: docs.clone(),
                custom_emoji: custom_emoji.clone(),
                hover: hover.clone(),
                toolbar: toolbar.clone(),
                chips: chips.clone(),
                cards: cards.clone(),
                embed_states: embed_states.clone(),
                posts,
                dividers: dividers.clone(),
                edit_buttons: edit_buttons.clone(),
                selections: selections.clone(),
                button_keys: RefCell::default(),
            }),
            title: String::new(),
            icon: None,
            header: String::new(),
            members: None,
            lookup,
            lookup_dirty: true,
            docs,
            images: HashSet::new(),
            requested: HashSet::new(),
            cards,
            embed_states,
            embeds: EmbedState::default(),
            files: CardFiles::default(),
            account_dir,
            custom_emoji,
            theme_generation: 0,
            scroll_state: ScrollStateHandle::default(),
            jump_mouse_state: MouseStateHandle::default(),
            day_mouse_state: MouseStateHandle::default(),
            segment_mouse_state: MouseStateHandle::default(),
            composer,
            filter: None,
            search_matches: None,
            flash: None,
            flashes: 0,
            pending_show: None,
            stale: false,
            refresh_queued: false,
            focus_timeline: false,
            handle: ctx.handle(),
            hover,
            selections,
            toolbar,
            menu: None,
            selection_menu: None,
            edit_editor,
            editing: None,
            chips,
            picker,
            picking: None,
            dividers,
            edit_buttons,
            topic_menu: None,
            naming: None,
            name_editor,
            top_post: None,
            shown: None,
            shown_wait: 0,
        }
    }

    /// Shows only the matches of History's search in their chat, or everything again.
    /// History search's matches, for MapWrap's search strip.
    pub fn set_search_matches(
        &mut self,
        matches: Option<crate::history_pane::SearchMatches>,
        ctx: &mut ViewContext<Self>,
    ) {
        if matches != self.search_matches {
            self.search_matches = matches;
            ctx.notify();
        }
    }

    pub fn set_filter(&mut self, filter: Option<ChatFilter>, ctx: &mut ViewContext<Self>) {
        if filter != self.filter {
            let was_filtered = self.active_filter().is_some();
            self.filter = filter;
            if was_filtered && self.active_filter().is_none() {
                // The whole chat again, at the same post (it has to be in the rows), or at the
                // bottom if the matches were.
                let anchor = self.chat().and_then(|chat| chat.list.anchor_key());
                match anchor {
                    Some(timeline::RowKey::Post(post)) => {
                        self.bring_into_rows(&post, ctx);
                    }
                    Some(_) => {}
                    None => {
                        if let Some(chat) =
                            self.key.clone().and_then(|key| self.chats.get_mut(&key))
                        {
                            chat.span = None;
                        }
                    }
                }
            }
            self.refresh(ctx);
        }
    }

    /// The filter, if it is for the chat on screen.
    fn active_filter(&self) -> Option<&ChatFilter> {
        self.filter
            .as_ref()
            .filter(|filter| self.key.as_ref() == Some(&ChatKey::Channel(filter.channel.clone())))
    }

    /// The chat on screen.
    fn chat(&self) -> Option<&Chat> {
        self.key.as_ref().and_then(|key| self.chats.get(key))
    }

    /// Unselects the shown chat's messages. Returns whether any were selected.
    fn clear_selected_messages(&mut self) -> bool {
        match self.key.clone().and_then(|key| self.chats.get_mut(&key)) {
            Some(chat) if !chat.selection.is_empty() => {
                chat.selection.clear();
                true
            }
            _ => false,
        }
    }

    /// The newest message of the shown chat, where a Shift+click's range starts when no
    /// message was Ctrl/Cmd+clicked.
    fn newest_key(&self, ctx: &AppContext) -> Option<Key> {
        let store = Session::as_ref(ctx).store()?.read().ok()?;
        match self.key.as_ref()? {
            ChatKey::Channel(channel) => store.timelines.get(channel)?.newest().cloned(),
            ChatKey::Thread(root) => store
                .threads
                .get(root)
                .and_then(|thread| thread.newest().cloned())
                .or_else(|| {
                    let root = store.posts.get(root)?;
                    Some((root.create_at, root.id.clone()))
                }),
            ChatKey::File(_) => None,
        }
    }

    /// The thread on screen.
    fn root(&self) -> Option<&PostId> {
        match &self.key {
            Some(ChatKey::Thread(root)) => Some(root),
            _ => None,
        }
    }

    /// The composer posts to the chat, or replies to the thread.
    fn update_composer(&mut self, ctx: &mut ViewContext<Self>) {
        let channel = self.channel.clone();
        let root = self.root().cloned().unwrap_or_default();
        self.composer
            .update(ctx, |composer, ctx| composer.set_target(channel, root, ctx));
    }

    /// Scrolls the open chat to a post and highlights it for a moment (the webapp's permalink
    /// view). A post that isn't loaded is fetched with the posts around it and shown then;
    /// false when it can't be (no chat, or a thread).
    pub fn show_post(&mut self, post: &PostId, ctx: &mut ViewContext<Self>) -> bool {
        if self.try_show(post, ctx) {
            self.pending_show = None;
            return true;
        }
        let Some(ChatKey::Channel(channel)) = self.key.clone() else {
            return false;
        };
        // In the cache but not in the rows of this part of the chat: the rows move to it.
        if self.bring_into_rows(post, ctx) {
            self.refresh(ctx);
            if self.try_show(post, ctx) {
                self.pending_show = None;
                return true;
            }
        }
        self.pending_show = Some(post.clone());
        Session::as_ref(ctx).send(Command::LoadAround {
            channel,
            post: post.clone(),
        });
        true
    }

    fn try_show(&mut self, post: &PostId, ctx: &mut ViewContext<Self>) -> bool {
        let key = timeline::RowKey::Post(post.clone());
        let found = self
            .shared
            .rows
            .iter()
            .any(|row| matches!(row, RowData::Post(data) if data.post.id == *post));
        if !found {
            return false;
        }
        let Some(chat) = self.key.clone().and_then(|key| self.chats.get_mut(&key)) else {
            return false;
        };
        chat.list.scroll_to(key, SHOW_POST_OFFSET);
        // Showing a post replaces the jump to the "New messages" line.
        chat.jump_to_new = false;
        self.shown = Some(post.clone());
        self.shown_wait = SHOWN_WAIT;
        // Already on screen, the list may not move: report it now.
        self.report_top(ctx);
        self.flash = Some(post.clone());
        self.flashes += 1;
        let flashes = self.flashes;
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(FLASH).await },
            move |me, _, ctx| {
                if me.flashes == flashes {
                    me.flash = None;
                    ctx.notify();
                }
            },
        );
        ctx.notify();
        true
    }

    /// Makes the rows of the chat on screen hold a post it has in the cache: they move to the
    /// part of the chat around it. False if they hold that part already, or it isn't cached.
    /// The caller refreshes.
    fn bring_into_rows(&mut self, post: &PostId, ctx: &mut ViewContext<Self>) -> bool {
        let Some(ChatKey::Channel(channel)) = self.key.clone() else {
            return false;
        };
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return false;
        };
        let Ok(store) = store.read() else {
            return false;
        };
        let Some(key) = store
            .timelines
            .get(&channel)
            .and_then(|timeline| timeline.key_of(post))
        else {
            return false;
        };
        let Some(chat) = self.chats.get_mut(&ChatKey::Channel(channel.clone())) else {
            return false;
        };
        if chat.span.as_ref().is_some_and(|span| span.contains(&key)) {
            return false;
        }
        chat.span = Some(timeline::span_around(
            &store,
            &channel,
            &key,
            timeline::WINDOW_POSTS,
        ));
        true
    }

    /// Back to the newest post, following new ones (the rows move to the newest part of the
    /// chat if they hold an older one).
    fn jump_to_bottom(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.key.clone().and_then(|key| self.chats.get_mut(&key)) else {
            return;
        };
        chat.list.scroll_to_bottom();
        if chat.span.as_ref().is_some_and(|span| span.to.is_some()) {
            chat.span = None;
            self.refresh(ctx);
        }
        ctx.notify();
    }

    /// The buttons at the top for what is on screen: the message at the top (beneath them),
    /// its date line and its segment's start, and whether those are wholly on screen.
    fn top_jumps(&self, chat: &Chat, app: &AppContext) -> TopJumps {
        let rows = &self.shared.rows;
        let viewport = chat.viewport;
        // The viewport's indices are those of the rows until a refresh replaces them.
        if rows.is_empty() || viewport.rows != rows.len() {
            return TopJumps::default();
        }
        let last = viewport.last.min(rows.len() - 1);
        let from = viewport.below_inset.clamp(viewport.first, last);
        let whole = |index: usize| {
            viewport
                .whole
                .is_some_and(|(first, last)| first <= index && index <= last)
        };
        let mut jumps = TopJumps::default();
        let message = (from..=last)
            .find(|&index| matches!(rows[index], RowData::Post(_) | RowData::Activity { .. }));
        if let Some(message) = message
            && let Some(date) = (0..message)
                .rev()
                .find(|&index| matches!(rows[index], RowData::Date(_)))
            && !whole(date)
            && let RowData::Date(label) = &rows[date]
            && let Some(key) = chat.list.key_at(date)
        {
            jumps.day = Some((label.clone(), key));
        }
        // Segments of the chat as it is, not of a filter's matches.
        let post = (from..=last).find_map(|index| match &rows[index] {
            RowData::Post(data) => Some((index, data.post.id.clone())),
            _ => None,
        });
        if let Some((index, post)) = post
            && self.active_filter().is_none()
            && let Some(sense) = self.chat_sense(app)
            && sense.segments.len() > 1
            && let Some(segment) = sense.segment_of(&post).and_then(|k| sense.segments.get(k))
        {
            let first = &segment.first_post;
            let start = rows[..=index].iter().rposition(|row| match row {
                RowData::Divider(data) => data.post == *first,
                RowData::Post(data) => data.post.id == *first,
                _ => false,
            });
            // The divider wholly; without one, the first message's top.
            let seen = start.is_some_and(|start| match &rows[start] {
                RowData::Post(_) => {
                    let divider = start > 0
                        && matches!(&rows[start - 1], RowData::Divider(data) if data.post == *first);
                    if divider {
                        whole(start - 1)
                    } else {
                        viewport.whole.is_some_and(|(first, _)| first <= start) && start <= last
                    }
                }
                _ => whole(start),
            });
            if !seen {
                jumps.segment = Some((segment.title.clone(), first.clone()));
            }
        }
        jumps
    }

    /// The start of the day of the message at the top: its date line, beneath the buttons.
    fn jump_to_day(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(day) = self.chat().and_then(|chat| self.top_jumps(chat, ctx).day) else {
            return;
        };
        let Some(chat) = self.key.clone().and_then(|key| self.chats.get_mut(&key)) else {
            return;
        };
        chat.list.scroll_to(day.1, TOP_JUMP_OFFSET);
        chat.jump_to_new = false;
        ctx.notify();
    }

    /// The start of the segment of the message at the top: its divider (or first message),
    /// beneath the buttons. A start outside the rows brings them to it, and one not loaded is
    /// shown as a post from elsewhere is.
    fn jump_to_segment(&mut self, ctx: &mut ViewContext<Self>) {
        let Some((_, post)) = self
            .chat()
            .and_then(|chat| self.top_jumps(chat, ctx).segment)
        else {
            return;
        };
        let start = |rows: &[RowData]| {
            rows.iter().find_map(|row| match row {
                RowData::Divider(data) if data.post == post => {
                    Some(timeline::RowKey::Topic(post.clone()))
                }
                RowData::Post(data) if data.post.id == post => {
                    Some(timeline::RowKey::Post(post.clone()))
                }
                _ => None,
            })
        };
        let mut key = start(&self.shared.rows);
        if key.is_none() && self.bring_into_rows(&post, ctx) {
            self.refresh(ctx);
            key = start(&self.shared.rows);
        }
        let Some(key) = key else {
            self.show_post(&post, ctx);
            return;
        };
        let Some(chat) = self.key.clone().and_then(|key| self.chats.get_mut(&key)) else {
            return;
        };
        chat.list.scroll_to(key, TOP_JUMP_OFFSET);
        chat.jump_to_new = false;
        // The segment's first message is the one being read (the Outline follows).
        self.shown = Some(post);
        self.shown_wait = SHOWN_WAIT;
        self.report_top(ctx);
        ctx.notify();
    }

    /// A refresh after the events queued now: the store's changes come in several events.
    fn refresh_soon(&mut self, ctx: &mut ViewContext<Self>) {
        self.stale = true;
        if self.refresh_queued {
            return;
        }
        self.refresh_queued = true;
        let _ = ctx.spawn(async {}, |me, _, ctx| {
            me.refresh_queued = false;
            if me.stale {
                me.refresh(ctx);
            }
        });
    }

    /// Shows a thread (the right panel's), or nothing.
    pub fn set_thread(&mut self, root: Option<PostId>, ctx: &mut ViewContext<Self>) {
        self.set_key(root.map(ChatKey::Thread), ctx);
    }

    /// The thread shown, if any.
    pub fn thread(&self) -> Option<&PostId> {
        self.root()
    }

    /// The chat or thread shown, if any.
    pub fn key(&self) -> Option<&ChatKey> {
        self.key.as_ref()
    }

    /// Shows a chat or a thread (the active tab's), or nothing.
    pub fn set_key(&mut self, key: Option<ChatKey>, ctx: &mut ViewContext<Self>) {
        // Files have their own views.
        let key = key.filter(ChatKey::is_chat);
        if key == self.key {
            return;
        }
        if let Some(key) = &key
            && !self.chats.contains_key(key)
        {
            let (list, viewports) = TimelineState::new();
            list.set_top_inset(TOP_JUMP_OFFSET);
            let id = key.clone();
            ctx.spawn_stream_local(
                viewports,
                move |me, viewport, ctx| me.on_viewport(&id, viewport, ctx),
                |_, _| {},
            );
            self.chats.insert(
                key.clone(),
                Chat {
                    list,
                    last_viewed_at: None,
                    // A thread opens at its newest reply.
                    jump_to_new: matches!(key, ChatKey::Channel(_)),
                    viewport: Viewport::default(),
                    visible: None,
                    loading_older: None,
                    loading_newer: None,
                    span: None,
                    map: None,
                    map_state: Default::default(),
                    top_jumps: TopJumps::default(),
                    selection: MessageSelection::default(),
                },
            );
        }
        if self.mode == ChatMode::Panel {
            // The panel shows one thread at a time.
            self.chats.retain(|known, _| Some(known) == key.as_ref());
        }
        self.channel = match &key {
            Some(ChatKey::Channel(channel)) => Some(channel.clone()),
            Some(ChatKey::Thread(root)) => Session::as_ref(ctx)
                .store()
                .and_then(|store| Some(store.read().ok()?.posts.get(root)?.channel_id.clone())),
            Some(ChatKey::File(_)) | None => None,
        };
        if let Some(ChatKey::Thread(root)) = &key {
            Session::as_ref(ctx).send(Command::OpenThread(root.clone()));
        }
        self.key = key;
        self.heard_through = now_ms();
        self.editing = None;
        self.menu = None;
        self.selection_menu = None;
        self.picking = None;
        self.selections.clear();
        self.pending_show = None;
        self.following = None;
        self.thread_read = None;
        self.lookup_dirty = true;
        self.update_composer(ctx);
        self.refresh(ctx);
    }

    /// Whether the chat is one of a tab's split panes (a close button in its header).
    pub fn set_in_split(&mut self, in_split: bool, ctx: &mut ViewContext<Self>) {
        if self.in_split != in_split {
            self.in_split = in_split;
            ctx.notify();
        }
    }

    /// Forgets the chats and threads whose tabs closed.
    pub fn retain(&mut self, open: &[ChatKey]) {
        self.chats.retain(|key, _| open.contains(key));
    }

    /// What the store's changes mean for the chat on screen: its rows are rebuilt only for
    /// changes they show (posts of other chats arrive all the time, each changing its channel
    /// and my membership there), and the lookup for rendering only when names or links would
    /// read differently.
    fn on_changes(&mut self, deltas: &[StoreDelta], ctx: &mut ViewContext<Self>) {
        let Some(key) = self.key.clone() else {
            return;
        };
        // The channel's own timeline and member (a thread's channel matters for its name).
        let channel = match &key {
            ChatKey::Channel(channel) => channel.clone(),
            ChatKey::Thread(_) => self.channel.clone().unwrap_or_default(),
            ChatKey::File(_) => return,
        };
        let is_channel = matches!(key, ChatKey::Channel(_));
        let Some(shared_store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let mut rows = false;
        let mut header = false;
        let mut roles = false;
        // New messages to read out (M9 step 10c).
        let listening = crate::a11y::listening(ctx);
        let mut heard = Vec::new();
        {
            let Ok(store) = shared_store.read() else {
                return;
            };
            for delta in deltas {
                match delta {
                    StoreDelta::TimelineChanged(changed) => {
                        if *changed == channel && is_channel {
                            rows = true;
                            if let Some(chat) = self.chats.get_mut(&key) {
                                chat.loading_older = None;
                                chat.loading_newer = None;
                            }
                        }
                    }
                    StoreDelta::ThreadChanged(root) => {
                        if key == ChatKey::Thread(root.clone()) {
                            rows = true;
                        }
                    }
                    StoreDelta::PostsChanged(ids) => {
                        rows |= ids.iter().any(|id| self.concerns(&store, &key, id));
                        if listening {
                            for id in ids {
                                if self.concerns(&store, &key, id)
                                    && let Some(text) = self.new_message(&store, id)
                                {
                                    heard.push(text);
                                }
                            }
                        }
                    }
                    StoreDelta::PostsRemoved(ids) => {
                        rows |= ids.iter().any(|id| self.shows_post(id));
                    }
                    StoreDelta::PendingChanged(id) => {
                        rows |= self.concerns(&store, &key, &PostId::from(id.as_str()));
                    }
                    StoreDelta::RolesChanged => roles = true,
                    StoreDelta::MemberChanged(changed) if *changed == channel => {
                        rows = true;
                        if !self.lookup.knows_member(&store, &channel) {
                            self.lookup_dirty = true;
                        }
                        // Marked unread by hand (also elsewhere): the "New messages" line moves
                        // to the first unread post.
                        let last_viewed = store
                            .manually_unread
                            .contains(&channel)
                            .then(|| store.channel_members.get(&channel))
                            .flatten()
                            .map(|member| member.last_viewed_at);
                        if is_channel
                            && let Some(last_viewed) = last_viewed
                            && let Some(chat) = self.chats.get_mut(&key)
                        {
                            chat.last_viewed_at = Some(last_viewed);
                        }
                    }
                    StoreDelta::ChannelChanged(changed) => {
                        if *changed == channel {
                            rows = true;
                        }
                        if !self.lookup.knows_channel(&store, changed) {
                            self.lookup_dirty = true;
                        }
                    }
                    // The status on an author's picture.
                    StoreDelta::StatusChanged(user) => rows |= self.shows_user(user),
                    StoreDelta::UserChanged(user) => {
                        // A DM's or GM's name is a member's.
                        header = true;
                        rows |= self.shows_user(user);
                        if !self.lookup.knows_user(&store, user) {
                            self.lookup_dirty = true;
                        }
                        // My mention and highlight keywords are in the lookup.
                        if *user == store.me {
                            self.lookup_dirty = true;
                            rows = true;
                        }
                    }
                    StoreDelta::NamesChanged
                    | StoreDelta::PreferencesChanged
                    | StoreDelta::EmojiChanged
                    | StoreDelta::ConfigChanged
                    | StoreDelta::CrtChanged => {
                        rows = true;
                        self.lookup_dirty = true;
                    }
                    _ => {}
                }
            }
        }
        for text in heard {
            crate::a11y::announce(ctx, text);
        }
        // Messages render with the lookup: a new one renders them again.
        rows |= self.lookup_dirty;
        if rows || roles {
            self.composer
                .update(ctx, |composer, ctx| composer.update_state(ctx));
        }
        if rows {
            self.refresh_soon(ctx);
        } else if header {
            if let Ok(store) = shared_store.read() {
                self.update_header(&store);
            }
            ctx.notify();
        }
    }

    /// Whether a changed (or new) post shows in the chat on screen: it does, or it is in the
    /// part of the channel the rows are for, or it is the thread's.
    /// A message someone else posted here after the chat showed, as it is read out; once each.
    fn new_message(&mut self, store: &Store, id: &PostId) -> Option<String> {
        let post = store.posts.get(id)?;
        if post.create_at <= self.heard_through
            || post.user_id == store.me
            || post.is_system()
            || post.delete_at != 0
        {
            return None;
        }
        self.heard_through = post.create_at;
        let author = store
            .user_name(&post.user_id)
            .unwrap_or_else(|| "Someone".to_owned());
        let text = mm_render::render_post(post, &self.lookup.context()).plain_text();
        let chat = self
            .in_split
            .then(|| store.channel_name(&post.channel_id))
            .flatten();
        Some(crate::a11y::message(&author, &text, chat.as_deref()))
    }

    fn concerns(&self, store: &Store, key: &ChatKey, id: &PostId) -> bool {
        if self.shows_post(id) {
            return true;
        }
        let Some(post) = store.posts.get(id) else {
            return false;
        };
        match key {
            ChatKey::Channel(channel) => {
                if post.channel_id != *channel {
                    return false;
                }
                let span = self
                    .chats
                    .get(key)
                    .and_then(|chat| chat.span.as_ref())
                    .filter(|_| self.active_filter().is_none());
                let at = store
                    .timelines
                    .get(channel)
                    .and_then(|timeline| timeline.key_of(id));
                match (span, at) {
                    (Some(span), Some(at)) => span.contains(&at),
                    // A reply under CRT (its root's count changes too), or no rows yet.
                    (Some(_), None) => false,
                    (None, _) => true,
                }
            }
            ChatKey::Thread(root) => post.id == *root || post.root_id == *root,
            ChatKey::File(_) => false,
        }
    }

    /// The names of the files attached to the next message of a chat or thread, in this view's
    /// composer (it keeps the attachments of every chat it showed).
    pub fn attachment_names(
        &self,
        channel: &ChannelId,
        root: &PostId,
        app: &AppContext,
    ) -> Vec<String> {
        self.composer.as_ref(app).attachment_names(channel, root)
    }

    /// Attaches text as a file to the composer (a snippet).
    pub fn attach_text(&mut self, name: String, text: String, ctx: &mut ViewContext<Self>) {
        self.composer
            .update(ctx, |composer, ctx| composer.attach_text(name, text, ctx));
        ctx.focus(&self.composer);
    }

    /// Replaces an attachment of the composer with changed text.
    pub fn replace_attachment(
        &mut self,
        file: &mm_model::FileId,
        name: String,
        text: String,
        ctx: &mut ViewContext<Self>,
    ) {
        self.composer.update(ctx, |composer, ctx| {
            composer.replace_attachment(file, name, text, ctx)
        });
        ctx.focus(&self.composer);
    }

    /// Whether a post has a row now.
    fn shows_post(&self, id: &PostId) -> bool {
        self.shared.rows.iter().any(|row| match row {
            RowData::Post(data) => data.post.id == *id,
            _ => false,
        })
    }

    /// Whether a user wrote or reacted to a post with a row now.
    fn shows_user(&self, id: &mm_model::UserId) -> bool {
        self.shared.rows.iter().any(|row| match row {
            RowData::Post(data) => {
                data.post.user_id == *id
                    || data.post.metadata.as_ref().is_some_and(|metadata| {
                        metadata
                            .reactions
                            .iter()
                            .any(|reaction| reaction.user_id == *id)
                    })
            }
            _ => false,
        })
    }

    /// A menu's choice made in the root view's picker: run it as the menu's own options do.
    pub(crate) fn run_menu_choice(
        &mut self,
        post: PostId,
        action: String,
        cookie: String,
        selected: String,
        ctx: &mut ViewContext<Self>,
    ) {
        self.on_embed_action(
            EmbedAction::Run {
                post,
                action,
                cookie,
                selected,
            },
            ctx,
        );
    }

    fn on_embed_action(&mut self, action: EmbedAction, ctx: &mut ViewContext<Self>) {
        match action {
            EmbedAction::ToggleImage(post) => {
                if !self.embeds.toggled.remove(&post) {
                    self.embeds.toggled.insert(post);
                }
            }
            EmbedAction::RemovePreview(post) => {
                Session::as_ref(ctx).send(Command::RemoveLinkPreview(post))
            }
            EmbedAction::GoToPost { channel, post } => {
                ctx.emit(ChannelEvent::GoToPost { channel, post });
                return;
            }
            EmbedAction::Pick {
                post,
                action,
                cookie,
                name,
                data_source,
            } => {
                ctx.emit(ChannelEvent::PickOption {
                    post,
                    action,
                    cookie,
                    name,
                    data_source,
                });
                return;
            }
            EmbedAction::ToggleMenu { post, action } => {
                let key = (post, action);
                self.embeds.menu = if self.embeds.menu.as_ref() == Some(&key) {
                    None
                } else {
                    Some(key)
                };
            }
            EmbedAction::Run {
                post,
                action,
                cookie,
                selected,
            } => {
                self.embeds.menu = None;
                self.embeds
                    .actions
                    .entry(post.clone())
                    .or_default()
                    .insert(action.clone(), ActionState::Running);
                Session::as_ref(ctx).send(Command::PostAction {
                    post,
                    action,
                    cookie,
                    selected,
                });
            }
        }
        self.refresh_soon(ctx);
    }

    fn on_post_action_done(
        &mut self,
        post: &PostId,
        action: &str,
        result: &Result<(), String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(states) = self.embeds.actions.get_mut(post) else {
            return;
        };
        match result {
            Ok(()) => {
                states.remove(action);
                if states.is_empty() {
                    self.embeds.actions.remove(post);
                }
            }
            Err(error) => {
                states.insert(action.to_owned(), ActionState::Failed(error.clone()));
            }
        }
        self.refresh_soon(ctx);
    }

    fn on_image_ready(&mut self, key: ImageKey, ctx: &mut ViewContext<Self>) {
        if !self.requested.contains(&key) {
            return;
        }
        if let ImageKey::Emoji(_) = key {
            // Custom emoji change the layout of their messages.
            for chat in self.chats.values() {
                chat.list.clear_heights();
            }
        }
        self.images.insert(key);
        self.refresh_soon(ctx);
    }

    fn on_viewport(&mut self, key: &ChatKey, viewport: Viewport, ctx: &mut ViewContext<Self>) {
        let at_bottom_changed = self
            .chats
            .get(key)
            .is_some_and(|chat| chat.viewport.at_bottom != viewport.at_bottom);
        let mut visible_changed = false;
        if let Some(chat) = self.chats.get_mut(key) {
            chat.viewport = viewport;
            if self.key.as_ref() == Some(key) {
                let rows = &self.shared.rows;
                let times: Vec<i64> = rows
                    .get(viewport.first..=viewport.last.min(rows.len().saturating_sub(1)))
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|row| match row {
                        RowData::Post(data) => Some(data.post.create_at),
                        _ => None,
                    })
                    .collect();
                let visible = times
                    .first()
                    .zip(times.last())
                    .map(|(&a, &b)| (a, b, times.len()));
                visible_changed = visible != chat.visible;
                chat.visible = visible;
            }
        }
        if self.key.as_ref() == Some(key) {
            // MapWrap's band follows what is on screen (the list reports after it drew).
            if visible_changed && matches!(key, ChatKey::Channel(_)) {
                ctx.notify();
            }
            self.load_if_near_an_end(ctx);
            self.fit_rows(ctx);
            // A shown post scrolled away no longer stands for what is being read.
            if let Some(shown) = &self.shown {
                let rows = &self.shared.rows;
                let on_screen = self.chat().is_some_and(|chat| {
                    rows.get(
                        chat.viewport.first..=chat.viewport.last.min(rows.len().saturating_sub(1)),
                    )
                    .is_some_and(|rows| {
                        rows.iter()
                            .any(|row| matches!(row, RowData::Post(data) if data.post.id == *shown))
                    })
                });
                if on_screen {
                    self.shown_wait = 0;
                } else if self.shown_wait > 0 {
                    // Not there yet: the list is still on its way.
                    self.shown_wait -= 1;
                    if self.shown_wait == 0 {
                        self.shown = None;
                    }
                } else {
                    self.shown = None;
                }
            }
            // The Outline's current row follows the message being read.
            self.report_top(ctx);
            // The buttons at the top follow the message there.
            let jumps = self
                .chat()
                .map(|chat| self.top_jumps(chat, ctx))
                .unwrap_or_default();
            if let Some(chat) = self.chats.get_mut(key)
                && chat.top_jumps != jumps
            {
                chat.top_jumps = jumps;
                ctx.notify();
            }
            if at_bottom_changed {
                ctx.notify();
            }
        }
    }

    /// Asks for the next page when a loadable hole is within a few rows of the screen. The
    /// list keeps the first message on screen in place ([`RowKey::holds_place`]), so a hole
    /// between loaded posts loads on that message's side: after the posts above it when one
    /// of them is on screen, else before the posts below it. Each page then moves the hole
    /// away from the screen; a page on the other side would leave it in view to ask for the
    /// next, to the end of the history (ReportedIssues.md MAP-001).
    fn load_if_near_an_end(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(ChatKey::Channel(channel)) = self.key.clone() else {
            return;
        };
        let rows = &self.shared.rows;
        let Some(chat) = self.chats.get_mut(&ChatKey::Channel(channel.clone())) else {
            return;
        };
        if rows.is_empty() || chat.viewport.rows != rows.len() {
            return;
        }
        let first = chat.viewport.first.saturating_sub(LOAD_MARGIN);
        let last = (chat.viewport.last + LOAD_MARGIN).min(rows.len() - 1);
        let shown = chat.viewport.first;
        let mut load = HoleLoads::default();
        for index in first..=last {
            let RowData::Hole {
                kind, above, below, ..
            } = &rows[index]
            else {
                continue;
            };
            // at the bottom the list keeps the bottom in place, below any hole
            let anchored_above = !chat.viewport.at_bottom
                && rows[shown.min(index)..index]
                    .iter()
                    .any(RowData::holds_place);
            load.add(*kind, anchored_above, above, below);
        }
        let due = |since: Option<Instant>| since.is_none_or(|at| at.elapsed() > LOAD_RETRY);
        let session = Session::as_ref(ctx);
        if let Some(post) = load.before
            && due(chat.loading_older)
        {
            chat.loading_older = Some(Instant::now());
            session.send(Command::LoadBefore {
                channel: channel.clone(),
                post,
            });
        }
        if let Some(post) = load.after
            && due(chat.loading_newer)
        {
            chat.loading_newer = Some(Instant::now());
            // a page, and the rows on screen once more, so the posts fill the screen
            let shown_rows = chat.viewport.last.saturating_sub(chat.viewport.first) + 1;
            session.send(Command::LoadAfter {
                channel: channel.clone(),
                post,
                count: LOAD_AFTER_PAGE + shown_rows as u32,
            });
        } else if load.newer && due(chat.loading_newer) {
            chat.loading_newer = Some(Instant::now());
            session.send(Command::LoadNewer(channel));
        }
    }

    /// Moves the part of a long chat the rows hold with the screen: more posts from the cache
    /// near either end of the rows, and fewer far from the screen once there are many.
    fn fit_rows(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(ChatKey::Channel(channel)) = self.key.clone() else {
            return;
        };
        if self.active_filter().is_some() {
            return;
        }
        let editing = self.editing.is_some();
        let rows = &self.shared.rows;
        let Some(chat) = self.chats.get_mut(&ChatKey::Channel(channel.clone())) else {
            return;
        };
        let Some(span) = chat.span.clone() else {
            return;
        };
        if rows.is_empty() || chat.viewport.rows != rows.len() {
            return;
        }
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let Ok(store) = store.read() else {
            return;
        };
        let mut fitted = span.clone();
        if span.from.is_some() && chat.viewport.first < EXTEND_MARGIN {
            fitted = timeline::extended(&store, &channel, &fitted, true, EXTEND_POSTS);
        }
        if span.to.is_some() && chat.viewport.last + EXTEND_MARGIN >= rows.len() {
            fitted = timeline::extended(&store, &channel, &fitted, false, EXTEND_POSTS);
        }
        // A post being edited keeps its row.
        if rows.len() > MAX_ROWS && !editing {
            let key_of = |row: &RowData| match row {
                RowData::Post(data) => store
                    .timelines
                    .get(&channel)
                    .and_then(|timeline| timeline.key_of(&data.post.id)),
                _ => None,
            };
            let visible = &rows[chat.viewport.first..=chat.viewport.last.min(rows.len() - 1)];
            let first: Option<Key> = visible.iter().find_map(key_of);
            let last: Option<Key> = visible.iter().rev().find_map(key_of);
            if let (Some(first), Some(last)) = (first, last) {
                fitted = timeline::trimmed(&store, &channel, &fitted, &first, &last, KEEP_POSTS);
            }
        }
        if fitted != span {
            log::debug!(
                "rows of {channel} move: {:?}..{:?} to {:?}..{:?}",
                span.from.as_ref().map(|key| key.0),
                span.to.as_ref().map(|key| key.0),
                fitted.from.as_ref().map(|key| key.0),
                fitted.to.as_ref().map(|key| key.0),
            );
            chat.span = Some(fitted);
            drop(store);
            self.refresh(ctx);
        }
    }

    /// The part of the channel the rows are built for: the chat's part, moved to a post to
    /// show or the "New messages" line to open at if it doesn't hold them.
    fn chat_span(&mut self, store: &Store, channel: &ChannelId) -> Span {
        let key = ChatKey::Channel(channel.clone());
        let pending_show = self.pending_show.clone();
        let Some(chat) = self.chats.get_mut(&key) else {
            return Span::all();
        };
        let mut span = chat
            .span
            .take()
            .unwrap_or_else(|| timeline::bottom_span(store, channel, timeline::WINDOW_POSTS));
        let line = chat
            .jump_to_new
            .then_some(chat.last_viewed_at)
            .flatten()
            .and_then(|last_viewed_at| store.new_messages_post(channel, last_viewed_at));
        let wanted = pending_show.or(line).and_then(|post| {
            store
                .timelines
                .get(channel)
                .and_then(|timeline| timeline.key_of(&post))
        });
        if let Some(wanted) = wanted
            && !span.contains(&wanted)
        {
            span = timeline::span_around(store, channel, &wanted, timeline::WINDOW_POSTS);
        }
        chat.span = Some(span.clone());
        span
    }

    /// Rebuilds the rows of the chat on screen from the store.
    fn refresh(&mut self, ctx: &mut ViewContext<Self>) {
        self.stale = false;
        let started = Instant::now();
        let Some(key) = self.key.clone() else {
            ctx.notify();
            return;
        };
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let Ok(store) = store.read() else {
            return;
        };
        // A thread's channel is known once its root post is.
        let channel = match &key {
            ChatKey::Channel(channel) => Some(channel.clone()),
            ChatKey::Thread(root) => store.posts.get(root).map(|post| post.channel_id.clone()),
            ChatKey::File(_) => return,
        };
        let channel_changed = channel != self.channel;
        if channel_changed {
            self.channel = channel.clone();
            self.lookup_dirty = true;
        }
        if let Some(channel) = &channel {
            let team = channel_team(&store, channel);
            if self.lookup_dirty {
                self.lookup = Rc::new(ChatLookup::new(&store, channel, team.as_ref()));
                *self.docs.borrow_mut() = Docs::default();
                self.lookup_dirty = false;
            }
        }
        self.update_header(&store);
        // A thread: Follow in the header, and marking it read while it is on screen (CRT,
        // `markThreadAsRead` when the thread has unread replies).
        let mut mark_read = None;
        if let ChatKey::Thread(root) = &key {
            let actions = store.post_actions(root, now_ms());
            self.following = actions.follow.then_some(actions.following);
            if store.crt_enabled()
                && let Some(state) = store.thread_states.get(root)
                && (state.unread_replies > 0 || state.unread_mentions > 0)
                && self.thread_read != Some((root.clone(), state.last_reply_at))
            {
                self.thread_read = Some((root.clone(), state.last_reply_at));
                mark_read = Some(root.clone());
            }
        }

        if !self.chats.contains_key(&key) {
            return;
        }
        let filter = self.active_filter().map(|filter| filter.ids.clone());
        let mut rows = match &key {
            ChatKey::Channel(channel) => {
                // A filtered chat shows its matches from all of it.
                let span = match filter {
                    Some(_) => Span::all(),
                    None => self.chat_span(&store, channel),
                };
                let chat = &self.chats[&key];
                chat.list.set_more_below(span.to.is_some());
                timeline::rows_in(&store, channel, chat.last_viewed_at, &span)
            }
            ChatKey::Thread(root) => timeline::thread_rows(&store, root),
            ChatKey::File(_) => return,
        };
        let in_thread = matches!(key, ChatKey::Thread(_));
        if let Some(ids) = &filter {
            rows = filtered(rows, ids);
        }
        let (rows, sense) = match &key {
            ChatKey::Channel(_) => self.with_dividers(rows, ctx),
            ChatKey::Thread(_) | ChatKey::File(_) => (rows, None),
        };
        let BuiltRows {
            data,
            keys,
            wanted,
            wanted_files,
            custom_emoji,
        } = build_rows(
            &store,
            &rows,
            &RowParams {
                channel: channel.clone(),
                title: &self.title,
                theme_generation: self.theme_generation,
                images: &self.images,
                account_dir: &self.account_dir,
                in_thread,
                sense: sense.as_deref(),
                files: &self.files,
                embeds: &self.embeds,
            },
        );
        self.update_map(&store, ctx);
        // `advanced_settings/unread_scroll_position` (M9 step 3c): an unread chat opens at its
        // newest message instead of the "New messages" line.
        let from_newest = store.preference("advanced_settings", "unread_scroll_position")
            == Some("start_from_newest");
        drop(store);
        self.request_images(wanted, ctx);
        self.request_file_images(wanted_files, ctx);
        self.custom_emoji = Rc::new(custom_emoji);
        if channel_changed {
            self.update_composer(ctx);
        }
        if let Some(root) = mark_read {
            Session::as_ref(ctx).send(Command::MarkThreadRead(root));
        }

        log::debug!(
            "rows of {key:?}: {} in {:.1} ms",
            data.len(),
            started.elapsed().as_secs_f64() * 1000.
        );
        let chat = self.chats.get_mut(&key).expect("chat");
        chat.list.set_rows(keys);
        if chat.jump_to_new {
            let has_line = data.iter().any(|row| matches!(row, RowData::NewMessages));
            if has_line && from_newest {
                chat.jump_to_new = false;
            } else if has_line {
                chat.list
                    .scroll_to(timeline::RowKey::NewMessages, NEW_LINE_OFFSET);
                chat.jump_to_new = false;
            } else if !data.is_empty() && chat.last_viewed_at.is_some() {
                chat.jump_to_new = false;
            }
        }
        // Hover states of posts no longer shown go, and so does the edit of a deleted post.
        let shown = |id: &PostId| {
            data.iter()
                .any(|row| matches!(row, RowData::Post(post) if post.post.id == *id))
        };
        self.hover.borrow_mut().retain(|id, _| shown(id));
        self.selections.retain(shown);
        self.chips.borrow_mut().retain(|(id, _), _| shown(id));
        if self
            .picking
            .as_ref()
            .is_some_and(|picking| matches!(picking, Picking::Reaction(post, _, _) if !shown(post)))
        {
            self.picking = None;
        }
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| !shown(&editing.post))
        {
            self.stop_edit(ctx);
        }
        self.shared = Rc::new(Shared {
            rows: data,
            lookup: self.lookup.clone(),
            docs: self.docs.clone(),
            custom_emoji: self.custom_emoji.clone(),
            hover: self.hover.clone(),
            toolbar: self.toolbar.clone(),
            chips: self.chips.clone(),
            cards: self.cards.clone(),
            embed_states: self.embed_states.clone(),
            posts: self.posts,
            dividers: self.dividers.clone(),
            edit_buttons: self.edit_buttons.clone(),
            selections: self.selections.clone(),
            button_keys: RefCell::default(),
        });
        self.load_if_near_an_end(ctx);
        if let Some(post) = self.pending_show.clone()
            && self.try_show(&post, ctx)
        {
            self.pending_show = None;
        }
        ctx.notify();
    }

    /// The channel's name, icon and header line, and its member count.
    fn update_header(&mut self, store: &Store) {
        let Some(channel) = &self.channel else {
            return;
        };
        self.title = store
            .channel_name(channel)
            .unwrap_or_else(|| channel.to_string());
        self.icon = Some(icon_kind(store, channel));
        // The header as one line of plain text (Markdown removed).
        self.header = store
            .channels
            .get(channel)
            .map(|channel| mm_render::render(&channel.header, &self.lookup.context()).plain_text())
            .unwrap_or_default();
        self.members = store
            .channel_stats
            .get(channel)
            .map(|stats| stats.member_count);
    }

    /// The cards' images: on disk, else the `mini_preview` at once and the thumbnail and
    /// preview asked for.
    fn request_file_images(&mut self, files: Vec<mm_model::FileInfo>, ctx: &mut ViewContext<Self>) {
        let Some(dir) = self.account_dir.clone() else {
            return;
        };
        let mut changed = false;
        let mut fetch = Vec::new();
        for info in files {
            if !self.files.requested.insert(info.id.clone()) {
                continue;
            }
            if let Some(path) = CardFiles::image_on_disk(&dir, &info.id) {
                self.files.images.insert(info.id.clone(), path);
                changed = true;
                continue;
            }
            if let Some(bytes) = info
                .mini_preview
                .as_deref()
                .and_then(file_cards::decode_mini)
            {
                let id = file_cards::mini_asset_id(&info.id);
                warpui::assets::asset_cache::AssetCache::handle(ctx).update(ctx, |cache, ctx| {
                    cache.insert_raw_asset_bytes::<warpui::image_cache::ImageType>(id, &bytes, ctx)
                });
                self.files.minis.insert(info.id.clone());
                changed = true;
            }
            if info.has_preview_image {
                fetch.push(info);
            }
        }
        if !fetch.is_empty() {
            Session::as_ref(ctx).send(Command::FileThumbnails(fetch));
        }
        if changed {
            self.refresh_soon(ctx);
        }
    }

    fn on_file_event(&mut self, event: &FileEvent, ctx: &mut ViewContext<Self>) {
        match event {
            FileEvent::Thumbnail(id) => {
                if self.files.requested.contains(id)
                    && let Some(dir) = &self.account_dir
                    && let Some(path) = CardFiles::image_on_disk(dir, id)
                {
                    self.files.images.insert(id.clone(), path);
                    self.refresh_soon(ctx);
                }
            }
            FileEvent::Progress { id, done, total } => {
                if self.files.opening.contains_key(id) {
                    self.files.transfers.insert(
                        id.clone(),
                        Transfer::Downloading {
                            done: *done,
                            total: *total,
                        },
                    );
                    self.refresh_soon(ctx);
                }
            }
            FileEvent::Ready { id, path } => {
                if let Some(info) = self.files.opening.remove(id) {
                    self.files.transfers.remove(id);
                    self.refresh_soon(ctx);
                    ctx.emit(ChannelEvent::OpenFile {
                        path: path.clone(),
                        info: Box::new(info),
                    });
                }
            }
            FileEvent::Failed { id, error } => {
                if self.files.opening.remove(id).is_some() {
                    self.files
                        .transfers
                        .insert(id.clone(), Transfer::Failed(error.clone()));
                    self.refresh_soon(ctx);
                }
            }
            FileEvent::Indexed(_) | FileEvent::ChatListed(_) | FileEvent::Found { .. } => {}
        }
    }

    /// The images attached to the chat's (or thread's) loaded posts, oldest first.
    fn chat_images(&self, app: &AppContext) -> Vec<mm_model::FileInfo> {
        let Some(key) = &self.key else {
            return Vec::new();
        };
        let Some(store) = Session::as_ref(app).store() else {
            return Vec::new();
        };
        let Ok(store) = store.read() else {
            return Vec::new();
        };
        let mut posts: Vec<&Post> = store
            .posts
            .values()
            .map(AsRef::as_ref)
            .filter(|post| !post.is_deleted())
            .filter(|post| match key {
                ChatKey::Channel(channel) => post.channel_id == *channel,
                ChatKey::Thread(root) => post.id == *root || post.root_id == *root,
                ChatKey::File(_) => false,
            })
            .collect();
        posts.sort_by_key(|post| (post.create_at, post.id.clone()));
        posts
            .into_iter()
            .filter_map(|post| post.metadata.as_ref())
            .flat_map(|metadata| &metadata.files)
            .filter(|file| {
                file.delete_at == 0 && file_cards::kind_of(file) == file_cards::FileKind::Image
            })
            .cloned()
            .collect()
    }

    /// A card was clicked: the engine answers with the file on disk, downloading it first.
    fn open_file(&mut self, post: &PostId, file: &mm_model::FileId, ctx: &mut ViewContext<Self>) {
        let info = Session::as_ref(ctx)
            .store()
            .and_then(|store| store.read().ok())
            .and_then(|store| {
                store
                    .posts
                    .get(post)
                    .and_then(|post| post.metadata.as_ref())
                    .and_then(|metadata| metadata.files.iter().find(|info| info.id == *file))
                    .cloned()
            });
        let (Some(info), Some(dir)) = (info, self.account_dir.clone()) else {
            return;
        };
        if file_cards::kind_of(&info) == file_cards::FileKind::Image {
            let images = self.chat_images(ctx);
            let index = images
                .iter()
                .position(|image| image.id == info.id)
                .unwrap_or(0);
            let images = if images.is_empty() {
                vec![info]
            } else {
                images
            };
            ctx.emit(ChannelEvent::OpenImages { images, index });
            return;
        }
        self.files.opening.insert(info.id.clone(), info.clone());
        if !mm_sync::files::file_path(&dir, &info).is_file() {
            self.files.transfers.insert(
                info.id.clone(),
                Transfer::Downloading {
                    done: 0,
                    total: None,
                },
            );
            self.refresh_soon(ctx);
        }
        Session::as_ref(ctx).send(Command::OpenFile(Box::new(info)));
    }

    fn request_images(&mut self, keys: Vec<ImageKey>, ctx: &mut ViewContext<Self>) {
        let Some(dir) = self.account_dir.clone() else {
            return;
        };
        for key in keys {
            if self.images.contains(&key) || !self.requested.insert(key.clone()) {
                continue;
            }
            if key.path(&dir).is_file() {
                self.images.insert(key);
            } else {
                Session::as_ref(ctx).send(Command::FetchImage(key));
            }
        }
    }

    fn render_header(
        &self,
        chat_colors: &ChatColors,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Box<dyn Element> {
        if self.root().is_some() {
            return self.render_thread_header(appearance, app);
        }
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.main_text_color(theme.background()).into_solid();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.);
        if let Some(kind) = self.icon {
            row.add_child(channel_icon(kind, text, chat_colors, font));
        }
        row.add_child(
            Text::new_inline(self.title.clone(), font, size + 2.)
                .with_color(text)
                .with_style(Properties::default().weight(Weight::Bold))
                .finish(),
        );
        row.add_child(
            Expanded::new(
                1.,
                Text::new_inline(self.header.clone(), font, size)
                    .with_color(muted)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            )
            .finish(),
        );
        if let Some(members) = self.members {
            row.add_child(
                Flex::row()
                    .with_spacing(4.)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(icon(Icon::Users, muted, 14.))
                    .with_child(
                        Text::new_inline(members.to_string(), font, size)
                            .with_color(muted)
                            .finish(),
                    )
                    .finish(),
            );
        }
        let close = self.close_pane_button(appearance, app);
        let has_close = close.is_some();
        if let Some(button) = close {
            row.add_child(button);
        }
        let container = Container::new(row.finish()).with_padding_left(SIDE_PADDING);
        let container = if has_close {
            container.with_padding_right(8.)
        } else {
            container.with_padding_right(SIDE_PADDING)
        };
        ConstrainedBox::new(
            container
                .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                .finish(),
        )
        .with_height(HEADER_HEIGHT)
        .finish()
    }

    /// The close button of a chat or thread in a split pane (M9 step 9).
    fn close_pane_button(
        &self,
        appearance: &Appearance,
        app: &AppContext,
    ) -> Option<Box<dyn Element>> {
        if self.mode != ChatMode::Tab || !self.in_split {
            return None;
        }
        let theme = appearance.theme();
        let tooltip = shortcut_tooltip(app, "Close the pane", "panes:close");
        Some(
            icon_button_with_color(
                appearance,
                Icon::X,
                false,
                self.close_state.clone(),
                theme.sub_text_color(theme.background()),
            )
            .with_tooltip(move || tooltip)
            .build()
            .on_click(|ctx, _, _| ctx.dispatch_typed_action(ChannelAction::ClosePane))
            .with_cursor(Cursor::PointingHand)
            .finish(),
        )
    }
}

impl ChannelView {
    /// A thread's header (the webapp's RHS header): "Thread", the channel's name, Follow or
    /// Following (CRT), and in the right panel a close button.
    fn render_thread_header(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text = theme.main_text_color(theme.background()).into_solid();
        let muted = theme.sub_text_color(theme.background()).into_solid();
        let link = theme.chat().link;
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.)
            .with_child(
                Text::new_inline("Thread", font, size + 2.)
                    .with_color(text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            )
            .with_child(
                Expanded::new(
                    1.,
                    Text::new_inline(self.title.clone(), font, size)
                        .with_color(muted)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            );
        if let Some(following) = self.following {
            let label = if following { "Following" } else { "Follow" };
            let tip = if following {
                "Stop following the thread"
            } else {
                "Follow the thread: you're notified of its replies"
            };
            let tip = shortcut_tooltip(app, tip, TOGGLE_FOLLOW);
            row.add_child(
                tooltip_button(
                    self.follow_state.clone(),
                    tip,
                    ButtonTooltipPosition::Below,
                    move |over| {
                        let mut chip = Container::new(
                            Text::new_inline(label, font, size - 1.)
                                .with_color(link)
                                .with_style(Properties::default().weight(Weight::Bold))
                                .finish(),
                        )
                        .with_horizontal_padding(10.)
                        .with_vertical_padding(4.)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                        chip = if following {
                            chip.with_background_color(fade(link, if over { 0.16 } else { 0.08 }))
                        } else {
                            chip.with_border(Border::all(1.).with_border_color(fade(link, 0.6)))
                                .with_background_color(fade(link, if over { 0.08 } else { 0. }))
                        };
                        chip.finish()
                    },
                )
                .with_cursor(Cursor::PointingHand)
                .on_click(|ctx, _, _| ctx.dispatch_typed_action(ChannelAction::ToggleFollow))
                .finish(),
            );
        }
        if self.mode == ChatMode::Panel {
            let tooltip =
                shortcut_tooltip(app, "Open the thread beside the chat", OPEN_THREAD_BESIDE);
            row.add_child(
                icon_button_with_color(
                    appearance,
                    Icon::SplitRight,
                    false,
                    self.open_beside_state.clone(),
                    theme.sub_text_color(theme.background()),
                )
                .with_tooltip(move || tooltip)
                .build()
                .on_click(|ctx, _, _| ctx.dispatch_typed_action(ChannelAction::OpenBeside))
                .with_cursor(Cursor::PointingHand)
                .finish(),
            );
            let tooltip = shortcut_tooltip(app, "Open the thread in a tab", OPEN_THREAD_IN_TAB);
            row.add_child(
                icon_button_with_color(
                    appearance,
                    Icon::LinkExternal,
                    false,
                    self.open_in_tab_state.clone(),
                    theme.sub_text_color(theme.background()),
                )
                .with_tooltip(move || tooltip)
                .build()
                .on_click(|ctx, _, _| ctx.dispatch_typed_action(ChannelAction::OpenInTab))
                .with_cursor(Cursor::PointingHand)
                .finish(),
            );
            let tooltip = button_tooltip(appearance, "Close the thread", Some(esc_label()));
            row.add_child(
                icon_button_with_color(
                    appearance,
                    Icon::X,
                    false,
                    self.close_state.clone(),
                    theme.sub_text_color(theme.background()),
                )
                .with_tooltip(move || tooltip)
                .build()
                .on_click(|ctx, _, _| ctx.dispatch_typed_action(ChannelAction::Close))
                .with_cursor(Cursor::PointingHand)
                .finish(),
            );
        }
        if let Some(button) = self.close_pane_button(appearance, app) {
            row.add_child(button);
        }
        ConstrainedBox::new(
            Container::new(row.finish())
                .with_padding_left(SIDE_PADDING)
                .with_padding_right(8.)
                .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
                .finish(),
        )
        .with_height(HEADER_HEIGHT)
        .finish()
    }

    /// "carol is typing..." between the timeline and the composer; the line keeps its height
    /// so the composer doesn't move.
    fn render_typing(&self, style: &RowStyle, app: &AppContext) -> Box<dyn Element> {
        let session = Session::as_ref(app);
        let text = self
            .channel
            .as_ref()
            .zip(session.active())
            .and_then(|(channel, active)| {
                let users = active.typing(channel, &self.root().cloned().unwrap_or_default());
                let store = session.store()?.read().ok()?;
                let names: Vec<String> = users
                    .iter()
                    .map(|user| {
                        store
                            .user_name(user)
                            .unwrap_or_else(|| "Someone".to_owned())
                    })
                    .collect();
                composer::typing_text(&names)
            })
            .unwrap_or_default();
        ConstrainedBox::new(
            Container::new(
                Text::new_inline(text, style.font, style.size - 2.)
                    .with_color(style.muted)
                    .finish(),
            )
            .with_horizontal_padding(SIDE_PADDING + 2.)
            .finish(),
        )
        .with_height(style.size + 6.)
        .finish()
    }
}

/// The rows of a filtered chat: the matching posts (each with its header, since its
/// neighbours may be gone) and the date separators of their days.
fn filtered(rows: Vec<Row>, ids: &HashSet<PostId>) -> Vec<Row> {
    let mut kept: Vec<Row> = Vec::new();
    for row in rows {
        match row {
            Row::Post { post, pending, .. } if ids.contains(&post.id) => kept.push(Row::Post {
                post,
                consecutive: false,
                pending,
            }),
            Row::Date(date) => {
                if matches!(kept.last(), Some(Row::Date(_))) {
                    kept.pop();
                }
                kept.push(Row::Date(date));
            }
            _ => {}
        }
    }
    if matches!(kept.last(), Some(Row::Date(_))) {
        kept.pop();
    }
    kept
}

/// "Showing 12 of 340 messages matching "deploy" · Show all".
fn filter_banner(filter: &ChatFilter, style: &RowStyle) -> Box<dyn Element> {
    let text = format!(
        "Showing {} of {} messages matching \u{201c}{}\u{201d} · ",
        filter.ids.len(),
        filter.total,
        filter.query
    );
    let start = text.chars().count();
    let label = format!("{text}Show all");
    let end = label.chars().count();
    Container::new(
        Text::new_inline(label, style.font, style.size - 1.)
            .with_color(style.text)
            .with_highlights([HighlightedRange {
                highlight: Highlight::new().with_foreground_color(style.palette.link),
                highlight_indices: (start..end).collect(),
            }])
            .with_clickable_char_range(start..end, |_, ctx, _| {
                ctx.dispatch_typed_action(ChannelAction::ClearFilter)
            })
            .finish(),
    )
    .with_horizontal_padding(SIDE_PADDING)
    .with_vertical_padding(8.)
    .with_background_color(fade(style.chat.button_bg, 0.1))
    .finish()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// The team whose channels `~name` refers to: the channel's, else (DMs and GMs) the first of
/// my teams by name.
fn channel_team(store: &Store, channel: &ChannelId) -> Option<TeamId> {
    store
        .channels
        .get(channel)
        .map(|channel| channel.team_id.clone())
        .filter(|team| !team.is_empty())
        .or_else(|| {
            let mut teams: Vec<_> = store.teams.values().collect();
            teams.sort_by(|a, b| a.display_name.cmp(&b.display_name));
            teams.first().map(|team| team.id.clone())
        })
}

fn start_text(store: &Store, channel: &ChannelId, name: &str) -> (String, String) {
    let Some(info) = store.channels.get(channel) else {
        return (format!("Beginning of {name}"), String::new());
    };
    match info.channel_type {
        ChannelType::Direct => {
            let partner = dm_partner(&info.name, &store.me);
            if partner.as_ref() == Some(&store.me) {
                (
                    "This is your space".to_owned(),
                    "Draft messages, list your to-dos or keep links and files handy.".to_owned(),
                )
            } else {
                (
                    name.to_owned(),
                    format!("This is the start of your conversation with {name}."),
                )
            }
        }
        ChannelType::Group => (
            name.to_owned(),
            "This is the start of your conversation with this group.".to_owned(),
        ),
        _ => (format!("Beginning of {name}"), info.purpose.clone()),
    }
}

/// What a refresh needs besides the store and the rows.
pub(crate) struct RowParams<'a> {
    pub channel: Option<ChannelId>,
    pub title: &'a str,
    pub theme_generation: u64,
    pub images: &'a HashSet<ImageKey>,
    pub account_dir: &'a Option<PathBuf>,
    pub in_thread: bool,
    /// The chat's analysis, for its divider rows.
    pub sense: Option<&'a mm_sense::ChatSense>,
    /// The file cards' images and downloads.
    pub files: &'a CardFiles,
    pub embeds: &'a EmbedState,
}

/// The rows' data with their keys and content versions, the images they want and the custom
/// emoji at hand.
pub(crate) struct BuiltRows {
    data: Vec<RowData>,
    keys: Vec<(timeline::RowKey, u64)>,
    wanted: Vec<ImageKey>,
    /// Images among the attachments, for their thumbnails.
    wanted_files: Vec<mm_model::FileInfo>,
    custom_emoji: CustomEmoji,
}

#[cfg(test)]
impl BuiltRows {
    pub(crate) fn len(&self) -> usize {
        self.data.len()
    }
}

/// Each row's data for drawing, from the store (the work of a refresh).
/// The newest loaded post above the hole row at `index` and the oldest below it, by their
/// places in the channel's timeline: the rows may start or end inside a stretch, or combine
/// posts into an activity row.
fn hole_keys(
    store: &Store,
    channel: Option<&ChannelId>,
    rows: &[Row],
    index: usize,
) -> (Option<Key>, Option<Key>) {
    let key = |row: &Row| match row {
        Row::Post { post, .. } => Some((post.create_at, post.id.clone())),
        Row::Activity {
            first, create_at, ..
        } => Some((*create_at, first.clone())),
        _ => None,
    };
    let Some(timeline) = channel.and_then(|channel| store.timelines.get(channel)) else {
        return (None, None);
    };
    match rows[index + 1..].iter().find_map(key) {
        Some(next) => {
            let above = timeline.keys_before(&next).next().cloned();
            let below = match &above {
                Some(above) => timeline.keys_after(above).next().cloned(),
                None => timeline
                    .keys_after(&(i64::MIN, PostId::default()))
                    .next()
                    .cloned(),
            };
            (above, below)
        }
        // the hole at the end: newer posts not loaded
        None => (timeline.newest().cloned(), None),
    }
}

pub(crate) fn build_rows(store: &Store, rows: &[Row], params: &RowParams) -> BuiltRows {
    let channel = &params.channel;
    let in_thread = params.in_thread;
    let clock = Clock::of(store);
    let now = now_ms();
    let today = clock.today(now);
    let crt = store.crt_enabled();
    let mut wanted: Vec<ImageKey> = Vec::new();
    let mut wanted_files = Vec::new();
    let link_previews = store.config.get("EnableLinkPreviews") == Some("true")
        && store.preference("display_settings", "link_previews") != Some("false");
    let collapsed = store.preference("display_settings", "collapse_previews") == Some("true");
    // Quick reactions: three of my recent emoji in a chat, one in the narrower thread panel.
    let quick: Vec<String> =
        if store.preference("display_settings", "one_click_reactions_enabled") == Some("false") {
            Vec::new()
        } else {
            store
                .recent_emojis()
                .into_iter()
                .take(if in_thread {
                    1
                } else {
                    crate::post_menu::MAX_QUICK_REACTIONS
                })
                .collect()
        };
    let mut custom_emoji = CustomEmoji::new();
    let mut data = Vec::with_capacity(rows.len());
    let mut keys = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let key = row.key(rows.get(index + 1));
        let mut hasher = DefaultHasher::new();
        params.theme_generation.hash(&mut hasher);
        let row_data = match row {
            Row::Start => {
                let (title, subtitle) = channel
                    .as_ref()
                    .map(|channel| start_text(store, channel, params.title))
                    .unwrap_or_default();
                title.hash(&mut hasher);
                subtitle.hash(&mut hasher);
                RowData::Start { title, subtitle }
            }
            Row::Date(date) => RowData::Date(timeline::date_label(*date, today)),
            Row::NewMessages => RowData::NewMessages,
            Row::Hole(kind) => {
                let time = |row: &Row| match row {
                    Row::Post { post, .. } => Some(post.create_at),
                    Row::Activity { create_at, .. } => Some(*create_at),
                    _ => None,
                };
                let before = rows[..index].iter().rev().find_map(time);
                let after = rows[index + 1..].iter().find_map(time);
                let gap = hole_keys(store, channel.as_ref(), rows, index);
                let above = gap.0.as_ref().map(|key| key.1.clone());
                let below = gap.1.as_ref().map(|key| key.1.clone());
                let created = channel
                    .as_ref()
                    .and_then(|channel| store.channels.get(channel))
                    .map(|channel| channel.create_at);
                let label = map::hole_label(*kind, before, after, created, clock.zone);
                label.hash(&mut hasher);
                RowData::Hole {
                    kind: *kind,
                    label,
                    above,
                    below,
                    gap,
                }
            }
            Row::ReplyCount(count) => {
                count.hash(&mut hasher);
                RowData::ReplyCount(*count)
            }
            Row::Topic(post) => {
                let data = params
                    .sense
                    .and_then(|sense| topics::divider_data(sense, post))
                    .unwrap_or_else(|| topics::DividerData {
                        post: post.clone(),
                        ..Default::default()
                    });
                data.hash(&mut hasher);
                RowData::Divider(Box::new(data))
            }
            Row::Activity {
                text,
                create_at,
                keys,
                ..
            } => {
                text.hash(&mut hasher);
                RowData::Activity {
                    text: text.clone(),
                    time: clock.time(*create_at),
                    keys: keys.clone(),
                }
            }
            Row::Post {
                post,
                consecutive,
                pending,
            } => {
                let author = timeline::author(store, post);
                if let Some(picture) = &author.picture {
                    wanted.push(picture.clone());
                }
                let reacted: Vec<String> = post
                    .metadata
                    .iter()
                    .flat_map(|metadata| &metadata.reactions)
                    .map(|reaction| reaction.emoji_name.clone())
                    .collect();
                let names = custom_emoji_names(&post.message)
                    .into_iter()
                    .chain(reacted.iter().map(String::as_str))
                    .chain(quick.iter().map(String::as_str));
                for name in names {
                    if let Some(emoji) = store.emoji.get(name) {
                        let key = ImageKey::Emoji(emoji.id.clone());
                        if let Some(dir) = &params.account_dir
                            && params.images.contains(&key)
                        {
                            custom_emoji.insert(name.to_owned(), key.path(dir));
                        }
                        wanted.push(key);
                    }
                }
                // The previews' images, and the quoted post's author.
                let mut web_images = HashMap::new();
                let mut quoted_by = None;
                if embed_cards::may_have_extras(post) {
                    for url in embed_cards::image_urls(post, link_previews) {
                        let key = ImageKey::Web(url.clone());
                        if let Some(dir) = params.account_dir
                            && params.images.contains(&key)
                        {
                            web_images.insert(url, key.path(dir));
                        }
                        wanted.push(key);
                    }
                    if let Some(mm_render::embeds::Embed::Permalink(preview)) =
                        mm_render::embeds::embed(post)
                    {
                        let at = preview.post.create_at;
                        let date = clock.zone.date(at);
                        let when = if date == today {
                            clock.time(at)
                        } else {
                            format!("{} {}", date.format("%-d %b %Y"), clock.time(at))
                        };
                        quoted_by = Some((
                            store
                                .user_name(&preview.post.user_id)
                                .unwrap_or_else(|| "Someone".to_owned()),
                            when,
                        ));
                    }
                }
                let menu = params
                    .embeds
                    .menu
                    .as_ref()
                    .filter(|(menu_post, _)| *menu_post == post.id)
                    .map(|(_, action)| action.clone());
                let post_data = PostData {
                    web_images: Rc::new(web_images),
                    link_previews,
                    image_open: collapsed == params.embeds.toggled.contains(&post.id),
                    quoted_by,
                    post_actions: params.embeds.actions.get(&post.id).cloned(),
                    menu,
                    avatar: author
                        .picture
                        .as_ref()
                        .filter(|key| params.images.contains(key))
                        .and_then(|key| Some(key.path(params.account_dir.as_ref()?))),
                    time: clock.time(post.create_at),
                    reactions: {
                        let actions = store.post_actions(&post.id, now);
                        timeline::reaction_chips(store, post, actions.react, actions.unreact)
                    },
                    edited: (post.edit_at != 0 && !post.is_deleted()).then(|| {
                        let history =
                            post.user_id == store.me && store.post_actions(&post.id, now).edit;
                        let mut label = timeline::edited_label(&clock, post.edit_at, now);
                        if history {
                            label.push_str(" · Click to view history");
                        }
                        (label, history)
                    }),
                    files: post
                        .metadata
                        .iter()
                        .flat_map(|metadata| &metadata.files)
                        .filter(|file| file.delete_at == 0)
                        .map(|file| {
                            let card = params.files.card(file);
                            if card.kind == file_cards::FileKind::Image
                                && !params.files.images.contains_key(&file.id)
                            {
                                wanted_files.push(file.clone());
                            }
                            card
                        })
                        .collect(),
                    replies: if crt && post.is_root() && !in_thread {
                        post.reply_count
                    } else {
                        0
                    },
                    is_reply: !crt && !post.is_root() && !in_thread,
                    actions: store.post_actions(&post.id, now),
                    quick_reactions: {
                        let actions = store.post_actions(&post.id, now);
                        if actions.emoji_picker && actions.react && !post.is_system() {
                            quick.clone()
                        } else {
                            Vec::new()
                        }
                    },
                    post: post.clone(),
                    consecutive: *consecutive,
                    pending: *pending,
                    author,
                };
                (
                    &post_data.post.update_at,
                    post_data.consecutive,
                    post_data.pending.map(|pending| pending == Pending::Failed),
                    &post_data.author.name,
                    format!("{:?}", post_data.author.presence),
                    &post_data.quick_reactions,
                    &post_data.reactions,
                    &post_data.files,
                    post_data.replies,
                    post_data.is_reply,
                    post_data.post.is_pinned,
                    post_data.actions.saved,
                )
                    .hash(&mut hasher);
                (
                    post_data.web_images.len(),
                    post_data.link_previews,
                    post_data.image_open,
                    &post_data.quoted_by,
                    &post_data.menu,
                    post_data.post_actions.as_ref().map(|states| {
                        let mut states: Vec<String> =
                            states.iter().map(|state| format!("{state:?}")).collect();
                        states.sort();
                        states
                    }),
                )
                    .hash(&mut hasher);
                RowData::Post(Box::new(post_data))
            }
        };
        keys.push((key, hasher.finish()));
        data.push(row_data);
    }
    BuiltRows {
        data,
        keys,
        wanted,
        wanted_files,
        custom_emoji,
    }
}

/// `:name:` tokens of a message (candidates for custom emoji).
fn custom_emoji_names(message: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = message;
    while let Some(start) = rest.find(':') {
        let after = &rest[start + 1..];
        match after.find(':') {
            Some(end)
                if end > 0
                    && after[..end]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+')) =>
            {
                names.push(&after[..end]);
                rest = &after[end + 1..];
            }
            Some(_) => rest = after,
            None => break,
        }
    }
    names
}

/// Fonts and colours of the rows, from the theme.
struct RowStyle {
    palette: Palette,
    chat: ChatColors,
    font: FamilyId,
    size: f32,
    text: ColorU,
    muted: ColorU,
    border: ColorU,
    error: ColorU,
    /// The chat's background (the ring around a status dot).
    background: ColorU,
}

fn row_style(appearance: &Appearance) -> RowStyle {
    let chat = appearance.theme().chat();
    let palette = Palette::of(appearance);
    RowStyle {
        background: appearance.theme().background().into_solid(),
        font: palette.font,
        size: palette.size,
        text: palette.text,
        muted: palette.muted,
        border: palette.border,
        error: chat.error_text,
        chat,
        palette,
    }
}

fn click_handler() -> OnClick {
    Rc::new(|target, ctx| ctx.dispatch_typed_action(ChannelAction::Click(target)))
}

fn post_doc(shared: &Shared, post: &Post) -> Rc<MessageDoc> {
    let mut docs = shared.docs.borrow_mut();
    if let Some((update_at, doc)) = docs.posts.get(&post.id)
        && *update_at == post.update_at
    {
        return doc.clone();
    }
    let doc = Rc::new(if post.is_deleted() {
        mm_render::render("*(message deleted)*", &shared.lookup.context())
    } else {
        mm_render::render_post(post, &shared.lookup.context())
    });
    docs.posts
        .insert(post.id.clone(), (post.update_at, doc.clone()));
    doc
}

/// A post's previews, parsed once per version (`None` for most posts).
fn post_extras(shared: &Shared, post: &Post) -> Option<Rc<Extras>> {
    if post.is_deleted() || !embed_cards::may_have_extras(post) {
        return None;
    }
    let mut docs = shared.docs.borrow_mut();
    if let Some((update_at, extras)) = docs.extras.get(&post.id)
        && *update_at == post.update_at
    {
        return Some(extras.clone());
    }
    let extras = Rc::new(embed_cards::parse(post, &shared.lookup.context()));
    docs.extras
        .insert(post.id.clone(), (post.update_at, extras.clone()));
    Some(extras)
}

fn activity_doc(shared: &Shared, text: &str) -> Rc<MessageDoc> {
    let mut docs = shared.docs.borrow_mut();
    docs.activity
        .entry(text.to_owned())
        .or_insert_with(|| Rc::new(mm_render::render(text, &shared.lookup.context())))
        .clone()
}

fn render_row(
    shared: &Shared,
    style: &RowStyle,
    index: usize,
    state: &RowState,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let element = render_row_content(shared, style, index, state, appearance);
    if topics::dimmed(shared.rows.get(index), state.focus.as_ref()) {
        let veil = fade(appearance.theme().background().into_solid(), 0.7);
        return topics::Veil::new(element, veil).finish();
    }
    element
}

fn render_row_content(
    shared: &Shared,
    style: &RowStyle,
    index: usize,
    state: &RowState,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let Some(row) = shared.rows.get(index) else {
        return Empty::new().finish();
    };
    match row {
        RowData::Start { title, subtitle } => {
            let mut column = Flex::column().with_spacing(4.).with_child(
                Text::new(title.clone(), style.font, style.size + 5.)
                    .with_color(style.text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            );
            if !subtitle.is_empty() {
                column.add_child(
                    Text::new(subtitle.clone(), style.font, style.size)
                        .with_color(style.muted)
                        .finish(),
                );
            }
            Container::new(column.finish())
                .with_horizontal_padding(SIDE_PADDING)
                .with_padding_top(24.)
                .with_padding_bottom(12.)
                .finish()
        }
        RowData::Date(label) => separator(label, style.muted, style.border, style),
        RowData::Divider(data) => topics::render_divider(shared, style, data, state, appearance),
        RowData::ReplyCount(count) => separator(
            &timeline::replies_label(*count),
            style.muted,
            style.border,
            style,
        ),
        RowData::NewMessages => separator(
            "New messages",
            style.chat.new_message_separator,
            style.chat.new_message_separator,
            style,
        ),
        RowData::Hole {
            kind,
            label,
            below,
            gap,
            ..
        } => {
            let selected = state.selection.covers_gap(gap.0.as_ref(), gap.1.as_ref());
            let action = match kind {
                HoleKind::Older | HoleKind::Newer => Some(ChannelAction::Load(*kind)),
                HoleKind::Gap => below.clone().map(ChannelAction::LoadGap),
                HoleKind::Replies => None,
            };
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Shrinkable::new(
                        1.,
                        Text::new(label.clone(), style.font, style.size - 1.)
                            .with_color(style.muted)
                            .finish(),
                    )
                    .finish(),
                );
            if let Some(action) = action {
                let text = "Load";
                row.add_child(
                    Container::new(
                        Text::new_inline(text, style.font, style.size - 1.)
                            .with_color(style.palette.link)
                            .with_style(Properties::default().weight(Weight::Bold))
                            .with_clickable_char_range(0..text.len(), move |_, ctx, _| {
                                ctx.dispatch_typed_action(action.clone())
                            })
                            .finish(),
                    )
                    .with_padding_left(12.)
                    .finish(),
                );
            }
            let dashed = Border {
                dash: Some(warpui::scene::Dash {
                    dash_length: 4.,
                    gap_length: 3.,
                    force_consistent_gap_length: true,
                }),
                ..Border::all(1.).with_border_color(fade(style.muted, 0.6))
            };
            let hole = Container::new(
                Container::new(row.finish())
                    .with_horizontal_padding(12.)
                    .with_vertical_padding(10.)
                    .with_background_color(fade(style.muted, 0.06))
                    .with_border(dashed)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
                    .finish(),
            )
            .with_horizontal_padding(SIDE_PADDING)
            .with_vertical_padding(8.)
            .finish();
            // a selection running over the messages not loaded has them too
            if selected {
                with_selection_menu(SelectedRow::new(hole).finish(), shared.posts)
            } else {
                hole
            }
        }
        RowData::Activity { text, time, keys } => {
            let doc = activity_doc(shared, text);
            let renderer = MessageRenderer {
                leaves: None,
                palette: &style.palette,
                custom_emoji: &shared.custom_emoji,
                on_click: click_handler(),
                muted: true,
            };
            let gutter = Text::new_inline(time.clone(), style.font, style.size - 3.)
                .with_color(fade(style.muted, 0.8))
                .finish();
            let row = post_layout(
                Container::new(gutter).with_padding_top(2.).finish(),
                renderer.render(&doc),
                4.,
            );
            let row = if state.selection.has_row(keys) {
                with_selection_menu(row, shared.posts)
            } else {
                row
            };
            selectable_row(row, keys.clone(), &state.selection)
        }
        RowData::Post(data) => {
            let id = data.post.id.clone();
            let mouse_state = shared
                .hover
                .borrow_mut()
                .entry(id.clone())
                .or_default()
                .clone();
            let flashing = state.flash.as_ref() == Some(&id);
            let menu_open = state.menu.as_ref() == Some(&id);
            let picker_open = state.picker.as_ref() == Some(&id);
            let (menu, picker) = (state.menu.as_ref(), state.picker.as_ref());
            let editing = state
                .editing
                .as_ref()
                .filter(|editing| editing.post == id)
                .map(|editing| (editing, &state.editor));
            // The edited post has no toolbar or menu.
            let has_actions = data.actions.any() && editing.is_none();
            let menu_id = id.clone();
            let posts = shared.posts;
            let row = Hoverable::new(mouse_state, |mouse| {
                let highlighted =
                    has_actions && shows_actions(&id, mouse.is_hovered(), menu, picker);
                let mut post =
                    Container::new(render_post(shared, style, data, editing, appearance));
                if flashing {
                    post = post.with_background_color(fade(style.chat.mention_highlight_bg, 0.55));
                } else if editing.is_some() {
                    post = post.with_background_color(fade(style.chat.button_bg, 0.08));
                } else if highlighted {
                    post = post.with_background_color(fade(style.text, 0.04));
                }
                if !highlighted {
                    return post.finish();
                }
                let mut stack = Stack::new().with_child(post.finish());
                stack.add_positioned_child(
                    render_toolbar(
                        shared.posts,
                        &shared.toolbar,
                        &id,
                        ToolbarState {
                            keys: shared.button_keys.borrow().clone(),
                            react: data.actions.emoji_picker,
                            reply: data.actions.reply && !state.thread,
                            menu_open,
                            picker_open,
                            quick: data
                                .quick_reactions
                                .iter()
                                .map(|name| {
                                    (
                                        name.clone(),
                                        emoji_element(name, &shared.custom_emoji, 18., style),
                                    )
                                })
                                .collect(),
                        },
                        appearance,
                    ),
                    warpui::elements::OffsetPositioning::offset_from_parent(
                        pathfinder_geometry::vector::vec2f(-SIDE_PADDING, 2.),
                        warpui::elements::ParentOffsetBounds::ParentByPosition,
                        warpui::elements::ParentAnchor::TopRight,
                        warpui::elements::ChildAnchor::TopRight,
                    ),
                );
                stack.finish()
            })
            .on_right_click(move |ctx, _, position| {
                if has_actions {
                    let action = posts.open_at(ctx, menu_id.clone(), position);
                    ctx.dispatch_typed_action(action);
                }
            })
            .finish();
            // in the message being edited, a click with Shift is the editor's
            if editing.is_some() {
                return row;
            }
            let keys = vec![(data.post.create_at, data.post.id.clone())];
            // the one selected message: its buttons' shortcuts open its menu and picker here
            let row = if state.selection.is_just(&keys) {
                warpui::elements::SavePosition::new(row, &shared.posts.selected_position()).finish()
            } else {
                row
            };
            selectable_row(row, keys, &state.selection)
        }
    }
}

/// A message as a copy or a file of messages has it (ReportedIssues.md CHAT-004): `copied`
/// under its author ("System" for a system message, user decision) and its time; `whole`: with
/// the names of its files.
fn entry(store: &Store, clock: &Clock, post: &Post, copied: Copied, whole: bool) -> Entry {
    let files = post
        .metadata
        .iter()
        .filter(|_| whole)
        .flat_map(|metadata| &metadata.files)
        .map(|file| file.name.clone())
        .collect();
    Entry {
        copied,
        author: if post.is_system() {
            "System".to_owned()
        } else {
            timeline::author(store, post).name
        },
        posted: clock.zone.local(post.create_at),
        time: clock.time(post.create_at),
        files,
    }
}

/// A selected row without a menu of its own (system messages, messages not loaded): a
/// right-click on it opens the selected messages' menu.
fn with_selection_menu(
    row: Box<dyn Element>,
    posts: PostMenuHost<ChannelAction>,
) -> Box<dyn Element> {
    EventHandler::new(row)
        .on_right_mouse_down(move |ctx, _, position| {
            let action = posts.open_selection_at(ctx, position);
            ctx.dispatch_typed_action(action);
            DispatchEventResult::StopPropagation
        })
        .finish()
}

/// A row of messages that a click with Ctrl/Cmd or Shift held selects (ReportedIssues.md
/// CHAT-004), drawn selected when it is. `keys` are its messages, oldest first.
fn selectable_row(
    row: Box<dyn Element>,
    keys: Vec<Key>,
    selection: &MessageSelection,
) -> Box<dyn Element> {
    let row = if selection.has_row(&keys) {
        SelectedRow::new(row).finish()
    } else {
        row
    };
    ModifiedClick::new(row, move |ctx, _, held| {
        ctx.dispatch_typed_action(ChannelAction::SelectMessages {
            keys: keys.clone(),
            held,
        });
    })
    .finish()
}

/// The gutter (avatar or time) and the content of a post-like row.
fn post_layout(gutter: Box<dyn Element>, content: Box<dyn Element>, top: f32) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(fixed_width(GUTTER, gutter))
            .with_child(Shrinkable::new(1., content).finish())
            .finish(),
    )
    .with_horizontal_padding(SIDE_PADDING)
    .with_padding_top(top)
    .with_padding_bottom(2.)
    .finish()
}

/// A button over the timeline: "Jump to newest" at the bottom, the starts of the day and of
/// the segment at the top.
fn jump_button(
    mouse_state: &MouseStateHandle,
    label: String,
    action: ChannelAction,
    tooltip: (Box<dyn Element>, ButtonTooltipPosition),
    style: &RowStyle,
) -> Box<dyn Element> {
    let chat_colors = style.chat;
    let (font, size) = (style.font, style.size);
    let (tooltip, position) = tooltip;
    tooltip_button(mouse_state.clone(), tooltip, position, move |over| {
        let background = if over {
            chat_colors.button_bg
        } else {
            fade(chat_colors.button_bg, 0.9)
        };
        Container::new(
            Text::new_inline(label.clone(), font, size - 1.)
                .with_color(chat_colors.button_text)
                .with_style(Properties::default().weight(Weight::Bold))
                .finish(),
        )
        .with_horizontal_padding(12.)
        .with_vertical_padding(6.)
        .with_background_color(background)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}

fn separator(label: &str, color: ColorU, line: ColorU, style: &RowStyle) -> Box<dyn Element> {
    let rule = || {
        Expanded::new(
            1.,
            ConstrainedBox::new(Rect::new().with_background_color(line).finish())
                .with_height(1.)
                .finish(),
        )
        .finish()
    };
    Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(rule())
            .with_child(
                Container::new(
                    Text::new_inline(label.to_owned(), style.font, style.size - 2.)
                        .with_color(color)
                        .with_style(Properties::default().weight(Weight::Bold))
                        .finish(),
                )
                .with_horizontal_padding(10.)
                .finish(),
            )
            .with_child(rule())
            .finish(),
    )
    .with_horizontal_padding(SIDE_PADDING)
    .with_vertical_padding(8.)
    .finish()
}

fn render_post(
    shared: &Shared,
    style: &RowStyle,
    data: &PostData,
    editing: Option<(&Editing, &ViewHandle<EditorView>)>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let post = &data.post;
    let small = style.size - 2.;
    let mut content = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.);
    // The webapp's post pre-header.
    if post.is_pinned || data.actions.saved {
        let mut labels = Flex::row()
            .with_spacing(4.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        if post.is_pinned {
            labels.add_child(icon(Icon::Pin, style.muted, small - 1.));
            labels.add_child(
                Text::new_inline("Pinned", style.font, small - 1.)
                    .with_color(style.muted)
                    .finish(),
            );
        }
        if data.actions.saved {
            let label = if post.is_pinned { "· Saved" } else { "Saved" };
            labels.add_child(
                Text::new_inline(label, style.font, small - 1.)
                    .with_color(style.muted)
                    .finish(),
            );
        }
        content.add_child(labels.finish());
    }
    if !data.consecutive {
        let mut header = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.)
            .with_child(
                Text::new_inline(data.author.name.clone(), style.font, style.size)
                    .with_color(style.text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            );
        if data.author.bot {
            header.add_child(
                Container::new(
                    Text::new_inline("BOT", style.font, small - 2.)
                        .with_color(style.muted)
                        .with_style(Properties::default().weight(Weight::Bold))
                        .finish(),
                )
                .with_horizontal_padding(4.)
                .with_background_color(fade(style.text, 0.08))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
                .finish(),
            );
        }
        header.add_child(
            Text::new_inline(data.time.clone(), style.font, small)
                .with_color(style.muted)
                .finish(),
        );
        if post.post_type == crate::timeline::EPHEMERAL {
            header.add_child(
                Text::new_inline("(Only visible to you)", style.font, small)
                    .with_color(style.muted)
                    .finish(),
            );
        }
        if data.is_reply {
            let post = post.id.clone();
            let label = "replied in a thread";
            header.add_child(
                Text::new_inline(label, style.font, small)
                    .with_color(style.palette.link)
                    .with_clickable_char_range(0..label.chars().count(), move |_, ctx, _| {
                        ctx.dispatch_typed_action(ChannelAction::Post(PostAction::Reply {
                            post: post.clone(),
                        }))
                    })
                    .finish(),
            );
        }
        content.add_child(header.finish());
    }
    if let Some((editing, editor)) = editing {
        content.add_child(edit_box(editing, editor, style, shared, appearance));
    } else {
        let doc = post_doc(shared, post);
        let renderer = MessageRenderer {
            // its text can be selected (ReportedIssues.md CHAT-002)
            leaves: Some(Default::default()),
            palette: &style.palette,
            custom_emoji: &shared.custom_emoji,
            on_click: click_handler(),
            muted: post.is_system() || data.pending == Some(Pending::Sending),
        };
        content.add_child(selectable_message(shared, &post.id, renderer.render(&doc)));
    }
    if let (Some((tooltip, history)), None) = (&data.edited, editing) {
        content.add_child(edited_indicator(
            shared, style, &post.id, tooltip, *history, appearance,
        ));
    }
    if editing.is_none()
        && let Some(extras) = post_extras(shared, post)
    {
        let states = shared.embed_states.clone();
        let id = post.id.clone();
        let state = move |key: &str| {
            states
                .borrow_mut()
                .entry((id.clone(), key.to_owned()))
                .or_default()
                .clone()
        };
        let view = EmbedView {
            post,
            appearance,
            palette: &style.palette,
            custom_emoji: &shared.custom_emoji,
            on_click: click_handler(),
            on_action: Rc::new(|action, ctx| {
                ctx.dispatch_typed_action(ChannelAction::Embed(action))
            }),
            state: &state,
            images: &data.web_images,
            link_previews: data.link_previews,
            image_open: data.image_open,
            mine: data.actions.edit,
            quoted_by: data.quoted_by.clone(),
            actions: data.post_actions.as_ref(),
            menu: data.menu.as_deref(),
        };
        if let Some(element) = view.render(&extras) {
            content.add_child(element);
        }
    }
    if !data.files.is_empty() {
        let card_style = CardStyle {
            font: style.font,
            size: style.size,
            text: style.text,
            muted: style.muted,
            border: style.border,
            link: style.chat.link,
            error: style.error,
        };
        let mut cards = Wrap::row().with_spacing(8.).with_run_spacing(8.);
        for card in &data.files {
            let mut states = shared.cards.borrow_mut();
            let state = states
                .entry((card.info.id.clone(), false))
                .or_default()
                .clone();
            let cancel_state = states
                .entry((card.info.id.clone(), true))
                .or_default()
                .clone();
            drop(states);
            let (post, file) = (post.id.clone(), card.info.id.clone());
            let cancel = file.clone();
            cards.add_child(file_cards::render_card(
                card,
                card_style,
                state,
                cancel_state,
                button_tooltip(appearance, "Cancel the download", None),
                move |ctx| {
                    ctx.dispatch_typed_action(ChannelAction::OpenFile {
                        post: post.clone(),
                        file: file.clone(),
                    })
                },
                move |ctx| ctx.dispatch_typed_action(ChannelAction::CancelFile(cancel.clone())),
            ));
        }
        content.add_child(cards.finish());
    }
    let add_chip = data.actions.emoji_picker && editing.is_none();
    if !data.reactions.is_empty() {
        let mut chips = Wrap::row().with_spacing(4.).with_run_spacing(4.);
        let side = (small * 1.3).round();
        for chip in &data.reactions {
            chips.add_child(reaction_chip(shared, style, data, chip, side, appearance));
        }
        if add_chip {
            chips.add_child(add_reaction_chip(shared, style, &post.id, side, appearance));
        }
        content.add_child(chips.finish());
    }
    if data.replies > 0 {
        let label = timeline::replies_label(data.replies as usize);
        let length = label.chars().count();
        let post = post.id.clone();
        content.add_child(
            Flex::row()
                .with_spacing(6.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(icon(Icon::MessageChatSquare, style.palette.link, small))
                .with_child(
                    Text::new_inline(label, style.font, small)
                        .with_color(style.palette.link)
                        .with_clickable_char_range(0..length, move |_, ctx, _| {
                            ctx.dispatch_typed_action(ChannelAction::Post(PostAction::Reply {
                                post: post.clone(),
                            }))
                        })
                        .finish(),
                )
                .finish(),
        );
    }
    match data.pending {
        Some(Pending::Sending) => content.add_child(
            Text::new_inline("Sending…", style.font, small)
                .with_color(style.muted)
                .finish(),
        ),
        Some(Pending::Failed) => content.add_child(failed_line(post.id.to_string(), style)),
        None => {}
    }
    let gutter = if data.consecutive {
        Empty::new().finish()
    } else {
        avatar(&data.author, data.avatar.as_ref(), style)
    };
    post_layout(
        gutter,
        content.finish(),
        if data.consecutive { 2. } else { 10. },
    )
}

/// A message's text in a `SelectableArea` (ReportedIssues.md CHAT-002): a drag selects in it,
/// and the view hears which characters of the message's document are selected
/// (`crate::text_selection`).
fn selectable_message(
    shared: &Shared,
    post: &PostId,
    message: Box<dyn Element>,
) -> Box<dyn Element> {
    let selections = shared.selections.clone();
    let id = post.clone();
    let area = SelectableArea::new(
        shared.selections.area(post),
        move |update, ctx, _| {
            let ranges = update
                .selection
                .as_deref()
                .map(crate::text_selection::decode)
                .unwrap_or_default();
            // every area hears every click and clears itself: only a message whose selection
            // changes tells the view
            if !ranges.is_empty() || selections.is_selected(&id) {
                ctx.dispatch_typed_action(ChannelAction::TextSelected {
                    post: id.clone(),
                    ranges,
                });
            }
        },
        message,
    )
    .finish();
    // the area takes the press, which neither the chat's own handler nor the other messages'
    // areas then see: the view clears their selections and gives the chat the keyboard (for
    // Ctrl+C)
    let id = post.clone();
    EventHandler::new(area)
        .with_always_handle()
        .on_left_mouse_down(move |ctx, _, _| {
            ctx.dispatch_typed_action(ChannelAction::TextPressed(id.clone()));
            DispatchEventResult::PropagateToParent
        })
        .finish()
}

/// The editor in place of a message being edited, with the keys to save and cancel under it
/// (or why it can't be saved).
fn edit_box(
    editing: &Editing,
    editor: &ViewHandle<EditorView>,
    style: &RowStyle,
    shared: &Shared,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let border = if editing.error.is_some() {
        style.error
    } else {
        style.palette.link
    };
    // the text and the buttons placed as in the composer (ReportedIssues.md COMP-003)
    let mut tools: Vec<Box<dyn Element>> = Vec::new();
    if editing.emoji_shown {
        tools.push(editing.emoji.render(
            editing.emoji_keys.clone(),
            ChannelAction::EditEmoji,
            appearance,
        ));
    }
    let field = Container::new(editing.formatting.render_field(
        &editing.bar,
        editor,
        MAX_EDIT_HEIGHT,
        tools,
        ChannelAction::EditFormatting,
        appearance,
    ))
    .with_horizontal_padding(10.)
    .with_padding_top(8.)
    .with_padding_bottom(4.)
    .with_border(Border::all(1.).with_border_color(border))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)));
    let (note, color) = match &editing.error {
        Some(error) => (error.clone(), style.error),
        None => (editing.hint.to_owned(), style.muted),
    };
    // the webapp's inline edit has Save and Cancel too (ReportedIssues.md COMP-003)
    let footer = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.)
        .with_child(
            Expanded::new(
                1.,
                Text::new(note, style.font, style.size - 2.)
                    .with_color(color)
                    .finish(),
            )
            .finish(),
        )
        .with_child(ml_workspace::settings_page::text_button(
            appearance,
            &shared.edit_buttons[0],
            "Cancel",
            "Stop editing; the message stays as it was",
            true,
            ChannelAction::CancelEdit,
        ))
        .with_child(ml_workspace::settings_page::text_button(
            appearance,
            &shared.edit_buttons[1],
            "Save",
            "Save the edited message",
            true,
            ChannelAction::SaveEdit,
        ))
        .finish();
    let field =
        warpui::elements::SavePosition::new(field.finish(), &editing.formatting.position_id)
            .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.)
        .with_child(field)
        .with_child(footer)
        .finish()
}

/// A reaction chip: the emoji and its count, marked when one is mine; a click adds or
/// removes mine, hovering shows who reacted.
/// An emoji by name at `side` pixels, or `:name:` when it has no image.
fn emoji_element(
    name: &str,
    custom: &CustomEmoji,
    side: f32,
    style: &RowStyle,
) -> Box<dyn Element> {
    let emoji = match mm_emoji::by_name(name) {
        Some(emoji) => EmojiRef::System {
            name: name.to_owned(),
            image: emoji.image(),
        },
        None => EmojiRef::Custom {
            name: name.to_owned(),
        },
    };
    emoji_image(&emoji, custom)
        .map(|image| {
            ConstrainedBox::new(image)
                .with_width(side)
                .with_height(side)
                .finish()
        })
        .unwrap_or_else(|| {
            Text::new_inline(format!(":{name}:"), style.font, style.size - 2.)
                .with_color(style.text)
                .finish()
        })
}

fn reaction_chip(
    shared: &Shared,
    style: &RowStyle,
    data: &PostData,
    chip: &ReactionChip,
    side: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let small = style.size - 2.;
    let name = &chip.name;
    let image = emoji_element(name, &shared.custom_emoji, side, style);
    let clickable = if chip.mine {
        data.actions.unreact
    } else {
        data.actions.react
    };
    let state = shared
        .chips
        .borrow_mut()
        .entry((data.post.id.clone(), name.clone()))
        .or_default()
        .clone();
    let (mine, count) = (chip.mine, chip.count);
    let tooltip = appearance
        .ui_builder()
        .tool_tip(chip.tooltip.clone())
        .build()
        .finish();
    let (link, text) = (style.chat.link, style.text);
    let font = style.font;
    let mut hoverable = Hoverable::new(state, move |state| {
        let (background, border) = match (mine, clickable && state.is_hovered()) {
            (true, false) => (fade(link, 0.12), link),
            (true, true) => (fade(link, 0.2), link),
            (false, false) => (fade(text, 0.06), fade(text, 0.06)),
            (false, true) => (fade(text, 0.1), fade(text, 0.3)),
        };
        let chip = Container::new(
            Flex::row()
                .with_spacing(4.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(image)
                .with_child(
                    Text::new_inline(count.to_string(), font, small)
                        .with_color(if mine { link } else { text })
                        .finish(),
                )
                .finish(),
        )
        .with_horizontal_padding(6.)
        .with_vertical_padding(2.)
        .with_background_color(background)
        .with_border(Border::all(1.).with_border_color(border))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
        .finish();
        if !state.is_hovered() {
            return chip;
        }
        let mut stack = Stack::new().with_child(chip);
        stack.add_positioned_overlay_child(
            tooltip,
            warpui::elements::OffsetPositioning::offset_from_parent(
                pathfinder_geometry::vector::vec2f(0., -4.),
                warpui::elements::ParentOffsetBounds::WindowByPosition,
                warpui::elements::ParentAnchor::TopLeft,
                warpui::elements::ChildAnchor::BottomLeft,
            ),
        );
        stack.finish()
    });
    if clickable {
        let (post, emoji) = (data.post.id.clone(), name.clone());
        hoverable = hoverable
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ChannelAction::Post(PostAction::ToggleReaction {
                    post: post.clone(),
                    emoji: emoji.clone(),
                }))
            });
    }
    hoverable.finish()
}

/// "(edited)" under a message: when, on hover; on my post a click shows the edit history.
fn edited_indicator(
    shared: &Shared,
    style: &RowStyle,
    post: &PostId,
    tooltip: &str,
    history: bool,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let state = shared
        .chips
        .borrow_mut()
        .entry((post.clone(), "(edited)".to_owned()))
        .or_default()
        .clone();
    let tooltip = appearance
        .ui_builder()
        .tool_tip(tooltip.to_owned())
        .build()
        .finish();
    let (font, size, muted, link) = (style.font, style.size - 2., style.muted, style.palette.link);
    let mut indicator = Hoverable::new(state, move |state| {
        let color = if history && state.is_hovered() {
            link
        } else {
            muted
        };
        let text = Text::new_inline("(edited)", font, size)
            .with_color(color)
            .finish();
        if !state.is_hovered() {
            return text;
        }
        let mut stack = Stack::new().with_child(text);
        stack.add_positioned_overlay_child(
            tooltip,
            warpui::elements::OffsetPositioning::offset_from_parent(
                pathfinder_geometry::vector::vec2f(0., -4.),
                warpui::elements::ParentOffsetBounds::WindowByPosition,
                warpui::elements::ParentAnchor::TopLeft,
                warpui::elements::ChildAnchor::BottomLeft,
            ),
        );
        stack.finish()
    });
    if history {
        let post = post.clone();
        indicator = indicator
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(ChannelAction::Post(PostAction::EditHistory {
                    post: post.clone(),
                }))
            });
    }
    // In a row, so only the word takes the pointer.
    Flex::row().with_child(indicator.finish()).finish()
}

/// The `+` chip after a post's reactions: opens the emoji picker.
fn add_reaction_chip(
    shared: &Shared,
    style: &RowStyle,
    post: &PostId,
    side: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let state = shared
        .chips
        .borrow_mut()
        .entry((post.clone(), "+".to_owned()))
        .or_default()
        .clone();
    let (text, muted) = (style.text, style.muted);
    let keys = shared.button_keys.borrow().react.clone();
    let tip = button_tooltip(appearance, "Add a reaction", keys);
    let chip = tooltip_button(state, tip, ButtonTooltipPosition::Above, move |over| {
        let (background, border, color) = if over {
            (fade(text, 0.1), fade(text, 0.3), text)
        } else {
            (fade(text, 0.06), fade(text, 0.06), muted)
        };
        Container::new(icon(Icon::FaceSmile, color, side))
            .with_horizontal_padding(6.)
            .with_vertical_padding(2.)
            .with_background_color(background)
            .with_border(Border::all(1.).with_border_color(border))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click({
        let post = post.clone();
        let posts = shared.posts;
        move |ctx, _, _| {
            let action = posts.open_picker(ctx, post.clone(), PickerAnchor::Chip);
            ctx.dispatch_typed_action(action)
        }
    })
    .finish();
    warpui::elements::SavePosition::new(chip, &shared.posts.add_reaction_position(post)).finish()
}

/// "Message not sent. Retry · Delete" with the two links.
fn failed_line(pending: String, style: &RowStyle) -> Box<dyn Element> {
    const LABEL: &str = "Message not sent. Retry · Delete";
    let link = |word: &str| {
        let start = LABEL[..LABEL.find(word).unwrap_or(0)].chars().count();
        start..start + word.chars().count()
    };
    let (retry, delete) = (link("Retry"), link("Delete"));
    let highlight = |range: &std::ops::Range<usize>| HighlightedRange {
        highlight: Highlight::new().with_foreground_color(style.palette.link),
        highlight_indices: range.clone().collect(),
    };
    let retry_id = pending.clone();
    Text::new_inline(LABEL, style.font, style.size - 2.)
        .with_color(style.error)
        .with_highlights([highlight(&retry), highlight(&delete)])
        .with_clickable_char_range(retry, move |_, ctx, _| {
            ctx.dispatch_typed_action(ChannelAction::Retry(retry_id.clone()))
        })
        .with_clickable_char_range(delete, move |_, ctx, _| {
            ctx.dispatch_typed_action(ChannelAction::Discard(pending.clone()))
        })
        .finish()
}

fn avatar(author: &Author, path: Option<&PathBuf>, style: &RowStyle) -> Box<dyn Element> {
    let round = CornerRadius::with_all(Radius::Percentage(50.));
    let element = match path {
        Some(path) => Image::new(
            AssetSource::LocalFile {
                path: path.to_string_lossy().into_owned(),
                content_version: None,
            },
            CacheOption::BySize,
        )
        .with_corner_radius(round)
        .finish(),
        None => Container::new(
            Align::new(
                Text::new_inline(author.initials.clone(), style.font, style.size - 2.)
                    .with_color(style.chat.button_text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
            )
            .finish(),
        )
        .with_background_color(fade(style.chat.button_bg, 0.85))
        .with_corner_radius(round)
        .finish(),
    };
    let picture = ConstrainedBox::new(element)
        .with_width(AVATAR)
        .with_height(AVATAR)
        .finish();
    let Some(presence) = author.presence else {
        return picture;
    };
    // The status at the picture's lower right, ringed with the background, as the webapp's.
    let dot = |fill: Option<ColorU>| {
        let mut inner = Container::new(Empty::new().finish())
            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)));
        inner = match fill {
            Some(color) => inner.with_background_color(color),
            None => inner.with_border(Border::all(1.5).with_border_color(style.muted)),
        };
        Container::new(
            ConstrainedBox::new(inner.finish())
                .with_width(STATUS_DOT)
                .with_height(STATUS_DOT)
                .finish(),
        )
        .with_uniform_padding(2.)
        .with_background_color(style.background)
        .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
        .finish()
    };
    let dot = match presence {
        crate::chats::Presence::Online => dot(Some(style.chat.online)),
        crate::chats::Presence::Away => dot(Some(style.chat.away)),
        crate::chats::Presence::Dnd => dot(Some(style.chat.dnd)),
        crate::chats::Presence::Offline => dot(None),
    };
    let mut stack = Stack::new().with_child(picture);
    stack.add_positioned_child(
        dot,
        warpui::elements::OffsetPositioning::offset_from_parent(
            pathfinder_geometry::vector::vec2f(3., 3.),
            warpui::elements::ParentOffsetBounds::ParentByPosition,
            warpui::elements::ParentAnchor::BottomRight,
            warpui::elements::ChildAnchor::BottomRight,
        ),
    );
    stack.finish()
}

/// The status dot on a post's picture.
const STATUS_DOT: f32 = 8.;

impl Entity for ChannelView {
    type Event = ChannelEvent;
}

impl View for ChannelView {
    fn ui_name() -> &'static str {
        "ChannelView"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            if std::mem::take(&mut self.focus_timeline) {
                return;
            }
            // Back from a dialog (Delete, after saving empty text): to the open edit.
            if self.editing.is_some() {
                ctx.focus(&self.edit_editor);
            } else {
                ctx.focus(&self.composer);
            }
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let Some(chat) = self.chat() else {
            return Empty::new().finish();
        };
        let style = Rc::new(row_style(appearance));
        let header = self.render_header(&style.chat, appearance, app);
        let shared = self.shared.clone();
        *shared.button_keys.borrow_mut() = button_keys(app);
        let row_style = style.clone();
        let row_state = RowState {
            flash: self.flash.clone(),
            menu: self.menu.as_ref().map(|menu| menu.post.clone()),
            picker: match &self.picking {
                Some(Picking::Reaction(post, _, _)) => Some(post.clone()),
                _ => None,
            },
            thread: self.root().is_some(),
            editing: self.editing.clone().map(|mut editing| {
                editing.bar = editing.formatting.info(self.edit_place(), app);
                editing.emoji_shown = crate::composer_view::emoji_picker_enabled(app);
                editing.emoji_keys = EmojiButton::keys(app);
                editing
            }),
            editor: self.edit_editor.clone(),
            topic_menu: self.topic_menu.as_ref().map(|menu| menu.post().clone()),
            naming: self.naming.clone(),
            name_editor: self.name_editor.clone(),
            focus: self.focus_state(app),
            selection: chat.selection.clone(),
        };
        let list = TimelineList::new(chat.list.clone(), move |index, app| {
            render_row(
                &shared,
                &row_style,
                index,
                &row_state,
                Appearance::as_ref(app),
            )
        });
        let map = self.render_map(chat, &style, app);
        let timeline = Scrollable::vertical(
            self.scroll_state.clone(),
            list.finish_scrollable(),
            if map.is_some() {
                warpui::elements::ScrollbarWidth::None
            } else {
                SCROLLBAR
            },
            fade(style.text, 0.25).into(),
            fade(style.text, 0.45).into(),
            warpui::elements::Fill::None,
        )
        .finish();
        let timeline =
            warpui::elements::SavePosition::new(timeline, &self.shared.timeline_position())
                .finish();
        let timeline = Container::new(timeline).with_padding_bottom(10.).finish();
        let mut map_tooltip = None;
        let timeline = match map {
            Some((map, tooltip)) => {
                map_tooltip = tooltip;
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_child(Shrinkable::new(1., timeline).finish())
                    .with_child(map)
                    .finish()
            }
            None => timeline,
        };
        let timeline = match self.active_filter() {
            Some(filter) => Flex::column()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(filter_banner(filter, &style))
                .with_child(Shrinkable::new(1., timeline).finish())
                .finish(),
            None => timeline,
        };
        let mut stack = Stack::new().with_child(timeline);
        // Positioned, not in a full-size `Container`: a container covers its whole area for
        // hit testing, and the timeline under it then ignored the wheel and hid its scrollbar.
        if !chat.viewport.at_bottom && !self.shared.rows.is_empty() {
            stack.add_positioned_child(
                jump_button(
                    &self.jump_mouse_state,
                    "Jump to newest ↓".to_owned(),
                    ChannelAction::JumpToNewest,
                    (
                        shortcut_tooltip(app, "Go to the newest message", "chat:jump_to_newest"),
                        ButtonTooltipPosition::Above,
                    ),
                    &style,
                ),
                warpui::elements::OffsetPositioning::offset_from_parent(
                    pathfinder_geometry::vector::vec2f(0., -12.),
                    warpui::elements::ParentOffsetBounds::ParentByPosition,
                    warpui::elements::ParentAnchor::BottomMiddle,
                    warpui::elements::ChildAnchor::BottomMiddle,
                ),
            );
        }
        let jumps = self.top_jumps(chat, app);
        if jumps.day.is_some() || jumps.segment.is_some() {
            let mut buttons = Flex::row()
                .with_spacing(8.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center);
            if let Some((label, _)) = &jumps.day {
                buttons.add_child(jump_button(
                    &self.day_mouse_state,
                    format!("↑ {label}"),
                    ChannelAction::JumpToDay,
                    (
                        shortcut_tooltip(app, "Go to the day's first message", JUMP_TO_DAY),
                        ButtonTooltipPosition::Below,
                    ),
                    &style,
                ));
            }
            if let Some((title, _)) = &jumps.segment {
                let title = match title.trim() {
                    "" => "Start of the segment".to_owned(),
                    title => topics::shorten(title, TOP_JUMP_TITLE),
                };
                buttons.add_child(jump_button(
                    &self.segment_mouse_state,
                    format!("↑ {title}"),
                    ChannelAction::JumpToSegment,
                    (
                        shortcut_tooltip(app, "Go to the segment's first message", JUMP_TO_SEGMENT),
                        ButtonTooltipPosition::Below,
                    ),
                    &style,
                ));
            }
            stack.add_positioned_child(
                buttons.finish(),
                warpui::elements::OffsetPositioning::offset_from_parent(
                    pathfinder_geometry::vector::vec2f(0., 6.),
                    warpui::elements::ParentOffsetBounds::ParentByPosition,
                    warpui::elements::ParentAnchor::TopMiddle,
                    warpui::elements::ChildAnchor::TopMiddle,
                ),
            );
        }
        if let Some((tooltip, positioning)) = map_tooltip {
            stack.add_positioned_overlay_child(tooltip, positioning);
        }
        if let Some(menu) = &self.topic_menu {
            let (menu, positioning) = menu.render(self.posts.root_position(), appearance);
            stack.add_positioned_overlay_child(menu, positioning);
        }
        if let Some(menu) = &self.menu {
            stack.add_positioned_overlay_child(
                menu.render(self.posts, appearance),
                menu.positioning(self.posts),
            );
        }
        if let Some(menu) = &self.selection_menu {
            stack.add_positioned_overlay_child(
                menu.render(self.posts, appearance),
                menu.positioning(self.posts),
            );
        }
        if let Some(Picking::Reaction(post, anchor, up)) = &self.picking {
            let mut picker = warpui::elements::Dismiss::new(ChildView::new(&self.picker).finish())
                .on_dismiss(|ctx, _| {
                    ctx.dispatch_typed_action(ChannelAction::Post(PostAction::ClosePicker))
                });
            if let Some(button) = self.posts.picker_button_position(post, *anchor) {
                picker = picker.with_anchor_position(button);
            }
            let picker = picker.finish();
            stack.add_positioned_overlay_child(
                picker,
                self.posts.picker_positioning(post, *anchor, *up),
            );
        }
        let timeline =
            warpui::elements::SavePosition::new(stack.finish(), &self.posts.root_position())
                .finish();
        let column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::Start)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(header)
            .with_child(Shrinkable::new(1., timeline).finish())
            .with_child(self.render_typing(&style, app))
            .with_child(
                Container::new(ChildView::new(&self.composer).finish())
                    .with_horizontal_padding(SIDE_PADDING)
                    .with_padding_bottom(14.)
                    .finish(),
            )
            .finish();
        // Keys and text the chat itself has the keyboard for, with no menu open, go on to the
        // composer (ReportedIssues.md COMP-002); a field of the chat that has the keyboard (the
        // composer, an edit, a name) takes its own.
        let quiet = self.menu.is_some()
            || self.selection_menu.is_some()
            || self.picking.is_some()
            || self.topic_menu.is_some();
        let takes = {
            let me = self.handle.clone();
            move |app: &AppContext| !quiet && me.upgrade(app).is_some_and(|me| me.is_focused(app))
        };
        let takes_text = takes.clone();
        // the picker for a message opens over the chat and its composer
        let column = match self.render_message_picker(app) {
            Some((picker, positioning)) => {
                let mut stack = Stack::new();
                stack.add_child(column);
                stack.add_positioned_overlay_child(picker, positioning);
                stack.finish()
            }
            None => column,
        };
        let handled = EventHandler::new(column)
            .on_left_mouse_down(|ctx, _, _| {
                ctx.dispatch_typed_action(ChannelAction::Focus);
                DispatchEventResult::PropagateToParent
            })
            .on_keydown(move |ctx, app, keystroke| {
                let formatting = crate::composer_view::is_formatting_key(app, keystroke);
                if !(goes_to_composer(keystroke) || formatting) || !takes(app) {
                    return DispatchEventResult::PropagateToParent;
                }
                ctx.dispatch_typed_action(ChannelAction::KeyToComposer(keystroke.clone()));
                DispatchEventResult::StopPropagation
            })
            .on_typed_characters(move |ctx, app, text| {
                if !takes_text(app) {
                    return DispatchEventResult::PropagateToParent;
                }
                ctx.dispatch_typed_action(ChannelAction::TextToComposer(text.to_owned()));
                DispatchEventResult::StopPropagation
            })
            .finish();
        // Files dropped on the chat are attached to its composer.
        ml_workspace::DropTarget::new(handled, |paths, ctx| {
            ctx.dispatch_typed_action(ChannelAction::DropFiles(paths))
        })
        .finish()
    }
}

impl TypedActionView for ChannelView {
    type Action = ChannelAction;

    fn handle_action(&mut self, action: &ChannelAction, ctx: &mut ViewContext<Self>) {
        let Some(key) = self.key.clone() else {
            return;
        };
        let channel = match &key {
            ChatKey::Channel(channel) => Some(channel.clone()),
            ChatKey::Thread(_) | ChatKey::File(_) => None,
        };
        match action {
            ChannelAction::Click(Target::Url(url)) => ctx.open_url(url),
            ChannelAction::Click(Target::Channel(name)) => {
                if let Some(id) = self.lookup.channel_id(name) {
                    ctx.emit(ChannelEvent::OpenChannel(id.clone()));
                }
            }
            // Profiles, DMs and search come with later steps.
            ChannelAction::Click(Target::Mention(_) | Target::Hashtag(_)) => {}
            ChannelAction::Load(kind) => {
                let Some(channel) = channel else { return };
                let command = match kind {
                    HoleKind::Older => Command::LoadOlder(channel),
                    HoleKind::Newer => Command::LoadNewer(channel),
                    HoleKind::Gap | HoleKind::Replies => return,
                };
                Session::as_ref(ctx).send(command);
            }
            ChannelAction::LoadGap(post) => {
                let Some(channel) = channel else { return };
                Session::as_ref(ctx).send(Command::LoadAround {
                    channel,
                    post: post.clone(),
                });
            }
            ChannelAction::Map(action) => self.on_map_action(action, ctx),
            ChannelAction::Topic(action) => self.on_topic_action(action, ctx),
            ChannelAction::JumpToDay => self.jump_to_day(ctx),
            ChannelAction::JumpToSegment => self.jump_to_segment(ctx),
            ChannelAction::SaveEdit => self.save_edit_now(ctx),
            ChannelAction::CancelEdit => self.stop_edit(ctx),
            ChannelAction::EditFormatting(action) => self.on_edit_formatting(*action, ctx),
            ChannelAction::EditEmoji => self.open_message_picker(true, ctx),
            ChannelAction::TextSelected { post, ranges } => {
                if ranges.is_empty() {
                    // the area cleared itself; clearing it again would end the drag its press
                    // has started
                    self.selections.deselect(post);
                } else {
                    self.selections.select(post, Picked::Part(ranges.clone()));
                }
                ctx.notify();
            }
            ChannelAction::TextPressed(post) => {
                self.selections.begin(post);
                self.clear_selected_messages();
                self.focus_timeline = true;
                ctx.focus_self();
                ctx.notify();
            }
            ChannelAction::SelectMessages { keys, held } => {
                let newest = self.newest_key(ctx);
                if let Some(chat) = self.key.clone().and_then(|key| self.chats.get_mut(&key)) {
                    match (held.one, held.range) {
                        (true, false) => chat.selection.toggle(keys),
                        (false, true) => chat.selection.select_range(keys, newest.as_ref()),
                        (true, true) => chat.selection.add_range(keys, newest.as_ref()),
                        (false, false) => {}
                    }
                }
                // selected text and selected messages don't go together
                self.selections.clear();
                self.focus_timeline = true;
                ctx.focus_self();
                ctx.notify();
            }
            ChannelAction::Copy => self.copy(ctx),
            ChannelAction::Save => self.save(ctx),
            ChannelAction::MessageButton(button) => self.press_message_button(*button, ctx),
            ChannelAction::Composer(action) => {
                let action = action.clone();
                self.composer
                    .update(ctx, |composer, ctx| composer.press(action, ctx));
            }
            ChannelAction::JumpToNewest => {
                self.jump_to_bottom(ctx);
                // Opened at the first unread post: the newest page may not be loaded yet.
                if let Some(channel) = channel {
                    Session::as_ref(ctx).send(Command::LoadNewer(channel));
                }
                ctx.notify();
            }
            // `Esc` takes a message's text selection away first, then closes the post menu.
            ChannelAction::MarkRead if self.selections.post().is_some() => {
                self.selections.clear();
                ctx.notify();
            }
            ChannelAction::MarkRead
                if self.menu.is_some()
                    || self.selection_menu.is_some()
                    || self.picking.is_some()
                    || self.topic_menu.is_some() =>
            {
                self.menu = None;
                self.selection_menu = None;
                self.topic_menu = None;
                self.close_picker(false, ctx);
                ctx.notify();
            }
            // then `Esc` only takes the selected messages away
            ChannelAction::MarkRead
                if self.chat().is_some_and(|chat| !chat.selection.is_empty()) =>
            {
                self.clear_selected_messages();
                ctx.notify();
            }
            // The right panel closes; a channel is marked read.
            ChannelAction::MarkRead if self.mode == ChatMode::Panel => {
                ctx.emit(ChannelEvent::Close)
            }
            ChannelAction::MarkRead => {
                if let Some(channel) = channel {
                    Session::as_ref(ctx).send(Command::MarkRead(channel));
                }
            }
            ChannelAction::Close => ctx.emit(ChannelEvent::Close),
            ChannelAction::ClosePane => ctx.emit(ChannelEvent::ClosePane),
            ChannelAction::OpenFile { post, file } => self.open_file(post, file, ctx),
            ChannelAction::DropFiles(paths) => {
                let paths = paths.iter().map(PathBuf::from).collect();
                self.composer
                    .update(ctx, |composer, ctx| composer.add_paths(paths, ctx));
                ctx.focus(&self.composer);
            }
            ChannelAction::Embed(action) => self.on_embed_action(action.clone(), ctx),
            ChannelAction::CancelFile(file) => {
                Session::as_ref(ctx).send(Command::CancelFile(file.clone()));
                self.files.opening.remove(file);
                self.files.transfers.remove(file);
                self.refresh_soon(ctx);
            }
            // the buttons are in the right panel's thread header
            ChannelAction::OpenInTab if self.mode != ChatMode::Panel => {}
            ChannelAction::OpenBeside if self.mode != ChatMode::Panel => {}
            ChannelAction::OpenInTab => {
                if let Some(root) = self.root().cloned() {
                    ctx.emit(ChannelEvent::OpenInTab(root));
                }
            }
            ChannelAction::OpenBeside => {
                if let Some(root) = self.root().cloned() {
                    ctx.emit(ChannelEvent::OpenBeside(root));
                }
            }
            ChannelAction::ToggleFollow => {
                if let (Some(root), Some(following)) = (self.root().cloned(), self.following) {
                    Session::as_ref(ctx).send(Command::FollowThread {
                        root,
                        follow: !following,
                    });
                }
            }
            ChannelAction::ClearFilter => ctx.emit(ChannelEvent::ClearFilter),
            // a plain click in the chat takes the selected messages away
            ChannelAction::Focus => {
                if self.clear_selected_messages() {
                    ctx.notify();
                }
                self.focus_timeline = true;
                ctx.focus_self();
            }
            ChannelAction::TextToComposer(text) => {
                // typing goes on in the composer: a message's selection has had its turn
                self.selections.clear();
                self.composer
                    .update(ctx, |composer, ctx| composer.take_text(text, ctx));
            }
            ChannelAction::KeyToComposer(keystroke) => {
                self.selections.clear();
                // the composer's field with the keyboard, then the key as if pressed there:
                // its shortcuts (paste, select all, cut, the editing keys) take it
                let editor = self.composer.as_ref(ctx).editor().clone();
                ctx.focus(&editor);
                let window = ctx.window_id();
                let chain = ctx.view_ancestors(window, editor.id());
                if let Err(error) = ctx.dispatch_keystroke(window, &chain, keystroke, false) {
                    log::warn!("passing {keystroke:?} to the composer: {error:#}");
                }
            }
            ChannelAction::Retry(pending) => {
                Session::as_ref(ctx).send(Command::RetryPost(pending.clone()))
            }
            ChannelAction::Discard(pending) => {
                Session::as_ref(ctx).send(Command::DiscardPost(pending.clone()))
            }
            ChannelAction::Segment { forward } => self.step_segment(*forward, ctx),
            ChannelAction::PageUp | ChannelAction::PageDown => {
                if let Some(chat) = self.chat() {
                    chat.list.scroll_page(*action == ChannelAction::PageUp);
                }
                ctx.notify();
            }
            ChannelAction::Post(action) => self.post_action(action, ctx),
        }
    }
}

impl ChannelView {
    fn post_action(&mut self, action: &PostAction, ctx: &mut ViewContext<Self>) {
        let session = Session::as_ref(ctx);
        let Some(store) = session.store().cloned() else {
            return;
        };
        let server = session
            .active()
            .map(|active| active.server.as_str().to_owned())
            .unwrap_or_default();
        match action {
            PostAction::OpenMenu { post, at, up } => {
                let Ok(store) = store.read() else { return };
                let Some(known) = store.posts.get(post) else {
                    return;
                };
                // A right-click acts on what is marked, as in a file manager (ReportedIssues.md
                // CHAT-004): on one of several selected messages it opens their menu; on a
                // message that isn't selected the selection goes.
                let row = [(known.create_at, post.clone())];
                let (selected, alone) = self.chat().map_or((false, false), |chat| {
                    (chat.selection.has_row(&row), chat.selection.is_just(&row))
                });
                if let Some(at) = at {
                    if selected && !alone {
                        drop(store);
                        self.open_selection_menu(*at, *up, ctx);
                        return;
                    }
                    if !selected {
                        self.clear_selected_messages();
                    }
                }
                let mut actions = store.post_actions(post, now_ms());
                // In a thread the composer replies.
                actions.reply &= self.root().is_none();
                let topic = self.post_topic_item(&store, post, ctx);
                // the save key saves this message when it has the selected text or is the one
                // selected message
                let saved_by_key = alone || self.selections.is_selected(post);
                let save_keys = saved_by_key
                    .then(|| ml_workspace::keybindings::label(ctx, SAVE))
                    .flatten();
                let menu = PostMenu::new(known, *at, *up, actions, thread_replies(&store, known))
                    .with_topic(topic)
                    .with_save_keys(save_keys);
                self.menu = menu.any().then_some(menu);
                self.selection_menu = None;
                self.topic_menu = None;
                ctx.notify();
            }
            PostAction::OpenSelectionMenu { at, up } => self.open_selection_menu(*at, *up, ctx),
            PostAction::ChooseSelected(item) => {
                self.selection_menu = None;
                ctx.notify();
                match item {
                    SelectionMenuItem::Copy => self.copy_selected(CopyFormat::TextWithHtml, ctx),
                    SelectionMenuItem::CopyHtml => self.copy_selected(CopyFormat::Html, ctx),
                    SelectionMenuItem::CopyMarkdown => {
                        self.copy_selected(CopyFormat::Markdown, ctx)
                    }
                    SelectionMenuItem::SaveAs => {
                        if let Some(transcript) = self.selected_transcript(ctx) {
                            self.save_transcript(transcript, ctx);
                        }
                        true
                    }
                };
            }
            PostAction::CloseMenu => {
                self.menu = None;
                self.selection_menu = None;
                ctx.notify();
            }
            PostAction::OpenPicker { post, anchor, up } => {
                self.menu = None;
                self.picking = Some(Picking::Reaction(post.clone(), *anchor, *up));
                self.picker.update(ctx, |picker, ctx| picker.open(ctx));
                ctx.focus(&self.picker);
                ctx.notify();
            }
            PostAction::ClosePicker => self.close_picker(false, ctx),
            PostAction::Reply { post } => self.reply(post, ctx),
            PostAction::EditHistory { post } => {
                ctx.emit(ChannelEvent::ShowEditHistory(post.clone()))
            }
            PostAction::ToggleReaction { post, emoji } => {
                let Ok(store) = store.read() else { return };
                let actions = store.post_actions(post, now_ms());
                let mine = store
                    .posts
                    .get(post)
                    .and_then(|post| post.metadata.as_ref())
                    .is_some_and(|metadata| {
                        metadata
                            .reactions
                            .iter()
                            .any(|r| r.user_id == store.me && r.emoji_name == *emoji)
                    });
                drop(store);
                if mine && actions.unreact {
                    Session::as_ref(ctx).send(Command::React {
                        post: post.clone(),
                        emoji: emoji.clone(),
                        add: false,
                    });
                } else if !mine && actions.react {
                    self.add_reaction(post, emoji, ctx);
                }
            }
            PostAction::Choose(item) => {
                let Some(menu) = self.menu.take() else { return };
                ctx.notify();
                let post = menu.post.clone();
                let actions = menu.actions;
                let command = match item {
                    PostMenuItem::Follow => Some(Command::FollowThread {
                        root: post,
                        follow: !actions.following,
                    }),
                    PostMenuItem::MarkUnread => Some(Command::MarkUnread {
                        post,
                        in_thread: false,
                    }),
                    PostMenuItem::Save => Some(Command::SavePost {
                        post,
                        saved: !actions.saved,
                    }),
                    PostMenuItem::Pin => Some(Command::PinPost {
                        post,
                        pinned: !actions.pinned,
                    }),
                    PostMenuItem::SelectAll => {
                        self.selections.select(&post, Picked::Whole);
                        ctx.focus_self();
                        None
                    }
                    PostMenuItem::CopyLink => {
                        let link = {
                            let Ok(store) = store.read() else { return };
                            let team = store
                                .posts
                                .get(&post)
                                .and_then(|known| channel_team(&store, &known.channel_id));
                            crate::channel_info::post_link(&store, &post, team.as_ref(), &server)
                        };
                        if let Some(link) = link {
                            ctx.clipboard()
                                .write(warpui::clipboard::ClipboardContent::plain_text(link));
                        }
                        None
                    }
                    // the selected part, or all of it
                    PostMenuItem::CopyText => {
                        self.copy_message(&post, CopyFormat::Text, ctx);
                        None
                    }
                    PostMenuItem::CopyHtml => {
                        self.copy_message(&post, CopyFormat::Html, ctx);
                        None
                    }
                    PostMenuItem::CopyMarkdown => {
                        self.copy_message(&post, CopyFormat::Markdown, ctx);
                        None
                    }
                    PostMenuItem::SaveAs => {
                        self.save_message(&post, ctx);
                        None
                    }
                    PostMenuItem::Edit => {
                        self.start_edit(&post, ctx);
                        None
                    }
                    PostMenuItem::Reply => {
                        self.reply(&post, ctx);
                        None
                    }
                    PostMenuItem::React => {
                        // Where the menu was.
                        let anchor = PickerAnchor::Menu { at: menu.at };
                        self.picking = Some(Picking::Reaction(post, anchor, menu.up));
                        self.picker.update(ctx, |picker, ctx| picker.open(ctx));
                        ctx.focus(&self.picker);
                        None
                    }
                    PostMenuItem::StartTopic | PostMenuItem::MergeTopic => {
                        self.on_post_topic(*item, post, ctx);
                        None
                    }
                    PostMenuItem::Delete => {
                        // Only a root takes replies with it (`menu.replies` is the thread's).
                        let root = store
                            .read()
                            .ok()
                            .and_then(|store| store.posts.get(&post).map(|known| known.is_root()))
                            .unwrap_or(false);
                        ctx.emit(ChannelEvent::ConfirmDelete {
                            post,
                            replies: if root { menu.replies } else { 0 },
                        });
                        None
                    }
                };
                if let Some(command) = command {
                    Session::as_ref(ctx).send(command);
                }
            }
        }
    }
}

impl ChannelView {
    /// Reply on a post: its thread opens in the right panel; in a thread, the composer takes
    /// the keyboard.
    fn reply(&mut self, post: &PostId, ctx: &mut ViewContext<Self>) {
        if self.root().is_some() {
            self.menu = None;
            ctx.focus(&self.composer);
            ctx.notify();
            return;
        }
        let root = Session::as_ref(ctx).store().and_then(|store| {
            let store = store.read().ok()?;
            let known = store.posts.get(post)?;
            Some(if known.is_root() {
                known.id.clone()
            } else {
                known.root_id.clone()
            })
        });
        if let Some(root) = root {
            // The click that got here (a reply count) kept the keyboard for the timeline; the
            // thread takes it instead, and coming back lands in the composer.
            self.focus_timeline = false;
            ctx.emit(ChannelEvent::OpenThread(root));
        }
    }

    /// Adds my reaction (`addReaction`): nothing if it is there already, the limit dialog if
    /// the post has as many distinct emoji as the server allows.
    fn add_reaction(&mut self, post: &PostId, emoji: &str, ctx: &mut ViewContext<Self>) {
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let Ok(store) = store.read() else { return };
        if !store.post_actions(post, now_ms()).react {
            return;
        }
        let mine = store
            .posts
            .get(post)
            .and_then(|post| post.metadata.as_ref())
            .is_some_and(|metadata| {
                metadata
                    .reactions
                    .iter()
                    .any(|r| r.user_id == store.me && r.emoji_name == emoji)
            });
        let allowed = store.reaction_allowed(post, emoji);
        drop(store);
        if mine {
            return;
        }
        if !allowed {
            ctx.emit(ChannelEvent::ReactionLimit);
            return;
        }
        Session::as_ref(ctx).send(Command::React {
            post: post.clone(),
            emoji: emoji.to_owned(),
            add: true,
        });
    }

    /// What the copy items take of a message (ReportedIssues.md CHAT-002): the selected part
    /// of its document when it has selected text, else all of it, with the Markdown it was
    /// typed as.
    fn copied(&self, post: &PostId, ctx: &AppContext) -> Option<Copied> {
        let session = Session::as_ref(ctx);
        let server = session.active().map(|active| active.server.as_str());
        let store = session.store()?.read().ok()?;
        let known = store.posts.get(post)?;
        let doc = post_doc(&self.shared, known);
        let team = channel_team(&store, &known.channel_id);
        let team_url = crate::channel_info::team_url(
            &store,
            &known.channel_id,
            team.as_ref(),
            server.unwrap_or_default(),
        );
        Some(match self.selections.picked(post) {
            Some(Picked::Part(ranges)) => Copied {
                doc: doc.slice(&ranges),
                typed: None,
                team_url,
            },
            Some(Picked::Whole) | None => Copied {
                doc: (*doc).clone(),
                typed: (!known.is_deleted())
                    .then(|| mm_render::typed_source(known).map(str::to_owned))
                    .flatten(),
                team_url,
            },
        })
    }

    /// "Save as…" on a message: it, or its selected text, goes to a file under its author
    /// and time.
    fn save_message(&self, post: &PostId, ctx: &mut ViewContext<Self>) {
        let Some(copied) = self.copied(post, ctx) else {
            return;
        };
        let whole = !matches!(self.selections.picked(post), Some(Picked::Part(_)));
        let saved = {
            let Some(store) = Session::as_ref(ctx).store().cloned() else {
                return;
            };
            let Ok(store) = store.read() else { return };
            let Some(known) = store.posts.get(post) else {
                return;
            };
            Transcript {
                chat: store.channel_name(&known.channel_id).unwrap_or_default(),
                pieces: vec![Piece::Message(Box::new(entry(
                    &store,
                    &Clock::of(&store),
                    known,
                    copied,
                    whole,
                )))],
            }
        };
        self.save_transcript(saved, ctx);
    }

    /// The shown chat's selected messages, oldest first (ReportedIssues.md CHAT-004): every
    /// loaded one of the chat, in the rows or not, and a mark where selected messages aren't
    /// loaded.
    fn selected_transcript(&self, ctx: &AppContext) -> Option<Transcript> {
        let selection = &self.chat()?.selection;
        if selection.is_empty() {
            return None;
        }
        let session = Session::as_ref(ctx);
        let server = session.active().map(|active| active.server.as_str());
        let store = session.store()?.read().ok()?;
        // the chat's messages by their places in the timeline, `None` where some aren't loaded
        let places = |timeline: &mm_store::Timeline| -> Vec<Option<Key>> {
            timeline
                .entries(&Span::all())
                .filter_map(|entry| match entry {
                    mm_store::Entry::Post(id) => timeline.key_of(id).map(Some),
                    mm_store::Entry::Hole(_) => Some(None),
                })
                .collect()
        };
        let (channel, places) = match self.key.as_ref()? {
            ChatKey::Channel(channel) => (channel.clone(), places(store.timelines.get(channel)?)),
            ChatKey::Thread(root) => {
                let root = store.posts.get(root)?;
                let mut all = vec![Some((root.create_at, root.id.clone()))];
                all.extend(store.threads.get(&root.id).map(places).unwrap_or_default());
                (root.channel_id.clone(), all)
            }
            ChatKey::File(_) => return None,
        };
        let team = channel_team(&store, &channel);
        let team_url = crate::channel_info::team_url(
            &store,
            &channel,
            team.as_ref(),
            server.unwrap_or_default(),
        );
        let clock = Clock::of(&store);
        let context = self.shared.lookup.context();
        let mut pieces = Vec::new();
        for (index, place) in places.iter().enumerate() {
            match place {
                Some(key) => {
                    let Some(post) = store.posts.get(&key.1).filter(|post| !post.is_deleted())
                    else {
                        continue;
                    };
                    if selection.contains(key) {
                        // rendered here, not through the rows' cache: the chat may be long
                        let copied = Copied {
                            doc: mm_render::render_post(post, &context),
                            typed: mm_render::typed_source(post).map(str::to_owned),
                            team_url: team_url.clone(),
                        };
                        pieces.push(Piece::Message(Box::new(entry(
                            &store, &clock, post, copied, true,
                        ))));
                    }
                }
                None => {
                    let above = places[..index].iter().rev().find_map(Option::as_ref);
                    let below = places[index + 1..].iter().find_map(Option::as_ref);
                    if selection.covers_gap(above, below) {
                        pieces.push(Piece::Omitted);
                    }
                }
            }
        }
        (!pieces.is_empty()).then(|| Transcript {
            chat: store.channel_name(&channel).unwrap_or_default(),
            pieces,
        })
    }

    /// Puts the selected messages on the clipboard. Returns whether there were any.
    fn copy_selected(&self, format: CopyFormat, ctx: &mut ViewContext<Self>) -> bool {
        let Some(transcript) = self.selected_transcript(ctx) else {
            return false;
        };
        let contents = transcript.clipboard(format, CopySettings::read(ctx));
        ctx.clipboard().write(contents);
        true
    }

    /// The selected messages' menu opens at a point of the chat's area, with the copy and
    /// save keys beside its items.
    fn open_selection_menu(&mut self, at: Vector2F, up: bool, ctx: &mut ViewContext<Self>) {
        self.selection_menu = Some(SelectionMenu::new(
            at,
            up,
            ml_workspace::keybindings::label(ctx, COPY),
            ml_workspace::keybindings::label(ctx, SAVE),
        ));
        self.menu = None;
        self.topic_menu = None;
        ctx.notify();
    }

    /// Asks where to save messages and writes them there in the format the file's extension
    /// names (the type picked in the save dialog, or the extension typed). The dialog opens in
    /// the download folder when one is set.
    fn save_transcript(&self, saved: Transcript, ctx: &mut ViewContext<Self>) {
        let mut config = warpui::platform::file_picker::SaveFilePickerConfiguration::new()
            .with_default_filename(saved.file_name())
            .with_file_types(SaveFormat::file_types());
        if let Some(folder) = ml_file_views::download::download_folder(ctx) {
            config = config.with_default_directory(folder);
        }
        ctx.open_save_file_picker(
            move |target, _, ctx| {
                let Some(target) = target else {
                    return;
                };
                let format = SaveFormat::of(std::path::Path::new(&target));
                let contents = saved.contents(format, CopySettings::read(ctx));
                if let Err(error) = std::fs::write(&target, contents) {
                    ctx.emit(ChannelEvent::SaveFailed(format!(
                        "Couldn't save to {target}: {error}"
                    )));
                }
            },
            config,
        );
    }

    /// Puts a message, or its selected text, on the clipboard. Returns whether it did.
    fn copy_message(&self, post: &PostId, format: CopyFormat, ctx: &mut ViewContext<Self>) -> bool {
        let Some(copied) = self.copied(post, ctx) else {
            return false;
        };
        let contents = copied.clipboard(format, CopySettings::read(ctx));
        ctx.clipboard().write(contents);
        true
    }

    /// Ctrl/Cmd+C with the chat having the keyboard: the selected messages, or the selected
    /// text of a message, as shown, with the HTML beside the text; without either the key goes
    /// on to the composer, as the keys the chat doesn't use.
    fn copy(&mut self, ctx: &mut ViewContext<Self>) {
        let copied = self.copy_selected(CopyFormat::TextWithHtml, ctx)
            || self
                .selections
                .post()
                .is_some_and(|post| self.copy_message(&post, CopyFormat::TextWithHtml, ctx));
        if !copied && let Ok(keystroke) = Keystroke::parse("cmdorctrl-c") {
            self.handle_action(&ChannelAction::KeyToComposer(keystroke), ctx);
        }
    }

    /// The message a shortcut of a message's button acts on, as its row among the shown rows,
    /// with whether its menu opens upwards (it is in the chat's lower half): the one selected
    /// message, or without a selection the message under the pointer (user decision). None
    /// with several selected, and none that isn't on screen or is being edited.
    fn button_target(&self, ctx: &ViewContext<Self>) -> Option<(usize, bool)> {
        let chat = self.chat()?;
        let on_screen = chat.viewport.first..=chat.viewport.last;
        let editing = self.editing.as_ref().map(|editing| &editing.post);
        let selecting = !chat.selection.is_empty();
        let hover = self.shared.hover.borrow();
        let index = self
            .shared
            .rows
            .iter()
            .enumerate()
            .position(|(index, row)| {
                let RowData::Post(data) = row else {
                    return false;
                };
                let id = &data.post.id;
                if !on_screen.contains(&index) || editing == Some(id) {
                    return false;
                }
                if selecting {
                    chat.selection.is_just(&[(data.post.create_at, id.clone())])
                } else {
                    hover.get(id).is_some_and(|state| {
                        state
                            .lock()
                            .is_ok_and(|state| state.is_mouse_over_element())
                    })
                }
            })?;
        // where the message is: its row when it is the selected one, else its shown toolbar
        let place = if selecting {
            self.posts.selected_position()
        } else {
            self.posts.more_position()
        };
        let up = match (
            ctx.element_position_by_id(place),
            ctx.element_position_by_id(self.posts.root_position()),
        ) {
            (Some(place), Some(root)) => place.center().y() > root.center().y(),
            _ => false,
        };
        Some((index, up))
    }

    /// A shortcut of a message's button (ReportedIssues.md UI-002, CHAT-004): as a click on
    /// the button, where the message shows it.
    fn press_message_button(&mut self, button: MessageButton, ctx: &mut ViewContext<Self>) {
        let Some((index, up)) = self.button_target(ctx) else {
            return;
        };
        let Some(RowData::Post(data)) = self.shared.rows.get(index) else {
            return;
        };
        if !data.actions.any() {
            return;
        }
        let post = data.post.id.clone();
        let action = match button {
            MessageButton::React if data.actions.emoji_picker => PostAction::OpenPicker {
                post,
                anchor: PickerAnchor::Toolbar,
                up,
            },
            MessageButton::Reply if data.actions.reply && self.root().is_none() => {
                PostAction::Reply { post }
            }
            MessageButton::More => PostAction::OpenMenu { post, at: None, up },
            MessageButton::Quick(place) => match data.quick_reactions.get(place) {
                Some(emoji) => PostAction::ToggleReaction {
                    post,
                    emoji: emoji.clone(),
                },
                None => return,
            },
            MessageButton::React | MessageButton::Reply => return,
        };
        self.post_action(&action, ctx);
    }

    /// Ctrl/Cmd+S: the selected messages, or the selected text of a message, to a file, as
    /// "Save as…"; without either the key goes on to the composer.
    fn save(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(transcript) = self.selected_transcript(ctx) {
            self.save_transcript(transcript, ctx);
        } else if let Some(post) = self.selections.post() {
            self.save_message(&post, ctx);
        } else if let Ok(keystroke) = Keystroke::parse("cmdorctrl-s") {
            self.handle_action(&ChannelAction::KeyToComposer(keystroke), ctx);
        }
    }

    /// The custom time dialog's answer: the composer's message is scheduled for `at`, weekly
    /// in the zone `weekly_in`.
    pub fn schedule_message(
        &mut self,
        at: i64,
        weekly_in: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.composer
            .update(ctx, |composer, ctx| composer.schedule(at, weekly_in, ctx));
    }

    /// Closes the emoji picker; `refocus`: the keyboard goes back to the edit or the composer
    /// (after a pick or Esc; a click elsewhere puts it where the click was).
    fn close_picker(&mut self, refocus: bool, ctx: &mut ViewContext<Self>) {
        let Some(picking) = self.picking.take() else {
            return;
        };
        if refocus {
            let to_edit = match picking {
                Picking::Reaction(..) => self.editing.is_some(),
                Picking::Composer => false,
                Picking::Edit(_) => true,
            };
            if to_edit && self.editing.is_some() {
                ctx.focus(&self.edit_editor);
            } else {
                ctx.focus(&self.composer);
            }
        }
        ctx.notify();
    }

    /// Opens the emoji picker for the composer's message or the edited one (ReportedIssues.md
    /// COMP-003); `edit`: for the edit, which opens it below its button in the chat's upper half.
    fn open_message_picker(&mut self, edit: bool, ctx: &mut ViewContext<Self>) {
        let picking = if edit {
            let Some(editing) = &self.editing else {
                return;
            };
            let window = ctx.window_id();
            let at = |id: &str| ctx.element_position_by_id_at_last_frame(window, id);
            let up = match (at(&self.posts.root_position()), at(&editing.emoji.position)) {
                (Some(root), Some(button)) => button.center().y() > root.center().y(),
                _ => true,
            };
            Picking::Edit(up)
        } else {
            Picking::Composer
        };
        self.menu = None;
        self.topic_menu = None;
        self.picking = Some(picking);
        self.picker.update(ctx, |picker, ctx| picker.open(ctx));
        ctx.focus(&self.picker);
        ctx.notify();
    }

    /// The picker opened for a message, at the emoji button it opened from: above it, or below
    /// the edit's in the chat's upper half, right edges aligned.
    fn render_message_picker(
        &self,
        app: &AppContext,
    ) -> Option<(Box<dyn Element>, warpui::elements::OffsetPositioning)> {
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, PositionedElementAnchor, PositionedElementOffsetBounds,
        };
        let (button, up) = match self.picking.as_ref()? {
            Picking::Reaction(..) => return None,
            Picking::Composer => (self.composer.as_ref(app).emoji_position().to_owned(), true),
            Picking::Edit(up) => (self.editing.as_ref()?.emoji.position.clone(), *up),
        };
        let picker = warpui::elements::Dismiss::new(ChildView::new(&self.picker).finish())
            .on_dismiss(|ctx, _| {
                ctx.dispatch_typed_action(ChannelAction::Post(PostAction::ClosePicker))
            })
            .with_anchor_position(button.clone())
            .finish();
        let (anchor, child, offset) = if up {
            (
                PositionedElementAnchor::TopRight,
                ChildAnchor::BottomRight,
                -4.,
            )
        } else {
            (
                PositionedElementAnchor::BottomRight,
                ChildAnchor::TopRight,
                4.,
            )
        };
        Some((
            picker,
            OffsetPositioning::offset_from_save_position_element(
                button,
                pathfinder_geometry::vector::vec2f(0., offset),
                PositionedElementOffsetBounds::WindowByPosition,
                anchor,
                child,
            ),
        ))
    }

    /// `↑` in the empty composer: edits my newest post in the chat, if I still may.
    fn edit_last(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(me) = Session::as_ref(ctx)
            .store()
            .and_then(|store| Some(store.read().ok()?.me.clone()))
        else {
            return;
        };
        let older_part = self
            .chat()
            .and_then(|chat| chat.span.as_ref())
            .is_some_and(|span| span.to.is_some())
            && self.active_filter().is_none();
        let latest = match (&self.key, older_part) {
            (Some(ChatKey::Channel(channel)), true) => {
                Session::as_ref(ctx).store().and_then(|store| {
                    let store = store.read().ok()?;
                    let timeline = store.timelines.get(channel)?;
                    // Newest first.
                    timeline
                        .post_ids()
                        .filter_map(|id| store.posts.get(id))
                        .find(|post| {
                            let pending = store.pending.contains_key(post.id.as_str());
                            post.user_id == me && timeline::interactable(post, pending)
                        })
                        .map(|post| post.id.clone())
                })
            }
            _ => {
                let posts = self.shared.rows.iter().filter_map(|row| match row {
                    RowData::Post(data) => Some((&*data.post, data.pending.is_some())),
                    _ => None,
                });
                timeline::latest_to_edit(posts, &me)
            }
        };
        if let Some(post) = latest {
            self.start_edit(&post, ctx);
        }
    }

    /// Opens the editor in place of a post's message, with the message (in Markdown) and
    /// the cursor at its end, and scrolls to the post if it is off screen.
    fn start_edit(&mut self, post: &PostId, ctx: &mut ViewContext<Self>) {
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let Ok(store) = store.read() else { return };
        if !store.post_actions(post, now_ms()).edit {
            return;
        }
        let Some(original) = store.posts.get(post).map(|known| known.message.clone()) else {
            return;
        };
        let hint = match (
            EnterPrefs::of(&store).send_on_ctrl_enter,
            cfg!(target_os = "macos"),
        ) {
            (false, _) => "Enter to save · Esc to cancel",
            (true, false) => "Ctrl+Enter to save · Esc to cancel",
            (true, true) => "⌘+Enter to save · Esc to cancel",
        };
        drop(store);
        if !self.shows_post(post) && self.bring_into_rows(post, ctx) {
            self.refresh(ctx);
        }
        self.menu = None;
        self.edit_editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(&original, ctx);
            editor.move_to_buffer_end(ctx);
        });
        self.editing = Some(Editing {
            post: post.clone(),
            original,
            hint,
            error: None,
            formatting: FormattingBar::new(
                format!("ml_chat:edit:{}", ctx.view_id()),
                ctx.window_id(),
            ),
            bar: BarInfo::default(),
            emoji: EmojiButton::new(format!("ml_chat:edit:{}:emoji", ctx.view_id())),
            emoji_shown: false,
            emoji_keys: None,
        });
        if let Some(chat) = self.chat() {
            let index = self
                .shared
                .rows
                .iter()
                .position(|row| matches!(row, RowData::Post(data) if data.post.id == *post));
            let visible = chat.viewport.first..=chat.viewport.last;
            if index.is_some_and(|index| !visible.contains(&index)) {
                chat.list
                    .scroll_to(timeline::RowKey::Post(post.clone()), SHOW_POST_OFFSET);
            }
        }
        ctx.focus(&self.edit_editor);
        ctx.notify();
    }

    fn on_edit_event(&mut self, event: &EditorEvent, ctx: &mut ViewContext<Self>) {
        match event {
            EditorEvent::Enter => self.save_edit(EnterKey::Plain, ctx),
            EditorEvent::CtrlEnter | EditorEvent::CmdEnter => {
                self.save_edit(EnterKey::CtrlOrCmd, ctx)
            }
            EditorEvent::Escape => self.stop_edit(ctx),
            EditorEvent::ToggleFormattingBar => {
                self.on_edit_formatting(FormattingAction::ToggleBar, ctx)
            }
            EditorEvent::ShowEmojiPicker if crate::composer_view::emoji_picker_enabled(ctx) => {
                self.open_message_picker(true, ctx)
            }
            EditorEvent::Edited(origin) if origin.is_user() => {
                let Some(editing) = &mut self.editing else {
                    return;
                };
                let text = self.edit_editor.as_ref(ctx).buffer_text(ctx);
                let Some(max) = Session::as_ref(ctx)
                    .store()
                    .and_then(|store| Some(composer::max_post_size(&*store.read().ok()?)))
                else {
                    return;
                };
                let error = composer::length_error(&text, max);
                if error != editing.error {
                    editing.error = error;
                    ctx.notify();
                }
            }
            _ => {}
        }
    }

    /// Enter in the editor: a new line (inside a code block, or per the Enter preference),
    /// or save. Empty text asks to delete the post instead; unchanged text only closes the
    /// editor (as the webapp's `EditPost`).
    fn save_edit(&mut self, key: EnterKey, ctx: &mut ViewContext<Self>) {
        if self.editing.is_none() {
            return;
        }
        let editor = self.edit_editor.as_ref(ctx);
        let text = editor.buffer_text(ctx);
        let caret = editor.start_byte_index_of_first_selection(ctx).as_usize();
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let Ok(store) = store.read() else { return };
        let prefs = EnterPrefs::of(&store);
        drop(store);
        let message = match composer::on_enter(&text, caret, key, prefs) {
            OnEnter::NewLine => {
                self.edit_editor
                    .update(ctx, |editor, ctx| editor.user_insert("\n", ctx));
                return;
            }
            OnEnter::Send(message) => message,
        };
        self.save_edited(message, ctx);
    }

    /// Where the edit's formatting bar is, for its preference: in a thread or a channel.
    fn edit_place(&self) -> Place {
        if self.root().is_some() {
            Place::ThreadEdit
        } else {
            Place::Channel
        }
    }

    fn on_edit_formatting(&mut self, action: FormattingAction, ctx: &mut ViewContext<Self>) {
        match action {
            FormattingAction::Format(mode) => {
                if let Some(editing) = &mut self.editing {
                    editing.formatting.menu_open = false;
                }
                self.edit_editor
                    .update(ctx, |editor, ctx| editor.format_markdown(mode, ctx));
                ctx.focus(&self.edit_editor);
            }
            FormattingAction::ToggleBar => FormattingBar::toggle(self.edit_place(), ctx),
            FormattingAction::OpenMore | FormattingAction::CloseMore => {
                if let Some(editing) = &mut self.editing {
                    editing.formatting.menu_open = action == FormattingAction::OpenMore;
                }
            }
        }
        ctx.notify();
    }

    /// The Save button: the text as it is, whatever Enter would do with it.
    fn save_edit_now(&mut self, ctx: &mut ViewContext<Self>) {
        let text = self.edit_editor.as_ref(ctx).buffer_text(ctx);
        self.save_edited(text, ctx);
    }

    /// Saves the edit's `message`: an empty one asks to delete the post, an unchanged one only
    /// closes the editor, a too long one says so.
    fn save_edited(&mut self, message: String, ctx: &mut ViewContext<Self>) {
        let Some(editing) = self.editing.clone() else {
            return;
        };
        let Some(store) = Session::as_ref(ctx).store().cloned() else {
            return;
        };
        let Ok(store) = store.read() else { return };
        let max = composer::max_post_size(&store);
        let replies = store
            .posts
            .get(&editing.post)
            .map_or(0, |post| thread_replies(&store, post));
        drop(store);
        let message = message.trim_end().to_owned();
        if message.trim().is_empty() {
            ctx.emit(ChannelEvent::ConfirmDelete {
                post: editing.post,
                replies,
            });
            return;
        }
        if message == editing.original.trim_end() {
            self.stop_edit(ctx);
            return;
        }
        if let Some(error) = composer::length_error(&message, max) {
            if let Some(editing) = &mut self.editing {
                editing.error = Some(error);
            }
            ctx.notify();
            return;
        }
        Session::as_ref(ctx).send(Command::EditPost {
            post: editing.post,
            message,
        });
        self.stop_edit(ctx);
    }

    /// Closes the editor; the keyboard goes back to the composer if the editor had it.
    fn stop_edit(&mut self, ctx: &mut ViewContext<Self>) {
        if self.editing.take().is_none() {
            return;
        }
        if matches!(self.picking, Some(Picking::Edit(_))) {
            self.picking = None;
        }
        let focused = self.edit_editor.is_focused(ctx);
        self.edit_editor.update(ctx, |editor, ctx| {
            editor.clear_buffer_and_reset_undo_stack(ctx)
        });
        if focused {
            ctx.focus(&self.composer);
        }
        ctx.notify();
    }
}

/// Replies in a post's thread (of the post itself if it is the root).
fn thread_replies(store: &Store, post: &Post) -> i64 {
    if post.is_root() {
        post.reply_count
    } else {
        store
            .posts
            .get(&post.root_id)
            .map_or(post.reply_count, |root| root.reply_count)
    }
}
