// SPDX-License-Identifier: AGPL-3.0-only

//! MapWrap: a chat's topic map in place of the timeline's scrollbar (MatterLite-Sense.md §4).
//!
//! One lane per broad topic, the chat's loaded messages from top to bottom (every message the
//! same height), each segment a strip in its lane whose width says how sure the analysis is.
//! A gutter with months and years, a band where the timeline is, gaps where history isn't
//! loaded, and arrows where the map goes on: it scrolls on its own once a page of the chat
//! would be less than one line (§4.2). It does what a scrollbar does: click, drag and scrub
//! move the chat; the wheel over it scrolls only the map.
//!
//! [`MapModel`] is what a chat's map shows, [`Geometry`] maps ranks to pixels and back, and
//! [`MapState`] is the view's state (offset, pointer) that the [`MapWrap`] element shares
//! with it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use chrono::Datelike as _;
use mm_model::{ChannelId, PostId};
use mm_sense::ChatSense;
use mm_store::{Store, Zone};
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warpui::ClipBounds;
use warpui::color::ColorU;
use warpui::elements::{
    AfterLayoutContext, AppContext, Border, CornerRadius, Element, EventContext, LayoutContext,
    PaintContext, Point, Radius, SizeConstraint, Text,
};
use warpui::event::{DispatchedEvent, Event};
use warpui::fonts::{FamilyId, Properties, Weight};

use crate::timeline::Clock;

/// One page of the timeline is at least this high on the map (§4.1).
pub const LINE: f32 = 16.;
/// A gap's block.
pub const GAP_HEIGHT: f32 = 28.;
/// The arrows at the map's ends.
pub const ARROW_HEIGHT: f32 = 20.;
/// The month gutter on the left.
pub const GUTTER: f32 = 24.;
const MIN_SEGMENT: f32 = 1.5;
const MIN_BAND: f32 = 4.;
/// Kept between the band and an arrow while following.
const ARROW_MARGIN: f32 = 4.;
/// A click this close to a segment of the lane jumps to it.
const LANE_REACH: f32 = 12.;
/// Month labels at least this far apart.
const LABEL_SPACING: f32 = 14.;
/// The search strip at the right edge, while History search has message matches
/// (MatterLite-Calendar.md §9.2), and how near a click must be to take a match.
pub const SEARCH_STRIP: f32 = 6.;
const MATCH_REACH: f32 = 12.;
/// Pointer movement that turns a press into a scrub.
const DRAG_START: f32 = 3.;
/// Pixels per line of a wheel that reports lines.
const WHEEL_LINE: f32 = 40.;

/// Lane colours (`ChatColors::topics` in the design): a categorical palette, lightened on
/// dark themes.
const TOPICS: [u32; 16] = [
    0x4E79A7, 0xF28E2B, 0x59A14F, 0xE15759, 0x76B7B2, 0xEDC948, 0xB07AA1, 0xFF9DA7, 0x9C755F,
    0x17BECF, 0x8CD17D, 0xD37295, 0x499894, 0xF1CE63, 0x86BCB6, 0xA0CBE8,
];

/// Whether the theme is dark (its background's luminance), for [`topic_color`].
pub fn is_dark(appearance: &warp_core::ui::appearance::Appearance) -> bool {
    let background = appearance.theme().background().into_solid();
    let luminance =
        0.299 * background.r as f32 + 0.587 * background.g as f32 + 0.114 * background.b as f32;
    luminance < 128.
}

/// Lane colour `index`, for a light or dark background.
pub fn topic_color(index: usize, dark: bool) -> ColorU {
    let rgb = TOPICS[index % TOPICS.len()];
    let channel = |shift: u32| ((rgb >> shift) & 0xFF) as f32;
    let lighten = |c: f32| {
        if dark {
            c + (255. - c) * 0.25
        } else {
            c * 0.92
        }
    };
    ColorU::new(
        lighten(channel(16)) as u8,
        lighten(channel(8)) as u8,
        lighten(channel(0)) as u8,
        255,
    )
}

