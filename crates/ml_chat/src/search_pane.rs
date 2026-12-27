// SPDX-License-Identifier: AGPL-3.0-only

//! The Search tab of the tool panel (MatterLite.md §10.6, M7 step 4): the webapp's
//! server-wide message search. Enter searches the team shown in the Chats tab, or all my
//! teams with the "All teams" toggle. Results come newest first, grouped by day, with the
//! words the server matched highlighted; a result opens its post (its thread for a reply
//! under CRT, else its chat with the post shown). More pages load on request. While typing,
//! suggestions help to write the modifiers (`search_suggest`). Enter also searches files
//! (`files/search`), shown under the Files switch with the webapp's type filter.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ml_editor::NavigationKey;
use ml_workspace::keybindings::{self, group};
use ml_workspace::search_bar::{
    BarToggle, SearchBarEvent, SearchBarOptions, SearchBarView, ToggleGroup, ToggleSpec,
    shortcut_bindings,
};
use ml_workspace::tooltips::{button_tooltip, shortcut_tooltip, tooltip_button};
use mm_model::{ChannelId, FileInfo, PostId, TeamId};
use mm_store::{FileSearchResults, SearchResults, Store, StoreDelta};
use mm_sync::Command;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::elements::{
    Border, ClippedScrollStateHandle, ClippedScrollable, Container, CornerRadius,
    CrossAxisAlignment, Flex, Highlight, HighlightedRange, Hoverable, MainAxisSize,
    MouseStateHandle, ParentElement, PartialClickableElement as _, Radius, Shrinkable, Text,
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

use crate::chats_view::fade;
use crate::format::format_size;
use crate::message::{MessageRenderer, Palette, Target};
use crate::search_suggest::{self, Kind, Suggestion};
use crate::session::{Session, SessionEvent};
use crate::steady_text::steady_text;
use crate::timeline::{self, ChatLookup, Clock};

const PADDING: f32 = 16.;
const ALL_TEAMS_TOGGLE: &str = "all_teams";

/// Which results are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Messages,
    Files,
}

/// The Search page's search bar: words only (the server's search has no regex or case
/// options), and all my teams.
fn search_options() -> SearchBarOptions {
    SearchBarOptions {
        placeholder: "Search messages on the server".into(),
        query_options: false,
        query_shortcuts: None,
        toggle_groups: vec![ToggleGroup {
            toggles: vec![ToggleSpec {
                id: ALL_TEAMS_TOGGLE,
                icon: Icon::Users,
                tooltip: "Search all my teams",
                on: false,
                shortcut: Some("search_page:all_teams"),
            }],
            keep_one_on: false,
        }],
    }
}

/// A button of the Search page with a shortcut (ReportedIssues.md UI-002): a results tab, or a
/// type chip of the Files results; the shortcut does what a click does while it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchButton {
    Mode(Mode),
    Type(FileType),
}

impl SearchButton {
    fn shortcut(self) -> &'static str {
        match self {
            SearchButton::Mode(Mode::Messages) => "search_page:show_messages",
            SearchButton::Mode(Mode::Files) => "search_page:show_files",
            SearchButton::Type(FileType::All) => "search_page:files_of_all_types",
            SearchButton::Type(FileType::Documents) => "search_page:documents",
            SearchButton::Type(FileType::Spreadsheets) => "search_page:spreadsheets",
            SearchButton::Type(FileType::Presentations) => "search_page:presentations",
            SearchButton::Type(FileType::Code) => "search_page:code",
            SearchButton::Type(FileType::Images) => "search_page:images",
            SearchButton::Type(FileType::Audio) => "search_page:audio",
            SearchButton::Type(FileType::Video) => "search_page:video",
        }
    }

    /// What a click does.
    fn description(self) -> String {
        match self {
            SearchButton::Mode(Mode::Messages) => "Show the messages found".to_owned(),
            SearchButton::Mode(Mode::Files) => "Show the files found".to_owned(),
            SearchButton::Type(FileType::All) => "Find files of every type".to_owned(),
            SearchButton::Type(kind) => format!("Find only {}", kind.label().to_lowercase()),
        }
    }

    fn action(self) -> SearchAction {
        match self {
            SearchButton::Mode(mode) => SearchAction::ShowMode(mode),
            SearchButton::Type(kind) => SearchAction::SetFileType(kind),
        }
    }
}

/// The Search page's shortcuts, without keys.
pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;
    let mut bindings = shortcut_bindings(
        &search_options(),
        "SearchPane",
        group::TOOL_PANEL,
        SearchAction::SearchToggle,
    );
    let buttons = [Mode::Messages, Mode::Files]
        .map(SearchButton::Mode)
        .into_iter()
        .chain(FileType::ALL.map(SearchButton::Type));
    bindings.extend(buttons.map(|item| {
        EditableBinding::new(
            item.shortcut(),
            keybindings::described(item.description()),
            SearchAction::Press(item),
        )
        .with_context_predicate(id!("SearchPane"))
        .with_group(group::TOOL_PANEL)
    }));
    app.register_editable_bindings(bindings);
}

