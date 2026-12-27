// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code, after the Mattermost webapp's custom time dialog
// (`webapp/channels/src/components/advanced_text_editor/send_button/scheduled_post_custom_time_modal/`).

//! "Choose a custom time" of the send button's schedule menu (ReportedIssues.md COMP-003):
//! a dialog over the window with a month grid for the day, a list of times a quarter of an
//! hour apart, my timezone, the time on a DM teammate's clock, and "Repeat weekly" where the
//! server offers it. Schedule hands the time to the root view, which has the composer it was
//! opened from schedule the message.

use chrono::{Duration, NaiveDate, NaiveTime, Timelike};
use ml_workspace::settings_page::{
    dropdown_button, dropdown_menu, dropdown_row_height, with_dropdown_menu,
};
use mm_model::{ChannelId, ChannelType};
use settings::Setting as _;
use ui_components::{Component as _, Options as _, button, dialog};
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Border, ClippedScrollStateHandle, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment,
    Flex, Hoverable, MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement, Radius,
    Text,
};
use warpui::keymap::{FixedBinding, Keystroke};
use warpui::platform::Cursor;
use warpui::units::Pixels;
use warpui::{
    AppContext, Element, Entity, SingletonEntity as _, TypedActionView, View, ViewContext,
};

use crate::chats_view::fade;
use crate::month_grid::{self, MonthAction, MonthGrid, MonthView};
use crate::schedule::{self, now_ms};
use crate::session::Session;
use crate::settings::HistorySettings;
use crate::timeline::Clock;

