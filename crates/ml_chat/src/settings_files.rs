// SPDX-License-Identifier: AGPL-3.0-only

//! The Files page (M9 step 7a, MatterLite.md §14.2): where the viewers open (a tab of their
//! own or the right panel, Warp's `EditorLayout`), and how they show code and documents.

use ml_file_views::FileViewSettings;
use ml_file_views::settings::DOCUMENT_FONT_SIZES;
use settings::Setting as _;
use warpui::{AppContext, SingletonEntity as _};

use crate::settings::{ChatSettings, OpenFilesIn};
use crate::settings_pages::{Change, Control, Effect, Section, SettingKey, choice, row};

pub(crate) const OPEN_FILES_IN: [(OpenFilesIn, &str); 3] = [
    (OpenFilesIn::NewTab, "A new tab"),
    (OpenFilesIn::RightPanel, "The right panel"),
    (OpenFilesIn::SplitPane, "A pane beside the chat"),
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
            title: "Saving",
            rows: vec![row(
                SettingKey::DownloadFolder,
                "Download folder",
                "files.download_folder",
                download_folder_control(viewer.download_folder.value()),
            )],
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

/// "Ask every time", the folder when one is set, and "Choose a folder…".
fn download_folder_control(folder: &str) -> Control {
    let folder = folder.trim();
    let mut options = vec![ASK_EVERY_TIME.to_owned()];
    if !folder.is_empty() {
        options.push(folder.to_owned());
    }
    options.push(CHOOSE_FOLDER.to_owned());
    Control::Choice {
        options,
        selected: usize::from(!folder.is_empty()),
    }
}

const ASK_EVERY_TIME: &str = "Ask every time";
const CHOOSE_FOLDER: &str = "Choose a folder…";

/// The folder picked for downloads.
pub(crate) fn set_download_folder(folder: String, app: &mut AppContext) {
    let result = FileViewSettings::handle(app).update(app, |viewer, ctx| {
        viewer.download_folder.set_value(folder, ctx)
    });
    if let Err(err) = result {
        log::error!("Couldn't save the setting download_folder: {err:#}");
    }
}

/// Applies a change to one of the page's settings: `None` when `key` isn't one of them, else
/// what the view has to do next.
pub(crate) fn apply(
    key: SettingKey,
    change: Change,
    app: &mut AppContext,
) -> Option<Option<Effect>> {
    let result = match (key, change) {
        (SettingKey::DownloadFolder, Change::Choose(index)) => {
            let set = !FileViewSettings::as_ref(app)
                .download_folder
                .value()
                .trim()
                .is_empty();
            let choose = if set { 2 } else { 1 };
            if index == 0 {
                set_download_folder(String::new(), app);
            } else if index == choose {
                return Some(Some(Effect::ChooseDownloadFolder));
            }
            return Some(None);
        }
        (SettingKey::OpenFilesIn, Change::Choose(index)) => {
            let Some((value, _)) = OPEN_FILES_IN.get(index) else {
                return Some(None);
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
            | SettingKey::DocumentFontSize
            | SettingKey::DownloadFolder,
            _,
        ) => {
            log::warn!("Settings: {key:?} doesn't take {change:?}");
            return Some(None);
        }
        _ => return None,
    };
    if let Err(err) = result {
        log::error!("Couldn't save the setting {key:?}: {err:#}");
    }
    Some(None)
}

#[cfg(test)]
#[path = "settings_files_tests.rs"]
mod tests;
