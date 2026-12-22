// SPDX-License-Identifier: AGPL-3.0-only
//
// Derived from warp-terminal app/src/pane_group/tree.rs and app/src/pane_group/mod.rs (commit
// 5bb7bcc6a, AGPL-3.0): the dividers drawn after the panes and anchored to placeholders (so
// they take clicks over the panes' content), the minimalist divider's wider grip, the drag
// that moves a divider and the double click that evens a branch out, the overlay dimming the
// panes without the focus, and the focus moving to the pane beside that overlaps the focused
// one. The panes are the owner's views instead of Warp's pane types.

//! The active tab's panes as the workspace draws them (M9 step 9).

use std::collections::HashMap;

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::Vector2F;
use warp_core::ui::appearance::Appearance;
use warpui::Element;
use warpui::elements::{
    ChildAnchor, Clipped, ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult,
    Empty, EventHandler, Flex, Hoverable, MainAxisSize, MouseStateHandle, OffsetPositioning,
    ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds, Rect, SavePosition,
    Shrinkable, Stack,
};
use warpui::platform::Cursor;

use crate::pane_tree::{Axis, Direction, DividerId, PaneNode};
use crate::workspace::WorkspaceAction;

/// No pane gets smaller than this by a drag, and a pane splits only if both halves would be
/// at least this big.
pub const MIN_PANE_SIZE: f32 = 200.;
/// The line between panes, and the grip on each side of it (Warp's minimalist divider).
const DIVIDER_THICKNESS: f32 = 1.;
const DIVIDER_GRIP: f32 = 4.;

/// A divider being dragged: its axis and where the pointer was last.
#[derive(Clone, Copy, Debug)]
struct Dragging {
    divider: DividerId,
    axis: Axis,
    last: Vector2F,
}

/// The views of the active tab's panes, how they are laid out, and which has the focus.
#[derive(Default)]
pub struct Panes {
    layout: Option<PaneNode<usize>>,
    views: Vec<Box<dyn crate::ToolPane>>,
    focused: usize,
    /// The focused pane fills the tab for now (the others stay as they are).
    maximized: bool,
    dividers: HashMap<DividerId, MouseStateHandle>,
    dragging: Option<Dragging>,
}

fn leaf_position(index: usize) -> String {
    format!("ml_pane_{index}")
}

fn child_position(branch: usize, child: usize) -> String {
    format!("ml_pane_node_{branch}_{child}")
}

fn divider_position(divider: DividerId) -> String {
    format!("ml_pane_divider_{}_{}", divider.branch, divider.index)
}

impl Panes {
    /// One view filling the tab.
    pub fn single(view: Box<dyn crate::ToolPane>) -> Self {
        Self::new(PaneNode::Leaf(0), vec![view], 0)
    }

    /// The views in the layout's leaf order; `layout` holds their indices.
    pub fn new(
        layout: PaneNode<usize>,
        views: Vec<Box<dyn crate::ToolPane>>,
        focused: usize,
    ) -> Self {
        let mut dividers = HashMap::new();
        for (branch, node) in layout.branches().into_iter().enumerate() {
            for index in 0..node.nodes.len().saturating_sub(1) {
                dividers.insert(DividerId { branch, index }, MouseStateHandle::default());
            }
        }
        Self {
            focused: focused.min(views.len().saturating_sub(1)),
            layout: Some(layout),
            views,
            maximized: false,
            dividers,
            dragging: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
    }

    pub fn is_split(&self) -> bool {
        self.layout.as_ref().is_some_and(PaneNode::is_split)
    }

    pub fn focused_view(&self) -> Option<&dyn crate::ToolPane> {
        self.views.get(self.focused).map(|view| view.as_ref())
    }

    pub fn is_maximized(&self) -> bool {
        self.maximized && self.is_split()
    }

    /// Keeps the maximized pane when the owner sets the same panes again.
    pub fn keep_state_of(&mut self, old: &Self) {
        if self.layout == old.layout && self.focused == old.focused {
            self.maximized = old.maximized;
        }
    }

    pub fn toggle_maximized(&mut self) -> bool {
        if !self.is_split() {
            return false;
        }
        self.maximized = !self.maximized;
        true
    }

    /// A pane was clicked: true when the focus moved to it.
    pub fn set_focused(&mut self, index: usize) -> bool {
        self.dragging = None;
        if index == self.focused || index >= self.views.len() {
            return false;
        }
        self.focused = index;
        true
    }

    /// The flexes of the layout's branches ([`PaneNode::flexes`]), after a resize.
    pub fn flexes(&self) -> Vec<f32> {
        self.layout
            .as_ref()
            .map(PaneNode::flexes)
            .unwrap_or_default()
    }

    /// The pane beside the focused one in the direction: of those touching its side, the
    /// first that overlaps it on screen (Warp's `panes_by_direction`).
    pub fn neighbour(
        &self,
        direction: Direction,
        position: &dyn Fn(&str) -> Option<RectF>,
    ) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let candidates = layout.neighbours(&self.focused, direction);
        let current = position(&leaf_position(self.focused));
        candidates
            .iter()
            .copied()
            .find(|candidate| {
                match (current, position(&leaf_position(**candidate))) {
                    (Some(current), Some(rect)) => overlaps(&current, &rect, direction.axis()),
                    // Not drawn yet: any will do.
                    _ => true,
                }
            })
            .or_else(|| candidates.first().copied())
            .copied()
    }

