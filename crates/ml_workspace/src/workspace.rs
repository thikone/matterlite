// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/workspace/view.rs` @ 5bb7bcc6a (tab bar over a row of tool
// panel, tab content and right panel; the theme chooser as a panel left of them; the tab drag's
// swap past a neighbour's middle and the pinned boundary, from `on_tab_drag`,
// `calculate_updated_tab_index` and `clamp_to_unpinned_region`); the code is new.

//! The window's root view: tab bar, theme chooser (when open), tool panel, chat tab content and
//! right panel. A Settings tab (M9) can follow the chat tabs; its view comes from the owner.

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use ml_themes::theme_chooser::{ThemeChooserAction, ThemeChooserMode};
use ml_themes::theme_editor::{ThemeEditor, ThemeEditorEvent};
use ml_themes::{AppearanceManager, ThemeChooser, ThemeChooserEvent, ThemeKind};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::color::internal_colors;
use warpui::elements::{
    Align, Border, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Flex, MainAxisSize,
    MouseStateHandle, ParentElement, Rect, Shrinkable, Stack, Text,
};
use warpui::keymap::{Context, EditableBinding, FixedBinding};
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
    ViewHandle,
};

use crate::keybindings::{self, group};
use crate::pane_group::Panes;
use crate::pane_tree::{Axis, Direction, DividerId, PaneNode};
use crate::right_panel::RightPanel;
use crate::tab_bar::{
    AccountBadge, AccountEntry, AccountMenu, AccountMenuItem, ChatTab, SettingsMenu,
    SettingsMenuItem, ShortcutLabels, TabBadge, TabBar, TabLeading, TabMenu, TabMenuItem, TabSpec,
    render_tab_bar,
};
use crate::tab_settings::{CtrlTabBehavior, TabCloseButtonPosition, TabSettings};
use crate::tool_panel::{ToolPanel, ToolPanelEvent, ToolPanelTab};
use crate::window_controls::{self, ButtonsSide, WindowButton, WindowButtonStates, WindowFrame};
use settings::Setting as _;

/// Keymap context set while the right panel is open (Esc closes it).
const RIGHT_PANEL_OPEN: &str = "Workspace_RightPanelOpen";
/// Keymap context set while Ctrl+Tab goes through the recent tabs (Esc cancels, Enter picks).
const TAB_CYCLE: &str = "Workspace_TabCycle";

/// Ctrl+Tab in most-recent order (M9 step 8b, Warp's `CycleMostRecentTab`): the tabs as last
/// shown and the one picked so far; Ctrl let go shows it.
struct TabCycle {
    order: Vec<usize>,
    selected: usize,
}
/// Warp's width for the theme chooser panel; fits the 190-px previews.
const THEME_CHOOSER_WIDTH: f32 = 240.;
/// The colour editor takes the chooser's place, a little wider (M9 step 6b).
const THEME_EDITOR_WIDTH: f32 = 290.;
/// Opens or closes the theme chooser. Warp has no default key for it; this one is free on all
/// platforms and leaves Ctrl/Cmd+T for new tabs.
const THEME_CHOOSER_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-ctrl-t"
} else {
    "ctrl-alt-shift-T"
};
/// Shows or hides the tool panel: Warp's key for its left panel.
const TOOL_PANEL_KEY: &str = if cfg!(target_os = "macos") {
    "cmd-\\"
} else {
    "ctrl-shift-|"
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WorkspaceAction {
    /// Shows the tab in the tool panel, or hides the panel if that tab is already showing.
    ShowToolPanelTab(ToolPanelTab),
    ToggleToolPanel,
    ToggleRightPanel,
    CloseRightPanel,
    /// The right panel's edge was dragged.
    RightPanelResized,
    NewTab,
    ActivateTab(usize),
    /// 1-based, like the `Ctrl/Cmd+N` shortcut; 9 is always the last tab.
    ActivateTabByNumber(usize),
    ActivateNextTab,
    ActivatePrevTab,
    CloseTab(usize),
    CloseActiveTab,
    ReopenClosedTab,
    OpenTabMenu(usize),
    CloseTabMenu,
    TabMenu {
        index: usize,
        item: TabMenuItem,
    },
    /// Opens the theme chooser as a panel left of the tool panel, or closes it.
    ToggleThemeChooser,
    /// The ⚙ button in the tab bar was clicked.
    OpenSettingsMenu,
    /// A choice in the settings menu.
    SettingsMenu(SettingsMenuItem),
    CloseSettingsMenu,
    /// Ctrl/Cmd+, : open the Settings tab, or show it.
    OpenSettings,
    /// The settings menu's zoom row: in (`Some(true)`), out, or back to 100 %.
    Zoom(Option<bool>),
    /// The Settings tab was clicked.
    ShowSettingsTab,
    /// The Settings tab's close button, a middle click, or Ctrl/Cmd+W while it is shown.
    CloseSettingsTab,
    /// The account button in the tab bar was clicked.
    OpenAccountMenu,
    /// A choice in the account menu.
    AccountMenu(AccountMenuItem),
    CloseAccountMenu,
    BannerAction,
    /// Minimize, maximize/restore or close the window.
    Window(WindowButton),
    /// The pointer came onto a tab's close button: the tabs of its kind keep this width.
    TabHoverWidthStart {
        width: f32,
        pinned: bool,
    },
    /// The pointer left the close button: the tabs size themselves again.
    TabHoverWidthEnd,
    /// A chat tab is being dragged (M9 step 8a): its index when drawn, and where it is.
    DragTab {
        index: usize,
        rect: pathfinder_geometry::rect::RectF,
    },
    /// The dragged tab was let go.
    DropTab,
    /// Ctrl+Shift+PgUp/PgDn: the active tab one place left (`false`) or right.
    MoveActiveTab(bool),
    /// Ctrl+Tab (`true`) or Ctrl+Shift+Tab, as `tabs.ctrl_tab` says (M9 step 8b).
    CycleTab(bool),
    /// Ctrl let go (or Enter): show the tab picked; Esc (`false`): stay.
    FinishTabCycle(bool),
    /// "Rename tab", or a double click on a tab.
    StartRename(usize),
    /// A pane was clicked (M9 step 9).
    FocusPane(usize),
    /// Ctrl/Cmd+Alt+arrow: the focus to the pane beside.
    NavigatePane(Direction),
    /// Split the focused pane: the owner asks what the new pane shows.
    SplitPane(Direction),
    /// Ctrl/Cmd+Shift+W: close the focused pane (the tab with its last pane).
    ClosePane,
    /// The focused pane fills the tab, or the panes show again.
    ToggleMaximizePane,
    /// A divider between panes was pressed, moved and let go; double-clicked.
    StartDragPaneDivider {
        divider: DividerId,
        axis: Axis,
        at: pathfinder_geometry::vector::Vector2F,
    },
    DragPaneDivider(pathfinder_geometry::vector::Vector2F),
    DropPaneDivider,
    ResetPaneSizes(DividerId),
}

/// A bar under the tab bar about the whole window (the connection), with an optional link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
    pub text: String,
    /// Reported as [`WorkspaceEvent::BannerAction`] when clicked.
    pub action: Option<String>,
    /// A problem (drawn in the error colour) or information.
    pub warning: bool,
}

