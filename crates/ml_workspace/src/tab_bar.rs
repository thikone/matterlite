// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/tab.rs` and the tab bar of `app/src/workspace/view.rs`
// (`render_tab_bar_contents`, `render_tab_bar_icon_button`) @ 5bb7bcc6a (the `NewTabStyling`
// look: overlay fills, 1-px dividers, the close button over the tab's right end on hover, the
// hover-fixed tab width, the tools panel button); the code is new.

//! The chat tab bar across the top of the window (MatterLite.md §10.7). The app supplies the
//! tabs ([`TabSpec`]); the bar draws them and reports clicks as workspace actions.

use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::theme::Fill as ThemeFill;
use warp_core::ui::theme::color::internal_colors;
use warpui::color::ColorU;
use warpui::elements::{
    Align, Border, ChildAnchor, ChildView, ConstrainedBox, Container, CornerRadius,
    CrossAxisAlignment, DispatchEventResult, Empty, EventHandler, Expanded, Fill, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, MouseStateHandle, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Radius, SavePosition, Shrinkable, Stack, Text,
};
use warpui::elements::{DragAxis, Draggable, DraggableState};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::ui_components::components::{UiComponent, UiComponentStyles};
use warpui::{AppContext, Element, ViewHandle};

use crate::buttons::icon_button_with_color;
use crate::keybindings;
use crate::{TAB_BAR_HEIGHT, WorkspaceAction};

const TAB_MIN_WIDTH: f32 = 90.;
const TAB_MAX_WIDTH: f32 = 220.;
const PINNED_TAB_MAX_WIDTH: f32 = 150.;
/// Warp's padding either side of a tab's title (equal, so the title stays centred).
const TAB_CONTENT_PADDING: f32 = 8.;
/// A pinned tab's padding: room for the pin at the right, mirrored at the left.
const PINNED_TAB_CONTENT_PADDING: f32 = 26.;
/// Before the first item of the bar (Warp's `compute_tab_bar_left_padding`).
const TAB_BAR_LEADING: f32 = 16.;
/// Between the tab bar's icon buttons (Warp's `TAB_BAR_ICON_PADDING`).
const TAB_BAR_ICON_PADDING: f32 = 4.;
const TAB_BAR_PADDING_RIGHT: f32 = 8.;
const CLOSE_BUTTON_WIDTH: f32 = 20.;
/// The close button's distance from the tab's right edge.
const CLOSE_BUTTON_INSET: f32 = 6.;
/// The close button's fill over the title, in percent of `surface_3`.
const CLOSE_BUTTON_OPACITY: u8 = 60;

/// The shortcuts the tab bar's tooltips and menus show, as bound now (`keybindings.yaml`).
#[derive(Default)]
pub(crate) struct ShortcutLabels {
    pub switcher: Option<String>,
    pub tool_panel: Option<String>,
    pub settings: Option<String>,
    pub themes: Option<String>,
    /// Showing the account at each position in the account menu.
    pub accounts: [Option<String>; 9],
}

impl ShortcutLabels {
    pub fn new(app: &AppContext) -> Self {
        Self {
            switcher: keybindings::label(app, keybindings::SWITCHER),
            tool_panel: keybindings::label(app, keybindings::TOOL_PANEL),
            settings: keybindings::label(app, keybindings::SETTINGS),
            themes: keybindings::label(app, keybindings::THEMES),
            accounts: keybindings::SHOW_ACCOUNT.map(|name| keybindings::label(app, name)),
        }
    }
}

pub(crate) fn tab_position_id(index: usize) -> String {
    format!("ml_workspace:tab:{index}")
}
const SETTINGS_TAB_POSITION_ID: &str = "ml_workspace:tab:settings";
const LEADING_SIZE: f32 = 13.;

/// What a tab shows; supplied by the app.
#[derive(Clone, Debug, PartialEq)]
pub struct TabSpec {
    pub title: String,
    pub leading: TabLeading,
    pub badge: TabBadge,
    /// Drawn bold.
    pub unread: bool,
    pub pinned: bool,
    /// Someone is typing in the chat: "typing…" after the title.
    pub typing: bool,
    /// Shown under the tab after a moment (M9 step 8a); empty: the title.
    pub tooltip: String,
}

impl TabSpec {
    /// The tooltip, or the title when there is none.
    pub fn tooltip_or_title(&self) -> &str {
        if self.tooltip.is_empty() {
            &self.title
        } else {
            &self.tooltip
        }
    }
}

/// The mark left of the title.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TabLeading {
    None,
    Icon(Icon),
    /// A status dot; hollow when not `filled`.
    Status {
        color: ColorU,
        filled: bool,
    },
    /// A small box with a number (a group chat's member count).
    Count(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabBadge {
    None,
    /// Unread messages without mentions.
    Dot,
    Mentions(i64),
}

/// One chat tab. Its mouse and drag states live here so hover and a drag survive re-renders
/// (and move with the tab when it moves).
pub struct ChatTab {
    pub spec: TabSpec,
    pub(crate) mouse_state: MouseStateHandle,
    pub(crate) close_mouse_state: MouseStateHandle,
    pub(crate) draggable_state: DraggableState,
    /// Hovered a moment: the tab's tooltip.
    pub(crate) tooltip_mouse_state: MouseStateHandle,
}

impl ChatTab {
    pub fn new(spec: TabSpec) -> Self {
        Self {
            spec,
            mouse_state: MouseStateHandle::default(),
            close_mouse_state: MouseStateHandle::default(),
            draggable_state: DraggableState::default(),
            tooltip_mouse_state: MouseStateHandle::default(),
        }
    }
}

/// The right-click menu of a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabMenuItem {
    TogglePin,
    /// A name of the tab's own (M9 step 8b).
    Rename,
    /// One place left or right, within the tab's group (M9 step 8a).
    MoveLeft,
    MoveRight,
    Close,
    CloseOthers,
    CloseToRight,
    Reopen,
    /// The active tab's panes (M9 step 9b): split the focused pane, which asks for the chat.
    SplitRight,
    SplitDown,
    /// The focused pane fills the tab, or all panes show again.
    ToggleMaximize,
    /// The focused pane to a tab of its own.
    MovePaneOut,
    ClosePane,
    /// Another tab's chat into a pane beside the active tab's focused pane.
    OpenBeside,
}

