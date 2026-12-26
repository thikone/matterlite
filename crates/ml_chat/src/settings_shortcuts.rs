// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/settings_view/keybindings.rs` @ 5bb7bcc6a (a row per
// shortcut with its keys; clicking a row records new keys, with Clear, Default, Cancel and Save
// and a warning when the keys are taken; search by name or by keys); the code is new.

//! The Keyboard shortcuts page (M9 step 5): every editable shortcut by group, found by the
//! Settings search by its name or its keys ("ctrl k"). A row is clicked, the new keys pressed,
//! then saved to `keybindings.yaml` ([`ml_workspace::keybindings`]).

use std::collections::HashMap;

use ml_workspace::keybindings::{self, Keybindings, Shortcut};
use ml_workspace::settings_page::{page_title, search_terms_match, sub_header, text_button};
use warp_core::ui::appearance::Appearance;
use warpui::elements::{
    Border, Container, CrossAxisAlignment, DispatchEventResult, EventHandler, Expanded, Flex,
    Hoverable, MouseStateHandle, ParentElement, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::keymap::Keystroke;
use warpui::platform::Cursor;
use warpui::ui_components::components::{UiComponent, UiComponentStyles};
use warpui::{AppContext, Element, SingletonEntity as _};

use crate::settings_view::SettingsViewAction;

/// The page is found by these words; then every shortcut is listed.
const PAGE_TERMS: &str = "keyboard shortcuts keys keybindings hotkeys";
/// Named in "Also used by" when the keys are a text field's own (Enter, Ctrl+Shift+Enter…).
const FIELD_KEYS: &str = "text fields while typing, such as the message field";

/// What the recording row's buttons do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutChoice {
    /// Save the keys pressed.
    Save,
    Cancel,
    /// Back to the default keys.
    Default,
    /// No keys.
    Clear,
}

/// A shortcut being given new keys.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub name: &'static str,
    /// The keys pressed, until saved.
    pub pending: Option<Keystroke>,
}

/// The page's state in the Settings view.
#[derive(Default)]
pub(crate) struct ShortcutsPage {
    pub rows: HashMap<&'static str, MouseStateHandle>,
    /// Clear, Default, Cancel, Save.
    pub buttons: [MouseStateHandle; 4],
    pub recording: Option<Recording>,
    /// Why the last change couldn't be saved.
    pub error: Option<String>,
}

/// The shortcuts the query finds: all of them for an empty query or one naming the page.
pub(crate) fn visible(query: &str, app: &AppContext) -> Vec<Shortcut> {
    let all = keybindings::shortcuts(app);
    if query.trim().is_empty() || search_terms_match(query, PAGE_TERMS) {
        return all;
    }
    all.into_iter()
        .filter(|shortcut| matches(shortcut, query))
        .collect()
}

pub(crate) fn match_count(query: &str, app: &AppContext) -> usize {
    visible(query, app).len()
}

/// Every word of the query names one of the keys ("ctrl", "k", "pgup"), or is in the
/// shortcut's name or group. A one-character word only matches a key.
pub(crate) fn matches(shortcut: &Shortcut, query: &str) -> bool {
    let tokens = shortcut.keys.as_deref().map(key_tokens).unwrap_or_default();
    let text = format!("{} {}", shortcut.description, shortcut.group).to_lowercase();
    query
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '+')
        .filter(|word| !word.is_empty())
        .all(|word| {
            tokens.iter().any(|token| token == word)
                || (word.chars().count() > 1 && text.contains(word))
        })
}

/// The words keys are found by: modifiers, the key's name in the keymap and as shown.
fn key_tokens(keys: &[Keystroke]) -> Vec<String> {
    let mut tokens = Vec::new();
    for keystroke in keys {
        for (on, names) in [
            (keystroke.ctrl, &["ctrl", "control"][..]),
            (keystroke.alt, &["alt", "option"][..]),
            (keystroke.shift, &["shift"][..]),
            (keystroke.cmd, &["cmd", "win", "super"][..]),
            (keystroke.meta, &["meta"][..]),
        ] {
            if on {
                tokens.extend(names.iter().map(|name| (*name).to_owned()));
            }
        }
        tokens.push(keystroke.key.to_lowercase());
        let plain = Keystroke {
            key: keystroke.key.clone(),
            shift: keystroke.shift,
            ..Default::default()
        };
        let shown = keybindings::keystroke_label(&plain, false).to_lowercase();
        tokens.extend(shown.split('+').map(str::to_owned));
    }
    tokens
}

