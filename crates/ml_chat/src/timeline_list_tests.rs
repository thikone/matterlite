// SPDX-License-Identifier: AGPL-3.0-only

use warpui::elements::{ConstrainedBox, Rect};
use warpui::platform::WindowStyle;
use warpui::{App, Entity, EntityIdSet, Presenter, TypedActionView, View, WindowInvalidation};

use super::*;

const ROW: f32 = 50.;
const VIEWPORT: f32 = 300.;

struct ListView {
    state: TimelineState,
}

impl Entity for ListView {
    type Event = ();
}

impl View for ListView {
    fn ui_name() -> &'static str {
        "TimelineListTest"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        let list = TimelineList::new(self.state.clone(), |_, _| {
            ConstrainedBox::new(Rect::new().finish())
                .with_height(ROW)
                .finish()
        });
        ConstrainedBox::new(list.finish())
            .with_height(VIEWPORT)
            .with_width(200.)
            .finish()
    }
}

impl TypedActionView for ListView {
    type Action = ();
}

fn keys(range: std::ops::Range<usize>) -> Vec<(RowKey, u64)> {
    range
        .map(|n| (RowKey::Post(format!("p{n:03}").into()), 0))
        .collect()
}

fn key(n: usize) -> RowKey {
    RowKey::Post(format!("p{n:03}").into())
}

/// Lays the window out and returns what is on screen.
fn layout(app: &mut warpui::App, window_id: warpui::WindowId, state: &TimelineState) -> Viewport {
    let root = app.root_view_id(window_id).unwrap();
    app.update(move |ctx| {
        let mut presenter = Presenter::new(window_id);
        let mut updated = EntityIdSet::default();
        updated.insert(root);
        presenter.invalidate(
            WindowInvalidation {
                updated,
                ..Default::default()
            },
            ctx,
        );
        presenter.build_scene(vec2f(200., VIEWPORT), 1., None, ctx);
    });
    // Reports are sent only when something changed; the last one is what is on screen.
    state.0.borrow().reported.unwrap_or_default()
}

#[test]
fn stays_at_the_bottom_and_keeps_its_place_when_older_rows_arrive() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (state, _viewports) = TimelineState::new();
        state.set_rows(keys(100..120));
        let (window_id, _view) = app.add_window(WindowStyle::NotStealFocus, {
            let state = state.clone();
            move |_| ListView { state }
        });
        let viewport = layout(app, window_id, &state);
        assert!(viewport.at_bottom);
        assert_eq!((viewport.first, viewport.last), (14, 19));

        // A new row at the bottom stays in view.
        state.set_rows(keys(100..121));
        let viewport = layout(app, window_id, &state);
        assert!(viewport.at_bottom);
        assert_eq!(viewport.last, 20);

        // Scrolled up by two and a half rows.
        state.0.borrow_mut().scroll_by(2.5 * ROW);
        let viewport = layout(app, window_id, &state);
        assert!(!viewport.at_bottom);
        assert_eq!(viewport.first, 12);
        let before = state.anchor();
        assert_eq!(
            before,
            Anchor::Row {
                key: key(112),
                offset: -ROW / 2.
            }
        );

        // Older rows loaded above: the same rows stay on screen.
        state.set_rows(keys(90..121));
        let viewport = layout(app, window_id, &state);
        assert_eq!(viewport.first, 22);
        assert_eq!(state.anchor(), before);

        // Newer rows below don't move it either.
        state.set_rows(keys(90..125));
        layout(app, window_id, &state);
        assert_eq!(state.anchor(), before);
    });
}

#[test]
fn reports_the_rows_wholly_on_screen_and_the_one_below_the_inset() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (state, _viewports) = TimelineState::new();
        state.set_rows(keys(100..120));
        state.set_top_inset(40.);
        let (window_id, _view) = app.add_window(WindowStyle::NotStealFocus, {
            let state = state.clone();
            move |_| ListView { state }
        });
        // At the bottom: rows 14..=19 fill the screen exactly.
        let viewport = layout(app, window_id, &state);
        assert_eq!(viewport.whole, Some((14, 19)));
        assert_eq!(viewport.below_inset, 14);

        // Half a row up: 13 and 19 are cut, and 13 ends 25 px down, under the inset.
        state.0.borrow_mut().scroll_by(ROW / 2.);
        let viewport = layout(app, window_id, &state);
        assert_eq!((viewport.first, viewport.last), (13, 19));
        assert_eq!(viewport.whole, Some((14, 18)));
        assert_eq!(viewport.below_inset, 14);

        // Row 12's top 5 px above the screen: it ends 45 px down, below the inset.
        state.scroll_to(key(112), -5.);
        let viewport = layout(app, window_id, &state);
        assert_eq!(viewport.whole, Some((13, 17)));
        assert_eq!(viewport.below_inset, 12);
    });
}

