// SPDX-License-Identifier: AGPL-3.0-only

//! An element that takes files dropped on it (from the file manager) and hands their paths
//! to a callback (MatterLite.md §14.2, "drag-and-drop onto the channel").

use std::any::Any;

use warpui::elements::{Element, Point, SelectableElement};
use warpui::event::{DispatchedEvent, Event};
use warpui::geometry::vector::Vector2F;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, SizeConstraint,
};

type OnDrop = Box<dyn Fn(Vec<String>, &mut EventContext)>;

pub struct DropTarget {
    child: Box<dyn Element>,
    on_drop: OnDrop,
}

impl DropTarget {
    pub fn new(
        child: Box<dyn Element>,
        on_drop: impl Fn(Vec<String>, &mut EventContext) + 'static,
    ) -> Self {
        Self {
            child,
            on_drop: Box::new(on_drop),
        }
    }
}

impl Element for DropTarget {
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
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn parent_data(&self) -> Option<&dyn Any> {
        self.child.parent_data()
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        self.child.as_selectable_element()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        if self.child.dispatch_event(event, ctx, app) {
            return true;
        }
        if let Event::DragAndDropFiles { paths, location } = event.raw_event()
            && self
                .child
                .bounds()
                .is_some_and(|bounds| bounds.contains_point(*location))
            && !paths.is_empty()
        {
            (self.on_drop)(paths.clone(), ctx);
            return true;
        }
        false
    }
}
