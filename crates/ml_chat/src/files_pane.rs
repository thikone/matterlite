// SPDX-License-Identifier: AGPL-3.0-only
// Layout modelled on warp-terminal `app/src/code/file_tree/` @ 5bb7bcc6a (a tree of folders
// and files under a search field) and on the History tab; the code is new.

//! The tool panel's Files tab (MatterLite.md §10.9): every cached file, grouped by chat, with
//! its state from the download and text pipelines (§8.6). The search field matches names
//! (instantly, in memory) and content (the cache's index of extracted text, with a snippet
//! under each match); chips filter by type, and "Only the active chat" narrows it to the
//! webapp's channel files. The footer says what a content search covered and offers to
//! download the rest. A click opens a file: images in the lightbox, others in a file tab.
//! What groups are open is kept per account.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use diesel::sqlite::SqliteConnection;
use ml_editor::NavigationKey;
use ml_workspace::keybindings::{self, group};
use ml_workspace::search_bar::{BarToggle, QueryShortcuts, shortcut_bindings};
use ml_workspace::tooltips::{button_tooltip, shortcut_tooltip, tooltip_button};
use ml_workspace::{SearchBarEvent, SearchBarOptions, SearchBarView, ToggleGroup, ToggleSpec};
use mm_cache::{ExplorerFile, TextCoverage};
use mm_model::{ChannelId, FileId, FileInfo, PostId, UserId};
use mm_store::StoreDelta;
use mm_sync::Command;
use pathfinder_geometry::vector::Vector2F;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::menu::{MenuItem, render_menu};
use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Dismiss,
    Expanded, Flex, Highlight, HighlightedRange, Hoverable, MainAxisSize, MouseStateHandle,
    OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds,
    Radius, SavePosition, ScrollStateHandle, Scrollable, ScrollableElement as _, Shrinkable, Stack,
    Text, UniformList, UniformListState, Wrap,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::EditableBinding;
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::chats_view::{channel_icon, fade, icon};
use crate::file_cards::{self, FileKind};
use crate::files_explorer::{self, Filter, Line, TypeFilter, snippet_text};
use crate::message::Palette;
use crate::session::{FileEvent, Session, SessionEvent};
use crate::timeline::Clock;