#[derive(Default)]
pub(crate) struct TabMenu {
    pub index: usize,
    pub mouse_states: [MouseStateHandle; 14],
}

/// Which of the menu's moves and closes apply to its tab.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TabMenuOptions {
    pub pinned: bool,
    pub left: bool,
    pub right: bool,
    /// Unpinned tabs right of it, to close.
    pub tabs_right: bool,
    /// The tab is the one shown (its panes can split); split; its focused pane maximized.
    pub active: bool,
    pub split: bool,
    pub maximized: bool,
    /// Another chat tab is shown, beside which this tab's chat can open.
    pub beside: bool,
}

/// The signed-in account, shown at the right end of the tab bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountBadge {
    /// One or two letters (the user's initials).
    pub initials: String,
    pub tooltip: String,
    pub status: ConnectionStatus,
    /// The other signed-in accounts' unread mark, drawn at the button's top right (M8 step
    /// 2c).
    pub others: AccountMark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionStatus {
    Online,
    Connecting,
    Offline,
}

/// One signed-in account in the account menu (M8 step 2b).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountEntry {
    /// One or two letters (the user's initials).
    pub initials: String,
    /// The user, as `@alice`.
    pub name: String,
    /// The server, without its scheme.
    pub server: String,
    pub mark: AccountMark,
    /// The account shown in the window.
    pub current: bool,
}

/// An account's unread mark in the account menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AccountMark {
    #[default]
    None,
    /// Unread messages, no mentions.
    Dot,
    /// Mentions.
    Count(u32),
}

/// What the account menu offers besides the accounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountMenuItem {
    /// Show the account at this index of the menu's entries.
    Account(usize),
    Add,
    Details,
}

/// The open account menu: the accounts, then "Add an account…" and "Account details…".
pub(crate) struct AccountMenu {
    pub entries: Vec<AccountEntry>,
    pub entry_states: Vec<MouseStateHandle>,
    pub add_state: MouseStateHandle,
    pub details_state: MouseStateHandle,
}

impl AccountMenu {
    pub fn new(entries: Vec<AccountEntry>) -> Self {
        Self {
            entry_states: entries
                .iter()
                .map(|_| MouseStateHandle::default())
                .collect(),
            entries,
            add_state: MouseStateHandle::default(),
            details_state: MouseStateHandle::default(),
        }
    }
}

/// What the settings menu (the ⚙ button) offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsMenuItem {
    /// Open the Settings tab.
    Settings,
    /// Open or close the theme chooser.
    Themes,
    /// Open the Settings tab on its Keyboard shortcuts page.
    Shortcuts,
}

/// The open settings menu: its three items, then the zoom row's −, level and +.
#[derive(Default)]
pub(crate) struct SettingsMenu {
    pub states: [MouseStateHandle; 3],
    pub zoom_states: [MouseStateHandle; 3],
}

/// Where a tab's clicks go: a chat tab by its index, or the Settings tab.
struct TabTarget {
    position_id: String,
    activate: WorkspaceAction,
    close: WorkspaceAction,
    /// The right-click menu; the Settings tab has none.
    menu: Option<WorkspaceAction>,
    /// A double click renames the tab; not the Settings tab.
    rename: Option<WorkspaceAction>,
    /// The tab is the last one, so no tab slides into its place when it closes.
    is_last: bool,
}

const ACCOUNT_BUTTON_SIZE: f32 = 22.;
const ACCOUNT_MENU_WIDTH: f32 = 300.;
const STATUS_DOT_SIZE: f32 = 8.;

/// Everything the tab bar draws; the workspace fills it in each render.
pub(crate) struct TabBar<'a> {
    pub tabs: &'a [ChatTab],
    pub active: Option<usize>,
    /// The open tab menu, and what it offers.
    pub menu: Option<(&'a TabMenu, TabMenuOptions)>,
    /// While the pointer is on a tab's close button, the tabs of its kind (pinned or not) keep
    /// that tab's width, so after a close the next tab's button slides under the pointer
    /// (Warp's `hover_fixed_width`). Pinned tabs are narrower and grouped on the left, so the
    /// other kind keeps its own sizing.
    pub fixed_tab_width: Option<(f32, bool)>,
    pub tool_panel_open: bool,
    pub tool_panel_mouse_state: &'a MouseStateHandle,
    pub new_tab_mouse_state: &'a MouseStateHandle,
    /// The Settings tab after the chat tabs, and whether it is the one shown.
    pub settings_tab: Option<(&'a ChatTab, bool)>,
    pub settings_mouse_state: &'a MouseStateHandle,
    /// The settings menu, open under the ⚙ button.
    pub settings_menu: Option<&'a SettingsMenu>,
    /// The zoom level in percent, for the settings menu.
    pub zoom: u16,
    /// The shortcuts the tooltips and menus show.
    pub keys: &'a ShortcutLabels,
    pub account: Option<(&'a AccountBadge, &'a MouseStateHandle)>,
    /// The account menu, open under the account button.
    pub account_menu: Option<&'a AccountMenu>,
    /// The window's buttons, drawn at the right end (Windows, Linux).
    pub window_buttons: Option<Box<dyn Element>>,
    /// Leave room at the left for the native macOS buttons.
    pub macos_buttons: bool,
    /// The close button at the tab's left end (`tabs.close_button_position`, M9 step 8b).
    pub close_left: bool,
    /// Unread marks, mention counts and "typing…" on the tabs (`tabs.show_indicators`).
    pub indicators: bool,
    /// The tab being renamed, and its field.
    pub rename: Option<(usize, &'a ViewHandle<ml_editor::EditorView>)>,
}

/// How the tabs look, from the tab settings.
#[derive(Clone, Copy)]
struct TabLook {
    close_left: bool,
    indicators: bool,
    /// No tooltips while a tab's menu is open: they would cover it.
    tooltips: bool,
}

/// A tab bar icon button as Warp draws one: sub-text colour, main-text colour and a fill while
/// `active`, and a tooltip with the shortcut under the label.
fn tab_bar_icon_button(
    appearance: &Appearance,
    icon: Icon,
    mouse_state: &MouseStateHandle,
    active: bool,
    // No label, no tooltip: e.g. while the button's menu is open, which the tooltip would
    // cover.
    label: Option<&str>,
    shortcut: Option<&str>,
    action: WorkspaceAction,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let color = if active {
        theme.main_text_color(theme.background())
    } else {
        theme.sub_text_color(theme.background())
    };
    let tooltip = label.map(|label| match shortcut {
        Some(shortcut) => appearance
            .ui_builder()
            .tool_tip_with_sublabel(label.to_owned(), shortcut.to_owned())
            .build()
            .finish(),
        None => appearance
            .ui_builder()
            .tool_tip(label.to_owned())
            .build()
            .finish(),
    });
    let mut button = icon_button_with_color(appearance, icon, active, mouse_state.clone(), color);
    if active {
        button = button.with_active_styles(
            UiComponentStyles::default()
                .set_background(internal_colors::fg_overlay_3(theme).into()),
        );
    }
    if let Some(tooltip) = tooltip {
        button = button.with_tooltip(move || tooltip);
    }
    button
        .build()
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action))
        .with_cursor(Cursor::PointingHand)
        .finish()
}