/// What the user did with the tabs or the account button; the owner (which holds the tabs'
/// chats) acts and calls [`Workspace::set_tabs`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkspaceEvent {
    /// The account button was clicked; the owner opens the account menu
    /// ([`Workspace::open_account_menu`]).
    AccountMenu,
    /// Show the account at this index of the menu's entries.
    ShowAccount(usize),
    /// "Add an account…" in the account menu.
    AddAccount,
    /// "Account details…" in the account menu.
    AccountDetails,
    ActivateTab(usize),
    CloseTab(usize),
    CloseOtherTabs(usize),
    TogglePinTab(usize),
    ReopenClosedTab,
    /// A tab moved (dragged, or Move left/right; M9 step 8a): the workspace has moved it
    /// already, the owner moves its chat.
    MoveTab {
        from: usize,
        to: usize,
    },
    /// "Close tabs to the right" of this one.
    CloseTabsToRight(usize),
    /// A tab's new name (M9 step 8b); empty: the chat's name again.
    RenameTab {
        index: usize,
        title: String,
    },
    /// Ctrl/Cmd+T or the + button: open a chat.
    NewTab,
    /// The banner's link was clicked.
    BannerAction,
    /// The right panel was closed from the workspace (Esc, its toggle).
    RightPanelClosed,
    /// The right panel has a new width ([`Workspace::right_panel_width`]).
    RightPanelResized,
    /// Open the Settings tab (Ctrl/Cmd+, or the settings menu); the owner supplies its view
    /// ([`Workspace::open_settings_tab`]).
    OpenSettings,
    /// The Settings tab was closed; the workspace already removed it.
    SettingsClosed,
    /// Open the Settings tab on its Keyboard shortcuts page (the settings menu).
    OpenShortcuts,
    /// The theme chooser's "+": make a theme from an image, for this theme setting (M9
    /// step 6). The owner shows the dialog.
    CreateTheme(ThemeChooserMode),
    /// A custom theme's delete button: the owner asks before deleting it.
    DeleteTheme(ThemeKind),
    /// The pane at this index of the panes set ([`Workspace::set_panes`]) got the focus.
    PaneFocused(usize),
    /// Split the focused pane in the direction: the owner asks what the new pane shows.
    SplitPane(Direction),
    /// Close the focused pane.
    ClosePane,
    /// A divider was moved: the owner keeps [`Workspace::pane_flexes`].
    PanesResized,
    /// "Move pane to new tab" in the active tab's menu: its focused pane.
    MovePaneOut,
    /// "Open beside the active tab" in this tab's menu: its chat into a pane beside the
    /// active tab's focused pane.
    OpenBeside(usize),
}

/// Registers the workspace keybindings (MatterLite.md §10.5); all but Esc can be changed
/// (`keybindings.yaml`).
pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    app.add_singleton_model(WindowFrame::new);
    crate::alternative_keys::init(app);
    // Registered once, also where a test registers the settings first.
    if !app.has_singleton_model::<TabSettings>() {
        TabSettings::register(app);
    }

    let workspace = || id!("Workspace");
    let binding = |name: &'static str, description: String, action: WorkspaceAction, keys: &str| {
        EditableBinding::new(name, keybindings::described(description), action)
            .with_context_predicate(workspace())
            .with_key_binding(keys)
    };
    let mut bindings = Vec::new();
    for tab in enum_iterator::all::<ToolPanelTab>() {
        bindings.push(
            binding(
                tab.binding_name(),
                format!("Show or hide the {} panel", tab.title()),
                WorkspaceAction::ShowToolPanelTab(tab),
                &format!("alt-{}", tab.number()),
            )
            .with_group(group::WINDOW),
        );
    }
    bindings.extend([
        binding(
            keybindings::TOOL_PANEL,
            "Show or hide the tool panel".into(),
            WorkspaceAction::ToggleToolPanel,
            TOOL_PANEL_KEY,
        )
        .with_group(group::WINDOW),
        binding(
            keybindings::THEMES,
            "Show or hide the themes".into(),
            WorkspaceAction::ToggleThemeChooser,
            THEME_CHOOSER_KEY,
        )
        .with_group(group::WINDOW),
        binding(
            keybindings::SETTINGS,
            "Open settings".into(),
            WorkspaceAction::OpenSettings,
            "cmdorctrl-,",
        )
        .with_group(group::WINDOW),
        binding(
            "tabs:new",
            "New tab".into(),
            WorkspaceAction::NewTab,
            "cmdorctrl-t",
        )
        .with_group(group::TABS),
        binding(
            keybindings::CLOSE_TAB,
            "Close the tab".into(),
            WorkspaceAction::CloseActiveTab,
            "cmdorctrl-w",
        )
        .with_group(group::TABS),
        binding(
            "tabs:reopen_closed",
            "Reopen the closed tab".into(),
            WorkspaceAction::ReopenClosedTab,
            "cmdorctrl-shift-T",
        )
        .with_group(group::TABS),
        // As `tabs.ctrl_tab` says: the recent tabs, or the next and previous ones.
        binding(
            "tabs:next",
            "Next tab (recent first)".into(),
            WorkspaceAction::CycleTab(true),
            "ctrl-tab",
        )
        .with_group(group::TABS),
        binding(
            "tabs:previous",
            "Previous tab (recent first)".into(),
            WorkspaceAction::CycleTab(false),
            "ctrl-shift-tab",
        )
        .with_group(group::TABS),
        // Warp's and the browsers' other keys for the next and previous tab (M9 step 8a).
        binding(
            "tabs:next_page",
            "Next tab (Page Down)".into(),
            WorkspaceAction::ActivateNextTab,
            "ctrl-pagedown",
        )
        .with_group(group::TABS),
        binding(
            "tabs:previous_page",
            "Previous tab (Page Up)".into(),
            WorkspaceAction::ActivatePrevTab,
            "ctrl-pageup",
        )
        .with_group(group::TABS),
        binding(
            "tabs:move_left",
            "Move the tab left".into(),
            WorkspaceAction::MoveActiveTab(false),
            "ctrl-shift-pageup",
        )
        .with_group(group::TABS),
        binding(
            "tabs:move_right",
            "Move the tab right".into(),
            WorkspaceAction::MoveActiveTab(true),
            "ctrl-shift-pagedown",
        )
        .with_group(group::TABS),
    ]);
    for (index, name) in keybindings::GO_TO_TAB.into_iter().enumerate() {
        let number = index + 1;
        bindings.push(
            binding(
                name,
                format!("Go to tab {number}"),
                WorkspaceAction::ActivateTabByNumber(number),
                &format!("cmdorctrl-{number}"),
            )
            .with_group(group::TABS),
        );
    }
    // Split panes (M9 step 9), with Warp's keys.
    let pane_binding = |name: &'static str, description: &str, action: WorkspaceAction| {
        EditableBinding::new(name, keybindings::described(description), action)
            .with_context_predicate(workspace())
            .with_group(group::PANES)
    };
    bindings.extend([
        pane_binding(
            "panes:split_right",
            "Split pane right",
            WorkspaceAction::SplitPane(Direction::Right),
        )
        .with_mac_key_binding("cmd-d")
        .with_linux_or_windows_key_binding("ctrl-shift-D"),
        pane_binding(
            "panes:split_down",
            "Split pane down",
            WorkspaceAction::SplitPane(Direction::Down),
        )
        .with_mac_key_binding("cmd-shift-D")
        .with_linux_or_windows_key_binding("ctrl-shift-E"),
        pane_binding(
            "panes:split_left",
            "Split pane left",
            WorkspaceAction::SplitPane(Direction::Left),
        ),
        pane_binding(
            "panes:split_up",
            "Split pane up",
            WorkspaceAction::SplitPane(Direction::Up),
        ),
        pane_binding("panes:close", "Close the pane", WorkspaceAction::ClosePane)
            .with_key_binding("cmdorctrl-shift-W"),
        pane_binding(
            "panes:navigate_left",
            "Switch panes left",
            WorkspaceAction::NavigatePane(Direction::Left),
        )
        .with_key_binding("cmdorctrl-alt-left"),
        pane_binding(
            "panes:navigate_right",
            "Switch panes right",
            WorkspaceAction::NavigatePane(Direction::Right),
        )
        .with_key_binding("cmdorctrl-alt-right"),
        pane_binding(
            "panes:navigate_up",
            "Switch panes up",
            WorkspaceAction::NavigatePane(Direction::Up),
        )
        .with_key_binding("cmdorctrl-alt-up"),
        pane_binding(
            "panes:navigate_down",
            "Switch panes down",
            WorkspaceAction::NavigatePane(Direction::Down),
        )
        .with_key_binding("cmdorctrl-alt-down"),
        // Warp's key, on the Mac only (Ctrl+Shift+Enter sends a message elsewhere).
        pane_binding(
            "panes:toggle_maximize",
            "Maximize the pane, or show all panes",
            WorkspaceAction::ToggleMaximizePane,
        )
        .with_mac_key_binding("cmd-shift-enter"),
    ]);
    // Server-wide search (MatterLite.md §10.5), as Alt+6.
    bindings.push(
        binding(
            "chats:search_server",
            "Search messages on the server".into(),
            WorkspaceAction::ShowToolPanelTab(ToolPanelTab::Search),
            "cmdorctrl-shift-F",
        )
        .with_group(group::CHATS),
    );
    // the tab bar's and the window's buttons (ReportedIssues.md UI-002), without keys
    let unbound = |name: &'static str, description: &str, action: WorkspaceAction| {
        EditableBinding::new(name, keybindings::described(description), action)
            .with_context_predicate(workspace())
            .with_group(group::WINDOW)
    };
    bindings.extend([
        unbound(
            keybindings::SETTINGS_MENU,
            "Open the settings menu (Settings, themes, zoom)",
            WorkspaceAction::OpenSettingsMenu,
        ),
        unbound(
            keybindings::ACCOUNT_MENU,
            "Open the account menu",
            WorkspaceAction::OpenAccountMenu,
        ),
        unbound(
            "window:minimize",
            "Minimize the window",
            WorkspaceAction::Window(WindowButton::Minimize),
        ),
        unbound(
            "window:maximize",
            "Maximize the window or restore its size",
            WorkspaceAction::Window(WindowButton::Maximize),
        ),
    ]);
    app.register_editable_bindings(bindings);
    app.register_fixed_bindings([
        FixedBinding::new(
            "escape",
            WorkspaceAction::CloseRightPanel,
            workspace() & id!(RIGHT_PANEL_OPEN),
        ),
        FixedBinding::new(
            "escape",
            WorkspaceAction::FinishTabCycle(false),
            workspace() & id!(TAB_CYCLE),
        ),
        FixedBinding::new(
            "enter",
            WorkspaceAction::FinishTabCycle(true),
            workspace() & id!(TAB_CYCLE),
        ),
    ]);
}