/// The page: its explanation, then each group's shortcuts.
pub(crate) fn render(
    page: &ShortcutsPage,
    query: &str,
    appearance: &Appearance,
    app: &AppContext,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let sub = theme.sub_text_color(theme.background()).into_solid();
    let all = keybindings::shortcuts(app);
    let fields = keybindings::field_keys(app);
    let shown = visible(query, app);
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    if shown.is_empty() {
        column.add_child(
            Text::new_inline(
                "No settings match your search.".to_owned(),
                appearance.ui_font_family(),
                appearance.ui_font_size() + 1.,
            )
            .with_color(sub)
            .finish(),
        );
        return column.finish();
    }
    column.add_child(page_title(appearance, "Keyboard shortcuts"));
    let path = app
        .has_singleton_model::<Keybindings>()
        .then(|| {
            Keybindings::as_ref(app)
                .path()
                .map(|path| path.display().to_string())
        })
        .flatten();
    let mut intro = "Click a shortcut, press the new keys, then Save. Changes are saved in \
                     keybindings.yaml; edits to that file apply at once."
        .to_owned();
    if let Some(path) = path {
        intro.push('\n');
        intro.push_str(&path);
    }
    column.add_child(
        Container::new(
            Text::new(
                intro,
                appearance.ui_font_family(),
                appearance.ui_font_size(),
            )
            .with_color(sub)
            .finish(),
        )
        .with_margin_bottom(8.)
        .finish(),
    );
    let file_error = app
        .has_singleton_model::<Keybindings>()
        .then(|| Keybindings::as_ref(app).error().map(str::to_owned))
        .flatten();
    for error in page.error.iter().chain(file_error.iter()) {
        column.add_child(
            Container::new(
                Text::new(
                    error.clone(),
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(theme.ui_error_color())
                .finish(),
            )
            .with_margin_bottom(8.)
            .finish(),
        );
    }
    for (index, group) in keybindings::GROUPS.iter().enumerate() {
        let rows: Vec<&Shortcut> = shown.iter().filter(|s| s.group == *group).collect();
        if rows.is_empty() {
            continue;
        }
        column.add_child(sub_header(appearance, group, index == 0));
        for (position, shortcut) in rows.into_iter().enumerate() {
            let recording = page.recording.as_ref().filter(|r| r.name == shortcut.name);
            column.add_child(match recording {
                Some(recording) => {
                    render_recording(page, shortcut, recording, &all, &fields, appearance)
                }
                None => render_row(
                    page,
                    shortcut,
                    position,
                    page.recording.is_some(),
                    (&all, &fields),
                    appearance,
                ),
            });
        }
    }
    column.finish()
}

/// The keys as chips, a warning border when they clash; "Not set" for none.
fn render_keys(
    keys: Option<&[Keystroke]>,
    clashes: bool,
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let Some(keys) = keys else {
        return Text::new_inline(
            "Not set".to_owned(),
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(theme.disabled_text_color(theme.background()).into_solid())
        .finish();
    };
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.);
    for keystroke in keys {
        let mut chip = appearance
            .ui_builder()
            .keyboard_shortcut(&keybindings::shown_keystroke(keystroke))
            .with_style(UiComponentStyles {
                font_color: Some(theme.sub_text_color(theme.background()).into_solid()),
                ..Default::default()
            });
        if clashes {
            chip = chip.with_style(UiComponentStyles {
                border_width: Some(2.),
                border_color: Some(warp_core::ui::theme::Fill::warn().into()),
                ..Default::default()
            });
        }
        row.add_child(chip.build().finish());
    }
    row.finish()
}

/// The name, with the default keys under it when they were changed.
fn render_name(shortcut: &Shortcut, appearance: &Appearance) -> Box<dyn Element> {
    let theme = appearance.theme();
    let mut column = Flex::column().with_child(
        Text::new(
            shortcut.description.clone(),
            appearance.ui_font_family(),
            appearance.ui_font_size() + 1.,
        )
        .with_color(theme.main_text_color(theme.background()).into_solid())
        .finish(),
    );
    if !shortcut.is_default() {
        let default = shortcut
            .default_keys
            .as_deref()
            .map_or_else(|| "none".to_owned(), keybindings::keys_label);
        column.add_child(
            Text::new_inline(
                format!("Changed · default {default}"),
                appearance.ui_font_family(),
                appearance.ui_font_size() - 1.,
            )
            .with_color(theme.sub_text_color(theme.background()).into_solid())
            .finish(),
        );
    }
    column.finish()
}

fn columns(left: Box<dyn Element>, right: Box<dyn Element>) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(16.)
        .with_child(Expanded::new(1., left).finish())
        .with_child(right)
        .finish()
}