pub(crate) fn render_tab_bar(bar: TabBar, appearance: &Appearance) -> Box<dyn Element> {
    let TabBar {
        tabs,
        active,
        menu,
        fixed_tab_width,
        tool_panel_open,
        tool_panel_mouse_state,
        new_tab_mouse_state,
        settings_tab,
        settings_mouse_state,
        settings_menu,
        zoom,
        keys,
        account,
        account_menu,
        window_buttons,
        macos_buttons,
        close_left,
        indicators,
        rename,
    } = bar;
    let look = TabLook {
        close_left,
        indicators,
        tooltips: menu.is_none(),
    };
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    let last = (tabs.len() + usize::from(settings_tab.is_some())).saturating_sub(1);
    for (index, tab) in tabs.iter().enumerate() {
        let target = TabTarget {
            position_id: tab_position_id(index),
            activate: WorkspaceAction::ActivateTab(index),
            close: WorkspaceAction::CloseTab(index),
            menu: Some(WorkspaceAction::OpenTabMenu(index)),
            rename: Some(WorkspaceAction::StartRename(index)),
            is_last: index == last,
        };
        let renaming = rename
            .filter(|(at, _)| *at == index)
            .map(|(_, editor)| ChildView::new(editor).finish());
        let is_renaming = renaming.is_some();
        let mut element = render_tab(
            tab,
            &target,
            Some(index) == active,
            index == 0,
            look,
            renaming,
            appearance,
        );
        if let Some((menu, options)) = menu.filter(|(menu, _)| menu.index == index) {
            let mut stack = Stack::new().with_child(element);
            stack.add_positioned_overlay_child(
                render_tab_menu(menu, options, appearance),
                OffsetPositioning::offset_from_parent(
                    vec2f(0., 2.),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::BottomLeft,
                    ChildAnchor::TopLeft,
                ),
            );
            element = stack.finish();
        }
        let sized = match fixed_tab_width {
            Some((width, pinned)) if pinned == tab.spec.pinned => {
                ConstrainedBox::new(element).with_width(width)
            }
            _ => ConstrainedBox::new(element)
                .with_min_width(TAB_MIN_WIDTH)
                .with_max_width(if tab.spec.pinned {
                    PINNED_TAB_MAX_WIDTH
                } else {
                    TAB_MAX_WIDTH
                }),
        };
        // Dragged sideways, the tab swaps places with its neighbours as it passes their
        // middle (M9 step 8a, as Warp's tabs). Not while its name is edited, so the pointer
        // selects text.
        if is_renaming {
            row.add_child(
                Shrinkable::new(
                    1.,
                    SavePosition::new(sized.finish(), &target.position_id).finish(),
                )
                .finish(),
            );
            continue;
        }
        let draggable = Draggable::new(tab.draggable_state.clone(), sized.finish())
            .with_drag_axis(DragAxis::HorizontalOnly)
            .on_drag(move |ctx, _, rect, _| {
                ctx.dispatch_typed_action(WorkspaceAction::DragTab { index, rect })
            })
            .on_drop(|ctx, _, _, _| ctx.dispatch_typed_action(WorkspaceAction::DropTab))
            .finish();
        row.add_child(
            Shrinkable::new(
                1.,
                SavePosition::new(draggable, &target.position_id).finish(),
            )
            .finish(),
        );
    }
    if let Some((tab, shown)) = settings_tab {
        let target = TabTarget {
            position_id: SETTINGS_TAB_POSITION_ID.to_owned(),
            activate: WorkspaceAction::ShowSettingsTab,
            close: WorkspaceAction::CloseSettingsTab,
            menu: None,
            rename: None,
            is_last: true,
        };
        let element = SavePosition::new(
            render_tab(tab, &target, shown, tabs.is_empty(), look, None, appearance),
            &target.position_id,
        )
        .finish();
        let sized = match fixed_tab_width {
            Some((width, false)) => ConstrainedBox::new(element).with_width(width),
            _ => ConstrainedBox::new(element)
                .with_min_width(TAB_MIN_WIDTH)
                .with_max_width(PINNED_TAB_MAX_WIDTH),
        };
        row.add_child(Shrinkable::new(1., sized.finish()).finish());
    }

    let tool_panel_button = tab_bar_icon_button(
        appearance,
        Icon::Menu,
        tool_panel_mouse_state,
        tool_panel_open,
        Some("Tools panel"),
        keys.tool_panel.as_deref(),
        WorkspaceAction::ToggleToolPanel,
    );
    let new_tab_button = tab_bar_icon_button(
        appearance,
        Icon::Plus,
        new_tab_mouse_state,
        false,
        Some("Open a chat"),
        keys.switcher.as_deref(),
        WorkspaceAction::NewTab,
    );

    let mut bar = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            Container::new(tool_panel_button)
                .with_margin_left(TAB_BAR_ICON_PADDING)
                .with_margin_right(8.)
                .finish(),
        )
        .with_child(Shrinkable::new(1., row.finish()).finish())
        .with_child(
            Container::new(new_tab_button)
                .with_margin_left(TAB_BAR_ICON_PADDING)
                .finish(),
        );
    if let Some((badge, mouse_state)) = account {
        let mut button = render_account_button(badge, mouse_state, appearance);
        if let Some(menu) = account_menu {
            let mut stack = Stack::new().with_child(button);
            stack.add_positioned_overlay_child(
                render_account_menu(menu, keys, mouse_state, appearance),
                OffsetPositioning::offset_from_parent(
                    vec2f(0., 6.),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::BottomRight,
                    ChildAnchor::TopRight,
                ),
            );
            button = stack.finish();
        }
        bar.add_child(Container::new(button).with_margin_left(8.).finish());
    }
    let mut settings_button = tab_bar_icon_button(
        appearance,
        Icon::Settings,
        settings_mouse_state,
        settings_menu.is_some(),
        settings_menu.is_none().then_some("Settings and themes"),
        None,
        WorkspaceAction::OpenSettingsMenu,
    );
    if let Some(menu) = settings_menu {
        let mut stack = Stack::new().with_child(settings_button);
        stack.add_positioned_overlay_child(
            render_settings_menu(menu, zoom, keys, settings_mouse_state, appearance),
            OffsetPositioning::offset_from_parent(
                vec2f(0., 6.),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::BottomRight,
                ChildAnchor::TopRight,
            ),
        );
        settings_button = stack.finish();
    }
    bar.add_child(
        Container::new(settings_button)
            .with_margin_left(TAB_BAR_ICON_PADDING + 2.)
            .finish(),
    );
    let bar = bar.finish();

    let padding_left = if macos_buttons {
        crate::window_controls::MACOS_BUTTONS_WIDTH + TAB_BAR_LEADING
    } else {
        TAB_BAR_LEADING
    };
    let bar = Container::new(
        ConstrainedBox::new(bar)
            .with_height(TAB_BAR_HEIGHT)
            .finish(),
    )
    .with_padding_left(padding_left)
    .with_padding_right(TAB_BAR_PADDING_RIGHT)
    .finish();
    // The window buttons sit flush with the window's right edge, like the OS's own.
    let row = match window_buttons {
        Some(buttons) => Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(Shrinkable::new(1., bar).finish())
            .with_child(buttons)
            .finish(),
        None => bar,
    };
    // The mouse's back and forward buttons go to the previous and next tab, as in Warp.
    let row = EventHandler::new(row)
        .on_back_mouse_down(|ctx, _, _| {
            ctx.dispatch_typed_action(WorkspaceAction::ActivatePrevTab);
            DispatchEventResult::StopPropagation
        })
        .on_forward_mouse_down(|ctx, _, _| {
            ctx.dispatch_typed_action(WorkspaceAction::ActivateNextTab);
            DispatchEventResult::StopPropagation
        })
        .finish();
    let theme = appearance.theme();
    Container::new(row)
        .with_border(Border::bottom(1.).with_border_fill(internal_colors::fg_overlay_3(theme)))
        .finish()
}