pub struct Workspace {
    tabs: Vec<ChatTab>,
    active_tab: Option<usize>,
    tab_menu: Option<TabMenu>,
    account_menu: Option<AccountMenu>,
    new_tab_mouse_state: MouseStateHandle,
    tool_panel: ViewHandle<ToolPanel>,
    tool_panel_open: bool,
    right_panel: ViewHandle<RightPanel>,
    right_panel_open: bool,
    theme_chooser: ViewHandle<ThemeChooser>,
    theme_chooser_open: bool,
    /// The colour editor, shown instead of the chooser while it is open.
    theme_editor: ViewHandle<ThemeEditor>,
    theme_editor_open: bool,
    account: Option<AccountBadge>,
    account_mouse_state: MouseStateHandle,
    /// The account button's hover after the buttons' tooltip delay.
    account_tooltip_state: MouseStateHandle,
    settings_menu: Option<SettingsMenu>,
    settings_mouse_state: MouseStateHandle,
    /// The Settings tab after the chat tabs: its tab and its view.
    settings: Option<(ChatTab, Box<dyn crate::ToolPane>)>,
    /// The Settings tab is the one shown (instead of the active chat tab).
    settings_shown: bool,
    /// Lines shown while no chat is open.
    placeholder: Vec<String>,
    /// The active tab's content, supplied by the app: one view, or split panes.
    content: Panes,
    banner: Option<Banner>,
    banner_mouse_state: MouseStateHandle,
    window: warpui::WindowId,
    window_buttons: WindowButtonStates,
    tool_panel_mouse_state: MouseStateHandle,
    /// See [`TabBar::fixed_tab_width`].
    fixed_tab_width: Option<(f32, bool)>,
    /// The tabs' indices, the most recently shown first (from the owner).
    recent: Vec<usize>,
    tab_cycle: Option<TabCycle>,
    /// A tab being renamed and its field.
    rename: Option<(usize, ViewHandle<EditorView>)>,
}

impl Workspace {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        ctx.subscribe_to_model(&Appearance::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&WindowFrame::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&TabSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        // The tooltips and menus show the shortcuts as bound now.
        if ctx.has_singleton_model::<keybindings::Keybindings>() {
            ctx.subscribe_to_model(&keybindings::Keybindings::handle(ctx), |_, _, _, ctx| {
                ctx.notify()
            });
        }
        let tool_panel = ctx.add_typed_action_view(ToolPanel::new);
        ctx.subscribe_to_view(&tool_panel, |me, _, event, ctx| match event {
            ToolPanelEvent::ReturnFocus => me.focus_content(ctx),
        });
        let right_panel = ctx.add_typed_action_view(RightPanel::new);
        let theme_chooser = ctx.add_typed_action_view(ThemeChooser::new);
        ctx.subscribe_to_view(&theme_chooser, |me, _, event, ctx| match event {
            // Closed from inside (Esc, Enter, the close button). When the workspace closes it,
            // the flag is already cleared and the focus already moved on.
            ThemeChooserEvent::Close => {
                if me.theme_chooser_open {
                    me.theme_chooser_open = false;
                    ctx.focus_self();
                    ctx.notify();
                }
            }
            ThemeChooserEvent::CreateFromImage => {
                let mode = me.theme_chooser.as_ref(ctx).mode();
                ctx.emit(WorkspaceEvent::CreateTheme(mode));
            }
            ThemeChooserEvent::Delete(kind) => ctx.emit(WorkspaceEvent::DeleteTheme(kind.clone())),
            ThemeChooserEvent::Edit(kind) => {
                let kind = kind.clone();
                me.edit_theme(&kind, ctx);
            }
        });
        let theme_editor = ctx.add_typed_action_view(ThemeEditor::new);
        ctx.subscribe_to_view(&theme_editor, |me, _, event, ctx| match event {
            // Saved or cancelled: back to the chooser.
            ThemeEditorEvent::Close => {
                if me.theme_editor_open {
                    me.theme_editor_open = false;
                    if me.theme_chooser_open {
                        ctx.focus(&me.theme_chooser);
                    } else {
                        ctx.focus_self();
                    }
                    ctx.notify();
                }
            }
        });
        ctx.focus_self();
        Self {
            tabs: Vec::new(),
            active_tab: None,
            tab_menu: None,
            account_menu: None,
            new_tab_mouse_state: MouseStateHandle::default(),
            tool_panel,
            tool_panel_open: true,
            right_panel,
            right_panel_open: false,
            theme_chooser,
            theme_chooser_open: false,
            theme_editor,
            theme_editor_open: false,
            account: None,
            account_mouse_state: MouseStateHandle::default(),
            account_tooltip_state: MouseStateHandle::default(),
            settings_menu: None,
            settings_mouse_state: MouseStateHandle::default(),
            settings: None,
            settings_shown: false,
            placeholder: Vec::new(),
            content: Panes::default(),
            banner: None,
            banner_mouse_state: MouseStateHandle::default(),
            window: ctx.window_id(),
            window_buttons: WindowButtonStates::default(),
            tool_panel_mouse_state: MouseStateHandle::default(),
            fixed_tab_width: None,
            recent: Vec::new(),
            tab_cycle: None,
            rename: None,
        }
    }

