// SPDX-License-Identifier: AGPL-3.0-only

use std::fs;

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
    // The find bar's text field.
    app.update(ml_editor::init);
    app.update(init);
}

fn open(app: &mut App, path: &Path) -> ViewHandle<FileView> {
    let path = path.to_path_buf();
    app.add_window(WindowStyle::NotStealFocus, move |ctx| {
        FileView::new(path, ctx)
    })
    .1
}

#[test]
fn markdown_toggles_between_rendered_and_raw() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.md");
        fs::write(&path, "# Notes\n\n**bold**\n").unwrap();
        let view = open(&mut app, &path);

        view.read(&app, |view, ctx| {
            assert_eq!(view.kind(), FileViewKind::Markdown);
            assert!(!view.is_showing_raw());
            let model = view.active_model().unwrap().as_ref(ctx);
            assert_eq!(model.format(), DocumentFormat::Markdown);
        });

        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::ToggleRaw, ctx)
        });
        view.read(&app, |view, ctx| {
            assert!(view.is_showing_raw());
            let model = view.active_model().unwrap().as_ref(ctx);
            assert_eq!(model.format(), DocumentFormat::PlainText);
            // The source, markup included.
            assert_eq!(model.text(ctx), "# Notes\n\n**bold**\n");
        });

        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::ToggleRaw, ctx)
        });
        view.read(&app, |view, _| assert!(!view.is_showing_raw()));
    });
}

#[test]
fn code_files_are_plain_text_and_ignore_the_raw_toggle() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.rs");
        fs::write(&path, "fn main() {}\n").unwrap();
        let view = open(&mut app, &path);

        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::ToggleRaw, ctx);
            view.handle_action(&FileViewAction::Page { down: true }, ctx);
            view.handle_action(&FileViewAction::Scroll(Pixels::new(-40.)), ctx);
        });
        view.read(&app, |view, ctx| {
            assert_eq!(view.kind(), FileViewKind::Code);
            assert!(!view.is_showing_raw());
            let model = view.active_model().unwrap().as_ref(ctx);
            assert_eq!(model.format(), DocumentFormat::PlainText);
            assert!(model.has_highlighting(ctx));
        });
    });
}

#[test]
fn files_that_are_not_text_get_a_placeholder() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("dump.dat");
        fs::write(&binary, [0u8, 1, 2, 255]).unwrap();
        let image = dir.path().join("photo.png");
        fs::write(&image, [137u8, 80, 78, 71]).unwrap();

        for (path, kind) in [
            (binary, FileViewKind::External),
            (image, FileViewKind::Image),
            (dir.path().join("missing.dat"), FileViewKind::External),
        ] {
            let view = open(&mut app, &path);
            view.read(&app, |view, _| {
                assert_eq!(view.kind(), kind);
                assert!(view.active_model().is_none());
            });
        }
    });
}

fn set_vim_mode(app: &mut App, on: bool) {
    app.update(|ctx| {
        VimSettings::handle(ctx).update(ctx, |settings, ctx| {
            settings.vim_mode.set_value(on, ctx).unwrap();
        })
    });
}

/// A code file open for editing.
fn edit_code(app: &mut App, dir: &Path, text: &str) -> ViewHandle<FileView> {
    let path = dir.join("notes.txt");
    fs::write(&path, text).unwrap();
    let view = open(app, &path);
    view.update(app, |view, ctx| {
        view.handle_action(&FileViewAction::Edit, ctx)
    });
    view
}

fn typed(app: &mut App, view: &ViewHandle<FileView>, keys: &str) {
    view.update(app, |view, ctx| {
        view.handle_action(&FileViewAction::VimTyped(keys.to_owned()), ctx)
    });
}

fn key(app: &mut App, view: &ViewHandle<FileView>, keystroke: &'static str) {
    view.update(app, |view, ctx| {
        view.handle_action(&FileViewAction::VimKey(keystroke), ctx)
    });
}

fn text(app: &App, view: &ViewHandle<FileView>) -> String {
    view.read(app, |view, ctx| view.text(ctx).unwrap())
}

fn mode(app: &App, view: &ViewHandle<FileView>) -> Option<VimMode> {
    view.read(app, |view, ctx| view.vim_mode(ctx))
}