/// The close button laid over the tab's right end while the tab is hovered. Its translucent
/// fill keeps a long title readable under it. Hovering it fixes the tabs' width
/// (`TabHoverWidthStart`) until the pointer leaves it.
fn render_close_button(
    tab: &ChatTab,
    target: &TabTarget,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let pinned = tab.spec.pinned;
    let surface = theme.surface_3().into_solid();
    let mut translucent = surface;
    translucent.a = (u16::from(surface.a) * u16::from(CLOSE_BUTTON_OPACITY) / 100) as u8;
    let styles = |color| {
        UiComponentStyles::default()
            .set_background(Fill::Solid(color))
            .set_border_radius(CornerRadius::with_all(Radius::Pixels(2.)))
    };
    icon_button_with_color(
        appearance,
        Icon::X,
        false,
        tab.close_mouse_state.clone(),
        theme.sub_text_color(theme.background()),
    )
    .with_style(styles(translucent))
    .with_hovered_styles(styles(surface))
    .with_active_styles(styles(surface))
    .build()
    .on_hover({
        let position_id = target.position_id.clone();
        move |hovered, ctx, _, _| {
            if hovered {
                if let Some(rect) = ctx.element_position_by_id(&position_id) {
                    ctx.dispatch_typed_action(WorkspaceAction::TabHoverWidthStart {
                        width: rect.width(),
                        pinned,
                    });
                }
            } else {
                ctx.dispatch_typed_action(WorkspaceAction::TabHoverWidthEnd);
            }
        }
    })
    .on_click({
        let (is_last, close) = (target.is_last, target.close);
        move |ctx, _, _| {
            // No tab slides into the last tab's place, so the others may grow at once.
            if is_last {
                ctx.dispatch_typed_action(WorkspaceAction::TabHoverWidthEnd);
            }
            ctx.dispatch_typed_action(close)
        }
    })
    .with_cursor(Cursor::PointingHand)
    .finish()
}