const WIDTH: f32 = month_grid::WIDTH + 2. * dialog::HORIZONTAL_PADDING;

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    let binding = |keys: &str, action: ScheduleDialogAction| {
        FixedBinding::new(keys, action, id!("ScheduleDialog"))
    };
    app.register_fixed_bindings([
        binding("escape", ScheduleDialogAction::Cancel),
        binding("enter", ScheduleDialogAction::Confirm),
        binding("left", ScheduleDialogAction::MoveDay(-1)),
        binding("right", ScheduleDialogAction::MoveDay(1)),
        binding("up", ScheduleDialogAction::MoveDay(-7)),
        binding("down", ScheduleDialogAction::MoveDay(7)),
        binding("pageup", ScheduleDialogAction::MoveMonth(-1)),
        binding("pagedown", ScheduleDialogAction::MoveMonth(1)),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleDialogAction {
    /// A click in the month grid.
    Month(MonthAction),
    /// The arrow keys: the chosen day moves by days.
    MoveDay(i64),
    /// PageUp and PageDown: the chosen day moves by months.
    MoveMonth(i32),
    /// The time list opens or closes.
    Times(bool),
    /// A time of the list, in minutes of the day.
    Time(u32),
    ToggleRepeat,
    Confirm,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleDialogEvent {
    /// Schedule the message for `at`, weekly in the zone `weekly_in`.
    Confirm {
        at: i64,
        weekly_in: Option<String>,
    },
    Cancel,
}

pub struct ScheduleDialog {
    /// The chat the message is for (a DM shows its teammate's time).
    channel: ChannelId,
    /// The message has attachments: it can't repeat.
    has_files: bool,
    date: NaiveDate,
    time: NaiveTime,
    /// A day of the month the grid shows.
    month: NaiveDate,
    repeat: bool,
    times_open: bool,
    /// Why the chosen time can't be scheduled for.
    error: Option<String>,
    grid: MonthGrid,
    frame: dialog::Dialog,
    schedule_button: button::Button,
    cancel_button: button::Button,
    time_button: MouseStateHandle,
    time_rows: Vec<MouseStateHandle>,
    time_scroll: ClippedScrollStateHandle,
    repeat_state: MouseStateHandle,
}

/// What the dialog reads from the app when it draws and acts.
struct Context {
    clock: Clock,
    now: i64,
    /// My zone's IANA name, when it has one.
    zone: Option<String>,
    /// Weekly posts are offered by the server.
    recurring: bool,
    /// A DM's teammate (a person, not me) and their name.
    teammate: Option<(std::sync::Arc<mm_model::User>, String)>,
}

impl ScheduleDialog {
    /// `channel`: the chat of the message; `has_files`: it has attachments.
    pub fn new(channel: ChannelId, has_files: bool, ctx: &mut ViewContext<Self>) -> Self {
        let now = now_ms();
        let clock = Session::as_ref(ctx)
            .store()
            .and_then(|store| Some(Clock::of(&*store.read().ok()?)))
            .unwrap_or(Clock {
                zone: mm_store::Zone::Local,
                military: false,
            });
        let (date, time) = schedule::default_custom_time(now, &clock);
        Self {
            channel,
            has_files,
            date,
            time,
            month: date,
            repeat: false,
            times_open: false,
            error: None,
            grid: MonthGrid::default(),
            frame: Default::default(),
            schedule_button: Default::default(),
            cancel_button: Default::default(),
            time_button: MouseStateHandle::default(),
            // each row its own state: `vec![state; n]` would share one
            time_rows: (0..24 * 60 / schedule::STEP_MINUTES)
                .map(|_| MouseStateHandle::default())
                .collect(),
            time_scroll: ClippedScrollStateHandle::default(),
            repeat_state: MouseStateHandle::default(),
        }
    }

    fn context(&self, app: &AppContext) -> Option<Context> {
        let store = Session::as_ref(app).store()?.read().ok()?;
        let clock = Clock::of(&store);
        let teammate = store.channels.get(&self.channel).and_then(|channel| {
            if channel.channel_type != ChannelType::Direct {
                return None;
            }
            let other = mm_store::dm_partner(&channel.name, &store.me)?;
            let user = store.users.get(&other)?;
            let name = store
                .user_name(&other)
                .unwrap_or_else(|| user.username.clone());
            (other != store.me).then(|| (user.clone(), name))
        });
        Some(Context {
            zone: schedule::zone_name(clock.zone, crate::settings_account::computer_timezone()),
            recurring: store.recurring_scheduled_posts_enabled(),
            clock,
            now: now_ms(),
            teammate,
        })
    }

    /// The chosen day becomes `date` (no earlier than today), shown in the grid, with a time
    /// that is still ahead on it.
    fn choose_day(&mut self, date: NaiveDate, context: &Context) {
        self.date = date.max(context.clock.today(context.now));
        self.month = self.date;
        let times = schedule::times_of(self.date, context.now, &context.clock);
        if !times.contains(&self.time)
            && let Some(first) = times.first()
        {
            self.time = *first;
        }
        self.error = None;
    }

    /// The chosen moment on my clock.
    fn chosen_ms(&self, clock: &Clock) -> i64 {
        clock.zone.local_ms(self.date.and_time(self.time))
    }

    /// Whether "Repeat weekly" can be ticked: the server offers it, my zone has a name to keep
    /// the time in, and the message has no attachments (the server refuses those).
    fn can_repeat(&self, context: &Context) -> bool {
        context.recurring && context.zone.is_some() && !self.has_files
    }

    fn confirm(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(context) = self.context(ctx) else {
            return;
        };
        let at = self.chosen_ms(&context.clock);
        if at <= context.now {
            self.error = Some("Choose a time that is still ahead.".to_owned());
            return;
        }
        let weekly_in = (self.repeat && self.can_repeat(&context))
            .then(|| context.zone.clone())
            .flatten();
        ctx.emit(ScheduleDialogEvent::Confirm { at, weekly_in });
    }

    /// The day as chosen and the time's dropdown, with its list while open.
    fn render_time_row(&self, context: &Context, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let button = dropdown_button(
            appearance,
            &self.time_button,
            &schedule::time_label(self.time, &context.clock),
            self.times_open,
            true,
            ScheduleDialogAction::Times(!self.times_open),
        );
        let button = if self.times_open {
            let times = schedule::times_of(self.date, context.now, &context.clock);
            let labels: Vec<String> = times
                .iter()
                .map(|time| schedule::time_label(*time, &context.clock))
                .collect();
            let chosen = times
                .iter()
                .position(|time| *time == self.time)
                .unwrap_or(usize::MAX);
            let minutes: Vec<u32> = times
                .iter()
                .map(|time| time.hour() * 60 + time.minute())
                .collect();
            let menu = dropdown_menu(
                appearance,
                &labels,
                chosen,
                &self.time_rows,
                &self.time_scroll,
                move |index| ScheduleDialogAction::Time(minutes[index]),
                (ScheduleDialogAction::Times(false), &self.time_button),
            );
            with_dropdown_menu(button, menu)
        } else {
            button
        };
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(6.)
            .with_child(
                Text::new_inline(self.date.format("%A, %B %-d, %Y").to_string(), font, size)
                    .with_color(text)
                    .finish(),
            )
            .with_child(button)
            .finish()
    }

    /// The "Repeat weekly" checkbox; faded, with why, for a message with attachments.
    fn render_repeat(&self, context: &Context, appearance: &Appearance) -> Box<dyn Element> {
        let theme = appearance.theme();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let text = theme.main_text_color(theme.surface_1()).into_solid();
        let accent = theme.accent().into_solid();
        let enabled = self.can_repeat(context);
        let on = self.repeat && enabled;
        let label = if self.has_files {
            "Repeat weekly (messages with attachments can't repeat)"
        } else {
            "Repeat weekly"
        };
        let row = Hoverable::new(self.repeat_state.clone(), move |_| {
            let dim = if enabled { 1. } else { 0.45 };
            // a drawn box: the fonts don't all have ☐ and ☑
            let mut check = Container::new(warpui::elements::Empty::new().finish())
                .with_border(Border::all(1.5).with_border_color(if on {
                    accent
                } else {
                    fade(text, 0.5 * dim)
                }))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.)));
            if on {
                check = check.with_background_color(accent);
            }
            Flex::row()
                .with_spacing(8.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    ConstrainedBox::new(check.finish())
                        .with_width(14.)
                        .with_height(14.)
                        .finish(),
                )
                .with_child(
                    Text::new_inline(label, font, size)
                        .with_color(fade(text, dim))
                        .finish(),
                )
                .finish()
        });
        if !enabled {
            return row.finish();
        }
        row.with_cursor(Cursor::PointingHand)
            .on_click(|ctx, _, _| ctx.dispatch_typed_action(ScheduleDialogAction::ToggleRepeat))
            .finish()
    }
}

