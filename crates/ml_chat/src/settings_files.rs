// SPDX-License-Identifier: AGPL-3.0-only

//! The Files page (M9 step 7a, MatterLite.md §14.2): where the viewers open (a tab of their
//! own or the right panel, Warp's `EditorLayout`), and how they show code and documents.

use ml_file_views::FileViewSettings;
use ml_file_views::settings::DOCUMENT_FONT_SIZES;
use settings::Setting as _;
use warpui::{AppContext, SingletonEntity as _};

use crate::settings::{ChatSettings, OpenFilesIn};
use crate::settings_pages::{Change, Control, Section, SettingKey, choice, row};

pub(crate) const OPEN_FILES_IN: [(OpenFilesIn, &str); 2] = [
    (OpenFilesIn::NewTab, "A new tab"),
    (OpenFilesIn::RightPanel, "The right panel"),
];

pub(crate) fn files_page(app: &AppContext) -> Vec<Section> {
    let chats = ChatSettings::as_ref(app);
    let viewer = FileViewSettings::as_ref(app);
    vec![
        Section {
            title: "Opening files",
            rows: vec![row(
                SettingKey::OpenFilesIn,
                "Open files in",
                "files.open_in",
                choice(&OPEN_FILES_IN, chats.open_files_in.value()),
            )],
        },
        Section {
            title: "Code and text",
            rows: vec![
                row(
                    SettingKey::SoftWrap,
                    "Wrap long lines",
                    "files.soft_wrap",
                    Control::Toggle(*viewer.soft_wrap.value()),
                ),
                row(
                    SettingKey::LineNumbers,
                    "Line numbers",
                    "files.line_numbers",
                    Control::Toggle(*viewer.line_numbers.value()),
                ),
            ],
        },
        Section {
            title: "Documents",
            rows: vec![row(
                SettingKey::DocumentFontSize,
                "Text size",
                "files.document_font_size",
                Control::Number {
                    value: viewer.document_font_size() as usize,
                    min: usize::from(DOCUMENT_FONT_SIZES.0),
                    max: usize::from(DOCUMENT_FONT_SIZES.1),
                    step: 1,
                },
            )],
        },
    ]
}

/// Applies a change to one of the page's settings; `false` when `key` isn't one of them.
pub(crate) fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> bool {
    let result = match (key, change) {
        (SettingKey::OpenFilesIn, Change::Choose(index)) => {
            let Some((value, _)) = OPEN_FILES_IN.get(index) else {
                return true;
            };
            let value = *value;
            ChatSettings::handle(app)
                .update(app, |chats, ctx| chats.open_files_in.set_value(value, ctx))
        }
        (SettingKey::SoftWrap, Change::Toggle) => {
            FileViewSettings::handle(app).update(app, |viewer, ctx| {
                let value = !*viewer.soft_wrap.value();
                viewer.soft_wrap.set_value(value, ctx)
            })
        }
        (SettingKey::LineNumbers, Change::Toggle) => {
            FileViewSettings::handle(app).update(app, |viewer, ctx| {
                let value = !*viewer.line_numbers.value();
                viewer.line_numbers.set_value(value, ctx)
            })
        }
        (SettingKey::DocumentFontSize, Change::Step(up)) => {
            FileViewSettings::handle(app).update(app, |viewer, ctx| {
                let value = viewer.document_font_size() as u16;
                let value = if up {
                    value.saturating_add(1)
                } else {
                    value.saturating_sub(1)
                };
                viewer.document_font_size.set_value(
                    value.clamp(DOCUMENT_FONT_SIZES.0, DOCUMENT_FONT_SIZES.1),
                    ctx,
                )
            })
        }
        (
            SettingKey::OpenFilesIn
            | SettingKey::SoftWrap
            | SettingKey::LineNumbers
            | SettingKey::DocumentFontSize,
            _,
        ) => {
            log::warn!("Settings: {key:?} doesn't take {change:?}");
            return true;
        }
        _ => return false,
    };
    if let Err(err) = result {
        log::error!("Couldn't save the setting {key:?}: {err:#}");
    }
    true
}

#[cfg(test)]
#[path = "settings_files_tests.rs"]
mod tests;
