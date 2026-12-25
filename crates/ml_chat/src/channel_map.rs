// SPDX-License-Identifier: AGPL-3.0-only

//! The chat view's MapWrap (MatterLite-Sense.md §4): keeping a chat's [`MapModel`] current,
//! drawing the map beside the timeline, and moving the chat when the map is used.

use std::rc::Rc;
use std::time::Duration;

use mm_model::{ChannelId, PostId};
use mm_store::{Key, Store};
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Element, OffsetPositioning, ParentAnchor, ParentOffsetBounds,
};
use warpui::ui_components::components::UiComponent as _;
use warpui::{AppContext, SingletonEntity as _, ViewContext};

use super::{ChannelAction, ChannelView, Chat, RowData, RowStyle};
use crate::map_wrap::{self, GapKind, MapAction, MapColors, MapModel, MapWrap};
use crate::session::Session;
use crate::settings::SenseSettings;
use crate::tabs::ChatKey;
use crate::timeline::{self, RowKey};
use settings::Setting as _;

/// Holding an arrow: the first repeat after this, then one per [`ARROW_REPEAT`] (§4.2).
const ARROW_DELAY: Duration = Duration::from_millis(400);
const ARROW_REPEAT: Duration = Duration::from_millis(120);
/// A gap's "not loaded" row is shown this far below the top.
const HOLE_OFFSET: f32 = 40.;

/// A tooltip and where it goes.
pub(super) type Tooltip = (Box<dyn Element>, OffsetPositioning);

/// What a chat's map was built from; it is built again when this changes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MapKey {
    sense: usize,
    posts: usize,
    ranges: Vec<(Key, Key, bool, bool)>,
    last_viewed_at: Option<i64>,
}

/// A chat's map and what it was built from.
pub(super) struct ChatMap {
    pub(super) key: MapKey,
    pub(super) model: Rc<MapModel>,
}

impl ChannelView {
    /// Builds the open channel's map again if its analysis, loaded history or "New messages"
    /// line changed.
    pub(super) fn update_map(&mut self, store: &Store, ctx: &mut ViewContext<Self>) {
        let Some(ChatKey::Channel(channel)) = self.key.clone() else {
            return;
        };
        let sense = Session::as_ref(ctx)
            .sense()
            .and_then(|sense| sense.read().ok()?.get(&channel).cloned());
        let Some(chat) = self.chats.get_mut(&ChatKey::Channel(channel.clone())) else {
            return;
        };
        let timeline = store.timelines.get(&channel);
        let key = MapKey {
            sense: sense
                .as_ref()
                .map_or(0, |sense| std::sync::Arc::as_ptr(sense) as usize),
            posts: timeline.map_or(0, |t| t.len()),
            ranges: timeline.map_or_else(Vec::new, |t| {
                t.ranges()
                    .iter()
                    .map(|r| (r.oldest.clone(), r.newest.clone(), r.recent, r.start))
                    .collect()
            }),
            last_viewed_at: chat.last_viewed_at,
        };
        if chat.map.as_ref().is_some_and(|map| map.key == key) {
            return;
        }
        let started = std::time::Instant::now();
        let why = match &chat.map {
            None => "new".to_owned(),
            Some(map) => {
                let mut changed = Vec::new();
                if map.key.sense != key.sense {
                    changed.push("analysis");
                }
                if map.key.posts != key.posts {
                    changed.push("posts");
                }
                if map.key.ranges != key.ranges {
                    changed.push("loaded ranges");
                }
                if map.key.last_viewed_at != key.last_viewed_at {
                    changed.push("new-messages line");
                }
                changed.join(", ")
            }
        };
        let model = MapModel::build(store, &channel, sense, chat.last_viewed_at);
        log::debug!(
            "map of {channel} ({why}): {} messages, {} segments, {} lanes, {} gaps in {:.1} ms",
            model.len(),
            model.segments.len(),
            model.lanes.len(),
            model.gaps.len(),
            started.elapsed().as_secs_f64() * 1000.
        );
        chat.map = Some(ChatMap {
            key,
            model: Rc::new(model),
        });
    }