#[test]
fn a_page_loaded_at_the_top_goes_above_the_screen() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (state, _viewports) = TimelineState::new();
        let day = |d: u32| RowKey::Date(chrono::NaiveDate::from_ymd_opt(2026, 1, d).unwrap());
        let page = |hole: bool, posts: std::ops::Range<usize>, d: u32| {
            let mut rows = Vec::new();
            if hole {
                rows.push((RowKey::Hole(None), 0));
            }
            rows.push((day(d), 0));
            rows.extend(keys(posts));
            rows
        };
        state.set_rows(page(true, 100..120, 2));
        let (window_id, _view) = app.add_window(WindowStyle::NotStealFocus, {
            let state = state.clone();
            move |_| ListView { state }
        });
        layout(app, window_id, &state);
        // Scrolled to the top: the "load older" hole and the date are on screen.
        state.0.borrow_mut().scroll_by(10_000.);
        assert_eq!(layout(app, window_id, &state).first, 0);
        assert_eq!(
            state.anchor(),
            Anchor::Row {
                key: key(100),
                offset: 2. * ROW
            }
        );

        // The older page arrives: it goes above what was on screen, so the hole is out of
        // view and asks for nothing more until the user scrolls up again.
        let mut rows = page(true, 80..100, 1);
        rows.extend(page(false, 100..120, 2));
        state.set_rows(rows);
        let viewport = layout(app, window_id, &state);
        assert_eq!(viewport.first, 21);
    });
}

#[test]
fn the_end_of_a_part_of_a_chat_is_not_the_bottom() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (state, _viewports) = TimelineState::new();
        state.set_rows(keys(100..120));
        state.set_more_below(true);
        let (window_id, _view) = app.add_window(WindowStyle::NotStealFocus, {
            let state = state.clone();
            move |_| ListView { state }
        });
        // Its last row is in view, but more of the chat comes below it.
        let viewport = layout(app, window_id, &state);
        assert_eq!((viewport.first, viewport.last), (14, 19));
        assert!(!viewport.at_bottom);
        assert_eq!(state.anchor_key(), Some(key(114)));

        // Newer rows added below go below: the rows on screen keep their place.
        state.set_rows(keys(100..140));
        let viewport = layout(app, window_id, &state);
        assert_eq!((viewport.first, viewport.last), (14, 19));

        // The part reaches the bottom again: the list sticks to it.
        state.set_more_below(false);
        state.scroll_to_bottom();
        let viewport = layout(app, window_id, &state);
        assert!(viewport.at_bottom);
        assert_eq!(viewport.last, 39);
    });
}

#[test]
fn clamps_at_both_ends() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (state, _viewports) = TimelineState::new();
        state.set_rows(keys(0..20));
        let (window_id, _view) = app.add_window(WindowStyle::NotStealFocus, {
            let state = state.clone();
            move |_| ListView { state }
        });
        layout(app, window_id, &state);

        state.0.borrow_mut().scroll_by(10_000.);
        let viewport = layout(app, window_id, &state);
        assert_eq!((viewport.first, viewport.at_bottom), (0, false));
        assert_eq!(
            state.anchor(),
            Anchor::Row {
                key: key(0),
                offset: 0.
            }
        );

        state.0.borrow_mut().scroll_by(-10_000.);
        assert!(layout(app, window_id, &state).at_bottom);

        // A jump to a row near the end settles at the bottom.
        state.scroll_to(key(18), 0.);
        assert!(layout(app, window_id, &state).at_bottom);
        state.scroll_to(key(5), -10.);
        let viewport = layout(app, window_id, &state);
        assert_eq!((viewport.first, viewport.at_bottom), (5, false));
    });
}

#[test]
fn few_rows_sit_at_the_bottom() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (state, _viewports) = TimelineState::new();
        state.set_rows(keys(0..3));
        let (window_id, _view) = app.add_window(WindowStyle::NotStealFocus, {
            let state = state.clone();
            move |_| ListView { state }
        });
        let viewport = layout(app, window_id, &state);
        assert_eq!((viewport.first, viewport.last), (0, 2));
        assert!(viewport.at_bottom);
        // Scrolling does nothing.
        state.0.borrow_mut().scroll_by(100.);
        assert!(layout(app, window_id, &state).at_bottom);
        assert_eq!(state.0.borrow().placed[0], (0, VIEWPORT - 3. * ROW));
    });
}

#[test]
fn a_page_is_the_viewport_over_a_nominal_row() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (state, _viewports) = TimelineState::new();
        state.set_rows(keys(0..20));
        let (window_id, _view) = app.add_window(WindowStyle::NotStealFocus, {
            let state = state.clone();
            move |_| ListView { state }
        });
        layout(app, window_id, &state);
        let page = state.page_rows();
        assert_eq!(page, VIEWPORT / ESTIMATED_HEIGHT);
        // A tall row measured (an image, a long post) and scrolling don't change it: MapWrap's
        // scale depends on it.
        state.0.borrow_mut().heights.insert(key(3), (0, 200., 900.));
        state.0.borrow_mut().scroll_by(10_000.);
        layout(app, window_id, &state);
        assert_eq!(state.page_rows(), page);
    });
}