fn render_row(
    page: &ShortcutsPage,
    shortcut: &Shortcut,
    position: usize,
    disabled: bool,
    (all, fields): (&[Shortcut], &[Vec<Keystroke>]),
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let clashes = shortcut.keys.as_deref().is_some_and(|keys| {
        !keybindings::conflicts(all, shortcut.name, keys).is_empty()
            || keybindings::takes_field_keys(all, fields, shortcut.name, keys)
    });
    let stripe = position.is_multiple_of(2);
    let content = |hovered: bool| {
        let mut container = Container::new(columns(
            render_name(shortcut, appearance),
            render_keys(shortcut.keys.as_deref(), clashes, appearance),
        ))
        .with_horizontal_padding(12.)
        .with_vertical_padding(7.);
        if hovered && !disabled {
            container = container.with_background(theme.accent().with_opacity(40));
        } else if stripe {
            container = container.with_background(
                warp_core::ui::theme::color::internal_colors::fg_overlay_1(theme),
            );
        }
        container.finish()
    };
    if disabled {
        return content(false);
    }
    let name = shortcut.name;
    let state = page.rows.get(name).cloned().unwrap_or_default();
    Hoverable::new(state, move |state| content(state.is_hovered()))
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(SettingsViewAction::RecordShortcut(name))
        })
        .finish()
}

/// The row being given new keys: the keys pressed, what else uses them, and the buttons. Takes
/// the key presses.
fn render_recording(
    page: &ShortcutsPage,
    shortcut: &Shortcut,
    recording: &Recording,
    all: &[Shortcut],
    fields: &[Vec<Keystroke>],
    appearance: &Appearance,
) -> Box<dyn Element> {
    let theme = appearance.theme();
    let main = theme.main_text_color(theme.background()).into_solid();
    let keys: Option<Vec<Keystroke>> = match &recording.pending {
        Some(pending) => Some(vec![pending.clone()]),
        None => shortcut.keys.clone(),
    };
    let taken = keys
        .as_deref()
        .map(|keys| keybindings::conflicts(all, shortcut.name, keys))
        .unwrap_or_default();
    let field = keys
        .as_deref()
        .is_some_and(|keys| keybindings::takes_field_keys(all, fields, shortcut.name, keys));
    let message = if taken.is_empty() && !field {
        Text::new_inline(
            "Press the new keys (Esc cancels)".to_owned(),
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(main)
        .finish()
    } else {
        let mut names: Vec<String> = taken
            .iter()
            .map(|other| format!("{} ({})", other.description, other.group))
            .collect();
        if field {
            names.push(FIELD_KEYS.to_owned());
        }
        Text::new(
            format!("Also used by {}", names.join(", ")),
            appearance.ui_font_family(),
            appearance.ui_font_size(),
        )
        .with_color(main)
        .with_style(Properties::default().weight(Weight::Bold))
        .finish()
    };
    let [clear, default, cancel, save] = &page.buttons;
    let mut buttons = Flex::row().with_spacing(8.);
    if shortcut.keys.is_some() {
        buttons.add_child(text_button(
            appearance,
            clear,
            "Clear",
            "Take the shortcut's keys away",
            true,
            SettingsViewAction::Shortcut(ShortcutChoice::Clear),
        ));
    }
    buttons.add_child(text_button(
        appearance,
        default,
        "Default",
        "Go back to the shortcut's default keys",
        !shortcut.is_default() || recording.pending.is_some(),
        SettingsViewAction::Shortcut(ShortcutChoice::Default),
    ));
    buttons.add_child(text_button(
        appearance,
        cancel,
        "Cancel",
        "Stop recording and keep the keys (Esc)",
        true,
        SettingsViewAction::Shortcut(ShortcutChoice::Cancel),
    ));
    buttons.add_child(text_button(
        appearance,
        save,
        "Save",
        "Give the shortcut the keys pressed",
        recording.pending.is_some(),
        SettingsViewAction::Shortcut(ShortcutChoice::Save),
    ));
    let body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.)
        .with_child(columns(
            render_name(shortcut, appearance),
            render_keys(keys.as_deref(), !taken.is_empty(), appearance),
        ))
        .with_child(columns(message, buttons.finish()))
        .finish();
    let row = Container::new(body)
        .with_horizontal_padding(12.)
        .with_vertical_padding(8.)
        .with_background(theme.accent().with_opacity(40))
        .with_border(Border::all(1.).with_border_fill(theme.accent()))
        .finish();
    EventHandler::new(row)
        .on_keydown(|ctx, _, keystroke| {
            ctx.dispatch_typed_action(SettingsViewAction::ShortcutKey(keystroke.clone()));
            DispatchEventResult::StopPropagation
        })
        .finish()
}

#[cfg(test)]
#[path = "settings_shortcuts_tests.rs"]
mod tests;