#[test]
fn vim_editing_starts_in_normal_mode_and_takes_vim_commands() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        set_vim_mode(&mut app, true);
        let dir = tempfile::tempdir().unwrap();
        let view = edit_code(
            &mut app,
            dir.path(),
            "one
two
three
",
        );

        assert_eq!(mode(&app, &view), Some(VimMode::Normal));
        view.read(&app, |view, ctx| {
            let context = view.keymap_context(ctx);
            assert!(context.set.contains(VIM) && context.set.contains(VIM_NORMAL));
        });

        typed(&mut app, &view, "dd");
        assert_eq!(
            text(&app, &view),
            "two
three
"
        );
        view.read(&app, |view, ctx| assert!(view.is_edited(ctx)));

        typed(&mut app, &view, "u");
        assert_eq!(
            text(&app, &view),
            "one
two
three
"
        );

        // Yank the first line and put it below; delete a word on the last.
        typed(&mut app, &view, "ggyyp");
        assert_eq!(
            text(&app, &view),
            "one
one
two
three
"
        );
        // `G` lands on the empty line after the final newline (as in Warp), so `k` first.
        typed(&mut app, &view, "Gkdw");
        assert!(!text(&app, &view).contains("three"));
    });
}

#[test]
fn vim_insert_visual_and_back_to_normal() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        set_vim_mode(&mut app, true);
        let dir = tempfile::tempdir().unwrap();
        let view = edit_code(
            &mut app,
            dir.path(),
            "alpha
beta
gamma
",
        );

        typed(&mut app, &view, "A");
        assert_eq!(mode(&app, &view), Some(VimMode::Insert));
        typed(&mut app, &view, "!");
        key(&mut app, &view, "escape");
        assert_eq!(mode(&app, &view), Some(VimMode::Normal));
        assert_eq!(
            text(&app, &view),
            "alpha!
beta
gamma
"
        );

        // Two lines in Visual line mode, deleted.
        typed(&mut app, &view, "Vj");
        assert!(matches!(mode(&app, &view), Some(VimMode::Visual(_))));
        typed(&mut app, &view, "d");
        assert_eq!(mode(&app, &view), Some(VimMode::Normal));
        assert_eq!(
            text(&app, &view),
            "gamma
"
        );

        // A new line below, typed into.
        typed(&mut app, &view, "onew");
        key(&mut app, &view, "escape");
        assert_eq!(
            text(&app, &view),
            "gamma
new
"
        );
    });
}

#[test]
fn without_vim_mode_keys_are_plain_editing() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let view = edit_code(
            &mut app,
            dir.path(),
            "one
",
        );

        assert_eq!(mode(&app, &view), None);
        view.read(&app, |view, ctx| {
            assert!(!view.keymap_context(ctx).set.contains(VIM));
        });
        // The element sends typed text as plain typing then.
        let weak = view.downgrade();
        app.read(|ctx| {
            assert!(FileViewAction::vim_user_typed("x".into(), &weak, ctx).is_none());
            assert!(FileViewAction::user_typed("x".into(), &weak, ctx).is_some());
        });

        // Turned on while editing: Vim's keys from then on (Insert until Esc).
        set_vim_mode(&mut app, true);
        assert!(mode(&app, &view).is_some());
    });
}

fn cursor(app: &App, view: &ViewHandle<FileView>) -> usize {
    view.read(app, |view, ctx| {
        view.active_model()
            .unwrap()
            .as_ref(ctx)
            .selection_head(ctx)
            .as_usize()
    })
}