/// The Files results' type filter, as the webapp's (`use_search_results_actions.ts`): each
/// adds its extensions as `ext:` terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
    All,
    Documents,
    Spreadsheets,
    Presentations,
    Code,
    Images,
    Audio,
    Video,
}

impl FileType {
    pub const ALL: [FileType; 8] = [
        Self::All,
        Self::Documents,
        Self::Spreadsheets,
        Self::Presentations,
        Self::Code,
        Self::Images,
        Self::Audio,
        Self::Video,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All types",
            Self::Documents => "Documents",
            Self::Spreadsheets => "Spreadsheets",
            Self::Presentations => "Presentations",
            Self::Code => "Code",
            Self::Images => "Images",
            Self::Audio => "Audio",
            Self::Video => "Video",
        }
    }

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::All => &[],
            Self::Documents => &["doc", "pdf", "docx", "odt", "rtf", "txt"],
            Self::Spreadsheets => &["xls", "xlsx", "ods"],
            Self::Presentations => &["ppt", "pptx", "odp"],
            Self::Code => &[
                "py", "go", "java", "kt", "c", "cpp", "h", "html", "js", "ts", "cs", "vb", "php",
                "pl", "r", "rb", "sql", "swift", "json",
            ],
            Self::Images => &["png", "jpg", "jpeg", "bmp", "tiff", "svg", "xcf"],
            Self::Audio => &["ogg", "mp3", "wav", "flac"],
            Self::Video => &["ogm", "mp4", "avi", "webm", "mov", "mkv", "mpeg", "mpg"],
        }
    }
}