/// History the cache doesn't hold (§4.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapKind {
    /// Before the oldest loaded post.
    Older,
    /// Between two loaded stretches.
    Between,
    /// After the newest loaded post.
    Newer,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapGap {
    /// The rank of the first message after it (`n` for a gap at the end).
    pub rank: usize,
    pub kind: GapKind,
    /// The newest time before it and the oldest after it, when known (ms); for an older gap
    /// `from` is the channel's creation.
    pub from: Option<i64>,
    pub to: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapSegment {
    /// First and last rank, inclusive.
    pub first: usize,
    pub last: usize,
    pub lane: usize,
    pub colour: usize,
    /// 0 low, 1 middle, 2 high confidence.
    pub third: u8,
    /// The segment's index in its [`ChatSense`].
    pub index: usize,
    pub first_post: PostId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    /// The broad topic.
    pub topic: usize,
    pub colour: usize,
    pub messages: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Month {
    pub rank: usize,
    pub year: i32,
    pub month: u32,
}

/// What a chat's map shows.
#[derive(Clone, Debug, Default)]
pub struct MapModel {
    /// Each message's time, oldest first; a message's rank is its index.
    pub times: Vec<i64>,
    pub gaps: Vec<MapGap>,
    /// By first rank.
    pub segments: Vec<MapSegment>,
    /// Largest topic first; one neutral lane without an analysis.
    pub lanes: Vec<Lane>,
    pub months: Vec<Month>,
    /// The "New messages" line: the rank of the first unread message.
    pub new_messages: Option<usize>,
    /// The analysis it shows, if there is one yet.
    pub sense: Option<Arc<ChatSense>>,
    pub(crate) zone: Option<Zone>,
}

impl MapModel {
    /// The map of `channel`: its loaded messages, gaps and months, with the analysis when there
    /// is one. `last_viewed_at` places the "New messages" mark.
    pub fn build(
        store: &Store,
        channel: &ChannelId,
        sense: Option<Arc<ChatSense>>,
        last_viewed_at: Option<i64>,
    ) -> MapModel {
        let zone = Clock::of(store).zone;
        // The analysis's messages, or (before there is one) the timeline's posts.
        let times: Vec<i64> = match &sense {
            Some(sense) => sense
                .posts
                .iter()
                .map(|id| store.posts.get(id).map_or(0, |p| p.create_at))
                .collect(),
            None => store
                .timelines
                .get(channel)
                .map_or_else(Vec::new, |timeline| {
                    timeline
                        .keys_after(&(i64::MIN, PostId::default()))
                        .map(|key| key.0)
                        .collect()
                }),
        };
        let n = times.len();
        let rank_of = |at: i64| times.partition_point(|&t| t < at);

        let mut gaps = Vec::new();
        if let Some(timeline) = store.timelines.get(channel) {
            let ranges = timeline.ranges();
            let created = store.channels.get(channel).map(|c| c.create_at);
            match (ranges.first(), ranges.last()) {
                (Some(first), Some(last)) => {
                    if !first.start {
                        gaps.push(MapGap {
                            rank: 0,
                            kind: GapKind::Older,
                            from: created.filter(|&at| at > 0),
                            to: Some(first.oldest.0),
                        });
                    }
                    for pair in ranges.windows(2) {
                        gaps.push(MapGap {
                            rank: rank_of(pair[1].oldest.0),
                            kind: GapKind::Between,
                            from: Some(pair[0].newest.0),
                            to: Some(pair[1].oldest.0),
                        });
                    }
                    if !last.recent {
                        gaps.push(MapGap {
                            rank: n,
                            kind: GapKind::Newer,
                            from: Some(last.newest.0),
                            to: None,
                        });
                    }
                }
                _ if !timeline.is_known_empty() => gaps.push(MapGap {
                    rank: 0,
                    kind: GapKind::Older,
                    from: created.filter(|&at| at > 0),
                    to: None,
                }),
                _ => {}
            }
        }

        let mut months = Vec::new();
        let mut previous: Option<(i32, u32)> = None;
        for (rank, &at) in times.iter().enumerate() {
            let date = zone.date(at);
            let month = (date.year(), date.month());
            if previous != Some(month) {
                months.push(Month {
                    rank,
                    year: month.0,
                    month: month.1,
                });
                previous = Some(month);
            }
        }

        let (lanes, segments) = match &sense {
            Some(sense) if !sense.segments.is_empty() => {
                let mut lanes: Vec<Lane> = sense
                    .broad
                    .iter()
                    .enumerate()
                    .filter(|(_, topic)| !topic.segments.is_empty())
                    .map(|(topic, t)| Lane {
                        topic,
                        colour: topic,
                        messages: t.messages,
                    })
                    .collect();
                lanes.sort_by(|a, b| b.messages.cmp(&a.messages).then(a.topic.cmp(&b.topic)));
                let lane_of: HashMap<usize, usize> = lanes
                    .iter()
                    .enumerate()
                    .map(|(lane, l)| (l.topic, lane))
                    .collect();
                let segments = sense
                    .segments
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| !s.span.is_empty())
                    .map(|(index, s)| MapSegment {
                        first: s.span.start,
                        last: s.span.end - 1,
                        lane: lane_of.get(&s.broad).copied().unwrap_or(0),
                        colour: s.broad,
                        third: s.third,
                        index,
                        first_post: s.first_post.clone(),
                    })
                    .collect();
                (lanes, segments)
            }
            _ => (
                vec![Lane {
                    topic: 0,
                    colour: 0,
                    messages: n,
                }],
                Vec::new(),
            ),
        };
        MapModel {
            new_messages: last_viewed_at
                .map(|at| times.partition_point(|&t| t <= at))
                .filter(|&rank| rank < n),
            times,
            gaps,
            segments,
            lanes,
            months,
            sense,
            zone: Some(zone),
        }
    }

    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// Whether there is an analysis with topics to show.
    pub fn ready(&self) -> bool {
        !self.segments.is_empty()
    }

    /// The ranks of the first message at or after `from` and the last one at or before `to`.
    pub fn ranks_between(&self, from: i64, to: i64) -> Option<(usize, usize)> {
        if self.is_empty() {
            return None;
        }
        let first = self
            .times
            .partition_point(|&t| t < from)
            .min(self.len() - 1);
        let last = self
            .times
            .partition_point(|&t| t <= to)
            .saturating_sub(1)
            .max(first);
        Some((first, last))
    }

    /// The segment holding `rank`.
    pub fn segment_at(&self, rank: usize) -> Option<&MapSegment> {
        let k = self.segments.partition_point(|s| s.first <= rank);
        self.segments[..k].last().filter(|s| s.last >= rank)
    }

    /// "Mar 2024".
    pub fn month_label(&self, at: i64) -> String {
        let date = self.zone.unwrap_or(Zone::Local).date(at);
        date.format("%b %Y").to_string()
    }
}

/// What a point of the map is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Rank(usize),
    /// A gap, by its index in [`MapModel::gaps`].
    Gap(usize),
}