const LINE_HEIGHT: f32 = 26.;
const NAMES_TOGGLE: &str = "names";
const CONTENT_TOGGLE: &str = "content";
const ACTIVE_TOGGLE: &str = "active_chat";
/// The chats whose group is open, as a JSON list (UI state).
const OPEN_KEY: &str = "files_open";
/// Content matches read per query.
const CONTENT_LIMIT: i64 = 500;
/// Changes are gathered this long before the list is read again.
const RELOAD_DELAY: Duration = Duration::from_millis(800);
/// The saved position of the pane: its menu opens at a point of it.
const PANE_POSITION: &str = "ml_chat:files:pane";
const MENU_WIDTH: f32 = 220.;
const MENU_ITEMS: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub enum FilesEvent {
    /// Open a file; for an image, its chat's images (oldest first) for the lightbox.
    Open {
        info: Box<FileInfo>,
        images: Vec<FileInfo>,
    },
    /// Open it with the system's app (double-click, the menu).
    OpenExternally(Box<FileInfo>),
    SaveAs(Box<FileInfo>),
    /// "Go to message".
    ShowPost {
        channel: ChannelId,
        post: PostId,
    },
    OpenChat(ChannelId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum FilesAction {
    /// A button with a shortcut, clicked or by its keys: what it does, while it is shown.
    Press(FilesButton),
    /// A search bar toggle's shortcut, passed on to the bar.
    SearchToggle(BarToggle),
    Toggle(ChannelId),
    Open(usize),
    More(ChannelId),
    SetType(TypeFilter),
    DownloadRemaining,
    SearchServer,
    OpenExternally(usize),
    /// The context menu of a file line, at a point of the pane.
    Menu {
        index: usize,
        at: Vector2F,
    },
    CloseMenu,
    SaveAs(usize),
    GoToMessage(usize),
    OpenChat(usize),
    Forget(usize),
}

/// Where a server search of the query stands.
#[derive(Clone, Debug, PartialEq)]
enum Server {
    Searching,
    Found(HashMap<FileId, FileInfo>),
    Failed(String),
}

pub struct FilesPane {
    search: ViewHandle<SearchBarView>,
    /// The active chat.
    channel: Option<ChannelId>,
    reader: Option<SqliteConnection>,
    files: Vec<ExplorerFile>,
    coverage: TextCoverage,
    bytes_on_disk: i64,
    /// Content matches of the query (snippets by file), while matching content.
    content: Option<HashMap<FileId, String>>,
    types: TypeFilter,
    open: HashSet<ChannelId>,
    open_loaded: bool,
    limits: HashMap<ChannelId, usize>,
    lines: Rc<Vec<Line>>,
    /// The line Enter opens and the arrows move.
    selected: Option<usize>,
    /// Files asked for with "Download & search remaining" (until the next query).
    requested: usize,
    /// Chats whose whole file list is known.
    listed: HashSet<ChannelId>,
    /// Chats whose list was asked for this session.
    listing: HashSet<ChannelId>,
    /// The server search of a query, and where it stands.
    server: Option<(String, Server)>,
    /// The file line whose menu is open, and where.
    menu: Option<(usize, Vector2F)>,
    menu_states: Vec<MouseStateHandle>,
    reload_queued: bool,
    list_state: UniformListState,
    scroll_state: ScrollStateHandle,
    mouse_states: Vec<MouseStateHandle>,
    chip_states: Vec<MouseStateHandle>,
    footer_state: MouseStateHandle,
    server_state: MouseStateHandle,
}

/// The Files page's search bar: names, content and the active chat, with shortcuts.
fn search_options() -> SearchBarOptions {
    let toggle = |id, icon, tooltip, on, shortcut| ToggleSpec {
        id,
        icon,
        tooltip,
        on,
        shortcut: Some(shortcut),
    };
    SearchBarOptions {
        placeholder: "Search files".into(),
        query_options: true,
        query_shortcuts: Some(QueryShortcuts {
            regex: "files_page:regex",
            case_sensitive: "files_page:case_sensitive",
        }),
        toggle_groups: vec![
            ToggleGroup {
                toggles: vec![
                    toggle(
                        NAMES_TOGGLE,
                        Icon::File,
                        "Match file names",
                        true,
                        "files_page:match_names",
                    ),
                    toggle(
                        CONTENT_TOGGLE,
                        Icon::TextBlock,
                        "Match the content of downloaded files",
                        false,
                        "files_page:match_content",
                    ),
                ],
                keep_one_on: true,
            },
            ToggleGroup {
                toggles: vec![toggle(
                    ACTIVE_TOGGLE,
                    Icon::MessageChatSquare,
                    "Only files of the active chat",
                    false,
                    "files_page:active_chat",
                )],
                keep_one_on: false,
            },
        ],
    }
}

/// A button of the Files page with a shortcut (ReportedIssues.md UI-002); the shortcut does what
/// a click does while the button is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesButton {
    Type(TypeFilter),
    DownloadRemaining,
    SearchServer,
}

impl FilesButton {
    fn shortcut(self) -> &'static str {
        match self {
            FilesButton::Type(TypeFilter::All) => "files_page:show_all",
            FilesButton::Type(TypeFilter::Documents) => "files_page:show_documents",
            FilesButton::Type(TypeFilter::Images) => "files_page:show_images",
            FilesButton::Type(TypeFilter::Text) => "files_page:show_code_and_text",
            FilesButton::Type(TypeFilter::Archives) => "files_page:show_archives",
            FilesButton::Type(TypeFilter::Media) => "files_page:show_media",
            FilesButton::DownloadRemaining => "files_page:download_remaining",
            FilesButton::SearchServer => "files_page:search_server",
        }
    }

    /// What a click does.
    fn description(self) -> String {
        match self {
            FilesButton::Type(TypeFilter::All) => "Show files of every type".to_owned(),
            FilesButton::Type(kind) => format!("Show only {}", kind.label().to_lowercase()),
            FilesButton::DownloadRemaining => {
                "Download the files not on this computer yet and search their content".to_owned()
            }
            FilesButton::SearchServer => "Search the server's files for the query".to_owned(),
        }
    }

    fn action(self) -> FilesAction {
        match self {
            FilesButton::Type(kind) => FilesAction::SetType(kind),
            FilesButton::DownloadRemaining => FilesAction::DownloadRemaining,
            FilesButton::SearchServer => FilesAction::SearchServer,
        }
    }
}

/// The Files page's shortcuts, without keys but Regex and Case sensitive (Alt+R, Alt+C).
pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;
    let mut bindings = shortcut_bindings(
        &search_options(),
        "FilesPane",
        group::TOOL_PANEL,
        FilesAction::SearchToggle,
    );
    let buttons = TypeFilter::ALL
        .map(FilesButton::Type)
        .into_iter()
        .chain([FilesButton::DownloadRemaining, FilesButton::SearchServer]);
    bindings.extend(buttons.map(|item| {
        EditableBinding::new(
            item.shortcut(),
            keybindings::described(item.description()),
            FilesAction::Press(item),
        )
        .with_context_predicate(id!("FilesPane"))
        .with_group(group::TOOL_PANEL)
    }));
    app.register_editable_bindings(bindings);
}

impl FilesPane {
    /// The page's buttons with shortcuts shown now.
    pub fn shown_buttons(&self, app: &AppContext) -> Vec<FilesButton> {
        let mut shown: Vec<FilesButton> = TypeFilter::ALL.map(FilesButton::Type).into();
        if self.offers_download(app) {
            shown.push(FilesButton::DownloadRemaining);
        }
        if self.offers_server_search(app) {
            shown.push(FilesButton::SearchServer);
        }
        shown
    }

    /// "Download & search remaining": a content query with files not downloaded yet.
    fn offers_download(&self, app: &AppContext) -> bool {
        let bar = self.search.as_ref(app);
        let content_query = bar.is_toggle_on(CONTENT_TOGGLE) && !bar.query(app).trim().is_empty();
        self.requested == 0 && content_query && files_explorer::has_remaining(&self.coverage)
    }

