// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/workspace/view/left_panel.rs` @ 5bb7bcc6a (toolbelt header,
// button styling, resizable panel); the code is new.

//! The tool panel on the left: a toolbelt of six tabs (MatterLite.md §10.6) above the active
//! tab's content. History, Files and Search carry the shared search bar (§10.10).

use enum_iterator::{Sequence, all};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::theme::color::internal_colors;
use warpui::elements::{
    Align, ChildView, ConstrainedBox, Container, CrossAxisAlignment, DragBarSide, Flex,
    MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement, Resizable,
    ResizableStateHandle, Shrinkable, Text, resizable_state_handle,
};
use warpui::platform::Cursor;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::buttons::icon_button_with_color;
use crate::search_bar::{SearchBarEvent, SearchBarOptions, SearchBarView, ToggleGroup, ToggleSpec};
use crate::tab_bar::TabBadge;
use crate::{PANEL_HEADER_HEIGHT, WorkspaceAction};

const DEFAULT_WIDTH: f32 = 300.;
const MIN_WIDTH: f32 = 220.;
const MAX_WIDTH_RATIO: f32 = 0.6;
const TOOLBELT_BUTTON_SIZE: f32 = 24.;
const HEADER_PADDING_LEFT: f32 = 10.;
const HEADER_PADDING_RIGHT: f32 = 4.;
const CONTENT_PADDING: f32 = 12.;

/// The tool panel's tabs, in toolbelt order. `Alt+1…6` selects them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Sequence)]
pub enum ToolPanelTab {
    Chats,
    Activity,
    Channel,
    History,
    Files,
    Search,
}

impl ToolPanelTab {
    pub fn title(self) -> &'static str {
        match self {
            Self::Chats => "Chats",
            Self::Activity => "Activity",
            Self::Channel => "Channel",
            Self::History => "History",
            Self::Files => "Files",
            Self::Search => "Search",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Self::Chats => Icon::MessageChatSquare,
            Self::Activity => Icon::Bell,
            Self::Channel => Icon::Info,
            Self::History => Icon::History,
            Self::Files => Icon::Folder,
            Self::Search => Icon::Search,
        }
    }

    /// The name of the shortcut that shows or hides the tab (`keybindings.yaml`).
    pub fn binding_name(self) -> &'static str {
        match self {
            Self::Chats => "window:panel_chats",
            Self::Activity => "window:panel_activity",
            Self::Channel => "window:panel_channel",
            Self::History => "window:panel_history",
            Self::Files => "window:panel_files",
            Self::Search => "window:panel_search",
        }
    }

    /// The 1-based position used by the `Alt+N` shortcut.
    pub fn number(self) -> usize {
        all::<Self>()
            .position(|tab| tab == self)
            .expect("tab is in the sequence")
            + 1
    }

    /// The search bar of the tab's pane, if it has one. Toggle ids are the ones the panes will
    /// read with `SearchBarView::is_toggle_on`.
    fn search_bar_options(self) -> Option<SearchBarOptions> {
        let toggle = |id, icon, tooltip, on| ToggleSpec {
            id,
            icon,
            tooltip,
            on,
            shortcut: None,
        };
        let scopes = |toggles| ToggleGroup {
            toggles,
            keep_one_on: true,
        };
        let options = |toggles| ToggleGroup {
            toggles,
            keep_one_on: false,
        };
        match self {
            Self::Chats | Self::Activity | Self::Channel => None,
            Self::History => Some(SearchBarOptions {
                query_shortcuts: None,
                placeholder: "Search messages".into(),
                query_options: true,
                toggle_groups: vec![
                    scopes(vec![
                        toggle(
                            "messages",
                            Icon::MessageChatSquare,
                            "Match message text, authors and file names",
                            true,
                        ),
                        toggle(
                            "files",
                            Icon::Paperclip,
                            "Also match the content of downloaded files",
                            false,
                        ),
                    ]),
                    options(vec![toggle(
                        "filter_chat",
                        Icon::FilterFunnel,
                        "Show only matching messages in the chat",
                        false,
                    )]),
                ],
            }),
            Self::Files => Some(SearchBarOptions {
                query_shortcuts: None,
                placeholder: "Search files".into(),
                query_options: true,
                toggle_groups: vec![
                    scopes(vec![
                        toggle("names", Icon::File, "Match file names", true),
                        toggle(
                            "content",
                            Icon::TextBlock,
                            "Match the content of downloaded files",
                            false,
                        ),
                    ]),
                    options(vec![toggle(
                        "active_chat",
                        Icon::MessageChatSquare,
                        "Only files of the active chat",
                        false,
                    )]),
                ],
            }),
            // Server search is word-based: no regex or case options.
            Self::Search => Some(SearchBarOptions {
                query_shortcuts: None,
                placeholder: "Search messages and files on the server".into(),
                query_options: false,
                toggle_groups: Vec::new(),
            }),
        }
    }

    /// What the tab will hold; shown until the real pane is built.
    fn placeholder(self) -> &'static str {
        match self {
            Self::Chats => "Teams, channel categories, direct and group messages.",
            Self::Activity => "Threads, mentions, saved messages, drafts and scheduled posts.",
            Self::Channel => "Info, members, pinned messages and bookmarks of the active chat.",
            Self::History => "Messages of the active chat, grouped by date, with search.",
            Self::Files => "Every sent and received file, grouped by chat.",
            Self::Search => "Server-wide search in messages and files.",
        }
    }
}

