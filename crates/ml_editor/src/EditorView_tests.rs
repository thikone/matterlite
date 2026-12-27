// SPDX-License-Identifier: AGPL-3.0-only

use warpui::platform::WindowStyle;
use warpui::{App, ViewHandle};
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

fn add_editor(
    app: &mut App,
    build: impl FnOnce(&mut ViewContext<EditorView>) -> EditorView,
) -> ViewHandle<EditorView> {
    app.add_window(WindowStyle::NotStealFocus, build).1
}

/// Records the editor's enter events.
#[derive(Default)]
struct EnterEvents(Vec<&'static str>);

impl Entity for EnterEvents {
    type Event = ();
}

fn record_enter_events(app: &mut App, editor: &ViewHandle<EditorView>) -> ModelHandle<EnterEvents> {
    app.add_model(|ctx| {
        ctx.subscribe_to_view(editor, |events: &mut EnterEvents, _, event, _| {
            let name = match event {
                Event::Enter => "enter",
                Event::ShiftEnter => "shift-enter",
                _ => return,
            };
            events.0.push(name);
        });
        EnterEvents::default()
    })
}

#[test]
fn test_single_line_editor_inserts_text() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });

        editor.update(&mut app, |editor, ctx| {
            assert!(editor.is_single_line());
            assert!(editor.is_empty(ctx));
            editor.user_insert("hello", ctx);
            editor.user_insert(" world", ctx);
        });

        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "hello world");
            assert!(editor.single_cursor_at_buffer_end(ctx));
        });
    });
}

#[test]
fn test_single_line_editor_emits_enter_instead_of_inserting_newlines() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });
        let events = record_enter_events(&mut app, &editor);

        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("query", ctx);
            editor.enter(ctx);
            editor.shift_enter(ctx);
            editor.newline(ctx);
        });

        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "query");
        });
        events.read(&app, |events, _| {
            assert_eq!(events.0, ["enter", "shift-enter", "shift-enter"]);
        });
    });
}

#[test]
fn test_multi_line_editor_inserts_newlines() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| EditorView::new(Default::default(), ctx));
        let events = record_enter_events(&mut app, &editor);

        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("first", ctx);
            editor.shift_enter(ctx);
            editor.user_insert("second", ctx);
            editor.enter(ctx);
        });

        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "first\nsecond");
            assert!(editor.single_cursor_on_last_line(ctx));
            assert!(!editor.single_cursor_on_first_line(ctx));
        });
        events.read(&app, |events, _| assert_eq!(events.0, ["enter"]));
    });
}

#[test]
fn test_undo_and_redo() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });

        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("abc", ctx);
            editor.select_all(ctx);
            editor.backspace(ctx);
        });
        editor.read(&app, |editor, ctx| assert!(editor.is_empty(ctx)));

        editor.update(&mut app, |editor, ctx| editor.undo(ctx));
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "abc")
        });

        editor.update(&mut app, |editor, ctx| editor.redo(ctx));
        editor.read(&app, |editor, ctx| assert!(editor.is_empty(ctx)));
    });
}

#[test]
fn test_word_deletion_and_cursor_movement() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });

        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("one two three", ctx);
            editor.delete_word_left(ctx);
        });
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "one two ")
        });

        editor.update(&mut app, |editor, ctx| {
            editor.move_to_line_start(ctx);
            editor.user_insert(">", ctx);
        });
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), ">one two ")
        });
    });
}

#[test]
fn test_input_restrictions() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let limited = add_editor(&mut app, |ctx| {
            EditorView::single_line(
                SingleLineEditorOptions {
                    max_buffer_len: Some(5),
                    ..Default::default()
                },
                ctx,
            )
        });
        let numeric = add_editor(&mut app, |ctx| {
            EditorView::single_line(
                SingleLineEditorOptions {
                    valid_input_type: ValidInputType::PositiveInteger,
                    ..Default::default()
                },
                ctx,
            )
        });

        limited.update(&mut app, |editor, ctx| {
            editor.user_insert("12345", ctx);
            editor.user_insert("6", ctx);
        });
        limited.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "12345")
        });

        numeric.update(&mut app, |editor, ctx| {
            editor.user_insert("42", ctx);
            editor.user_insert("x", ctx);
        });
        numeric.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "42")
        });
    });
}