    /// Shows a bar under the tab bar, or removes it.
    pub fn set_banner(&mut self, banner: Option<Banner>, ctx: &mut ViewContext<Self>) {
        if banner != self.banner {
            self.banner = banner;
            ctx.notify();
        }
    }

    fn render_banner(&self, banner: &Banner, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let chat = theme.chat();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let text_color = theme.main_text_color(theme.background()).into_solid();
        let accent = if banner.warning {
            chat.error_text
        } else {
            chat.button_bg
        };
        let mut background = accent;
        background.a = 36;
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(warpui::elements::MainAxisAlignment::Center)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(12.)
            .with_child(
                Text::new_inline(banner.text.clone(), font, size)
                    .with_color(text_color)
                    .finish(),
            );
        if let Some(action) = &banner.action {
            let action = action.clone();
            let link = chat.link;
            row.add_child(
                warpui::elements::Hoverable::new(self.banner_mouse_state.clone(), move |state| {
                    let mut properties = warpui::fonts::Properties::default();
                    if state.is_hovered() {
                        properties = properties.weight(warpui::fonts::Weight::Bold);
                    }
                    Text::new_inline(action.clone(), font, size)
                        .with_color(link)
                        .with_style(properties)
                        .finish()
                })
                .with_cursor(warpui::platform::Cursor::PointingHand)
                .on_click(|ctx, _, _| ctx.dispatch_typed_action(WorkspaceAction::BannerAction))
                .finish(),
            );
        }
        Container::new(row.finish())
            .with_vertical_padding(6.)
            .with_background_color(background)
            .with_border(Border::bottom(1.).with_border_color(accent))
            .finish()
    }

    /// What the active tab shows; `None` shows the placeholder.
    pub fn set_content(
        &mut self,
        content: Option<Box<dyn crate::ToolPane>>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.content = content.map(Panes::single).unwrap_or_default();
        ctx.notify();
    }

    /// The active tab's split panes (M9 step 9): `views` in `layout`'s leaf order, `layout`
    /// holding their indices, and the one with the focus.
    pub fn set_panes(
        &mut self,
        layout: PaneNode<usize>,
        views: Vec<Box<dyn crate::ToolPane>>,
        focused: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        let mut panes = Panes::new(layout, views, focused);
        panes.keep_state_of(&self.content);
        self.content = panes;
        ctx.notify();
    }

    /// The panes' shares after [`WorkspaceEvent::PanesResized`] ([`PaneNode::flexes`]).
    pub fn pane_flexes(&self) -> Vec<f32> {
        self.content.flexes()
    }

    /// Whether the focused pane has room to split in the direction.
    fn can_split(&self, direction: Direction, ctx: &ViewContext<Self>) -> bool {
        self.content
            .can_split(direction, &|id| ctx.element_position_by_id(id))
    }

    fn handle_pane_action(&mut self, action: WorkspaceAction, ctx: &mut ViewContext<Self>) {
        let chat_shown = self.active_tab.is_some() && !self.is_settings_shown();
        match action {
            WorkspaceAction::FocusPane(index) => {
                let moved = self.content.set_focused(index);
                if moved {
                    ctx.emit(WorkspaceEvent::PaneFocused(index));
                    ctx.notify();
                }
            }
            WorkspaceAction::NavigatePane(direction) => {
                if !chat_shown || self.content.is_maximized() {
                    return;
                }
                let next = self
                    .content
                    .neighbour(direction, &|id| ctx.element_position_by_id(id));
                if let Some(next) = next
                    && self.content.set_focused(next)
                {
                    self.content.focus(ctx);
                    ctx.emit(WorkspaceEvent::PaneFocused(next));
                    ctx.notify();
                }
            }
            WorkspaceAction::SplitPane(direction) => {
                if chat_shown && self.can_split(direction, ctx) {
                    if self.content.is_maximized() {
                        self.content.toggle_maximized();
                        ctx.notify();
                    }
                    ctx.emit(WorkspaceEvent::SplitPane(direction));
                }
            }
            WorkspaceAction::ClosePane => {
                if chat_shown {
                    ctx.emit(WorkspaceEvent::ClosePane);
                }
            }
            WorkspaceAction::ToggleMaximizePane => {
                if chat_shown && self.content.toggle_maximized() {
                    self.content.focus(ctx);
                    ctx.notify();
                }
            }
            WorkspaceAction::StartDragPaneDivider { divider, axis, at } => {
                self.content.start_drag(divider, axis, at);
                ctx.notify();
            }
            WorkspaceAction::DragPaneDivider(at) => {
                let changed = self
                    .content
                    .drag_to(at, &|id| ctx.element_position_by_id(id));
                if changed {
                    ctx.notify();
                }
            }
            WorkspaceAction::DropPaneDivider => {
                let ended = self.content.end_drag();
                if ended {
                    ctx.emit(WorkspaceEvent::PanesResized);
                    ctx.notify();
                }
            }
            WorkspaceAction::ResetPaneSizes(divider) => {
                let reset = self.content.reset(divider);
                if reset {
                    ctx.emit(WorkspaceEvent::PanesResized);
                    ctx.notify();
                }
            }
            _ => {}
        }
    }

    /// A mention count or unread dot on a toolbelt button.
    pub fn set_tool_badge(
        &mut self,
        tab: crate::ToolPanelTab,
        badge: crate::TabBadge,
        ctx: &mut ViewContext<Self>,
    ) {
        self.tool_panel
            .update(ctx, |panel, ctx| panel.set_badge(tab, badge, ctx));
    }

    /// The view shown in the right panel (it draws its own header).
    pub fn set_right_panel(
        &mut self,
        content: Option<Box<dyn crate::ToolPane>>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.right_panel
            .update(ctx, |panel, ctx| panel.set_content(content, ctx));
    }

    /// Opens or closes the right panel (the owner then moves the focus).
    pub fn set_right_panel_open(&mut self, open: bool, ctx: &mut ViewContext<Self>) {
        if self.right_panel_open != open {
            self.right_panel_open = open;
            ctx.notify();
        }
    }

    pub fn is_right_panel_open(&self) -> bool {
        self.right_panel_open
    }

    pub fn right_panel_width(&self, app: &AppContext) -> f32 {
        self.right_panel.as_ref(app).width()
    }

    pub fn set_right_panel_width(&mut self, width: f32, ctx: &mut ViewContext<Self>) {
        self.right_panel
            .update(ctx, |panel, ctx| panel.set_width(width, ctx));
    }

    /// Moves the focus into the tab content (or onto the workspace without one).
    pub fn focus_content(&mut self, ctx: &mut ViewContext<Self>) {
        if self.settings_shown
            && let Some((_, settings)) = &self.settings
        {
            settings.focus_from(ctx);
            return;
        }
        if self.active_tab.is_none() || !self.content.focus(ctx) {
            ctx.focus_self();
        }
    }