/// The content of a tool panel tab, supplied by the app; it replaces the tab's placeholder
/// (and brings its own search bar, if any).
pub trait ToolPane {
    fn render(&self) -> Box<dyn Element>;
    /// Moves the focus into the pane (Alt+N, clicking the toolbelt).
    fn focus(&self, ctx: &mut ViewContext<ToolPanel>);
    /// Moves the focus into the pane from the workspace (as the tab content).
    fn focus_from(&self, ctx: &mut ViewContext<crate::Workspace>);
    fn has_focus(&self, app: &AppContext) -> bool;
}

/// A view as a tool pane; focusing it focuses the view, which moves the focus on in
/// `on_focus` if it wants.
pub struct ViewPane<V: View>(pub ViewHandle<V>);

impl<V: View> ToolPane for ViewPane<V> {
    fn render(&self) -> Box<dyn Element> {
        ChildView::new(&self.0).finish()
    }

    fn focus(&self, ctx: &mut ViewContext<ToolPanel>) {
        ctx.focus(&self.0);
    }

    fn focus_from(&self, ctx: &mut ViewContext<crate::Workspace>) {
        ctx.focus(&self.0);
    }

    fn has_focus(&self, app: &AppContext) -> bool {
        let window = self.0.window_id(app);
        app.focused_view_id(window).is_some_and(|focused| {
            focused == self.0.id() || app.check_view_or_child_focused(window, &self.0.id())
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub enum ToolPanelEvent {
    /// The user is done with the panel (Esc in an empty search field): focus the chat.
    ReturnFocus,
}

pub struct ToolPanel {
    active_tab: ToolPanelTab,
    panes: Vec<(ToolPanelTab, Box<dyn ToolPane>)>,
    search_bars: Vec<(ToolPanelTab, ViewHandle<SearchBarView>)>,
    button_mouse_states: Vec<(ToolPanelTab, MouseStateHandle)>,
    /// Marks on toolbelt buttons (Activity: unread threads and mentions).
    badges: Vec<(ToolPanelTab, TabBadge)>,
    close_mouse_state: MouseStateHandle,
    resizable_state: ResizableStateHandle,
}

impl ToolPanel {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        let search_bars = all::<ToolPanelTab>()
            .filter_map(|tab| {
                let options = tab.search_bar_options()?;
                let bar = ctx.add_typed_action_view(|ctx| SearchBarView::new(options, ctx));
                ctx.subscribe_to_view(&bar, |_, _, event, ctx| match event {
                    SearchBarEvent::Dismissed => ctx.emit(ToolPanelEvent::ReturnFocus),
                    // The placeholder content shows the query state.
                    _ => ctx.notify(),
                });
                Some((tab, bar))
            })
            .collect();
        Self {
            active_tab: ToolPanelTab::Chats,
            panes: Vec::new(),
            search_bars,
            button_mouse_states: all::<ToolPanelTab>()
                .map(|tab| (tab, MouseStateHandle::default()))
                .collect(),
            badges: Vec::new(),
            close_mouse_state: MouseStateHandle::default(),
            resizable_state: resizable_state_handle(DEFAULT_WIDTH),
        }
    }

    /// A mention count or an unread dot on a toolbelt button.
    pub fn set_badge(&mut self, tab: ToolPanelTab, badge: TabBadge, ctx: &mut ViewContext<Self>) {
        let old = self
            .badges
            .iter()
            .find(|(badge_tab, _)| *badge_tab == tab)
            .map(|(_, badge)| *badge)
            .unwrap_or(TabBadge::None);
        if old == badge {
            return;
        }
        self.badges.retain(|(badge_tab, _)| *badge_tab != tab);
        if badge != TabBadge::None {
            self.badges.push((tab, badge));
        }
        ctx.notify();
    }

    pub fn active_tab(&self) -> ToolPanelTab {
        self.active_tab
    }

    pub fn set_active_tab(&mut self, tab: ToolPanelTab, ctx: &mut ViewContext<Self>) {
        if self.active_tab != tab {
            self.active_tab = tab;
            // Read out to screen readers (M9 step 10c).
            if ctx.is_screen_reader_enabled().unwrap_or(false) {
                ctx.emit_a11y_content(
                    warpui::accessibility::AccessibilityContent::new_without_help(
                        format!("{} tab", tab.title()),
                        warpui::accessibility::WarpA11yRole::UserAction,
                    ),
                );
            }
            ctx.notify();
        }
    }

    /// Shows `pane` in `tab` instead of the placeholder; `None` brings the placeholder back.
    pub fn set_pane(
        &mut self,
        tab: ToolPanelTab,
        pane: Option<Box<dyn ToolPane>>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.panes.retain(|(pane_tab, _)| *pane_tab != tab);
        if let Some(pane) = pane {
            self.panes.push((tab, pane));
        }
        ctx.notify();
    }

    fn pane(&self, tab: ToolPanelTab) -> Option<&dyn ToolPane> {
        self.panes
            .iter()
            .find(|(pane_tab, _)| *pane_tab == tab)
            .map(|(_, pane)| pane.as_ref())
    }

    fn search_bar(&self, tab: ToolPanelTab) -> Option<&ViewHandle<SearchBarView>> {
        self.search_bars
            .iter()
            .find(|(bar_tab, _)| *bar_tab == tab)
            .map(|(_, bar)| bar)
    }

    /// Focuses the active tab's search field. Returns `false` if the tab has none.
    pub fn focus_search(&self, ctx: &mut ViewContext<Self>) -> bool {
        if let Some(pane) = self.pane(self.active_tab) {
            pane.focus(ctx);
            return true;
        }
        let Some(bar) = self.search_bar(self.active_tab).cloned() else {
            return false;
        };
        bar.update(ctx, |bar, ctx| bar.focus(ctx));
        true
    }

    /// Whether the keyboard focus is in the panel.
    pub fn has_focus(&self, ctx: &AppContext) -> bool {
        self.search_bars
            .iter()
            .any(|(_, bar)| bar.as_ref(ctx).is_focused(ctx))
            || self.panes.iter().any(|(_, pane)| pane.has_focus(ctx))
    }

    fn render_toolbelt_button(
        &self,
        tab: ToolPanelTab,
        mouse_state: MouseStateHandle,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let active = tab == self.active_tab;
        let icon_color = if active {
            theme.foreground()
        } else {
            theme.sub_text_color(theme.background())
        };
        // the keys as bound now (ReportedIssues.md UI-002)
        let tooltip = crate::tooltips::shortcut_tooltip(
            app,
            &format!("Show or hide the {} panel", tab.title()),
            tab.binding_name(),
        );
        let size = |styles: UiComponentStyles| UiComponentStyles {
            height: Some(TOOLBELT_BUTTON_SIZE),
            width: Some(TOOLBELT_BUTTON_SIZE),
            padding: Some(Coords::uniform(4.)),
            ..styles
        };
        let badge = self
            .badges
            .iter()
            .find(|(badge_tab, _)| *badge_tab == tab)
            .map(|(_, badge)| *badge);
        let button =
            icon_button_with_color(appearance, tab.icon(), active, mouse_state, icon_color)
                .with_tooltip(move || tooltip)
                .with_style(size(UiComponentStyles {
                    font_color: Some(icon_color.into_solid()),
                    ..Default::default()
                }))
                .with_active_styles(size(UiComponentStyles {
                    font_color: Some(icon_color.into_solid()),
                    background: Some(internal_colors::fg_overlay_3(theme).into()),
                    ..Default::default()
                }))
                .build()
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(WorkspaceAction::ShowToolPanelTab(tab));
                })
                .with_cursor(Cursor::PointingHand)
                .finish();
        let mark = match badge {
            Some(TabBadge::Mentions(count)) => {
                let chat = theme.chat();
                let label = if count > 99 {
                    "99+".to_owned()
                } else {
                    count.to_string()
                };
                Container::new(
                    Text::new_inline(label, appearance.ui_font_family(), 9.)
                        .with_color(chat.button_text)
                        .with_style(
                            warpui::fonts::Properties::default()
                                .weight(warpui::fonts::Weight::Bold),
                        )
                        .finish(),
                )
                .with_horizontal_padding(3.)
                .with_background_color(chat.button_bg)
                .with_corner_radius(warpui::elements::CornerRadius::with_all(
                    warpui::elements::Radius::Pixels(6.),
                ))
                .finish()
            }
            Some(TabBadge::Dot) => ConstrainedBox::new(
                Container::new(warpui::elements::Empty::new().finish())
                    .with_background_color(theme.chat().button_bg)
                    .with_corner_radius(warpui::elements::CornerRadius::with_all(
                        warpui::elements::Radius::Percentage(50.),
                    ))
                    .finish(),
            )
            .with_width(7.)
            .with_height(7.)
            .finish(),
            _ => return button,
        };
        let mut stack = warpui::elements::Stack::new().with_child(button);
        stack.add_positioned_child(
            mark,
            warpui::elements::OffsetPositioning::offset_from_parent(
                pathfinder_geometry::vector::vec2f(3., -2.),
                warpui::elements::ParentOffsetBounds::Unbounded,
                warpui::elements::ParentAnchor::TopRight,
                warpui::elements::ChildAnchor::TopRight,
            ),
        );
        stack.finish()
    }

    fn render_close_button(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let tooltip = crate::tooltips::shortcut_tooltip(
            app,
            "Close the tool panel",
            crate::keybindings::TOOL_PANEL,
        );
        icon_button_with_color(
            appearance,
            Icon::X,
            false,
            self.close_mouse_state.clone(),
            theme.sub_text_color(theme.background()),
        )
        .with_tooltip(move || tooltip)
        .build()
        .on_click(|ctx, _, _| ctx.dispatch_typed_action(WorkspaceAction::ToggleToolPanel))
        .with_cursor(Cursor::PointingHand)
        .finish()
    }

    fn render_placeholder(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(
                    Text::new_inline(self.active_tab.title().to_uppercase(), font, size - 1.)
                        .with_color(theme.sub_text_color(theme.background()).into_solid())
                        .finish(),
                )
                .with_margin_bottom(8.)
                .finish(),
            );
        let search_bar = self.search_bar(self.active_tab);
        if let Some(bar) = search_bar {
            column.add_child(
                Container::new(ChildView::new(bar).finish())
                    .with_margin_bottom(8.)
                    .finish(),
            );
        }
        column.add_child(
            Text::new(self.active_tab.placeholder().to_string(), font, size)
                .with_color(theme.hint_text_color(theme.background()).into_solid())
                .finish(),
        );
        if let Some(status) = search_bar.and_then(|bar| search_status(bar, app)) {
            column.add_child(
                Container::new(
                    Text::new(status, font, size - 1.)
                        .with_color(theme.sub_text_color(theme.background()).into_solid())
                        .finish(),
                )
                .with_margin_top(8.)
                .finish(),
            );
        }
        Container::new(column.finish())
            .with_uniform_padding(CONTENT_PADDING)
            .finish()
    }
}

