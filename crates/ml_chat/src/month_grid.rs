// SPDX-License-Identifier: AGPL-3.0-only

//! A month's days in a grid to pick one from (ReportedIssues.md COMP-003, the custom time
//! dialog): the month and year with buttons to the months beside it, the weekdays' names, and
//! the weeks from the week start, with the days of the months beside it faded. The chosen day
//! is filled, today outlined, and days before the earliest one can't be picked. The host keeps
//! the chosen day and the month shown, and does what a click asks ([`MonthAction`]).

use chrono::{Datelike, NaiveDate};
use ml_workspace::tooltips::{button_tooltip, tooltip_button};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::elements::{
    Align, Border, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Expanded, Flex,
    Hoverable, MainAxisSize, MouseStateHandle, ParentElement, Radius, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::{Action, Element};

use crate::calendar::WeekStart;
use crate::chats_view::{fade, icon};
use crate::schedule::{month_weeks, shift_month};

/// A day's cell.
const CELL_WIDTH: f32 = 36.;
const CELL_HEIGHT: f32 = 30.;
/// The most weeks a month's grid has.
const MAX_WEEKS: usize = 6;

/// The grid's width.
pub const WIDTH: f32 = 7. * CELL_WIDTH;

/// What a click in the grid asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthAction {
    /// A day was picked.
    Pick(NaiveDate),
    /// The month before (-1) or after (1) is to show.
    Month(i32),
}

/// What the grid shows.
#[derive(Clone, Copy, Debug)]
pub struct MonthView {
    /// Any day of the month shown.
    pub month: NaiveDate,
    /// The chosen day.
    pub chosen: NaiveDate,
    pub today: NaiveDate,
    /// The first day that can be picked.
    pub earliest: NaiveDate,
    pub week_start: WeekStart,
}

/// The grid's mouse states, kept by its host from one render to the next.
pub struct MonthGrid {
    days: Vec<MouseStateHandle>,
    previous: MouseStateHandle,
    next: MouseStateHandle,
}

impl Default for MonthGrid {
    fn default() -> Self {
        Self {
            // each cell its own state: `vec![state; n]` would share one
            days: (0..MAX_WEEKS * 7)
                .map(|_| MouseStateHandle::default())
                .collect(),
            previous: MouseStateHandle::default(),
            next: MouseStateHandle::default(),
        }
    }
}

impl MonthGrid {
    /// The grid for `view`; a click dispatches `wrap` of what it asks.
    pub fn render<A: Action + Clone>(
        &self,
        view: &MonthView,
        wrap: fn(MonthAction) -> A,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let muted = theme.sub_text_color(theme.surface_1()).into_solid();
        let accent = theme.accent().into_solid();
        let on_accent = theme.main_text_color(theme.accent()).into_solid();
        let hover = fade(text, 0.08);

        // the month and year, and the months beside it (none before the earliest day's)
        let step = |state: &MouseStateHandle, glyph: Icon, label: &str, months: i32| {
            let enabled = shift_month(view.month, months).is_some_and(|month| {
                (month.year(), month.month()) >= (view.earliest.year(), view.earliest.month())
            });
            let button = tooltip_button(
                state.clone(),
                button_tooltip(appearance, label, None),
                ButtonTooltipPosition::Above,
                move |over| {
                    let color = match (enabled, over) {
                        (false, _) => fade(muted, 0.4),
                        (true, true) => text,
                        (true, false) => muted,
                    };
                    let mut container = Container::new(icon(glyph, color, 16.))
                        .with_uniform_padding(4.)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                    if enabled && over {
                        container = container.with_background_color(hover);
                    }
                    container.finish()
                },
            );
            if !enabled {
                return button.finish();
            }
            button
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action(wrap(MonthAction::Month(months)))
                })
                .finish()
        };
        let header = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.,
                    Text::new_inline(view.month.format("%B %Y").to_string(), font, size)
                        .with_color(text)
                        .with_style(Properties::default().weight(Weight::Semibold))
                        .finish(),
                )
                .finish(),
            )
            .with_child(step(
                &self.previous,
                Icon::ChevronLeft,
                "Previous month",
                -1,
            ))
            .with_child(step(&self.next, Icon::ChevronRight, "Next month", 1))
            .finish();

        let cell = |content: Box<dyn Element>| {
            ConstrainedBox::new(Align::new(content).finish())
                .with_width(CELL_WIDTH)
                .with_height(CELL_HEIGHT)
                .finish()
        };
        let mut weekdays = Flex::row();
        for column in 0..7 {
            let name = view.week_start.column_day(column).to_string();
            weekdays.add_child(cell(
                Text::new_inline(name[..2].to_owned(), font, size - 2.)
                    .with_color(muted)
                    .finish(),
            ));
        }

        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.)
            .with_child(header)
            .with_child(weekdays.finish());
        let mut states = self.days.iter();
        for week in month_weeks(view.month, view.week_start) {
            let mut row = Flex::row();
            for day in week {
                let Some(state) = states.next() else { break };
                let in_month = day.month() == view.month.month();
                let (chosen, today) = (day == view.chosen, day == view.today);
                let enabled = day >= view.earliest;
                let number = Hoverable::new(state.clone(), move |mouse| {
                    let color = match (chosen, enabled, in_month) {
                        (true, _, _) => on_accent,
                        (false, false, _) => fade(muted, 0.4),
                        (false, true, false) => muted,
                        (false, true, true) => text,
                    };
                    let mut container = Container::new(
                        ConstrainedBox::new(
                            Align::new(
                                Text::new_inline(day.day().to_string(), font, size)
                                    .with_color(color)
                                    .finish(),
                            )
                            .finish(),
                        )
                        .with_width(CELL_HEIGHT - 2.)
                        .with_height(CELL_HEIGHT - 2.)
                        .finish(),
                    )
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)));
                    if chosen {
                        container = container.with_background_color(accent);
                    } else if enabled && mouse.is_mouse_over_element() {
                        container = container.with_background_color(hover);
                    }
                    if today && !chosen {
                        container =
                            container.with_border(Border::all(1.).with_border_color(accent));
                    }
                    container.finish()
                });
                let number = if enabled {
                    number
                        .with_cursor(Cursor::PointingHand)
                        .on_click(move |ctx, _, _| {
                            ctx.dispatch_typed_action(wrap(MonthAction::Pick(day)))
                        })
                        .finish()
                } else {
                    number.finish()
                };
                row.add_child(cell(number));
            }
            column.add_child(row.finish());
        }
        ConstrainedBox::new(column.finish())
            .with_width(WIDTH)
            .finish()
    }
}