#[test]
fn vim_search_moves_the_cursor_from_match_to_match() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        set_vim_mode(&mut app, true);
        let dir = tempfile::tempdir().unwrap();
        let view = edit_code(&mut app, dir.path(), "one\ngreet a\ngreet b\n");

        typed(&mut app, &view, "/");
        let bar = view.read(&app, |view, _| view.find.as_ref().unwrap().bar.clone());
        bar.update(&mut app, |bar, ctx| bar.set_query("greet", ctx));
        for _ in 0..100 {
            let count = view.read(&app, |view, ctx| {
                view.find
                    .as_ref()
                    .unwrap()
                    .searcher
                    .as_ref(ctx)
                    .match_count()
            });
            if count == 2 {
                break;
            }
            warpui::r#async::Timer::after(std::time::Duration::from_millis(10)).await;
        }
        let selected = |app: &App| {
            view.read(app, |view, ctx| {
                view.find
                    .as_ref()
                    .unwrap()
                    .searcher
                    .as_ref(ctx)
                    .selected_match_range()
            })
        };
        let first = selected(&app).unwrap();

        // Enter in the find bar: the cursor on the match, back in the text. (Cursor offsets
        // are one less than the searcher's buffer offsets.)
        bar.update(&mut app, |bar, ctx| bar.focus(ctx));
        // Typed text reaches the text's element too; with the bar focused it isn't taken.
        let weak = view.downgrade();
        app.read(|ctx| {
            assert!(FileViewAction::vim_user_typed("x".into(), &weak, ctx).is_none());
            assert!(FileViewAction::user_typed("x".into(), &weak, ctx).is_none());
        });
        bar.update(&mut app, |_, ctx| ctx.emit(SearchBarEvent::Submit));
        assert!(view.read(&app, |_, ctx| view.is_focused(ctx)));
        assert_eq!(cursor(&app, &view) + 1, first.start.as_usize());

        // `n`: the next match.
        typed(&mut app, &view, "n");
        let second = selected(&app).unwrap();
        assert!(second.start > first.start);
        assert_eq!(cursor(&app, &view) + 1, second.start.as_usize());
        // Nothing was typed into the text.
        view.read(&app, |view, ctx| assert!(!view.is_edited(ctx)));
    });
}

#[test]
fn code_wraps_when_soft_wrap_is_on() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.rs");
        fs::write(&path, "fn main() {}\n").unwrap();
        let view = open(&mut app, &path);
        let wraps = |app: &App| {
            app.read(|ctx| {
                let model = view.as_ref(ctx).active_model().unwrap().clone();
                model.as_ref(ctx).wraps(ctx)
            })
        };
        assert!(!wraps(&app));
        app.update(|ctx| {
            FileViewSettings::handle(ctx).update(ctx, |settings, ctx| {
                settings.soft_wrap.set_value(true, ctx).unwrap();
            })
        });
        assert!(wraps(&app));
        // A file opened later wraps from the start.
        let other = dir.path().join("notes.txt");
        fs::write(&other, "text\n").unwrap();
        let later = open(&mut app, &other);
        app.read(|ctx| {
            let model = later.as_ref(ctx).active_model().unwrap().clone();
            assert!(model.as_ref(ctx).wraps(ctx));
        });
    });
}

#[test]
fn in_the_panel_the_header_buttons_ask_the_host() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        fs::write(&path, "text\n").unwrap();
        let view = open(&mut app, &path);
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        app.update(|ctx| {
            ctx.subscribe_to_view(&view, move |_, event, _| {
                seen.borrow_mut().push(event.clone());
            });
        });
        view.update(&mut app, |view, ctx| {
            view.set_in_panel(true, ctx);
            assert!(view.is_in_panel());
            view.handle_action(&FileViewAction::OpenInTab, ctx);
            view.handle_action(&FileViewAction::ClosePanel, ctx);
        });
        assert_eq!(
            *events.borrow(),
            [FileViewEvent::OpenInTab, FileViewEvent::ClosePanel]
        );
    });
}

#[test]
fn escape_asks_the_host_to_close_the_file_outside_vim() {
    // ReportedIssues.md FILE-001: Esc typed a character into the editor
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        fs::write(&path, "text\n").unwrap();
        let (window, view) = app.add_window(WindowStyle::NotStealFocus, move |ctx| {
            FileView::new(path, ctx)
        });
        let closes = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = closes.clone();
        app.update(|ctx| {
            ctx.subscribe_to_view(&view, move |_, event, _| {
                if *event == FileViewEvent::Close {
                    seen.set(seen.get() + 1);
                }
            });
        });
        let escape = |app: &mut App| {
            let keystroke = Keystroke::parse("escape").unwrap();
            app.dispatch_keystroke(window, &[view.id()], &keystroke, false)
                .unwrap()
        };
        // viewing, then editing
        assert!(escape(&mut app));
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::Edit, ctx)
        });
        assert!(escape(&mut app));
        assert_eq!(closes.get(), 2);
        assert_eq!(text(&app, &view), "text\n");
        // in Vim, Esc stays Vim's and Normal mode does nothing with it
        set_vim_mode(&mut app, true);
        escape(&mut app);
        assert_eq!(closes.get(), 2);
        assert_eq!(mode(&app, &view), Some(VimMode::Normal));
        assert_eq!(text(&app, &view), "text\n");
    });
}

