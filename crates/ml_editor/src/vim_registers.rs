// SPDX-License-Identifier: AGPL-3.0-only
// Derived from warp-terminal `app/src/vim_registers.rs` and the Vim settings of
// `app/src/settings/editor.rs` @ 5bb7bcc6a — adapted for MatterLite.
// Original: Copyright (C) 2020-2026 Denver Technologies, Inc.

//! Vim mode's settings and registers, shared by every editor that supports Vim (the file
//! editor, and the multi-line composers). MatterLite-ComposerVim.md §6.

use std::collections::HashMap;

use settings::Setting as _;
use vim::vim::{MotionType, VimMode};
use warpui::clipboard::ClipboardContent;
use warpui::{AppContext, Entity, ModelContext, SingletonEntity};

pub use vim_settings::{VimSettings, VimSettingsChangedEvent};

// The settings macro expands to imports of its own, so the group lives in a module.
mod vim_settings {
    use settings::SupportedPlatforms;
    use settings::macros::define_settings_group;

    define_settings_group!(VimSettings, settings: [
        vim_mode: VimModeEnabled {
            type: bool,
            default: false,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "text_editing.vim_mode_enabled",
            description: "Whether Vim keybindings are enabled in the editors that support them.",
        },
        vim_unnamed_system_clipboard: VimUnnamedSystemClipboard {
            type: bool,
            default: true,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "text_editing.vim_unnamed_system_clipboard",
            description: "Whether Vim's unnamed register is the system clipboard.",
        },
        vim_status_bar: VimStatusBar {
            type: bool,
            default: true,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "text_editing.vim_status_bar",
            description: "Whether the Vim mode (NORMAL, VISUAL, REPLACE) is shown.",
        },
        vim_enter_sends_in_normal_mode: VimEnterSendsInNormalMode {
            type: bool,
            default: false,
            supported_platforms: SupportedPlatforms::ALL,
            private: false,
            toml_path: "text_editing.vim_enter_sends_in_normal_mode",
            description: "Whether Enter sends the message in Vim's Normal mode (otherwise it moves down a line, as in Vim).",
        },
    ]);
}

impl VimSettings {
    pub fn vim_mode_enabled(&self) -> bool {
        *self.vim_mode.value()
    }

    pub fn shows_status(&self) -> bool {
        *self.vim_status_bar.value()
    }

    pub fn enter_sends_in_normal_mode(&self) -> bool {
        *self.vim_enter_sends_in_normal_mode.value()
    }
}

/// The mode as Vim's status line names it, with the keys of a pending command ("NORMAL 2d").
pub fn mode_label(mode: VimMode, showcmd: &str) -> String {
    let mode = match mode {
        VimMode::Normal => "NORMAL",
        VimMode::Insert => "INSERT",
        VimMode::Visual(MotionType::Charwise) => "VISUAL",
        VimMode::Visual(MotionType::Linewise) => "VISUAL LINE",
        VimMode::Replace => "REPLACE",
    };
    if showcmd.is_empty() {
        mode.to_owned()
    } else {
        format!("{mode} {showcmd}")
    }
}

/// Wraps the actual text that was copied as well as the motion type. That is needed because
/// linewise motions need to be pasted on their own line, NOT at the cursor position.
#[derive(Clone, Debug)]
pub struct RegisterContent {
    pub text: String,
    pub motion_type: MotionType,
}

impl RegisterContent {
    fn new(text: String, motion_type: MotionType) -> Self {
        Self { text, motion_type }
    }
}

#[derive(Default)]
pub struct VimRegisters {
    registers: HashMap<char, RegisterContent>,
}

impl VimRegisters {
    pub fn new() -> Self {
        Self::default()
    }

    /// The registers * and + are special registers that go to the system clipboard.
    fn points_to_system_clipboard(register_name: char, app: &AppContext) -> bool {
        let unnamed_system_clipboard = *VimSettings::as_ref(app)
            .vim_unnamed_system_clipboard
            .value();
        register_name == '*'
            || register_name == '+'
            || (unnamed_system_clipboard && register_name == '"')
    }

    pub fn write_to_register(
        &mut self,
        register_name: char,
        content: String,
        motion_type: MotionType,
        ctx: &mut ModelContext<Self>,
    ) {
        let mut register_name = register_name;
        if Self::points_to_system_clipboard(register_name, ctx) {
            ctx.clipboard()
                .write(ClipboardContent::plain_text(content.clone()));
            // Normalize '*' and '+' to both point to '+'.
            register_name = '+';
        }
        // Even if the text is for the system clipboard, we still need to save a copy of it in this
        // model in order to remember if it was linewise or charwise. That determines how it gets
        // pasted.
        self.registers
            .insert(register_name, RegisterContent::new(content, motion_type));
    }

    pub fn read_from_register(
        &self,
        register_name: char,
        ctx: &mut ModelContext<Self>,
    ) -> Option<RegisterContent> {
        // If this is coming from the system clipboard, we need to check if the content was yanked
        // using a linewise motion. If it was, it needs to be pasted on its own line.
        if Self::points_to_system_clipboard(register_name, ctx) {
            let register_content = self.registers.get(&'+');
            let clipboard_content = ctx.clipboard().read().plain_text;

            // Read this model's register entry for the system clipboard. It may be different if
            // the user wrote to the clipboard from a different app. If it's the same, we will
            // assume that we wrote this entry to the clipboard, and we return our own stored value
            // for the motion type.
            if register_content.is_some_and(|register| register.text == clipboard_content) {
                register_content.cloned()
            } else {
                // If the system clipboard content doesn't match, assume it came from a different
                // app and therefore could not have been copied from a Vim linewise motion. So,
                // treat it as charwise.
                Some(RegisterContent {
                    text: clipboard_content,
                    motion_type: MotionType::Charwise,
                })
            }
        } else {
            self.registers.get(&register_name).cloned()
        }
    }
}

impl Entity for VimRegisters {
    type Event = ();
}

impl SingletonEntity for VimRegisters {}

/// Registers the settings and the registers, once (from [`crate::init`], and from the init of
/// each crate with a Vim editor).
pub fn init(ctx: &mut AppContext) {
    if !ctx.has_singleton_model::<VimSettings>() {
        VimSettings::register(ctx);
    }
    if !ctx.has_singleton_model::<VimRegisters>() {
        ctx.add_singleton_model(|_| VimRegisters::new());
    }
}

#[cfg(test)]
#[path = "vim_registers_tests.rs"]
mod tests;