fn render_tab(
    tab: &ChatTab,
    target: &TabTarget,
    is_active: bool,
    is_first: bool,
    look: TabLook,
    // The name field in place of the title while the tab is renamed.
    rename: Option<Box<dyn Element>>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme().clone();
    let chat = theme.chat();
    let font = appearance.ui_font_family();
    let font_size = appearance.ui_font_size();
    let mut spec = tab.spec.clone();
    if !look.indicators {
        spec.badge = TabBadge::None;
        spec.unread = false;
        spec.typing = false;
    }
    let close_button = render_close_button(tab, target, appearance);

    let hoverable = Hoverable::new(tab.mouse_state.clone(), move |mouse_state| {
        let is_hovered = mouse_state.is_hovered();
        let background: Fill = if is_active {
            internal_colors::fg_overlay_2(&theme).into()
        } else if is_hovered {
            internal_colors::fg_overlay_1(&theme).into()
        } else {
            Fill::None
        };
        let text_color = if is_active || spec.unread {
            theme.main_text_color(theme.background())
        } else {
            theme.sub_text_color(theme.background())
        }
        .into_solid();
        let sub_color = theme.sub_text_color(theme.background()).into_solid();

        let mut content = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        if let Some(leading) = render_leading(spec.leading, text_color, font) {
            content.add_child(Container::new(leading).with_margin_right(6.).finish());
        }
        let title = match rename {
            // As high as a line, so the text sits in the middle of the tab.
            Some(field) => ConstrainedBox::new(
                Container::new(field)
                    .with_horizontal_padding(4.)
                    .with_vertical_padding(1.)
                    .with_border(Border::all(1.).with_border_fill(theme.accent()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
                    .finish(),
            )
            .with_height((font_size * 1.6).round())
            .finish(),
            None => Text::new_inline(spec.title.clone(), font, font_size)
                .with_color(text_color)
                .with_style(Properties::default().weight(if spec.unread {
                    Weight::Bold
                } else {
                    Weight::Normal
                }))
                .finish(),
        };
        content.add_child(Shrinkable::new(1., title).finish());
        if spec.typing {
            content.add_child(
                Container::new(
                    Text::new_inline("typing…", font, font_size - 2.)
                        .with_color(sub_color)
                        .with_style(Properties::default().style(warpui::fonts::Style::Italic))
                        .finish(),
                )
                .with_margin_left(6.)
                .finish(),
            );
        }
        match spec.badge {
            TabBadge::Mentions(count) => {
                let label = if count > 99 {
                    "99+".to_owned()
                } else {
                    count.to_string()
                };
                content.add_child(
                    Container::new(
                        Text::new_inline(label, font, font_size - 2.)
                            .with_color(chat.button_text)
                            .with_style(Properties::default().weight(Weight::Bold))
                            .finish(),
                    )
                    .with_margin_left(6.)
                    .with_horizontal_padding(5.)
                    .with_background_color(chat.button_bg)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.)))
                    .finish(),
                );
            }
            TabBadge::Dot => content.add_child(
                Container::new(dot(text_color, 6.))
                    .with_margin_left(6.)
                    .finish(),
            ),
            TabBadge::None => {}
        }
        // As in Warp, the title is centred in the whole tab and the close button is laid over
        // the tab's right end while the pointer is on the tab. A pinned tab shows a pin there,
        // which turns into the close button under the pointer.
        let padding = if spec.pinned {
            PINNED_TAB_CONTENT_PADDING
        } else {
            TAB_CONTENT_PADDING
        };
        let mut stack = Stack::new().with_child(
            Container::new(content.finish())
                .with_horizontal_padding(padding)
                .with_vertical_padding(2.)
                .finish(),
        );
        let slot = if is_hovered {
            Some(close_button)
        } else if spec.pinned {
            Some(
                Align::new(
                    ConstrainedBox::new(
                        Icon::Pin
                            .to_warpui_icon(ThemeFill::Solid(sub_color))
                            .finish(),
                    )
                    .with_width(12.)
                    .with_height(12.)
                    .finish(),
                )
                .finish(),
            )
        } else {
            None
        };
        if let Some(slot) = slot {
            let (offset, parent, child) = if look.close_left {
                (
                    CLOSE_BUTTON_INSET,
                    ParentAnchor::MiddleLeft,
                    ChildAnchor::MiddleLeft,
                )
            } else {
                (
                    -CLOSE_BUTTON_INSET,
                    ParentAnchor::MiddleRight,
                    ChildAnchor::MiddleRight,
                )
            };
            stack.add_positioned_child(
                ConstrainedBox::new(slot)
                    .with_width(CLOSE_BUTTON_WIDTH)
                    .with_height(CLOSE_BUTTON_WIDTH)
                    .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(offset, 0.),
                    ParentOffsetBounds::ParentByPosition,
                    parent,
                    child,
                ),
            );
        }

        let border = if is_active {
            internal_colors::fg_overlay_4(&theme)
        } else {
            internal_colors::fg_overlay_3(&theme)
        };
        Container::new(stack.finish())
            .with_background(background)
            .with_border(
                Border::all(1.)
                    // Only the first tab has a left divider, so neighbours don't double up.
                    .with_sides(false, is_first, false, true)
                    .with_border_fill(border),
            )
            .finish()
    })
    // A click on the close button must not also activate the tab that takes its place.
    .with_defer_events_to_children()
    .on_click({
        let activate = target.activate;
        move |ctx, _, _| ctx.dispatch_typed_action(activate)
    })
    .on_middle_click({
        let close = target.close;
        move |ctx, _, _| ctx.dispatch_typed_action(close)
    });
    let hoverable = match target.menu {
        Some(menu) => hoverable.on_right_click(move |ctx, _, _| ctx.dispatch_typed_action(menu)),
        None => hoverable,
    };
    let hoverable = match target.rename {
        Some(rename) => {
            hoverable.on_double_click(move |ctx, _, _| ctx.dispatch_typed_action(rename))
        }
        None => hoverable,
    };
    let tab_element = hoverable.with_cursor(Cursor::PointingHand).finish();
    // After a moment on the tab, its whole title under it (M9 step 8a): a long one is cut
    // short in the tab. Not while the tab is dragged.
    let title = if tab.spec.tooltip.is_empty() {
        tab.spec.title.clone()
    } else {
        tab.spec.tooltip.clone()
    };
    let dragging = tab.draggable_state.is_dragging();
    let tooltips = look.tooltips;
    let tooltip = appearance.ui_builder().tool_tip(title).build().finish();
    Hoverable::new(tab.tooltip_mouse_state.clone(), move |state| {
        if !state.is_hovered() || dragging || !tooltips {
            return tab_element;
        }
        let mut stack = Stack::new().with_child(tab_element);
        stack.add_positioned_overlay_child(
            tooltip,
            OffsetPositioning::offset_from_parent(
                vec2f(0., 4.),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::BottomLeft,
                ChildAnchor::TopLeft,
            ),
        );
        stack.finish()
    })
    .with_hover_in_delay(TOOLTIP_DELAY)
    .finish()
}

