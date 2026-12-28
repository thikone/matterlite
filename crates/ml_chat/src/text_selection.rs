// SPDX-License-Identifier: AGPL-3.0-only

//! A message's text in a selection (ReportedIssues.md CHAT-002).
//!
//! A message is drawn inside a `SelectableArea`, which paints a drag's selection in its texts
//! and hands their selected fragments on as one string. What is copied comes from the message's
//! document, not from that string: each text and image of the message is wrapped here
//! ([`SelectableText`], [`SelectableImage`]) and answers with a record naming its leaf of the
//! document and the characters selected in it, as shown (`mm_render::Selected`), in place of
//! the characters themselves. [`decode`] reads the records back from the area's string;
//! `MessageDoc::slice` cuts the document down to them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use mm_model::PostId;
use mm_render::Selected;
use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::Vector2F;
use warpui::elements::{
    AfterLayoutContext, AppContext, Element, EventContext, Fill, LayoutContext, PaintContext,
    Point, SELECTED_HIGHLIGHT_COLOR, SelectableElement, Selection, SelectionFragment,
    SelectionHandle, SizeConstraint, SmartSelectFn, Text,
};
use warpui::event::DispatchedEvent;
use warpui::text::word_boundaries::WordBoundariesPolicy;
use warpui::text::{IsRect, SelectionDirection, SelectionType};

/// What is selected of a message's text (ReportedIssues.md CHAT-002).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Picked {
    /// All of it (the menu's Select all).
    Whole,
    /// Characters of its document's leaves (a drag).
    Part(Vec<Selected>),
}

/// The text selections of a chat's messages (ReportedIssues.md CHAT-002): the state of each
/// drawn message's `SelectableArea`, and the one message with selected text. A drag selects in
/// one message, and a new selection takes the place of another message's.
#[derive(Default)]
pub(crate) struct TextSelections {
    areas: RefCell<HashMap<PostId, SelectionHandle>>,
    selected: RefCell<Option<(PostId, Picked)>>,
}

impl TextSelections {
    /// The state of a message's area.
    pub(crate) fn area(&self, post: &PostId) -> SelectionHandle {
        self.areas
            .borrow_mut()
            .entry(post.clone())
            .or_default()
            .clone()
    }

    /// Whether `post` is the message with selected text.
    pub(crate) fn is_selected(&self, post: &PostId) -> bool {
        self.selected
            .borrow()
            .as_ref()
            .is_some_and(|(selected, _)| selected == post)
    }

    /// What is selected of `post`, if it is the message with selected text.
    pub(crate) fn picked(&self, post: &PostId) -> Option<Picked> {
        self.selected
            .borrow()
            .as_ref()
            .filter(|(selected, _)| selected == post)
            .map(|(_, picked)| picked.clone())
    }

    /// The message with selected text.
    pub(crate) fn post(&self) -> Option<PostId> {
        self.selected
            .borrow()
            .as_ref()
            .map(|(post, _)| post.clone())
    }

    /// `post` has `picked` selected; the other messages' selections go, also in the areas
    /// scrolled out of view, which don't see the click that would clear them.
    pub(crate) fn select(&self, post: &PostId, picked: Picked) {
        for (other, area) in self.areas.borrow().iter() {
            if other != post {
                area.clear();
            }
        }
        if picked == Picked::Whole {
            self.area(post).select_all();
        }
        *self.selected.borrow_mut() = Some((post.clone(), picked));
    }

    /// A press in `post`'s text starts a selection there: the other messages' selections go at
    /// once, not only when the drag has selected something (the areas don't all hear the press:
    /// the pressed one takes it).
    pub(crate) fn begin(&self, post: &PostId) {
        for (other, area) in self.areas.borrow().iter() {
            if other != post {
                area.clear();
            }
        }
        let mut selected = self.selected.borrow_mut();
        if selected.as_ref().is_some_and(|(other, _)| other != post) {
            *selected = None;
        }
    }

    /// `post`'s own area has nothing selected any more (a press cleared it).
    pub(crate) fn deselect(&self, post: &PostId) {
        let mut selected = self.selected.borrow_mut();
        if selected.as_ref().is_some_and(|(other, _)| other == post) {
            *selected = None;
        }
    }

    /// No message has selected text.
    pub(crate) fn clear(&self) {
        for area in self.areas.borrow().values() {
            area.clear();
        }
        *self.selected.borrow_mut() = None;
    }

    /// The areas of messages no longer shown go, and the selection in one of them.
    pub(crate) fn retain(&self, shown: impl Fn(&PostId) -> bool) {
        self.areas.borrow_mut().retain(|post, _| shown(post));
        let mut selected = self.selected.borrow_mut();
        if selected.as_ref().is_some_and(|(post, _)| !shown(post)) {
            *selected = None;
        }
    }
}

/// A record starts and ends with these, which no text has.
const START: char = '\u{1}';
const END: char = '\u{2}';

/// The record of `chars` selected in `leaf`.
fn encode(leaf: usize, chars: &Range<usize>) -> String {
    format!("{START}{leaf},{},{}{END}", chars.start, chars.end)
}

/// The records in a `SelectableArea`'s selection string, whatever is between them.
pub fn decode(selection: &str) -> Vec<Selected> {
    selection
        .split(START)
        .filter_map(|rest| {
            let mut numbers = rest.split(END).next()?.split(',');
            let mut number = || numbers.next()?.parse::<usize>().ok();
            let (leaf, start, end) = (number()?, number()?, number()?);
            Some(Selected {
                leaf,
                chars: start..end,
            })
        })
        .collect()
}

/// Where a text or an image is in its message's document: its leaf, and the first character of
/// the leaf's text as shown that it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub leaf: usize,
    pub offset: usize,
}