    /// Adds the Settings tab after the chat tabs with this view, or gives it the view; `show`
    /// shows it and moves the focus into it.
    pub fn open_settings_tab(
        &mut self,
        content: Box<dyn crate::ToolPane>,
        show: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let tab = self.settings.take().map_or_else(
            || {
                ChatTab::new(TabSpec {
                    title: "Settings".to_owned(),
                    leading: TabLeading::Icon(warp_core::ui::icons::Icon::Settings),
                    badge: TabBadge::None,
                    unread: false,
                    pinned: false,
                    typing: false,
                    tooltip: String::new(),
                })
            },
            |(tab, _)| tab,
        );
        self.settings = Some((tab, content));
        if show {
            self.show_settings_tab(ctx);
        }
        ctx.notify();
    }

    pub fn has_settings_tab(&self) -> bool {
        self.settings.is_some()
    }

    /// The Settings tab is the one shown.
    pub fn is_settings_shown(&self) -> bool {
        self.settings_shown && self.settings.is_some()
    }

    fn show_settings_tab(&mut self, ctx: &mut ViewContext<Self>) {
        if self.settings.is_some() {
            self.settings_shown = true;
            self.focus_content(ctx);
            ctx.notify();
        }
    }

    /// Shows the active chat tab again if the Settings tab was shown (it stays open).
    pub fn show_chat_content(&mut self, ctx: &mut ViewContext<Self>) {
        if self.settings_shown {
            self.settings_shown = false;
            ctx.notify();
        }
    }

    fn close_settings_tab(&mut self, ctx: &mut ViewContext<Self>) {
        if self.settings.take().is_some() {
            let was_shown = std::mem::take(&mut self.settings_shown);
            if was_shown {
                self.focus_content(ctx);
            }
            ctx.notify();
            ctx.emit(WorkspaceEvent::SettingsClosed);
        }
    }

    /// Opens the theme chooser (it stays open if it is), choosing the theme for `mode`, or for
    /// the active theme without one.
    pub fn open_theme_chooser(
        &mut self,
        mode: Option<ThemeChooserMode>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.theme_chooser_open = true;
        self.theme_chooser.update(ctx, |chooser, ctx| match mode {
            Some(mode) => chooser.open_for(mode, ctx),
            None => chooser.open(ctx),
        });
        ctx.focus(&self.theme_chooser);
        ctx.notify();
    }

    /// Opens the account menu under the account button with these accounts (M8 step 2b).
    pub fn open_account_menu(&mut self, entries: Vec<AccountEntry>, ctx: &mut ViewContext<Self>) {
        self.account_menu = Some(AccountMenu::new(entries));
        ctx.notify();
    }

    /// The account button at the right end of the tab bar.
    pub fn set_account(&mut self, account: Option<AccountBadge>, ctx: &mut ViewContext<Self>) {
        if self.account != account {
            self.account = account;
            ctx.notify();
        }
    }

    /// Shows `pane` in a tool panel tab instead of its placeholder.
    pub fn set_tool_pane(
        &mut self,
        tab: ToolPanelTab,
        pane: Option<Box<dyn crate::ToolPane>>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.tool_panel
            .update(ctx, |panel, ctx| panel.set_pane(tab, pane, ctx));
    }

    /// The tabs' indices, the most recently shown first: Ctrl+Tab's order.
    pub fn set_recent(&mut self, order: Vec<usize>) {
        self.recent = order;
    }

    /// Ctrl+Tab: the recent tabs (picked when Ctrl is let go) or the next tab, as
    /// `tabs.ctrl_tab` says.
    fn cycle_tab(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        if *TabSettings::as_ref(ctx).ctrl_tab.value() == CtrlTabBehavior::NextTab {
            self.step_tab(forward, ctx);
            return;
        }
        match &mut self.tab_cycle {
            Some(cycle) => {
                let len = cycle.order.len();
                cycle.selected = if forward {
                    (cycle.selected + 1) % len
                } else {
                    (cycle.selected + len - 1) % len
                };
            }
            None => {
                let order: Vec<usize> = self
                    .recent
                    .iter()
                    .copied()
                    .filter(|index| *index < self.tabs.len())
                    .collect();
                if order.len() < 2 {
                    self.step_tab(forward, ctx);
                    return;
                }
                // The first press picks the tab shown before this one (or, backwards, the
                // one shown longest ago).
                let selected = if forward { 1 } else { order.len() - 1 };
                self.tab_cycle = Some(TabCycle { order, selected });
            }
        }
        ctx.notify();
    }

    fn finish_tab_cycle(&mut self, pick: bool, ctx: &mut ViewContext<Self>) {
        let Some(cycle) = self.tab_cycle.take() else {
            return;
        };
        if pick && let Some(index) = cycle.order.get(cycle.selected).copied() {
            self.activate_tab(index, ctx);
        }
        ctx.notify();
    }

