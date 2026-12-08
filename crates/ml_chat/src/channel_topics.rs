// SPDX-License-Identifier: AGPL-3.0-only

//! Topic dividers and the user's corrections in a channel's chat (MatterLite-Sense.md §5): a
//! divider row above the first post of each confirmed segment, its menu (rename, set label
//! with a label set, set topic, merge, remove my correction), renaming in place, dragging a divider to move the boundary,
//! and the post menu's "Start topic here" and "Merge with previous topic". Also the topic
//! focus in the chat (§6): rows outside it are veiled, the divider's chip and MapWrap's menu
//! set it, and Alt+PageUp/PageDown step through its segments.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ml_editor::{EditorView, Event as EditorEvent, SingleLineEditorOptions, TextOptions};
use mm_model::PostId;
use mm_sense::{ChatSense, Correction, CorrectionKind, LabelChoice, Segment};
use mm_store::Store;
use mm_sync::{Command, SenseChange};
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::Vector2F;
use warp_core::ui::appearance::Appearance;
use warp_core::ui::icons::Icon;
use warpui::ClipBounds;
use warpui::color::ColorU;
use warpui::elements::{
    AfterLayoutContext, EventContext, LayoutContext, PaintContext, Point, SizeConstraint,
};
use warpui::elements::{
    Border, ChildView, ConstrainedBox, Container, CornerRadius, CrossAxisAlignment, Dismiss,
    DragAxis, Draggable, DraggableState, Expanded, Flex, Hoverable, MainAxisSize, MouseStateHandle,
    ParentElement, Radius, Rect, Shrinkable, Text,
};
use warpui::event::DispatchedEvent;
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, Element, SingletonEntity as _, ViewContext, ViewHandle};

use super::{ChannelAction, ChannelView, RowData, RowState, RowStyle, SIDE_PADDING, Shared};
use crate::chats_view::{fade, icon};
use crate::map_wrap::topic_color;
use crate::outline::{self, TopicFocus};
use crate::post_menu::PostMenuItem;
use crate::session::Session;
use crate::settings::SenseSettings;
use crate::tabs::ChatKey;
use crate::timeline::Row;
use settings::Setting as _;

const MENU_WIDTH: f32 = 260.;
/// Topics listed by "Set topic…".
const MAX_TOPICS: usize = 12;
/// Topic chips and menu entries are cut to this many characters.
const MAX_NAME: usize = 40;

