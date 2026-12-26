// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code.

//! Buttons' tooltips (ReportedIssues.md UI-002): `warp_core::ui::tooltips`, and the tooltip of
//! a `ui_components` button with a shortcut's keys.

pub use warp_core::ui::tooltips::{button_tooltip, esc_label, shortcut_tooltip, tooltip_button};
use warpui::AppContext;

use crate::keybindings;

/// The tooltip of a `ui_components` button (which waits for the buttons' delay too): `label`,
/// with the shortcut `name`'s keys when they are a single keystroke (it shows one).
pub fn component_tooltip(
    app: &AppContext,
    label: &str,
    name: Option<&str>,
) -> ui_components::button::Tooltip {
    let keys = name
        .and_then(|name| keybindings::keys(app, name))
        .filter(|keys| keys.len() == 1)
        .and_then(|keys| keys.into_iter().next());
    ui_components::button::Tooltip::plain(label).with_keys(keys)
}