    /// Whether the focused pane has room for a split in the direction.
    pub fn can_split(
        &self,
        direction: Direction,
        position: &dyn Fn(&str) -> Option<RectF>,
    ) -> bool {
        position(&leaf_position(self.focused)).is_none_or(|rect| {
            let size = match direction.axis() {
                Axis::Row => rect.width(),
                Axis::Column => rect.height(),
            };
            size >= 2. * MIN_PANE_SIZE
        })
    }

    pub fn start_drag(&mut self, divider: DividerId, axis: Axis, at: Vector2F) {
        self.dragging = Some(Dragging {
            divider,
            axis,
            last: at,
        });
    }

    /// The pointer moved while dragging a divider: true when the layout changed.
    pub fn drag_to(&mut self, at: Vector2F, position: &dyn Fn(&str) -> Option<RectF>) -> bool {
        let (Some(dragging), Some(layout)) = (self.dragging.as_mut(), self.layout.as_mut()) else {
            return false;
        };
        let divider = dragging.divider;
        let size = |child: usize| {
            position(&child_position(divider.branch, child)).map(|rect| match dragging.axis {
                Axis::Row => rect.width(),
                Axis::Column => rect.height(),
            })
        };
        let (Some(first), Some(second)) = (size(divider.index), size(divider.index + 1)) else {
            return false;
        };
        let delta = match dragging.axis {
            Axis::Row => at.x() - dragging.last.x(),
            Axis::Column => at.y() - dragging.last.y(),
        };
        let changed = layout.resize(divider, (first, second), delta, MIN_PANE_SIZE);
        if changed {
            dragging.last = at;
        }
        changed
    }

    /// The drag ended: true when one was going on.
    pub fn end_drag(&mut self) -> bool {
        self.dragging.take().is_some()
    }

    pub fn reset(&mut self, divider: DividerId) -> bool {
        self.dragging = None;
        self.layout
            .as_mut()
            .is_some_and(|layout| layout.reset(divider))
    }

    /// Moves the focus into the focused pane's view.
    pub fn focus(&self, ctx: &mut warpui::ViewContext<crate::Workspace>) -> bool {
        match self.focused_view() {
            Some(view) => {
                view.focus_from(ctx);
                true
            }
            None => false,
        }
    }

    pub fn render(&self, appearance: &Appearance) -> Box<dyn Element> {
        let Some(layout) = &self.layout else {
            return Empty::new().finish();
        };
        if !layout.is_split() {
            return match self.focused_view() {
                Some(view) => view.render(),
                None => Empty::new().finish(),
            };
        }
        if self.maximized {
            return match self.focused_view() {
                Some(view) => {
                    SavePosition::new(view.render(), &leaf_position(self.focused)).finish()
                }
                None => Empty::new().finish(),
            };
        }
        let mut branches = 0;
        let panes = self.render_node(layout, &mut branches, appearance);
        if self.dragging.is_none() {
            return panes;
        }
        EventHandler::new(panes)
            .with_always_handle()
            .on_mouse_dragged(|ctx, _, position| {
                ctx.dispatch_typed_action(WorkspaceAction::DragPaneDivider(position));
                DispatchEventResult::StopPropagation
            })
            .on_left_mouse_up(|ctx, _, _| {
                ctx.dispatch_typed_action(WorkspaceAction::DropPaneDivider);
                DispatchEventResult::StopPropagation
            })
            .finish()
    }

