// SPDX-License-Identifier: AGPL-3.0-only

//! The file viewers' settings in `settings.toml` (`[files]`, M9 step 7a).

use settings::macros::define_settings_group;
use settings::{Setting as _, SupportedPlatforms};

use crate::styles::DOCUMENT_FONT_SIZE;

/// The smallest and largest document text size.
pub const DOCUMENT_FONT_SIZES: (u16, u16) = (9, 28);

define_settings_group!(FileViewSettings, settings: [
    soft_wrap: SoftWrap {
        type: bool,
        default: false,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "files.soft_wrap",
        description: "Wrap the long lines of code and text files to the viewer's width, instead of scrolling sideways.",
    },
    line_numbers: ShowLineNumbers {
        type: bool,
        default: true,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "files.line_numbers",
        description: "Show line numbers beside code and text files.",
    },
    download_folder: DownloadFolder {
        type: String,
        default: String::new(),
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "files.download_folder",
        description: "Where Save as… puts files without asking, under their own names. Empty: ask every time.",
    },
    document_font_size: DocumentFontSize {
        type: u16,
        default: DOCUMENT_FONT_SIZE as u16,
        supported_platforms: SupportedPlatforms::ALL,
        private: false,
        toml_path: "files.document_font_size",
        description: "The text size of rendered Markdown files and notebooks. Code and text files use the monospace font and its size (Appearance).",
    },
]);

impl FileViewSettings {
    /// The document text size, within [`DOCUMENT_FONT_SIZES`].
    pub fn document_font_size(&self) -> f32 {
        f32::from(
            (*self.document_font_size.value()).clamp(DOCUMENT_FONT_SIZES.0, DOCUMENT_FONT_SIZES.1),
        )
    }
}
