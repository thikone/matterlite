// SPDX-License-Identifier: AGPL-3.0-only

//! The Calendar element (MatterLite-Calendar.md §5–8): a chat's days at four levels, **Week**
//! rows with ISO week numbers, **Month** grids, **Year** (12 small months) and **All** (a row
//! of months per year), oldest at the top. Each level places its rows from the date range
//! alone, so only the rows in view are laid out and jumping years costs nothing.
//!
//! A day shows its heat, count, markers and entries (at Week, up to three lines: bars for
//! segments over several days, then the others); hatched days aren't loaded. Clicks, drags
//! (a range), the right-click on a segment and Ctrl+Wheel (zoom, keeping the date under the
//! pointer in place) become [`CalendarAction`]s for the History pane; the wheel scrolls.
//! [`CalendarState`] is what the pane and the element share: the scroll offset, what to bring
//! into view at the next layout, the pointer.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use chrono::{Datelike as _, Days, NaiveDate};
use mm_sense::ChatSense;
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warp_core::ui::icons::Icon;
use warpui::ClipBounds;
use warpui::color::ColorU;
use warpui::elements::{
    AfterLayoutContext, AppContext, Border, CornerRadius, Element, EventContext, LayoutContext,
    PaintContext, Point, Radius, SizeConstraint, Text,
};
use warpui::event::{DispatchedEvent, Event};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::text_layout::ClipConfig;

use crate::calendar::{
    CalendarModel, DateSpan, Gap, Level, Marks, Missing, WeekStart, Weekends, is_weekend,
    month_first, month_last, next_month, week_number, week_start_of,
};
use crate::map_wrap::topic_color;
use crate::outline::{Month, TopicFocus};
use crate::timeline::Clock;

/// Space on both sides.
const PAD: f32 = 6.;
/// The week number column.
const LEAD: f32 = 34.;
const COLUMN_GAP: f32 = 2.;
/// A narrow weekend column, relative to a weekday's.
const NARROW: f32 = 0.3;
/// Week level: the weekday heading and a row (a day's header, three lines, "+N more").
const WEEK_HEAD: f32 = 20.;
const DAY_HEAD: f32 = 18.;
const LINE_HEIGHT: f32 = 17.;
const LINES: usize = 3;
const MORE_HEIGHT: f32 = 14.;
const WEEK_ROW: f32 = 2. + DAY_HEAD + LINES as f32 * LINE_HEIGHT + MORE_HEIGHT + 2.;
/// A month's heading above the row where it starts ("November 2026"), kept under the
/// weekday heading while the month's rows are at the top.
const WEEK_MONTH_HEAD: f32 = 22.;
/// Month level: a month's heading, its weekday heading, a cell.
const MONTH_HEAD: f32 = 26.;
const WEEKDAY_HEAD: f32 = 16.;
const CELL: f32 = 44.;
const MONTH_GAP: f32 = 8.;
/// Year level.
const YEAR_HEAD: f32 = 28.;
const MINI_HEAD: f32 = 15.;
const MINI_GAP_X: f32 = 8.;
const MINI_GAP_Y: f32 = 10.;
/// All level: a year's row and its label column.
const ALL_ROW: f32 = 44.;
const ALL_LEAD: f32 = 40.;
/// Wheel pixels per line, and the precise scroll that makes one zoom step.
const WHEEL_LINE: f32 = 40.;
const ZOOM_STEP: f32 = 50.;
/// Pointer movement that turns a press into a drag.
const DRAG_START: f32 = 4.;
/// A tooltip shows once the pointer has rested this long, and goes when it moves further
/// than [`TIP_JITTER`] from where it rested.
pub const TIP_DELAY: std::time::Duration = std::time::Duration::from_secs(1);
const TIP_JITTER: f32 = 4.;
/// The log target of the Calendar's diagnostics (debug level).
const LOG: &str = "ml_chat::calendar";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// What the Calendar asks of the History pane.
#[derive(Clone, Debug, PartialEq)]
pub enum CalendarAction {
    /// A click on an active day (or a month at All: its first active day).
    OpenDay(NaiveDate),
    /// A click on a segment's line or bar.
    OpenSegment { segment: usize, day: NaiveDate },
    /// A click on a day that isn't loaded.
    OpenGap(NaiveDate),
    /// A drag or Shift+click across days.
    Range(NaiveDate, NaiveDate),
    /// Ctrl+Wheel: a level out or in, keeping `anchor` (a date at that height in the view).
    Zoom {
        out: bool,
        anchor: Option<(NaiveDate, f32)>,
    },
    /// A right-click on a segment (at a point of the element).
    Menu { segment: usize, at: Vector2F },
    /// The pointer started resting: ask [`CalendarState::tip_due`] after `delay`.
    Rest { delay: std::time::Duration },
}

/// Whether the tooltip is due ([`CalendarState::tip_due`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TipDue {
    /// Shown now: draw again.
    Show,
    /// Not yet: ask again after this.
    Later(std::time::Duration),
    /// The pointer moved on or left.
    No,
}

/// What a point of the Calendar is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Day(NaiveDate),
    Month(Month),
    Segment { segment: usize, day: NaiveDate },
}