/// The file search's terms: the query with the type filter's `ext:` terms (`performSearch`).
pub(crate) fn file_terms(terms: &str, file_type: FileType) -> String {
    let extensions: Vec<String> = file_type
        .extensions()
        .iter()
        .map(|extension| format!("ext:{extension}"))
        .collect();
    if extensions.is_empty() {
        terms.to_owned()
    } else {
        format!("{terms} {}", extensions.join(" "))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SearchAction {
    /// A button with a shortcut, clicked or by its keys: what it does, while it is shown.
    Press(SearchButton),
    /// A search bar toggle's shortcut, passed on to the bar.
    SearchToggle(BarToggle),
    OpenPost(PostId),
    MoreResults,
    Retry,
    Click(Target),
    /// A suggestion was clicked.
    Accept(usize),
    ShowMode(Mode),
    SetFileType(FileType),
    /// A file result, by its place in the results.
    OpenFile(usize),
    SaveFile(usize),
    GoToMessage(usize),
}

/// What to open.
#[derive(Clone, Debug, PartialEq)]
pub enum SearchEvent {
    /// A result: its thread (a reply under CRT) or its chat with the post shown.
    Post(PostId),
    /// A file result; for an image, the image results (oldest first) for the lightbox.
    OpenFile {
        info: Box<FileInfo>,
        images: Vec<FileInfo>,
    },
    SaveFile(Box<FileInfo>),
    /// A file's message.
    ShowPost {
        channel: ChannelId,
        post: PostId,
    },
}

pub struct SearchPane {
    search: ViewHandle<SearchBarView>,
    /// The team shown in the Chats tab.
    team: Option<TeamId>,
    row_states: RefCell<HashMap<String, MouseStateHandle>>,
    scroll_state: ClippedScrollStateHandle,
    /// What to suggest for the word being typed; empty after a search ran.
    suggestions: Vec<Suggestion>,
    /// The suggestion Enter or Tab takes; none for modifier hints until an arrow selects one.
    selected: Option<usize>,
    mode: Mode,
    file_type: FileType,
    mode_states: [MouseStateHandle; 2],
    type_states: Vec<MouseStateHandle>,
}

impl SearchPane {
    /// The page's buttons with shortcuts shown now: the results tabs with results, and the
    /// type chips with the Files results.
    pub fn shown_buttons(&self, app: &AppContext) -> Vec<SearchButton> {
        let searched = Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok().map(|store| store.search.is_some()))
            .unwrap_or(false);
        let mut shown = Vec::new();
        if searched {
            shown.extend([Mode::Messages, Mode::Files].map(SearchButton::Mode));
            if self.mode == Mode::Files {
                shown.extend(FileType::ALL.map(SearchButton::Type));
            }
        }
        shown
    }

    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&Session::handle(ctx), |_, _, event, ctx| match event {
            SessionEvent::Changed(deltas) => {
                if deltas.iter().any(|delta| {
                    matches!(
                        delta,
                        StoreDelta::SearchChanged
                            | StoreDelta::PostsChanged(_)
                            | StoreDelta::PostsRemoved(_)
                            | StoreDelta::UserChanged(_)
                            | StoreDelta::NamesChanged
                    )
                }) {
                    ctx.notify();
                }
            }
            SessionEvent::Reloaded => ctx.notify(),
            _ => {}
        });
        let search = ctx.add_typed_action_view(|ctx| SearchBarView::new(search_options(), ctx));
        ctx.subscribe_to_view(&search, |me, _, event, ctx| match event {
            SearchBarEvent::Submit => match me.selected {
                Some(index) if index < me.suggestions.len() => me.accept(index, ctx),
                _ => me.run(ctx),
            },
            SearchBarEvent::QueryChanged => me.suggest(ctx),
            // A different scope for the same words: search again if there were results.
            SearchBarEvent::ToggleChanged { .. } => {
                if me.current(ctx).is_some() {
                    me.run(ctx);
                } else {
                    me.suggest(ctx);
                }
            }
            SearchBarEvent::Cleared => {
                Session::as_ref(ctx).send(Command::ClearSearch);
                me.suggest(ctx);
            }
            SearchBarEvent::Navigate(key) => me.navigate(*key, ctx),
            _ => {}
        });
        let mut pane = Self {
            search,
            team: None,
            row_states: RefCell::new(HashMap::new()),
            scroll_state: ClippedScrollStateHandle::default(),
            suggestions: Vec::new(),
            selected: None,
            mode: Mode::Messages,
            file_type: FileType::All,
            mode_states: Default::default(),
            type_states: FileType::ALL
                .iter()
                .map(|_| MouseStateHandle::default())
                .collect(),
        };
        pane.suggest(ctx);
        pane
    }

    /// Suggestions for the field as it is now.
    fn suggest(&mut self, ctx: &mut ViewContext<Self>) {
        let query = self.search.as_ref(ctx).query(ctx);
        let scope = self.scope(ctx);
        self.suggestions = Session::as_ref(ctx)
            .store()
            .and_then(|store| {
                let store = store.read().ok()?;
                let today = Clock::of(&store).today(now_ms());
                Some(search_suggest::suggestions(
                    &query,
                    &store,
                    scope.as_ref(),
                    today,
                ))
            })
            .unwrap_or_default();
        // Values (users, chats, dates) take Enter at once; modifier hints wait for an arrow,
        // so Enter after a word still searches.
        self.selected = self
            .suggestions
            .first()
            .filter(|suggestion| suggestion.kind != Kind::Modifier)
            .map(|_| 0);
        ctx.notify();
    }

    /// Arrows move through the suggestions; Tab takes the selected (or first) one.
    fn navigate(&mut self, key: NavigationKey, ctx: &mut ViewContext<Self>) {
        let count = self.suggestions.len();
        if count == 0 {
            return;
        }
        match key {
            NavigationKey::Down => {
                self.selected = Some(self.selected.map_or(0, |index| (index + 1) % count));
            }
            NavigationKey::Up => {
                self.selected = Some(
                    self.selected
                        .map_or(count - 1, |index| (index + count - 1) % count),
                );
            }
            NavigationKey::Tab => {
                self.accept(self.selected.unwrap_or(0), ctx);
                return;
            }
            _ => return,
        }
        ctx.notify();
    }

    /// Completes the word being typed with a suggestion, keeping the focus in the field.
    fn accept(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(suggestion) = self.suggestions.get(index).cloned() else {
            return;
        };
        let query = self.search.as_ref(ctx).query(ctx);
        let completed = search_suggest::accept(&query, &suggestion);
        self.search.update(ctx, |search, ctx| {
            search.set_query(&completed, ctx);
            search.focus(ctx);
        });
        self.suggest(ctx);
    }

    fn render_suggestions(&self, palette: &Palette) -> Option<Box<dyn Element>> {
        if self.suggestions.is_empty() {
            return None;
        }
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, suggestion) in self.suggestions.iter().enumerate() {
            let selected = self.selected == Some(index);
            let (text, muted, link) = (palette.text, palette.muted, palette.link);
            let label = Text::new_inline(suggestion.label.clone(), palette.font, palette.size - 1.)
                .with_color(if suggestion.kind == Kind::Modifier {
                    link
                } else {
                    text
                })
                .with_style(Properties::default().weight(Weight::Bold))
                .finish();
            let detail = small(suggestion.detail.clone(), muted, palette).finish();
            let row = Flex::row()
                .with_spacing(8.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(label)
                .with_child(Shrinkable::new(1., detail).finish())
                .finish();
            let state = self.row_state(format!("suggestion:{index}"));
            column.add_child(
                Hoverable::new(state, move |hover| {
                    let mut container = Container::new(row)
                        .with_horizontal_padding(PADDING)
                        .with_vertical_padding(4.);
                    if selected {
                        container = container.with_background_color(fade(link, 0.14));
                    } else if hover.is_hovered() {
                        container = container.with_background_color(fade(text, 0.06));
                    }
                    container.finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(SearchAction::Accept(index)))
                .finish(),
            );
        }
        Some(
            Container::new(column.finish())
                .with_vertical_padding(4.)
                .with_border(Border::bottom(1.).with_border_color(palette.border))
                .finish(),
        )
    }

    /// `/search …` from a composer: these words in the field, searched at once.
    pub fn search_for(&mut self, terms: &str, ctx: &mut ViewContext<Self>) {
        self.search.update(ctx, |search, ctx| {
            search.set_query(terms, ctx);
            search.focus(ctx);
        });
        self.run(ctx);
    }

    /// The team searched without "All teams".
    pub fn set_team(&mut self, team: Option<TeamId>, ctx: &mut ViewContext<Self>) {
        if team != self.team {
            self.team = team;
            ctx.notify();
        }
    }

    /// The scope a search runs in now: the Chats tab's team, or all teams.
    fn scope(&self, app: &AppContext) -> Option<TeamId> {
        if self.search.as_ref(app).is_toggle_on(ALL_TEAMS_TOGGLE) {
            None
        } else {
            self.team.clone()
        }
    }

    /// Searches the field's words (page 0).
    fn run(&mut self, ctx: &mut ViewContext<Self>) {
        self.suggestions.clear();
        self.selected = None;
        ctx.notify();
        let terms = self.search.as_ref(ctx).query(ctx).trim().to_owned();
        if terms.is_empty() {
            Session::as_ref(ctx).send(Command::ClearSearch);
            return;
        }
        let team = self.scope(ctx);
        self.scroll_state.scroll_to(warpui::units::Pixels::zero());
        let session = Session::as_ref(ctx);
        if files_enabled(ctx) {
            session.send(Command::SearchTabFiles {
                terms: file_terms(&terms, self.file_type),
                team: team.clone(),
                page: 0,
            });
        }
        session.send(Command::SearchPosts {
            terms,
            team,
            page: 0,
        });
    }

    /// Searches files again with another type filter (the messages stay).
    fn run_files(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(search) = self.current(ctx) else {
            return;
        };
        if files_enabled(ctx) {
            self.scroll_state.scroll_to(warpui::units::Pixels::zero());
            Session::as_ref(ctx).send(Command::SearchTabFiles {
                terms: file_terms(&search.terms, self.file_type),
                team: search.team,
                page: 0,
            });
        }
    }

    fn current_files(&self, app: &AppContext) -> Option<FileSearchResults> {
        let store = Session::as_ref(app).store()?;
        let store = store.read().ok()?;
        store.file_search.clone()
    }

    /// Messages | Files, with how many each has so far (`+` while there may be more).
    fn render_modes(
        &self,
        search: &SearchResults,
        files: Option<&FileSearchResults>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let text = theme.main_text_color(theme.background()).into_solid();
        let accent = theme.accent().into_solid();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let count = |n: usize, end: bool| {
            if end { format!("{n}") } else { format!("{n}+") }
        };
        let labels = [
            (
                Mode::Messages,
                format!("Messages {}", count(search.posts.len(), search.end)),
            ),
            (
                Mode::Files,
                match files {
                    Some(files) => format!("Files {}", count(files.files.len(), files.end)),
                    None => "Files".to_owned(),
                },
            ),
        ];
        let mut row = Flex::row().with_spacing(2.);
        for (index, (mode, label)) in labels.into_iter().enumerate() {
            let active = mode == self.mode;
            let item = SearchButton::Mode(mode);
            let tip = shortcut_tooltip(app, &item.description(), item.shortcut());
            let state = self.mode_states[index].clone();
            let button = tooltip_button(state, tip, ButtonTooltipPosition::Below, move |over| {
                let mut container = Container::new(steady_text(
                    &label,
                    font,
                    size - 1.,
                    if active { text } else { fade(text, 0.7) },
                    if active { Weight::Bold } else { Weight::Normal },
                    Weight::Bold,
                ))
                .with_horizontal_padding(6.)
                .with_vertical_padding(6.);
                if active {
                    container = container.with_border(Border::bottom(2.).with_border_color(accent));
                } else if over {
                    container = container.with_background_color(fade(text, 0.06));
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(SearchAction::Press(item)))
            .finish();
            row.add_child(button);
        }
        Container::new(row.finish())
            .with_horizontal_padding(PADDING - 8.)
            .with_border(Border::bottom(1.).with_border_fill(theme.outline()))
            .finish()
    }

    /// The type filter's chips (Files).
    fn render_types(&self, palette: &Palette, app: &AppContext) -> Box<dyn Element> {
        let mut row = Flex::row().with_spacing(4.);
        for (index, file_type) in FileType::ALL.into_iter().enumerate() {
            let active = file_type == self.file_type;
            let (text, link, font, size) = (palette.text, palette.link, palette.font, palette.size);
            let item = SearchButton::Type(file_type);
            let tip = shortcut_tooltip(app, &item.description(), item.shortcut());
            let state = self.type_states[index].clone();
            row.add_child(
                tooltip_button(state, tip, ButtonTooltipPosition::Below, move |over| {
                    let mut chip = Container::new(
                        Text::new_inline(file_type.label(), font, size - 2.)
                            .with_color(if active { link } else { text })
                            .finish(),
                    )
                    .with_horizontal_padding(6.)
                    .with_vertical_padding(2.)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)));
                    if active {
                        chip = chip.with_background_color(fade(link, 0.14));
                    } else if over {
                        chip = chip.with_background_color(fade(text, 0.06));
                    }
                    chip.finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(SearchAction::Press(item)))
                .finish(),
            );
        }
        Container::new(crate::clip_width::ClipWidth::new(row.finish()).finish())
            .with_horizontal_padding(PADDING)
            .with_vertical_padding(6.)
            .finish()
    }

    fn render_files(
        &self,
        store: &Store,
        files: Option<&FileSearchResults>,
        palette: &Palette,
        save: &str,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.);
        let Some(files) = files else {
            column.add_child(note(
                "File search is off on this server (EnableFileSearch).",
                palette,
            ));
            return column.finish();
        };
        if files.loading && files.pages == 0 {
            column.add_child(note("Searching…", palette));
            return column.finish();
        }
        if let Some(error) = &files.error
            && files.pages == 0
        {
            column.add_child(note(&format!("The file search failed: {error}"), palette));
            column.add_child(link_line("Try again", SearchAction::Retry, palette));
            return column.finish();
        }
        if files.files.is_empty() {
            column.add_child(note(
                "No files match. The server matches file names and, when it extracts it, \
                 their content.",
                palette,
            ));
            return column.finish();
        }
        let clock = Clock::of(store);
        let today = clock.today(now_ms());
        let mut day = None;
        for (index, file) in files.files.iter().enumerate() {
            let date = clock.zone.date(file.create_at);
            if day != Some(date) {
                day = Some(date);
                column.add_child(day_heading(timeline::date_label(date, today), palette));
            }
            column.add_child(self.file_row(store, index, file, &clock, save, appearance));
        }
        if files.loading {
            column.add_child(note("Loading more…", palette));
        } else if let Some(error) = &files.error {
            column.add_child(note(&format!("Loading more failed: {error}"), palette));
            column.add_child(link_line("Try again", SearchAction::MoreResults, palette));
        } else if !files.end {
            column.add_child(link_line(
                "More results",
                SearchAction::MoreResults,
                palette,
            ));
        }
        column.finish()
    }

    /// A file result: its name, then its size, chat, time and sender, then its actions.
    fn file_row(
        &self,
        store: &Store,
        index: usize,
        file: &FileInfo,
        clock: &Clock,
        save: &str,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let palette = &Palette::of(appearance);
        let member = store.channels.contains_key(&file.channel_id);
        let chat = store
            .channel_name(&file.channel_id)
            .unwrap_or_else(|| "a chat I'm not in".to_owned());
        let sender = store
            .user_name(&file.user_id)
            .unwrap_or_else(|| "someone".to_owned());
        let detail = format!(
            "{} · {chat} · {} · {sender}",
            format_size(file.size.max(0) as u64),
            clock.time(file.create_at)
        );
        let link = |label: &str, action: SearchAction| {
            let tip = match action {
                SearchAction::OpenFile(_) => "Open the file",
                SearchAction::SaveFile(_) => "Save a copy of the file",
                _ => "Show the message the file came with",
            };
            link_button(
                label.to_owned(),
                action,
                self.row_state(format!("file:{}:{label}", file.id)),
                palette,
                button_tooltip(appearance, tip, None),
            )
        };
        let mut links = Flex::row()
            .with_spacing(12.)
            .with_child(link("Open", SearchAction::OpenFile(index)))
            .with_child(link(save, SearchAction::SaveFile(index)));
        if member && !file.post_id.as_str().is_empty() {
            links.add_child(link("Go to message", SearchAction::GoToMessage(index)));
        }
        let content = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(3.)
            .with_child(
                Text::new_inline(file.name.clone(), palette.font, palette.size - 1.)
                    .with_color(palette.text)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            )
            .with_child(small(detail, palette.muted, palette).finish())
            .with_child(links.finish())
            .finish();
        let (border, text) = (palette.border, palette.text);
        Hoverable::new(self.row_state(format!("file:{}", file.id)), move |state| {
            let mut container = Container::new(content)
                .with_uniform_padding(10.)
                .with_border(Border::all(1.).with_border_color(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)));
            if state.is_hovered() {
                container = container.with_background_color(fade(text, 0.04));
            }
            container.finish()
        })
        // A click on Open, Save as… or Go to message is theirs alone.
        .with_defer_events_to_children()
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(SearchAction::OpenFile(index)))
        .finish()
    }

    /// The store's search, if there is one.
    fn current(&self, app: &AppContext) -> Option<SearchResults> {
        let store = Session::as_ref(app).store()?;
        let store = store.read().ok()?;
        store.search.clone()
    }

    fn row_state(&self, key: String) -> MouseStateHandle {
        self.row_states.borrow_mut().entry(key).or_default().clone()
    }

    fn render_results(
        &self,
        store: &Store,
        search: &SearchResults,
        palette: &Palette,
    ) -> Box<dyn Element> {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.);
        let posts: Vec<_> = search
            .posts
            .iter()
            .filter_map(|id| store.posts.get(id))
            .filter(|post| !post.is_deleted())
            .collect();
        if search.loading && search.pages == 0 {
            column.add_child(note("Searching…", palette));
            return column.finish();
        }
        if let Some(error) = &search.error
            && search.pages == 0
        {
            column.add_child(note(&format!("The search failed: {error}"), palette));
            column.add_child(link_line("Try again", SearchAction::Retry, palette));
            return column.finish();
        }
        if posts.is_empty() {
            column.add_child(note(
                &format!(
                    "No messages match “{}”. The server matches whole words; add * for words \
                     that start with it (deploy*).",
                    search.terms
                ),
                palette,
            ));
            return column.finish();
        }
        let clock = Clock::of(store);
        let today = clock.today(now_ms());
        let mut day = None;
        for post in posts {
            let date = clock.zone.date(post.create_at);
            if day != Some(date) {
                day = Some(date);
                column.add_child(day_heading(timeline::date_label(date, today), palette));
            }
            column.add_child(self.result(store, search, post, &clock, palette));
        }
        if search.loading {
            column.add_child(note("Loading more…", palette));
        } else if let Some(error) = &search.error {
            column.add_child(note(&format!("Loading more failed: {error}"), palette));
            column.add_child(link_line("Try again", SearchAction::MoreResults, palette));
        } else if !search.end {
            column.add_child(link_line(
                "More results",
                SearchAction::MoreResults,
                palette,
            ));
        }
        column.finish()
    }

    /// One result: the chat and time, the author, the message with the matched words
    /// highlighted.
    fn result(
        &self,
        store: &Store,
        search: &SearchResults,
        post: &mm_model::Post,
        clock: &Clock,
        palette: &Palette,
    ) -> Box<dyn Element> {
        let member = store.channels.contains_key(&post.channel_id);
        let team = store
            .channels
            .get(&post.channel_id)
            .map(|channel| channel.team_id.clone())
            .filter(|team| !team.is_empty())
            .or_else(|| search.team.clone());
        let lookup = ChatLookup::new(store, &post.channel_id, team.as_ref());
        let mut context = lookup.context();
        // The server's matches (Elasticsearch, Bleve); the database search sends none, so
        // the query's own words, as the webapp does.
        context.search_terms = match search.matches.get(&post.id) {
            Some(words) if !words.is_empty() => {
                words.iter().map(|word| word.to_lowercase()).collect()
            }
            _ => query_words(&search.terms),
        };
        let doc = Rc::new(mm_render::render_post(post, &context));
        let renderer = MessageRenderer {
            leaves: None,
            palette,
            custom_emoji: &Default::default(),
            on_click: Rc::new(|target, ctx| ctx.dispatch_typed_action(SearchAction::Click(target))),
            muted: false,
        };
        let chat = store
            .channel_name(&post.channel_id)
            .or_else(|| search.chat_names.get(&post.channel_id).cloned())
            .unwrap_or_else(|| "A chat".to_owned());
        let mut heading = format!("{chat} · {}", clock.time(post.create_at));
        if !post.root_id.is_empty() {
            heading.push_str(" · reply");
        }
        if !member {
            heading.push_str(" · not a member");
        }
        let mut content = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.)
            .with_child(small(heading, palette.muted, palette).finish())
            .with_child(
                Text::new_inline(
                    timeline::author(store, post).name,
                    palette.font,
                    palette.size - 1.,
                )
                .with_color(palette.text)
                .with_style(Properties::default().weight(Weight::Bold))
                .finish(),
            );
        if !doc.blocks.is_empty() {
            content.add_child(renderer.render(&doc));
        }
        if let Some(extra) = post_extras(post) {
            content.add_child(small(extra, palette.muted, palette).finish());
        }
        let content = content.finish();
        let (border, text) = (palette.border, palette.text);
        let card = Hoverable::new(self.row_state(format!("post:{}", post.id)), move |state| {
            let mut container = Container::new(content)
                .with_uniform_padding(10.)
                .with_border(Border::all(1.).with_border_color(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)));
            if member && state.is_hovered() {
                container = container.with_background_color(fade(text, 0.04));
            }
            container.finish()
        });
        if !member {
            // Chats I haven't joined can't be opened here yet.
            return card.finish();
        }
        let action = SearchAction::OpenPost(post.id.clone());
        card.with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
            .finish()
    }

    fn render_intro(&self, app: &AppContext, store: &Store, palette: &Palette) -> Box<dyn Element> {
        let scope = match self.scope(app) {
            None => "all your teams".to_owned(),
            Some(team) => store
                .teams
                .get(&team)
                .map(|team| format!("the {} team", team.display_name))
                .unwrap_or_else(|| "this team".to_owned()),
        };
        note(
            &format!(
                "Type words and press Enter to search the messages of {scope} on the server. \
                 The modifiers above narrow it; the people icon below the field searches all \
                 your teams. \"phrase in quotes\" matches the words together, deploy* words \
                 that start with deploy."
            ),
            palette,
        )
    }
}

