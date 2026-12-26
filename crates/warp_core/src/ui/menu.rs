// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code.

//! MatterLite's menus as one look: a card of rows in groups split by lines. An item has its
//! label (with an optional second line), a mark before it, a badge and its shortcut after it, a
//! hover background, and a bar on the left when it is the current choice. The host keeps the
//! items' mouse states ([`menu_states`]), wraps the card in a `Dismiss` with its own close
//! action and places it with its own positioning.

use std::borrow::Cow;

use warpui_core::elements::{
    Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Empty, Expanded, Flex,
    Hoverable, MouseStateHandle, ParentElement, Radius, Text,
};
use warpui_core::fonts::{Properties, Weight};
use warpui_core::platform::Cursor;
use warpui_core::text_layout::ClipConfig;
use warpui_core::{Action, Element};

use super::appearance::Appearance;
use super::theme::Fill;

/// The current item's bar on the left; other items keep the room, so labels line up.
const CURRENT_BAR: f32 = 3.;
/// A row's padding from the card's sides, the bar included.
const SIDE_PADDING: f32 = 12.;
const VERTICAL_PADDING: f32 = 6.;

/// An item of a menu.
pub struct MenuItem<A> {
    /// What the item reads.
    pub label: Cow<'static, str>,
    /// A second, smaller line under the label (an account's server).
    pub sublabel: Option<String>,
    /// Its shortcut as shown ("Ctrl+C"), on the right.
    pub shortcut: Option<String>,
    /// A mark before the label (a colour dot, an avatar).
    pub leading: Option<Box<dyn Element>>,
    /// A badge after the label, before the shortcut (an unread count).
    pub trailing: Option<Box<dyn Element>>,
    /// Drawn in the error colour (Delete).
    pub danger: bool,
    /// The label in bold (unread).
    pub bold: bool,
    /// The current choice: marked by the bar on the left.
    pub current: bool,
    /// Dispatched on a click.
    pub action: A,
}

impl<A> MenuItem<A> {
    pub fn new(label: impl Into<Cow<'static, str>>, action: A) -> Self {
        Self {
            label: label.into(),
            sublabel: None,
            shortcut: None,
            leading: None,
            trailing: None,
            danger: false,
            bold: false,
            current: false,
            action,
        }
    }

    pub fn with_sublabel(mut self, sublabel: impl Into<String>) -> Self {
        self.sublabel = Some(sublabel.into());
        self
    }

    pub fn with_shortcut(mut self, shortcut: Option<String>) -> Self {
        self.shortcut = shortcut;
        self
    }

    pub fn with_leading(mut self, leading: Option<Box<dyn Element>>) -> Self {
        self.leading = leading;
        self
    }

    pub fn with_trailing(mut self, trailing: Option<Box<dyn Element>>) -> Self {
        self.trailing = trailing;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }

    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }
}

/// A row of a menu: an item, or a row the host draws (the settings menu's zoom buttons).
pub enum MenuRow<A> {
    Item(MenuItem<A>),
    Custom(Box<dyn Element>),
}

impl<A> From<MenuItem<A>> for MenuRow<A> {
    fn from(item: MenuItem<A>) -> Self {
        MenuRow::Item(item)
    }
}

/// Mouse states for `count` items, kept by the host from one render to the next.
pub fn menu_states(count: usize) -> Vec<MouseStateHandle> {
    (0..count).map(|_| MouseStateHandle::default()).collect()
}

/// The menu card: `groups` of rows, empty groups left out, `width` wide. `states` holds one
/// mouse state per item in order (custom rows take none); items past its end are not drawn.
pub fn render_menu<A: Action + Clone>(
    groups: Vec<Vec<MenuRow<A>>>,
    states: &[MouseStateHandle],
    width: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let line = theme.surface_3();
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
        for row in group {
            match row {
                MenuRow::Item(item) => {
                    let Some(state) = states.next() else { break };
                    column.add_child(render_item(item, state, appearance));
                }
                MenuRow::Custom(element) => column.add_child(
                    Container::new(element)
                        .with_horizontal_padding(SIDE_PADDING)
                        .with_vertical_padding(VERTICAL_PADDING / 2.)
                        .finish(),
                ),
            }
        }
    }
    menu_card(column.finish(), width, appearance)
}

/// The menu's card around `content`, `width` wide: for a list drawn by its host (History's
/// focus menu) in the menus' look.
pub fn menu_card(
    content: Box<dyn Element>,
    width: f32,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    Container::new(ConstrainedBox::new(content).with_width(width).finish())
        .with_vertical_padding(4.)
        .with_background(theme.surface_1())
        .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish()
}

/// The fills of a menu's rows, for a list drawn by its host in the menus' look.
#[derive(Clone, Copy, Debug)]
pub struct MenuColors {
    /// The current choice's bar.
    pub accent: Fill,
    /// A hovered row.
    pub hover: Fill,
    /// The card.
    pub plain: Fill,
}

impl MenuColors {
    pub fn of(appearance: &Appearance) -> Self {
        let theme = appearance.theme();
        Self {
            accent: theme.accent(),
            hover: theme.surface_2(),
            plain: theme.surface_1(),
        }
    }

    /// A row's bar on the left: the accent for the current choice, else the row's own fill.
    pub fn current_bar(&self, current: bool, hovered: bool) -> Border {
        let fill = if current {
            self.accent
        } else if hovered {
            self.hover
        } else {
            self.plain
        };
        Border::left(CURRENT_BAR).with_border_fill(fill)
    }

    /// A row's padding on its left, for its bar and its own `indent`.
    pub fn left_padding(indent: f32) -> f32 {
        SIDE_PADDING - CURRENT_BAR + indent
    }
}

fn render_item<A: Action + Clone>(
    item: MenuItem<A>,
    state: &MouseStateHandle,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.surface_1();
    let text = if item.danger {
        theme.chat().error_text
    } else {
        theme.main_text_color(background).into_solid()
    };
    let sub = theme.sub_text_color(background).into_solid();
    let colors = MenuColors::of(appearance);
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let MenuItem {
        label,
        sublabel,
        shortcut,
        leading,
        trailing,
        bold,
        current,
        action,
        ..
    } = item;
    let weight = if bold { Weight::Bold } else { Weight::Normal };
    Hoverable::new(state.clone(), move |state| {
        let mut text_column = Flex::column().with_child(
            Text::new_inline(label, font, size)
                .with_color(text)
                .with_style(Properties::default().weight(weight))
                .with_clip(ClipConfig::ellipsis())
                .finish(),
        );
        if let Some(sublabel) = sublabel {
            text_column.add_child(
                Text::new_inline(sublabel, font, size - 2.)
                    .with_color(sub)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
        }
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.);
        if let Some(leading) = leading {
            row.add_child(leading);
        }
        // the label takes the free width, so badges and shortcuts line up
        row.add_child(Expanded::new(1., text_column.finish()).finish());
        if let Some(trailing) = trailing {
            row.add_child(trailing);
        }
        if let Some(shortcut) = shortcut {
            row.add_child(
                Text::new_inline(shortcut, font, size - 2.)
                    .with_color(sub)
                    .finish(),
            );
        }
        let hovered = state.is_hovered();
        let mut container = Container::new(row.finish())
            .with_padding_left(MenuColors::left_padding(0.))
            .with_padding_right(SIDE_PADDING)
            .with_vertical_padding(VERTICAL_PADDING)
            .with_border(colors.current_bar(current, hovered));
        if hovered {
            container = container.with_background(colors.hover);
        }
        container.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}
