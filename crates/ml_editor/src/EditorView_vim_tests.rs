// SPDX-License-Identifier: AGPL-3.0-only

//! Vim mode in a multi-line editor (the composers, M6 step 12b).

use warpui::platform::WindowStyle;
use warpui::{App, ModelHandle, ViewHandle};
use warpui_extras::user_preferences::in_memory::InMemoryPreferences;

use super::*;

fn initialize_app(app: &mut App) {
    app.add_singleton_model(|_| {
        settings::PublicPreferences::new(Box::<InMemoryPreferences>::default())
    });
    app.add_singleton_model(|_| {
        settings::PrivatePreferences::new(Box::<InMemoryPreferences>::default())
    });
    app.add_singleton_model(|_| settings::SettingsManager::default());
    app.add_singleton_model(|_| Appearance::mock());
    app.update(init);
}

fn set_vim_mode(app: &mut App, on: bool) {
    app.update(|ctx| {
        VimSettings::handle(ctx).update(ctx, |settings, ctx| {
            settings.vim_mode.set_value(on, ctx).unwrap();
        })
    });
}

/// A message editor as the composers make it: multi-line, Enter emitted, Vim supported.
fn composer(app: &mut App, supports_vim_mode: bool) -> ViewHandle<EditorView> {
    app.add_window(WindowStyle::NotStealFocus, move |ctx| {
        EditorView::new(
            EditorOptions {
                supports_vim_mode,
                enter_settings: EnterSettings {
                    enter: EnterAction::Emit,
                    ..Default::default()
                },
                ..Default::default()
            },
            ctx,
        )
    })
    .1
}

fn act(app: &mut App, editor: &ViewHandle<EditorView>, action: EditorAction) {
    editor.update(app, |editor, ctx| editor.handle_action(&action, ctx));
}

fn keys(app: &mut App, editor: &ViewHandle<EditorView>, keys: &str) {
    act(
        app,
        editor,
        EditorAction::VimUserInsert(UserInput::new(keys)),
    );
}

fn text(app: &App, editor: &ViewHandle<EditorView>) -> String {
    editor.read(app, |editor, ctx| editor.buffer_text(ctx))
}

fn label(app: &App, editor: &ViewHandle<EditorView>) -> Option<String> {
    editor.read(app, |editor, ctx| editor.vim_status_label(ctx))
}

/// The events the parent sees.
#[derive(Default)]
struct Seen(Vec<String>);

impl Entity for Seen {
    type Event = ();
}

fn record(app: &mut App, editor: &ViewHandle<EditorView>) -> ModelHandle<Seen> {
    app.add_model(|ctx| {
        ctx.subscribe_to_view(editor, |seen: &mut Seen, _, event, _| {
            let name = match event {
                Event::Enter => "enter".to_owned(),
                Event::Escape => "escape".to_owned(),
                Event::Search { term, .. } => format!("search {term:?}"),
                Event::ExCommand => "ex".to_owned(),
                Event::Navigate(NavigationKey::Up) => "up".to_owned(),
                _ => return,
            };
            seen.0.push(name);
        });
        Seen::default()
    })
}

fn seen(app: &App, seen: &ModelHandle<Seen>) -> Vec<String> {
    seen.read(app, |seen, _| seen.0.clone())
}

#[test]
fn the_composer_types_in_insert_mode_and_edits_in_normal_mode() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        set_vim_mode(&mut app, true);
        let editor = composer(&mut app, true);

        // Insert mode first: typing types.
        keys(&mut app, &editor, "hello world");
        assert_eq!(text(&app, &editor), "hello world");
        assert_eq!(label(&app, &editor), None);

        // Esc: Normal mode; the badge says so.
        act(&mut app, &editor, EditorAction::Escape);
        assert_eq!(label(&app, &editor).as_deref(), Some("NORMAL"));

        // `0dw`: the first word goes; a pending operator shows.
        keys(&mut app, &editor, "0d");
        assert_eq!(label(&app, &editor).as_deref(), Some("NORMAL d"));
        keys(&mut app, &editor, "w");
        assert_eq!(text(&app, &editor), "world");

        // `A`: append, back in Insert mode.
        keys(&mut app, &editor, "A!");
        assert_eq!(text(&app, &editor), "world!");
        assert_eq!(label(&app, &editor), None);
    });
}

#[test]
fn esc_and_enter_follow_the_composer_rules() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        set_vim_mode(&mut app, true);
        let editor = composer(&mut app, true);
        let events = record(&mut app, &editor);

        keys(&mut app, &editor, "hi");
        // Esc in Insert mode only leaves Insert mode.
        act(&mut app, &editor, EditorAction::Escape);
        assert!(seen(&app, &events).is_empty());
        // Enter in Normal mode doesn't send.
        act(&mut app, &editor, EditorAction::Enter);
        assert!(seen(&app, &events).is_empty());
        // Esc in Normal mode with nothing pending is the editor's Esc (the chat's action).
        act(&mut app, &editor, EditorAction::Escape);
        assert_eq!(seen(&app, &events), ["escape"]);

        // Enter in Insert mode sends, and the next message starts in Insert mode.
        keys(&mut app, &editor, "a");
        act(&mut app, &editor, EditorAction::Enter);
        assert_eq!(seen(&app, &events), ["escape", "enter"]);
        assert_eq!(label(&app, &editor), None);
    });
}

#[test]
fn search_and_ex_commands_go_to_the_parent() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        set_vim_mode(&mut app, true);
        let editor = composer(&mut app, true);
        let events = record(&mut app, &editor);

        keys(&mut app, &editor, "deploy today");
        act(&mut app, &editor, EditorAction::Escape);
        keys(&mut app, &editor, "0*");
        keys(&mut app, &editor, "/");
        keys(&mut app, &editor, ":");
        assert_eq!(
            seen(&app, &events),
            ["search Some(\"deploy\")", "search None", "ex"]
        );
    });
}

#[test]
fn vim_needs_the_setting_and_the_editors_opt_in() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let opted_in = composer(&mut app, true);
        let plain = composer(&mut app, false);

        // Setting off: no Vim anywhere.
        opted_in.read(&app, |editor, ctx| assert!(editor.vim_mode(ctx).is_none()));

        set_vim_mode(&mut app, true);
        opted_in.read(&app, |editor, ctx| {
            assert!(editor.vim_mode(ctx).is_some());
            assert!(editor.keymap_context(ctx).set.contains("Vim"));
        });
        plain.read(&app, |editor, ctx| {
            assert!(editor.vim_mode(ctx).is_none());
            assert!(!editor.keymap_context(ctx).set.contains("Vim"));
        });
    });
}

#[test]
fn k_in_an_empty_composer_goes_up_like_the_arrow() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        set_vim_mode(&mut app, true);
        let editor = composer(&mut app, true);
        // The composer lets ↑ out while it is empty (to edit my last post).
        editor.update(&mut app, |editor, _| {
            editor
                .set_propagate_vertical_navigation_keys(PropagateAndNoOpNavigationKeys::AtBoundary)
        });
        let events = record(&mut app, &editor);

        act(&mut app, &editor, EditorAction::Escape);
        keys(&mut app, &editor, "k");
        assert_eq!(seen(&app, &events), ["up"]);
    });
}