/// What a divider, its menu and its field dispatch.
#[derive(Clone, Debug, PartialEq)]
pub enum TopicAction {
    /// The menu of the divider above `post`, at a point of the chat's area (relative to
    /// [`crate::post_menu::PostMenuHost::root_position`]).
    OpenMenu {
        post: PostId,
        at: Vector2F,
        up: bool,
    },
    CloseMenu,
    Choose(TopicItem),
    /// Sets the chat's topic focus, or clears it when it is that one already.
    Focus(TopicFocus),
    /// The divider above `post` was dropped with its middle `y` pixels below the
    /// timeline's top.
    Drop {
        post: PostId,
        y: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum TopicItem {
    Rename,
    /// Lists the labels to choose from (a chat with a label set).
    SetLabel,
    /// A label of the chat's set, by position.
    Label(usize),
    /// Names a new label, added to the set.
    NewLabel,
    /// Lists the topics to choose from.
    SetTopic,
    /// A specific topic, by number.
    Topic(usize),
    NewTopic,
    Merge,
    Remove,
    /// MapWrap's menu (Sense §4.3): focus a specific topic, a broad topic, none.
    FocusTopic(usize),
    FocusBroad(usize),
    ClearFocus,
    /// The segment's row in the History pane's Outline.
    OpenInHistory,
}

/// A divider row's data (§5.1).
#[derive(Clone, Debug, Default, Hash)]
pub(super) struct DividerData {
    /// The segment's first post.
    pub post: PostId,
    pub title: String,
    pub topic: String,
    /// The lane's colour number (its broad topic).
    pub colour: usize,
    /// Its specific topic (a click on the chip focuses it).
    pub specific: usize,
    /// The chat has a label set: the chip names the label and focuses it.
    pub labelled: bool,
    /// "split by you, renamed by you".
    pub note: Option<String>,
    /// In the chat's low third of confidence, and not set by the user.
    pub low: bool,
}

/// A divider's drag state and its menu button's hover state, kept across renders.
#[derive(Default)]
pub(super) struct DividerStates(RefCell<HashMap<PostId, DividerState>>);

#[derive(Clone, Default)]
struct DividerState {
    drag: DraggableState,
    button: MouseStateHandle,
    chip: MouseStateHandle,
}

impl DividerStates {
    fn of(&self, post: &PostId) -> DividerState {
        self.0.borrow_mut().entry(post.clone()).or_default().clone()
    }
}

/// A segment being named in place: its title ("Rename…"), a new topic ("New topic…") or a
/// new label ("New label…").
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Naming {
    /// The segment's first post.
    pub post: PostId,
    pub topic: bool,
    pub label: bool,
}

/// The open divider menu.
pub(super) struct TopicMenu {
    post: PostId,
    at: Vector2F,
    up: bool,
    items: Vec<Vec<(TopicItem, String)>>,
    states: Vec<MouseStateHandle>,
}

impl TopicMenu {
    fn new(post: PostId, at: Vector2F, up: bool, items: Vec<Vec<(TopicItem, String)>>) -> Self {
        let states = items
            .iter()
            .flatten()
            .map(|_| MouseStateHandle::default())
            .collect();
        Self {
            post,
            at,
            up,
            items,
            states,
        }
    }

    /// The first post of the segment it is for.
    pub(super) fn post(&self) -> &PostId {
        &self.post
    }

    /// The menu, for the chat's stack, and where it goes.
    pub(super) fn render(
        &self,
        root_position: String,
        appearance: &Appearance,
    ) -> (Box<dyn Element>, warpui::elements::OffsetPositioning) {
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, PositionedElementAnchor, PositionedElementOffsetBounds,
        };
        let theme = appearance.theme();
        let background = theme.surface_1();
        let text = theme.main_text_color(background).into_solid();
        let hover = theme.surface_2();
        let line = theme.surface_3();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let mut states = self.states.iter();
        for (index, group) in self.items.iter().enumerate() {
            if index > 0 {
                column.add_child(
                    Container::new(
                        ConstrainedBox::new(warpui::elements::Empty::new().finish())
                            .with_height(1.)
                            .finish(),
                    )
                    .with_background(line)
                    .with_vertical_margin(4.)
                    .finish(),
                );
            }
            for (item, label) in group {
                let Some(state) = states.next() else { break };
                let (item, label) = (item.clone(), label.clone());
                column.add_child(
                    Hoverable::new(state.clone(), move |state| {
                        let mut container = Container::new(
                            Text::new_inline(label.clone(), font, size)
                                .with_color(text)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .with_horizontal_padding(12.)
                        .with_vertical_padding(6.);
                        if state.is_hovered() {
                            container = container.with_background(hover);
                        }
                        container.finish()
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |ctx, _, _| {
                        ctx.dispatch_typed_action(ChannelAction::Topic(TopicAction::Choose(
                            item.clone(),
                        )))
                    })
                    .finish(),
                );
            }
        }
        let menu = Container::new(
            ConstrainedBox::new(column.finish())
                .with_width(MENU_WIDTH)
                .finish(),
        )
        .with_vertical_padding(4.)
        .with_background(background)
        .with_border(Border::all(1.).with_border_fill(line))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.)))
        .finish();
        let menu = Dismiss::new(menu)
            .on_dismiss(|ctx, _| {
                ctx.dispatch_typed_action(ChannelAction::Topic(TopicAction::CloseMenu))
            })
            .finish();
        let positioning = OffsetPositioning::offset_from_save_position_element(
            root_position,
            self.at,
            PositionedElementOffsetBounds::WindowByPosition,
            PositionedElementAnchor::TopLeft,
            if self.up {
                ChildAnchor::BottomLeft
            } else {
                ChildAnchor::TopLeft
            },
        );
        (menu, positioning)
    }
}

/// The first posts that get a divider: confirmed segments (not the provisional tail, §11.1),
/// the first one only when the rows reach the chat's start (else it starts where the loaded
/// history does). None when the chat has a single segment.
pub(super) fn divider_posts(sense: &ChatSense, reaches_start: bool) -> HashSet<PostId> {
    let confirmed: Vec<(usize, &Segment)> = sense
        .segments
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.provisional)
        .collect();
    if sense.segments.len() < 2 {
        return HashSet::new();
    }
    confirmed
        .into_iter()
        .filter(|&(k, _)| k > 0 || reaches_start)
        .map(|(_, s)| s.first_post.clone())
        .collect()
}

/// Divider rows above the first posts of `starts`; the post under one shows its header.
pub(super) fn add_dividers(rows: Vec<Row>, starts: &HashSet<PostId>) -> Vec<Row> {
    if starts.is_empty() {
        return rows;
    }
    let mut out = Vec::with_capacity(rows.len() + starts.len().min(rows.len()));
    for mut row in rows {
        if let Row::Post {
            post, consecutive, ..
        } = &mut row
            && starts.contains(&post.id)
        {
            *consecutive = false;
            out.push(Row::Topic(post.id.clone()));
        }
        out.push(row);
    }
    out
}

/// What a divider shows for the segment starting at `post`.
pub(super) fn divider_data(sense: &ChatSense, post: &PostId) -> Option<DividerData> {
    let k = sense.segment_of(post)?;
    let s = sense.segments.get(k).filter(|s| s.first_post == *post)?;
    Some(DividerData {
        post: post.clone(),
        title: s.title.clone(),
        topic: shorten(&topic_name(sense, s), MAX_NAME),
        colour: s.broad,
        specific: s.specific,
        labelled: sense.labels.is_some(),
        note: note(s, sense.labels.is_some()),
        low: s.third == 0 && !s.topic_by_user && sense.has_lanes(),
    })
}

