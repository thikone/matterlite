// SPDX-License-Identifier: AGPL-3.0-only

//! A click with Ctrl/Cmd or Shift held on an element, taken before anything inside it sees it
//! (ReportedIssues.md CHAT-004, user decision): such a click anywhere on a message only selects
//! the message; its links don't open, its images don't zoom and no text selection starts.

use pathfinder_geometry::vector::Vector2F;
use warpui::elements::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext, Point,
    SelectableElement, SizeConstraint, ZIndex,
};
use warpui::event::{DispatchedEvent, Event, ModifiersState};

/// What a click selects with, from the keys held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    /// Ctrl, or Cmd on macOS (where Ctrl+click is a right-click).
    pub one: bool,
    /// Shift.
    pub range: bool,
}

impl Held {
    pub fn of(modifiers: &ModifiersState) -> Option<Self> {
        let one = if cfg!(target_os = "macos") {
            modifiers.cmd
        } else {
            modifiers.ctrl
        };
        (one || modifiers.shift).then_some(Self {
            one,
            range: modifiers.shift,
        })
    }
}

type Handler = Box<dyn FnMut(&mut EventContext, &AppContext, Held)>;

pub struct ModifiedClick {
    child: Box<dyn Element>,
    handler: Handler,
    origin: Option<Point>,
    /// The topmost layer the child painted on: what is drawn above that covers the element.
    child_max_z_index: Option<ZIndex>,
}

impl ModifiedClick {
    /// `handler` hears a press with Ctrl/Cmd or Shift held on `child`; `child` doesn't.
    pub fn new(
        child: Box<dyn Element>,
        handler: impl FnMut(&mut EventContext, &AppContext, Held) + 'static,
    ) -> Self {
        Self {
            child,
            handler: Box::new(handler),
            origin: None,
            child_max_z_index: None,
        }
    }

    /// Whether a point of the window is on the element, as far as it shows: in its visible
    /// part, with nothing drawn over it there (a menu), as `Hoverable` tells it.
    fn is_on(&self, position: Vector2F, ctx: &EventContext) -> bool {
        match (self.origin, self.child.size(), self.child_max_z_index) {
            (Some(origin), Some(size), Some(z_index)) => {
                ctx.visible_rect(origin, size)
                    .is_some_and(|rect| rect.contains_point(position))
                    && !ctx.is_covered(Point::from_vec2f(position, z_index))
            }
            _ => false,
        }
    }
}

impl Element for ModifiedClick {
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
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.child.paint(origin, ctx, app);
        self.child_max_z_index = Some(ctx.scene.max_active_z_index());
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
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
        match event.raw_event() {
            Event::LeftMouseDown {
                position,
                modifiers,
                ..
            } => {
                if let Some(held) = Held::of(modifiers)
                    && self.is_on(*position, ctx)
                {
                    (self.handler)(ctx, app, held);
                    return true;
                }
            }
            // the press wasn't the child's: its release isn't either
            Event::LeftMouseUp {
                position,
                modifiers,
                ..
            } if Held::of(modifiers).is_some() && self.is_on(*position, ctx) => {
                return true;
            }
            _ => {}
        }
        self.child.dispatch_event(event, ctx, app)
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        self.child.as_selectable_element()
    }
}