/// The map's vertical layout: ranks to pixels (from the map's top, before scrolling).
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    pub n: usize,
    /// Pixels per message.
    pub scale: f32,
    /// The ranks the gaps precede, in order.
    pub gaps: Vec<usize>,
}

impl Geometry {
    /// The map fits `height` unless a page of `per_page` messages would be less than a line:
    /// then it keeps a line per page and scrolls (§4.1).
    pub fn new(height: f32, n: usize, gaps: Vec<usize>, per_page: f32) -> Geometry {
        let scale = if n == 0 {
            0.
        } else {
            let fit = (height - gaps.len() as f32 * GAP_HEIGHT).max(0.) / n as f32;
            fit.max(LINE / per_page.max(1.))
        };
        Geometry { n, scale, gaps }
    }

    /// Gaps before `rank` (each gap precedes the rank it names).
    fn gaps_before(&self, rank: usize) -> usize {
        self.gaps.partition_point(|&g| g <= rank)
    }

    pub fn y_start(&self, rank: usize) -> f32 {
        rank as f32 * self.scale + self.gaps_before(rank) as f32 * GAP_HEIGHT
    }

    pub fn y_end(&self, rank: usize) -> f32 {
        self.y_start(rank) + self.scale
    }

    /// The top of gap `index`.
    pub fn gap_top(&self, index: usize) -> f32 {
        self.gaps[index] as f32 * self.scale + index as f32 * GAP_HEIGHT
    }

    pub fn length(&self) -> f32 {
        self.n as f32 * self.scale + self.gaps.len() as f32 * GAP_HEIGHT
    }

    /// What lies at `y`.
    pub fn at(&self, y: f32) -> Option<Hit> {
        if self.n == 0 && self.gaps.is_empty() {
            return None;
        }
        let rank = |y: f32, before: usize| -> usize {
            let r = ((y - before as f32 * GAP_HEIGHT) / self.scale.max(1e-6)).floor();
            (r.max(0.) as usize).min(self.n.saturating_sub(1))
        };
        for (index, _) in self.gaps.iter().enumerate() {
            let top = self.gap_top(index);
            if y < top {
                return (self.n > 0).then(|| Hit::Rank(rank(y, index)));
            }
            if y < top + GAP_HEIGHT {
                return Some(Hit::Gap(index));
            }
        }
        (self.n > 0).then(|| Hit::Rank(rank(y, self.gaps.len())))
    }
}

/// A press on the map, until the button goes up.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Press {
    /// On the band: dragging it, the pointer `grab` pixels below the band's top.
    Band {
        grab: f32,
    },
    /// Elsewhere: a click, or a scrub once it moves.
    Map {
        start: Vector2F,
        scrubbing: bool,
    },
    Arrow {
        up: bool,
    },
}

#[derive(Default)]
struct StateInner {
    /// How far the map is scrolled.
    offset: f32,
    /// The band last followed (by ranks) with the map's height and length then: following
    /// runs again when the timeline moves or the map's size changes, not when it is scrolled.
    followed: Option<((usize, usize), f32, f32)>,
    press: Option<Press>,
    /// The pointer over the map (map coordinates, before scrolling).
    hover: Option<Vector2F>,
    /// The last layout's map height, length and scale.
    height: f32,
    length: f32,
    scale: f32,
    /// Diagnostics (`ml_chat::map_wrap` at debug): layouts and paints so far, and what was
    /// logged last, so only changes are.
    layouts: u64,
    paints: u64,
    logged_layout: String,
    logged_input: String,
}

/// The map's view state, shared between renders (one per chat).
#[derive(Clone, Default)]
pub struct MapState(Rc<RefCell<StateInner>>);

impl MapState {
    /// Scrolls the map by `delta` pixels (down when positive), within its length.
    pub fn scroll_by(&self, delta: f32) {
        let mut inner = self.0.borrow_mut();
        let max = (inner.length - inner.height).max(0.);
        let before = inner.offset;
        inner.offset = (inner.offset + delta).clamp(0., max);
        log::debug!(
            target: LOG,
            "scroll by {delta:.1}: offset {before:.1} -> {:.1} (max {max:.1})",
            inner.offset
        );
    }

    /// Logs what the chat view gives the map (visible rows, band, page size, whether it
    /// shows), when it differs from the last time.
    pub fn log_input(&self, text: String) {
        let mut inner = self.0.borrow_mut();
        if inner.logged_input != text {
            log::debug!(
                target: LOG,
                "input (after {} layouts, {} paints): {text}",
                inner.layouts,
                inner.paints
            );
            inner.logged_input = text;
        }
    }

    /// How far the map is scrolled.
    pub fn offset(&self) -> f32 {
        self.0.borrow().offset
    }

    /// The map's height in the last layout.
    pub fn height(&self) -> f32 {
        self.0.borrow().height
    }

    /// Whether an arrow is held down, and which.
    pub fn arrow_held(&self) -> Option<bool> {
        match self.0.borrow().press {
            Some(Press::Arrow { up }) => Some(up),
            _ => None,
        }
    }

    /// Where the pointer is over the map, in the map's own coordinates.
    pub fn hover(&self) -> Option<Vector2F> {
        self.0.borrow().hover
    }