/// A segment's topic as its chip names it: its label in a chat with a label set, else its
/// specific topic, else its broad one.
fn topic_name(sense: &ChatSense, s: &Segment) -> String {
    let first = if sense.labels.is_some() {
        [sense.broad.get(s.broad), sense.specific.get(s.specific)]
    } else {
        [sense.specific.get(s.specific), sense.broad.get(s.broad)]
    };
    first
        .into_iter()
        .flatten()
        .map(|t| t.name.clone())
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| "Topic".to_owned())
}

/// "split by you, renamed by you" (§5.1); "label set by you" in a chat with a label set.
pub(super) fn note(s: &Segment, labelled: bool) -> Option<String> {
    let has = |kind: CorrectionKind| s.corrections.iter().any(|c| c.kind() == kind);
    let label = match (
        labelled,
        s.corrections
            .iter()
            .any(|c| matches!(c, Correction::Label(_, choice) if choice.topic.is_some())),
    ) {
        (true, false) => "label set by you",
        _ => "topic set by you",
    };
    let parts: Vec<&str> = [
        (CorrectionKind::Start, "split by you"),
        (CorrectionKind::Join, "merged by you"),
        (CorrectionKind::Label, label),
        (CorrectionKind::Title, "renamed by you"),
    ]
    .into_iter()
    .filter(|(kind, _)| has(*kind))
    .map(|(_, text)| text)
    .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The divider menu's entries for segment `k` (§5.2); with `topics`, the topics to choose
/// from instead.
pub(super) fn menu_items(
    sense: &ChatSense,
    k: usize,
    topics: bool,
) -> Vec<Vec<(TopicItem, String)>> {
    let Some(s) = sense.segments.get(k) else {
        return Vec::new();
    };
    if topics {
        let mut list: Vec<(usize, &mm_sense::Topic)> = sense
            .specific
            .iter()
            .enumerate()
            .filter(|(t, topic)| {
                *t != s.specific
                    && !topic.segments.is_empty()
                    && !topic.name.is_empty()
                    && topic.parent == Some(s.broad)
            })
            .collect();
        list.sort_by_key(|(_, topic)| std::cmp::Reverse(topic.messages));
        let choices = list
            .into_iter()
            .take(MAX_TOPICS)
            .map(|(t, topic)| (TopicItem::Topic(t), shorten(&topic.name, MAX_NAME)))
            .collect();
        // Without other topics, only "New topic…" (no empty group above it).
        return [
            choices,
            vec![(TopicItem::NewTopic, "New topic…".to_owned())],
        ]
        .into_iter()
        .filter(|group: &Vec<_>| !group.is_empty())
        .collect();
    }
    let mut first = vec![(TopicItem::Rename, "Rename…".to_owned())];
    if sense.labels.is_some() {
        first.push((TopicItem::SetLabel, "Set label…".to_owned()));
    }
    first.push((TopicItem::SetTopic, "Set topic…".to_owned()));
    if k > 0 {
        first.push((TopicItem::Merge, "Merge with previous topic".to_owned()));
    }
    let mut groups = vec![first];
    if s.corrected() {
        let label = if s.corrections.len() == 1 {
            "Remove my correction"
        } else {
            "Remove my corrections"
        };
        groups.push(vec![(TopicItem::Remove, label.to_owned())]);
    }
    groups
}

/// "Set label…"'s entries for segment `k`: the chat's other labels and "New label…".
pub(super) fn label_items(sense: &ChatSense, k: usize) -> Vec<Vec<(TopicItem, String)>> {
    let (Some(s), Some(set)) = (sense.segments.get(k), &sense.labels) else {
        return Vec::new();
    };
    let choices = set
        .labels
        .iter()
        .enumerate()
        .filter(|&(l, _)| l != s.broad)
        .map(|(l, label)| (TopicItem::Label(l), shorten(&label.name, MAX_NAME)))
        .collect();
    [
        choices,
        vec![(TopicItem::NewLabel, "New label…".to_owned())],
    ]
    .into_iter()
    .filter(|group: &Vec<_>| !group.is_empty())
    .collect()
}

/// The corrections a drop of segment `k`'s divider above message `to` makes (§5.2 "Move
/// boundary"): the old start goes (a join, or removing the user's start) and the new one is
/// set. None when the divider stays, can't move (the first segment's), or would pass a
/// neighbouring divider.
pub(super) fn moved_boundary(sense: &ChatSense, k: usize, to: usize) -> Option<Vec<SenseChange>> {
    let s = sense.segments.get(k)?;
    let previous = sense.segments.get(k.checked_sub(1)?)?;
    let next = sense
        .segments
        .get(k + 1)
        .map_or(sense.posts.len(), |next| next.span.start);
    if to == s.span.start || to <= previous.span.start || to >= next {
        return None;
    }
    let old = s.first_post.clone();
    let remove_old = if s.split_by_user {
        SenseChange::Remove {
            post: old,
            kind: CorrectionKind::Start,
        }
    } else {
        SenseChange::Set(Correction::Join(old))
    };
    Some(vec![
        remove_old,
        SenseChange::Set(Correction::Start(sense.posts[to].clone())),
    ])
}

pub(super) fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The field that renames a segment or names a new topic, in place of a divider's title.
pub(super) fn name_editor(ctx: &mut ViewContext<ChannelView>) -> ViewHandle<EditorView> {
    let options = SingleLineEditorOptions {
        text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
        ..Default::default()
    };
    let editor = ctx.add_typed_action_view(|ctx| EditorView::single_line(options, ctx));
    ctx.subscribe_to_view(&editor, |me, _, event, ctx| me.on_name_event(event, ctx));
    editor
}

/// A divider row: a short rule in the lane's colour, the title (or the field naming it), the
/// topic chip, ✎ with what the user changed, "low confidence", a rule, and the menu button.
/// Right-click opens the menu too; dragging it moves the boundary.
pub(super) fn render_divider(
    shared: &Shared,
    style: &RowStyle,
    data: &DividerData,
    state: &RowState,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let dark = crate::map_wrap::is_dark(appearance);
    let colour = topic_color(data.colour, dark);
    let small = style.size - 3.;
    let DividerState { drag, button, chip } = shared.dividers.of(&data.post);
    let menu_open = state.topic_menu.as_ref() == Some(&data.post);
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            ConstrainedBox::new(Rect::new().with_background_color(colour).finish())
                .with_width(14.)
                .with_height(2.)
                .finish(),
        );
    let naming = state.naming.as_ref().filter(|n| n.post == data.post);
    match naming {
        Some(_) => row.add_child(
            Container::new(
                ConstrainedBox::new(ChildView::new(&state.name_editor).finish())
                    .with_width(320.)
                    .finish(),
            )
            .with_horizontal_padding(6.)
            .with_vertical_padding(2.)
            .with_border(Border::all(1.).with_border_color(colour))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .with_margin_left(8.)
            .finish(),
        ),
        None => row.add_child(
            Shrinkable::new(
                1.,
                Container::new(
                    Text::new_inline(data.title.clone(), style.font, style.size - 1.)
                        .with_color(style.text)
                        .with_style(Properties::default().weight(Weight::Bold))
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .with_horizontal_padding(8.)
                .finish(),
            )
            .finish(),
        ),
    }
    // The chip focuses its topic (again: clears the focus).
    let topic = data.topic.clone();
    let (font, text_color) = (style.font, style.text);
    let focus = if data.labelled {
        TopicFocus::Broad(data.colour)
    } else {
        TopicFocus::Specific(data.specific)
    };
    row.add_child(
        Hoverable::new(chip, move |mouse| {
            let fill = if mouse.is_hovered() { 0.35 } else { 0.2 };
            Container::new(
                Text::new_inline(topic.clone(), font, small)
                    .with_color(text_color)
                    .finish(),
            )
            .with_horizontal_padding(7.)
            .with_vertical_padding(1.)
            .with_background_color(fade(colour, fill))
            .with_border(Border::all(1.).with_border_color(colour))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.)))
            .with_margin_left(4.)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(ChannelAction::Topic(TopicAction::Focus(focus)))
        })
        .finish(),
    );
    if let Some(note) = &data.note {
        // ✎: the font may lack the glyph, so the edit icon.
        row.add_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(4.)
                    .with_child(icon(Icon::PaintBrush, style.muted, small))
                    .with_child(
                        Text::new_inline(note.clone(), style.font, small)
                            .with_color(style.muted)
                            .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(8.)
            .finish(),
        );
    }
    if data.low {
        let dashed = Border {
            dash: Some(warpui::scene::Dash {
                dash_length: 3.,
                gap_length: 2.,
                force_consistent_gap_length: true,
            }),
            ..Border::all(1.).with_border_color(fade(style.muted, 0.8))
        };
        row.add_child(
            Container::new(
                Text::new_inline("low confidence", style.font, small)
                    .with_color(style.muted)
                    .finish(),
            )
            .with_horizontal_padding(6.)
            .with_vertical_padding(1.)
            .with_border(dashed)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.)))
            .with_margin_left(8.)
            .finish(),
        );
    }
    // The rule fills the rest: `Expanded` must be the row's own child.
    row.add_child(
        Expanded::new(
            1.,
            Container::new(
                ConstrainedBox::new(Rect::new().with_background_color(style.border).finish())
                    .with_height(1.)
                    .finish(),
            )
            .with_horizontal_padding(8.)
            .finish(),
        )
        .finish(),
    );
    let post = data.post.clone();
    let posts = shared.posts;
    let muted = style.muted;
    let text = style.text;
    let size = style.size;
    let open_menu = move |ctx: &mut warpui::EventContext, position: Vector2F| {
        let root = ctx.element_position_by_id(posts.root_position());
        let origin = root.map(|rect| rect.origin()).unwrap_or_default();
        ctx.dispatch_typed_action(ChannelAction::Topic(TopicAction::OpenMenu {
            post: post.clone(),
            at: position - origin,
            up: root.is_some_and(|rect| position.y() > rect.center().y()),
        }));
    };
    let on_button = open_menu.clone();
    row.add_child(
        Hoverable::new(button, move |mouse| {
            let color = if mouse.is_hovered() || menu_open {
                text
            } else {
                muted
            };
            Container::new(icon(Icon::DotsHorizontal, color, size))
                .with_horizontal_padding(6.)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, position| on_button(ctx, position))
        .finish(),
    );
    let element = Container::new(row.finish())
        .with_horizontal_padding(SIDE_PADDING - 8.)
        .with_padding_top(10.)
        .with_padding_bottom(4.)
        .with_background_color(appearance.theme().background().into_solid())
        .finish();
    if naming.is_some() {
        return element;
    }
    let element = Hoverable::new(MouseStateHandle::default(), move |_| element)
        .on_right_click(move |ctx, _, position| open_menu(ctx, position))
        .finish();
    let post = data.post.clone();
    let timeline = shared.timeline_position();
    Draggable::new(drag, element)
        .with_drag_axis(DragAxis::VerticalOnly)
        .on_drop(move |ctx, _, rect, _| {
            let top = ctx
                .element_position_by_id(&timeline)
                .map_or(0., |rect| rect.origin_y());
            ctx.dispatch_typed_action(ChannelAction::Topic(TopicAction::Drop {
                post: post.clone(),
                y: rect.center().y() - top,
            }));
        })
        .finish()
}