    fn render_node(
        &self,
        node: &PaneNode<usize>,
        branches: &mut usize,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let branch = match node {
            PaneNode::Leaf(index) => return self.render_leaf(*index, appearance),
            PaneNode::Branch(branch) => branch,
        };
        let id = *branches;
        *branches += 1;
        let mut flex = match branch.axis {
            Axis::Row => Flex::row(),
            Axis::Column => Flex::column(),
        }
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        let mut dividers = Vec::new();
        for (index, child) in branch.nodes.iter().enumerate() {
            let element = self.render_node(&child.pane, branches, appearance);
            flex.add_child(
                Shrinkable::new(
                    child.flex,
                    SavePosition::new(element, &child_position(id, index)).finish(),
                )
                .finish(),
            );
            if index + 1 < branch.nodes.len() {
                let divider = DividerId { branch: id, index };
                let placeholder = ConstrainedBox::new(Empty::new().finish());
                let placeholder = match branch.axis {
                    Axis::Row => placeholder.with_width(DIVIDER_THICKNESS),
                    Axis::Column => placeholder.with_height(DIVIDER_THICKNESS),
                };
                flex.add_child(
                    SavePosition::new(placeholder.finish(), &divider_position(divider)).finish(),
                );
                dividers.push(divider);
            }
        }
        // The dividers go on top of the panes, so content right of or below one (which is
        // drawn after it) doesn't take its clicks.
        let mut stack = Stack::new().with_constrain_absolute_children();
        stack.add_child(flex.finish());
        for divider in dividers {
            let offset = match branch.axis {
                Axis::Row => Vector2F::new(-DIVIDER_GRIP, 0.),
                Axis::Column => Vector2F::new(0., -DIVIDER_GRIP),
            };
            stack.add_positioned_child(
                self.render_divider(divider, branch.axis, appearance),
                OffsetPositioning::offset_from_save_position_element(
                    divider_position(divider),
                    offset,
                    PositionedElementOffsetBounds::Unbounded,
                    PositionedElementAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
        stack.finish()
    }

    fn render_leaf(&self, index: usize, appearance: &Appearance) -> Box<dyn Element> {
        let Some(view) = self.views.get(index) else {
            return Empty::new().finish();
        };
        // Each pane draws within its bounds (its menus and pickers are overlays, which aren't
        // clipped): e.g. a chat's jump buttons in a narrow pane.
        let mut container = Container::new(Clipped::new(view.render()).finish());
        if index != self.focused {
            container =
                container.with_foreground_overlay(appearance.theme().inactive_pane_overlay());
        }
        // A click anywhere in a pane gives it the focus, after its content took the click.
        let element = EventHandler::new(container.finish())
            .with_always_handle()
            .on_left_mouse_down(move |ctx, _, _| {
                ctx.dispatch_typed_action(WorkspaceAction::FocusPane(index));
                DispatchEventResult::PropagateToParent
            })
            .finish();
        SavePosition::new(element, &leaf_position(index)).finish()
    }

    fn render_divider(
        &self,
        divider: DividerId,
        axis: Axis,
        appearance: &Appearance,
    ) -> Box<dyn Element> {
        let theme = appearance.theme();
        let state = self.dividers.get(&divider).cloned().unwrap_or_default();
        let dragged = self
            .dragging
            .is_some_and(|dragging| dragging.divider == divider);
        let normal = theme.split_pane_border_color();
        let active = theme.accent();
        Hoverable::new(state, move |mouse| {
            let fill = if dragged || mouse.is_hovered() {
                active
            } else {
                normal
            };
            let line = ConstrainedBox::new(Rect::new().with_background(fill).finish());
            match axis {
                Axis::Row => Container::new(line.with_width(DIVIDER_THICKNESS).finish())
                    .with_padding_left(DIVIDER_GRIP)
                    .with_padding_right(DIVIDER_GRIP)
                    .finish(),
                Axis::Column => Container::new(line.with_height(DIVIDER_THICKNESS).finish())
                    .with_padding_top(DIVIDER_GRIP)
                    .with_padding_bottom(DIVIDER_GRIP)
                    .finish(),
            }
        })
        .on_mouse_down(move |ctx, _, position| {
            ctx.dispatch_typed_action(WorkspaceAction::StartDragPaneDivider {
                divider,
                axis,
                at: position,
            });
        })
        .on_double_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(WorkspaceAction::ResetPaneSizes(divider));
        })
        .with_cursor(match axis {
            Axis::Row => Cursor::ResizeLeftRight,
            Axis::Column => Cursor::ResizeUpDown,
        })
        .with_propagate_drag()
        .finish()
    }
}

/// Whether two panes overlap across the direction they are apart in (Warp's
/// `are_rects_overlapping`).
fn overlaps(first: &RectF, second: &RectF, axis: Axis) -> bool {
    match axis {
        Axis::Row => !(first.max_y() <= second.min_y() || first.min_y() >= second.max_y()),
        Axis::Column => !(first.max_x() <= second.min_x() || first.min_x() >= second.max_x()),
    }
}

#[cfg(test)]
#[path = "pane_group_tests.rs"]
mod tests;
