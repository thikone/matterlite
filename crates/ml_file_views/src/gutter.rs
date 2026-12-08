// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/code/editor/element.rs` @ 5bb7bcc6a (`EditorWrapper`: the
// editor laid out first, then a line number per visible block from `start_line_index`, painted
// in a gutter left of the editor); the code is new and keeps only the line numbers.

//! Line numbers left of a code view (FileViews.md, "Line numbers").

use pathfinder_color::ColorU;
use warp_editor::editor::EditorView;
use warp_editor::render::element::RichTextElement;
use warp_editor::render::model::RenderState;
use warpui::elements::new_scrollable::{NewScrollableElement, ScrollableAxis};
use warpui::elements::{Align, Axis, ConstrainedBox, Container, Element, Point, ScrollData, Text};
use warpui::event::DispatchedEvent;
use warpui::fonts::FamilyId;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{Vector2F, vec2f};
use warpui::scene::ClipBounds;
use warpui::units::Pixels;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, ModelHandle, PaintContext,
    SizeConstraint,
};

/// Room right of the numbers.
const NUMBER_PADDING: f32 = 12.;

/// The gutter's width for a file of `lines` lines: room for the widest number.
pub fn gutter_width(lines: usize, font_size: f32) -> f32 {
    let digits = lines.max(1).to_string().len().max(2) as f32;
    // Monospace digits are about 0.6 em wide.
    (digits * font_size * 0.6).ceil() + NUMBER_PADDING * 2.
}

pub struct LineNumbers<V: EditorView> {
    editor: RichTextElement<V>,
    render_state: ModelHandle<RenderState>,
    width: f32,
    font: FamilyId,
    font_size: f32,
    color: ColorU,
    /// Each visible block's number, with its offset from the top.
    numbers: Vec<(f32, Box<dyn Element>)>,
    size: Option<Vector2F>,
    origin: Option<Point>,
}

impl<V: EditorView> LineNumbers<V> {
    pub fn new(
        editor: RichTextElement<V>,
        render_state: ModelHandle<RenderState>,
        width: f32,
        font: FamilyId,
        font_size: f32,
        color: ColorU,
    ) -> Self {
        Self {
            editor,
            render_state,
            width,
            font,
            font_size,
            color,
            numbers: Vec::new(),
            size: None,
            origin: None,
        }
    }
}

impl<V: EditorView> Element for LineNumbers<V> {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let gutter = vec2f(self.width, 0.);
        let inner = SizeConstraint::new(
            (constraint.min - gutter).max(Vector2F::zero()),
            (constraint.max - gutter).max(Vector2F::zero()),
        );
        // The editor first: its visible blocks say which numbers to draw.
        let editor_size = self.editor.layout(inner, ctx, app);
        let state = self.render_state.as_ref(app);
        let mut numbers = Vec::new();
        for block in self.editor.blocks().unwrap_or_default() {
            let Some(line) = state.start_line_index(&**block) else {
                continue;
            };
            let height = state
                .first_line_height(&**block)
                .unwrap_or(self.font_size * 1.4);
            let mut number = ConstrainedBox::new(
                Container::new(
                    Align::new(
                        Text::new_inline(
                            (line.as_usize() + 1).to_string(),
                            self.font,
                            self.font_size,
                        )
                        .with_color(self.color)
                        .finish(),
                    )
                    .right()
                    .finish(),
                )
                .with_padding_right(NUMBER_PADDING)
                .finish(),
            )
            .with_width(self.width)
            .with_height(height)
            .finish();
            number.layout(
                SizeConstraint::new(Vector2F::zero(), vec2f(self.width, height)),
                ctx,
                app,
            );
            numbers.push((block.viewport_item().viewport_offset.as_f32(), number));
        }
        self.numbers = numbers;
        let size = editor_size + gutter;
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.editor.after_layout(ctx, app);
        for (_, number) in &mut self.numbers {
            number.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        self.editor.paint(origin + vec2f(self.width, 0.), ctx, app);
        let height = self.size.map_or(0., |size| size.y());
        ctx.scene
            .start_layer(ClipBounds::BoundedByActiveLayerAnd(RectF::new(
                origin,
                vec2f(self.width, height),
            )));
        for (offset, number) in &mut self.numbers {
            number.paint(origin + vec2f(0., *offset), ctx, app);
        }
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
        self.editor.dispatch_event(event, ctx, app)
    }

    fn as_selectable_element(&self) -> Option<&dyn warpui::elements::SelectableElement> {
        self.editor.as_selectable_element()
    }
}

impl<V: EditorView> NewScrollableElement for LineNumbers<V> {
    fn axis(&self) -> ScrollableAxis {
        NewScrollableElement::axis(&self.editor)
    }

    fn scroll_data(&self, axis: Axis, app: &AppContext) -> Option<ScrollData> {
        NewScrollableElement::scroll_data(&self.editor, axis, app)
    }

    fn scroll(&mut self, delta: Pixels, axis: Axis, ctx: &mut EventContext) {
        NewScrollableElement::scroll(&mut self.editor, delta, axis, ctx)
    }

    fn axis_should_handle_scroll_wheel(&self, axis: Axis) -> bool {
        self.editor.axis_should_handle_scroll_wheel(axis)
    }
}
