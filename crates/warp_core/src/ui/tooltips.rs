// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code.

//! Buttons' tooltips (ReportedIssues.md UI-002): what a click does and the button's shortcut,
//! shown after the pointer rests on the button for the delay set on the Appearance page
//! (`appearance.tooltips.button_delay_ms`), and not at all when it is 0. WarpUI's `Button`
//! waits for it itself; [`tooltip_button`] does the same for a button its host draws.
//! Here rather than in `ml_workspace`, so the theme dialogs (`ml_themes`) can use them too.

use warpui_core::elements::{Hoverable, MouseStateHandle, ParentElement, Stack};
use warpui_core::keymap::Keystroke;
use warpui_core::ui_components::button::{
    ButtonTooltipPosition, tooltip_delay, tooltip_positioning,
};
use warpui_core::ui_components::components::UiComponent as _;
use warpui_core::{AppContext, Element, SingletonEntity as _};

use super::appearance::Appearance;
use super::shortcut;

/// A button's tooltip: `label`, with `shortcut` under it when it has one.
pub fn button_tooltip(
    appearance: &Appearance,
    label: &str,
    shortcut: Option<String>,
) -> Box<dyn Element> {
    let builder = appearance.ui_builder();
    match shortcut {
        Some(shortcut) => builder
            .tool_tip_with_sublabel(label.to_owned(), shortcut)
            .build()
            .finish(),
        None => builder.tool_tip(label.to_owned()).build().finish(),
    }
}

/// Esc as tooltips show it, for a button Esc does the same as (a fixed key).
pub fn esc_label() -> String {
    let esc = Keystroke::parse("escape").expect("escape parses");
    shortcut::keystroke_label(&esc, cfg!(target_os = "macos"))
}

/// A button's tooltip with the keys of the shortcut `name` as bound now, if it has any.
pub fn shortcut_tooltip(app: &AppContext, label: &str, name: &str) -> Box<dyn Element> {
    button_tooltip(Appearance::as_ref(app), label, shortcut::label(app, name))
}

/// A button its host draws, with `tooltip` at `position` after the buttons' delay. `draw` gets
/// whether the pointer is over the button, at once, for its hover look.
pub fn tooltip_button(
    state: MouseStateHandle,
    tooltip: Box<dyn Element>,
    position: ButtonTooltipPosition,
    draw: impl FnOnce(bool) -> Box<dyn Element>,
) -> Hoverable {
    let delay = tooltip_delay();
    let hoverable = Hoverable::new(state, move |state| {
        let button = draw(state.is_mouse_over_element());
        // `is_hovered` comes after the delay
        if delay.is_none() || !state.is_hovered() {
            return button;
        }
        let mut stack = Stack::new();
        stack.add_child(button);
        stack.add_positioned_overlay_child(tooltip, tooltip_positioning(position));
        stack.finish()
    });
    match delay.filter(|delay| !delay.is_zero()) {
        Some(delay) => hoverable.with_hover_in_delay(delay),
        None => hoverable,
    }
}