/// How long the pointer rests on a tab before its tooltip shows.
const TOOLTIP_DELAY: std::time::Duration = std::time::Duration::from_millis(700);

fn render_leading(
    leading: TabLeading,
    text_color: ColorU,
    font: warpui::fonts::FamilyId,
) -> Option<Box<dyn Element>> {
    Some(match leading {
        TabLeading::None => return None,
        TabLeading::Icon(icon) => {
            ConstrainedBox::new(icon.to_warpui_icon(ThemeFill::Solid(text_color)).finish())
                .with_width(LEADING_SIZE)
                .with_height(LEADING_SIZE)
                .finish()
        }
        TabLeading::Status { color, filled } => {
            let mut container = Container::new(Empty::new().finish())
                .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)));
            container = if filled {
                container.with_background_color(color)
            } else {
                container.with_border(Border::all(1.5).with_border_color(color))
            };
            ConstrainedBox::new(container.finish())
                .with_width(9.)
                .with_height(9.)
                .finish()
        }
        TabLeading::Count(count) => {
            let mut faded = text_color;
            faded.a /= 5;
            ConstrainedBox::new(
                Container::new(
                    Align::new(
                        Text::new_inline(count.to_string(), font, 9.)
                            .with_color(text_color)
                            .with_style(Properties::default().weight(Weight::Bold))
                            .finish(),
                    )
                    .finish(),
                )
                .with_background_color(faded)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)))
                .finish(),
            )
            .with_width(LEADING_SIZE)
            .with_height(LEADING_SIZE)
            .finish()
        }
    })
}

fn dot(color: ColorU, size: f32) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