    /// The offset that keeps `band` (pixels) in view and clear of the arrows; after a jump that
    /// leaves it out of view, the band is centred.
    fn follow(offset: f32, band: (f32, f32), height: f32, length: f32) -> f32 {
        let max = (length - height).max(0.);
        if max == 0. {
            return 0.;
        }
        let (top, bottom) = band;
        let room = ARROW_HEIGHT + ARROW_MARGIN;
        let offset = if bottom < offset || top > offset + height {
            (top + bottom) / 2. - height / 2.
        } else if top < offset + room {
            top - room
        } else if bottom > offset + height - room {
            bottom - height + room
        } else {
            offset
        };
        offset.clamp(0., max)
    }
}

/// A timeline row's nominal height (`timeline_list`'s estimate), for a page before the
/// timeline has measured its own height.
const NOMINAL_ROW: f32 = 44.;

/// The log target of MapWrap's diagnostics.
const LOG: &str = "ml_chat::map_wrap";

/// What a press on the map asks of the chat view.
#[derive(Clone, Debug, PartialEq)]
pub enum MapAction {
    /// Show a segment's first post (with the permalink flash).
    Jump(PostId),
    /// Show the messages from this time at the top, without a flash (dragging, scrubbing).
    Scrub(i64),
    /// Show the "not loaded" row of gap `index`.
    Gap(usize),
    /// An arrow is held: keep scrolling the map while it is.
    ArrowHeld,
    /// A right-click on segment `segment` (its index in the analysis), at `at` (window
    /// coordinates from the map; the chat view makes them its own).
    Menu {
        segment: usize,
        at: Vector2F,
        up: bool,
    },
}

/// The map's colours.
#[derive(Clone, Copy, Debug)]
pub struct MapColors {
    pub dark: bool,
    pub text: ColorU,
    pub muted: ColorU,
    pub background: ColorU,
    pub mark: ColorU,
    /// The search strip's ticks.
    pub accent: ColorU,
}

/// History search's matching messages on the map: their ranks (in order) and posts.
pub type SearchTicks = Rc<Vec<(usize, PostId)>>;

/// The match a click at map height `y` takes: the nearest within reach, else the nearest.
pub fn nearest_match(geometry: &Geometry, ticks: &[(usize, PostId)], y: f32) -> Option<PostId> {
    ticks
        .iter()
        .map(|(rank, post)| ((geometry.y_start(*rank) - y).abs(), post))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, post)| post.clone())
}

fn alpha(mut color: ColorU, factor: f32) -> ColorU {
    color.a = (color.a as f32 * factor) as u8;
    color
}

type OnAction = Rc<dyn Fn(MapAction, &mut EventContext)>;

/// The element; built each render.
pub struct MapWrap {
    model: Rc<MapModel>,
    state: MapState,
    colors: MapColors,
    font: FamilyId,
    font_size: f32,
    /// The ranks on screen in the timeline.
    band: Option<(usize, usize)>,
    per_page: f32,
    show_confidence: bool,
    /// The chat's topic focus: other segments are faint.
    focus: Option<crate::outline::TopicFocus>,
    /// History search's matches: the search strip.
    search: SearchTicks,
    on_action: OnAction,
    geometry: Option<Geometry>,
    labels: Vec<(Vector2F, Box<dyn Element>)>,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl MapWrap {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        model: Rc<MapModel>,
        state: MapState,
        colors: MapColors,
        font: FamilyId,
        font_size: f32,
        band: Option<(usize, usize)>,
        per_page: f32,
        show_confidence: bool,
        focus: Option<crate::outline::TopicFocus>,
        on_action: impl Fn(MapAction, &mut EventContext) + 'static,
    ) -> Self {
        Self {
            model,
            state,
            colors,
            font,
            font_size,
            band,
            per_page,
            show_confidence,
            focus,
            search: Rc::default(),
            on_action: Rc::new(on_action),
            geometry: None,
            labels: Vec::new(),
            size: None,
            origin: None,
        }
    }

