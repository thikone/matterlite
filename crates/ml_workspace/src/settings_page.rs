// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/settings_view/settings_page.rs` and the sidebar of
// `app/src/settings_view/mod.rs` @ 5bb7bcc6a (page title, bold sub-headers, a label with its
// description on the left and the control on the right, page buttons with a match count, the
// all-words search rule of `search_terms_match`); the code is new.

//! Building blocks of a settings page (MatterLite.md §10.2, M9): the app builds its pages from
//! these, each control reporting its clicks as the page's own typed actions.

use pathfinder_geometry::vector::vec2f;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warp_core::ui::theme::Fill as ThemeFill;
use warpui::elements::{
    Align, Border, ChildAnchor, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CornerRadius, CrossAxisAlignment, Empty, Expanded, Flex, Hoverable, MainAxisSize,
    MouseStateHandle, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Radius,
    ScrollbarWidth, Shrinkable, Stack, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::ui_components::components::UiComponent;
use warpui::ui_components::switch::SwitchStateHandle;
use warpui::{Action, Element};

/// Warp's padding around a page.
pub const PAGE_PADDING: f32 = 28.;
/// A page's widest content; wider panes leave the rest empty (Warp's `MAX_PAGE_WIDTH`).
pub const MAX_PAGE_WIDTH: f32 = 800.;
pub const SIDEBAR_WIDTH: f32 = 210.;
const PAGE_TITLE_SIZE: f32 = 20.;
const SUB_HEADER_SIZE: f32 = 15.;
/// Space under each setting (Warp's `HEADER_PADDING`).
const ROW_SPACING: f32 = 18.;
const DESCRIPTION_SIZE_DELTA: f32 = 1.;
/// A dropdown's width, and its open list's.
const DROPDOWN_WIDTH: f32 = 240.;
/// Longer lists scroll, this high.
const DROPDOWN_MAX_ROWS: usize = 12;
/// The space above and under an option's text.
const DROPDOWN_ROW_PADDING: f32 = 5.;
const DROPDOWN_MAX_HEIGHT: f32 = 320.;

/// The page's title at its top.
pub fn page_title(appearance: &Appearance, title: &str) -> Box<dyn Element> {
    let theme = appearance.theme();
    Container::new(
        Text::new_inline(
            title.to_owned(),
            appearance.ui_font_family(),
            PAGE_TITLE_SIZE,
        )
        .with_color(theme.main_text_color(theme.background()).into_solid())
        .with_style(Properties::default().weight(Weight::Bold))
        .finish(),
    )
    .with_margin_bottom(ROW_SPACING)
    .finish()
}

/// A section's header, above a rule.
pub fn sub_header(appearance: &Appearance, text: &str, first: bool) -> Box<dyn Element> {
    let theme = appearance.theme();
    let mut container = Container::new(
        Text::new_inline(
            text.to_owned(),
            appearance.ui_font_family(),
            SUB_HEADER_SIZE,
        )
        .with_color(theme.main_text_color(theme.background()).into_solid())
        .with_style(Properties::default().weight(Weight::Semibold))
        .finish(),
    )
    .with_padding_bottom(6.)
    .with_margin_bottom(12.)
    .with_border(Border::bottom(1.).with_border_fill(theme.outline()));
    if !first {
        container = container.with_margin_top(10.);
    }
    container.finish()
}

/// One setting: its label and description at the left, its control at the right. A disabled
/// setting is drawn faded.
pub fn setting_row(
    appearance: &Appearance,
    label: &str,
    description: &str,
    control: Box<dyn Element>,
    enabled: bool,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size() + 1.;
    let mut main = theme.main_text_color(theme.background()).into_solid();
    let mut sub = theme.sub_text_color(theme.background()).into_solid();
    if !enabled {
        main.a /= 2;
        sub.a /= 2;
    }
    // The label wraps like the description: a narrow page (a panel open beside it) cuts
    // nothing off.
    let mut text = Flex::column().with_child(
        Text::new(label.to_owned(), font, size)
            .with_color(main)
            .finish(),
    );
    if !description.is_empty() {
        text.add_child(
            Container::new(
                Text::new(
                    description.to_owned(),
                    font,
                    size - DESCRIPTION_SIZE_DELTA - 1.,
                )
                .with_color(sub)
                .finish(),
            )
            .with_margin_top(3.)
            .finish(),
        );
    }
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.,
                    Container::new(text.finish())
                        .with_padding_right(24.)
                        .finish(),
                )
                .finish(),
            )
            .with_child(control)
            .finish(),
    )
    .with_margin_bottom(ROW_SPACING)
    .finish()
}