fn render_tab_menu(
    menu: &TabMenu,
    options: TabMenuOptions,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.surface_1();
    let text = theme.main_text_color(background).into_solid();
    let hover = theme.surface_2();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let index = menu.index;
    // Warp's tab menu, without what doesn't apply to the tab.
    let items = [
        (
            TabMenuItem::TogglePin,
            if options.pinned {
                "Unpin tab"
            } else {
                "Pin tab"
            },
            true,
        ),
        (TabMenuItem::Rename, "Rename tab", true),
        (TabMenuItem::MoveLeft, "Move tab left", options.left),
        (TabMenuItem::MoveRight, "Move tab right", options.right),
        (
            TabMenuItem::SplitRight,
            "Split pane right\u{2026}",
            options.active,
        ),
        (
            TabMenuItem::SplitDown,
            "Split pane down\u{2026}",
            options.active,
        ),
        (
            TabMenuItem::ToggleMaximize,
            if options.maximized {
                "Show all panes"
            } else {
                "Maximize pane"
            },
            options.active && options.split,
        ),
        (
            TabMenuItem::MovePaneOut,
            "Move pane to new tab",
            options.active && options.split,
        ),
        (
            TabMenuItem::ClosePane,
            "Close pane",
            options.active && options.split,
        ),
        (
            TabMenuItem::OpenBeside,
            "Open beside the active tab",
            options.beside,
        ),
        (TabMenuItem::Close, "Close tab", true),
        (TabMenuItem::CloseOthers, "Close other tabs", true),
        (
            TabMenuItem::CloseToRight,
            "Close tabs to the right",
            options.tabs_right,
        ),
        (TabMenuItem::Reopen, "Reopen closed tab", true),
    ]
    .into_iter()
    .filter(|(_, _, offered)| *offered)
    .map(|(item, label, _)| (item, label));
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for ((item, label), mouse_state) in items.zip(&menu.mouse_states) {
        column.add_child(
            Hoverable::new(mouse_state.clone(), move |state| {
                let mut container = Container::new(
                    Text::new_inline(label.to_owned(), font, size)
                        .with_color(text)
                        .finish(),
                )
                .with_horizontal_padding(12.)
                .with_vertical_padding(6.);
                if state.is_hovered() {
                    container = container.with_background(hover);
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(WorkspaceAction::TabMenu { index, item })
            })
            .finish(),
        );
    }
    let menu = Container::new(
        ConstrainedBox::new(column.finish())
            .with_width(180.)
            .finish(),
    )
    .with_vertical_padding(4.)
    .with_background(background)
    .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
    .finish();
    warpui::elements::Dismiss::new(menu)
        .on_dismiss(|ctx, _| ctx.dispatch_typed_action(WorkspaceAction::CloseTabMenu))
        .finish()
}

/// The settings menu under the ⚙ button: the Settings tab and the theme chooser, with their
/// shortcuts.
fn render_settings_menu(
    menu: &SettingsMenu,
    zoom: u16,
    keys: &ShortcutLabels,
    button: &MouseStateHandle,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.surface_1();
    let main = theme.main_text_color(background).into_solid();
    let sub = theme.sub_text_color(background).into_solid();
    let hover = theme.surface_2();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let items = [
        (
            SettingsMenuItem::Settings,
            "Settings",
            keys.settings.clone().unwrap_or_default(),
        ),
        (
            SettingsMenuItem::Themes,
            "Themes",
            keys.themes.clone().unwrap_or_default(),
        ),
        (
            SettingsMenuItem::Shortcuts,
            "Keyboard shortcuts",
            String::new(),
        ),
    ];
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for ((item, label, shortcut), mouse_state) in items.into_iter().zip(&menu.states) {
        column.add_child(
            Hoverable::new(mouse_state.clone(), move |state| {
                let row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(16.)
                    .with_child(
                        Expanded::new(
                            1.,
                            Text::new_inline(label.to_owned(), font, size)
                                .with_color(main)
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(
                        Text::new_inline(shortcut.clone(), font, 11.)
                            .with_color(sub)
                            .finish(),
                    )
                    .finish();
                let mut container = Container::new(row)
                    .with_horizontal_padding(12.)
                    .with_vertical_padding(6.);
                if state.is_hovered() {
                    container = container.with_background(hover);
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(WorkspaceAction::SettingsMenu(item))
            })
            .finish(),
        );
    }
    column.add_child(
        Container::new(
            ConstrainedBox::new(
                Container::new(Empty::new().finish())
                    .with_background(theme.surface_3())
                    .finish(),
            )
            .with_height(1.)
            .finish(),
        )
        .with_vertical_margin(4.)
        .finish(),
    );
    column.add_child(render_zoom_row(menu, zoom, appearance));
    let menu = Container::new(
        ConstrainedBox::new(column.finish())
            .with_width(220.)
            .finish(),
    )
    .with_vertical_padding(4.)
    .with_background(background)
    .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
    .finish();
    warpui::elements::Dismiss::new(menu)
        .on_dismiss(|ctx, _| ctx.dispatch_typed_action(WorkspaceAction::CloseSettingsMenu))
        .with_anchor(button.clone())
        .finish()
}

/// "Zoom  − 100 % +" in the settings menu; the level resets to 100 %. The menu stays open, so
/// the buttons can be clicked again.
fn render_zoom_row(menu: &SettingsMenu, zoom: u16, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme().clone();
    let background = theme.surface_1();
    let main = theme.main_text_color(background).into_solid();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let button = |label: String, width: f32, state: &MouseStateHandle, change: Option<bool>| {
        let theme = theme.clone();
        Hoverable::new(state.clone(), move |mouse| {
            let mut container = Container::new(
                ConstrainedBox::new(
                    Align::new(
                        Text::new_inline(label.clone(), font, size)
                            .with_color(main)
                            .finish(),
                    )
                    .finish(),
                )
                .with_width(width)
                .with_height(22.)
                .finish(),
            )
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if mouse.is_hovered() {
                container = container.with_background(theme.surface_2());
            }
            container.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(WorkspaceAction::Zoom(change)))
        .finish()
    };
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            Expanded::new(
                1.,
                Text::new_inline("Zoom".to_owned(), font, size)
                    .with_color(main)
                    .finish(),
            )
            .finish(),
        )
        .with_child(button(
            "−".to_owned(),
            24.,
            &menu.zoom_states[0],
            Some(false),
        ))
        .with_child(button(format!("{zoom}%"), 52., &menu.zoom_states[1], None))
        .with_child(button(
            "+".to_owned(),
            24.,
            &menu.zoom_states[2],
            Some(true),
        ))
        .finish();
    Container::new(row)
        .with_padding_left(12.)
        .with_padding_right(8.)
        .with_vertical_padding(3.)
        .finish()
}

/// The account menu: each account with its unread mark and shortcut, the shown one marked by a
/// bar, then adding an account and the shown account's details.
fn render_account_menu(
    menu: &AccountMenu,
    keys: &ShortcutLabels,
    button: &MouseStateHandle,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.surface_1();
    let main = theme.main_text_color(background).into_solid();
    let sub = theme.sub_text_color(background).into_solid();
    let hover = theme.surface_2();
    let accent = theme.accent();
    let on_accent = theme.main_text_color(accent).into_solid();
    let error = theme.ui_error_color();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for (index, (entry, mouse_state)) in menu.entries.iter().zip(&menu.entry_states).enumerate() {
        let entry = entry.clone();
        let shortcut = keys.accounts.get(index).cloned().flatten();
        column.add_child(
            Hoverable::new(mouse_state.clone(), move |state| {
                let circle = ConstrainedBox::new(
                    Container::new(
                        Align::new(
                            Text::new_inline(entry.initials.clone(), font, 10.)
                                .with_color(on_accent)
                                .with_style(Properties::default().weight(Weight::Semibold))
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_background(accent)
                    .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
                    .finish(),
                )
                .with_width(ACCOUNT_BUTTON_SIZE)
                .with_height(ACCOUNT_BUTTON_SIZE)
                .finish();
                let weight = if entry.current {
                    Weight::Semibold
                } else {
                    Weight::Normal
                };
                let text = Flex::column()
                    .with_child(
                        Text::new_inline(entry.name.clone(), font, size)
                            .with_color(main)
                            .with_style(Properties::default().weight(weight))
                            .finish(),
                    )
                    .with_child(
                        Text::new_inline(entry.server.clone(), font, 11.)
                            .with_color(sub)
                            .finish(),
                    )
                    .finish();
                let mut row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.)
                    .with_child(circle)
                    // The text takes the free width, so the marks and shortcuts line up.
                    .with_child(Expanded::new(1., text).finish());
                match entry.mark {
                    AccountMark::Count(count) => row.add_child(
                        Container::new(
                            Text::new_inline(count.to_string(), font, 10.)
                                .with_color(ColorU::white())
                                .with_style(Properties::default().weight(Weight::Semibold))
                                .finish(),
                        )
                        .with_horizontal_padding(5.)
                        .with_vertical_padding(1.)
                        .with_background_color(error)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
                        .finish(),
                    ),
                    AccountMark::Dot => row.add_child(
                        ConstrainedBox::new(
                            Container::new(Empty::new().finish())
                                .with_background_color(main)
                                .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
                                .finish(),
                        )
                        .with_width(STATUS_DOT_SIZE)
                        .with_height(STATUS_DOT_SIZE)
                        .finish(),
                    ),
                    AccountMark::None => {}
                }
                if let Some(label) = &shortcut {
                    row.add_child(
                        Text::new_inline(label.clone(), font, 11.)
                            .with_color(sub)
                            .finish(),
                    );
                }
                let mut container = Container::new(row.finish())
                    .with_horizontal_padding(10.)
                    .with_vertical_padding(6.)
                    .with_border(Border::left(3.).with_border_fill(if entry.current {
                        accent
                    } else {
                        background_fill(state.is_hovered(), hover)
                    }));
                if state.is_hovered() {
                    container = container.with_background(hover);
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(WorkspaceAction::AccountMenu(AccountMenuItem::Account(
                    index,
                )))
            })
            .finish(),
        );
    }
    column.add_child(
        Container::new(
            ConstrainedBox::new(
                Container::new(Empty::new().finish())
                    .with_background(theme.surface_3())
                    .finish(),
            )
            .with_height(1.)
            .finish(),
        )
        .with_vertical_margin(4.)
        .finish(),
    );
    for (item, label, mouse_state) in [
        (AccountMenuItem::Add, "Add an account…", &menu.add_state),
        (
            AccountMenuItem::Details,
            "Account details…",
            &menu.details_state,
        ),
    ] {
        column.add_child(
            Hoverable::new(mouse_state.clone(), move |state| {
                let mut container = Container::new(
                    Text::new_inline(label.to_owned(), font, size)
                        .with_color(main)
                        .finish(),
                )
                .with_horizontal_padding(13.)
                .with_vertical_padding(6.);
                if state.is_hovered() {
                    container = container.with_background(hover);
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action(WorkspaceAction::AccountMenu(item))
            })
            .finish(),
        );
    }
    let menu = Container::new(
        ConstrainedBox::new(column.finish())
            .with_width(ACCOUNT_MENU_WIDTH)
            .finish(),
    )
    .with_vertical_padding(4.)
    .with_background(background)
    .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
    .finish();
    warpui::elements::Dismiss::new(menu)
        .on_dismiss(|ctx, _| ctx.dispatch_typed_action(WorkspaceAction::CloseAccountMenu))
        .with_anchor(button.clone())
        .finish()
}

/// The left bar of a row that isn't the shown account: the row's own fill.
fn background_fill(hovered: bool, hover: ThemeFill) -> ThemeFill {
    if hovered {
        hover
    } else {
        ThemeFill::Solid(ColorU::transparent_black())
    }
}

/// A round button with the user's initials and a connection dot; opens the account menu.
fn render_account_button(
    badge: &AccountBadge,
    mouse_state: &MouseStateHandle,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme().clone();
    let font = appearance.ui_font_family();
    let initials = badge.initials.clone();
    let others = match badge.others {
        AccountMark::Count(_) => Some(theme.ui_error_color()),
        AccountMark::Dot => Some(theme.main_text_color(theme.background()).into_solid()),
        AccountMark::None => None,
    };
    let dot_color = match badge.status {
        ConnectionStatus::Online => theme.terminal_colors().normal.green,
        ConnectionStatus::Connecting => theme.terminal_colors().normal.yellow,
        ConnectionStatus::Offline => theme.terminal_colors().normal.red,
    };
    let tooltip = appearance
        .ui_builder()
        .tool_tip(badge.tooltip.clone())
        .build()
        .finish();
    Hoverable::new(mouse_state.clone(), move |state| {
        let accent = theme.accent();
        let circle = Container::new(
            Align::new(
                Text::new_inline(initials, font, 10.)
                    .with_color(theme.main_text_color(accent).into_solid())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
            )
            .finish(),
        )
        .with_background(accent)
        .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
        .finish();
        let dot = Container::new(Empty::new().finish())
            .with_background_color(dot_color.into())
            .with_border(Border::all(1.5).with_border_fill(theme.background()))
            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
            .finish();
        let mut stack = Stack::new()
            .with_child(
                ConstrainedBox::new(circle)
                    .with_width(ACCOUNT_BUTTON_SIZE)
                    .with_height(ACCOUNT_BUTTON_SIZE)
                    .finish(),
            )
            .with_positioned_child(
                ConstrainedBox::new(dot)
                    .with_width(STATUS_DOT_SIZE)
                    .with_height(STATUS_DOT_SIZE)
                    .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(1., 1.),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::BottomRight,
                    ChildAnchor::BottomRight,
                ),
            );
        if let Some(color) = others {
            stack.add_positioned_child(
                ConstrainedBox::new(
                    Container::new(Empty::new().finish())
                        .with_background_color(color)
                        .with_border(Border::all(1.5).with_border_fill(theme.background()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.)))
                        .finish(),
                )
                .with_width(STATUS_DOT_SIZE)
                .with_height(STATUS_DOT_SIZE)
                .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(1., -1.),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                ),
            );
        }
        if state.is_hovered() {
            stack.add_positioned_overlay_child(
                tooltip,
                OffsetPositioning::offset_from_parent(
                    vec2f(0., 6.),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::BottomRight,
                    ChildAnchor::TopRight,
                ),
            );
        }
        stack.finish()
    })
    .on_click(|ctx, _, _| ctx.dispatch_typed_action(WorkspaceAction::OpenAccountMenu))
    .with_cursor(Cursor::PointingHand)
    .finish()
}

/// Ctrl+Tab's list (M9 step 8b, Warp's Ctrl+Tab palette): the tabs as last shown, the one
/// picked so far marked; shown in the window's top middle while Ctrl is held.
pub(crate) fn render_tab_cycle(
    tabs: &[ChatTab],
    order: &[usize],
    selected: usize,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let text = theme.main_text_color(theme.surface_2()).into_solid();
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for (place, index) in order.iter().enumerate() {
        let Some(tab) = tabs.get(*index) else {
            continue;
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.);
        if let Some(leading) = render_leading(tab.spec.leading, text, font) {
            row.add_child(leading);
        }
        row.add_child(
            Shrinkable::new(
                1.,
                Text::new_inline(tab.spec.title.clone(), font, size)
                    .with_color(text)
                    .finish(),
            )
            .finish(),
        );
        let mut item = Container::new(row.finish())
            .with_horizontal_padding(12.)
            .with_vertical_padding(6.)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
        if place == selected {
            item = item.with_background(internal_colors::fg_overlay_3(theme));
        }
        column.add_child(item.finish());
    }
    Align::new(
        Container::new(
            ConstrainedBox::new(column.finish())
                .with_width(360.)
                .finish(),
        )
        .with_uniform_padding(6.)
        .with_background(theme.surface_2())
        .with_border(Border::all(1.).with_border_fill(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.)))
        .with_margin_top(80.)
        .finish(),
    )
    .top_center()
    .finish()
}
