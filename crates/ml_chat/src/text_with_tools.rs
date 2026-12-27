// SPDX-License-Identifier: AGPL-3.0-only

//! A message editor's text and its buttons while formatting is hidden, placed as the webapp's
//! composer places them (ReportedIssues.md COMP-003; `showFormattingSpacer` and
//! `handleWidthChange` in `advanced_text_editor.tsx`): the buttons on the text's line, at its
//! right and bottom, while the text written on one line leaves them room, and otherwise in a
//! row under the text, at its right.

use pathfinder_geometry::vector::{Vector2F, vec2f};
use warpui::elements::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext, Point,
    SizeConstraint,
};
use warpui::event::DispatchedEvent;

/// The space between the text and the buttons beside it.
const BESIDE: f32 = 8.;
/// The space between the text and the row of buttons under it.
const UNDER: f32 = 6.;

pub struct TextWithTools {
    text: Box<dyn Element>,
    tools: Box<dyn Element>,
    /// The text's width written on one line (`EditorView::one_line_width`), asked at each
    /// layout: the editor changes its text without its host drawing again.
    text_width: Box<dyn Fn(&AppContext) -> f32>,
    /// The buttons may go beside the text (not in a thread, where they are always under it).
    beside_allowed: bool,
    /// Where the text and the buttons are in the element, as laid out.
    text_at: Vector2F,
    tools_at: Vector2F,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl TextWithTools {
    /// `text`: the editor; `tools`: its buttons at their own width; `text_width`: the text's
    /// width written on one line.
    pub fn new(
        text: Box<dyn Element>,
        tools: Box<dyn Element>,
        text_width: impl Fn(&AppContext) -> f32 + 'static,
    ) -> Self {
        Self {
            text,
            tools,
            text_width: Box::new(text_width),
            beside_allowed: true,
            text_at: Vector2F::zero(),
            tools_at: Vector2F::zero(),
            size: None,
            origin: None,
        }
    }

    /// The buttons always go under the text: a thread's editors, as the webapp's.
    pub fn always_under(mut self, under: bool) -> Self {
        self.beside_allowed = !under;
        self
    }

    pub fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }
}

/// Whether buttons `tools_width` wide go beside a text `text_width` wide on one line, in a box
/// `width` wide: while the text doesn't reach them.
pub fn fits_beside(text_width: f32, tools_width: f32, width: f32) -> bool {
    text_width + BESIDE + tools_width < width
}

impl Element for TextWithTools {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let width = constraint.max.x();
        let tools = self.tools.layout(
            SizeConstraint::new(Vector2F::zero(), constraint.max),
            ctx,
            app,
        );
        let beside = self.beside_allowed && fits_beside((self.text_width)(app), tools.x(), width);
        let text_width = if beside {
            (width - tools.x() - BESIDE).max(0.)
        } else {
            width
        };
        let text = self.text.layout(
            SizeConstraint::new(vec2f(text_width, 0.), vec2f(text_width, constraint.max.y())),
            ctx,
            app,
        );
        let height = if beside {
            // one line of text is centred on the buttons; more lines start at the top
            let height = text.y().max(tools.y());
            self.text_at = vec2f(0., (height - text.y()) / 2.);
            self.tools_at = vec2f(width - tools.x(), height - tools.y());
            height
        } else {
            self.text_at = Vector2F::zero();
            self.tools_at = vec2f(width - tools.x(), text.y() + UNDER);
            text.y() + UNDER + tools.y()
        };
        let size = vec2f(width, height);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.text.after_layout(ctx, app);
        self.tools.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.text.paint(origin + self.text_at, ctx, app);
        self.tools.paint(origin + self.tools_at, ctx, app);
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
        let tools = self.tools.dispatch_event(event, ctx, app);
        let text = self.text.dispatch_event(event, ctx, app);
        tools || text
    }
}

#[cfg(test)]
#[path = "text_with_tools_tests.rs"]
mod tests;