/// A row outside the topic focus: drawn, then covered by the background at some alpha.
pub(super) struct Veil {
    child: Box<dyn Element>,
    color: ColorU,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Veil {
    pub(super) fn new(child: Box<dyn Element>, color: ColorU) -> Self {
        Self {
            child,
            color,
            size: None,
            origin: None,
        }
    }
}

impl Element for Veil {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.child.layout(constraint, ctx, app);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.child.paint(origin, ctx, app);
        let rect = RectF::new(origin, self.size.unwrap_or_default());
        // A layer of its own, above the row, clipped like it (a row half under the header
        // must not veil the header); it records no hits, so the row stays usable.
        ctx.scene
            .start_layer(ClipBounds::BoundedByActiveLayerAnd(rect));
        ctx.scene
            .draw_rect_without_hit_recording(rect)
            .with_background(self.color);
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
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }
}

/// Whether a row is outside the focus: a post or divider of a segment not in it.
pub(super) fn dimmed(row: Option<&RowData>, focus: Option<&(Arc<ChatSense>, TopicFocus)>) -> bool {
    let (Some(row), Some((sense, focus))) = (row, focus) else {
        return false;
    };
    let post = match row {
        RowData::Post(data) => &data.post.id,
        RowData::Divider(data) => &data.post,
        _ => return false,
    };
    sense
        .segment_of(post)
        .is_some_and(|k| !focus.contains(sense, k))
}

