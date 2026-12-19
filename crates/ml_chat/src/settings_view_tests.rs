// SPDX-License-Identifier: AGPL-3.0-only

use settings::Setting as _;
use warpui::platform::WindowStyle;
use warpui::{App, ViewHandle};

use super::*;

fn add_view(app: &mut App) -> ViewHandle<SettingsView> {
    app.add_singleton_model(|_| Appearance::mock());
    app.update(init);
    app.add_window(WindowStyle::NotStealFocus, SettingsView::new)
        .1
}

fn search(app: &mut App, view: &ViewHandle<SettingsView>, query: &str) {
    view.update(app, |view, ctx| {
        view.search
            .update(ctx, |search, ctx| search.set_query(query, ctx))
    });
}

fn shown(
    app: &App,
    view: &ViewHandle<SettingsView>,
) -> (SettingsPage, Vec<(SettingsPage, Option<usize>)>) {
    view.read(app, |view, app| (view.page, view.visible_pages(app)))
}

#[test]
fn searching_shows_the_pages_with_matches_and_their_counts() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        crate::settings_pages::tests::initialize_app(&mut app, &dir.path().join("settings.toml"));
        let view = add_view(&mut app);
        let (page, pages) = shown(&app, &view);
        assert_eq!(page, SettingsPage::Appearance);
        assert_eq!(pages.len(), enum_iterator::cardinality::<SettingsPage>());
        assert!(pages.iter().all(|(_, count)| count.is_none()));

        // Only Text editing has Vim settings: it is shown.
        search(&mut app, &view, "vim");
        let (page, pages) = shown(&app, &view);
        assert_eq!(page, SettingsPage::TextEditing);
        assert_eq!(pages, [(SettingsPage::TextEditing, Some(4))]);

        // Nothing matches: the page stays, and says so.
        search(&mut app, &view, "no such setting");
        let (page, pages) = shown(&app, &view);
        assert_eq!(page, SettingsPage::TextEditing);
        assert!(pages.is_empty());

        // Cleared: every page again, on the page last shown.
        search(&mut app, &view, "");
        let (page, pages) = shown(&app, &view);
        assert_eq!(page, SettingsPage::TextEditing);
        assert_eq!(pages.len(), enum_iterator::cardinality::<SettingsPage>());
    });
}

#[test]
fn up_and_down_step_through_the_pages_shown() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        crate::settings_pages::tests::initialize_app(&mut app, &dir.path().join("settings.toml"));
        let view = add_view(&mut app);
        let step = |app: &mut App, forward| {
            view.update(app, |view, ctx| {
                view.handle_action(&SettingsViewAction::StepPage(forward), ctx)
            });
            view.read(app, |view, _| view.page)
        };
        assert_eq!(step(&mut app, false), SettingsPage::Appearance);
        assert_eq!(step(&mut app, true), SettingsPage::Chats);
        assert_eq!(step(&mut app, true), SettingsPage::Notifications);

        // "icon" is on Notifications (the badge's dock icon) and Window (the tray icon): the
        // page stays, and the steps go through those two only.
        search(&mut app, &view, "icon");
        assert_eq!(
            view.read(&app, |view, _| view.page),
            SettingsPage::Notifications
        );
        assert_eq!(step(&mut app, true), SettingsPage::Window);
        assert_eq!(step(&mut app, true), SettingsPage::Window);
        assert_eq!(step(&mut app, false), SettingsPage::Notifications);

        // "tray" is on Window only: that page is shown.
        search(&mut app, &view, "tray");
        assert_eq!(view.read(&app, |view, _| view.page), SettingsPage::Window);
    });
}

#[test]
fn a_dropdown_chooses_an_option_and_closes() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        crate::settings_pages::tests::initialize_app(&mut app, &dir.path().join("settings.toml"));
        let view = add_view(&mut app);
        view.update(&mut app, |view, ctx| {
            view.handle_action(
                &SettingsViewAction::OpenDropdown(SettingKey::CursorType),
                ctx,
            )
        });
        let open = view.read(&app, |view, _| {
            view.dropdown
                .as_ref()
                .map(|open| (open.key, open.states.len()))
        });
        assert_eq!(open, Some((SettingKey::CursorType, 3)));
        view.update(&mut app, |view, ctx| {
            view.handle_action(
                &SettingsViewAction::Change(SettingKey::CursorType, Change::Choose(1)),
                ctx,
            )
        });
        assert!(view.read(&app, |view, _| view.dropdown.is_none()));
        let cursor = app.read(|app| *EditorSettings::as_ref(app).cursor_display_type.value());
        assert_eq!(cursor, ml_editor::CursorDisplayType::Block);
    });
}

#[test]
fn counts_have_thousands_separators() {
    assert_eq!(super::thousands(7), "7");
    assert_eq!(super::thousands(999), "999");
    assert_eq!(super::thousands(1234), "1,234");
    assert_eq!(super::thousands(1_234_567), "1,234,567");
}
