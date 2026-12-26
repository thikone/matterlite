// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code.

//! The right-click menu of text (ReportedIssues.md COMP-001): Cut, Copy, Paste and Select all,
//! each only when it can be done. Text fields ([`crate::EditorView`]) and the file view
//! (`ml_file_views::FileView`) open it at the pointer; the host does what an item does.

use pathfinder_geometry::vector::Vector2F;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::menu::{MenuItem, menu_states, render_menu};
use warp_core::ui::shortcut::keystroke_label;
use warpui::elements::{
    ChildAnchor, Dismiss, MouseStateHandle, OffsetPositioning, ParentElement,
    PositionedElementAnchor, PositionedElementOffsetBounds, SavePosition, Stack,
};
use warpui::keymap::Keystroke;
use warpui::{Action, Element};

const MENU_WIDTH: f32 = 200.;

/// An item of the text menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextMenuItem {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl TextMenuItem {
    pub fn label(self) -> &'static str {
        match self {
            TextMenuItem::Cut => "Cut",
            TextMenuItem::Copy => "Copy",
            TextMenuItem::Paste => "Paste",
            TextMenuItem::SelectAll => "Select all",
        }
    }

    /// The item's keys where they can't be changed (`cmdorctrl-x`, ...), as shown.
    pub fn fixed_shortcut(self) -> Option<String> {
        let keys = match self {
            TextMenuItem::Cut => "cmdorctrl-x",
            TextMenuItem::Copy => "cmdorctrl-c",
            TextMenuItem::Paste => "cmdorctrl-v",
            TextMenuItem::SelectAll => "cmdorctrl-a",
        };
        Keystroke::parse(keys)
            .ok()
            .map(|keys| keystroke_label(&keys, cfg!(target_os = "macos")))
    }
}

/// What the text under the pointer allows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextOffer {
    /// Text is selected.
    pub selection: bool,
    /// The text can be changed.
    pub editable: bool,
    /// The clipboard holds something the host pastes.
    pub paste: bool,
}

/// The items offered, in groups: Cut and Copy with a selection (Cut only where the text can be
/// changed), Paste with something to paste where it can be changed, and Select all always.
pub fn offered(offer: TextOffer) -> Vec<Vec<TextMenuItem>> {
    let mut edit = Vec::new();
    if offer.selection && offer.editable {
        edit.push(TextMenuItem::Cut);
    }
    if offer.selection {
        edit.push(TextMenuItem::Copy);
    }
    if offer.paste && offer.editable {
        edit.push(TextMenuItem::Paste);
    }
    [edit, vec![TextMenuItem::SelectAll]]
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect()
}

/// The open text menu.
pub struct TextMenu {
    /// Its top left corner, relative to the host's saved position.
    pub at: Vector2F,
    groups: Vec<Vec<TextMenuItem>>,
    states: Vec<MouseStateHandle>,
}

impl TextMenu {
    pub fn new(at: Vector2F, offer: TextOffer) -> Self {
        let groups = offered(offer);
        let states = menu_states(groups.iter().map(Vec::len).sum());
        Self { at, groups, states }
    }

    /// The items, in groups.
    pub fn items(&self) -> &[Vec<TextMenuItem>] {
        &self.groups
    }
}

/// The host's `content`, its position saved under `position_id`, with the open `menu` over it.
/// An item dispatches `choose(item)`, a click outside the menu `close`; `shortcut` gives the
/// keys shown next to an item.
pub fn with_text_menu<A: Action + Clone>(
    content: Box<dyn Element>,
    position_id: &str,
    menu: Option<&TextMenu>,
    choose: fn(TextMenuItem) -> A,
    close: A,
    shortcut: impl Fn(TextMenuItem) -> Option<String>,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let content = SavePosition::new(content, position_id).finish();
    let Some(menu) = menu else {
        return content;
    };
    let groups = menu
        .groups
        .iter()
        .map(|group| {
            group
                .iter()
                .map(|&item| {
                    MenuItem::new(item.label(), choose(item))
                        .with_shortcut(shortcut(item))
                        .into()
                })
                .collect()
        })
        .collect();
    let card = render_menu(groups, &menu.states, MENU_WIDTH, appearance);
    let card = Dismiss::new(card)
        .on_dismiss(move |ctx, _| ctx.dispatch_typed_action(close.clone()))
        .finish();
    Stack::new()
        .with_child(content)
        .with_positioned_overlay_child(
            card,
            OffsetPositioning::offset_from_save_position_element(
                position_id,
                menu.at,
                PositionedElementOffsetBounds::WindowByPosition,
                PositionedElementAnchor::TopLeft,
                ChildAnchor::TopLeft,
            ),
        )
        .finish()
}

#[cfg(test)]
#[path = "text_menu_tests.rs"]
mod tests;
