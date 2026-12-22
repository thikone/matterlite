// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::Vector2F;
use warpui::elements::Empty;
use warpui::{AppContext, Element, ViewContext};

use super::*;

struct Blank;

impl crate::ToolPane for Blank {
    fn render(&self) -> Box<dyn Element> {
        Empty::new().finish()
    }
    fn focus(&self, _: &mut ViewContext<crate::ToolPanel>) {}
    fn focus_from(&self, _: &mut ViewContext<crate::Workspace>) {}
    fn has_focus(&self, _: &AppContext) -> bool {
        false
    }
}

fn panes(layout: PaneNode<usize>, focused: usize) -> Panes {
    let views = (0..layout.len())
        .map(|_| Box::new(Blank) as Box<dyn crate::ToolPane>)
        .collect();
    Panes::new(layout, views, focused)
}

/// 0 | (1 over 2), 1200 x 800: 0 is 600 wide, 1 and 2 are 400 high.
fn row_with_column() -> (Panes, HashMap<String, RectF>) {
    let mut layout = PaneNode::Leaf(0);
    layout.split(&0, 1, Direction::Right);
    layout.split(&1, 2, Direction::Down);
    let rect = |x, y, w, h| RectF::new(Vector2F::new(x, y), Vector2F::new(w, h));
    let positions = HashMap::from([
        (leaf_position(0), rect(0., 0., 600., 800.)),
        (leaf_position(1), rect(600., 0., 600., 400.)),
        (leaf_position(2), rect(600., 400., 600., 400.)),
        (child_position(0, 0), rect(0., 0., 600., 800.)),
        (child_position(0, 1), rect(600., 0., 600., 800.)),
        (child_position(1, 0), rect(600., 0., 600., 400.)),
        (child_position(1, 1), rect(600., 400., 600., 400.)),
    ]);
    (panes(layout, 2), positions)
}

#[test]
fn the_focus_moves_to_the_overlapping_neighbour() {
    let (mut panes, positions) = row_with_column();
    let position = |id: &str| positions.get(id).copied();
    assert_eq!(panes.neighbour(Direction::Left, &position), Some(0));
    assert_eq!(panes.neighbour(Direction::Up, &position), Some(1));
    assert_eq!(panes.neighbour(Direction::Right, &position), None);
    panes.set_focused(0);
    // 1 and 2 both touch 0's right side; 1 is first.
    assert_eq!(panes.neighbour(Direction::Right, &position), Some(1));
}

#[test]
fn a_pane_splits_only_with_room_for_both_halves() {
    let (panes, positions) = row_with_column();
    let position = |id: &str| positions.get(id).copied();
    // 600 wide, 400 high: two 300-px columns fit, two 200-px rows just fit.
    assert!(panes.can_split(Direction::Right, &position));
    assert!(panes.can_split(Direction::Down, &position));
    let small = |id: &str| {
        positions
            .get(id)
            .map(|rect| RectF::new(rect.origin(), Vector2F::new(350., 300.)))
    };
    assert!(!panes.can_split(Direction::Right, &small));
    assert!(!panes.can_split(Direction::Down, &small));
    // Not drawn yet: allowed.
    assert!(panes.can_split(Direction::Right, &|_| None));
}

#[test]
fn dragging_a_divider_resizes_the_panes_beside_it() {
    let (mut panes, positions) = row_with_column();
    let position = |id: &str| positions.get(id).copied();
    let divider = DividerId {
        branch: 0,
        index: 0,
    };
    panes.start_drag(divider, Axis::Row, Vector2F::new(600., 100.));
    assert!(panes.drag_to(Vector2F::new(750., 100.), &position));
    assert_eq!(panes.flexes()[..2], [1.25, 0.75]);
    // The right side would be under the minimum.
    assert!(!panes.drag_to(Vector2F::new(1250., 100.), &position));
    assert!(panes.end_drag());
    assert!(!panes.end_drag());
    assert!(panes.reset(divider));
    assert_eq!(panes.flexes()[..2], [1., 1.]);
}

#[test]
fn maximizing_needs_a_split_and_survives_the_same_panes() {
    let mut single = Panes::single(Box::new(Blank));
    assert!(!single.toggle_maximized());
    let (mut panes, _) = row_with_column();
    assert!(panes.toggle_maximized());
    assert!(panes.is_maximized());
    let (mut again, _) = row_with_column();
    again.keep_state_of(&panes);
    assert!(again.is_maximized());
    let mut other = self::panes(PaneNode::Leaf(0), 0);
    other.keep_state_of(&panes);
    assert!(!other.is_maximized());
    // A click on a pane focuses it; the same one again changes nothing.
    assert!(panes.set_focused(0));
    assert!(!panes.set_focused(0));
    assert!(!panes.set_focused(7));
}
