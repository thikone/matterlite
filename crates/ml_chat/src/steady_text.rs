// SPDX-License-Identifier: AGPL-3.0-only

//! Text that keeps its size when its weight changes: a link that turns bold on hover, or the
//! active tab of a row of tabs drawn bold. Bold glyphs are wider, so swapping the weight in
//! place resizes the text and moves whatever is next to it. [`Reserve`] lays out a second,
//! never painted child only to take its size; [`steady_text`] reserves the text's widest
//! weight and draws the current one centred in that space.
//!
//! WarpUI has no element for this: `MinSize` and `Align` follow the parent's constraint, not
//! another element's size, and `Stack` paints every child at its top left.

use pathfinder_geometry::vector::Vector2F;
use warpui::color::ColorU;
use warpui::elements::{
    AfterLayoutContext, AppContext, Element, EventContext, LayoutContext, PaintContext, Point,
    SizeConstraint, Text,
};
use warpui::event::DispatchedEvent;
use warpui::fonts::{FamilyId, Properties, Weight};

/// `shown` drawn centred in the larger of its own size and `reserve`'s. `reserve` is laid out
/// (with the same constraint) but never painted and gets no events.
pub struct Reserve {
    shown: Box<dyn Element>,
    reserve: Box<dyn Element>,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl Reserve {
    pub fn new(shown: Box<dyn Element>, reserve: Box<dyn Element>) -> Self {
        Self {
            shown,
            reserve,
            size: None,
            origin: None,
        }
    }

    pub fn finish(self) -> Box<dyn Element> {
        Box::new(self)
    }
}

/// The size of a [`Reserve`]: the larger of the two, within the constraint.
pub(crate) fn reserved_size(
    shown: Vector2F,
    reserve: Vector2F,
    constraint: &SizeConstraint,
) -> Vector2F {
    shown.max(reserve).min(constraint.max).max(constraint.min)
}

/// Where the shown child goes so it is centred in the reserved space.
pub(crate) fn centred(origin: Vector2F, size: Vector2F, shown: Vector2F) -> Vector2F {
    origin + (size - shown) / 2.
}

impl Element for Reserve {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let reserve = self.reserve.layout(constraint, ctx, app);
        let shown = self.shown.layout(constraint, ctx, app);
        let size = reserved_size(shown, reserve, &constraint);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.shown.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let size = self.size.unwrap_or_default();
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let shown = self.shown.size().unwrap_or_default();
        self.shown.paint(centred(origin, size, shown), ctx, app);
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
        self.shown.dispatch_event(event, ctx, app)
    }
}

/// One line of `text` at `weight`, as wide as it is at `widest` (the bold of a hover or an
/// active tab) and centred there, so switching weights moves nothing.
pub fn steady_text(
    text: impl Into<String>,
    font: FamilyId,
    size: f32,
    color: ColorU,
    weight: Weight,
    widest: Weight,
) -> Box<dyn Element> {
    let text = text.into();
    let shown = Text::new_inline(text.clone(), font, size)
        .with_color(color)
        .with_style(Properties::default().weight(weight))
        .finish();
    if weight == widest {
        return shown;
    }
    let reserve = Text::new_inline(text, font, size)
        .with_style(Properties::default().weight(widest))
        .finish();
    Reserve::new(shown, reserve).finish()
}

#[cfg(test)]
#[path = "steady_text_tests.rs"]
mod tests;