/// Warp's switch, reporting `action` when clicked.
pub fn switch<A: Action + Clone>(
    appearance: &Appearance,
    state: &SwitchStateHandle,
    checked: bool,
    enabled: bool,
    action: A,
) -> Box<dyn Element> {
    let switch = appearance
        .ui_builder()
        .switch(state.clone())
        .check(checked)
        .with_disabled(!enabled)
        .build();
    if !enabled {
        return switch.finish();
    }
    switch
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
}

/// A bordered button with a label, e.g. "Choose…", and `tooltip`: what a click does, after
/// the buttons' delay (ReportedIssues.md UI-002), also while it can't be clicked.
pub fn text_button<A: Action + Clone>(
    appearance: &Appearance,
    state: &MouseStateHandle,
    label: &str,
    tooltip: &str,
    enabled: bool,
    action: A,
) -> Box<dyn Element> {
    let theme = appearance.theme().clone();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let label = label.to_owned();
    let tip = crate::tooltips::button_tooltip(appearance, tooltip, None);
    let button = crate::tooltips::tooltip_button(
        state.clone(),
        tip,
        ButtonTooltipPosition::Above,
        move |over| {
            let mut text = theme.main_text_color(theme.background()).into_solid();
            if !enabled {
                text.a /= 2;
            }
            let mut container = Container::new(
                Text::new_inline(label.clone(), font, size)
                    .with_color(text)
                    .finish(),
            )
            .with_horizontal_padding(12.)
            .with_vertical_padding(5.)
            .with_border(Border::all(1.).with_border_fill(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if enabled && over {
                container = container.with_background(theme.surface_2());
            }
            container.finish()
        },
    );
    if !enabled {
        return button.finish();
    }
    button
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
}

/// A dropdown: the chosen option with a chevron; clicking it reports `open`. The open list is
/// [`dropdown_menu`], laid over it by the caller.
pub fn dropdown_button<A: Action + Clone>(
    appearance: &Appearance,
    state: &MouseStateHandle,
    text: &str,
    open: bool,
    enabled: bool,
    action: A,
) -> Box<dyn Element> {
    let theme = appearance.theme().clone();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let text = text.to_owned();
    let button = Hoverable::new(state.clone(), move |mouse| {
        let mut color = theme.main_text_color(theme.background()).into_solid();
        if !enabled {
            color.a /= 2;
        }
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(
                Expanded::new(
                    1.,
                    Text::new_inline(text.clone(), font, size)
                        .with_color(color)
                        .finish(),
                )
                .finish(),
            )
            .with_child(
                Container::new(
                    ConstrainedBox::new(
                        Icon::ChevronDown
                            .to_warpui_icon(ThemeFill::Solid(color))
                            .finish(),
                    )
                    .with_width(12.)
                    .with_height(12.)
                    .finish(),
                )
                .with_margin_left(8.)
                .finish(),
            )
            .finish();
        let border = if open {
            theme.accent()
        } else {
            theme.outline()
        };
        let mut container = Container::new(row)
            .with_horizontal_padding(10.)
            .with_vertical_padding(5.)
            .with_border(Border::all(1.).with_border_fill(border))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
        if enabled && (mouse.is_hovered() || open) {
            container = container.with_background(theme.surface_2());
        }
        // A set width: the row expands its text, and a control has no width of its own.
        ConstrainedBox::new(container.finish())
            .with_width(DROPDOWN_WIDTH)
            .finish()
    });
    if !enabled {
        return button.finish();
    }
    button
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
        .finish()
}

/// The open list of a dropdown, the chosen option checked. `(dismiss, button)`: a click outside
/// reports `dismiss`, and a click on the dropdown's button (its mouse state) only that, without
/// opening the list again. A long list (the installed fonts) scrolls.
pub fn dropdown_menu<A: Action + Clone>(
    appearance: &Appearance,
    options: &[String],
    selected: usize,
    states: &[MouseStateHandle],
    scroll: &ClippedScrollStateHandle,
    choose: impl Fn(usize) -> A,
    (dismiss, button): (A, &MouseStateHandle),
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let background = theme.surface_1();
    let main = theme.main_text_color(background).into_solid();
    let hover = theme.surface_2();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for (index, (option, state)) in options.iter().zip(states).enumerate() {
        let option = option.clone();
        let action = choose(index);
        let checked = index == selected;
        column.add_child(
            Hoverable::new(state.clone(), move |mouse| {
                let check: Box<dyn Element> = if checked {
                    ConstrainedBox::new(Icon::Check.to_warpui_icon(ThemeFill::Solid(main)).finish())
                        .with_width(11.)
                        .with_height(11.)
                        .finish()
                } else {
                    Empty::new().finish()
                };
                let row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        ConstrainedBox::new(Align::new(check).left().finish())
                            .with_width(18.)
                            .finish(),
                    )
                    .with_child(
                        Shrinkable::new(
                            1.,
                            Text::new_inline(option.clone(), font, size)
                                .with_color(main)
                                .finish(),
                        )
                        .finish(),
                    )
                    .finish();
                let mut container = Container::new(row)
                    .with_horizontal_padding(10.)
                    .with_vertical_padding(DROPDOWN_ROW_PADDING);
                if mouse.is_hovered() {
                    container = container.with_background(hover);
                }
                container.finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
            .finish(),
        );
    }
    let list = if options.len() > DROPDOWN_MAX_ROWS {
        ConstrainedBox::new(
            ClippedScrollable::vertical(
                scroll.clone(),
                column.finish(),
                ScrollbarWidth::Auto,
                theme.nonactive_ui_detail().into(),
                theme.active_ui_detail().into(),
                warpui::elements::Fill::None,
            )
            .finish(),
        )
        .with_height(DROPDOWN_MAX_HEIGHT)
        .finish()
    } else {
        column.finish()
    };
    let menu = Container::new(
        ConstrainedBox::new(list)
            // A set width: an overlay is otherwise as wide as the window.
            .with_width(DROPDOWN_WIDTH)
            .finish(),
    )
    .with_vertical_padding(4.)
    .with_background(background)
    .with_border(Border::all(1.).with_border_fill(theme.surface_3()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
    .finish();
    warpui::elements::Dismiss::new(menu)
        .on_dismiss(move |ctx, _| ctx.dispatch_typed_action(dismiss.clone()))
        .with_anchor(button.clone())
        .finish()
}

/// The height of a row of [`dropdown_menu`]: a host scrolls a long list to its chosen option
/// with it.
pub fn dropdown_row_height(appearance: &Appearance) -> f32 {
    appearance.ui_font_size() * warpui::elements::DEFAULT_UI_LINE_HEIGHT_RATIO
        + 2. * DROPDOWN_ROW_PADDING
}

/// `button` with `menu` laid over it, under its right edge.
pub fn with_dropdown_menu(button: Box<dyn Element>, menu: Box<dyn Element>) -> Box<dyn Element> {
    let mut stack = Stack::new().with_child(button);
    stack.add_positioned_overlay_child(
        menu,
        OffsetPositioning::offset_from_parent(
            vec2f(0., 4.),
            ParentOffsetBounds::WindowByPosition,
            ParentAnchor::BottomRight,
            ChildAnchor::TopRight,
        ),
    );
    stack.finish()
}

/// A number with − and + buttons; a button without an action (at the limit) is faded. `name`:
/// the setting's, for the buttons' tooltips.
pub fn stepper<A: Action + Clone>(
    appearance: &Appearance,
    name: &str,
    value: &str,
    states: &[MouseStateHandle; 2],
    minus: Option<A>,
    plus: Option<A>,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size();
    let main = theme.main_text_color(theme.background()).into_solid();
    let step = |label: &'static str, state: &MouseStateHandle, action: Option<A>| {
        let theme = theme.clone();
        let enabled = action.is_some();
        let tip = if label == "+" {
            format!("One step up: {name}")
        } else {
            format!("One step down: {name}")
        };
        let tip = crate::tooltips::button_tooltip(appearance, &tip, None);
        let button = crate::tooltips::tooltip_button(
            state.clone(),
            tip,
            ButtonTooltipPosition::Above,
            move |over| {
                let mut color = main;
                if !enabled {
                    color.a /= 3;
                }
                let mut container = Container::new(
                    ConstrainedBox::new(
                        Align::new(
                            Text::new_inline(label.to_owned(), font, size + 2.)
                                .with_color(color)
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_width(24.)
                    .with_height(24.)
                    .finish(),
                )
                .with_border(Border::all(1.).with_border_fill(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                if enabled && over {
                    container = container.with_background(theme.surface_2());
                }
                container.finish()
            },
        );
        match action {
            Some(action) => button
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
                .finish(),
            None => button.finish(),
        }
    };
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(step("−", &states[0], minus))
        .with_child(
            ConstrainedBox::new(
                Align::new(
                    Text::new_inline(value.to_owned(), font, size + 1.)
                        .with_color(main)
                        .finish(),
                )
                .finish(),
            )
            .with_width(48.)
            .finish(),
        )
        .with_child(step("+", &states[1], plus))
        .finish()
}

/// A page in the settings sidebar, with the number of matching settings while searching.
pub fn nav_item<A: Action + Clone>(
    appearance: &Appearance,
    state: &MouseStateHandle,
    label: &str,
    count: Option<usize>,
    active: bool,
    action: A,
) -> Box<dyn Element> {
    let theme = appearance.theme().clone();
    let font = appearance.ui_font_family();
    let size = appearance.ui_font_size() + 1.;
    let tip =
        crate::tooltips::button_tooltip(appearance, &format!("Show the {label} settings"), None);
    let label = match count {
        Some(count) => format!("{label} ({count})"),
        None => label.to_owned(),
    };
    crate::tooltips::tooltip_button(
        state.clone(),
        tip,
        ButtonTooltipPosition::BelowLeft,
        move |over| {
            let (fill, text) = if active {
                (Some(theme.accent()), theme.main_text_color(theme.accent()))
            } else if over {
                (
                    Some(theme.surface_2()),
                    theme.main_text_color(theme.background()),
                )
            } else {
                (None, theme.sub_text_color(theme.background()))
            };
            let mut container = Container::new(
                Text::new_inline(label.clone(), font, size)
                    .with_color(text.into_solid())
                    .finish(),
            )
            .with_horizontal_padding(10.)
            .with_vertical_padding(7.)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
            if let Some(fill) = fill {
                container = container.with_background(fill);
            }
            container.finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action(action.clone()))
    .finish()
}

/// Every word of `query` appears in `terms`, ignoring case (Warp's rule).
pub fn search_terms_match(query: &str, terms: &str) -> bool {
    let terms = terms.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| terms.contains(word))
}

#[cfg(test)]
mod tests {
    use super::search_terms_match;

    #[test]
    fn every_word_must_match_in_any_order() {
        assert!(search_terms_match(
            "vim CLIPBOARD",
            "Use the system clipboard in Vim"
        ));
        assert!(search_terms_match("", "anything"));
        assert!(!search_terms_match(
            "vim tray",
            "Use the system clipboard in Vim"
        ));
    }
}