impl ChannelView {
    /// The open channel's topic focus, with its analysis.
    pub(super) fn focus_state(&self, ctx: &AppContext) -> Option<(Arc<ChatSense>, TopicFocus)> {
        let Some(ChatKey::Channel(channel)) = &self.key else {
            return None;
        };
        let focus = Session::as_ref(ctx).focus(channel)?;
        let sense = self.chat_sense(ctx)?;
        focus.exists(&sense).then_some((sense, focus))
    }

    fn set_focus(&mut self, focus: Option<TopicFocus>, ctx: &mut ViewContext<Self>) {
        let Some(ChatKey::Channel(channel)) = self.key.clone() else {
            return;
        };
        Session::handle(ctx).update(ctx, |session, ctx| session.set_focus(&channel, focus, ctx));
    }

    /// The first post on screen.
    /// The message being read: the post just shown (from History, MapWrap, a jump) while it
    /// is on screen, else the first post at or below the reading line, where shown posts land
    /// (`SHOW_POST_OFFSET` from the top; the posts above it are context, often the previous
    /// topic's end).
    pub(super) fn top_post(&self) -> Option<PostId> {
        let chat = self.chat()?;
        let rows = &self.shared.rows;
        let post = |row: &RowData| match row {
            RowData::Post(data) => Some(data.post.id.clone()),
            _ => None,
        };
        let last = chat.viewport.last.min(rows.len().checked_sub(1)?);
        let visible = rows.get(chat.viewport.first..=last)?;
        if let Some(shown) = &self.shown
            && visible.iter().filter_map(post).any(|id| id == *shown)
        {
            return Some(shown.clone());
        }
        let from = chat
            .list
            .row_at(super::SHOW_POST_OFFSET)
            .map_or(chat.viewport.first, |(index, _, _)| index);
        rows.get(from..=last)
            .and_then(|rows| rows.iter().find_map(post))
            .or_else(|| visible.iter().find_map(post))
    }