/// What a result card adds under the message: its files' names, or a message attachment's
/// title when the post has no text (an integration's).
fn post_extras(post: &mm_model::Post) -> Option<String> {
    let files: Vec<&str> = post
        .metadata
        .iter()
        .flat_map(|metadata| &metadata.files)
        .map(|file| file.name.as_str())
        .collect();
    if !files.is_empty() {
        return Some(format!("📎 {}", files.join(", ")));
    }
    if !post.message.trim().is_empty() {
        return None;
    }
    let attachment = post
        .props
        .get("attachments")
        .and_then(|attachments| attachments.as_array())?
        .first()?;
    ["fallback", "title", "pretext", "text"]
        .iter()
        .filter_map(|key| attachment.get(key).and_then(|value| value.as_str()))
        .find(|value| !value.trim().is_empty())
        .map(|value| format!("Attachment: {value}"))
}

/// File search runs when the server allows attachments and file search (`canSearchFiles`).
fn files_enabled(app: &AppContext) -> bool {
    Session::as_ref(app)
        .store()
        .and_then(|store| {
            let store = store.read().ok()?;
            Some(
                store.config.bool("EnableFileAttachments") && store.config.bool("EnableFileSearch"),
            )
        })
        .unwrap_or(false)
}

fn day_heading(label: String, palette: &Palette) -> Box<dyn Element> {
    Text::new_inline(label, palette.font, palette.size - 1.)
        .with_color(palette.muted)
        .with_style(Properties::default().weight(Weight::Bold))
        .finish()
}

