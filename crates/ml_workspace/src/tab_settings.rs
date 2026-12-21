// SPDX-License-Identifier: AGPL-3.0-only
// The settings are Warp's (`app/src/workspace/tab_settings.rs`, `app/src/settings/mod.rs`
// `CtrlTabBehavior` @ 5bb7bcc6a): where new tabs go, the close button's side, the activity
// indicators and what Ctrl+Tab does; the code is new.

//! The tab bar's settings in `settings.toml` (`[tabs]`, M9 step 8b).

use settings::SupportedPlatforms;
use settings::macros::define_settings_group;

/// Where a new tab goes (Warp's `NewTabPlacement`).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "Where new tabs go.", rename_all = "snake_case")]
pub enum NewTabPlacement {
    /// Right after the active tab.
    #[default]
    AfterCurrentTab,
    /// After all the tabs.
    AfterAllTabs,
}

/// Which side of a tab its close button is on (Warp's `TabCloseButtonPosition`).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "The side of a tab its close button is on.",
    rename_all = "snake_case"
)]
pub enum TabCloseButtonPosition {
    #[default]
    Right,
    Left,
}

/// What Ctrl+Tab does (Warp's `CtrlTabBehavior`, without its sessions).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "What Ctrl+Tab does.", rename_all = "snake_case")]
pub enum CtrlTabBehavior {
    /// The tabs in the order they were last shown, picked when Ctrl is let go.
    #[default]
    MostRecentTab,
    /// The next tab to the right (Ctrl+Shift+Tab: to the left).
    NextTab,
}

define_settings_group!(TabSettings, settings: [
    new_tab_placement: NewTabPlacementSetting {
        type: NewTabPlacement,
        default: NewTabPlacement::AfterCurrentTab,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "tabs.new_tab_placement",
        description: "Where a new chat tab goes: right after the active tab, or after all the tabs.",
    },
    close_button_position: TabCloseButtonPositionSetting {
        type: TabCloseButtonPosition,
        default: TabCloseButtonPosition::Right,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "tabs.close_button_position",
        description: "Which end of a tab its close button is on.",
    },
    show_indicators: ShowIndicators {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "tabs.show_indicators",
        description: "Show unread marks, mention counts and who is typing on the tabs.",
    },
    ctrl_tab: CtrlTabBehaviorSetting {
        type: CtrlTabBehavior,
        default: CtrlTabBehavior::MostRecentTab,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "tabs.ctrl_tab",
        description: "What Ctrl+Tab does: go through the tabs in the order they were last shown (the one picked when Ctrl is let go), or to the next tab.",
    },
]);