    /// Tells the Outline the message being read, when it changed (tab chats of channels).
    pub(super) fn report_top(&mut self, ctx: &mut ViewContext<Self>) {
        if self.mode != super::ChatMode::Tab || !matches!(self.key, Some(ChatKey::Channel(_))) {
            return;
        }
        let Some(top) = self.top_post() else {
            return;
        };
        // A post just shown that the list hasn't reached yet: wait for it (else what was read
        // before the jump is reported for a moment, and the History pane follows it).
        if self.shown_wait > 0 && self.shown.as_ref().is_some_and(|shown| *shown != top) {
            return;
        }
        if self.top_post.as_ref() != Some(&top) {
            self.top_post = Some(top.clone());
            ctx.emit(super::ChannelEvent::TopPost(top));
        }
    }

    /// Alt+PageUp/PageDown: the previous or next segment (of the focus, when there is one),
    /// from the one at the top of the screen.
    pub(super) fn step_segment(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        let Some(sense) = self.chat_sense(ctx) else {
            return;
        };
        let focus = self.focus_state(ctx).map(|(_, focus)| focus);
        let from = self.top_post().and_then(|post| sense.segment_of(&post));
        if let Some(k) = outline::step(&sense, focus, from, forward) {
            let post = sense.segments[k].first_post.clone();
            self.show_post(&post, ctx);
        }
    }

    /// MapWrap's menu for segment `k` (Sense §4.3), at a point of the chat's area.
    pub(super) fn open_map_menu(
        &mut self,
        k: usize,
        at: Vector2F,
        up: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(sense) = self.chat_sense(ctx) else {
            return;
        };
        let Some(s) = sense.segments.get(k) else {
            return;
        };
        let name = |focus: TopicFocus| shorten(&focus.name(&sense), MAX_NAME);
        let mut items = vec![vec![
            (
                TopicItem::FocusTopic(s.specific),
                format!("Focus: {}", name(TopicFocus::Specific(s.specific))),
            ),
            (
                TopicItem::FocusBroad(s.broad),
                format!("Focus: {}", name(TopicFocus::Broad(s.broad))),
            ),
        ]];
        if self.focus_state(ctx).is_some() {
            items[0].push((TopicItem::ClearFocus, "Clear the focus".to_owned()));
        }
        items.push(vec![(
            TopicItem::OpenInHistory,
            "Open in History".to_owned(),
        )]);
        self.menu = None;
        self.topic_menu = Some(TopicMenu::new(s.first_post.clone(), at, up, items));
        ctx.notify();
    }

    /// The open channel's analysis.
    pub(super) fn chat_sense(&self, ctx: &AppContext) -> Option<Arc<ChatSense>> {
        let Some(ChatKey::Channel(channel)) = &self.key else {
            return None;
        };
        Session::as_ref(ctx)
            .sense()?
            .read()
            .ok()?
            .get(channel)
            .cloned()
    }

    /// The open channel's rows with their dividers, when it shows them: dividers on, an
    /// analysis, and no filter.
    pub(super) fn with_dividers(
        &self,
        rows: Vec<Row>,
        ctx: &AppContext,
    ) -> (Vec<Row>, Option<Arc<ChatSense>>) {
        let sense = self.chat_sense(ctx);
        let show =
            *SenseSettings::as_ref(ctx).show_dividers.value() && self.active_filter().is_none();
        match &sense {
            Some(sense) if show => {
                let reaches_start = matches!(rows.first(), Some(Row::Start));
                let starts = divider_posts(sense, reaches_start);
                (add_dividers(rows, &starts), Some(sense.clone()))
            }
            _ => (rows, sense),
        }
    }

    fn correct(&self, changes: Vec<SenseChange>, ctx: &mut ViewContext<Self>) {
        let Some(ChatKey::Channel(channel)) = &self.key else {
            return;
        };
        for change in changes {
            Session::as_ref(ctx).send(Command::SenseCorrect {
                channel: channel.clone(),
                change,
            });
        }
    }

    /// The post menu's topic entry for `post` (§5.2): "Merge with previous topic" on a
    /// segment's first post (but the first segment's), "Start topic here" on another root
    /// post of the analysis.
    pub(super) fn post_topic_item(
        &self,
        store: &Store,
        post: &PostId,
        ctx: &AppContext,
    ) -> Option<PostMenuItem> {
        let sense = self.chat_sense(ctx)?;
        let k = sense.segment_of(post)?;
        if sense.segments[k].first_post == *post {
            return (k > 0).then_some(PostMenuItem::MergeTopic);
        }
        store
            .posts
            .get(post)
            .is_some_and(|known| known.is_root())
            .then_some(PostMenuItem::StartTopic)
    }

    pub(super) fn on_post_topic(
        &mut self,
        item: PostMenuItem,
        post: PostId,
        ctx: &mut ViewContext<Self>,
    ) {
        let change = match item {
            PostMenuItem::StartTopic => Correction::Start(post),
            PostMenuItem::MergeTopic => Correction::Join(post),
            _ => return,
        };
        self.correct(vec![SenseChange::Set(change)], ctx);
    }

