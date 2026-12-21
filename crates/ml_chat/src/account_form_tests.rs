// SPDX-License-Identifier: AGPL-3.0-only

use std::cell::RefCell;
use std::rc::Rc;

use ml_editor::EditorAction;
use warpui::App;
use warpui::platform::WindowStyle;

use super::*;

#[test]
fn enter_moves_to_the_next_field_then_submits() {
    App::test((), |mut app| async move {
        let dir = tempfile::tempdir().unwrap();
        crate::settings_pages::tests::initialize_app(&mut app, &dir.path().join("settings.toml"));
        app.add_singleton_model(|_| Appearance::mock());
        let form = app
            .add_window(WindowStyle::NotStealFocus, |ctx| {
                AccountForm::new(
                    "Change your email",
                    "",
                    "Change email",
                    vec![
                        Field::text("New email", "a@b.c"),
                        Field::password("Password"),
                    ],
                    ctx,
                )
            })
            .1;
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        app.update(|ctx| {
            ctx.subscribe_to_view(&form, move |_, event, _| {
                seen.borrow_mut().push(event.clone())
            })
        });
        let fields = form.read(&app, |form, _| form.fields.clone());
        fields[1].update(&mut app, |editor, ctx| {
            editor.system_reset_buffer_text("secret", ctx)
        });
        // Enter in the first field: the second gets the keyboard, nothing is sent.
        fields[0].update(&mut app, |editor, ctx| {
            editor.handle_action(&EditorAction::Enter, ctx)
        });
        assert!(events.borrow().is_empty());
        assert!(fields[1].read(&app, |editor, _| editor.is_focused()));
        // Enter in the last: the texts go.
        fields[1].update(&mut app, |editor, ctx| {
            editor.handle_action(&EditorAction::Enter, ctx)
        });
        assert_eq!(
            *events.borrow(),
            [AccountFormEvent::Submit(vec![
                "a@b.c".to_owned(),
                "secret".to_owned()
            ])]
        );
        form.update(&mut app, |form, ctx| {
            form.handle_action(&AccountFormAction::Cancel, ctx)
        });
        assert_eq!(events.borrow().last(), Some(&AccountFormEvent::Cancel));
    });
}
