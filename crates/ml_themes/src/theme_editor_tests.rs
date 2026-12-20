// SPDX-License-Identifier: AGPL-3.0-only

use warp_core::ui::theme::VerticalGradient;
use warpui::App;
use warpui::platform::WindowStyle;
use warpui_extras::user_preferences::in_memory::InMemoryPreferences;

use super::*;
use crate::settings::ThemeSettings;

#[test]
fn hsl_round_trips() {
    for color in [
        ColorU::new(0x1c, 0x58, 0xd9, 255),
        ColorU::new(255, 0, 0, 255),
        ColorU::new(0x3f, 0x43, 0x50, 255),
        ColorU::new(128, 128, 128, 255),
        ColorU::white(),
        ColorU::black(),
    ] {
        let (h, s, l) = to_hsl(color);
        assert_eq!(from_hsl(h, s, l, 255), color, "{color:?} → {h} {s} {l}");
    }
    let (h, s, l) = to_hsl(ColorU::new(255, 0, 0, 255));
    assert_eq!((h.round(), s, l), (0., 1., 0.5));
    assert_eq!(from_hsl(120., 1., 0.5, 128), ColorU::new(0, 255, 0, 128));
}

#[test]
fn colours_are_typed_as_hex_or_css() {
    assert_eq!(
        parse_color("#1c58d9"),
        Some(ColorU::new(0x1c, 0x58, 0xd9, 255))
    );
    assert_eq!(
        parse_color("1c58d9"),
        Some(ColorU::new(0x1c, 0x58, 0xd9, 255))
    );
    assert_eq!(parse_color(" #fff "), Some(ColorU::white()));
    assert_eq!(
        parse_color("#11223380"),
        Some(ColorU::new(0x11, 0x22, 0x33, 0x80))
    );
    assert_eq!(parse_color("rgb(1, 2, 3)"), Some(ColorU::new(1, 2, 3, 255)));
    assert_eq!(parse_color("#12345"), None);
    assert_eq!(parse_color("blue"), None);
    assert_eq!(hex(ColorU::new(0x11, 0x22, 0x33, 0x80)), "#11223380");
    assert_eq!(hex(ColorU::white()), "#ffffff");
}

#[test]
fn the_draft_edits_base_and_chat_colours() {
    let mut draft = ThemeDraft::new(crate::mattermost::builtin("denim"));
    assert_eq!(
        draft.base_slots(),
        vec![Slot::Background(0), Slot::Foreground, Slot::Accent(0)]
    );
    assert_eq!(draft.label(Slot::Foreground), "Text");
    assert_eq!(draft.label(Slot::Chat(0)), "Sidebar background");
    // Denim sets every chat colour.
    assert!(ThemeDraft::chat_slots().all(|slot| draft.is_set(slot)));

    let red = ColorU::new(200, 0, 0, 255);
    draft.set_color(Slot::Accent(0), red);
    assert_eq!(draft.theme.accent().into_solid(), red);
    draft.set_color(Slot::Chat(17), red);
    assert_eq!(draft.theme.chat().link, red);
    // Reset makes a chat colour derived: the link follows the accent again.
    draft.reset(Slot::Chat(17));
    assert!(!draft.is_set(Slot::Chat(17)));
    assert_eq!(draft.color(Slot::Chat(17)), red);
    // The base colours have nothing to reset to.
    draft.reset(Slot::Foreground);
    assert!(draft.is_set(Slot::Foreground));

    assert_eq!(draft.details_label(), "Lighter");
    draft.toggle_details();
    assert_eq!(draft.details_label(), "Darker");
}

#[test]
fn a_gradient_has_two_rows() {
    let mut theme = crate::default_themes::dark_theme();
    theme.set_background(Fill::VerticalGradient(VerticalGradient::new(
        ColorU::black(),
        ColorU::white(),
    )));
    let mut draft = ThemeDraft::new(theme);
    assert_eq!(
        draft.base_slots()[..2],
        [Slot::Background(0), Slot::Background(1)]
    );
    assert_eq!(draft.label(Slot::Background(1)), "Background (bottom)");
    draft.set_color(Slot::Background(1), ColorU::new(1, 2, 3, 255));
    assert_eq!(
        draft.theme.background().stops(),
        vec![ColorU::black(), ColorU::new(1, 2, 3, 255)]
    );
}

fn initialize_app(app: &mut App) {
    app.add_singleton_model(|_| {
        settings::PublicPreferences::new(Box::<InMemoryPreferences>::default())
    });
    app.add_singleton_model(|_| {
        settings::PrivatePreferences::new(Box::<InMemoryPreferences>::default())
    });
    app.add_singleton_model(|_| settings::SettingsManager::default());
    app.update(ThemeSettings::register);
    app.add_singleton_model(|_| Appearance::mock());
    app.add_singleton_model(|ctx| AppearanceManager::new(WarpThemeConfig::new(), ctx));
    app.update(ml_editor::init);
    app.update(init);
}

fn shown_theme(app: &App) -> Option<String> {
    Appearance::handle(app).read(app, |appearance, _| appearance.theme().name())
}

#[test]
fn editing_previews_and_cancel_puts_the_theme_back() {
    App::test((), |mut app| async move {
        initialize_app(&mut app);
        let editor = app
            .add_window(WindowStyle::NotStealFocus, ThemeEditor::new)
            .1;
        let dracula = crate::default_themes::dracula();
        editor.update(&mut app, |editor, ctx| {
            editor.open(
                &ThemeKind::Dracula,
                dracula.clone(),
                ThemeChooserMode::SystemAgnostic,
                ctx,
            );
        });
        editor.read(&app, |editor, _| {
            // A built-in theme is saved as a copy with a new name.
            assert_eq!(editor.file(), None);
            assert_eq!(editor.draft().name(), "Dracula copy");
            assert_eq!(editor.selected(), Slot::Background(0));
        });
        assert_eq!(shown_theme(&app).as_deref(), Some("Dracula copy"));

        let green = ColorU::new(0, 160, 0, 255);
        editor.update(&mut app, |editor, ctx| {
            editor.handle_action(&ThemeEditorAction::Select(Slot::Accent(0)), ctx);
            editor.set_color(green, ctx);
            // Lightness to 0 on the sliders: black, keeping the opacity.
            editor.handle_action(&ThemeEditorAction::Channel(Channel::Lightness, 0.), ctx);
        });
        Appearance::handle(&app).read(&app, |appearance, _| {
            assert_eq!(appearance.theme().accent().into_solid(), ColorU::black());
        });

        editor.update(&mut app, |editor, ctx| {
            editor.handle_action(&ThemeEditorAction::Cancel, ctx)
        });
        // Back to the setting's theme (the account's, Mattermost Denim when signed out).
        assert_ne!(shown_theme(&app).as_deref(), Some("Dracula copy"));
    });
}