    /// "Search on server": a query the server hasn't been asked yet.
    fn offers_server_search(&self, app: &AppContext) -> bool {
        let query = self.search.as_ref(app).query(app).trim().to_owned();
        !query.is_empty()
            && self
                .server
                .as_ref()
                .is_none_or(|(asked, _)| *asked != query)
    }

    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let search = ctx.add_typed_action_view(|ctx| SearchBarView::new(search_options(), ctx));
        ctx.subscribe_to_view(&search, |me, _, event, ctx| match event {
            SearchBarEvent::QueryChanged | SearchBarEvent::Cleared => {
                me.requested = 0;
                me.server = None;
                me.rebuild(true, ctx);
            }
            SearchBarEvent::ToggleChanged { .. } => {
                // The scope of the coverage may have changed.
                me.reload(ctx);
            }
            SearchBarEvent::Submit => {
                if let Some(index) = me.selected.or_else(|| me.first_file()) {
                    me.handle_action(&FilesAction::Open(index), ctx);
                }
            }
            SearchBarEvent::Navigate(NavigationKey::Up) => me.step(-1, ctx),
            SearchBarEvent::Navigate(NavigationKey::Down) => me.step(1, ctx),
            _ => {}
        });
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&Session::handle(ctx), |me, _, event, ctx| match event {
            SessionEvent::StateChanged | SessionEvent::CacheClosing => {
                me.reader = None;
                me.files.clear();
                me.open_loaded = false;
                me.reload_soon(ctx);
            }
            SessionEvent::Reloaded
            | SessionEvent::File(
                FileEvent::Ready { .. } | FileEvent::Indexed(_) | FileEvent::Failed { .. },
            ) => me.reload_soon(ctx),
            SessionEvent::Changed(deltas) if deltas.iter().any(affects_files) => {
                me.reload_soon(ctx)
            }
            SessionEvent::File(FileEvent::ChatListed(_)) => me.reload_soon(ctx),
            SessionEvent::File(FileEvent::Found { query, result }) => {
                me.on_found(query, result, ctx)
            }
            _ => {}
        });
        let mut pane = Self {
            search,
            channel: None,
            reader: None,
            files: Vec::new(),
            coverage: TextCoverage::default(),
            bytes_on_disk: 0,
            content: None,
            types: TypeFilter::All,
            open: HashSet::new(),
            open_loaded: false,
            limits: HashMap::new(),
            lines: Rc::default(),
            selected: None,
            requested: 0,
            reload_queued: false,
            list_state: UniformListState::new(),
            scroll_state: ScrollStateHandle::default(),
            mouse_states: Vec::new(),
            chip_states: TypeFilter::ALL
                .iter()
                .map(|_| MouseStateHandle::default())
                .collect(),
            footer_state: MouseStateHandle::default(),
            server_state: MouseStateHandle::default(),
            listed: HashSet::new(),
            listing: HashSet::new(),
            server: None,
            menu: None,
            menu_states: (0..MENU_ITEMS)
                .map(|_| MouseStateHandle::default())
                .collect(),
        };
        pane.reload_soon(ctx);
        pane
    }

    /// The active chat (for "Only the active chat").
    pub fn set_channel(&mut self, channel: Option<ChannelId>, ctx: &mut ViewContext<Self>) {
        if channel != self.channel {
            self.channel = channel;
            if self.active_only(ctx) {
                if let Some(channel) = self.channel.clone() {
                    self.list_chat(&channel, ctx);
                }
                self.reload(ctx);
            }
        }
    }

    /// Asks the server for a chat's whole file list, once a session, unless it is known.
    fn list_chat(&mut self, channel: &ChannelId, ctx: &mut ViewContext<Self>) {
        if !self.listed.contains(channel) && self.listing.insert(channel.clone()) {
            Session::as_ref(ctx).send(Command::ListChatFiles(channel.clone()));
        }
    }

    /// The server's answer to "Search on server": its files join the list (they may not be
    /// in the cache yet) and match the query.
    fn on_found(
        &mut self,
        query: &str,
        result: &Result<Vec<FileInfo>, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some((asked, _)) = &self.server else {
            return;
        };
        if asked != query {
            return;
        }
        let state = match result {
            Ok(found) => Server::Found(
                found
                    .iter()
                    .map(|info| (info.id.clone(), info.clone()))
                    .collect(),
            ),
            Err(error) => Server::Failed(error.clone()),
        };
        self.server = Some((query.to_owned(), state));
        self.merge_server_files();
        self.rebuild(false, ctx);
    }

    /// Files the server found that the cache doesn't list yet.
    fn merge_server_files(&mut self) {
        let Some((_, Server::Found(found))) = &self.server else {
            return;
        };
        let known: HashSet<FileId> = self.files.iter().map(|file| file.info.id.clone()).collect();
        let missing: Vec<ExplorerFile> = found
            .values()
            .filter(|info| !known.contains(&info.id))
            .map(|info| ExplorerFile {
                info: info.clone(),
                dl_state: mm_cache::DlState::Pending,
                text: None,
            })
            .collect();
        if !missing.is_empty() {
            self.files.extend(missing);
            self.files
                .sort_by_key(|file| std::cmp::Reverse(file.info.create_at));
        }
    }

    /// The file of a line.
    fn file_at(&self, index: usize) -> Option<&FileInfo> {
        match self.lines.get(index) {
            Some(Line::File(file)) => Some(&file.info),
            _ => None,
        }
    }

    fn active_only(&self, app: &AppContext) -> bool {
        self.search.as_ref(app).is_toggle_on(ACTIVE_TOGGLE)
    }

    /// The chat the list and the coverage are limited to.
    fn scope(&self, app: &AppContext) -> Option<ChannelId> {
        if self.active_only(app) {
            self.channel.clone()
        } else {
            None
        }
    }

    fn reload_soon(&mut self, ctx: &mut ViewContext<Self>) {
        if self.reload_queued {
            return;
        }
        self.reload_queued = true;
        let _ = ctx.spawn(
            async { warpui::r#async::Timer::after(RELOAD_DELAY).await },
            |me, _, ctx| {
                me.reload_queued = false;
                me.reload(ctx);
            },
        );
    }

    /// Reads the files, the coverage and the space used again, then the lines.
    fn reload(&mut self, ctx: &mut ViewContext<Self>) {
        if self.reader.is_none() {
            let Some(dir) = Session::as_ref(ctx)
                .active()
                .map(|active| active.account_dir().to_owned())
            else {
                self.files.clear();
                self.rebuild(true, ctx);
                return;
            };
            self.reader = mm_cache::open_reader(&dir.join("cache.sqlite"))
                .map_err(|error| log::error!("files pane: {error}"))
                .ok();
        }
        if !self.open_loaded {
            self.open_loaded = true;
            self.open = Session::as_ref(ctx)
                .active()
                .and_then(|active| active.ui_state(OPEN_KEY))
                .and_then(|json| serde_json::from_str::<Vec<ChannelId>>(json).ok())
                .unwrap_or_default()
                .into_iter()
                .collect();
        }
        let scope = self.scope(ctx);
        if let Some(reader) = self.reader.as_mut() {
            match mm_cache::explorer_files(reader) {
                Ok(files) => self.files = files,
                Err(error) => log::error!("files pane: {error}"),
            }
            self.listed = mm_cache::listed_chats(reader).unwrap_or_default();
            self.coverage = mm_cache::text_coverage(reader, scope.as_ref()).unwrap_or_default();
            self.bytes_on_disk = mm_cache::file_counts(reader)
                .map(|counts| {
                    counts
                        .iter()
                        .filter(|(state, _)| *state == mm_cache::DlState::Done)
                        .map(|(_, count)| count.bytes)
                        .sum()
                })
                .unwrap_or(0);
        }
        // The files asked for are in (or the rest can't be had).
        if !files_explorer::has_remaining(&self.coverage) {
            self.requested = 0;
        }
        self.merge_server_files();
        self.rebuild(true, ctx);
    }

    /// The lines again; `search` runs the content query again too.
    fn rebuild(&mut self, search: bool, ctx: &mut ViewContext<Self>) {
        let (query, names_on, content_on, matcher) = {
            let bar = self.search.as_ref(ctx);
            (
                bar.query(ctx).trim().to_owned(),
                bar.is_toggle_on(NAMES_TOGGLE),
                bar.is_toggle_on(CONTENT_TOGGLE),
                bar.matcher(ctx),
            )
        };
        let scope = self.scope(ctx);
        if search {
            self.content = None;
            if content_on
                && !query.is_empty()
                && let Some(reader) = self.reader.as_mut()
            {
                match mm_cache::search_file_texts(reader, &query, scope.as_ref(), CONTENT_LIMIT) {
                    Ok(hits) => {
                        self.content = Some(
                            hits.into_iter()
                                .map(|hit| (hit.file, hit.snippet))
                                .collect(),
                        )
                    }
                    Err(error) => log::error!("files content search: {error}"),
                }
            }
        }
        let names = matcher
            .filter(|_| names_on && !query.is_empty())
            .map(|matcher| move |name: &str| matcher.is_match(name));
        let names_ref = names.as_ref().map(|names| names as &dyn Fn(&str) -> bool);
        let empty = HashMap::new();
        let content = if content_on && !query.is_empty() {
            Some(self.content.as_ref().unwrap_or(&empty))
        } else {
            None
        };
        // Only the active chat with no chat open shows nothing.
        let nowhere = ChannelId::default();
        let chat_filter = if self.active_only(ctx) {
            Some(scope.as_ref().unwrap_or(&nowhere))
        } else {
            None
        };
        let server_hits: Option<HashSet<FileId>> = match &self.server {
            Some((asked, Server::Found(found))) if *asked == query => {
                Some(found.keys().cloned().collect())
            }
            _ => None,
        };
        let filter = Filter {
            names: names_ref,
            content,
            server: server_hits.as_ref(),
            types: self.types,
            chat: chat_filter,
        };
        let session = Session::as_ref(ctx);
        let lines = match session.store().and_then(|store| store.read().ok()) {
            Some(store) => {
                let chat = |id: &ChannelId| {
                    (
                        store.channel_name(id).unwrap_or_else(|| id.to_string()),
                        crate::chats::channel_icon(&store, id),
                    )
                };
                let format = store.name_format();
                let user = |id: &UserId| {
                    store
                        .users
                        .get(id)
                        .map_or_else(|| "someone".to_owned(), |user| format.display(user))
                };
                let clock = Clock::of(&store);
                files_explorer::lines(
                    &self.files,
                    &filter,
                    &files_explorer::Context {
                        me: &store.me,
                        chat: &chat,
                        user: &user,
                        clock: &clock,
                        now_ms: now_ms(),
                        open: &self.open,
                        listed: &self.listed,
                        limits: &self.limits,
                    },
                )
            }
            None => vec![Line::Note("Sign in to see your files.".to_owned())],
        };
        if self.mouse_states.len() < lines.len() {
            self.mouse_states
                .resize_with(lines.len(), MouseStateHandle::default);
        }
        if self.selected.is_some_and(|index| index >= lines.len()) {
            self.selected = None;
        }
        self.lines = Rc::new(lines);
        ctx.notify();
    }

    fn first_file(&self) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| matches!(line, Line::File(_)))
    }

    /// Moves the selection to the next or previous file.
    fn step(&mut self, by: isize, ctx: &mut ViewContext<Self>) {
        let files: Vec<usize> = self
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| matches!(line, Line::File(_)))
            .map(|(index, _)| index)
            .collect();
        if files.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|selected| files.iter().position(|&index| index == selected));
        let next = match at {
            Some(at) => (at as isize + by).clamp(0, files.len() as isize - 1) as usize,
            None if by > 0 => 0,
            None => files.len() - 1,
        };
        self.selected = Some(files[next]);
        self.list_state.scroll_to(files[next]);
        ctx.notify();
    }

    fn save_open(&mut self, ctx: &mut ViewContext<Self>) {
        let mut open: Vec<&ChannelId> = self.open.iter().collect();
        open.sort();
        let json = serde_json::to_string(&open).ok();
        Session::handle(ctx).update(ctx, |session, _| session.set_ui_state(OPEN_KEY, json));
    }

    fn render_chips(
        &self,
        palette: &Palette,
        accent: ColorU,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let mut chips = Wrap::row().with_spacing(4.).with_run_spacing(4.);
        for (index, kind) in TypeFilter::ALL.into_iter().enumerate() {
            let chosen = kind == self.types;
            let palette = palette.clone();
            let item = FilesButton::Type(kind);
            let tip = shortcut_tooltip(app, &item.description(), item.shortcut());
            let state = self.chip_states[index].clone();
            chips.add_child(
                tooltip_button(state, tip, ButtonTooltipPosition::Below, move |over| {
                    let mut chip = Container::new(
                        Text::new_inline(kind.label(), palette.font, palette.size - 3.)
                            .with_color(if chosen { accent } else { palette.text })
                            .finish(),
                    )
                    .with_horizontal_padding(7.)
                    .with_vertical_padding(2.)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.)))
                    .with_border(
                        warpui::elements::Border::all(1.).with_border_color(if chosen {
                            accent
                        } else {
                            palette.border
                        }),
                    );
                    if chosen {
                        chip = chip.with_background_color(fade(accent, 0.12));
                    } else if over {
                        chip = chip.with_background_color(fade(palette.text, 0.06));
                    }
                    chip.finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(FilesAction::Press(item)))
                .finish(),
            );
        }
        Container::new(chips.finish())
            .with_horizontal_padding(12.)
            .with_vertical_padding(6.)
            .finish()
    }

    fn render_list(&self, appearance: &Appearance) -> Box<dyn Element> {
        let lines = self.lines.clone();
        let mouse_states = self.mouse_states.clone();
        let palette = Palette::of(appearance);
        let theme = appearance.theme();
        let accent = theme.accent().into_solid();
        let warning = theme.ui_error_color();
        let chat = theme.chat();
        let selected = self.selected;
        let list = UniformList::new(self.list_state.clone(), lines.len(), move |range, app| {
            // collected: the rows' tooltips need the app, which the list's iterator can't keep
            range
                .map(|index| {
                    render_line(
                        &lines[index],
                        index,
                        selected == Some(index),
                        mouse_states[index].clone(),
                        &palette,
                        accent,
                        warning,
                        &chat,
                        Appearance::as_ref(app),
                    )
                })
                .collect::<Vec<_>>()
                .into_iter()
        });
        let text = theme.main_text_color(theme.background()).into_solid();
        Scrollable::vertical(
            self.scroll_state.clone(),
            list.finish_scrollable(),
            warpui::elements::ScrollbarWidth::Auto,
            fade(text, 0.25).into(),
            fade(text, 0.45).into(),
            warpui::elements::Fill::None,
        )
        .finish()
    }

    /// A file's context menu (§10.9): Open, Open with app, Save as…, Go to message, Open
    /// containing chat, and Remove from local cache when it is on disk.
    fn render_menu(
        &self,
        index: usize,
        appearance: &Appearance,
        save: String,
    ) -> Option<Box<dyn Element>> {
        let Some(Line::File(file)) = self.lines.get(index) else {
            return None;
        };
        let on_disk = self
            .files
            .iter()
            .find(|other| other.info.id == file.info.id)
            .is_some_and(|other| other.dl_state == mm_cache::DlState::Done);
        // "Save as…", or "Save to <folder>" with a download folder (it doesn't ask).
        let mut items: Vec<(std::borrow::Cow<'static, str>, FilesAction)> = vec![
            ("Open".into(), FilesAction::Open(index)),
            ("Open with app".into(), FilesAction::OpenExternally(index)),
            (save.into(), FilesAction::SaveAs(index)),
            ("Go to message".into(), FilesAction::GoToMessage(index)),
            ("Open containing chat".into(), FilesAction::OpenChat(index)),
        ];
        if on_disk {
            items.push(("Remove from local cache".into(), FilesAction::Forget(index)));
        }
        let items = items
            .into_iter()
            .map(|(label, action)| MenuItem::new(label, action).into())
            .collect();
        let menu = render_menu(vec![items], &self.menu_states, MENU_WIDTH, appearance);
        Some(
            Dismiss::new(menu)
                .on_dismiss(|ctx, _| ctx.dispatch_typed_action(FilesAction::CloseMenu))
                .finish(),
        )
    }

    fn render_footer(&self, palette: &Palette, app: &AppContext) -> Box<dyn Element> {
        let bar = self.search.as_ref(app);
        let content_query = bar.is_toggle_on(CONTENT_TOGGLE) && !bar.query(app).trim().is_empty();
        let matches = content_query.then(|| self.content.as_ref().map_or(0, HashMap::len));
        let (first, second) =
            files_explorer::coverage_lines(&self.coverage, matches, self.bytes_on_disk);
        let line = |text: String| {
            Text::new_inline(text, palette.font, palette.size - 3.)
                .with_color(palette.muted)
                .with_clip(ClipConfig::ellipsis())
                .finish()
        };
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(3.)
            .with_child(line(first));
        if !second.is_empty() {
            column.add_child(line(second));
        }
        if self.requested > 0 {
            column.add_child(line(format!(
                "Downloading {} for the search…",
                if self.requested == 1 {
                    "1 file".to_owned()
                } else {
                    format!("{} files", files_explorer::thousands(self.requested as i64))
                }
            )));
        }
        let query = bar.query(app).trim().to_owned();
        match &self.server {
            Some((asked, Server::Searching)) if *asked == query => {
                column.add_child(line("Searching the server…".to_owned()))
            }
            Some((asked, Server::Found(found))) if *asked == query => {
                column.add_child(line(match found.len() {
                    0 => "The server found no files.".to_owned(),
                    1 => "The server found 1 file.".to_owned(),
                    n => format!(
                        "The server found {} files.",
                        files_explorer::thousands(n as i64)
                    ),
                }))
            }
            Some((asked, Server::Failed(error))) if *asked == query => {
                column.add_child(line(format!("The server's search failed: {error}")))
            }
            _ => {}
        }
        let (font, size, link) = (palette.font, palette.size - 3., palette.link);
        let link_to = |state: &MouseStateHandle, label: &'static str, item: FilesButton| {
            let tip = shortcut_tooltip(app, &item.description(), item.shortcut());
            tooltip_button(
                state.clone(),
                tip,
                ButtonTooltipPosition::Above,
                move |_| {
                    Text::new_inline(label, font, size)
                        .with_color(link)
                        .finish()
                },
            )
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(FilesAction::Press(item)))
            .finish()
        };
        let mut links = Flex::row().with_spacing(12.);
        let mut any = false;
        if self.offers_download(app) {
            links.add_child(link_to(
                &self.footer_state,
                "Download & search remaining",
                FilesButton::DownloadRemaining,
            ));
            any = true;
        }
        if self.offers_server_search(app) {
            links.add_child(link_to(
                &self.server_state,
                "Search on server",
                FilesButton::SearchServer,
            ));
            any = true;
        }
        if any {
            column.add_child(links.finish());
        }
        Container::new(column.finish())
            .with_horizontal_padding(12.)
            .with_vertical_padding(6.)
            .with_border(warpui::elements::Border::top(1.).with_border_color(palette.border))
            .finish()
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// Store changes that may add, move or remove files.
fn affects_files(delta: &StoreDelta) -> bool {
    matches!(
        delta,
        StoreDelta::PostsChanged(_) | StoreDelta::PostsRemoved(_) | StoreDelta::ChannelRemoved(_)
    )
}

