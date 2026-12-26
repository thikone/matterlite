// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code.

//! MatterLite's menus as one look: a card of items in groups split by lines, each item with
//! its label, its shortcut on the right and a hover background. The host keeps the items'
//! mouse states ([`menu_states`]), wraps the card in a `Dismiss` with its own close action and
//! places it with its own positioning.

use std::borrow::Cow;

use warpui_core::elements::{
    Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Empty, Expanded, Flex,
    Hoverable, MouseStateHandle, ParentElement, Radius, Text,
};
use warpui_core::platform::Cursor;
use warpui_core::{Action, Element};

use super::appearance::Appearance;

/// An item of a menu.
#[derive(Clone, Debug)]
pub struct MenuItem<A> {
    /// What the item reads.
    pub label: Cow<'static, str>,
    /// Its shortcut as shown ("Ctrl+C"), on the right.
    pub shortcut: Option<String>,
    /// Drawn in the error colour (Delete).
    pub danger: bool,
    /// Dispatched on a click.
    pub action: A,
}

impl<A> MenuItem<A> {
    pub fn new(label: impl Into<Cow<'static, str>>, action: A) -> Self {
        Self {
            label: label.into(),
            shortcut: None,
            danger: false,
            action,
        }
    }

    pub fn with_shortcut(mut self, shortcut: Option<String>) -> Self {
        self.shortcut = shortcut;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

/// Mouse states for `count` items, kept by the host from one render to the next.
pub fn menu_states(count: usize) -> Vec<MouseStateHandle> {
    (0..count).map(|_| MouseStateHandle::default()).collect()
}

/// The menu card: `groups` of items, empty groups left out, `width` wide. `states` holds one
/// mouse state per item in order; items past its end are not drawn.
pub fn render_menu<A: Action + Clone>(
    groups: Vec<Vec<MenuItem<A>>>,
    states: &[MouseStateHandle],
    width: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.surface_1();
    let text = theme.main_text_color(background).into_solid();
    let sub = theme.sub_text_color(background).into_solid();
    let danger = theme.chat().error_text;
    let hover = theme.surface_2();
    let line = theme.surface_3();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    let mut states = states.iter();
    let groups = groups.into_iter().filter(|group| !group.is_empty());
    for (index, group) in groups.enumerate() {
        if index > 0 {
            column.add_child(
                Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_height(1.)
                        .finish(),
                )
                .with_background(line)
                .with_vertical_margin(4.)
                .finish(),
            );
        }
        for item in group {
            let Some(state) = states.next() else { break };
            let color = if item.danger { danger } else { text };
            let MenuItem {
                label,
                shortcut,
                action,
                ..
            } = item;
            column.add_child(
                Hoverable::new(state.clone(), move |state| {
                    let mut row = Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(16.)
                        .with_child(
                            Expanded::new(
                                1.,
                                Text::new_inline(label.clone(), font, size)
                                    .with_color(color)
                                    .finish(),
                            )
                            .finish(),
                        );
                    if let Some(shortcut) = &shortcut {
                        row.add_child(
                            Text::new_inline(shortcut.clone(), font, size - 2.)
                                .with_color(sub)
                                .finish(),
                        );
                    }
                    let mut container = Container::new(row.finish())
                        .with_horizontal_padding(12.)
                        .with_vertical_padding(6.);
                    if state.is_hovered() {
                        container = container.with_background(hover);
                    }
                    container.finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .finish(),
            );
        }
    }
    Container::new(
        ConstrainedBox::new(column.finish())
            .with_width(width)
            .finish(),
    )
    .with_vertical_padding(4.)
    .with_background(background)
    .with_border(Border::all(1.).with_border_fill(line))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
    .finish()
}