    /// A chat's analysis changed: its rows (dividers) and map again, if it is on screen.
    pub(super) fn on_sense_updated(&mut self, channel: &ChannelId, ctx: &mut ViewContext<Self>) {
        if self.key != Some(ChatKey::Channel(channel.clone())) {
            return;
        }
        // A focus on a topic that is gone (the user's, with its last segment) ends.
        let stale =
            Session::as_ref(ctx).focus(channel).is_some() && self.focus_state(ctx).is_none();
        if stale {
            let channel = channel.clone();
            Session::handle(ctx).update(ctx, |session, ctx| session.set_focus(&channel, None, ctx));
        }
        self.refresh(ctx);
    }

    /// The map beside the timeline and its tooltip, when the chat shows one: a channel's chat
    /// that doesn't fit on the screen or misses history (§4.6), with MapWrap on.
    pub(super) fn render_map(
        &self,
        chat: &Chat,
        style: &RowStyle,
        app: &AppContext,
    ) -> Option<(Box<dyn Element>, Option<Tooltip>)> {
        if !matches!(self.key, Some(ChatKey::Channel(_))) {
            return None;
        }
        let settings = SenseSettings::as_ref(app);
        if !*settings.show_map.value() {
            return None;
        }
        let model = chat.map.as_ref()?.model.clone();
        if model.is_empty() && model.gaps.is_empty() {
            return None;
        }
        // The posts on screen: the band, and how many a page holds.
        let rows = &self.shared.rows;
        let per_page = chat.list.page_rows();
        let partial = chat
            .span
            .as_ref()
            .is_some_and(|s| s.from.is_some() || s.to.is_some());
        if model.gaps.is_empty() && !partial && (model.len() as f32) < 1.5 * per_page {
            chat.map_state.log_input(format!(
                "hidden: {} messages fit in 1.5 pages of {per_page:.2}",
                model.len()
            ));
            return None;
        }
        let band = chat
            .visible
            .and_then(|(first, last, _)| model.ranks_between(first, last));
        chat.map_state.log_input(format!(
            "rows {}..={} of {} ({} posts visible, at bottom {}), band ranks {band:?} of {}, {per_page:.2} per page, partial {partial}, {} gaps",
            chat.viewport.first,
            chat.viewport.last,
            rows.len(),
            chat.visible.map_or(0, |(_, _, count)| count),
            chat.viewport.at_bottom,
            model.len(),
            model.gaps.len(),
        ));
        let appearance = Appearance::as_ref(app);
        let background = appearance.theme().background().into_solid();
        let colors = MapColors {
            dark: map_wrap::is_dark(appearance),
            text: style.text,
            muted: style.muted,
            background,
            mark: style.chat.new_message_separator,
            accent: appearance.theme().accent().into_solid(),
        };
        // History search's matches on the map, by rank.
        let search: map_wrap::SearchTicks = match &self.search_matches {
            Some((channel, times))
                if self.key == Some(ChatKey::Channel(channel.clone())) && !times.is_empty() =>
            {
                Rc::new(
                    times
                        .iter()
                        .map(|(at, post)| {
                            let rank = model.times.partition_point(|t| t < at);
                            (rank.min(model.len().saturating_sub(1)), post.clone())
                        })
                        .collect(),
                )
            }
            _ => Rc::default(),
        };
        let width = (*settings.map_width.value()).clamp(48, 160) as f32;
        let root_position = self.posts.root_position();
        let map = MapWrap::new(
            model.clone(),
            chat.map_state.clone(),
            colors,
            style.font,
            style.size - 3.,
            band,
            per_page,
            *settings.show_confidence.value(),
            self.focus_state(app).map(|(_, focus)| focus),
            move |action, ctx| {
                // The menu's place, in the chat's area.
                let action = match action {
                    MapAction::Menu { segment, at, .. } => {
                        let root = ctx.element_position_by_id(root_position.clone());
                        MapAction::Menu {
                            segment,
                            at: at - root.map(|rect| rect.origin()).unwrap_or_default(),
                            up: root.is_some_and(|rect| at.y() > rect.center().y()),
                        }
                    }
                    action => action,
                };
                ctx.dispatch_typed_action(ChannelAction::Map(action))
            },
        )
        .with_search(search.clone())
        .finish();
        let map = ConstrainedBox::new(map).with_width(width).finish();
        // No tooltip over an open menu.
        let tooltip = map_wrap::tooltip(&model, &chat.map_state, width, &search)
            .filter(|_| self.topic_menu.is_none() && self.menu.is_none())
            .map(|lines| {
                let hover = chat.map_state.hover().unwrap_or_default();
                let element = appearance
                    .ui_builder()
                    .tool_tip(lines.join("\n"))
                    .build()
                    .finish();
                let positioning = OffsetPositioning::offset_from_parent(
                    pathfinder_geometry::vector::vec2f(
                        -width - 8.,
                        hover.y() - chat.map_state.offset(),
                    ),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                );
                (element, positioning)
            });
        Some((map, tooltip))
    }