fn fixed(width: f32, child: Box<dyn Element>) -> Box<dyn Element> {
    ConstrainedBox::new(child).with_width(width).finish()
}

#[allow(clippy::too_many_arguments)]
fn render_line(
    line: &Line,
    index: usize,
    selected: bool,
    mouse_state: MouseStateHandle,
    palette: &Palette,
    accent: ColorU,
    warning: ColorU,
    chat: &ml_themes::ChatColors,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let font = palette.font;
    let size = palette.size - 2.;
    let row_box = |row: Box<dyn Element>, indent: f32, hovered: bool| {
        let mut container = Container::new(
            ConstrainedBox::new(row)
                .with_height(LINE_HEIGHT - 8.)
                .finish(),
        )
        .with_padding_left(indent)
        .with_padding_right(12.)
        .with_vertical_padding(4.);
        if selected {
            container = container.with_background_color(fade(accent, 0.18));
        } else if hovered {
            container = container.with_background_color(fade(palette.text, 0.05));
        }
        container.finish()
    };
    match line {
        Line::Group {
            channel,
            name,
            icon: chat_icon,
            count,
            complete,
            open,
        } => {
            let (name, count, open, chat_icon) = (name.clone(), *count, *open, *chat_icon);
            // "…" until the chat's whole list is known.
            let count = format!("({count}{})", if *complete { "" } else { "…" });
            let channel = channel.clone();
            let palette = palette.clone();
            let chat = *chat;
            Hoverable::new(mouse_state, move |mouse| {
                let row = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.)
                    .with_child(fixed(
                        10.,
                        Text::new_inline(if open { "▾" } else { "▸" }, font, size)
                            .with_color(palette.muted)
                            .finish(),
                    ))
                    .with_child(fixed(
                        16.,
                        channel_icon(chat_icon, palette.muted, &chat, font),
                    ))
                    .with_child(
                        Shrinkable::new(
                            1.,
                            Text::new_inline(name.clone(), font, size)
                                .with_color(palette.text)
                                .with_style(Properties::default().weight(Weight::Semibold))
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(
                        Text::new_inline(count.clone(), font, size - 1.)
                            .with_color(palette.muted)
                            .finish(),
                    )
                    .finish();
                row_box(row, 12., mouse.is_hovered())
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(FilesAction::Toggle(channel.clone()))
            })
            .finish()
        }
        Line::File(file) => {
            let file = file.clone();
            let palette = palette.clone();
            Hoverable::new(mouse_state, move |mouse| {
                let mut row = Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.)
                    .with_child(icon(file_cards::kind_icon(file.kind), palette.muted, 14.))
                    .with_child(
                        Expanded::new(
                            1.,
                            Text::new_inline(file.info.name.clone(), font, size)
                                .with_color(palette.text)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                    );
                if let Some(badge) = file.badge {
                    row.add_child(
                        Text::new_inline(badge.label(), font, size - 2.)
                            .with_color(if badge.warning() {
                                warning
                            } else {
                                palette.muted
                            })
                            .with_style(Properties::default().weight(Weight::Semibold))
                            .finish(),
                    );
                }
                let detail = format!(
                    "{} {} · {} · {}",
                    if file.sent { "↑" } else { "↓" },
                    file.sender,
                    file.size,
                    file.when
                );
                // The details keep their width; the name gives way.
                row.add_child(
                    Text::new_inline(detail, font, size - 2.)
                        .with_color(palette.muted)
                        .finish(),
                );
                row_box(row.finish(), 30., mouse.is_hovered())
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(FilesAction::Open(index)))
            .on_double_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(FilesAction::OpenExternally(index))
            })
            .on_right_click(move |ctx, _, position| {
                let origin = ctx
                    .element_position_by_id(PANE_POSITION)
                    .map(|rect| rect.origin())
                    .unwrap_or_default();
                ctx.dispatch_typed_action(FilesAction::Menu {
                    index,
                    at: position - origin,
                })
            })
            .finish()
        }
        Line::Snippet { text, .. } => {
            let (text, highlighted) = snippet_text(text);
            let mut element = Text::new_inline(text, font, size - 2.)
                .with_color(palette.muted)
                .with_clip(ClipConfig::ellipsis());
            if !highlighted.is_empty() {
                element = element.with_highlights([HighlightedRange {
                    highlight: Highlight::new()
                        .with_foreground_color(palette.text)
                        .with_properties(Properties::default().weight(Weight::Bold)),
                    highlight_indices: highlighted,
                }]);
            }
            row_box(element.finish(), 50., false)
        }
        Line::More { channel, hidden } => {
            let channel = channel.clone();
            let label = format!("Show {} more", files_explorer::thousands(*hidden as i64));
            let link = palette.link;
            let tip = button_tooltip(appearance, "Show the chat's other files", None);
            tooltip_button(
                mouse_state,
                tip,
                ButtonTooltipPosition::Above,
                move |over| {
                    row_box(
                        Text::new_inline(label.clone(), font, size - 1.)
                            .with_color(link)
                            .finish(),
                        30.,
                        over,
                    )
                },
            )
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(FilesAction::More(channel.clone()))
            })
            .finish()
        }
        Line::Note(note) => row_box(
            Text::new_inline(note.clone(), font, size - 1.)
                .with_color(palette.muted)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
            12.,
            false,
        ),
    }
}