/// What the pane would search for, e.g. `"deploy" · regex, case-sensitive · messages, files`;
/// `None` for an empty query. Shown until the panes do real searches.
fn search_status(bar: &ViewHandle<SearchBarView>, app: &AppContext) -> Option<String> {
    let bar = bar.as_ref(app);
    let query = bar.query(app);
    if query.is_empty() {
        return None;
    }
    let mut parts = vec![format!("\"{query}\"")];
    let kind = if bar.regex_enabled() { "regex" } else { "text" };
    let case = if bar.case_sensitive() {
        "case-sensitive"
    } else {
        "ignoring case"
    };
    parts.push(format!("{kind}, {case}"));
    let on = bar.toggles_on();
    if !on.is_empty() {
        parts.push(on.join(", "));
    }
    if bar.matcher(app).is_none() {
        parts.push("incomplete regex, not filtering".to_string());
    }
    Some(parts.join(" · "))
}

impl Entity for ToolPanel {
    type Event = ToolPanelEvent;
}

impl View for ToolPanel {
    fn ui_name() -> &'static str {
        "ToolPanel"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);

        let toolbelt = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.)
            .with_main_axis_size(MainAxisSize::Min)
            .with_children(
                self.button_mouse_states
                    .iter()
                    .map(|(tab, state)| self.render_toolbelt_button(*tab, state.clone(), app)),
            )
            .finish();

        let header = Container::new(
            ConstrainedBox::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(Shrinkable::new(1., toolbelt).finish())
                    .with_child(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(2.)
                            .with_child(self.render_close_button(app))
                            .finish(),
                    )
                    .finish(),
            )
            .with_height(PANEL_HEADER_HEIGHT)
            .finish(),
        )
        .with_padding_left(HEADER_PADDING_LEFT)
        .with_padding_right(HEADER_PADDING_RIGHT)
        .finish();

        let content = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(header)
            .with_child(
                Shrinkable::new(
                    1.,
                    match self.pane(self.active_tab) {
                        Some(pane) => pane.render(),
                        None => Align::new(self.render_placeholder(appearance, app))
                            .top_left()
                            .finish(),
                    },
                )
                .finish(),
            )
            .finish();

        Resizable::new(self.resizable_state.clone(), content)
            .with_dragbar_side(DragBarSide::Right)
            .on_resize(|ctx, _| ctx.notify())
            .with_bounds_callback(Box::new(|window_size| {
                (
                    MIN_WIDTH,
                    (window_size.x() * MAX_WIDTH_RATIO).max(MIN_WIDTH),
                )
            }))
            .finish()
    }
}

impl TypedActionView for ToolPanel {
    type Action = ();
}