impl Target {
    fn date(self) -> NaiveDate {
        match self {
            Target::Day(day) | Target::Segment { day, .. } => day,
            Target::Month(month) => month_first(month),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Press {
    target: Target,
    at: Vector2F,
    dragging: bool,
}

#[derive(Default)]
struct StateInner {
    offset: f32,
    height: f32,
    content: f32,
    /// At the next layout: put this date at this height (`None`: centred).
    reveal: Option<(NaiveDate, Option<f32>)>,
    /// At the next layout: bring this date into view if it isn't.
    ensure: Option<NaiveDate>,
    to_end: bool,
    /// The pointer, in the element's coordinates.
    hover: Option<Vector2F>,
    /// Where the pointer rests and since when: the tooltip is for what is there.
    rest: Option<(Vector2F, std::time::Instant)>,
    /// The tooltip is shown; a timer is waiting to show it.
    tip: bool,
    timer: bool,
    /// What was logged last about the tooltip, so only changes are.
    logged_tip: String,
    press: Option<Press>,
    /// The days a drag covers so far.
    drag: Option<(NaiveDate, NaiveDate)>,
    /// Ctrl+Wheel scroll not yet turned into a zoom step.
    zoom: f32,
}

/// The Calendar's state, shared by the History pane and the element.
#[derive(Clone, Default)]
pub struct CalendarState(Rc<RefCell<StateInner>>);

impl CalendarState {
    /// Puts `date` at `at` from the top (centred when `None`) at the next layout.
    pub fn reveal(&self, date: NaiveDate, at: Option<f32>) {
        let mut inner = self.0.borrow_mut();
        inner.reveal = Some((date, at));
        inner.to_end = false;
    }

    /// Brings `date` into view at the next layout, if it isn't.
    pub fn ensure_visible(&self, date: NaiveDate) {
        self.0.borrow_mut().ensure = Some(date);
    }

    /// Shows the end (today) at the next layout.
    pub fn to_end(&self) {
        let mut inner = self.0.borrow_mut();
        inner.to_end = true;
        inner.reveal = None;
        inner.ensure = None;
    }

    /// The rest timer fired: shows the tooltip if the pointer has rested long enough.
    pub fn tip_due(&self) -> TipDue {
        let mut inner = self.0.borrow_mut();
        let Some((_, since)) = inner.rest else {
            inner.timer = false;
            return TipDue::No;
        };
        let elapsed = since.elapsed();
        if elapsed < TIP_DELAY {
            return TipDue::Later(TIP_DELAY - elapsed);
        }
        inner.timer = false;
        if inner.tip || inner.press.is_some() {
            return TipDue::No;
        }
        inner.tip = true;
        TipDue::Show
    }

    /// Hides the tooltip (a press, the wheel); the pointer has to rest again.
    fn hide_tip(&self, why: &str) -> bool {
        let mut inner = self.0.borrow_mut();
        inner.rest = None;
        let was = std::mem::take(&mut inner.tip);
        if was {
            log::debug!(target: LOG, "tooltip hidden: {why}");
            inner.logged_tip.clear();
        }
        was
    }

    fn scroll_by(&self, delta: f32) {
        let mut inner = self.0.borrow_mut();
        let max = (inner.content - inner.height).max(0.);
        inner.offset = (inner.offset + delta).clamp(0., max);
    }
}

/// The Calendar's colours.
#[derive(Clone, Copy, Debug)]
pub struct CalendarColors {
    pub dark: bool,
    pub text: ColorU,
    pub muted: ColorU,
    pub background: ColorU,
    pub accent: ColorU,
    pub line: ColorU,
    /// Search matches.
    pub hit: ColorU,
}

impl CalendarColors {
    pub fn of(appearance: &warp_core::ui::appearance::Appearance) -> Self {
        let palette = crate::message::Palette::of(appearance);
        let dark = crate::map_wrap::is_dark(appearance);
        Self {
            dark,
            text: palette.text,
            muted: palette.muted,
            background: appearance.theme().background().into_solid(),
            accent: appearance.theme().accent().into_solid(),
            line: palette.border,
            hit: if dark {
                ColorU::new(0xfb, 0x92, 0x3c, 255)
            } else {
                ColorU::new(0xc2, 0x41, 0x0c, 255)
            },
        }
    }

    /// The background of heat level 1–5 (§7.2): from the background towards the accent.
    pub fn heat(&self, level: u8) -> Option<ColorU> {
        let t = [0.10, 0.20, 0.32, 0.46, 0.62].get(usize::from(level).checked_sub(1)?)?;
        Some(blend(self.background, self.accent, *t))
    }
}

/// What marks days and segments besides their messages: the selection, the range, the topic
/// focus and the search (§8–9).
#[derive(Clone, Debug, Default)]
pub struct Marking {
    pub selected: Option<NaiveDate>,
    pub selected_segment: Option<usize>,
    pub range: Option<(NaiveDate, NaiveDate)>,
    pub focus: Option<TopicFocus>,
    /// While searching: matches per day (matching messages and segments); other active days
    /// are dimmed.
    pub matches: Option<HashMap<NaiveDate, usize>>,
    /// Segments that match or hold matches.
    pub hit_segments: HashSet<usize>,
    /// A date query's days.
    pub date_span: Option<DateSpan>,
}

impl Marking {
    fn date_hit(&self, date: NaiveDate) -> bool {
        self.date_span.is_some_and(|span| span.contains(date))
    }

    fn day_matches(&self, date: NaiveDate) -> usize {
        self.matches
            .as_ref()
            .and_then(|matches| matches.get(&date).copied())
            .unwrap_or(0)
    }
}

/// What the element shows.
pub struct CalendarInput {
    pub model: Rc<CalendarModel>,
    pub sense: Option<Arc<ChatSense>>,
    pub level: Level,
    pub week_start: WeekStart,
    pub weekends: Weekends,
    pub today: NaiveDate,
    pub clock: Clock,
    pub marking: Rc<Marking>,
    /// A menu of the pane is open: no tooltip.
    pub menu_open: bool,
}

type OnAction = Rc<dyn Fn(CalendarAction, &mut EventContext)>;

#[derive(Clone, Copy, Debug)]
struct Draw {
    rect: RectF,
    fill: Option<ColorU>,
    border: Option<(f32, ColorU, bool)>,
    radius: f32,
}

struct Label {
    at: Vector2F,
    max: Vector2F,
    right: bool,
    element: Box<dyn Element>,
}

#[derive(Default)]
struct Layer {
    draws: Vec<Draw>,
    labels: Vec<Label>,
}

/// Cells, veils, lines, outlines, sticky headings, the tooltip: a scene layer each.
const LAYERS: usize = 8;
const CELLS: usize = 0;
/// Over dimmed days.
const VEIL: usize = 1;
/// Week lines and bars (over the days' veils), and their own veils.
const LINE_LAYER: usize = 2;
const LINE_VEIL: usize = 3;
/// Outlines: selection, range, matches.
const OVER: usize = 4;
/// The Week level's month heading: under the weekday heading, which it slides beneath.
const STICKY_MONTH: usize = 5;
const STICKY: usize = 6;
const TIP: usize = 7;

/// The columns of a week: x and width of each day, after the lead column.
#[derive(Clone, Copy, Debug)]
struct Columns {
    x: [f32; 7],
    w: [f32; 7],
}

fn columns(left: f32, width: f32, start: WeekStart, wide_weekend: bool) -> Columns {
    let weight = |column: usize| {
        if !wide_weekend && is_weekend(start.column_day(column)) {
            NARROW
        } else {
            1.
        }
    };
    let total: f32 = (0..7).map(weight).sum();
    let unit = ((width - 6. * COLUMN_GAP) / total).max(0.);
    let mut out = Columns {
        x: [0.; 7],
        w: [0.; 7],
    };
    let mut x = left;
    for column in 0..7 {
        out.x[column] = x;
        out.w[column] = unit * weight(column);
        x += out.w[column] + COLUMN_GAP;
    }
    out
}

/// Where each level's rows are, from the date range alone.
#[derive(Clone, Debug)]
enum Geometry {
    Week {
        first_row: NaiveDate,
        rows: usize,
        /// Each row's top in the content, and the month whose heading is above it (where a
        /// month starts, and the first row).
        tops: Vec<f32>,
        bands: Vec<Option<Month>>,
    },
    Month {
        /// Each month, its top and its week rows.
        months: Vec<MonthBlock>,
    },
    Year {
        first: i32,
        years: usize,
        block: f32,
        mini_w: f32,
        mini_h: f32,
        square: f32,
    },
    All {
        first: i32,
        years: usize,
    },
}

/// A month at the Month level: its top in the content and its week rows (those holding the
/// chat's days: the first and last months stop at its start and at today).
#[derive(Clone, Copy, Debug, PartialEq)]
struct MonthBlock {
    month: Month,
    top: f32,
    first_row: NaiveDate,
    rows: usize,
}

/// At the Year level, the year whose heading is kept at the top, as a month's is at the
/// Month level: the year there, while its heading is scrolled away and the rest of it isn't.
fn year_kept(geometry: &Geometry, offset: f32) -> Option<i32> {
    let Geometry::Year {
        first,
        years,
        block,
        ..
    } = *geometry
    else {
        return None;
    };
    let top = (offset / block).floor().max(0.);
    ((top as usize) < years && top * block < offset && (top + 1.) * block > offset + YEAR_HEAD)
        .then_some(first + top as i32)
}

/// At the Week level, the month heading kept under the weekday heading, and its top on
/// screen: that of the last month whose heading has scrolled up past that place, pushed up
/// by the next one as it arrives (the heading in the corner turns into the scrolled one).
fn week_sticky(geometry: &Geometry, offset: f32) -> Option<(Month, f32)> {
    let Geometry::Week { tops, bands, .. } = geometry else {
        return None;
    };
    let band_top = |index: usize| tops[index] - WEEK_MONTH_HEAD - offset;
    let mut kept: Option<Month> = None;
    let mut next: Option<f32> = None;
    for (index, band) in bands.iter().enumerate() {
        let Some(month) = band else {
            continue;
        };
        if band_top(index) < WEEK_HEAD {
            kept = Some(*month);
        } else {
            next = Some(band_top(index));
            break;
        }
    }
    let top = next.map_or(WEEK_HEAD, |next| (next - WEEK_MONTH_HEAD).min(WEEK_HEAD));
    kept.filter(|_| top + WEEK_MONTH_HEAD > WEEK_HEAD)
        .map(|month| (month, top))
}

fn month_height(rows: usize) -> f32 {
    MONTH_HEAD + WEEKDAY_HEAD + rows as f32 * (CELL + 2.) + MONTH_GAP
}

/// The first week row of `month` within `from..=to`, and how many there are.
fn month_rows(
    month: Month,
    from: NaiveDate,
    to: NaiveDate,
    start: WeekStart,
) -> (NaiveDate, usize) {
    let first = week_start_of(month_first(month).max(from), start);
    let last = week_start_of(month_last(month).min(to), start);
    (first, ((last - first).num_days() / 7 + 1).max(1) as usize)
}

impl Geometry {
    fn new(level: Level, model: &CalendarModel, start: WeekStart, width: f32) -> Geometry {
        match level {
            Level::Week => {
                let first_row = week_start_of(model.start, start);
                let rows = ((model.end - first_row).num_days() / 7 + 1) as usize;
                let mut tops = Vec::with_capacity(rows);
                let mut bands = Vec::with_capacity(rows);
                let mut y = WEEK_HEAD;
                for index in 0..rows {
                    let row = first_row + Days::new(7 * index as u64);
                    let band = (0..7)
                        .map(|n| row + Days::new(n))
                        .find(|day| day.day() == 1 && model.contains(*day))
                        .or((index == 0).then_some(model.start))
                        .map(Month::of);
                    if band.is_some() {
                        y += WEEK_MONTH_HEAD;
                    }
                    tops.push(y);
                    bands.push(band);
                    y += WEEK_ROW;
                }
                Geometry::Week {
                    first_row,
                    rows,
                    tops,
                    bands,
                }
            }
            Level::Month => {
                let mut months = Vec::new();
                let mut month = Month::of(model.start);
                let last = Month::of(model.end);
                let mut top = 0.;
                while month <= last {
                    let (first_row, rows) = month_rows(month, model.start, model.end, start);
                    months.push(MonthBlock {
                        month,
                        top,
                        first_row,
                        rows,
                    });
                    top += month_height(rows);
                    month = next_month(month);
                }
                Geometry::Month { months }
            }
            Level::Year => {
                let mini_w = ((width - 2. * PAD - 2. * MINI_GAP_X) / 3.).max(21.);
                let square = ((mini_w - 6. * 2.) / 7.).floor().max(3.);
                let mini_h = MINI_HEAD + 6. * (square + 2.);
                Geometry::Year {
                    first: model.start.year(),
                    years: (model.end.year() - model.start.year() + 1) as usize,
                    block: YEAR_HEAD + 4. * mini_h + 3. * MINI_GAP_Y + 8.,
                    mini_w,
                    mini_h,
                    square,
                }
            }
            Level::All => Geometry::All {
                first: model.start.year(),
                years: (model.end.year() - model.start.year() + 1) as usize,
            },
        }
    }

    fn content(&self) -> f32 {
        match self {
            Geometry::Week { tops, .. } => tops.last().map_or(WEEK_HEAD, |top| top + WEEK_ROW),
            Geometry::Month { months } => months
                .last()
                .map_or(0., |block| block.top + month_height(block.rows)),
            Geometry::Year { years, block, .. } => *years as f32 * block,
            Geometry::All { years, .. } => 4. + *years as f32 * (ALL_ROW + 2.),
        }
    }

    /// The top and height of `date`'s row in the content.
    fn row_of(&self, date: NaiveDate, start: WeekStart) -> (f32, f32) {
        match self {
            Geometry::Week {
                first_row,
                rows,
                tops,
                ..
            } => {
                let index = ((week_start_of(date, start) - *first_row).num_days() / 7)
                    .clamp(0, rows.saturating_sub(1) as i64);
                (
                    tops.get(index as usize).copied().unwrap_or(WEEK_HEAD),
                    WEEK_ROW,
                )
            }
            Geometry::Month { months } => {
                let month = Month::of(date);
                let found = months.iter().find(|b| b.month == month).or_else(|| {
                    if Some(month) < months.first().map(|b| b.month) {
                        months.first()
                    } else {
                        months.last()
                    }
                });
                match found {
                    Some(block) => {
                        let row = ((week_start_of(date, start) - block.first_row).num_days() / 7)
                            .clamp(0, block.rows as i64 - 1);
                        (
                            block.top + MONTH_HEAD + WEEKDAY_HEAD + row as f32 * (CELL + 2.),
                            CELL,
                        )
                    }
                    None => (0., CELL),
                }
            }
            Geometry::Year {
                first,
                years,
                block,
                mini_h,
                ..
            } => {
                let year = (date.year() - first).clamp(0, *years as i32 - 1) as f32;
                let row = (date.month0() / 3) as f32;
                (
                    year * block + YEAR_HEAD + row * (mini_h + MINI_GAP_Y),
                    *mini_h,
                )
            }
            Geometry::All { first, years } => {
                let year = (date.year() - first).clamp(0, *years as i32 - 1) as f32;
                (4. + year * (ALL_ROW + 2.), ALL_ROW)
            }
        }
    }
}

/// The element; built each render.
pub struct Calendar {
    input: CalendarInput,
    state: CalendarState,
    colors: CalendarColors,
    font: FamilyId,
    font_size: f32,
    on_action: OnAction,
    layers: Vec<Layer>,
    hits: Vec<(RectF, Target)>,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Calendar {
    pub fn new(
        input: CalendarInput,
        state: CalendarState,
        colors: CalendarColors,
        font: FamilyId,
        font_size: f32,
        on_action: impl Fn(CalendarAction, &mut EventContext) + 'static,
    ) -> Self {
        Self {
            input,
            state,
            colors,
            font,
            font_size,
            on_action: Rc::new(on_action),
            layers: Vec::new(),
            hits: Vec::new(),
            size: None,
            origin: None,
        }
    }

    pub fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }

    fn text(
        &self,
        text: impl Into<String>,
        size: f32,
        color: ColorU,
        bold: bool,
    ) -> Box<dyn Element> {
        let mut text = Text::new_inline(text.into(), self.font, size)
            .with_color(color)
            .with_clip(ClipConfig::ellipsis());
        if bold {
            text = text.with_style(Properties::default().weight(Weight::Bold));
        }
        text.finish()
    }

    fn rect(&mut self, layer: usize, rect: RectF, fill: ColorU, radius: f32) {
        self.layers[layer].draws.push(Draw {
            rect,
            fill: Some(fill),
            border: None,
            radius,
        });
    }

    fn outline(&mut self, layer: usize, rect: RectF, width: f32, color: ColorU, radius: f32) {
        self.layers[layer].draws.push(Draw {
            rect,
            fill: None,
            border: Some((width, color, false)),
            radius,
        });
    }

    /// History not loaded, as MapWrap draws its gaps: a faint fill, a dashed edge and a line
    /// every 4 px (ReportedIssues.md CAL-001: it looked like days without messages).
    fn not_loaded(&mut self, rect: RectF, radius: f32) {
        let muted = self.colors.muted;
        self.layers[CELLS].draws.push(Draw {
            rect,
            fill: Some(alpha(muted, 0.12)),
            border: Some((1., alpha(muted, 0.6), true)),
            radius,
        });
        let mut y = rect.min_y() + 3.;
        while y < rect.max_y() - 2. {
            let line = RectF::new(
                vec2f(rect.min_x() + 2., y),
                vec2f((rect.width() - 4.).max(0.), 1.),
            );
            self.rect(CELLS, line, alpha(muted, 0.3), 0.);
            y += 4.;
        }
    }

    /// The half of a partly loaded day that isn't loaded, over its heat: the top one for its
    /// start, the bottom one for its end.
    fn not_loaded_half(&mut self, rect: RectF, missing: Missing, radius: f32) {
        let half = rect.height() / 2.;
        let top = match missing {
            Missing::Start => rect.min_y(),
            Missing::End => rect.min_y() + half,
        };
        let part = RectF::new(vec2f(rect.min_x(), top), vec2f(rect.width(), half));
        let background = self.colors.background;
        self.rect(CELLS, part, background, radius);
        self.not_loaded(part, radius);
    }

    /// The half of a partly loaded month that isn't loaded, over its heat, split by the
    /// diagonal from the bottom left corner to the top right one: the top left half for its
    /// start, the bottom right one for its end. The scene draws rectangles only, so the half
    /// is a staircase of 1 px rows, every fourth one darker as MapWrap's lines.
    fn not_loaded_diagonal(&mut self, rect: RectF, missing: Missing) {
        let (muted, background) = (self.colors.muted, self.colors.background);
        let (w, h) = (rect.width(), rect.height());
        for row in 0..h.ceil() as usize {
            let t = (row as f32 + 0.5) / h;
            let edge = w * (1. - t);
            let (x, width) = match missing {
                Missing::Start => (rect.min_x(), edge),
                Missing::End => (rect.min_x() + edge, w - edge),
            };
            if width <= 0. {
                continue;
            }
            let strip = RectF::new(vec2f(x, rect.min_y() + row as f32), vec2f(width, 1.));
            self.rect(CELLS, strip, background, 0.);
            let fill = if row % 4 == 3 { 0.3 } else { 0.12 };
            self.rect(CELLS, strip, alpha(muted, fill), 0.);
        }
        self.layers[CELLS].draws.push(Draw {
            rect,
            fill: None,
            border: Some((1., alpha(muted, 0.6), true)),
            radius: 4.,
        });
    }

    fn label(&mut self, layer: usize, at: Vector2F, max_width: f32, element: Box<dyn Element>) {
        if max_width < 4. {
            return;
        }
        self.layers[layer].labels.push(Label {
            at,
            max: vec2f(max_width, self.font_size * 2.),
            right: false,
            element,
        });
    }

    /// A label ending at `right`.
    fn label_right(
        &mut self,
        layer: usize,
        right: Vector2F,
        max_width: f32,
        element: Box<dyn Element>,
    ) {
        if max_width < 4. {
            return;
        }
        self.layers[layer].labels.push(Label {
            at: right,
            max: vec2f(max_width, self.font_size * 2.),
            right: true,
            element,
        });
    }

    fn small(&self) -> f32 {
        (self.font_size - 3.).max(9.)
    }

    fn tiny(&self) -> f32 {
        (self.font_size - 4.).max(8.)
    }

    fn segment_colour(&self, k: Option<usize>) -> ColorU {
        match (k, &self.input.sense) {
            (Some(k), Some(sense)) => sense.segments.get(k).map_or(self.colors.muted, |s| {
                topic_color(s.broad, self.colors.dark)
            }),
            _ => self.colors.muted,
        }
    }

    fn segment_title(&self, k: usize) -> String {
        self.input
            .sense
            .as_ref()
            .and_then(|sense| sense.segments.get(k))
            .map(|s| s.title.clone())
            .unwrap_or_default()
    }

    fn segment_in_focus(&self, k: usize) -> bool {
        match (self.input.marking.focus, &self.input.sense) {
            (Some(focus), Some(sense)) => focus.contains(sense, k),
            _ => true,
        }
    }

    /// An active day outside the search's matches or the topic focus (§8.5, §9.2).
    fn day_dim(&self, date: NaiveDate) -> bool {
        let model = &self.input.model;
        if !model.is_active(date) {
            return false;
        }
        let marking = &self.input.marking;
        if marking.matches.is_some() && marking.day_matches(date) == 0 && !marking.date_hit(date) {
            return true;
        }
        if marking.focus.is_some() {
            let focused = model.day(date).is_some_and(|day| {
                day.entries
                    .iter()
                    .any(|&(k, _)| k.is_some_and(|k| self.segment_in_focus(k)))
            });
            return !focused;
        }
        false
    }

    fn in_range(&self, date: NaiveDate) -> bool {
        let range = self.state.0.borrow().drag.or(self.input.marking.range);
        range.is_some_and(|(a, b)| (a.min(b)..=a.max(b)).contains(&date))
    }

    /// A day's state over its cell: a veil when dimmed, the range, the selection.
    fn day_overlays(&mut self, date: NaiveDate, rect: RectF, radius: f32) {
        if self.day_dim(date) {
            let veil = alpha(self.colors.background, 0.72);
            self.rect(VEIL, rect, veil, radius);
        }
        if self.in_range(date) {
            let accent = self.colors.accent;
            self.outline(OVER, rect, 2., accent, radius);
        }
        if self.input.marking.selected == Some(date) {
            let text = self.colors.text;
            self.outline(OVER, rect, 2., text, radius);
        }
    }

    fn wide_weekends(&self, from: NaiveDate, to: NaiveDate) -> bool {
        match self.input.weekends {
            Weekends::Wide => true,
            Weekends::Narrow => false,
            Weekends::Auto => self.input.model.weekend_messages(from, to),
        }
    }

    /// The weekday heading over `cols` at `y`.
    fn weekday_heading(&mut self, layer: usize, cols: &Columns, y: f32) {
        let size = self.small();
        let muted = self.colors.muted;
        for column in 0..7 {
            let day = self.input.week_start.column_day(column);
            let name = day.to_string();
            let name = if cols.w[column] < 26. {
                name[..1].to_owned()
            } else {
                name
            };
            let text = self.text(name, size, muted, false);
            self.label(
                layer,
                vec2f(cols.x[column] + 3., y),
                cols.w[column] - 3.,
                text,
            );
        }
    }

    /// A day's header line: number, markers, count, match badge.
    fn day_header(&mut self, date: NaiveDate, x: f32, y: f32, w: f32, max_marks: usize) {
        let model = self.input.model.clone();
        let count = model.count(date);
        let today = date == self.input.today;
        let number = self.text(
            date.day().to_string(),
            self.small(),
            if today {
                self.colors.accent
            } else {
                self.colors.text
            },
            true,
        );
        self.label(CELLS, vec2f(x + 3., y), w - 6., number);
        // What follows the number goes right to left while there is room: the match badge,
        // the count, then the markers.
        let digits = |n: usize| n.to_string().len() as f32;
        let free = x + 3. + 7. * digits(date.day() as usize) + 3.;
        let mut right = x + w - 3.;
        let matches = self.input.marking.day_matches(date);
        let badge = 6. + 6. * digits(matches);
        if matches > 0 && right - badge >= free {
            // The badge: a pill in the hit colour.
            let text = matches.to_string();
            let width = badge;
            let pill = RectF::new(vec2f(right - width, y + 2.), vec2f(width, 13.));
            let hit = self.colors.hit;
            self.rect(CELLS, pill, hit, 6.5);
            let label = self.text(text, self.tiny(), ColorU::white(), true);
            self.label(CELLS, vec2f(right - width + 3., y + 1.), width, label);
            right -= width + 3.;
        }
        let part = matches!(model.gap(date), Some(Gap::Part(_)));
        let count_width = 5.5 * (digits(count) + f32::from(u8::from(part)));
        if count > 0 && right - count_width >= free {
            let text = format!("{count}{}", if part { "+" } else { "" });
            let label = self.text(text, self.tiny(), self.colors.muted, false);
            self.label_right(CELLS, vec2f(right, y + 1.), w / 2., label);
            right -= count_width + 4.;
        }
        let marks = model.marks(date);
        if !marks.is_empty() && max_marks > 0 {
            let size = self.small();
            let mut mx = free;
            for kind in [
                (Marks::MENTION, 0),
                (Marks::FILES, 1),
                (Marks::PINNED, 2),
                (Marks::UNREAD, 3),
            ]
            .into_iter()
            .filter(|(mark, _)| marks.contains(*mark))
            .take(max_marks)
            .map(|(_, kind)| kind)
            {
                if mx + size > right {
                    break;
                }
                match kind {
                    0 => {
                        let at = self.text("@", size, self.colors.accent, true);
                        self.label(CELLS, vec2f(mx, y), size, at);
                    }
                    1 | 2 => {
                        let icon = crate::chats_view::icon(
                            if kind == 1 {
                                Icon::Paperclip
                            } else {
                                Icon::Pin
                            },
                            self.colors.accent,
                            size - 1.,
                        );
                        self.layers[CELLS].labels.push(Label {
                            at: vec2f(mx, y + 2.),
                            max: vec2f(size, size),
                            right: false,
                            element: icon,
                        });
                    }
                    _ => {
                        let dot = RectF::new(vec2f(mx + 2., y + 5.), vec2f(6., 6.));
                        let accent = self.colors.accent;
                        self.rect(CELLS, dot, accent, 3.);
                    }
                }
                mx += size + 1.;
            }
        }
    }

    /// A day's cell background: its heat, or hatching where it isn't loaded.
    fn day_cell(&mut self, date: NaiveDate, rect: RectF) {
        let model = self.input.model.clone();
        if let Some(heat) = self.colors.heat(model.heat(date)) {
            self.rect(CELLS, rect, heat, 4.);
        }
        match model.gap(date) {
            Some(Gap::Full) if !model.is_active(date) => self.not_loaded(rect, 4.),
            Some(Gap::Part(missing)) => self.not_loaded_half(rect, missing, 4.),
            _ => {}
        }
        if date == self.input.today {
            let accent = self.colors.accent;
            self.outline(CELLS, rect, 1., alpha(accent, 0.6), 4.);
        }
        self.hits.push((rect, Target::Day(date)));
    }

    // ---- Week ----

    fn layout_week(&mut self, geometry: &Geometry, width: f32, height: f32, offset: f32) {
        let Geometry::Week {
            first_row,
            rows,
            ref tops,
            ref bands,
        } = *geometry
        else {
            return;
        };
        if rows == 0 {
            return;
        }
        // The rows in view, with the month headings above them.
        let first = tops.partition_point(|top| top + WEEK_ROW <= offset);
        let last = tops
            .partition_point(|top| top - WEEK_MONTH_HEAD < offset + height)
            .saturating_sub(1)
            .min(rows - 1);
        let first = first.min(last);
        let row_at = |index: usize| first_row + Days::new(7 * index as u64);
        let wide = self.wide_weekends(row_at(first), row_at(last) + Days::new(6));
        let cols = columns(
            PAD + LEAD,
            width - 2. * PAD - LEAD,
            self.input.week_start,
            wide,
        );
        for index in first..=last {
            let y = tops[index] - offset;
            if let Some(month) = bands[index] {
                self.week_month_heading(CELLS, month, y - WEEK_MONTH_HEAD, width);
            }
            self.week_row(row_at(index), index == 0, &cols, width, y);
        }
        // The month at the top keeps its heading under the weekday heading, until the next
        // month's pushes it away.
        if let Some((month, top)) = week_sticky(geometry, offset) {
            let background = self.colors.background;
            self.rect(
                STICKY_MONTH,
                RectF::new(vec2f(0., top), vec2f(width, WEEK_MONTH_HEAD)),
                background,
                0.,
            );
            // The edge of the row below it, as under a heading in the rows.
            let edge = alpha(self.colors.muted, 0.8);
            self.rect(
                STICKY_MONTH,
                RectF::new(
                    vec2f(PAD, top + WEEK_MONTH_HEAD),
                    vec2f(width - 2. * PAD, 1.),
                ),
                edge,
                0.,
            );
            self.week_month_heading(STICKY_MONTH, month, top, width);
        }
        // The weekday heading stays at the top.
        let background = self.colors.background;
        self.rect(
            STICKY,
            RectF::new(Vector2F::zero(), vec2f(width, WEEK_HEAD)),
            background,
            0.,
        );
        let line = self.colors.line;
        self.rect(
            STICKY,
            RectF::new(vec2f(0., WEEK_HEAD - 1.), vec2f(width, 1.)),
            line,
            0.,
        );
        self.weekday_heading(STICKY, &cols, 3.);
    }

    /// "November 2026" in a month heading whose top is at `y`.
    fn week_month_heading(&mut self, layer: usize, month: Month, y: f32, width: f32) {
        let heading = self.text(month.label(), self.font_size - 1., self.colors.text, true);
        self.label(layer, vec2f(PAD + 2., y + 3.), width - 2. * PAD, heading);
    }

    fn week_row(&mut self, row: NaiveDate, first: bool, cols: &Columns, width: f32, y: f32) {
        let model = self.input.model.clone();
        let days: Vec<NaiveDate> = (0..7).map(|n| row + Days::new(n)).collect();
        let starts_month = days
            .iter()
            .find(|day| day.day() == 1 && model.contains(**day))
            .copied();
        let (line, muted) = (self.colors.line, self.colors.muted);
        let edge = if starts_month.is_some() || first {
            alpha(muted, 0.8)
        } else {
            line
        };
        self.rect(
            CELLS,
            RectF::new(vec2f(PAD, y), vec2f(width - 2. * PAD, 1.)),
            edge,
            0.,
        );
        let number = self.text(format!("W{}", week_number(row)), self.small(), muted, false);
        self.label(CELLS, vec2f(PAD, y + 3.), LEAD - 2., number);
        for (column, &date) in days.iter().enumerate() {
            if !model.contains(date) {
                continue;
            }
            let rect = RectF::new(
                vec2f(cols.x[column], y + 2.),
                vec2f(cols.w[column], WEEK_ROW - 4.),
            );
            self.day_cell(date, rect);
            self.day_header(date, cols.x[column], y + 2., cols.w[column], 4);
            self.day_overlays(date, rect, 4.);
        }
        let week = model.week_lines(row, LINES);
        for week_line in &week.lines {
            let day = days[week_line.column_of_day];
            if !model.contains(day) {
                continue;
            }
            let x = cols.x[week_line.from];
            let right = cols.x[week_line.to] + cols.w[week_line.to];
            let rect = RectF::new(
                vec2f(
                    x + 1.,
                    y + 2. + DAY_HEAD + week_line.line as f32 * LINE_HEIGHT,
                ),
                vec2f(right - x - 2., LINE_HEIGHT - 1.),
            );
            let days = (
                days[week_line.from].max(model.start),
                days[week_line.to].min(model.end),
            );
            self.entry_line(week_line.entry, day, days, rect);
        }
        for (column, &more) in week.more.iter().enumerate() {
            if more == 0 || !model.contains(days[column]) {
                continue;
            }
            let label = self.text(format!("+{more} more"), self.tiny(), muted, false);
            self.label(
                CELLS,
                vec2f(
                    cols.x[column] + 3.,
                    y + 2. + DAY_HEAD + LINES as f32 * LINE_HEIGHT,
                ),
                cols.w[column] - 4.,
                label,
            );
        }
    }

    /// A segment's line or bar, or a day's "57 messages".
    /// `day` is the first with its messages in the row, `days` the ones it spans (a bar when
    /// more than one).
    fn entry_line(
        &mut self,
        entry: Option<usize>,
        day: NaiveDate,
        days: (NaiveDate, NaiveDate),
        rect: RectF,
    ) {
        let bar = days.0 != days.1;
        let colour = self.segment_colour(entry);
        let marking = self.input.marking.clone();
        let size = self.small();
        let (title, hit) = match entry {
            Some(k) => (self.segment_title(k), marking.hit_segments.contains(&k)),
            None => {
                let n = self
                    .input
                    .model
                    .day(day)
                    .and_then(|info| info.entries.iter().find(|(e, _)| e.is_none()))
                    .map_or(0, |(_, n)| *n);
                (
                    format!("{n} message{}", if n == 1 { "" } else { "s" }),
                    false,
                )
            }
        };
        let colour_text = if hit {
            self.colors.hit
        } else {
            self.colors.text
        };
        let text_x = if bar {
            let fill = blend(self.colors.background, colour, 0.28);
            self.rect(LINE_LAYER, rect, fill, 3.);
            let strip = RectF::new(rect.origin(), vec2f(3., rect.height()));
            self.rect(LINE_LAYER, strip, colour, 1.);
            rect.min_x() + 6.
        } else {
            let dot = RectF::new(
                vec2f(rect.min_x() + 2., rect.min_y() + (rect.height() - 7.) / 2.),
                vec2f(7., 7.),
            );
            self.rect(LINE_LAYER, dot, colour, 3.5);
            rect.min_x() + 12.
        };
        if rect.max_x() - text_x > 8. {
            let mut label = Text::new_inline(title, self.font, size)
                .with_color(colour_text)
                .with_clip(ClipConfig::ellipsis());
            if hit {
                label = label.with_style(Properties::default().weight(Weight::Bold));
            }
            self.label(
                LINE_LAYER,
                vec2f(text_x, rect.min_y()),
                rect.max_x() - text_x - 2.,
                label.finish(),
            );
        }
        let dim = match entry {
            Some(k) => {
                !self.segment_in_focus(k)
                    || (marking.matches.is_some()
                        && !marking.hit_segments.contains(&k)
                        && !marking
                            .date_span
                            .is_some_and(|span| span.from <= days.1 && span.to >= days.0))
            }
            None => marking.focus.is_some(),
        };
        if dim {
            let veil = alpha(self.colors.background, 0.6);
            self.rect(LINE_VEIL, rect, veil, 3.);
        }
        if entry.is_some() && entry == marking.selected_segment {
            let text = self.colors.text;
            self.outline(OVER, rect, 1., text, 3.);
        }
        self.hits.push((
            rect,
            match entry {
                Some(segment) => Target::Segment { segment, day },
                None => Target::Day(day),
            },
        ));
    }

    // ---- Month ----

    fn layout_month(&mut self, geometry: &Geometry, width: f32, height: f32, offset: f32) {
        let Geometry::Month { months } = geometry else {
            return;
        };
        let visible: Vec<MonthBlock> = months
            .iter()
            .filter(|b| b.top + month_height(b.rows) >= offset && b.top <= offset + height)
            .copied()
            .collect();
        let (Some(first), Some(last)) = (visible.first(), visible.last()) else {
            return;
        };
        let wide = self.wide_weekends(month_first(first.month), month_last(last.month));
        let cols = columns(
            PAD + LEAD,
            width - 2. * PAD - LEAD,
            self.input.week_start,
            wide,
        );
        let model = self.input.model.clone();
        for block in &visible {
            let MonthBlock {
                month,
                top,
                first_row,
                rows,
            } = *block;
            let y = top - offset;
            let heading = self.text(month.label(), self.font_size - 1., self.colors.text, true);
            self.label(CELLS, vec2f(PAD + 2., y + 6.), width - 2. * PAD, heading);
            self.weekday_heading(CELLS, &cols, y + MONTH_HEAD);
            for row in 0..rows {
                let row_start = first_row + Days::new(7 * row as u64);
                let ry = y + MONTH_HEAD + WEEKDAY_HEAD + row as f32 * (CELL + 2.);
                let number = self.text(
                    format!("W{}", week_number(row_start)),
                    self.small(),
                    self.colors.muted,
                    false,
                );
                self.label(CELLS, vec2f(PAD, ry + 3.), LEAD - 2., number);
                for column in 0..7 {
                    let date = row_start + Days::new(column as u64);
                    if Month::of(date) != month || !model.contains(date) {
                        continue;
                    }
                    let (x, w) = (cols.x[column], cols.w[column]);
                    let rect = RectF::new(vec2f(x, ry), vec2f(w, CELL));
                    self.day_cell(date, rect);
                    self.day_header(date, x, ry + 1., w, 2);
                    // The day's largest segment, and a bar for the largest of several days.
                    if let Some(k) = model.largest(date, false)
                        && w >= 20.
                    {
                        let hit = self.input.marking.hit_segments.contains(&k);
                        let colour = if hit {
                            self.colors.hit
                        } else {
                            self.colors.text
                        };
                        let title = self.text(
                            self.segment_title(k),
                            self.small(),
                            alpha(colour, 0.85),
                            hit,
                        );
                        self.label(CELLS, vec2f(x + 3., ry + 18.), w - 6., title);
                    }
                    if let Some(k) = model.largest(date, true)
                        && let Some(&(from, to)) = model.segment_days.get(k)
                    {
                        let left = if date == from { x + 3. } else { x };
                        let right = if date == to {
                            x + w - 3.
                        } else {
                            x + w + COLUMN_GAP
                        };
                        let bar = RectF::new(vec2f(left, ry + CELL - 5.), vec2f(right - left, 3.));
                        let colour = self.segment_colour(Some(k));
                        self.rect(CELLS, bar, colour, 1.5);
                    }
                    if self.input.marking.day_matches(date) > 0 || self.input.marking.date_hit(date)
                    {
                        let hit = self.colors.hit;
                        self.outline(OVER, rect.contract(1.), 2., hit, 4.);
                    }
                    self.day_overlays(date, rect, 4.);
                }
            }
        }
        // The month at the top keeps its heading in view.
        if let Some(&MonthBlock {
            month, top, rows, ..
        }) = visible.first()
            && top < offset
            && top + month_height(rows) > offset + MONTH_HEAD
        {
            let background = self.colors.background;
            self.rect(
                STICKY,
                RectF::new(Vector2F::zero(), vec2f(width, MONTH_HEAD)),
                background,
                0.,
            );
            let heading = self.text(month.label(), self.font_size - 1., self.colors.text, true);
            self.label(STICKY, vec2f(PAD + 2., 6.), width - 2. * PAD, heading);
        }
    }

    // ---- Year ----

    fn layout_year(&mut self, geometry: &Geometry, width: f32, height: f32, offset: f32) {
        let Geometry::Year {
            first,
            years,
            block,
            mini_w,
            mini_h,
            square,
        } = *geometry
        else {
            return;
        };
        let model = self.input.model.clone();
        let marking = self.input.marking.clone();
        let faint = alpha(self.colors.line, 0.5);
        for index in 0..years {
            let y = index as f32 * block - offset;
            if y + block < 0. || y > height {
                continue;
            }
            let year = first + index as i32;
            let heading = self.text(
                year.to_string(),
                self.font_size - 1.,
                self.colors.text,
                true,
            );
            self.label(CELLS, vec2f(PAD + 2., y + 8.), width - 2. * PAD, heading);
            for m in 0..12u32 {
                let month = Month { year, month: m + 1 };
                let mx = PAD + (m % 3) as f32 * (mini_w + MINI_GAP_X);
                let my = y + YEAR_HEAD + (m / 3) as f32 * (mini_h + MINI_GAP_Y);
                let name = self.text(MONTHS[m as usize], self.small(), self.colors.muted, false);
                self.label(CELLS, vec2f(mx, my), mini_w, name);
                let first_day = month_first(month);
                let lead = (first_day - week_start_of(first_day, self.input.week_start)).num_days()
                    as usize;
                let mut date = first_day;
                let last_day = month_last(month);
                while date <= last_day {
                    let cell = lead + date.day0() as usize;
                    let rect = RectF::new(
                        vec2f(
                            mx + (cell % 7) as f32 * (square + 2.),
                            my + MINI_HEAD + (cell / 7) as f32 * (square + 2.),
                        ),
                        vec2f(square, square),
                    );
                    if model.contains(date) {
                        match (self.colors.heat(model.heat(date)), model.gap(date)) {
                            // no messages there, so no heat
                            (_, Some(Gap::Full)) => self.not_loaded(rect, 2.),
                            (heat, gap) => {
                                self.rect(CELLS, rect, heat.unwrap_or(faint), 2.);
                                if let Some(Gap::Part(missing)) = gap {
                                    self.not_loaded_half(rect, missing, 2.);
                                }
                            }
                        }
                        let marks = model.marks(date);
                        if [Marks::MENTION, Marks::PINNED, Marks::UNREAD]
                            .into_iter()
                            .any(|mark| marks.contains(mark))
                        {
                            let dot = RectF::new(
                                vec2f(rect.max_x() - 4., rect.min_y() + 1.),
                                vec2f(3., 3.),
                            );
                            let accent = self.colors.accent;
                            self.rect(CELLS, dot, accent, 1.5);
                        }
                        if marking.day_matches(date) > 0 || marking.date_hit(date) {
                            let hit = self.colors.hit;
                            self.outline(OVER, rect, 1.5, hit, 2.);
                        }
                        if date == self.input.today {
                            let accent = self.colors.accent;
                            self.outline(OVER, rect, 1.5, accent, 2.);
                        }
                        self.day_overlays(date, rect, 2.);
                        self.hits.push((rect, Target::Day(date)));
                    }
                    let Some(next) = date.succ_opt() else {
                        break;
                    };
                    date = next;
                }
            }
        }
        if let Some(year) = year_kept(geometry, offset) {
            let background = self.colors.background;
            self.rect(
                STICKY,
                RectF::new(Vector2F::zero(), vec2f(width, YEAR_HEAD)),
                background,
                0.,
            );
            let heading = self.text(
                year.to_string(),
                self.font_size - 1.,
                self.colors.text,
                true,
            );
            self.label(STICKY, vec2f(PAD + 2., 8.), width - 2. * PAD, heading);
        }
    }

    // ---- All ----

    fn layout_all(&mut self, geometry: &Geometry, width: f32, height: f32, offset: f32) {
        let Geometry::All { first, years } = *geometry else {
            return;
        };
        let model = self.input.model.clone();
        let marking = self.input.marking.clone();
        let cell_w = ((width - 2. * PAD - ALL_LEAD - 11. * COLUMN_GAP) / 12.).max(4.);
        let selected = marking.selected.map(Month::of);
        for index in 0..years {
            let y = 4. + index as f32 * (ALL_ROW + 2.) - offset;
            if y + ALL_ROW < 0. || y > height {
                continue;
            }
            let year = first + index as i32;
            let label = self.text(year.to_string(), self.small() + 1., self.colors.text, true);
            self.label(CELLS, vec2f(PAD, y + 13.), ALL_LEAD - 4., label);
            for m in 0..12u32 {
                let month = Month { year, month: m + 1 };
                let (from, to) = (
                    month_first(month).max(model.start),
                    month_last(month).min(model.end),
                );
                if from > to {
                    continue;
                }
                let x = PAD + ALL_LEAD + m as f32 * (cell_w + COLUMN_GAP);
                let rect = RectF::new(vec2f(x, y), vec2f(cell_w, ALL_ROW));
                let count = model.month_count(month);
                let gap = model.month_gap(month);
                if gap == Some(Gap::Full) {
                    self.not_loaded(rect, 4.);
                } else {
                    if let Some(heat) = self.colors.heat(model.month_heat(month)) {
                        self.rect(CELLS, rect, heat, 4.);
                    }
                    if let Some(Gap::Part(missing)) = gap {
                        self.not_loaded_diagonal(rect, missing);
                    }
                }
                // A narrow pane: the month's initial and a smaller count.
                let narrow = cell_w < 28.;
                let name = MONTHS[m as usize];
                let name = if narrow { &name[..1] } else { name };
                let name = self.text(name, self.tiny(), self.colors.muted, false);
                self.label(CELLS, vec2f(x + 2., y + 2.), cell_w - 3., name);
                if count > 0 {
                    let size = if narrow { self.tiny() } else { self.small() };
                    let number = self.text(count.to_string(), size, self.colors.text, true);
                    self.label(CELLS, vec2f(x + 2., y + 20.), cell_w - 3., number);
                }
                // Matches, focus and search dimming over the month's days.
                let mut matches = 0;
                let mut any_lit = false;
                let mut date = from;
                while date <= to {
                    matches += marking.day_matches(date);
                    if marking.date_hit(date) && model.is_active(date) {
                        matches += 1;
                    }
                    if model.is_active(date) && !self.day_dim(date) {
                        any_lit = true;
                    }
                    date = date.succ_opt().unwrap_or(to + Days::new(1));
                }
                if matches > 0 {
                    let hit = self.colors.hit;
                    self.outline(OVER, rect.contract(1.), 2., hit, 4.);
                }
                if count > 0 && !any_lit {
                    let veil = alpha(self.colors.background, 0.72);
                    self.rect(VEIL, rect, veil, 4.);
                }
                let range = self.state.0.borrow().drag.or(marking.range);
                if range.is_some_and(|(a, b)| a.min(b) <= to && a.max(b) >= from) {
                    let accent = self.colors.accent;
                    self.outline(OVER, rect, 2., accent, 4.);
                }
                if selected == Some(month) {
                    let text = self.colors.text;
                    self.outline(OVER, rect, 2., text, 4.);
                }
                self.hits.push((rect, Target::Month(month)));
            }
        }
    }

    // ---- Tooltip ----

    fn tooltip_lines(&self, target: Target) -> Vec<String> {
        let model = &self.input.model;
        let marking = &self.input.marking;
        let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
        match target {
            Target::Day(date) => {
                let mut lines = vec![date.format("%a %-d %b %Y").to_string()];
                let count = model.count(date);
                let gap = model.gap(date);
                if gap == Some(Gap::Full) && count == 0 {
                    lines.push("Not loaded".to_owned());
                    lines.push("Click: show where it is in the chat".to_owned());
                    return lines;
                }
                lines.push(format!(
                    "{}{}",
                    plural(count, "message"),
                    match gap {
                        Some(Gap::Part(Missing::Start)) => " (earlier ones not loaded)",
                        Some(Gap::Part(Missing::End)) => " (later ones not loaded)",
                        _ => "",
                    }
                ));
                let marks = model.marks(date).describe();
                if !marks.is_empty() {
                    lines.push(marks);
                }
                if let Some(day) = model.day(date) {
                    for &(k, n) in day.entries.iter().take(6) {
                        match k {
                            // A later reply to a topic of an earlier day.
                            Some(k) if !self.input.model.within(k, date) => lines.push(format!(
                                "• {} ({n} later repl{})",
                                self.segment_title(k),
                                if n == 1 { "y" } else { "ies" }
                            )),
                            Some(k) => lines.push(format!("• {} ({n})", self.segment_title(k))),
                            None if day.entries.len() > 1 => {
                                lines.push(format!("• {} not analysed yet", plural(n, "message")))
                            }
                            None => {}
                        }
                    }
                }
                let matches = marking.day_matches(date);
                if matches > 0 {
                    lines.push(format!(
                        "{matches} match{}",
                        if matches == 1 { "" } else { "es" }
                    ));
                }
                lines
            }
            Target::Segment { segment, .. } => {
                let Some(sense) = &self.input.sense else {
                    return Vec::new();
                };
                let Some(s) = sense.segments.get(segment) else {
                    return Vec::new();
                };
                let topic = sense
                    .specific
                    .get(s.specific)
                    .map(|t| t.name.clone())
                    .filter(|name| !name.is_empty());
                let zone = &self.input.clock.zone;
                let (from, to) = (zone.date(s.first_at), zone.date(s.last_at));
                let when = if from == to {
                    format!(
                        "{} {}",
                        from.format("%a %-d %b"),
                        self.input.clock.time(s.first_at)
                    )
                } else {
                    format!("{} – {}", from.format("%a %-d %b"), to.format("%a %-d %b"))
                };
                let mut lines = vec![s.title.clone()];
                if let Some(topic) = topic {
                    lines.push(topic);
                }
                lines.push(format!("{} · {when}", plural(s.span.len(), "message")));
                lines
            }
            Target::Month(month) => {
                let mut lines = vec![month.label(), plural(model.month_count(month), "message")];
                match model.month_gap(month) {
                    Some(Gap::Full) => lines.push("Not loaded".to_owned()),
                    Some(Gap::Part(Missing::Start)) => {
                        lines.push("Earlier days not loaded".to_owned())
                    }
                    Some(Gap::Part(Missing::End)) => lines.push("Later days not loaded".to_owned()),
                    None => {}
                }
                let mut date = month_first(month);
                let mut matches = 0;
                while date <= month_last(month) {
                    matches += marking.day_matches(date);
                    date = date.succ_opt().unwrap_or(month_last(month) + Days::new(1));
                }
                if matches > 0 {
                    lines.push(format!(
                        "{matches} match{}",
                        if matches == 1 { "" } else { "es" }
                    ));
                }
                lines
            }
        }
    }

    fn target_at(&self, p: Vector2F) -> Option<(RectF, Target)> {
        // Lines lie over their days: the last hit first.
        self.hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains_point(p))
            .copied()
    }
}

impl Element for Calendar {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = constraint.max;
        self.size = Some(size);
        let (width, height) = (size.x(), size.y());
        let start = self.input.week_start;
        let geometry = Geometry::new(self.input.level, &self.input.model, start, width);
        let content = geometry.content();
        let offset = {
            let mut inner = self.state.0.borrow_mut();
            inner.height = height;
            inner.content = content;
            let max = (content - height).max(0.);
            // Clear of the weekday heading and the month's heading under it.
            let top_room = if self.input.level == Level::Week {
                WEEK_HEAD + WEEK_MONTH_HEAD
            } else {
                0.
            };
            if std::mem::take(&mut inner.to_end) {
                inner.offset = max;
            }
            if let Some((date, at)) = inner.reveal.take() {
                let (top, row) = geometry.row_of(date, start);
                let want = at.unwrap_or((height - row) / 2.).max(top_room);
                inner.offset = top - want;
                inner.ensure = None;
            }
            if let Some(date) = inner.ensure.take() {
                let (top, row) = geometry.row_of(date, start);
                if top < inner.offset + top_room || top + row > inner.offset + height {
                    inner.offset = top - ((height - row) / 2.).max(top_room);
                }
            }
            inner.offset = inner.offset.clamp(0., max);
            inner.offset
        };
        self.layers = (0..LAYERS).map(|_| Layer::default()).collect();
        self.hits.clear();
        match self.input.level {
            Level::Week => self.layout_week(&geometry, width, height, offset),
            Level::Month => self.layout_month(&geometry, width, height, offset),
            Level::Year => self.layout_year(&geometry, width, height, offset),
            Level::All => self.layout_all(&geometry, width, height, offset),
        }
        // The tooltip of what the pointer rests on (not while pressing), below or above it.
        let (rest, pressing) = {
            let inner = self.state.0.borrow();
            (
                inner.rest.map(|(p, _)| p).filter(|_| inner.tip),
                inner.press.is_some(),
            )
        };
        if let Some(p) = rest.filter(|_| !pressing && !self.input.menu_open)
            && let Some((cell, target)) = self.target_at(p)
        {
            let lines = self.tooltip_lines(target);
            let mut labels: Vec<Box<dyn Element>> = lines
                .into_iter()
                .enumerate()
                .map(|(index, line)| {
                    let color = if index == 0 {
                        self.colors.text
                    } else {
                        self.colors.muted
                    };
                    self.text(line, self.small() + 1., color, index == 0)
                })
                .collect();
            let max_width = (width - 24.).clamp(40., 320.);
            let mut tip = vec2f(0., 0.);
            let mut heights = Vec::with_capacity(labels.len());
            for label in &mut labels {
                let s = label.layout(
                    SizeConstraint::new(Vector2F::zero(), vec2f(max_width, self.font_size * 2.)),
                    ctx,
                    app,
                );
                heights.push(s.y());
                tip = vec2f(tip.x().max(s.x()), tip.y() + s.y() + 1.);
            }
            let tip = tip + vec2f(12., 10.);
            // Below what it is about, else above, else wherever it fits; its left edge at
            // the cell's.
            let below = cell.max_y() + 4.;
            let above = cell.min_y() - 4. - tip.y();
            let (y, side) = if below + tip.y() <= height - 2. {
                (below, "below")
            } else if above >= 2. {
                (above, "above")
            } else {
                ((height - tip.y() - 2.).max(2.), "over")
            };
            let x = cell.min_x().min(width - tip.x() - 2.).max(2.);
            let at = vec2f(x, y);
            {
                let mut inner = self.state.0.borrow_mut();
                let text = format!(
                    "tooltip for {} at ({:.0}, {:.0}), {:.0}×{:.0}, {side} its cell ({:.0}, {:.0}, {:.0}×{:.0})",
                    match target {
                        Target::Day(day) => format!("day {day}"),
                        Target::Month(month) => format!("month {}-{:02}", month.year, month.month),
                        Target::Segment { segment, day } => format!("segment {segment} on {day}"),
                    },
                    at.x(),
                    at.y(),
                    tip.x(),
                    tip.y(),
                    cell.min_x(),
                    cell.min_y(),
                    cell.width(),
                    cell.height(),
                );
                if inner.logged_tip != text {
                    log::debug!(target: LOG, "{text}");
                    inner.logged_tip = text;
                }
            }
            let background = self.colors.background;
            let line = self.colors.line;
            self.layers[TIP].draws.push(Draw {
                rect: RectF::new(at, tip),
                fill: Some(background),
                border: Some((1., line, false)),
                radius: 4.,
            });
            let mut y = at.y() + 5.;
            for (element, h) in labels.into_iter().zip(heights) {
                self.layers[TIP].labels.push(Label {
                    at: vec2f(at.x() + 6., y),
                    max: vec2f(max_width, self.font_size * 2.),
                    right: false,
                    element,
                });
                y += h + 1.;
            }
        }
        for layer in &mut self.layers {
            for label in &mut layer.labels {
                let s = label.element.layout(
                    SizeConstraint::new(Vector2F::zero(), label.max),
                    ctx,
                    app,
                );
                if label.right {
                    label.at = vec2f(label.at.x() - s.x(), label.at.y());
                    label.right = false;
                }
            }
        }
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        for layer in &mut self.layers {
            for label in &mut layer.labels {
                label.element.after_layout(ctx, app);
            }
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let size = self.size.unwrap_or_default();
        ctx.scene
            .start_layer(ClipBounds::BoundedBy(RectF::new(origin, size)));
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        // The whole area takes events.
        ctx.scene
            .draw_rect_with_hit_recording(RectF::new(origin, size))
            .with_background(self.colors.background);
        // A scene layer each: a layer's text is drawn over all its rects, so what lies over
        // text (veils, headings, the tooltip) needs a layer of its own.
        let bounds = RectF::new(origin, size);
        for layer in &mut self.layers {
            ctx.scene
                .start_layer(ClipBounds::BoundedByActiveLayerAnd(bounds));
            for draw in &layer.draws {
                let rect = RectF::new(origin + draw.rect.origin(), draw.rect.size());
                let mut builder = ctx.scene.draw_rect_without_hit_recording(rect);
                if let Some(fill) = draw.fill {
                    builder = builder.with_background(fill);
                }
                if let Some((width, color, dashed)) = draw.border {
                    let border = Border::all(width).with_border_color(color);
                    builder = builder.with_border(if dashed {
                        Border {
                            dash: Some(warpui::scene::Dash {
                                dash_length: 3.,
                                gap_length: 2.,
                                force_consistent_gap_length: true,
                            }),
                            ..border
                        }
                    } else {
                        border
                    });
                }
                if draw.radius > 0. {
                    builder.with_corner_radius(CornerRadius::with_all(Radius::Pixels(draw.radius)));
                }
            }
            for label in &mut layer.labels {
                label.element.paint(origin + label.at, ctx, app);
            }
            ctx.scene.stop_layer();
        }
        ctx.scene.stop_layer();
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        _: &AppContext,
    ) -> bool {
        let (Some(origin), Some(size)) = (self.origin, self.size) else {
            return false;
        };
        let Some(event) = event.at_z_index(origin.z_index(), ctx) else {
            return false;
        };
        let bounds = RectF::new(origin.xy(), size);
        let local = |position: Vector2F| position - origin.xy();
        match event {
            Event::ScrollWheel {
                position,
                delta,
                precise,
                modifiers,
            } if bounds.contains_point(*position) => {
                let pixels = if *precise {
                    delta.y()
                } else {
                    delta.y() * WHEEL_LINE
                };
                self.state.hide_tip("the wheel");
                if modifiers.ctrl || modifiers.cmd {
                    let step = {
                        let mut inner = self.state.0.borrow_mut();
                        inner.zoom += if *precise {
                            pixels
                        } else {
                            pixels.signum() * ZOOM_STEP
                        };
                        if inner.zoom.abs() >= ZOOM_STEP {
                            let out = inner.zoom < 0.;
                            inner.zoom = 0.;
                            Some(out)
                        } else {
                            None
                        }
                    };
                    if let Some(out) = step {
                        let p = local(*position);
                        let anchor = self
                            .target_at(p)
                            .map(|(rect, target)| (target.date(), rect.min_y()));
                        (self.on_action)(CalendarAction::Zoom { out, anchor }, ctx);
                    }
                } else {
                    self.state.scroll_by(-pixels);
                    ctx.notify();
                }
                true
            }
            Event::LeftMouseDown {
                position,
                modifiers,
                ..
            } if bounds.contains_point(*position) => {
                let p = local(*position);
                if self.state.hide_tip("a press") {
                    ctx.notify();
                }
                let Some((_, target)) = self.target_at(p) else {
                    return true;
                };
                if modifiers.shift
                    && let Some(selected) = self.input.marking.selected
                {
                    (self.on_action)(CalendarAction::Range(selected, target.date()), ctx);
                    return true;
                }
                self.state.0.borrow_mut().press = Some(Press {
                    target,
                    at: p,
                    dragging: false,
                });
                true
            }
            Event::LeftMouseDragged { position, .. } => {
                let Some(press) = self.state.0.borrow().press else {
                    return false;
                };
                let p = local(*position);
                if !press.dragging && (p - press.at).length() <= DRAG_START {
                    return true;
                }
                let over = self.target_at(p).map(|(_, target)| target);
                let mut inner = self.state.0.borrow_mut();
                inner.press = Some(Press {
                    dragging: true,
                    ..press
                });
                if let Some(over) = over {
                    let from = press.target.date();
                    let to = match over {
                        // A month at All covers all its days.
                        Target::Month(month) if over.date() >= from => month_last(month),
                        _ => over.date(),
                    };
                    let range = Some((from, to));
                    if inner.drag != range {
                        inner.drag = range;
                        drop(inner);
                        ctx.notify();
                    }
                }
                true
            }
            Event::LeftMouseUp { .. } => {
                let (press, drag) = {
                    let mut inner = self.state.0.borrow_mut();
                    (inner.press.take(), inner.drag.take())
                };
                let Some(press) = press else {
                    return false;
                };
                if press.dragging {
                    if let Some((from, to)) = drag {
                        (self.on_action)(CalendarAction::Range(from.min(to), from.max(to)), ctx);
                    }
                    ctx.notify();
                    return true;
                }
                let model = &self.input.model;
                let action = match press.target {
                    Target::Segment { segment, day } => {
                        // A bar: the day under the pointer, if the segment runs over it.
                        let under = self.hits.iter().find_map(|(rect, target)| match target {
                            Target::Day(day) if rect.contains_point(press.at) => Some(*day),
                            _ => None,
                        });
                        let day = under.filter(|&d| model.within(segment, d)).unwrap_or(day);
                        Some(CalendarAction::OpenSegment { segment, day })
                    }
                    Target::Day(day) if model.is_active(day) => Some(CalendarAction::OpenDay(day)),
                    Target::Day(day) if model.gap(day).is_some() => {
                        Some(CalendarAction::OpenGap(day))
                    }
                    Target::Month(month) => match model.first_day_of(month) {
                        Some(day) => Some(CalendarAction::OpenDay(day)),
                        None => {
                            let first = month_first(month).max(model.start);
                            model
                                .gap(first)
                                .is_some()
                                .then_some(CalendarAction::OpenGap(first))
                        }
                    },
                    Target::Day(_) => None,
                };
                if let Some(action) = action {
                    (self.on_action)(action, ctx);
                }
                ctx.notify();
                true
            }
            Event::RightMouseDown { position, .. } if bounds.contains_point(*position) => {
                let p = local(*position);
                if let Some((_, Target::Segment { segment, .. })) = self.target_at(p) {
                    (self.on_action)(CalendarAction::Menu { segment, at: p }, ctx);
                }
                true
            }
            Event::MouseMoved { position, .. } => {
                let inside = bounds.contains_point(*position);
                let hover = inside.then(|| local(*position));
                let mut inner = self.state.0.borrow_mut();
                inner.hover = hover;
                // Moving further than a jitter from where it rested hides the tooltip and
                // starts the wait again; leaving hides it.
                let moved = match (hover, inner.rest) {
                    (None, rest) => rest.is_some(),
                    (Some(p), Some((at, _))) => (p - at).length() > TIP_JITTER,
                    (Some(_), None) => true,
                };
                if !moved {
                    return false;
                }
                let was = std::mem::take(&mut inner.tip);
                inner.rest = hover.map(|p| (p, std::time::Instant::now()));
                if was {
                    log::debug!(
                        target: LOG,
                        "tooltip hidden: {}",
                        if hover.is_some() { "the pointer moved" } else { "the pointer left" }
                    );
                    inner.logged_tip.clear();
                }
                let arm = hover.is_some() && !inner.timer;
                if arm {
                    inner.timer = true;
                }
                drop(inner);
                if was {
                    ctx.notify();
                }
                if arm {
                    (self.on_action)(CalendarAction::Rest { delay: TIP_DELAY }, ctx);
                }
                false
            }
            _ => false,
        }
    }
}

fn alpha(mut color: ColorU, factor: f32) -> ColorU {
    color.a = (color.a as f32 * factor) as u8;
    color
}

fn blend(a: ColorU, b: ColorU, t: f32) -> ColorU {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    ColorU::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), 255)
}

#[cfg(test)]
#[path = "calendar_view_tests.rs"]
mod tests;