#[test]
fn a_new_text_file_is_renamed_in_the_header_while_editing() {
    // ReportedIssues.md COMP-005
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("snippet.txt");
        fs::write(&path, "").unwrap();
        let view = open(&mut app, &path);
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        app.update(|ctx| {
            ctx.subscribe_to_view(&view, move |_, event, _| {
                if let FileViewEvent::Rename(name) = event {
                    seen.borrow_mut().push(name.clone());
                }
            });
        });
        // only a renamable file, and only while editing
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::StartRename, ctx);
            assert!(view.rename.is_none());
            view.set_renamable(true, ctx);
            view.handle_action(&FileViewAction::StartRename, ctx);
            assert!(view.rename.is_none());
            view.handle_action(&FileViewAction::Edit, ctx);
            view.handle_action(&FileViewAction::StartRename, ctx);
        });
        view.read(&app, |view, ctx| {
            let field = view.rename.as_ref().unwrap().as_ref(ctx);
            assert_eq!(field.buffer_text(ctx), "snippet.txt");
            // the name up to its extension is selected
            assert_eq!(field.selected_text(ctx), "snippet");
        });
        view.update(&mut app, |view, ctx| {
            // a name that can't be a file's stays in the field with why
            view.submit_rename("a/b.txt", ctx);
            assert!(view.rename_error.is_some());
            assert!(events.borrow().is_empty());
            // the same name only closes the field
            view.submit_rename("snippet.txt", ctx);
            assert!(view.rename.is_none());
            view.handle_action(&FileViewAction::StartRename, ctx);
            view.submit_rename("notes.md", ctx);
            // the host refuses: the field stays
            view.renamed(
                Err("Another file of this message is named notes.md.".into()),
                ctx,
            );
            assert!(view.rename.is_some() && view.rename_error.is_some());
            view.renamed(Ok(dir.path().join("notes.md")), ctx);
            assert!(view.rename.is_none() && view.rename_error.is_none());
            assert_eq!(view.name(), "notes.md");
        });
        assert_eq!(*events.borrow(), ["notes.md"]);
    });
}

#[test]
fn file_names_are_checked_and_selected_up_to_the_extension() {
    for name in ["notes.txt", "a b.md", ".gitignore", "x"] {
        assert_eq!(check_file_name(name), Ok(()), "{name}");
    }
    for name in [
        "", ".", "..", "a/b", "a\\b", "a:b", "a?", "a*", "a\"b", "<a>", "a|b", "a.", "a ",
    ] {
        assert!(check_file_name(name).is_err(), "{name}");
    }
    assert_eq!(stem_len("notes.txt"), 5);
    assert_eq!(stem_len("archive.tar.gz"), 11);
    assert_eq!(stem_len(".gitignore"), 10);
    assert_eq!(stem_len("README"), 6);
}

/// A right-click over the text at buffer offset `offset`.
fn right_click(app: &mut App, view: &ViewHandle<FileView>, offset: usize) {
    view.update(app, |view, ctx| {
        view.handle_action(
            &FileViewAction::OpenMenu {
                at: Vector2F::zero(),
                offset: Some(CharOffset::from(offset)),
            },
            ctx,
        )
    });
}

fn menu_items(app: &App, view: &ViewHandle<FileView>) -> Vec<Vec<TextMenuItem>> {
    view.read(app, |view, _| {
        view.text_menu()
            .map(|menu| menu.items().to_vec())
            .unwrap_or_default()
    })
}