    pub fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }

    /// History search's matches, as a strip at the right edge.
    pub fn with_search(mut self, search: SearchTicks) -> Self {
        self.search = search;
        self
    }

    fn strip(&self) -> f32 {
        if self.search.is_empty() {
            0.
        } else {
            SEARCH_STRIP
        }
    }

    fn band_pixels(&self, geometry: &Geometry) -> Option<(f32, f32)> {
        let (first, last) = self.band?;
        let top = geometry.y_start(first);
        let bottom = geometry.y_end(last).max(top + MIN_BAND);
        Some((top, bottom))
    }

    fn lane_width(&self, width: f32) -> f32 {
        (width - GUTTER - 4. - self.strip()) / self.model.lanes.len().max(1) as f32
    }

    fn label(&self, text: String, bold: bool, color: ColorU) -> Box<dyn Element> {
        let mut text = Text::new_inline(text, self.font, self.font_size).with_color(color);
        if bold {
            text = text.with_style(Properties::default().weight(Weight::Bold));
        }
        text.finish()
    }

    /// Where the map continues past the top or bottom: the month of the next hidden message,
    /// or "not loaded".
    fn beyond(&self, geometry: &Geometry, y: f32, up: bool) -> String {
        let arrow = if up { "▲" } else { "▼" };
        match geometry.at(y) {
            Some(Hit::Gap(_)) | None => format!("{arrow} not loaded"),
            Some(Hit::Rank(rank)) => {
                let at = self.model.times[rank];
                format!("{arrow} {}", self.model.month_label(at))
            }
        }
    }

    /// The segment a click at map point `p` jumps to: the nearest of the lane within reach,
    /// else the one at that height.
    fn target(&self, geometry: &Geometry, p: Vector2F, width: f32) -> Option<MapAction> {
        if !self.search.is_empty() && p.x() >= width - SEARCH_STRIP - 2. {
            let near = self
                .search
                .iter()
                .filter(|(rank, _)| (geometry.y_start(*rank) - p.y()).abs() <= MATCH_REACH)
                .map(|(rank, post)| ((geometry.y_start(*rank) - p.y()).abs(), post))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, post)| post.clone());
            if let Some(post) = near.or_else(|| nearest_match(geometry, &self.search, p.y())) {
                return Some(MapAction::Jump(post));
            }
        }
        match geometry.at(p.y())? {
            Hit::Gap(index) => Some(MapAction::Gap(index)),
            Hit::Rank(rank) => match self.segment_hit(geometry, p, width, rank) {
                Some(segment) => Some(MapAction::Jump(segment.first_post.clone())),
                None => Some(MapAction::Scrub(self.model.times[rank])),
            },
        }
    }

    /// The segment a click at `p` (on message `rank`'s height) goes to: the nearest of its
    /// lane within reach, else the one at that height.
    fn segment_hit(
        &self,
        geometry: &Geometry,
        p: Vector2F,
        width: f32,
        rank: usize,
    ) -> Option<&MapSegment> {
        if p.x() >= GUTTER && self.model.ready() {
            let lane = ((p.x() - GUTTER) / self.lane_width(width)) as usize;
            let near = self
                .model
                .segments
                .iter()
                .filter(|s| s.lane == lane)
                .map(|s| {
                    let (top, bottom) = (geometry.y_start(s.first), geometry.y_end(s.last));
                    let distance = if p.y() < top {
                        top - p.y()
                    } else if p.y() > bottom {
                        p.y() - bottom
                    } else {
                        0.
                    };
                    (distance, s)
                })
                .filter(|(distance, _)| *distance <= LANE_REACH)
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, segment)) = near {
                return Some(segment);
            }
        }
        self.model.segment_at(rank)
    }

    /// Scrubbing: the messages at map height `y` go to the timeline's top.
    fn scrub(&self, geometry: &Geometry, y: f32, ctx: &mut EventContext) {
        let rank = match geometry.at(y) {
            Some(Hit::Rank(rank)) => rank,
            Some(Hit::Gap(index)) => geometry.gaps[index].min(geometry.n.saturating_sub(1)),
            None => return,
        };
        if let Some(&at) = self.model.times.get(rank) {
            log::debug!(target: LOG, "scrub: map y {y:.1} -> rank {rank} of {}", geometry.n);
            (self.on_action)(MapAction::Scrub(at), ctx);
        }
    }
}

impl Element for MapWrap {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = constraint.max;
        self.size = Some(size);
        let height = size.y();
        let gaps: Vec<usize> = self.model.gaps.iter().map(|g| g.rank).collect();
        // Before the timeline has a height, a page is what the map's own height holds.
        let per_page = if self.per_page > 1. {
            self.per_page
        } else {
            (height / NOMINAL_ROW).max(1.)
        };
        let geometry = Geometry::new(height, self.model.len(), gaps, per_page);
        let length = geometry.length();
        let band = self.band_pixels(&geometry);
        let offset = {
            let mut inner = self.state.0.borrow_mut();
            inner.layouts += 1;
            let before = inner.offset;
            inner.height = height;
            inner.length = length;
            inner.scale = geometry.scale;
            // Follow the timeline when it moved, not when the map was scrolled.
            let key = self.band.map(|band| (band, height, length));
            let mut why = "kept";
            if key != inner.followed
                && let Some(band) = band
            {
                why = match inner.followed {
                    Some((ranks, h, l)) if ranks == self.band.unwrap_or_default() => {
                        if h != height {
                            "followed: map height changed"
                        } else if l != length {
                            "followed: map length changed"
                        } else {
                            "followed"
                        }
                    }
                    Some(_) => "followed: the timeline moved",
                    None => "followed: first band",
                };
                inner.offset = MapState::follow(inner.offset, band, height, length);
                inner.followed = key;
            }
            let max = (length - height).max(0.);
            if inner.offset > max {
                why = "clamped to the end";
            }
            inner.offset = inner.offset.clamp(0., max);
            let text = format!(
                "height {height:.1}, {} messages, {} gaps, {:.2} per page -> scale {:.4} px/message ({}), length {length:.1}; band ranks {:?} at {:?} px; offset {:.1}",
                self.model.len(),
                geometry.gaps.len(),
                self.per_page,
                geometry.scale,
                if length > height + 0.5 {
                    "scrolls"
                } else {
                    "fits"
                },
                self.band,
                band.map(|(t, b)| (t.round(), b.round())),
                inner.offset,
            );
            if inner.logged_layout != text {
                log::debug!(
                    target: LOG,
                    "layout #{} ({} paints): {text} (was {before:.1}, {why})",
                    inner.layouts,
                    inner.paints
                );
                inner.logged_layout = text;
            }
            inner.offset
        };