    /// The tab's name in a field, in place of its title: Enter or leaving the field keeps it,
    /// Esc doesn't (M9 step 8b).
    fn start_rename(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(title) = self.tabs.get(index).map(|tab| tab.spec.title.clone()) else {
            return;
        };
        let options = SingleLineEditorOptions {
            text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
            ..Default::default()
        };
        let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
        editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(&title, ctx);
            editor.select_all(ctx);
        });
        ctx.subscribe_to_view(&editor, move |me, editor, event, ctx| match event {
            EditorEvent::Enter | EditorEvent::Blurred => {
                if me.rename.as_ref().is_some_and(|(at, _)| *at == index) {
                    let title = editor.as_ref(ctx).buffer_text(ctx);
                    me.rename = None;
                    ctx.emit(WorkspaceEvent::RenameTab { index, title });
                    if matches!(event, EditorEvent::Enter) {
                        me.focus_content(ctx);
                    }
                    ctx.notify();
                }
            }
            EditorEvent::Escape => {
                me.rename = None;
                me.focus_content(ctx);
                ctx.notify();
            }
            _ => {}
        });
        ctx.focus(&editor);
        self.rename = Some((index, editor));
        self.tab_menu = None;
        ctx.notify();
    }

    /// The tabs to show (the owner keeps their chats) and the active one.
    pub fn set_tabs(
        &mut self,
        specs: Vec<TabSpec>,
        active: Option<usize>,
        ctx: &mut ViewContext<Self>,
    ) {
        let unchanged = active == self.active_tab
            && specs.len() == self.tabs.len()
            && specs
                .iter()
                .zip(&self.tabs)
                .all(|(spec, tab)| *spec == tab.spec);
        if unchanged {
            return;
        }
        // A rename or a Ctrl+Tab cycle on tabs that went is dropped.
        if self
            .rename
            .as_ref()
            .is_some_and(|(index, _)| *index >= specs.len())
        {
            self.rename = None;
        }
        if self
            .tab_cycle
            .as_ref()
            .is_some_and(|cycle| cycle.order.iter().any(|index| *index >= specs.len()))
        {
            self.tab_cycle = None;
        }
        // Mouse states stay with their position, so hovering survives relabelling.
        self.tabs.truncate(specs.len());
        for (index, spec) in specs.into_iter().enumerate() {
            match self.tabs.get_mut(index) {
                Some(tab) => tab.spec = spec,
                None => self.tabs.push(ChatTab::new(spec)),
            }
        }
        self.active_tab = active.filter(|index| *index < self.tabs.len());
        if self
            .tab_menu
            .as_ref()
            .is_some_and(|menu| menu.index >= self.tabs.len())
        {
            self.tab_menu = None;
        }
        ctx.notify();
    }

    /// The text of the placeholder chat content.
    pub fn set_placeholder(&mut self, lines: Vec<String>, ctx: &mut ViewContext<Self>) {
        if self.placeholder != lines {
            self.placeholder = lines;
            ctx.notify();
        }
    }

    /// Opens the colour editor on `kind`'s theme, in the chooser's place (M9 step 6b).
    fn edit_theme(&mut self, kind: &ThemeKind, ctx: &mut ViewContext<Self>) {
        let mode = self.theme_chooser.as_ref(ctx).mode();
        let theme = AppearanceManager::as_ref(ctx).themes().theme(kind);
        self.theme_editor
            .update(ctx, |editor, ctx| editor.open(kind, theme, mode, ctx));
        self.theme_editor_open = true;
        ctx.focus(&self.theme_editor);
        ctx.notify();
    }

    /// Opens the chooser and the colour editor on the active theme (Settings › Appearance).
    pub fn open_theme_editor(&mut self, ctx: &mut ViewContext<Self>) {
        self.open_theme_chooser(None, ctx);
        let kind = self.theme_chooser.as_ref(ctx).mode().into_theme_kind(ctx);
        self.edit_theme(&kind, ctx);
    }

    /// After a dialog over the window: the keyboard goes back to the theme chooser if it is
    /// open, else to the content.
    pub fn focus_after_dialog(&mut self, ctx: &mut ViewContext<Self>) {
        if self.theme_editor_open {
            ctx.focus(&self.theme_editor);
        } else if self.theme_chooser_open {
            ctx.focus(&self.theme_chooser);
        } else {
            self.focus_content(ctx);
        }
    }

    fn toggle_theme_chooser(&mut self, ctx: &mut ViewContext<Self>) {
        if self.theme_chooser_open {
            self.close_theme_chooser(ctx);
            ctx.focus_self();
        } else {
            self.theme_chooser_open = true;
            self.theme_chooser
                .update(ctx, |chooser, ctx| chooser.open(ctx));
            ctx.focus(&self.theme_chooser);
        }
        ctx.notify();
    }

    /// Closes the chooser as its own Close does (ends the preview, clears the search).
    fn close_theme_chooser(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.theme_chooser_open {
            return;
        }
        if self.theme_editor_open {
            self.theme_editor
                .update(ctx, |editor, ctx| editor.cancel(ctx));
        }
        self.theme_chooser_open = false;
        self.theme_chooser.update(ctx, |chooser, ctx| {
            chooser.handle_action(&ThemeChooserAction::Close, ctx)
        });
        ctx.notify();
    }

    /// Shows the tool panel's tab (without hiding it when it is already showing).
    pub fn open_tool_panel_tab(&mut self, tab: ToolPanelTab, ctx: &mut ViewContext<Self>) {
        if self.tool_panel_open && self.tool_panel.as_ref(ctx).active_tab() == tab {
            return;
        }
        self.show_tool_panel_tab(tab, ctx);
    }

    /// Shows the tab and focuses its search field, if it has one; showing the tab that is
    /// already showing hides the panel.
    fn show_tool_panel_tab(&mut self, tab: ToolPanelTab, ctx: &mut ViewContext<Self>) {
        let showing = self.tool_panel.as_ref(ctx).active_tab();
        if self.tool_panel_open && showing == tab {
            self.set_tool_panel_open(false, ctx);
            return;
        }
        self.tool_panel_open = true;
        let focused_search = self.tool_panel.update(ctx, |panel, ctx| {
            panel.set_active_tab(tab, ctx);
            panel.focus_search(ctx)
        });
        // Don't leave the focus in the search field of a tab that is no longer showing.
        if !focused_search && self.tool_panel.as_ref(ctx).has_focus(ctx) {
            ctx.focus_self();
        }
        ctx.notify();
    }

    fn set_tool_panel_open(&mut self, open: bool, ctx: &mut ViewContext<Self>) {
        self.tool_panel_open = open;
        if !open && self.tool_panel.as_ref(ctx).has_focus(ctx) {
            ctx.focus_self();
        }
        ctx.notify();
    }

    fn activate_tab(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        if index < self.tabs.len() {
            self.show_chat_content(ctx);
            ctx.emit(WorkspaceEvent::ActivateTab(index));
        }
    }

    /// The next or previous tab; the Settings tab counts as the last one.
    /// What the tab menu offers for the tab at `index`.
    fn menu_options(&self, index: usize) -> crate::tab_bar::TabMenuOptions {
        let shown = self.active_tab.filter(|_| !self.is_settings_shown());
        let active = shown == Some(index);
        crate::tab_bar::TabMenuOptions {
            pinned: self.tabs.get(index).is_some_and(|tab| tab.spec.pinned),
            left: index > 0 && self.can_move_tab(index, index - 1),
            right: self.can_move_tab(index, index + 1),
            tabs_right: self.tabs.iter().skip(index + 1).any(|tab| !tab.spec.pinned),
            active,
            split: active && self.content.is_split(),
            maximized: active && self.content.is_maximized(),
            beside: shown.is_some() && !active,
        }
    }

    /// Whether a tab may go from `from` to `to`: both in the tabs, in the same group (pinned
    /// tabs stay before the others, Warp's `clamp_to_unpinned_region`).
    pub fn can_move_tab(&self, from: usize, to: usize) -> bool {
        match (self.tabs.get(from), self.tabs.get(to)) {
            (Some(a), Some(b)) => from != to && a.spec.pinned == b.spec.pinned,
            _ => false,
        }
    }

    /// Moves a tab one place at a time to `to` (adjacent), its states with it, and tells the
    /// owner.
    fn move_tab(&mut self, from: usize, to: usize, ctx: &mut ViewContext<Self>) {
        if !self.can_move_tab(from, to) || from.abs_diff(to) != 1 {
            return;
        }
        self.tabs.swap(from, to);
        self.active_tab = self.active_tab.map(|active| match active {
            active if active == from => to,
            active if active == to => from,
            active => active,
        });
        self.tab_menu = None;
        ctx.emit(WorkspaceEvent::MoveTab { from, to });
        ctx.notify();
    }

    /// A tab is being dragged: past the middle of a neighbour of its group, the two swap
    /// (Warp's `on_tab_drag` and `calculate_updated_tab_index`, without the drags between
    /// windows).
    fn on_tab_drag(
        &mut self,
        index: usize,
        rect: pathfinder_geometry::rect::RectF,
        ctx: &mut ViewContext<Self>,
    ) {
        // The index was captured when the tab was drawn; after a swap, events can arrive
        // before the next frame. The dragged tab is the one whose state says so.
        let current = if self
            .tabs
            .get(index)
            .is_some_and(|tab| tab.draggable_state.is_dragging())
        {
            index
        } else {
            match self
                .tabs
                .iter()
                .position(|tab| tab.draggable_state.is_dragging())
            {
                Some(current) => current,
                None => return,
            }
        };
        let middle = rect.center().x();
        let position =
            |index: usize| ctx.element_position_by_id(crate::tab_bar::tab_position_id(index));
        let to = if current > 0 && position(current - 1).is_some_and(|left| middle < left.max_x()) {
            current - 1
        } else if current + 1 < self.tabs.len()
            && position(current + 1).is_some_and(|right| middle > right.min_x())
        {
            current + 1
        } else {
            return;
        };
        self.move_tab(current, to, ctx);
    }

    fn step_tab(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        let len = self.tabs.len() + usize::from(self.settings.is_some());
        if len == 0 {
            return;
        }
        let current = if self.is_settings_shown() {
            Some(self.tabs.len())
        } else {
            self.active_tab
        };
        let index = match (current, forward) {
            (Some(current), true) => (current + 1) % len,
            (Some(current), false) => (current + len - 1) % len,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        if index == self.tabs.len() {
            self.show_settings_tab(ctx);
        } else {
            self.activate_tab(index, ctx);
        }
    }

    fn render_tab_content(&self, appearance: &Appearance) -> Box<dyn Element> {
        if self.settings_shown
            && let Some((_, settings)) = &self.settings
        {
            return settings.render();
        }
        if !self.content.is_empty() && self.active_tab.is_some() {
            return self.content.render(appearance);
        }
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let title = self
            .active_tab
            .and_then(|index| self.tabs.get(index))
            .map_or_else(|| "No chat open".to_owned(), |tab| tab.spec.title.clone());
        let line = |text: String, size: f32, color| {
            Container::new(
                Text::new_inline(text, font, size)
                    .with_color(color)
                    .finish(),
            )
            .with_margin_bottom(6.)
            .finish()
        };
        Align::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(line(
                    title,
                    size + 8.,
                    theme.main_text_color(theme.background()).into_solid(),
                ))
                .with_children(self.placeholder.iter().map(|text| {
                    line(
                        text.clone(),
                        size,
                        theme.sub_text_color(theme.background()).into_solid(),
                    )
                }))
                .with_child(line(
                    "Ctrl+K open a chat · Alt+↑/↓ next chat · Ctrl+W close · \
                     Ctrl+Shift+T reopen · Ctrl+Tab next tab · Alt+1…6 tool panel"
                        .to_string(),
                    size - 1.,
                    theme.hint_text_color(theme.background()).into_solid(),
                ))
                .finish(),
        )
        .finish()
    }
}

