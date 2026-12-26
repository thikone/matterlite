// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code.

//! Buttons' tooltips (ReportedIssues.md UI-002): what a click does and the button's shortcut,
//! shown after the pointer rests on the button for the delay set on the Appearance page
//! (`appearance.tooltips.button_delay_ms`), and not at all when it is 0. WarpUI's `Button`
//! waits for it itself; [`tooltip_button`] does the same for a button its host draws.

use warp_core::ui::appearance::Appearance;
use warpui::elements::{Hoverable, MouseStateHandle, ParentElement, Stack};
use warpui::ui_components::button::{ButtonTooltipPosition, tooltip_delay, tooltip_positioning};
use warpui::ui_components::components::UiComponent as _;
use warpui::{AppContext, Element, SingletonEntity as _};

use crate::keybindings;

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
    let esc = warpui::keymap::Keystroke::parse("escape").expect("escape parses");
    keybindings::keystroke_label(&esc, cfg!(target_os = "macos"))
}

/// A button's tooltip with the keys of the shortcut `name` as bound now, if it has any.
pub fn shortcut_tooltip(app: &AppContext, label: &str, name: &str) -> Box<dyn Element> {
    button_tooltip(
        Appearance::as_ref(app),
        label,
        keybindings::label(app, name),
    )
}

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
    ui_components::button::Tooltip {
        params: ui_components::tooltip::Params {
            label: label.to_owned().into(),
            options: ui_components::tooltip::Options {
                keyboard_shortcut: keys,
            },
        },
        alignment: ui_components::button::TooltipAlignment::Center,
    }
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