        // Month labels in view, the year pinned at the top, the arrows' labels.
        self.labels.clear();
        let mut last_label = f32::NEG_INFINITY;
        let top_room = if offset > 0. { ARROW_HEIGHT } else { 0. };
        if let Some(Hit::Rank(rank)) = geometry.at(offset + top_room)
            && let Some(month) = self
                .model
                .months
                .iter()
                .take_while(|m| m.rank <= rank)
                .last()
        {
            let label = self.label(format!("'{:02}", month.year % 100), true, self.colors.muted);
            self.labels.push((vec2f(2., top_room + 1.), label));
            last_label = top_room + 1.;
        }
        for (i, month) in self.model.months.iter().enumerate() {
            let y = geometry.y_start(month.rank) - offset;
            if y < top_room || y > height - ARROW_HEIGHT {
                continue;
            }
            if y - last_label < LABEL_SPACING || i == 0 {
                continue;
            }
            let (text, bold) = if month.month == 1 {
                (format!("'{:02}", month.year % 100), true)
            } else {
                (month_name(month.month).to_owned(), false)
            };
            self.labels
                .push((vec2f(2., y), self.label(text, bold, self.colors.muted)));
            last_label = y;
        }
        if offset > 0. {
            let text = self.beyond(&geometry, offset - 1., true);
            self.labels
                .push((vec2f(6., 3.), self.label(text, false, self.colors.text)));
        }
        if offset + height < length - 0.5 {
            let text = self.beyond(&geometry, offset + height + 1., false);
            self.labels.push((
                vec2f(6., height - ARROW_HEIGHT + 3.),
                self.label(text, false, self.colors.text),
            ));
        }
        let label_constraint = SizeConstraint::new(Vector2F::zero(), vec2f(size.x(), LINE * 2.));
        for (_, label) in &mut self.labels {
            label.layout(label_constraint, ctx, app);
        }
        self.geometry = Some(geometry);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        for (_, label) in &mut self.labels {
            label.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let size = self.size.unwrap_or_default();
        let Some(geometry) = self.geometry.clone() else {
            return;
        };
        let (offset, height, length) = {
            let mut inner = self.state.0.borrow_mut();
            inner.paints += 1;
            log::trace!(target: LOG, "paint #{} at offset {:.1}", inner.paints, inner.offset);
            (inner.offset, inner.height, inner.length)
        };
        let width = size.x();
        let lane_width = self.lane_width(width);
        let colors = self.colors;
        ctx.scene
            .start_layer(ClipBounds::BoundedBy(RectF::new(origin, size)));
        // The layer's own z-index: events are checked against what lies above it.
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        // The whole area takes events.
        ctx.scene
            .draw_rect_with_hit_recording(RectF::new(origin, size))
            .with_background(colors.background);
        let at = |x: f32, y: f32| origin + vec2f(x, y - offset);
        let visible = |top: f32, bottom: f32| bottom >= offset && top <= offset + height;

        // Lanes: a faint track each; the neutral lane of a chat without analysis.
        for lane in 0..self.model.lanes.len() {
            let x = GUTTER + lane as f32 * lane_width;
            let track = if self.model.ready() { 0.05 } else { 0.18 };
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    origin + vec2f(x + 1., 0.),
                    vec2f((lane_width - 2.).max(1.), size.y()),
                ))
                .with_background(alpha(colors.text, track));
        }
        // Segments.
        let first_visible = match geometry.at(offset) {
            Some(Hit::Rank(rank)) => rank,
            _ => 0,
        };
        let start = self
            .model
            .segments
            .partition_point(|s| s.last < first_visible);
        for segment in &self.model.segments[start..] {
            let top = geometry.y_start(segment.first);
            if top > offset + height {
                break;
            }
            let mut bottom = geometry.y_end(segment.last).max(top + MIN_SEGMENT);
            if !visible(top, bottom) {
                continue;
            }
            // A hairline between segments, where there is room for it.
            if bottom - top > 3. {
                bottom -= 1.;
            }
            let full = lane_width - 2.;
            let strip = if self.show_confidence {
                full * f32::from(segment.third + 1) / 3.
            } else {
                full
            };
            let x = GUTTER + segment.lane as f32 * lane_width + 1.;
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    at(x, top),
                    vec2f(strip.max(1.), bottom - top),
                ))
                .with_background(match (self.focus, &self.model.sense) {
                    (Some(focus), Some(sense)) if !focus.contains(sense, segment.index) => {
                        alpha(topic_color(segment.colour, colors.dark), 0.2)
                    }
                    _ => topic_color(segment.colour, colors.dark),
                });
        }
        // Month ticks.
        for month in &self.model.months {
            let y = geometry.y_start(month.rank);
            if !visible(y, y) {
                continue;
            }
            let tick = if month.month == 1 { GUTTER - 2. } else { 6. };
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(at(GUTTER - tick, y), vec2f(tick, 1.)))
                .with_background(alpha(colors.muted, 0.7));
        }
        // Gaps: hatched blocks across the lanes.
        for index in 0..geometry.gaps.len() {
            let top = geometry.gap_top(index);
            if !visible(top, top + GAP_HEIGHT) {
                continue;
            }
            let block = RectF::new(
                at(GUTTER, top + 2.),
                vec2f(width - GUTTER - 2., GAP_HEIGHT - 4.),
            );
            ctx.scene
                .draw_rect_without_hit_recording(block)
                .with_background(alpha(colors.muted, 0.12))
                .with_border(Border {
                    dash: Some(warpui::scene::Dash {
                        dash_length: 3.,
                        gap_length: 2.,
                        force_consistent_gap_length: true,
                    }),
                    ..Border::all(1.).with_border_color(alpha(colors.muted, 0.6))
                });
            let mut y = 4.;
            while y < GAP_HEIGHT - 4. {
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        at(GUTTER + 2., top + y),
                        vec2f(width - GUTTER - 6., 1.),
                    ))
                    .with_background(alpha(colors.muted, 0.3));
                y += 4.;
            }
        }
        // The search strip: a tick per matching message.
        if !self.search.is_empty() {
            let x = width - SEARCH_STRIP;
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    origin + vec2f(x, 0.),
                    vec2f(SEARCH_STRIP, size.y()),
                ))
                .with_background(alpha(colors.accent, 0.12));
            let tick = geometry.scale.max(2.);
            for (rank, _) in self.search.iter() {
                let y = geometry.y_start(*rank);
                if !visible(y, y + tick) {
                    continue;
                }
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        at(x, y),
                        vec2f(SEARCH_STRIP, tick),
                    ))
                    .with_background(colors.accent);
            }
        }
        // The "New messages" mark.
        if let Some(rank) = self.model.new_messages {
            let y = geometry.y_start(rank);
            if visible(y, y) {
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        at(GUTTER, y),
                        vec2f(width - GUTTER, 1.5),
                    ))
                    .with_background(colors.mark);
            }
        }
        // The band.
        if let Some((top, bottom)) = self.band_pixels(&geometry) {
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    at(GUTTER - 2., top),
                    vec2f(width - GUTTER + 1., bottom - top),
                ))
                .with_background(alpha(colors.text, 0.12))
                .with_border(Border::all(1.).with_border_color(alpha(colors.text, 0.55)))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.)));
        }
        // Arrows.
        let mut arrows = Vec::new();
        if offset > 0. {
            arrows.push(0.);
        }
        if offset + height < length - 0.5 {
            arrows.push(height - ARROW_HEIGHT);
        }
        for y in arrows {
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    origin + vec2f(0., y),
                    vec2f(width, ARROW_HEIGHT),
                ))
                .with_background(blend(colors.background, colors.text, 0.12));
        }
        for (position, label) in &mut self.labels {
            label.paint(origin + *position, ctx, app);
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
        let (Some(origin), Some(size), Some(geometry)) =
            (self.origin, self.size, self.geometry.clone())
        else {
            return false;
        };
        let Some(event) = event.at_z_index(origin.z_index(), ctx) else {
            return false;
        };
        let bounds = RectF::new(origin.xy(), size);
        let (offset, height, length) = {
            let inner = self.state.0.borrow();
            (inner.offset, inner.height, inner.length)
        };
        // Map coordinates: x from the map's left, y from the top of the whole map.
        let local = |position: Vector2F| position - origin.xy() + vec2f(0., offset);
        match event {
            // Ctrl+Wheel is the window's zoom (M9 step 1b): left to the parents.
            Event::ScrollWheel {
                position,
                delta,
                precise,
                modifiers,
            } if bounds.contains_point(*position) && !modifiers.ctrl => {
                let pixels = if *precise {
                    delta.y()
                } else {
                    delta.y() * WHEEL_LINE
                };
                self.state.scroll_by(-pixels);
                ctx.notify();
                true
            }
            Event::LeftMouseDown { position, .. } if bounds.contains_point(*position) => {
                let y = position.y() - origin.xy().y();
                let up = offset > 0. && y < ARROW_HEIGHT;
                let down = offset + height < length - 0.5 && y > height - ARROW_HEIGHT;
                let p = local(*position);
                let press = if up || down {
                    self.state.scroll_by(if up { -0.8 } else { 0.8 } * height);
                    Press::Arrow { up }
                } else if let Some((top, bottom)) = self.band_pixels(&geometry)
                    && p.y() >= top - 2.
                    && p.y() <= bottom + 2.
                {
                    Press::Band { grab: p.y() - top }
                } else {
                    Press::Map {
                        start: p,
                        scrubbing: false,
                    }
                };
                log::debug!(
                    target: LOG,
                    "press at y {:.1} (map {:.1}, offset {offset:.1}): {press:?}",
                    y,
                    p.y()
                );
                self.state.0.borrow_mut().press = Some(press);
                if matches!(press, Press::Arrow { .. }) {
                    (self.on_action)(MapAction::ArrowHeld, ctx);
                }
                ctx.notify();
                true
            }
            Event::RightMouseDown { position, .. } if bounds.contains_point(*position) => {
                let p = local(*position);
                let segment = match geometry.at(p.y()) {
                    Some(Hit::Rank(rank)) => self
                        .segment_hit(&geometry, p, size.x(), rank)
                        .map(|s| s.index),
                    _ => None,
                };
                if let Some(segment) = segment {
                    (self.on_action)(
                        MapAction::Menu {
                            segment,
                            at: *position,
                            up: false,
                        },
                        ctx,
                    );
                }
                true
            }
            Event::LeftMouseDragged { position, .. } => {
                let press = self.state.0.borrow().press;
                let p = local(*position);
                if press.is_some() {
                    log::debug!(
                        target: LOG,
                        "drag at window y {:.1}, map top {:.1}, offset {offset:.1} -> map y {:.1}",
                        position.y(),
                        origin.xy().y(),
                        p.y()
                    );
                }
                match press {
                    Some(Press::Band { grab }) => {
                        self.scrub(&geometry, p.y() - grab, ctx);
                        true
                    }
                    Some(Press::Map { start, scrubbing }) => {
                        if scrubbing || (p - start).length() > DRAG_START {
                            self.state.0.borrow_mut().press = Some(Press::Map {
                                start,
                                scrubbing: true,
                            });
                            self.scrub(&geometry, p.y(), ctx);
                        }
                        true
                    }
                    Some(Press::Arrow { .. }) => true,
                    None => false,
                }
            }
            Event::LeftMouseUp { .. } => {
                let press = self.state.0.borrow_mut().press.take();
                match press {
                    Some(Press::Map {
                        start,
                        scrubbing: false,
                    }) => {
                        let action = self.target(&geometry, start, size.x());
                        log::debug!(
                            target: LOG,
                            "click at map ({:.1}, {:.1}) -> {:?}",
                            start.x(),
                            start.y(),
                            action.as_ref().map(|action| match action {
                                MapAction::Jump(_) => "jump to a segment".to_owned(),
                                other => format!("{other:?}"),
                            })
                        );
                        if let Some(action) = action {
                            (self.on_action)(action, ctx);
                        }
                        true
                    }
                    Some(_) => {
                        ctx.notify();
                        true
                    }
                    None => false,
                }
            }
            Event::MouseMoved { position, .. } => {
                let inside = bounds.contains_point(*position);
                let hover = inside.then(|| local(*position));
                let mut inner = self.state.0.borrow_mut();
                let before = inner.hover.and_then(|p| geometry.at(p.y()));
                let after = hover.and_then(|p| geometry.at(p.y()));
                let lane = |p: Option<Vector2F>| p.map(|p| (p.x() < GUTTER, p.x() as i32 / 4));
                let changed = before != after || lane(inner.hover) != lane(hover);
                inner.hover = hover;
                if changed {
                    ctx.notify();
                }
                false
            }
            _ => false,
        }
    }
}