impl Entity for ScheduleDialog {
    type Event = ScheduleDialogEvent;
}

impl View for ScheduleDialog {
    fn ui_name() -> &'static str {
        "ScheduleDialog"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        let theme = appearance.theme();
        let (font, size) = (appearance.ui_font_family(), appearance.ui_font_size());
        let muted = theme.sub_text_color(theme.surface_1()).into_solid();
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.);
        if let Some(context) = self.context(app) {
            let at = self.chosen_ms(&context.clock);
            let note = |line: String| Text::new(line, font, size - 1.).with_color(muted).finish();
            body.add_child(note(schedule::zone_label(
                context.zone.as_deref(),
                at,
                &context.clock,
            )));
            let today = context.clock.today(context.now);
            body.add_child(self.grid.render(
                &MonthView {
                    month: self.month,
                    chosen: self.date,
                    today,
                    earliest: today,
                    week_start: *HistorySettings::as_ref(app).week_start.value(),
                },
                ScheduleDialogAction::Month,
                appearance,
            ));
            body.add_child(self.render_time_row(&context, appearance));
            if context.recurring {
                body.add_child(self.render_repeat(&context, appearance));
            }
            if let Some((teammate, name)) = &context.teammate {
                body.add_child(note(schedule::teammate_line(
                    at,
                    teammate,
                    name,
                    context.now,
                    &context.clock,
                )));
            }
        }
        if let Some(error) = &self.error {
            body.add_child(
                Text::new(error.clone(), font, size)
                    .with_color(theme.chat().error_text)
                    .finish(),
            );
        }
        let body = Container::new(body.finish())
            .with_horizontal_padding(dialog::HORIZONTAL_PADDING)
            .with_padding_bottom(dialog::BASE_PADDING)
            .finish();
        let buttons = vec![
            self.cancel_button.render(
                appearance,
                button::Params {
                    content: button::Content::Label("Cancel".into()),
                    theme: &button::themes::Secondary,
                    options: button::Options {
                        on_click: Some(Box::new(|ctx, _, _| {
                            ctx.dispatch_typed_action(ScheduleDialogAction::Cancel)
                        })),
                        // ReportedIssues.md UI-002
                        tooltip: Some(
                            button::Tooltip::plain("Close the dialog; the message stays unsent")
                                .with_keys(Keystroke::parse("escape").ok()),
                        ),
                        ..button::Options::default(appearance)
                    },
                },
            ),
            self.schedule_button.render(
                appearance,
                button::Params {
                    content: button::Content::Label("Schedule".into()),
                    theme: &button::themes::Primary,
                    options: button::Options {
                        on_click: Some(Box::new(|ctx, _, _| {
                            ctx.dispatch_typed_action(ScheduleDialogAction::Confirm)
                        })),
                        tooltip: Some(
                            button::Tooltip::plain("Schedule the message for this time")
                                .with_keys(Keystroke::parse("enter").ok()),
                        ),
                        ..button::Options::default(appearance)
                    },
                },
            ),
        ];
        let footer = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::End)
            .with_spacing(8.)
            .with_children(buttons)
            .finish();
        self.frame.render(
            appearance,
            dialog::Params {
                title: "Schedule message".into(),
                content: Box::new(move |_: &Appearance| body),
                options: dialog::Options {
                    width: Some(WIDTH),
                    on_dismiss: Some(std::sync::Arc::new(|ctx, _| {
                        ctx.dispatch_typed_action(ScheduleDialogAction::Cancel)
                    })),
                    dismiss_keystroke: None,
                    footer: Some(Box::new(move |_: &Appearance| footer)),
                },
            },
        )
    }
}