/// A link inside a card: a hoverable of its own, so the card (which defers to its children)
/// doesn't take the click too.
fn link_button(
    label: impl Into<std::borrow::Cow<'static, str>>,
    action: SearchAction,
    state: MouseStateHandle,
    palette: &Palette,
    tooltip: Box<dyn Element>,
) -> Box<dyn Element> {
    let (link, text, font, size) = (palette.link, palette.text, palette.font, palette.size);
    let label = label.into();
    tooltip_button(state, tooltip, ButtonTooltipPosition::Above, move |over| {
        // The colour changes, not the weight, so the links beside it don't move.
        Text::new_inline(label.clone(), font, size - 2.)
            .with_color(if over { text } else { link })
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}

/// The words of a query to highlight: without modifiers (`from:`, `in:`, …), exclusions
/// (`-word`), quotes or the wildcard `*`; lower case.
pub(crate) fn query_words(terms: &str) -> Vec<String> {
    terms
        .split_whitespace()
        .filter(|word| !word.starts_with('-') && !word.contains(':'))
        .map(|word| word.trim_matches(|c| c == '"' || c == '*').to_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

fn small(text: String, color: warpui::color::ColorU, palette: &Palette) -> Text {
    Text::new_inline(text, palette.font, palette.size - 2.)
        .with_color(color)
        .with_clip(ClipConfig::ellipsis())
}

fn note(text: &str, palette: &Palette) -> Box<dyn Element> {
    Text::new(text.to_owned(), palette.font, palette.size - 1.)
        .with_color(palette.muted)
        .finish()
}

fn link_line(label: &'static str, action: SearchAction, palette: &Palette) -> Box<dyn Element> {
    let length = label.chars().count();
    Flex::row()
        .with_child(
            Text::new_inline(label, palette.font, palette.size - 1.)
                .with_color(palette.link)
                .with_highlights([HighlightedRange {
                    highlight: Highlight::new().with_foreground_color(palette.link),
                    highlight_indices: (0..length).collect(),
                }])
                .with_clickable_char_range(0..length, move |_, ctx, _| {
                    ctx.dispatch_typed_action(action.clone())
                })
                .finish(),
        )
        .finish()
}

impl Entity for SearchPane {
    type Event = SearchEvent;
}

impl View for SearchPane {
    fn ui_name() -> &'static str {
        "SearchPane"
    }

    fn on_focus(&mut self, focus_ctx: &FocusContext, ctx: &mut ViewContext<Self>) {
        if focus_ctx.is_self_focused() {
            self.search.update(ctx, |search, ctx| search.focus(ctx));
        }
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let palette = Palette::of(appearance);
        let suggestions = self.render_suggestions(&palette);
        let mut header: Vec<Box<dyn Element>> = Vec::new();
        let body = match Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok())
        {
            None => note("Sign in to search.", &palette),
            Some(store) => match &store.search {
                Some(search) => {
                    header.push(self.render_modes(search, store.file_search.as_ref(), app));
                    match self.mode {
                        Mode::Messages => self.render_results(&store, search, &palette),
                        Mode::Files => {
                            header.push(self.render_types(&palette, app));
                            let save = ml_file_views::view::save_label(app);
                            self.render_files(
                                &store,
                                store.file_search.as_ref(),
                                &palette,
                                &save,
                                appearance,
                            )
                        }
                    }
                }
                None => self.render_intro(app, &store, &palette),
            },
        };
        let text = palette.text;
        let scrollable = ClippedScrollable::vertical(
            self.scroll_state.clone(),
            Container::new(body).with_uniform_padding(PADDING).finish(),
            warpui::elements::ScrollbarWidth::Auto,
            fade(text, 0.25).into(),
            fade(text, 0.45).into(),
            warpui::elements::Fill::None,
        )
        .finish();
        let mut column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(warpui::elements::ChildView::new(&self.search).finish());
        if let Some(suggestions) = suggestions {
            column.add_child(suggestions);
        }
        for element in header {
            column.add_child(element);
        }
        column
            .with_child(Shrinkable::new(1., scrollable).finish())
            .finish()
    }
}

impl TypedActionView for SearchPane {
    type Action = SearchAction;

    fn handle_action(&mut self, action: &SearchAction, ctx: &mut ViewContext<Self>) {
        match action {
            SearchAction::OpenPost(post) => ctx.emit(SearchEvent::Post(post.clone())),
            SearchAction::Retry => self.run(ctx),
            SearchAction::MoreResults => match self.mode {
                Mode::Messages => {
                    if let Some(search) = self.current(ctx) {
                        Session::as_ref(ctx).send(Command::SearchPosts {
                            terms: search.terms,
                            team: search.team,
                            page: search.pages,
                        });
                    }
                }
                Mode::Files => {
                    if let Some(files) = self.current_files(ctx) {
                        Session::as_ref(ctx).send(Command::SearchTabFiles {
                            terms: files.terms,
                            team: files.team,
                            page: files.pages,
                        });
                    }
                }
            },
            SearchAction::Press(item) => {
                if self.shown_buttons(ctx).contains(item) {
                    self.handle_action(&item.action(), ctx);
                }
            }
            SearchAction::SearchToggle(toggle) => {
                let toggle = *toggle;
                self.search.update(ctx, |bar, ctx| bar.press(toggle, ctx));
            }
            SearchAction::ShowMode(mode) => {
                self.mode = *mode;
                self.scroll_state.scroll_to(warpui::units::Pixels::zero());
                ctx.notify();
            }
            SearchAction::SetFileType(file_type) => {
                if *file_type != self.file_type {
                    self.file_type = *file_type;
                    self.run_files(ctx);
                    ctx.notify();
                }
            }
            SearchAction::OpenFile(index)
            | SearchAction::SaveFile(index)
            | SearchAction::GoToMessage(index) => {
                let Some(files) = self.current_files(ctx) else {
                    return;
                };
                let Some(info) = files.files.get(*index).cloned() else {
                    return;
                };
                match action {
                    SearchAction::OpenFile(_) => {
                        let mut images: Vec<FileInfo> = files
                            .files
                            .iter()
                            .filter(|file| file.is_image())
                            .cloned()
                            .collect();
                        images.reverse();
                        ctx.emit(SearchEvent::OpenFile {
                            info: Box::new(info),
                            images,
                        });
                    }
                    SearchAction::SaveFile(_) => ctx.emit(SearchEvent::SaveFile(Box::new(info))),
                    _ => ctx.emit(SearchEvent::ShowPost {
                        channel: info.channel_id.clone(),
                        post: info.post_id.clone(),
                    }),
                }
            }
            SearchAction::Accept(index) => self.accept(*index, ctx),
            SearchAction::Click(Target::Url(url)) => ctx.open_url(url),
            SearchAction::Click(_) => {}
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

#[cfg(test)]
#[path = "search_pane_tests.rs"]
mod tests;
