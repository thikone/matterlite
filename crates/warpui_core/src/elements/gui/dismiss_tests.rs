// SPDX-License-Identifier: MIT
// MatterLite: a Dismiss with an anchor (the button that opened its child).

use std::cell::RefCell;
use std::rc::Rc;

use pathfinder_geometry::vector::{Vector2F, vec2f};

use super::*;
use crate::elements::{
    ChildAnchor, ConstrainedBox, Hoverable, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, Rect, Stack,
};
use crate::platform::WindowStyle;
use crate::{App, AppContext, Entity, EntityIdSet, Event, Presenter, TypedActionView, ViewContext};

#[derive(Default)]
struct View {
    button: MouseStateHandle,
    anchored: bool,
    clicks: usize,
    dismissals: usize,
}

fn init(app: &mut AppContext) {
    app.add_action("dismiss_test:click", View::click);
    app.add_action("dismiss_test:dismiss", View::dismiss);
}

impl View {
    fn click(&mut self, _: &(), _: &mut ViewContext<Self>) -> bool {
        self.clicks += 1;
        true
    }

    fn dismiss(&mut self, _: &(), _: &mut ViewContext<Self>) -> bool {
        self.dismissals += 1;
        true
    }
}

impl Entity for View {
    type Event = ();
}

impl TypedActionView for View {
    type Action = ();
}

impl crate::core::View for View {
    fn ui_name() -> &'static str {
        "dismiss_test_view"
    }

    /// A 30×30 button at the top left, and a 20×20 menu at (60, 60), always open.
    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        let button = Hoverable::new(self.button.clone(), |_| {
            ConstrainedBox::new(Rect::new().finish())
                .with_width(30.)
                .with_height(30.)
                .finish()
        })
        .on_click(|ctx, _, _| ctx.dispatch_action("dismiss_test:click", ()))
        .finish();
        let menu = ConstrainedBox::new(Rect::new().finish())
            .with_width(20.)
            .with_height(20.)
            .finish();
        let mut menu =
            Dismiss::new(menu).on_dismiss(|ctx, _| ctx.dispatch_action("dismiss_test:dismiss", ()));
        if self.anchored {
            menu = menu.with_anchor(self.button.clone());
        }
        let mut stack = Stack::new().with_child(
            ConstrainedBox::new(Stack::new().with_child(button).finish())
                .with_width(100.)
                .with_height(100.)
                .finish(),
        );
        stack.add_positioned_overlay_child(
            menu.finish(),
            OffsetPositioning::offset_from_parent(
                vec2f(60., 60.),
                ParentOffsetBounds::Unbounded,
                ParentAnchor::TopLeft,
                ChildAnchor::TopLeft,
            ),
        );
        stack.finish()
    }
}

/// Moves to `position` and clicks there; returns (clicks, dismissals).
fn click_at(anchored: bool, position: Vector2F) -> (usize, usize) {
    let result = Rc::new(RefCell::new((0, 0)));
    let out = result.clone();
    App::test((), |mut app| async move {
        let app = &mut app;
        app.update(init);
        let (window_id, view) = app.add_window(WindowStyle::NotStealFocus, |_| View {
            anchored,
            ..Default::default()
        });
        let mut presenter = Presenter::new(window_id);
        let mut updated = EntityIdSet::default();
        updated.insert(app.root_view_id(window_id).unwrap());
        let invalidation = crate::WindowInvalidation {
            updated,
            ..Default::default()
        };
        app.update(move |ctx| {
            presenter.invalidate(invalidation, ctx);
            presenter.build_scene(vec2f(100., 100.), 1., None, ctx);
            let presenter = Rc::new(RefCell::new(presenter));
            let events = [
                Event::MouseMoved {
                    position,
                    cmd: false,
                    shift: false,
                    is_synthetic: false,
                },
                Event::LeftMouseDown {
                    position,
                    modifiers: Default::default(),
                    click_count: 1,
                    is_first_mouse: false,
                },
                Event::LeftMouseUp {
                    position,
                    modifiers: Default::default(),
                },
            ];
            for event in events {
                ctx.simulate_window_event(event, window_id, presenter.clone());
            }
        });
        view.read(app, |view, _| {
            *out.borrow_mut() = (view.clicks, view.dismissals);
        });
    });
    result.take()
}

#[test]
fn a_press_on_the_anchor_only_dismisses() {
    assert_eq!(click_at(true, vec2f(10., 10.)), (0, 1));
}

#[test]
fn without_an_anchor_the_button_takes_the_press_too() {
    assert_eq!(click_at(false, vec2f(10., 10.)), (1, 1));
}

#[test]
fn a_press_elsewhere_dismisses_and_a_press_inside_does_not() {
    assert_eq!(click_at(true, vec2f(90., 10.)), (0, 1));
    assert_eq!(click_at(true, vec2f(70., 70.)), (0, 0));
}