impl TypedActionView for ScheduleDialog {
    type Action = ScheduleDialogAction;

    fn handle_action(&mut self, action: &ScheduleDialogAction, ctx: &mut ViewContext<Self>) {
        let Some(context) = self.context(ctx) else {
            ctx.emit(ScheduleDialogEvent::Cancel);
            return;
        };
        match *action {
            ScheduleDialogAction::Month(MonthAction::Pick(date)) => self.choose_day(date, &context),
            // the grid turns its page; the chosen day stays
            ScheduleDialogAction::Month(MonthAction::Month(months)) => {
                if let Some(month) = schedule::shift_month(self.month, months) {
                    self.month = month;
                }
            }
            ScheduleDialogAction::MoveDay(days) => {
                self.choose_day(self.date + Duration::days(days), &context)
            }
            ScheduleDialogAction::MoveMonth(months) => {
                if let Some(date) = schedule::shift_month(self.date, months) {
                    self.choose_day(date, &context);
                }
            }
            ScheduleDialogAction::Times(open) => {
                self.times_open = open;
                if open {
                    // the chosen time near the list's top
                    let times = schedule::times_of(self.date, context.now, &context.clock);
                    let row = times.iter().position(|time| *time == self.time);
                    let above = row.unwrap_or(0).saturating_sub(2);
                    let row = dropdown_row_height(Appearance::as_ref(ctx));
                    self.time_scroll.scroll_to(Pixels::new(above as f32 * row));
                }
            }
            ScheduleDialogAction::Time(minutes) => {
                if let Some(time) = NaiveTime::from_hms_opt(minutes / 60, minutes % 60, 0) {
                    self.time = time;
                }
                self.times_open = false;
                self.error = None;
            }
            ScheduleDialogAction::ToggleRepeat => self.repeat = !self.repeat,
            ScheduleDialogAction::Confirm => self.confirm(ctx),
            // Esc closes the time list first
            ScheduleDialogAction::Cancel if self.times_open => self.times_open = false,
            ScheduleDialogAction::Cancel => ctx.emit(ScheduleDialogEvent::Cancel),
        }
        ctx.notify();
    }
}
