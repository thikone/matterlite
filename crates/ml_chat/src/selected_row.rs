// SPDX-License-Identifier: AGPL-3.0-only

//! How a selected row of the timeline looks (ReportedIssues.md CHAT-004, user decision): the
//! colour that marks selected text as a light background, and a solid bar of it along the
//! row's left edge.

use pathfinder_geometry::rect::RectF;
use pathfinder_geometry::vector::{Vector2F, vec2f};
use warpui::color::ColorU;
use warpui::elements::{
    AfterLayoutContext, AppContext, Element, EventContext, Fill, LayoutContext, PaintContext,
    Point, SELECTED_HIGHLIGHT_COLOR, SelectableElement, SizeConstraint,
};
use warpui::event::DispatchedEvent;

/// The bar's width.
const BAR: f32 = 3.;
/// How much of the selection colour the background takes.
const TINT: f32 = 0.18;

pub struct SelectedRow {
    child: Box<dyn Element>,
}

impl SelectedRow {
    pub fn new(child: Box<dyn Element>) -> Self {
        Self { child }
    }
}

impl Element for SelectedRow {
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
        if let Some(size) = self.child.size() {
            let color = *SELECTED_HIGHLIGHT_COLOR;
            let tint = ColorU::new(color.r, color.g, color.b, (TINT * 255.) as u8);
            let bar = ColorU::new(color.r, color.g, color.b, 255);
            // neither takes the row's clicks
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(origin, size))
                .with_background(Fill::Solid(tint));
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(origin, vec2f(BAR, size.y())))
                .with_background(Fill::Solid(bar));
        }
        self.child.paint(origin, ctx, app);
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
        self.child.as_selectable_element()
    }
}