    pub(super) fn on_topic_action(&mut self, action: &TopicAction, ctx: &mut ViewContext<Self>) {
        match action {
            TopicAction::OpenMenu { post, at, up } => {
                let Some(sense) = self.chat_sense(ctx) else {
                    return;
                };
                let Some(k) = sense.segment_of(post) else {
                    return;
                };
                self.menu = None;
                self.topic_menu = Some(TopicMenu::new(
                    post.clone(),
                    *at,
                    *up,
                    menu_items(&sense, k, false),
                ));
                ctx.notify();
            }
            TopicAction::CloseMenu => {
                self.topic_menu = None;
                ctx.notify();
            }
            TopicAction::Choose(item) => {
                let Some(menu) = self.topic_menu.take() else {
                    return;
                };
                ctx.notify();
                self.on_topic_item(item, menu, ctx);
            }
            TopicAction::Drop { post, y } => self.drop_divider(post, *y, ctx),
            TopicAction::Focus(focus) => {
                let current = self.focus_state(ctx).map(|(_, focus)| focus);
                let focus = (current != Some(*focus)).then_some(*focus);
                self.set_focus(focus, ctx);
            }
        }
    }

    fn on_topic_item(&mut self, item: &TopicItem, menu: TopicMenu, ctx: &mut ViewContext<Self>) {
        match item {
            TopicItem::FocusTopic(t) => return self.set_focus(Some(TopicFocus::Specific(*t)), ctx),
            TopicItem::FocusBroad(b) => return self.set_focus(Some(TopicFocus::Broad(*b)), ctx),
            TopicItem::ClearFocus => return self.set_focus(None, ctx),
            TopicItem::OpenInHistory => {
                return ctx.emit(super::ChannelEvent::OpenHistory(menu.post));
            }
            _ => {}
        }
        let Some(sense) = self.chat_sense(ctx) else {
            return;
        };
        let Some(k) = sense
            .segment_of(&menu.post)
            .filter(|&k| sense.segments[k].first_post == menu.post)
        else {
            return;
        };
        let segment = &sense.segments[k];
        // A new title or topic replaces the user's earlier ones anywhere in the segment.
        let replacing = |kind: CorrectionKind| -> Vec<SenseChange> {
            segment
                .corrections
                .iter()
                .filter(|c| c.kind() == kind && *c.post() != segment.first_post)
                .map(|c| SenseChange::Remove {
                    post: c.post().clone(),
                    kind,
                })
                .collect()
        };
        match item {
            TopicItem::Rename => self.start_naming(
                Naming {
                    post: menu.post,
                    topic: false,
                    label: false,
                },
                &segment.title,
                ctx,
            ),
            TopicItem::NewTopic => self.start_naming(
                Naming {
                    post: menu.post,
                    topic: true,
                    label: false,
                },
                "",
                ctx,
            ),
            TopicItem::NewLabel => self.start_naming(
                Naming {
                    post: menu.post,
                    topic: false,
                    label: true,
                },
                "",
                ctx,
            ),
            TopicItem::SetLabel => {
                self.topic_menu = Some(TopicMenu::new(
                    menu.post,
                    menu.at,
                    menu.up,
                    label_items(&sense, k),
                ));
            }
            TopicItem::Label(l) => {
                let Some(label) = sense.labels.as_ref().and_then(|set| set.labels.get(*l)) else {
                    return;
                };
                // The label replaces the user's topic too: the segment goes into the label.
                let mut changes = replacing(CorrectionKind::Label);
                changes.push(SenseChange::Set(Correction::Label(
                    segment.first_post.clone(),
                    LabelChoice {
                        label: label.name.clone(),
                        topic: None,
                    },
                )));
                self.correct(changes, ctx);
            }
            TopicItem::SetTopic => {
                self.topic_menu = Some(TopicMenu::new(
                    menu.post,
                    menu.at,
                    menu.up,
                    menu_items(&sense, k, true),
                ));
            }
            TopicItem::Topic(t) => {
                let Some(topic) = sense.specific.get(*t) else {
                    return;
                };
                let label = topic
                    .parent
                    .and_then(|b| sense.broad.get(b))
                    .map(|b| b.name.clone())
                    .unwrap_or_default();
                let mut changes = replacing(CorrectionKind::Label);
                changes.push(SenseChange::Set(Correction::Label(
                    segment.first_post.clone(),
                    LabelChoice {
                        label,
                        topic: Some(topic.name.clone()),
                    },
                )));
                self.correct(changes, ctx);
            }
            TopicItem::Merge => self.correct(
                vec![SenseChange::Set(Correction::Join(
                    segment.first_post.clone(),
                ))],
                ctx,
            ),
            TopicItem::FocusTopic(_)
            | TopicItem::FocusBroad(_)
            | TopicItem::ClearFocus
            | TopicItem::OpenInHistory => {}
            TopicItem::Remove => {
                let changes = segment
                    .corrections
                    .iter()
                    .map(|c| SenseChange::Remove {
                        post: c.post().clone(),
                        kind: c.kind(),
                    })
                    .collect();
                self.correct(changes, ctx);
            }
        }
    }