impl Entity for Workspace {
    type Event = WorkspaceEvent;
}

impl View for Workspace {
    fn ui_name() -> &'static str {
        "Workspace"
    }

    fn keymap_context(&self, _: &AppContext) -> Context {
        let mut context = Self::default_keymap_context();
        if self.right_panel_open {
            context.set.insert(RIGHT_PANEL_OPEN);
        }
        if self.tab_cycle.is_some() {
            context.set.insert(TAB_CYCLE);
        }
        context
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let divider = internal_colors::fg_overlay_3(theme);

        let mut body = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        // As in Warp, the chooser opens beside the other panels instead of replacing them, so
        // the tool panel shows each previewed theme too.
        if self.theme_chooser_open {
            let (panel, width) = if self.theme_editor_open {
                (
                    ChildView::new(&self.theme_editor).finish(),
                    THEME_EDITOR_WIDTH,
                )
            } else {
                (
                    ChildView::new(&self.theme_chooser).finish(),
                    THEME_CHOOSER_WIDTH,
                )
            };
            body.add_child(
                Container::new(ConstrainedBox::new(panel).with_width(width).finish())
                    .with_border(Border::right(1.).with_border_fill(divider))
                    .finish(),
            );
        }
        if self.tool_panel_open {
            body.add_child(
                Container::new(ChildView::new(&self.tool_panel).finish())
                    .with_border(Border::right(1.).with_border_fill(divider))
                    .finish(),
            );
        }
        body.add_child(Shrinkable::new(1., self.render_tab_content(appearance)).finish());
        if self.right_panel_open {
            body.add_child(
                Container::new(ChildView::new(&self.right_panel).finish())
                    .with_border(Border::left(1.).with_border_fill(divider))
                    .finish(),
            );
        }

        let column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(render_tab_bar(
                TabBar {
                    tabs: &self.tabs,
                    active: self.active_tab.filter(|_| !self.is_settings_shown()),
                    menu: self
                        .tab_menu
                        .as_ref()
                        .map(|menu| (menu, self.menu_options(menu.index))),
                    fixed_tab_width: self.fixed_tab_width,
                    tool_panel_open: self.tool_panel_open,
                    tool_panel_mouse_state: &self.tool_panel_mouse_state,
                    new_tab_mouse_state: &self.new_tab_mouse_state,
                    settings_tab: self
                        .settings
                        .as_ref()
                        .map(|(tab, _)| (tab, self.settings_shown)),
                    settings_mouse_state: &self.settings_mouse_state,
                    settings_menu: self.settings_menu.as_ref(),
                    zoom: ml_themes::display::zoom_level(app),
                    keys: &ShortcutLabels::new(app),
                    account: self.account.as_ref().map(|account| {
                        (
                            account,
                            &self.account_mouse_state,
                            &self.account_tooltip_state,
                        )
                    }),
                    account_menu: self.account_menu.as_ref(),
                    window_buttons: window_controls::render(
                        self.window,
                        &self.window_buttons,
                        |button, ctx| ctx.dispatch_typed_action(WorkspaceAction::Window(button)),
                        app,
                    ),
                    macos_buttons: window_controls::buttons_side(app, self.window)
                        == ButtonsSide::Left,
                    close_left: *TabSettings::as_ref(app).close_button_position.value()
                        == TabCloseButtonPosition::Left,
                    indicators: *TabSettings::as_ref(app).show_indicators.value(),
                    rename: self.rename.as_ref().map(|(index, editor)| (*index, editor)),
                },
                appearance,
            ))
            .with_child(match &self.banner {
                Some(banner) => self.render_banner(banner, appearance),
                None => warpui::elements::Empty::new().finish(),
            })
            .with_child(Shrinkable::new(1., body.finish()).finish())
            .finish();

        let mut stack = Stack::new()
            .with_child(Rect::new().with_background(theme.background()).finish())
            .with_child(column);
        if let Some(cycle) = &self.tab_cycle {
            stack.add_child(crate::tab_bar::render_tab_cycle(
                &self.tabs,
                &cycle.order,
                cycle.selected,
                appearance,
            ));
        }
        let root = stack.finish();
        if self.tab_cycle.is_none() {
            return root;
        }
        // Ctrl let go: the tab picked shows (Warp's Ctrl+Tab palette).
        warpui::elements::EventHandler::new(root)
            .on_modifier_state_changed(|ctx, _, key, state| {
                if matches!(
                    key,
                    warpui::platform::keyboard::KeyCode::ControlLeft
                        | warpui::platform::keyboard::KeyCode::ControlRight
                ) && !matches!(state, warpui::event::KeyState::Pressed)
                {
                    ctx.dispatch_typed_action(WorkspaceAction::FinishTabCycle(true));
                }
                warpui::elements::DispatchEventResult::PropagateToParent
            })
            .finish()
    }
}

impl TypedActionView for Workspace {
    type Action = WorkspaceAction;