#[test]
fn a_right_click_offers_copy_while_viewing_and_more_while_editing() {
    // ReportedIssues.md COMP-001
    use TextMenuItem::*;
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        fs::write(&path, "hello world\n").unwrap();
        let view = open(&mut app, &path);
        app.update(|ctx| {
            ctx.clipboard()
                .write(warpui::clipboard::ClipboardContent::plain_text(
                    "x".to_owned(),
                ))
        });
        // viewing: nothing selected, then all of it
        right_click(&mut app, &view, 3);
        assert_eq!(menu_items(&app, &view), vec![vec![SelectAll]]);
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::Menu(SelectAll), ctx)
        });
        assert!(menu_items(&app, &view).is_empty());
        right_click(&mut app, &view, 3);
        assert_eq!(menu_items(&app, &view), vec![vec![Copy], vec![SelectAll]]);
        // Esc closes the menu, not the file
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::Close, ctx)
        });
        assert!(menu_items(&app, &view).is_empty());

        // editing: the cursor moves to a click outside the selection, and Paste puts text there
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::Edit, ctx);
            // a click drops the selection
            view.handle_action(&FileViewAction::SelectionStart(CharOffset::from(1)), ctx);
            view.handle_action(&FileViewAction::SelectionEnd, ctx);
        });
        right_click(&mut app, &view, 6);
        assert_eq!(menu_items(&app, &view), vec![vec![Paste], vec![SelectAll]]);
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::Menu(Paste), ctx)
        });
        assert_eq!(text(&app, &view), "hellox world\n");
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::SelectAll, ctx)
        });
        right_click(&mut app, &view, 2);
        assert_eq!(
            menu_items(&app, &view),
            vec![vec![Cut, Copy, Paste], vec![SelectAll]]
        );
        view.update(&mut app, |view, ctx| {
            view.handle_action(&FileViewAction::Menu(Cut), ctx)
        });
        assert_eq!(text(&app, &view), "");
        app.update(|ctx| assert_eq!(ctx.clipboard().read().plain_text, "hellox world\n"));
    });
}

#[test]
fn a_header_button_and_its_shortcut_act_only_while_the_button_is_shown() {
    // ReportedIssues.md UI-002
    use HeaderButton::*;
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.md");
        fs::write(&path, "# Notes\n").unwrap();
        let view = open(&mut app, &path);
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        app.update(|ctx| {
            ctx.subscribe_to_view(&view, move |_, event, _| {
                seen.borrow_mut().push(event.clone());
            });
        });
        let buttons = |app: &App| view.read(app, |view, ctx| view.header_buttons(ctx));
        let press = |app: &mut App, item: HeaderButton| {
            view.update(app, |view, ctx| {
                view.handle_action(&FileViewAction::Press(item), ctx)
            })
        };
        assert_eq!(buttons(&app), [ToggleRaw, Edit, OpenExternally, SaveAs]);
        // not shown: nothing happens
        press(&mut app, OpenInTab);
        press(&mut app, Send);
        assert!(events.borrow().is_empty());
        press(&mut app, Edit);
        assert!(view.read(&app, |view, ctx| view.is_editing(ctx)));
        assert!(!buttons(&app).contains(&Edit));
        // edited, with the host's send button: Send and Discard, no Open with app
        view.update(&mut app, |view, ctx| {
            view.set_send_button(
                Some(SendButton {
                    label: "Send as new version".to_owned(),
                    tooltip: "Upload it".to_owned(),
                }),
                ctx,
            );
            view.handle_action(&FileViewAction::Type("x".to_owned()), ctx);
        });
        let shown = buttons(&app);
        assert!(shown.contains(&Send) && shown.contains(&Discard));
        assert!(!shown.contains(&OpenExternally));
        press(&mut app, Discard);
        assert!(!buttons(&app).contains(&Discard));
        assert_eq!(text(&app, &view), "# Notes\n");
        // the panel's own buttons
        view.update(&mut app, |view, ctx| view.set_in_panel(true, ctx));
        press(&mut app, OpenInTab);
        assert_eq!(events.borrow().last(), Some(&FileViewEvent::OpenInTab));
        assert!(!events.borrow().contains(&FileViewEvent::ClosePanel));
    });
}
