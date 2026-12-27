// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code, after `impl SelectableElement for Flex` in `flex/mod.rs`.

//! [`SelectableElement`] for an element with several children, by asking each of them, as
//! `Flex` does for its own (ReportedIssues.md CHAT-002): a `Wrap`'s runs of words and a
//! table's cells take part in a [`super::SelectableArea`]'s selection with these.

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::Vector2F;

use super::{Element, SelectableElement, Selection, SelectionFragment, SmartSelectFn};
use crate::text::word_boundaries::WordBoundariesPolicy;
use crate::text::{IsRect, SelectionDirection, SelectionType};

/// The children that can be selected in.
fn selectable<'a>(
    children: impl Iterator<Item = &'a dyn Element>,
) -> impl Iterator<Item = &'a dyn SelectableElement> {
    children.filter_map(|child| child.as_selectable_element())
}

/// The children's selected fragments, with `separator` between two children's.
pub fn get_selection<'a>(
    children: impl Iterator<Item = &'a dyn Element>,
    selection_start: Vector2F,
    selection_end: Vector2F,
    is_rect: IsRect,
    separator: &str,
) -> Option<Vec<SelectionFragment>> {
    let mut fragments: Vec<SelectionFragment> = Vec::new();
    for child in selectable(children) {
        let Some(child_fragments) = child.get_selection(selection_start, selection_end, is_rect)
        else {
            continue;
        };
        if let Some(last) = fragments.last()
            && !separator.is_empty()
        {
            fragments.push(SelectionFragment {
                text: separator.to_owned(),
                origin: last.origin,
            });
        }
        fragments.extend(child_fragments);
    }
    (!fragments.is_empty()).then_some(fragments)
}

/// The first child's expansion backward, the last child's forward.
pub fn expand_selection<'a>(
    children: impl Iterator<Item = &'a dyn Element>,
    point: Vector2F,
    direction: SelectionDirection,
    unit: SelectionType,
    word_boundaries_policy: &WordBoundariesPolicy,
) -> Option<Vector2F> {
    let mut expansions = selectable(children)
        .filter_map(|child| child.expand_selection(point, direction, unit, word_boundaries_policy));
    match direction {
        SelectionDirection::Backward => expansions.next(),
        SelectionDirection::Forward => expansions.last(),
    }
}

/// The first child's answer that has one.
pub fn is_point_semantically_before<'a>(
    children: impl Iterator<Item = &'a dyn Element>,
    absolute_point: Vector2F,
    absolute_point_other: Vector2F,
) -> Option<bool> {
    selectable(children)
        .find_map(|child| child.is_point_semantically_before(absolute_point, absolute_point_other))
}

/// The first child's smart selection that has one.
pub fn smart_select<'a>(
    children: impl Iterator<Item = &'a dyn Element>,
    absolute_point: Vector2F,
    smart_select_fn: SmartSelectFn,
) -> Option<(Vector2F, Vector2F)> {
    selectable(children).find_map(|child| child.smart_select(absolute_point, smart_select_fn))
}

/// All the children's clickable bounds.
pub fn calculate_clickable_bounds<'a>(
    children: impl Iterator<Item = &'a dyn Element>,
    current_selection: Option<Selection>,
) -> Vec<RectF> {
    selectable(children)
        .flat_map(|child| child.calculate_clickable_bounds(current_selection))
        .collect()
}
