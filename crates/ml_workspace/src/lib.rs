// SPDX-License-Identifier: AGPL-3.0-only

//! MatterLite's Warp-style window shell (MatterLite.md §10.2): chat tab bar, tool panel with a
//! toolbelt, tab content and right panel. Panes are placeholders until the features land.

mod alternative_keys;
mod buttons;
mod drop_target;
pub mod keybindings;
mod pane_group;
pub mod pane_tree;
mod right_panel;
pub mod search_bar;
pub mod settings_page;
mod tab_bar;
pub mod tab_settings;
mod tool_panel;
pub mod tooltips;
pub mod window_controls;
mod workspace;

pub use buttons::icon_button_with_color;
pub use drop_target::DropTarget;
pub use search_bar::{
    Matcher, SearchBarEvent, SearchBarOptions, SearchBarView, ToggleGroup, ToggleSpec,
};
pub use tab_bar::{
    AccountBadge, AccountEntry, AccountMark, AccountMenuItem, ConnectionStatus, SettingsMenuItem,
    TabBadge, TabLeading, TabMenuItem, TabSpec,
};
pub use tool_panel::{ToolPane, ToolPanel, ToolPanelTab, ViewPane};
pub use window_controls::{WindowButton, WindowButtonStates, WindowFrame};
pub use workspace::{Banner, Workspace, WorkspaceAction, WorkspaceEvent, init};

/// Call from the app's `on_window_resized`: the maximize/restore button follows the window.
pub fn window_resized(app: &mut warpui::AppContext) {
    use warpui::SingletonEntity as _;
    WindowFrame::handle(app).update(app, |frame, ctx| frame.window_resized(ctx));
}

/// Height of the tab bar, without its 1-px bottom border.
pub const TAB_BAR_HEIGHT: f32 = 34.;
/// Height of the tool panel and right panel headers; matches the tab bar.
pub const PANEL_HEADER_HEIGHT: f32 = TAB_BAR_HEIGHT;