    fn handle_action(&mut self, action: &WorkspaceAction, ctx: &mut ViewContext<Self>) {
        match *action {
            WorkspaceAction::ShowToolPanelTab(tab) => self.show_tool_panel_tab(tab, ctx),
            WorkspaceAction::BannerAction => ctx.emit(WorkspaceEvent::BannerAction),
            WorkspaceAction::TabHoverWidthStart { width, pinned } => {
                self.fixed_tab_width = Some((width, pinned));
                ctx.notify();
            }
            WorkspaceAction::TabHoverWidthEnd => {
                if self.fixed_tab_width.take().is_some() {
                    ctx.notify();
                }
            }
            WorkspaceAction::Window(button) => match button {
                WindowButton::Minimize => ctx.minimize_window(),
                WindowButton::Maximize => ctx.toggle_maximized_window(),
                WindowButton::Close => ctx.close_window(),
            },
            WorkspaceAction::ToggleToolPanel => {
                self.set_tool_panel_open(!self.tool_panel_open, ctx);
            }
            WorkspaceAction::ToggleThemeChooser => self.toggle_theme_chooser(ctx),
            WorkspaceAction::ToggleRightPanel => {
                self.right_panel_open = !self.right_panel_open;
                if !self.right_panel_open {
                    ctx.emit(WorkspaceEvent::RightPanelClosed);
                }
                ctx.notify();
            }
            WorkspaceAction::CloseRightPanel => {
                self.right_panel_open = false;
                ctx.emit(WorkspaceEvent::RightPanelClosed);
                ctx.notify();
            }
            WorkspaceAction::RightPanelResized => {
                ctx.emit(WorkspaceEvent::RightPanelResized);
            }
            WorkspaceAction::NewTab => ctx.emit(WorkspaceEvent::NewTab),
            WorkspaceAction::ActivateTab(index) => {
                self.tab_cycle = None;
                self.activate_tab(index, ctx)
            }
            WorkspaceAction::CycleTab(forward) => self.cycle_tab(forward, ctx),
            WorkspaceAction::FinishTabCycle(pick) => self.finish_tab_cycle(pick, ctx),
            WorkspaceAction::StartRename(index) => self.start_rename(index, ctx),
            WorkspaceAction::FocusPane(_)
            | WorkspaceAction::NavigatePane(_)
            | WorkspaceAction::SplitPane(_)
            | WorkspaceAction::ClosePane
            | WorkspaceAction::ToggleMaximizePane
            | WorkspaceAction::StartDragPaneDivider { .. }
            | WorkspaceAction::DragPaneDivider(_)
            | WorkspaceAction::DropPaneDivider
            | WorkspaceAction::ResetPaneSizes(_) => self.handle_pane_action(*action, ctx),
            WorkspaceAction::ActivateTabByNumber(number) => {
                if let Some(last) = self.tabs.len().checked_sub(1) {
                    let index = if number >= 9 { last } else { number - 1 };
                    self.activate_tab(index, ctx);
                }
            }
            WorkspaceAction::ActivateNextTab => self.step_tab(true, ctx),
            WorkspaceAction::ActivatePrevTab => self.step_tab(false, ctx),
            WorkspaceAction::CloseTab(index) => {
                if index < self.tabs.len() {
                    ctx.emit(WorkspaceEvent::CloseTab(index));
                }
            }
            WorkspaceAction::CloseActiveTab => {
                if self.is_settings_shown() {
                    self.close_settings_tab(ctx);
                } else if let Some(active) = self.active_tab {
                    ctx.emit(WorkspaceEvent::CloseTab(active));
                }
            }
            WorkspaceAction::OpenSettingsMenu => {
                self.settings_menu = Some(SettingsMenu::default());
                ctx.notify();
            }
            WorkspaceAction::CloseSettingsMenu => {
                self.settings_menu = None;
                ctx.notify();
            }
            WorkspaceAction::SettingsMenu(item) => {
                self.settings_menu = None;
                ctx.notify();
                match item {
                    SettingsMenuItem::Settings => ctx.emit(WorkspaceEvent::OpenSettings),
                    SettingsMenuItem::Shortcuts => ctx.emit(WorkspaceEvent::OpenShortcuts),
                    SettingsMenuItem::Themes => self.toggle_theme_chooser(ctx),
                }
            }
            WorkspaceAction::OpenSettings => ctx.emit(WorkspaceEvent::OpenSettings),
            WorkspaceAction::Zoom(Some(up)) => ml_themes::display::step_zoom(ctx, up),
            WorkspaceAction::Zoom(None) => ml_themes::display::reset_zoom(ctx),
            WorkspaceAction::ShowSettingsTab => self.show_settings_tab(ctx),
            WorkspaceAction::CloseSettingsTab => self.close_settings_tab(ctx),
            WorkspaceAction::ReopenClosedTab => ctx.emit(WorkspaceEvent::ReopenClosedTab),
            WorkspaceAction::OpenTabMenu(index) => {
                self.tab_menu = Some(TabMenu {
                    index,
                    ..TabMenu::default()
                });
                ctx.notify();
            }
            WorkspaceAction::CloseTabMenu => {
                self.tab_menu = None;
                ctx.notify();
            }
            WorkspaceAction::TabMenu { index, item } => {
                self.tab_menu = None;
                ctx.notify();
                match item {
                    TabMenuItem::MoveLeft => {
                        if let Some(to) = index.checked_sub(1) {
                            self.move_tab(index, to, ctx);
                        }
                    }
                    TabMenuItem::MoveRight => self.move_tab(index, index + 1, ctx),
                    TabMenuItem::Rename => self.start_rename(index, ctx),
                    TabMenuItem::SplitRight => {
                        self.handle_pane_action(WorkspaceAction::SplitPane(Direction::Right), ctx)
                    }
                    TabMenuItem::SplitDown => {
                        self.handle_pane_action(WorkspaceAction::SplitPane(Direction::Down), ctx)
                    }
                    TabMenuItem::ToggleMaximize => {
                        self.handle_pane_action(WorkspaceAction::ToggleMaximizePane, ctx)
                    }
                    TabMenuItem::ClosePane => {
                        self.handle_pane_action(WorkspaceAction::ClosePane, ctx)
                    }
                    TabMenuItem::MovePaneOut => {
                        if self.content.is_split() {
                            ctx.emit(WorkspaceEvent::MovePaneOut);
                        }
                    }
                    TabMenuItem::OpenBeside => ctx.emit(WorkspaceEvent::OpenBeside(index)),
                    _ => ctx.emit(match item {
                        TabMenuItem::TogglePin => WorkspaceEvent::TogglePinTab(index),
                        TabMenuItem::Close => WorkspaceEvent::CloseTab(index),
                        TabMenuItem::CloseOthers => WorkspaceEvent::CloseOtherTabs(index),
                        TabMenuItem::CloseToRight => WorkspaceEvent::CloseTabsToRight(index),
                        TabMenuItem::Reopen => WorkspaceEvent::ReopenClosedTab,
                        TabMenuItem::MoveLeft
                        | TabMenuItem::MoveRight
                        | TabMenuItem::Rename
                        | TabMenuItem::SplitRight
                        | TabMenuItem::SplitDown
                        | TabMenuItem::ToggleMaximize
                        | TabMenuItem::MovePaneOut
                        | TabMenuItem::ClosePane
                        | TabMenuItem::OpenBeside => {
                            return;
                        }
                    }),
                }
            }
            WorkspaceAction::DragTab { index, rect } => self.on_tab_drag(index, rect, ctx),
            WorkspaceAction::DropTab => ctx.notify(),
            WorkspaceAction::MoveActiveTab(right) => {
                if let Some(index) = self.active_tab.filter(|_| !self.is_settings_shown()) {
                    let to = if right {
                        Some(index + 1)
                    } else {
                        index.checked_sub(1)
                    };
                    if let Some(to) = to {
                        self.move_tab(index, to, ctx);
                    }
                }
            }
            WorkspaceAction::OpenAccountMenu => ctx.emit(WorkspaceEvent::AccountMenu),
            WorkspaceAction::CloseAccountMenu => {
                self.account_menu = None;
                ctx.notify();
            }
            WorkspaceAction::AccountMenu(item) => {
                self.account_menu = None;
                ctx.notify();
                ctx.emit(match item {
                    AccountMenuItem::Account(index) => WorkspaceEvent::ShowAccount(index),
                    AccountMenuItem::Add => WorkspaceEvent::AddAccount,
                    AccountMenuItem::Details => WorkspaceEvent::AccountDetails,
                });
            }
        }
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