#[test]
fn test_placeholder_and_buffer_text() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });

        editor.update(&mut app, |editor, ctx| {
            editor.set_placeholder_text("Search", ctx);
            assert!(editor.placeholder_text_exists());

            editor.set_buffer_text("preset", ctx);
            assert_eq!(editor.buffer_text(ctx), "preset");

            editor.clear_buffer(ctx);
            assert!(editor.is_empty(ctx));
        });
    });
}

#[test]
fn text_and_keys_from_another_view_act_as_if_typed_here() {
    // ReportedIssues.md COMP-002: typing in the chat goes to its composer
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let (window, editor) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });
        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("hello world", ctx);
            // the cursor kept where it was: after "hello"
            editor.select_ranges_by_byte_offset([ByteOffset::from(5)..ByteOffset::from(5)], ctx);
            editor.type_text(",", ctx);
        });
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "hello, world");
        });
        // a shortcut of the field, sent to it without the keyboard: select all, then text
        let select_all = if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        };
        let keystroke = warpui::keymap::Keystroke::parse(select_all).unwrap();
        let handled = app
            .dispatch_keystroke(window, &[editor.id()], &keystroke, false)
            .unwrap();
        assert!(handled);
        editor.update(&mut app, |editor, ctx| editor.type_text("bye", ctx));
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "bye");
        });
    });
}

/// The text menu's items, in groups.
fn menu_items(editor: &EditorView) -> Vec<Vec<TextMenuItem>> {
    editor
        .text_menu()
        .map(|menu| menu.items().to_vec())
        .unwrap_or_default()
}

/// A right-click over the text at `column` of the first line.
fn right_click(app: &mut App, editor: &ViewHandle<EditorView>, column: u32) {
    editor.update(app, |editor, ctx| {
        editor.handle_action(
            &EditorAction::OpenMenu {
                at: Vector2F::zero(),
                point: DisplayPoint::new(0, column),
            },
            ctx,
        )
    });
}

#[test]
fn a_right_click_offers_what_can_be_done_with_the_text() {
    // ReportedIssues.md COMP-001
    use TextMenuItem::*;
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });
        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("hello world", ctx);
            ctx.clipboard()
                .write(ClipboardContent::plain_text("x".to_owned()));
            editor.select_ranges_by_byte_offset([ByteOffset::from(0)..ByteOffset::from(5)], ctx);
        });
        // over the selected "hello": the selection stays
        right_click(&mut app, &editor, 2);
        editor.update(&mut app, |editor, ctx| {
            assert_eq!(editor.selected_text(ctx), "hello");
            assert_eq!(
                menu_items(editor),
                vec![vec![Cut, Copy, Paste], vec![SelectAll]]
            );
            // Copy puts the selection on the clipboard and closes the menu
            editor.handle_action(&EditorAction::Menu(Copy), ctx);
            assert_eq!(ctx.clipboard().read().plain_text, "hello");
            assert!(editor.text_menu().is_none());
        });
        // outside the selection: the cursor moves there, so only Paste and Select all
        right_click(&mut app, &editor, 8);
        editor.update(&mut app, |editor, ctx| {
            assert_eq!(editor.selected_text(ctx), "");
            assert_eq!(menu_items(editor), vec![vec![Paste], vec![SelectAll]]);
            editor.handle_action(&EditorAction::Menu(Paste), ctx);
        });
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "hello wohellorld");
        });
    });
}

#[test]
fn a_read_only_text_offers_only_copy_and_select_all() {
    use TextMenuItem::*;
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });
        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("hello", ctx);
            editor.set_interaction_state(InteractionState::Selectable, ctx);
            ctx.clipboard()
                .write(ClipboardContent::plain_text("x".to_owned()));
        });
        right_click(&mut app, &editor, 1);
        editor.update(&mut app, |editor, ctx| {
            assert_eq!(menu_items(editor), vec![vec![SelectAll]]);
            editor.handle_action(&EditorAction::Menu(SelectAll), ctx);
        });
        right_click(&mut app, &editor, 1);
        editor.read(&app, |editor, _| {
            assert_eq!(menu_items(editor), vec![vec![Copy], vec![SelectAll]]);
        });
    });
}

