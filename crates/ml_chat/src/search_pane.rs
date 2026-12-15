// SPDX-License-Identifier: AGPL-3.0-only

//! The Search tab of the tool panel (MatterLite.md §10.6, M7 step 4): the webapp's
//! server-wide message search. Enter searches the team shown in the Chats tab, or all my
//! teams with the "All teams" toggle. Results come newest first, grouped by day, with the
//! words the server matched highlighted; a result opens its post (its thread for a reply
//! under CRT, else its chat with the post shown). More pages load on request. While typing,
//! suggestions help to write the modifiers (`search_suggest`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ml_editor::NavigationKey;
use ml_workspace::search_bar::{
    SearchBarEvent, SearchBarOptions, SearchBarView, ToggleGroup, ToggleSpec,
};
use mm_model::{PostId, TeamId};
use mm_store::{SearchResults, Store, StoreDelta};
use mm_sync::Command;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::elements::{
    Border, ClippedScrollStateHandle, ClippedScrollable, Container, CornerRadius,
    CrossAxisAlignment, Flex, Highlight, HighlightedRange, Hoverable, MainAxisSize,
    MouseStateHandle, ParentElement, PartialClickableElement as _, Radius, Shrinkable, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{
    AppContext, Element, Entity, FocusContext, SingletonEntity as _, TypedActionView, View,
    ViewContext, ViewHandle,
};

use crate::chats_view::fade;
use crate::message::{MessageRenderer, Palette, Target};
use crate::search_suggest::{self, Kind, Suggestion};
use crate::session::{Session, SessionEvent};
use crate::timeline::{self, ChatLookup, Clock};

const PADDING: f32 = 16.;
const ALL_TEAMS_TOGGLE: &str = "all_teams";

#[derive(Clone, Debug, PartialEq)]
pub enum SearchAction {
    OpenPost(PostId),
    MoreResults,
    Retry,
    Click(Target),
    /// A suggestion was clicked.
    Accept(usize),
}

/// What to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchEvent {
    /// A result: its thread (a reply under CRT) or its chat with the post shown.
    Post(PostId),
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
}

impl SearchPane {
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
        let search = ctx.add_typed_action_view(|ctx| {
            SearchBarView::new(
                SearchBarOptions {
                    placeholder: "Search messages on the server".into(),
                    // The server's search is word-based: no regex or case options.
                    query_options: false,
                    toggle_groups: vec![ToggleGroup {
                        toggles: vec![ToggleSpec {
                            id: ALL_TEAMS_TOGGLE,
                            icon: Icon::Users,
                            tooltip: "Search all my teams",
                            on: false,
                        }],
                        keep_one_on: false,
                    }],
                },
                ctx,
            )
        });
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
        Session::as_ref(ctx).send(Command::SearchPosts {
            terms,
            team,
            page: 0,
        });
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
                column.add_child(
                    Text::new_inline(
                        timeline::date_label(date, today),
                        palette.font,
                        palette.size - 1.,
                    )
                    .with_color(palette.muted)
                    .with_style(Properties::default().weight(Weight::Bold))
                    .finish(),
                );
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
        let content = Flex::column()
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
            )
            .with_child(renderer.render(&doc))
            .finish();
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
        let body = match Session::as_ref(app)
            .store()
            .and_then(|store| store.read().ok())
        {
            None => note("Sign in to search.", &palette),
            Some(store) => match &store.search {
                Some(search) => self.render_results(&store, search, &palette),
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
            SearchAction::MoreResults => {
                if let Some(search) = self.current(ctx) {
                    Session::as_ref(ctx).send(Command::SearchPosts {
                        terms: search.terms,
                        team: search.team,
                        page: search.pages,
                    });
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