fn blend(a: ColorU, b: ColorU, t: f32) -> ColorU {
    let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    ColorU::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), 255)
}

fn month_name(month: u32) -> &'static str {
    [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(month as usize + 11) % 12]
}

/// The tooltip of what the pointer is over: a segment or a gap (§4.3).
pub fn tooltip(
    model: &MapModel,
    state: &MapState,
    width: f32,
    search: &[(usize, PostId)],
) -> Option<Vec<String>> {
    if state.0.borrow().press.is_some() {
        return None;
    }
    let p = state.hover()?;
    let geometry = Geometry {
        n: model.len(),
        scale: state.0.borrow().scale,
        gaps: model.gaps.iter().map(|g| g.rank).collect(),
    };
    let strip = if search.is_empty() { 0. } else { SEARCH_STRIP };
    // Over the search strip: the match a click takes.
    if strip > 0. && p.x() >= width - strip - 2. {
        let post = nearest_match(&geometry, search, p.y())?;
        let index = search.iter().position(|(_, p)| *p == post)?;
        let at = model.times.get(search[index].0).copied()?;
        let date = model.zone.unwrap_or(Zone::Local).date(at);
        return Some(vec![
            format!("Match {} of {}", index + 1, search.len()),
            date.format("%a %-d %b %Y").to_string(),
            "Click: show it".to_owned(),
        ]);
    }
    let width = width - strip;
    match geometry.at(p.y())? {
        Hit::Gap(index) => {
            let gap = &model.gaps[index];
            let span = match (gap.kind, gap.from, gap.to) {
                (GapKind::Older, Some(from), _) => {
                    format!(
                        "older history, the chat started {}",
                        model.month_label(from)
                    )
                }
                (GapKind::Older, None, _) => "older history".to_owned(),
                (GapKind::Newer, Some(from), _) => {
                    format!("newer than {}", model.month_label(from))
                }
                (_, Some(from), Some(to)) => {
                    let (a, b) = (model.month_label(from), model.month_label(to));
                    if a == b { a } else { format!("{a} – {b}") }
                }
                _ => String::new(),
            };
            Some(vec![
                "Messages not loaded".to_owned(),
                span,
                "Click: load them from the server".to_owned(),
            ])
        }
        Hit::Rank(rank) => {
            let sense = model.sense.as_ref()?;
            let segment = if p.x() >= GUTTER && model.ready() {
                let lane = ((p.x() - GUTTER)
                    / ((width - GUTTER - 4.) / model.lanes.len().max(1) as f32))
                    as usize;
                model
                    .segment_at(rank)
                    .filter(|s| s.lane == lane)
                    .or_else(|| model.segment_at(rank))
            } else {
                model.segment_at(rank)
            }?;
            let s = sense.segments.get(segment.index)?;
            let topic = sense
                .broad
                .get(s.broad)
                .map(|t| t.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Topic".to_owned());
            let confidence = if s.topic_by_user {
                "set by you"
            } else {
                ["low confidence", "medium confidence", "high confidence"]
                    [usize::from(s.third.min(2))]
            };
            let corrected = if s.corrected() && !s.topic_by_user {
                " · corrected by you"
            } else {
                ""
            };
            let date = model.zone.unwrap_or(Zone::Local).date(s.first_at);
            Some(vec![
                s.title.clone(),
                format!("{topic} · {confidence}{corrected}"),
                format!(
                    "{} · {} message{}",
                    date.format("%-d %b %Y"),
                    s.span.len(),
                    if s.span.len() == 1 { "" } else { "s" }
                ),
            ])
        }
    }
}

#[cfg(test)]
#[path = "map_wrap_tests.rs"]
mod tests;