impl Entity for FilesPane {
    type Event = FilesEvent;
}

impl View for FilesPane {
    fn ui_name() -> &'static str {
        "FilesPane"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            self.search.update(ctx, |search, ctx| search.focus(ctx));
        }
        // Coming back to the tab shows what changed meanwhile.
        self.reload_soon(ctx);
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let accent = appearance.theme().accent().into_solid();
        let column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(ChildView::new(&self.search).finish())
            .with_child(self.render_chips(&palette, accent, app))
            .with_child(Expanded::new(1., self.render_list(appearance)).finish())
            .with_child(self.render_footer(&palette, app))
            .finish();
        let mut stack = Stack::new().with_child(SavePosition::new(column, PANE_POSITION).finish());
        if let Some((index, at)) = self.menu
            && let Some(menu) =
                self.render_menu(index, appearance, ml_file_views::view::save_label(app))
        {
            stack.add_positioned_overlay_child(
                menu,
                OffsetPositioning::offset_from_save_position_element(
                    PANE_POSITION,
                    at,
                    PositionedElementOffsetBounds::WindowByPosition,
                    PositionedElementAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
        stack.finish()
    }
}

impl TypedActionView for FilesPane {
    type Action = FilesAction;

    fn handle_action(&mut self, action: &FilesAction, ctx: &mut ViewContext<Self>) {
        match action {
            FilesAction::Toggle(channel) => {
                if !self.open.remove(channel) {
                    self.open.insert(channel.clone());
                    self.list_chat(channel, ctx);
                }
                self.save_open(ctx);
                self.rebuild(false, ctx);
            }
            FilesAction::More(channel) => {
                let limit = self
                    .limits
                    .entry(channel.clone())
                    .or_insert(files_explorer::GROUP_LIMIT);
                *limit += files_explorer::GROUP_LIMIT;
                self.rebuild(false, ctx);
            }
            FilesAction::SetType(kind) => {
                self.types = *kind;
                self.rebuild(false, ctx);
            }
            FilesAction::Open(index) => {
                let Some(Line::File(file)) = self.lines.get(*index) else {
                    return;
                };
                self.selected = Some(*index);
                let info = file.info.clone();
                let images = if file.kind == FileKind::Image {
                    let mut images: Vec<FileInfo> = self
                        .files
                        .iter()
                        .filter(|other| {
                            other.info.channel_id == info.channel_id
                                && file_cards::kind_of(&other.info) == FileKind::Image
                        })
                        .map(|other| other.info.clone())
                        .collect();
                    images.reverse();
                    images
                } else {
                    Vec::new()
                };
                ctx.emit(FilesEvent::Open {
                    info: Box::new(info),
                    images,
                });
                ctx.notify();
            }
            FilesAction::Press(item) => {
                if self.shown_buttons(ctx).contains(item) {
                    self.handle_action(&item.action(), ctx);
                }
            }
            FilesAction::SearchToggle(toggle) => {
                let toggle = *toggle;
                self.search.update(ctx, |bar, ctx| bar.press(toggle, ctx));
            }
            FilesAction::SearchServer => {
                let query = self.search.as_ref(ctx).query(ctx).trim().to_owned();
                if query.is_empty() {
                    return;
                }
                let channel = self.scope(ctx);
                self.server = Some((query.clone(), Server::Searching));
                Session::as_ref(ctx).send(Command::SearchFiles { query, channel });
                ctx.notify();
            }
            FilesAction::Menu { index, at } => {
                self.menu = Some((*index, *at));
                self.selected = Some(*index);
                ctx.notify();
            }
            FilesAction::CloseMenu => {
                self.menu = None;
                ctx.notify();
            }
            FilesAction::OpenExternally(index)
            | FilesAction::SaveAs(index)
            | FilesAction::GoToMessage(index)
            | FilesAction::OpenChat(index)
            | FilesAction::Forget(index) => {
                self.menu = None;
                let Some(info) = self.file_at(*index).cloned() else {
                    return;
                };
                match action {
                    FilesAction::OpenExternally(_) => {
                        ctx.emit(FilesEvent::OpenExternally(Box::new(info)))
                    }
                    FilesAction::SaveAs(_) => ctx.emit(FilesEvent::SaveAs(Box::new(info))),
                    FilesAction::GoToMessage(_) => ctx.emit(FilesEvent::ShowPost {
                        channel: info.channel_id.clone(),
                        post: info.post_id.clone(),
                    }),
                    FilesAction::OpenChat(_) => {
                        ctx.emit(FilesEvent::OpenChat(info.channel_id.clone()))
                    }
                    _ => {
                        Session::as_ref(ctx).send(Command::ForgetFile(Box::new(info)));
                        self.reload_soon(ctx);
                    }
                }
                ctx.notify();
            }
            FilesAction::DownloadRemaining => {
                let scope = self.scope(ctx);
                let remaining = files_explorer::remaining(&self.files, scope.as_ref());
                if remaining.is_empty() {
                    return;
                }
                self.requested = remaining.len();
                Session::as_ref(ctx).send(Command::DownloadFiles(remaining));
                ctx.notify();
            }
        }
    }
}

#[cfg(test)]
#[path = "files_pane_tests.rs"]
mod tests;