    pub(super) fn on_map_action(&mut self, action: &MapAction, ctx: &mut ViewContext<Self>) {
        match action {
            MapAction::Jump(post) => {
                self.show_post(post, ctx);
            }
            MapAction::Scrub(at) => self.scroll_to_time(*at, ctx),
            MapAction::Gap(index) => self.show_gap(*index, ctx),
            MapAction::ArrowHeld => self.repeat_arrow(ARROW_DELAY, ctx),
            MapAction::Menu { segment, at, up } => self.open_map_menu(*segment, *at, *up, ctx),
        }
    }

    /// Keeps scrolling the map while an arrow is held.
    fn repeat_arrow(&mut self, delay: Duration, ctx: &mut ViewContext<Self>) {
        let _ = ctx.spawn(
            async move { warpui::r#async::Timer::after(delay).await },
            |me, _, ctx| {
                let Some(chat) = me.chat() else { return };
                let Some(up) = chat.map_state.arrow_held() else {
                    return;
                };
                let step = 0.4 * chat.map_state.height();
                chat.map_state.scroll_by(if up { -step } else { step });
                ctx.notify();
                me.repeat_arrow(ARROW_REPEAT, ctx);
            },
        );
    }

    /// The first post at or after `at` at the top of the timeline, without a flash
    /// (dragging the band, scrubbing). The rows move there if they hold another part of the
    /// chat.
    fn scroll_to_time(&mut self, at: i64, ctx: &mut ViewContext<Self>) {
        self.scroll_to_time_at(at, 0., ctx);
    }

    /// [`Self::scroll_to_time`], with the post `offset` below the top.
    fn scroll_to_time_at(&mut self, at: i64, offset: f32, ctx: &mut ViewContext<Self>) {
        let Some(post) = self.post_at(at, ctx) else {
            return;
        };
        let in_rows = |me: &Self| {
            me.shared
                .rows
                .iter()
                .any(|row| matches!(row, RowData::Post(data) if data.post.id == post))
        };
        if !in_rows(self) && self.bring_into_rows(&post, ctx) {
            self.refresh(ctx);
        }
        let Some(chat) = self.key.clone().and_then(|key| self.chats.get_mut(&key)) else {
            return;
        };
        chat.list.scroll_to(RowKey::Post(post.clone()), offset);
        chat.jump_to_new = false;
        self.shown = Some(post);
        self.shown_wait = super::SHOWN_WAIT;
        ctx.notify();
    }

    /// The channel's first loaded post at or after `at` (else its newest).
    fn post_at(&self, at: i64, ctx: &ViewContext<Self>) -> Option<PostId> {
        let Some(ChatKey::Channel(channel)) = &self.key else {
            return None;
        };
        let store = Session::as_ref(ctx).store()?.read().ok()?;
        let timeline = store.timelines.get(channel)?;
        timeline
            .keys_after(&(at, PostId::default()))
            .next()
            .or(timeline.newest())
            .map(|key| key.1.clone())
    }

    /// The "not loaded" row of the gap holding `day` (a hatched day of the History
    /// Calendar).
    pub(crate) fn show_gap_on(&mut self, day: chrono::NaiveDate, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.chat() else { return };
        let Some(map) = &chat.map else { return };
        let zone = map.model.zone.unwrap_or(mm_store::Zone::Local);
        let index = map.model.gaps.iter().position(|gap| {
            gap.from.is_none_or(|from| zone.date(from) <= day)
                && gap.to.is_none_or(|to| day <= zone.date(to))
        });
        if let Some(index) = index {
            self.show_gap(index, ctx);
        }
    }

    /// A gap's "not loaded" row in view (§4.5): the rows move to the part of the chat next
    /// to it, and the list to the row. A gap between loaded stretches shows the last post
    /// before it at the top instead, beneath the buttons there: the hole below it then loads
    /// the posts after it, which fill the screen and move the hole away, like a segment's
    /// strip showing the segment's start (ReportedIssues.md MAP-001).
    fn show_gap(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some(chat) = self.chat() else { return };
        let Some(map) = &chat.map else { return };
        let Some(gap) = map.model.gaps.get(index).cloned() else {
            return;
        };
        if gap.kind == GapKind::Newer || gap.rank >= map.model.len() {
            self.jump_to_bottom(ctx);
            return;
        }
        if gap.kind == GapKind::Between && gap.rank > 0 {
            let at = map.model.times[gap.rank - 1];
            self.scroll_to_time_at(at, super::TOP_JUMP_OFFSET, ctx);
            return;
        }
        let at = map.model.times[gap.rank];
        self.scroll_to_time(at, ctx);
        let Some(post) = self.post_at(at, ctx) else {
            return;
        };
        let rows = &self.shared.rows;
        let Some(row) = rows
            .iter()
            .position(|row| matches!(row, RowData::Post(data) if data.post.id == post))
        else {
            return;
        };
        let Some(hole) = (row.saturating_sub(3)..row)
            .rev()
            .find(|&i| matches!(rows[i], RowData::Hole { .. }))
        else {
            return;
        };
        let Some(chat) = self.key.clone().and_then(|key| self.chats.get_mut(&key)) else {
            return;
        };
        if let Some(key) = chat.list.key_at(hole) {
            chat.list.scroll_to(key, HOLE_OFFSET);
        }
        ctx.notify();
    }
}

/// A "not loaded" row's text (§4.5).
pub(super) fn hole_label(
    kind: timeline::HoleKind,
    before: Option<i64>,
    after: Option<i64>,
    created: Option<i64>,
    zone: mm_store::Zone,
) -> String {
    let month = |at: i64| zone.date(at).format("%B %Y").to_string();
    match kind {
        timeline::HoleKind::Older => match created.filter(|&at| at > 0) {
            Some(at) => format!("Older history not loaded (the chat started {})", month(at)),
            None => "Older history not loaded".to_owned(),
        },
        timeline::HoleKind::Newer => "Newer messages not loaded".to_owned(),
        timeline::HoleKind::Gap => match (before, after) {
            (Some(a), Some(b)) if month(a) == month(b) => {
                format!("Messages not loaded in {}", month(a))
            }
            (Some(a), Some(b)) => {
                format!("Messages not loaded between {} and {}", month(a), month(b))
            }
            _ => "Messages not loaded".to_owned(),
        },
        timeline::HoleKind::Replies => "Loading replies…".to_owned(),
    }
}

#[cfg(test)]
#[path = "channel_map_tests.rs"]
mod tests;