/// A text of a message: selected as a `Text` is, and answering with its record.
pub struct SelectableText {
    text: Text,
    place: Place,
}

impl SelectableText {
    pub fn new(text: Text, place: Place) -> Self {
        Self { text, place }
    }

    pub fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }
}

impl Element for SelectableText {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.text.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.text.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.text.paint(origin, ctx, app);
    }

    fn size(&self) -> Option<Vector2F> {
        self.text.size()
    }

    fn origin(&self) -> Option<Point> {
        self.text.origin()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.text.dispatch_event(event, ctx, app)
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        Some(self)
    }
}

impl SelectableElement for SelectableText {
    fn get_selection(
        &self,
        selection_start: Vector2F,
        selection_end: Vector2F,
        _is_rect: IsRect,
    ) -> Option<Vec<SelectionFragment>> {
        let chars = self.text.selected_chars(selection_start, selection_end)?;
        let chars = self.place.offset + chars.start..self.place.offset + chars.end;
        Some(vec![SelectionFragment {
            text: encode(self.place.leaf, &chars),
            origin: self.text.origin()?,
        }])
    }

    fn expand_selection(
        &self,
        absolute_point: Vector2F,
        direction: SelectionDirection,
        unit: SelectionType,
        word_boundaries_policy: &WordBoundariesPolicy,
    ) -> Option<Vector2F> {
        self.text
            .expand_selection(absolute_point, direction, unit, word_boundaries_policy)
    }

    fn is_point_semantically_before(
        &self,
        absolute_point: Vector2F,
        absolute_point_other: Vector2F,
    ) -> Option<bool> {
        self.text
            .is_point_semantically_before(absolute_point, absolute_point_other)
    }

    fn smart_select(
        &self,
        absolute_point: Vector2F,
        smart_select_fn: SmartSelectFn,
    ) -> Option<(Vector2F, Vector2F)> {
        self.text.smart_select(absolute_point, smart_select_fn)
    }

    fn calculate_clickable_bounds(&self, current_selection: Option<Selection>) -> Vec<RectF> {
        self.text.calculate_clickable_bounds(current_selection)
    }
}

/// An image of a message's text (an emoji, a formula): selected whole, when the selection runs
/// from before its middle to after it, and answering with the record of its `length`
/// characters as shown.
pub struct SelectableImage {
    child: Box<dyn Element>,
    place: Place,
    length: usize,
}

impl SelectableImage {
    pub fn new(child: Box<dyn Element>, place: Place, length: usize) -> Self {
        Self {
            child,
            place,
            length,
        }
    }

    pub fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }

    /// Whether a selection from `start` to `end` covers the image.
    fn is_selected(&self, start: Vector2F, end: Vector2F) -> bool {
        self.bounds()
            .is_some_and(|bounds| covers(bounds, start, end))
    }
}

/// Whether a selection from `start` to `end`, in reading order, covers the middle of `bounds`:
/// it starts on a line above, or on its line no further right than its middle, and ends on a
/// line below, or on its line no further left.
pub fn covers(bounds: RectF, start: Vector2F, end: Vector2F) -> bool {
    let middle = bounds.center().x();
    let starts_before =
        start.y() < bounds.min_y() || (start.y() <= bounds.max_y() && start.x() <= middle);
    let ends_after = end.y() > bounds.max_y() || (end.y() >= bounds.min_y() && end.x() >= middle);
    starts_before && ends_after
}

impl Element for SelectableImage {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);
        if let Some(selection) = ctx.current_selection
            && let Some(size) = self.child.size()
            && covers(RectF::new(origin, size), selection.start, selection.end)
        {
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(origin, size))
                .with_background(Fill::Solid(*SELECTED_HIGHLIGHT_COLOR));
        }
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        Some(self)
    }
}

impl SelectableElement for SelectableImage {
    fn get_selection(
        &self,
        selection_start: Vector2F,
        selection_end: Vector2F,
        _is_rect: IsRect,
    ) -> Option<Vec<SelectionFragment>> {
        if !self.is_selected(selection_start, selection_end) {
            return None;
        }
        let chars = self.place.offset..self.place.offset + self.length;
        Some(vec![SelectionFragment {
            text: encode(self.place.leaf, &chars),
            origin: self.origin()?,
        }])
    }

    fn expand_selection(
        &self,
        _absolute_point: Vector2F,
        _direction: SelectionDirection,
        _unit: SelectionType,
        _word_boundaries_policy: &WordBoundariesPolicy,
    ) -> Option<Vector2F> {
        None
    }

    /// As a `Text` tells it for a point in it and one outside: by the lines, then left to right.
    fn is_point_semantically_before(&self, point: Vector2F, other: Vector2F) -> Option<bool> {
        let bounds = self.bounds()?;
        let before = |outside: Vector2F| {
            if outside.y() < bounds.min_y() {
                true
            } else if outside.y() > bounds.max_y() {
                false
            } else {
                outside.x() < bounds.min_x()
            }
        };
        match (bounds.contains_point(point), bounds.contains_point(other)) {
            (false, false) => None,
            (false, true) => Some(before(point)),
            (true, false) => Some(!before(other)),
            (true, true) => Some(point.x() < other.x()),
        }
    }

    fn smart_select(
        &self,
        _absolute_point: Vector2F,
        _smart_select_fn: SmartSelectFn,
    ) -> Option<(Vector2F, Vector2F)> {
        None
    }

    fn calculate_clickable_bounds(&self, _current_selection: Option<Selection>) -> Vec<RectF> {
        Vec::new()
    }
}

#[cfg(test)]
#[path = "text_selection_tests.rs"]
mod tests;