    fn start_naming(&mut self, naming: Naming, text: &str, ctx: &mut ViewContext<Self>) {
        let placeholder = if naming.label {
            "New label name"
        } else if naming.topic {
            "New topic name"
        } else {
            "Title"
        };
        let text = text.to_owned();
        self.name_editor.update(ctx, |editor, ctx| {
            editor.system_reset_buffer_text(&text, ctx);
            editor.set_placeholder_text(placeholder, ctx);
            editor.select_all(ctx);
        });
        self.naming = Some(naming);
        ctx.focus(&self.name_editor);
        ctx.notify();
    }

    fn stop_naming(&mut self, ctx: &mut ViewContext<Self>) {
        if self.naming.take().is_some() {
            ctx.focus(&self.composer);
            ctx.notify();
        }
    }

    pub(super) fn on_name_event(&mut self, event: &EditorEvent, ctx: &mut ViewContext<Self>) {
        match event {
            EditorEvent::Enter => {
                let text = self
                    .name_editor
                    .as_ref(ctx)
                    .buffer_text(ctx)
                    .trim()
                    .to_owned();
                if let Some(naming) = self.naming.clone() {
                    self.save_name(&naming, text, ctx);
                }
                self.stop_naming(ctx);
            }
            EditorEvent::Escape => self.stop_naming(ctx),
            _ => {}
        }
    }

    fn save_name(&mut self, naming: &Naming, text: String, ctx: &mut ViewContext<Self>) {
        let Some(sense) = self.chat_sense(ctx) else {
            return;
        };
        let Some(segment) = sense
            .segment_of(&naming.post)
            .map(|k| &sense.segments[k])
            .filter(|s| s.first_post == naming.post)
        else {
            return;
        };
        // A new label: added to the chat's set, and the segment goes into it.
        if naming.label {
            let (Some(set), Some(ChatKey::Channel(channel))) = (&sense.labels, &self.key) else {
                return;
            };
            if text.is_empty() {
                return;
            }
            Session::as_ref(ctx).send(Command::SenseLabels {
                channel: channel.clone(),
                labels: Some(set.with_label(&text)),
            });
            let mut changes: Vec<SenseChange> = segment
                .corrections
                .iter()
                .filter(|c| c.kind() == CorrectionKind::Label && *c.post() != segment.first_post)
                .map(|c| SenseChange::Remove {
                    post: c.post().clone(),
                    kind: CorrectionKind::Label,
                })
                .collect();
            changes.push(SenseChange::Set(Correction::Label(
                segment.first_post.clone(),
                LabelChoice {
                    label: text,
                    topic: None,
                },
            )));
            return self.correct(changes, ctx);
        }
        let kind = if naming.topic {
            CorrectionKind::Label
        } else {
            CorrectionKind::Title
        };
        // The user's earlier ones go; an empty title gives back the generated one.
        let mut changes: Vec<SenseChange> = segment
            .corrections
            .iter()
            .filter(|c| c.kind() == kind && (text.is_empty() || *c.post() != segment.first_post))
            .map(|c| SenseChange::Remove {
                post: c.post().clone(),
                kind,
            })
            .collect();
        if naming.topic && text.is_empty() {
            return;
        }
        if !text.is_empty() && !(kind == CorrectionKind::Title && text == segment.title) {
            changes.push(SenseChange::Set(if naming.topic {
                Correction::Label(
                    segment.first_post.clone(),
                    LabelChoice {
                        label: sense
                            .broad
                            .get(segment.broad)
                            .map(|b| b.name.clone())
                            .unwrap_or_default(),
                        topic: Some(text),
                    },
                )
            } else {
                Correction::Title(segment.first_post.clone(), text)
            }));
        }
        self.correct(changes, ctx);
    }

    /// A divider dropped `y` pixels below the timeline's top: the boundary moves to the
    /// nearest gap between rows there, above the next root post.
    fn drop_divider(&mut self, post: &PostId, y: f32, ctx: &mut ViewContext<Self>) {
        let Some(sense) = self.chat_sense(ctx) else {
            return;
        };
        let Some(chat) = self.chat() else { return };
        let Some((index, top, height)) = chat.list.row_at(y) else {
            return;
        };
        let boundary = if y < top + height / 2. {
            index
        } else {
            index + 1
        };
        let Some(target) = self.shared.rows.get(boundary..).and_then(|rows| {
            rows.iter().find_map(|row| match row {
                RowData::Post(data) if data.post.is_root() => Some(data.post.id.clone()),
                _ => None,
            })
        }) else {
            return;
        };
        let Some(k) = sense
            .segment_of(post)
            .filter(|&k| sense.segments[k].first_post == *post)
        else {
            return;
        };
        let Some(to) = sense.posts.iter().position(|p| *p == target) else {
            return;
        };
        match moved_boundary(&sense, k, to) {
            Some(changes) => self.correct(changes, ctx),
            None => log::debug!("divider of {post} not moved (to message {to})"),
        }
    }
}

#[cfg(test)]
#[path = "channel_topics_tests.rs"]
mod tests;