#[test]
fn copied_files_can_be_pasted_where_the_parent_takes_the_paste() {
    // the composer attaches pasted images and files
    use TextMenuItem::*;
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let files = ClipboardContent {
            paths: Some(vec!["notes.txt".to_owned()]),
            ..Default::default()
        };
        let field = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });
        let composer = add_editor(&mut app, |ctx| {
            let options = EditorOptions {
                delegate_paste_handling: true,
                ..Default::default()
            };
            EditorView::new(options, ctx)
        });
        app.update(|ctx| ctx.clipboard().write(files));
        right_click(&mut app, &field, 0);
        field.read(&app, |editor, _| {
            assert_eq!(menu_items(editor), vec![vec![SelectAll]]);
        });
        right_click(&mut app, &composer, 0);
        composer.read(&app, |editor, _| {
            assert_eq!(menu_items(editor), vec![vec![Paste], vec![SelectAll]]);
        });
    });
}

#[test]
fn esc_closes_the_text_menu_and_goes_no_further() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| {
            EditorView::single_line(Default::default(), ctx)
        });
        let escapes = app.add_model(|ctx| {
            ctx.subscribe_to_view(&editor, |count: &mut EscapeCount, _, event, _| {
                if let Event::Escape = event {
                    count.0 += 1;
                }
            });
            EscapeCount::default()
        });
        right_click(&mut app, &editor, 0);
        editor.update(&mut app, |editor, ctx| {
            assert!(editor.text_menu().is_some());
            editor.handle_action(&EditorAction::Escape, ctx);
            assert!(editor.text_menu().is_none());
        });
        escapes.read(&app, |count, _| assert_eq!(count.0, 0));
        editor.update(&mut app, |editor, ctx| {
            editor.handle_action(&EditorAction::Escape, ctx)
        });
        escapes.read(&app, |count, _| assert_eq!(count.0, 1));
    });
}

/// Counts the editor's Escape events.
#[derive(Default)]
struct EscapeCount(usize);

impl Entity for EscapeCount {
    type Event = ();
}

#[test]
fn formatting_changes_the_selection_in_place_as_one_undo_step() {
    // ReportedIssues.md COMP-003: the message editors' formatting keys and bar
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| EditorView::new(Default::default(), ctx));
        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("see docs", ctx);
            editor.select_ranges_by_byte_offset([ByteOffset::from(4)..ByteOffset::from(8)], ctx);
        });
        editor.update(&mut app, |editor, ctx| {
            editor.handle_action(&EditorAction::Format(MarkdownMode::Link), ctx)
        });
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "see [docs](url)");
            // the placeholder, to type the address over
            assert_eq!(editor.selected_text(ctx), "url");
        });
        editor.update(&mut app, |editor, ctx| {
            editor.handle_action(&EditorAction::Undo, ctx)
        });
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "see docs");
        });
    });
}

#[test]
fn an_emoji_goes_in_place_of_the_selection_with_the_webapps_spaces() {
    // ReportedIssues.md COMP-003: the composer's emoji button
    assert_eq!(spaced_word(None, "\u{1F44D}"), "\u{1F44D} ");
    assert_eq!(spaced_word(Some(' '), ":party:"), ":party: ");
    assert_eq!(spaced_word(Some('\n'), ":party:"), ":party: ");
    assert_eq!(spaced_word(Some('o'), ":party:"), " :party: ");
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = add_editor(&mut app, |ctx| EditorView::new(Default::default(), ctx));
        editor.update(&mut app, |editor, ctx| {
            editor.user_insert("good work", ctx);
            editor.select_ranges_by_byte_offset([ByteOffset::from(4)..ByteOffset::from(9)], ctx);
        });
        editor.update(&mut app, |editor, ctx| {
            editor.insert_spaced("\u{1F44D}", ctx)
        });
        editor.update(&mut app, |editor, ctx| editor.user_insert("!", ctx));
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "good \u{1F44D} !");
        });
        editor.update(&mut app, |editor, ctx| {
            editor.handle_action(&EditorAction::Undo, ctx)
        });
        editor.update(&mut app, |editor, ctx| {
            editor.handle_action(&EditorAction::Undo, ctx)
        });
        editor.read(&app, |editor, ctx| {
            assert_eq!(editor.buffer_text(ctx), "good work");
        });
    });
}
