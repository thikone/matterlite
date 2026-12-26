// SPDX-License-Identifier: AGPL-3.0-only
// Modelled on warp-terminal `app/src/notebooks/editor/view.rs` and `app/src/notebooks/file/mod.rs`
// @ 5bb7bcc6a (RichTextElement in a vertical Scrollable, mouse-to-selection mapping, the
// Rendered/Raw toggle for Markdown files); the code is new and read-only.

//! A read-only viewer for a local text file (MatterLite.md §14): Markdown and Jupyter notebooks
//! rendered (Markdown with a Raw toggle), code highlighted, other text as monospace lines. Text
//! can be selected with the mouse and copied. The header offers "Open with app"
//! ([`FileViewEvent::OpenExternally`], for the host to confirm and run) and "Save as…".
//!
//! Code and text have line numbers and scroll sideways (Shift+wheel, ←/→). Ctrl+F opens a find
//! bar (Enter or ↓ for the next match, ↑ for the previous, Esc to close), Ctrl+G a "go to
//! line" field. A click on a link in a rendered document is [`FileViewEvent::OpenLink`].
//!
//! With Vim mode on (`text_editing.vim_mode_enabled`), editing starts in Normal mode and the
//! keys are Vim's ([`vim_handler`]); the header shows the mode.

use std::path::{Path, PathBuf};

use ml_editor::text_menu::{TextMenu, TextMenuItem, TextOffer, with_text_menu};
use ml_editor::vim_registers::{VimSettings, mode_label};
use ml_editor::{
    EditorView as TextField, Event as TextFieldEvent, SingleLineEditorOptions, TextOptions,
};
use ml_workspace::keybindings::{self, group};
use ml_workspace::tooltips::shortcut_tooltip;
use ml_workspace::{SearchBarEvent, SearchBarOptions, SearchBarView, icon_button_with_color};
use rangemap::RangeSet;
use string_offset::{ByteOffset, CharOffset};
use vim::vim::{Direction, VimMode, VimModel, VimSubscriber as _};
use warp_core::ui::appearance::Appearance;
use warp_core::ui::theme::color::internal_colors;
use warp_editor::content::version::BufferVersion;
use warp_editor::editor::{EditorView, EmbeddedItemModel, RunnableCommandModel, TextDecoration};
use warp_editor::model::CoreEditorModel as _;
use warp_editor::render::element::{
    DisplayOptions, DisplayStateHandle, RichTextAction, RichTextElement,
};
use warp_editor::render::model::Location;
use warp_editor::search::{SearchEvent, Searcher};
use warpui::ViewHandle;
use warpui::elements::new_scrollable::{
    AxisConfiguration, DualAxisConfig, NewScrollable, NewScrollableElement, SingleAxisConfig,
};
use warpui::elements::{
    Align, Border, ChildView, Clipped, ConstrainedBox, Container, CrossAxisAlignment,
    DispatchEventResult, EventHandler, Fill, Flex, Hoverable, MainAxisAlignment, MainAxisSize,
    MouseStateHandle, ParentElement, ScrollStateHandle, Scrollable, ScrollableElement,
    ScrollbarWidth, Shrinkable, Text,
};
use warpui::event::ModifiersState;
use warpui::geometry::vector::Vector2F;
use warpui::keymap::{EditableBinding, FixedBinding, Keystroke};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::ui_components::button::ButtonTooltipPosition;
use warpui::ui_components::components::{UiComponent, UiComponentStyles};
use warpui::units::Pixels;
use warpui::{
    AppContext, BlurContext, Element, Entity, FocusContext, ModelHandle, SingletonEntity as _,
    TypedActionView, View, ViewContext, WeakViewHandle,
};

use crate::file_type::{FileViewKind, file_view_kind};
use crate::gutter::{LineNumbers, gutter_width};
use crate::model::{DocumentFormat, EditKey, FileViewModel, FileViewModelEvent};
use crate::settings::FileViewSettings;
use crate::styles::{code_text_styles, document_text_styles_at};
use settings::Setting as _;
use warp_core::ui::icons::Icon;

const HEADER_HEIGHT: f32 = 34.;
const HEADER_PADDING: f32 = 12.;
/// Room between the window edge and the text.
const CONTENT_GUTTER: f32 = 16.;
const CODE_GUTTER: f32 = 8.;
const SCROLLBAR_WIDTH: ScrollbarWidth = ScrollbarWidth::Auto;
/// Keymap context while the file is being edited: the arrows move the cursor.
const EDITING: &str = "FileViewEditing";
/// Keymap contexts while editing with Vim mode on, and in its Normal and Visual modes.
const VIM: &str = "Vim";
const VIM_NORMAL: &str = "VimNormalMode";
const VIM_VISUAL: &str = "VimVisualMode";

#[path = "vim_handler.rs"]
mod vim_handler;

pub fn init(app: &mut AppContext) {
    use warpui::keymap::macros::*;

    ml_editor::vim_registers::init(app);
    // Registered once, also where a test registers the settings first.
    if !app.has_singleton_model::<FileViewSettings>() {
        FileViewSettings::register(app);
    }

    app.register_fixed_bindings([
        FixedBinding::new("cmdorctrl-c", FileViewAction::Copy, id!("FileView")),
        FixedBinding::new("cmdorctrl-a", FileViewAction::SelectAll, id!("FileView")),
        FixedBinding::new(
            "pageup",
            FileViewAction::Page { down: false },
            id!("FileView"),
        ),
        FixedBinding::new(
            "pagedown",
            FileViewAction::Page { down: true },
            id!("FileView"),
        ),
        FixedBinding::new(
            "up",
            FileViewAction::Line { down: false },
            id!("FileView") & !id!(EDITING),
        ),
        FixedBinding::new(
            "down",
            FileViewAction::Line { down: true },
            id!("FileView") & !id!(EDITING),
        ),
        FixedBinding::new(
            "left",
            FileViewAction::Sideways { right: false },
            id!("FileView") & !id!(EDITING),
        ),
        FixedBinding::new(
            "right",
            FileViewAction::Sideways { right: true },
            id!("FileView") & !id!(EDITING),
        ),
    ]);
    let binding = |name: &'static str, description: &str, action: FileViewAction, keys: &str| {
        EditableBinding::new(name, keybindings::described(description), action)
            .with_context_predicate(id!("FileView"))
            .with_group(group::FILE_VIEWER)
            .with_key_binding(keys)
    };
    app.register_editable_bindings([
        binding(
            "file_viewer:find",
            "Find in the file",
            FileViewAction::Find,
            "cmdorctrl-f",
        ),
        binding(
            "file_viewer:find_next",
            "Next match",
            FileViewAction::FindStep { next: true },
            "f3",
        ),
        binding(
            "file_viewer:find_previous",
            "Previous match",
            FileViewAction::FindStep { next: false },
            "shift-f3",
        ),
        binding(
            "file_viewer:go_to_line",
            "Go to line",
            FileViewAction::GoToLine,
            "cmdorctrl-g",
        ),
        // Vim keeps Esc while editing (Normal mode does nothing with it)
        binding(
            "file_viewer:close",
            "Close the file (asks first about changes)",
            FileViewAction::Close,
            "escape",
        )
        .with_context_predicate(id!("FileView") & !id!(VIM)),
    ]);
    // the header's buttons (ReportedIssues.md UI-002): keys only where one is known
    let press = |item: HeaderButton, description: &str| {
        EditableBinding::new(
            item.shortcut(),
            keybindings::described(description),
            FileViewAction::Press(item),
        )
        .with_context_predicate(id!("FileView"))
        .with_group(group::FILE_VIEWER)
    };
    app.register_editable_bindings([
        press(HeaderButton::SaveAs, "Save a copy of the file").with_key_binding("cmdorctrl-s"),
        press(
            HeaderButton::Rename,
            "Rename a new text file (while editing)",
        )
        .with_key_binding("f2"),
        press(
            HeaderButton::ToggleRaw,
            "Show the rendered Markdown or its source",
        ),
        press(HeaderButton::Edit, "Edit the file"),
        press(
            HeaderButton::Send,
            "Send the edited file (as a new version, to the message or the attachment)",
        ),
        press(HeaderButton::Discard, "Discard the changes"),
        press(HeaderButton::OpenExternally, "Open the file with its app"),
        press(
            HeaderButton::OpenInTab,
            "Open the file in a tab (in the right panel)",
        ),
        press(
            HeaderButton::ClosePanel,
            "Close the right panel's file (an edited file moves to a tab)",
        ),
    ]);
    let editing = |keys: &str, key: EditKey| {
        FixedBinding::new(
            keys,
            FileViewAction::Key(key),
            id!("FileView") & id!(EDITING),
        )
    };
    // Keys the Vim state machine takes in place of the plain editing action.
    let plain = |keys: &str, key: EditKey| {
        FixedBinding::new(
            keys,
            FileViewAction::Key(key),
            id!("FileView") & id!(EDITING) & !id!(VIM),
        )
    };
    let vim = |keys: &str, keystroke: &'static str| {
        FixedBinding::new(
            keys,
            FileViewAction::VimKey(keystroke),
            id!("FileView") & id!(EDITING) & id!(VIM),
        )
    };
    let vim_normal_or_visual = |keys: &str, keystroke: &'static str| {
        FixedBinding::new(
            keys,
            FileViewAction::VimKey(keystroke),
            id!("FileView") & id!(EDITING) & (id!(VIM_NORMAL) | id!(VIM_VISUAL)),
        )
    };
    app.register_fixed_bindings([
        plain("backspace", EditKey::Backspace),
        plain("delete", EditKey::Delete),
        plain("enter", EditKey::Enter),
        plain("tab", EditKey::Tab),
        plain("shift-tab", EditKey::ShiftTab),
        vim("backspace", "backspace"),
        vim("delete", "delete"),
        vim("enter", "enter"),
        vim("tab", "tab"),
        vim("shift-tab", "shift-tab"),
        vim("escape", "escape"),
        vim("ctrl-[", "escape"),
        vim_normal_or_visual("ctrl-d", "ctrl-d"),
        vim_normal_or_visual("ctrl-u", "ctrl-u"),
        FixedBinding::new(
            "ctrl-r",
            FileViewAction::Key(EditKey::Redo),
            id!("FileView") & id!(EDITING) & id!(VIM_NORMAL),
        ),
        editing("left", EditKey::Left),
        editing("right", EditKey::Right),
        editing("up", EditKey::Up),
        editing("down", EditKey::Down),
        editing("home", EditKey::Home),
        editing("end", EditKey::End),
        editing("cmdorctrl-left", EditKey::WordLeft),
        editing("cmdorctrl-right", EditKey::WordRight),
        editing("shift-left", EditKey::SelectLeft),
        editing("shift-right", EditKey::SelectRight),
        editing("shift-up", EditKey::SelectUp),
        editing("shift-down", EditKey::SelectDown),
        editing("shift-home", EditKey::SelectHome),
        editing("shift-end", EditKey::SelectEnd),
        editing("cmdorctrl-z", EditKey::Undo),
        editing("cmdorctrl-shift-Z", EditKey::Redo),
        editing("cmdorctrl-y", EditKey::Redo),
        editing("cmdorctrl-x", EditKey::Cut),
        editing("cmdorctrl-v", EditKey::Paste),
    ]);
}

/// What the host's send button says, and its tooltip: what a click does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendButton {
    pub label: String,
    pub tooltip: String,
}

/// A button of the file view's header (ReportedIssues.md UI-002). Each has a tooltip with what
/// a click does and a shortcut, which does the same while the button is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderButton {
    /// Markdown: the rendered document or its source.
    ToggleRaw,
    Edit,
    /// A new text file's name, while editing.
    Rename,
    /// The host's "Send as new version" (or "Attach to message", "Replace attachment").
    Send,
    Discard,
    OpenExternally,
    SaveAs,
    /// In the right panel.
    OpenInTab,
    /// In the right panel.
    ClosePanel,
}

impl HeaderButton {
    /// The name of the button's shortcut.
    pub fn shortcut(self) -> &'static str {
        match self {
            HeaderButton::ToggleRaw => "file_viewer:toggle_raw",
            HeaderButton::Edit => "file_viewer:edit",
            HeaderButton::Rename => "file_viewer:rename",
            HeaderButton::Send => "file_viewer:send",
            HeaderButton::Discard => "file_viewer:discard",
            HeaderButton::OpenExternally => "file_viewer:open_with_app",
            HeaderButton::SaveAs => "file_viewer:save_as",
            HeaderButton::OpenInTab => "file_viewer:open_in_tab",
            HeaderButton::ClosePanel => "file_viewer:close_panel",
        }
    }

    fn action(self) -> FileViewAction {
        match self {
            HeaderButton::ToggleRaw => FileViewAction::ToggleRaw,
            HeaderButton::Edit => FileViewAction::Edit,
            HeaderButton::Rename => FileViewAction::StartRename,
            HeaderButton::Send => FileViewAction::SendNewVersion,
            HeaderButton::Discard => FileViewAction::Discard,
            HeaderButton::OpenExternally => FileViewAction::OpenExternally,
            HeaderButton::SaveAs => FileViewAction::SaveAs,
            HeaderButton::OpenInTab => FileViewAction::OpenInTab,
            HeaderButton::ClosePanel => FileViewAction::ClosePanel,
        }
    }
}

#[derive(Clone, Debug)]
pub enum FileViewAction {
    Scroll(Pixels),
    Line {
        down: bool,
    },
    Page {
        down: bool,
    },
    SelectionStart(CharOffset),
    SelectionUpdate(CharOffset),
    SelectWord(CharOffset),
    SelectLine(CharOffset),
    SelectionEnd,
    Copy,
    SelectAll,
    /// Markdown only: switch between the rendered document and its source.
    ToggleRaw,
    /// Asks the host to open the file with the system's app.
    OpenExternally,
    /// Saves a copy where the user picks.
    SaveAs,
    ScrollHorizontal(Pixels),
    /// ←/→ in code.
    Sideways {
        right: bool,
    },
    /// Ctrl+F: the find bar.
    Find,
    /// The next or previous match (F3, Shift+F3).
    FindStep {
        next: bool,
    },
    /// Ctrl+G: the "go to line" field.
    GoToLine,
    /// A link in a rendered document was clicked.
    OpenLink(String),
    /// "Edit": the text becomes editable (Markdown as its source).
    Edit,
    /// Characters typed while editing.
    Type(String),
    /// An editing key.
    Key(EditKey),
    /// Characters typed in Vim mode, for the Vim state machine.
    VimTyped(String),
    /// A key the Vim state machine takes (`escape`, `enter`, `ctrl-d`, …).
    VimKey(&'static str),
    /// "Discard changes": the file as it is on disk again, read-only.
    Discard,
    /// "Send as new version": the host uploads the text and posts it.
    SendNewVersion,
    /// In the right panel: "Open in tab".
    OpenInTab,
    /// In the right panel: close it.
    ClosePanel,
    /// Esc (ReportedIssues.md FILE-001): the host closes the file where it is shown.
    Close,
    /// A header button, clicked or by its shortcut: what it does, while it is shown.
    Press(HeaderButton),
    /// A right-click at `at` (window coordinates), over the text at `offset` if any: opens the
    /// text menu (ReportedIssues.md COMP-001).
    OpenMenu {
        at: Vector2F,
        offset: Option<CharOffset>,
    },
    /// An item of the text menu.
    Menu(TextMenuItem),
    CloseMenu,
    /// A click on the name or "Rename" (ReportedIssues.md COMP-005): the name in a field.
    StartRename,
}

/// What the host does for the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileViewEvent {
    /// "Open with app": the host opens the file with the system's app (asking first for
    /// programs, §14.3).
    OpenExternally(PathBuf),
    /// A link in the document was clicked.
    OpenLink(String),
    /// "Send as new version" (§14.2): the edited text, for the host to upload and post as a
    /// reply to the file's message.
    SendNewVersion { name: String, text: String },
    /// The text was edited, or its edits were saved or discarded (for the tab's mark).
    EditedChanged,
    /// Shown in the right panel: the file moves to a tab of its own.
    OpenInTab,
    /// Shown in the right panel: the panel closes.
    ClosePanel,
    /// Esc: the file closes where it is shown (the panel, its pane or its tab), asking first
    /// about edits not sent or saved.
    Close,
    /// A new name typed in the header (a valid file name, other than the current one): the
    /// host renames the file and answers with [`FileView::renamed`].
    Rename(String),
    /// Save as… put the file in the download folder, at this path (`files.download_folder`).
    Saved(PathBuf),
    /// Saving into the download folder failed.
    SaveFailed(String),
}

/// The find bar and its searcher (over the model shown when it opened).
struct Find {
    bar: ViewHandle<SearchBarView>,
    searcher: ModelHandle<Searcher>,
    model: ModelHandle<FileViewModel>,
}

/// What the view shows.
enum Content {
    Document {
        /// The document as opened: rendered Markdown/notebook, or code/text.
        primary: ModelHandle<FileViewModel>,
        /// Markdown source, created the first time Raw is chosen.
        raw: Option<ModelHandle<FileViewModel>>,
        source: String,
        line_count: usize,
    },
    /// The file can't be shown here: why, for the placeholder.
    Unavailable(String),
}

pub struct FileView {
    path: PathBuf,
    kind: FileViewKind,
    content: Content,
    showing_raw: bool,
    selecting: bool,
    self_handle: WeakViewHandle<Self>,
    display_state: DisplayStateHandle,
    scroll_state: ScrollStateHandle,
    raw_toggle_mouse_state: MouseStateHandle,
    open_mouse_state: MouseStateHandle,
    save_mouse_state: MouseStateHandle,
    edit_mouse_state: MouseStateHandle,
    discard_mouse_state: MouseStateHandle,
    send_mouse_state: MouseStateHandle,
    /// Shown in the right panel (M9 step 7a): "Open in tab" and close buttons.
    in_panel: bool,
    tab_mouse_state: MouseStateHandle,
    close_mouse_state: MouseStateHandle,
    /// The "Send as new version" button, when the host takes the edited text (none: hidden).
    send: Option<SendButton>,
    /// The last edited state reported.
    edited: bool,
    /// Whether the name can be changed in the header while editing (a new text file).
    renamable: bool,
    /// The name being changed, in a field in place of the name.
    rename: Option<ViewHandle<TextField>>,
    /// Why the name typed can't be used, in place of the details.
    rename_error: Option<String>,
    rename_mouse_state: MouseStateHandle,
    name_mouse_state: MouseStateHandle,
    horizontal_scroll_state: ScrollStateHandle,
    find: Option<Find>,
    go_to_line: Option<ViewHandle<SearchBarView>>,
    /// Vim mode's state machine (used while editing with Vim mode on).
    vim: ModelHandle<VimModel>,
    /// The direction of the last `/`, `?`, `*` or `#`, for `n` and `N`.
    last_search_direction: Direction,
    /// `*` or `#` waits for the search to finish to jump: forward or not.
    vim_jump_pending: Option<bool>,
    /// The right-click menu while it is open (ReportedIssues.md COMP-001).
    text_menu: Option<TextMenu>,
}

impl FileView {
    /// Opens `path`. Files that can't be shown as text (images, binaries, files over the size
    /// limit, unreadable files) get a placeholder saying so.
    pub fn new(path: impl Into<PathBuf>, ctx: &mut ViewContext<Self>) -> Self {
        let path = path.into();
        let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        let kind = file_view_kind(&path, size);
        let content = if kind.is_text() {
            match std::fs::read_to_string(&path) {
                Ok(source) => Self::load_document(&path, kind, source, ctx),
                Err(err) => Content::Unavailable(format!("Couldn't read the file: {err}")),
            }
        } else {
            Content::Unavailable(match kind {
                FileViewKind::Image => "Images open in the image viewer.".to_string(),
                _ => "This file can't be shown here. Open it with another app.".to_string(),
            })
        };

        ctx.subscribe_to_model(&Appearance::handle(ctx), |me, _, _, ctx| {
            me.update_styles(ctx);
            ctx.notify();
        });
        ctx.subscribe_to_model(&VimSettings::handle(ctx), |_, _, _, ctx| ctx.notify());
        ctx.subscribe_to_model(&FileViewSettings::handle(ctx), |me, _, _, ctx| {
            me.update_styles(ctx);
            me.apply_soft_wrap(ctx);
            ctx.notify();
        });

        Self {
            path,
            kind,
            content,
            showing_raw: false,
            selecting: false,
            text_menu: None,
            self_handle: ctx.handle(),
            display_state: Default::default(),
            scroll_state: Default::default(),
            raw_toggle_mouse_state: Default::default(),
            open_mouse_state: Default::default(),
            save_mouse_state: Default::default(),
            edit_mouse_state: Default::default(),
            discard_mouse_state: Default::default(),
            send_mouse_state: Default::default(),
            in_panel: false,
            tab_mouse_state: Default::default(),
            close_mouse_state: Default::default(),
            send: None,
            edited: false,
            renamable: false,
            rename: None,
            rename_error: None,
            rename_mouse_state: Default::default(),
            name_mouse_state: Default::default(),
            horizontal_scroll_state: Default::default(),
            find: None,
            go_to_line: None,
            vim: Self::add_vim(ctx),
            last_search_direction: Direction::Forward,
            vim_jump_pending: None,
        }
    }

    /// Vim's state machine; its events edit the model on screen.
    fn add_vim(ctx: &mut ViewContext<Self>) -> ModelHandle<VimModel> {
        let vim = ctx.add_model(|_| VimModel::new());
        ctx.subscribe_to_model(&vim, |me, handle, event, ctx| {
            me.handle_vim_event(handle, event, ctx);
            me.report_edited(ctx);
        });
        vim
    }

    /// The Vim mode while editing with Vim mode on; otherwise none.
    pub fn vim_mode(&self, app: &AppContext) -> Option<VimMode> {
        (VimSettings::as_ref(app).vim_mode_enabled() && self.is_editing(app))
            .then(|| self.vim.as_ref(app).state().mode)
    }

    /// A view for a file that isn't on disk yet: `message` until it is opened again.
    pub fn waiting(path: impl Into<PathBuf>, message: String, ctx: &mut ViewContext<Self>) -> Self {
        let path = path.into();
        Self {
            kind: file_view_kind(&path, 0),
            path,
            content: Content::Unavailable(message),
            showing_raw: false,
            selecting: false,
            text_menu: None,
            self_handle: ctx.handle(),
            display_state: Default::default(),
            scroll_state: Default::default(),
            raw_toggle_mouse_state: Default::default(),
            open_mouse_state: Default::default(),
            save_mouse_state: Default::default(),
            edit_mouse_state: Default::default(),
            discard_mouse_state: Default::default(),
            send_mouse_state: Default::default(),
            in_panel: false,
            tab_mouse_state: Default::default(),
            close_mouse_state: Default::default(),
            send: None,
            edited: false,
            renamable: false,
            rename: None,
            rename_error: None,
            rename_mouse_state: Default::default(),
            name_mouse_state: Default::default(),
            horizontal_scroll_state: Default::default(),
            find: None,
            go_to_line: None,
            vim: Self::add_vim(ctx),
            last_search_direction: Direction::Forward,
            vim_jump_pending: None,
        }
    }

    /// Lets the name be changed in the header while editing (a new text file not attached yet,
    /// ReportedIssues.md COMP-005).
    pub fn set_renamable(&mut self, renamable: bool, ctx: &mut ViewContext<Self>) {
        self.renamable = renamable;
        ctx.notify();
    }

    /// The file's name, as the header shows it.
    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    /// The name in a field, selected up to its extension as file managers do: Enter renames,
    /// Esc or leaving the field doesn't.
    fn start_rename(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.renamable || !self.is_editing(ctx) {
            return;
        }
        if let Some(field) = &self.rename {
            ctx.focus(field);
            return;
        }
        let name = self.name();
        let options = SingleLineEditorOptions {
            text: TextOptions::ui_text(None, Appearance::as_ref(ctx)),
            ..Default::default()
        };
        let field = ctx.add_typed_action_view(|ctx| TextField::single_line(options, ctx));
        field.update(ctx, |field, ctx| {
            field.system_reset_buffer_text(&name, ctx);
            let stem = stem_len(&name);
            field.select_ranges_by_byte_offset([ByteOffset::from(0)..ByteOffset::from(stem)], ctx);
        });
        ctx.subscribe_to_view(&field, |me, field, event, ctx| {
            if me.rename.as_ref() != Some(&field) {
                return;
            }
            match event {
                TextFieldEvent::Enter => {
                    let name = field.as_ref(ctx).buffer_text(ctx);
                    me.submit_rename(name.trim(), ctx);
                }
                TextFieldEvent::Escape | TextFieldEvent::Blurred => me.end_rename(ctx),
                TextFieldEvent::Edited(_) if me.rename_error.is_some() => {
                    me.rename_error = None;
                    ctx.notify();
                }
                _ => {}
            }
        });
        ctx.focus(&field);
        self.rename = Some(field);
        self.rename_error = None;
        ctx.notify();
    }

    /// Asks the host to rename the file, unless the name is the same or can't be a file's.
    fn submit_rename(&mut self, name: &str, ctx: &mut ViewContext<Self>) {
        if name == self.name() {
            self.end_rename(ctx);
            return;
        }
        match check_file_name(name) {
            Ok(()) => ctx.emit(FileViewEvent::Rename(name.to_owned())),
            Err(error) => {
                self.rename_error = Some(error);
                ctx.notify();
            }
        }
    }

    /// The host renamed the file (now at `path`), or says why it couldn't (the field stays).
    pub fn renamed(&mut self, result: Result<PathBuf, String>, ctx: &mut ViewContext<Self>) {
        match result {
            Ok(path) => {
                self.path = path;
                self.end_rename(ctx);
            }
            Err(error) => {
                self.rename_error = Some(error);
                ctx.notify();
            }
        }
    }

    /// Closes the name's field; the text gets the keys again.
    fn end_rename(&mut self, ctx: &mut ViewContext<Self>) {
        if self.rename.take().is_some() {
            self.rename_error = None;
            ctx.focus_self();
            ctx.notify();
        }
    }

    /// Opens the find bar (or focuses it), searching the model on screen.
    fn open_find(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(model) = self.active_model().cloned() else {
            return;
        };
        if self.find.as_ref().is_some_and(|find| find.model != model) {
            self.close_find(ctx);
        }
        self.go_to_line = None;
        if let Some(find) = &self.find {
            let bar = find.bar.clone();
            bar.update(ctx, |bar, ctx| bar.focus(ctx));
            return;
        }
        let (buffer, selection) = {
            let model = model.as_ref(ctx);
            (
                model.content().clone(),
                model.buffer_selection_model().clone(),
            )
        };
        let searcher = ctx.add_model(|ctx| Searcher::new(buffer, selection, ctx));
        ctx.subscribe_to_model(&searcher, |me, _, event, ctx| match event {
            SearchEvent::Updated => {
                me.show_matches(ctx);
                if let Some(forward) = me.vim_jump_pending.take() {
                    me.vim_search_step(forward, ctx);
                }
            }
            SearchEvent::SelectedResultChanged => me.show_matches(ctx),
            SearchEvent::InvalidQuery => ctx.notify(),
        });
        let bar = ctx.add_typed_action_view(|ctx| {
            SearchBarView::new(
                SearchBarOptions {
                    placeholder: "Find in file".into(),
                    ..SearchBarOptions::default()
                },
                ctx,
            )
        });
        ctx.subscribe_to_view(&bar, |me, bar, event, ctx| match event {
            SearchBarEvent::QueryChanged => {
                let (query, regex, case) = {
                    let bar = bar.as_ref(ctx);
                    (bar.query(ctx), bar.regex_enabled(), bar.case_sensitive())
                };
                if let Some(find) = &me.find {
                    find.searcher.update(ctx, |searcher, ctx| {
                        searcher.set_regex(regex, ctx);
                        searcher.set_case_sensitive(case, ctx);
                        searcher.set_auto_select(true);
                        searcher.set_query(query, ctx);
                    });
                }
            }
            // Vim: Enter takes the cursor to the match and back to the text.
            SearchBarEvent::Submit if me.vim_mode(ctx).is_some() => {
                me.vim_go_to_match(ctx);
                ctx.focus_self();
            }
            SearchBarEvent::Submit => me.find_step(true, ctx),
            SearchBarEvent::Navigate(key) => match key {
                warp_editor::editor::NavigationKey::Up => me.find_step(false, ctx),
                warp_editor::editor::NavigationKey::Down => me.find_step(true, ctx),
                _ => {}
            },
            SearchBarEvent::Dismissed => {
                me.close_find(ctx);
                ctx.focus_self();
            }
            SearchBarEvent::Cleared | SearchBarEvent::ToggleChanged { .. } => {}
        });
        bar.update(ctx, |bar, ctx| bar.focus(ctx));
        self.find = Some(Find {
            bar,
            searcher,
            model,
        });
        ctx.notify();
    }

    fn find_step(&mut self, next: bool, ctx: &mut ViewContext<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        find.searcher.update(ctx, |searcher, ctx| {
            if next {
                searcher.select_next_result(ctx)
            } else {
                searcher.select_previous_result(ctx)
            }
        });
    }

    /// Highlights the matches and scrolls to the selected one.
    fn show_matches(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(find) = &self.find else {
            return;
        };
        let (decorations, selected) = {
            let searcher = find.searcher.as_ref(ctx);
            (
                searcher.result_decorations(),
                searcher.selected_match_range(),
            )
        };
        let model = find.model.clone();
        model.update(ctx, |model, ctx| {
            model.set_highlights(decorations, ctx);
            if let Some(range) = selected {
                model.show_range(range, ctx);
            }
        });
        ctx.notify();
    }

    fn close_find(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(find) = self.find.take() {
            find.model
                .update(ctx, |model, ctx| model.set_highlights(Vec::new(), ctx));
        }
        ctx.notify();
    }

    /// "3 of 12", "No matches" or nothing.
    fn match_count(&self, app: &AppContext) -> Option<String> {
        let searcher = self.find.as_ref()?.searcher.as_ref(app);
        if !searcher.has_query() {
            return None;
        }
        let count = searcher.match_count();
        Some(match (count, searcher.selected_match()) {
            (0, _) => "No matches".to_owned(),
            (count, Some(index)) => format!("{} of {count}", index + 1),
            (count, None) => format!("{count} match{}", if count == 1 { "" } else { "es" }),
        })
    }

    fn open_go_to_line(&mut self, ctx: &mut ViewContext<Self>) {
        let Content::Document { line_count, .. } = &self.content else {
            return;
        };
        if self.kind == FileViewKind::Notebook {
            return;
        }
        let lines = *line_count;
        self.close_find(ctx);
        let bar = ctx.add_typed_action_view(|ctx| {
            SearchBarView::new(
                SearchBarOptions {
                    placeholder: format!("Go to line (1–{lines})").into(),
                    query_options: false,
                    query_shortcuts: None,
                    toggle_groups: Vec::new(),
                },
                ctx,
            )
        });
        ctx.subscribe_to_view(&bar, |me, bar, event, ctx| match event {
            SearchBarEvent::Submit => {
                let text = bar.as_ref(ctx).query(ctx);
                if let Ok(line) = text.trim().parse::<usize>() {
                    me.go_to(line, ctx);
                }
                me.go_to_line = None;
                ctx.focus_self();
                ctx.notify();
            }
            SearchBarEvent::Dismissed => {
                me.go_to_line = None;
                ctx.focus_self();
                ctx.notify();
            }
            _ => {}
        });
        bar.update(ctx, |bar, ctx| bar.focus(ctx));
        self.go_to_line = Some(bar);
        ctx.notify();
    }

    /// Shows line `line` (from 1) and selects it.
    fn go_to(&mut self, line: usize, ctx: &mut ViewContext<Self>) {
        let Content::Document { line_count, .. } = &self.content else {
            return;
        };
        let line = line.clamp(1, (*line_count).max(1)) - 1;
        // The source of a rendered Markdown file has the lines.
        if self.kind == FileViewKind::Markdown && !self.showing_raw {
            self.toggle_raw(ctx);
        }
        let Some(model) = self.active_model().cloned() else {
            return;
        };
        // Vim's `:12`: the cursor on the line's first non-blank; otherwise the line selected.
        let vim = self.vim_mode(ctx).is_some();
        model.update(ctx, |model, ctx| {
            let start = model.line_start(line, ctx);
            if vim {
                model.cursor_at(start, ctx);
                model.vim_move_to_first_nonwhitespace(false, ctx);
            } else {
                model.select_line_at(start, ctx);
                model.end_selection(ctx);
            }
            model.show_range(start..start, ctx);
        });
        ctx.notify();
    }

    /// Lets the host take the edited text ([`FileViewEvent::SendNewVersion`]) under this
    /// label ("Send as new version", "Attach to message", …).
    pub fn set_send_button(&mut self, send: Option<SendButton>, ctx: &mut ViewContext<Self>) {
        self.send = send;
        ctx.notify();
    }

    /// The header's buttons shown now, in order: the file's, then the right panel's.
    pub fn header_buttons(&self, app: &AppContext) -> Vec<HeaderButton> {
        let mut shown = Vec::new();
        if self.kind == FileViewKind::Markdown && matches!(self.content, Content::Document { .. }) {
            shown.push(HeaderButton::ToggleRaw);
        }
        let editing = self.is_editing(app);
        let edited = self.is_edited(app);
        if self.can_edit() && !editing {
            shown.push(HeaderButton::Edit);
        }
        if self.renamable && editing && self.rename.is_none() {
            shown.push(HeaderButton::Rename);
        }
        if edited {
            if self.send.is_some() {
                shown.push(HeaderButton::Send);
            }
            shown.push(HeaderButton::Discard);
        }
        let is_file = self.path.is_file();
        if is_file && !edited {
            shown.push(HeaderButton::OpenExternally);
        }
        if is_file {
            shown.push(HeaderButton::SaveAs);
        }
        if self.in_panel {
            shown.extend([HeaderButton::OpenInTab, HeaderButton::ClosePanel]);
        }
        shown
    }

    fn button_state(&self, item: HeaderButton) -> Option<&MouseStateHandle> {
        Some(match item {
            HeaderButton::ToggleRaw => &self.raw_toggle_mouse_state,
            HeaderButton::Edit => &self.edit_mouse_state,
            HeaderButton::Rename => &self.rename_mouse_state,
            HeaderButton::Send => &self.send_mouse_state,
            HeaderButton::Discard => &self.discard_mouse_state,
            HeaderButton::OpenExternally => &self.open_mouse_state,
            HeaderButton::SaveAs => &self.save_mouse_state,
            // the panel's icons, drawn on their own
            HeaderButton::OpenInTab | HeaderButton::ClosePanel => return None,
        })
    }

    fn button_label(&self, item: HeaderButton, app: &AppContext) -> String {
        match item {
            HeaderButton::ToggleRaw if self.showing_raw => "Show Rendered".to_owned(),
            HeaderButton::ToggleRaw => "Show Raw".to_owned(),
            HeaderButton::Edit => "Edit".to_owned(),
            HeaderButton::Rename => "Rename".to_owned(),
            HeaderButton::Send => self
                .send
                .as_ref()
                .map(|send| send.label.clone())
                .unwrap_or_default(),
            HeaderButton::Discard => "Discard changes".to_owned(),
            HeaderButton::OpenExternally => "Open with app".to_owned(),
            HeaderButton::SaveAs => save_label(app),
            HeaderButton::OpenInTab => "Open in tab".to_owned(),
            HeaderButton::ClosePanel => "Close".to_owned(),
        }
    }

    /// What a click on the button does, for its tooltip.
    fn button_tooltip(&self, item: HeaderButton, app: &AppContext) -> String {
        match item {
            HeaderButton::ToggleRaw if self.showing_raw => "Show the rendered document".to_owned(),
            HeaderButton::ToggleRaw => "Show the Markdown source".to_owned(),
            HeaderButton::Edit => "Edit the text here".to_owned(),
            HeaderButton::Rename => "Change the file's name".to_owned(),
            HeaderButton::Send => self
                .send
                .as_ref()
                .map(|send| send.tooltip.clone())
                .unwrap_or_default(),
            HeaderButton::Discard => "Drop the changes and show the file as it was".to_owned(),
            HeaderButton::OpenExternally => "Open the file in its app on this computer".to_owned(),
            HeaderButton::SaveAs if save_label(app).ends_with('…') => {
                "Save a copy of the file where you choose".to_owned()
            }
            HeaderButton::SaveAs => "Save a copy of the file in the download folder".to_owned(),
            HeaderButton::OpenInTab => "Open the file in a tab of its own".to_owned(),
            HeaderButton::ClosePanel => "Close the panel; an edited file moves to a tab".to_owned(),
        }
    }

    /// Opens the text menu at `at` (window coordinates) for a right-click over the text at
    /// `offset` (ReportedIssues.md COMP-001). The view takes the keyboard; outside the selection
    /// the cursor moves to `offset` first, as browsers do, so Paste puts the text there.
    fn open_text_menu(
        &mut self,
        at: Vector2F,
        offset: Option<CharOffset>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(model) = self.active_model().cloned() else {
            return;
        };
        ctx.focus_self();
        if let Some(offset) = offset {
            let in_selection = model.as_ref(ctx).selections(ctx).iter().any(|selection| {
                let start = selection.head.min(selection.tail);
                let end = selection.head.max(selection.tail);
                start != end && start <= offset && offset <= end
            });
            if !in_selection {
                model.update(ctx, |model, ctx| {
                    model.select_at(offset, ctx);
                    model.end_selection(ctx);
                });
                self.vim_maybe_enforce_cursor_line_cap(ctx);
            }
        }
        let editable = self.is_editing(ctx);
        let offer = TextOffer {
            selection: !model.as_ref(ctx).selection_is_single_cursor(ctx),
            editable,
            paste: editable && !ctx.clipboard().read().plain_text.is_empty(),
        };
        let origin = ctx
            .element_position_by_id(self.text_menu_position_id())
            .map(|rect| rect.origin())
            .unwrap_or_default();
        self.text_menu = Some(TextMenu::new(at - origin, offer));
        ctx.notify();
    }

    fn close_text_menu(&mut self, ctx: &mut ViewContext<Self>) {
        if self.text_menu.take().is_some() {
            ctx.notify();
        }
    }

    /// The open text menu, if any.
    pub fn text_menu(&self) -> Option<&TextMenu> {
        self.text_menu.as_ref()
    }

    /// The id the view's position is saved under, for placing the text menu.
    fn text_menu_position_id(&self) -> String {
        format!("FileView-text-menu-{}", self.self_handle.id())
    }

    /// Starts editing at once (a new snippet).
    pub fn edit_now(&mut self, ctx: &mut ViewContext<Self>) {
        self.start_editing(ctx);
    }

    pub fn is_editing(&self, app: &AppContext) -> bool {
        self.active_model()
            .is_some_and(|model| model.as_ref(app).is_editing())
    }

    /// Edits not sent or saved anywhere yet.
    pub fn is_edited(&self, app: &AppContext) -> bool {
        self.active_model()
            .is_some_and(|model| model.as_ref(app).is_edited())
    }

    /// Whether the file can be edited here: code, text, and Markdown as its source.
    fn can_edit(&self) -> bool {
        matches!(self.content, Content::Document { .. })
            && matches!(
                self.kind,
                FileViewKind::Code | FileViewKind::Text | FileViewKind::Markdown
            )
    }

    fn start_editing(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.can_edit() {
            return;
        }
        if self.kind == FileViewKind::Markdown && !self.showing_raw {
            self.toggle_raw(ctx);
        }
        self.with_active_model(ctx, |model, _| model.set_editing(true));
        if self.vim_mode(ctx).is_some() {
            // Vim starts in Normal mode, at the top unless a place in the text was clicked (a
            // loaded file has its cursor at the end).
            self.with_active_model(ctx, |model, ctx| {
                let end = model.content().as_ref(ctx).max_charoffset();
                if model.selection_is_single_cursor(ctx)
                    && model.selection_head(ctx) + CharOffset::from(1) >= end
                {
                    model.jump_to_line_column(0, None, ctx);
                }
            });
            self.vim_escape(ctx);
        }
        ctx.focus_self();
        ctx.notify();
    }

    /// The edits go: the file as on disk again, read-only.
    pub fn discard(&mut self, ctx: &mut ViewContext<Self>) {
        let Content::Document { source, .. } = &self.content else {
            return;
        };
        let source = source.clone();
        self.with_active_model(ctx, |model, ctx| {
            model.set_editing(false);
            model.load(&source, ctx);
            model.mark_saved();
        });
        self.report_edited(ctx);
    }

    /// The edits went somewhere (sent, saved as).
    pub fn mark_saved(&mut self, ctx: &mut ViewContext<Self>) {
        self.with_active_model(ctx, |model, _| model.mark_saved());
        self.report_edited(ctx);
    }

    /// Tells the host when the edited state changed.
    fn report_edited(&mut self, ctx: &mut ViewContext<Self>) {
        let edited = self.is_edited(ctx);
        if edited != self.edited {
            self.edited = edited;
            ctx.emit(FileViewEvent::EditedChanged);
        }
        ctx.notify();
    }

    /// The text shown (with any edits).
    pub fn text(&self, app: &AppContext) -> Option<String> {
        self.active_model().map(|model| model.as_ref(app).text(app))
    }

    /// "Save as…": the system's save dialog, then the file there (with its edits). With a
    /// download folder set, straight into it under the file's name.
    fn save_as(&mut self, ctx: &mut ViewContext<Self>) {
        let edited = self.is_edited(ctx).then(|| self.text(ctx)).flatten();
        let source = self.path.clone();
        let name = source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        if let Some(folder) = crate::download::download_folder(ctx) {
            let name = name.unwrap_or_else(|| "file.txt".to_owned());
            let result = match &edited {
                Some(text) => crate::download::save_into(&folder, &name, |file| {
                    std::io::Write::write_all(file, text.as_bytes())
                }),
                None => crate::download::copy_into(&folder, &name, &source),
            };
            match result {
                Ok(path) => {
                    if edited.is_some() {
                        self.mark_saved(ctx);
                    }
                    ctx.emit(FileViewEvent::Saved(path));
                }
                Err(error) => ctx.emit(FileViewEvent::SaveFailed(format!(
                    "Couldn't save {name} in {}: {error}",
                    folder.display()
                ))),
            }
            return;
        }
        let mut config = warpui::platform::file_picker::SaveFilePickerConfiguration::new();
        if let Some(name) = name {
            config = config.with_default_filename(name);
        }
        ctx.open_save_file_picker(
            move |target, view, ctx| {
                let Some(target) = target else {
                    return;
                };
                let result = match &edited {
                    Some(text) => std::fs::write(&target, text),
                    None => std::fs::copy(&source, &target).map(drop),
                };
                match result {
                    Ok(()) if edited.is_some() => view.mark_saved(ctx),
                    Ok(()) => {}
                    Err(error) => log::warn!("save as {target}: {error}"),
                }
            },
            config,
        );
    }

    fn load_document(
        path: &Path,
        kind: FileViewKind,
        source: String,
        ctx: &mut ViewContext<Self>,
    ) -> Content {
        let format = match kind {
            FileViewKind::Markdown => DocumentFormat::Markdown,
            FileViewKind::Notebook => DocumentFormat::Notebook,
            _ => DocumentFormat::PlainText,
        };
        let primary = Self::add_model(format, Some(path), &source, ctx);
        Content::Document {
            primary,
            raw: None,
            line_count: source.lines().count(),
            source,
        }
    }

    fn add_model(
        format: DocumentFormat,
        language_path: Option<&Path>,
        text: &str,
        ctx: &mut ViewContext<Self>,
    ) -> ModelHandle<FileViewModel> {
        let styles = styles_for(format, ctx);
        let wrap = *FileViewSettings::as_ref(ctx).soft_wrap.value();
        let model = ctx.add_model(|ctx| FileViewModel::new(format, styles, ctx));
        model.update(ctx, |model, ctx| {
            if wrap {
                model.set_soft_wrap(true, ctx);
            }
            match (format, language_path) {
                (DocumentFormat::PlainText, Some(path)) => {
                    model.set_language_for_path(path, ctx);
                }
                // Relative image links in a document resolve against its folder.
                (_, Some(path)) => model.set_document_path(Some(path.to_path_buf()), ctx),
                (_, None) => {}
            }
            model.load(text, ctx);
        });
        ctx.subscribe_to_model(&model, |_, _, event, ctx| match event {
            FileViewModelEvent::HighlightingUpdated => ctx.notify(),
        });
        // Re-render when the layout or viewport changes.
        let render_state = model.as_ref(ctx).render_state().clone();
        ctx.observe(&render_state, |_, _, ctx| ctx.notify());
        model
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Shown in the right panel: the header gets "Open in tab" and close buttons, and its
    /// other buttons move to a second row.
    pub fn set_in_panel(&mut self, in_panel: bool, ctx: &mut ViewContext<Self>) {
        if self.in_panel != in_panel {
            self.in_panel = in_panel;
            ctx.notify();
        }
    }

    pub fn is_in_panel(&self) -> bool {
        self.in_panel
    }

    pub fn kind(&self) -> FileViewKind {
        self.kind
    }

    /// The model being shown (the Raw one when Raw is on).
    pub fn active_model(&self) -> Option<&ModelHandle<FileViewModel>> {
        match &self.content {
            Content::Document { primary, raw, .. } => Some(match raw {
                Some(raw) if self.showing_raw => raw,
                _ => primary,
            }),
            Content::Unavailable(_) => None,
        }
    }

    pub fn is_showing_raw(&self) -> bool {
        self.showing_raw
    }

    fn toggle_raw(&mut self, ctx: &mut ViewContext<Self>) {
        if self.kind != FileViewKind::Markdown {
            return;
        }
        if let Content::Document { raw, source, .. } = &mut self.content
            && raw.is_none()
        {
            let source = source.clone();
            let path = self.path.clone();
            let model = Self::add_model(DocumentFormat::PlainText, Some(&path), &source, ctx);
            if let Content::Document { raw, .. } = &mut self.content {
                *raw = Some(model);
            }
        }
        self.showing_raw = !self.showing_raw;
        ctx.notify();
    }

    fn update_styles(&mut self, ctx: &mut ViewContext<Self>) {
        let Content::Document { primary, raw, .. } = &self.content else {
            return;
        };
        let models: Vec<_> = std::iter::once(primary.clone())
            .chain(raw.clone())
            .collect();
        for model in models {
            let styles = styles_for(model.as_ref(ctx).format(), ctx);
            model.update(ctx, |model, ctx| model.update_styles(styles, ctx));
        }
    }

    /// Code and text follow `files.soft_wrap`.
    fn apply_soft_wrap(&mut self, ctx: &mut ViewContext<Self>) {
        let Content::Document { primary, raw, .. } = &self.content else {
            return;
        };
        let wrap = *FileViewSettings::as_ref(ctx).soft_wrap.value();
        let models: Vec<_> = std::iter::once(primary.clone())
            .chain(raw.clone())
            .filter(|model| {
                let model = model.as_ref(ctx);
                model.format() == DocumentFormat::PlainText && model.wraps(ctx) != wrap
            })
            .collect();
        for model in models {
            model.update(ctx, |model, ctx| model.set_soft_wrap(wrap, ctx));
        }
        if wrap {
            self.horizontal_scroll_state = Default::default();
        }
    }

    fn with_active_model(
        &mut self,
        ctx: &mut ViewContext<Self>,
        update: impl FnOnce(&mut FileViewModel, &mut warpui::ModelContext<FileViewModel>),
    ) {
        if let Some(model) = self.active_model().cloned() {
            model.update(ctx, update);
            ctx.notify();
        }
    }

    fn line_height(&self, app: &AppContext) -> f32 {
        self.active_model()
            .map(|model| {
                model
                    .as_ref(app)
                    .render_state()
                    .as_ref(app)
                    .styles()
                    .base_text
                    .line_height()
                    .as_f32()
            })
            .unwrap_or(20.)
    }

    fn render_header(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let font = appearance.ui_font_family();
        let size = appearance.ui_font_size();
        let name = self.name();

        let mut details = vec![
            match self.kind {
                FileViewKind::Markdown => "Markdown",
                FileViewKind::Notebook => "Jupyter notebook",
                FileViewKind::Code => "Code",
                FileViewKind::Text => "Text",
                FileViewKind::Image => "Image",
                FileViewKind::External => "Other",
            }
            .to_string(),
        ];
        if let Content::Document {
            line_count,
            primary,
            ..
        } = &self.content
        {
            // A notebook's lines are JSON lines; not worth showing.
            if self.kind != FileViewKind::Notebook {
                // While edited or editing (after "Send as new version" the text is no longer
                // edited but differs from the file), the lines of the text as it is now.
                let lines = match self.active_model() {
                    Some(model)
                        if model.as_ref(app).is_edited() || model.as_ref(app).is_editing() =>
                    {
                        model.as_ref(app).line_count(app)
                    }
                    _ => *line_count,
                };
                details.push(format!("{lines} line{}", if lines == 1 { "" } else { "s" }));
            }
            if self.kind == FileViewKind::Code && !primary.as_ref(app).has_highlighting(app) {
                details.push("no highlighting".to_string());
            }
        }
        details.push(
            match (self.is_editing(app), self.is_edited(app)) {
                (_, true) => "edited",
                (true, false) => "editing",
                (false, false) => "read-only",
            }
            .to_string(),
        );

        let renamable = self.renamable && self.is_editing(app);
        let name: Box<dyn Element> = match &self.rename {
            Some(field) => ConstrainedBox::new(ChildView::new(field).finish())
                .with_width(320.)
                .finish(),
            None => {
                let text = Text::new_inline(name, font, size + 1.)
                    .with_color(theme.main_text_color(theme.background()).into_solid())
                    .with_clip(ClipConfig::ellipsis())
                    .finish();
                if renamable {
                    // a click on the name changes it (ReportedIssues.md COMP-005)
                    Hoverable::new(self.name_mouse_state.clone(), move |_| text)
                        .on_click(|ctx, _, _| {
                            ctx.dispatch_typed_action(FileViewAction::StartRename)
                        })
                        .with_cursor(Cursor::IBeam)
                        .finish()
                } else {
                    text
                }
            }
        };
        let (details, details_color) = match &self.rename_error {
            Some(error) => (error.clone(), theme.ui_error_color()),
            None => (
                details.join(" · "),
                theme.sub_text_color(theme.background()).into_solid(),
            ),
        };
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            // The name and details give way first, ending in "…", so the buttons stay in view.
            .with_child(
                Shrinkable::new(
                    1.,
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_child(Shrinkable::new(1., name).finish())
                        .with_child(
                            Shrinkable::new(
                                1.,
                                Container::new(
                                    Text::new_inline(details, font, size - 1.)
                                        .with_color(details_color)
                                        .with_clip(ClipConfig::ellipsis())
                                        .finish(),
                                )
                                .with_margin_left(10.)
                                .finish(),
                            )
                            .finish(),
                        )
                        .finish(),
                )
                .finish(),
            );
        let button = |state: &MouseStateHandle,
                      label: String,
                      tooltip: Box<dyn Element>,
                      item: HeaderButton| {
            appearance
                .ui_builder()
                .button(
                    warpui::ui_components::button::ButtonVariant::Secondary,
                    state.clone(),
                )
                .with_text_label(label)
                .with_style(UiComponentStyles {
                    font_size: Some(size - 1.),
                    ..Default::default()
                })
                .with_tooltip(move || tooltip)
                .build()
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(FileViewAction::Press(item)))
                .with_cursor(Cursor::PointingHand)
                .finish()
        };
        let mut buttons = Flex::row()
            .with_spacing(6.)
            .with_cross_axis_alignment(CrossAxisAlignment::Center);
        if let Some(mode) = self.vim_mode(app)
            && VimSettings::as_ref(app).shows_status()
        {
            let label = mode_label(mode, self.vim.as_ref(app).state().showcmd);
            buttons.add_child(
                Container::new(
                    Text::new_inline(label, appearance.monospace_font_family(), size - 1.)
                        .with_color(theme.accent().into_solid())
                        .finish(),
                )
                .with_margin_right(6.)
                .finish(),
            );
        }
        for item in self.header_buttons(app) {
            let Some(state) = self.button_state(item) else {
                continue;
            };
            let tooltip = shortcut_tooltip(app, &self.button_tooltip(item, app), item.shortcut());
            buttons.add_child(button(state, self.button_label(item, app), tooltip, item));
        }
        let mut second_row = None;
        if self.in_panel {
            // The panel is narrow: its own buttons at the right, the file's on a row below.
            let icon = |state: &MouseStateHandle, icon: Icon, item: HeaderButton| {
                let tooltip =
                    shortcut_tooltip(app, &self.button_tooltip(item, app), item.shortcut());
                icon_button_with_color(
                    appearance,
                    icon,
                    false,
                    state.clone(),
                    theme.sub_text_color(theme.background()),
                )
                .with_tooltip(move || tooltip)
                .with_tooltip_position(ButtonTooltipPosition::BelowRight)
                .build()
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action(FileViewAction::Press(item)))
                .with_cursor(Cursor::PointingHand)
                .finish()
            };
            row.add_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(icon(
                        &self.tab_mouse_state,
                        Icon::LinkExternal,
                        HeaderButton::OpenInTab,
                    ))
                    .with_child(icon(
                        &self.close_mouse_state,
                        Icon::X,
                        HeaderButton::ClosePanel,
                    ))
                    .finish(),
            );
            second_row = Some(buttons.finish());
        } else {
            row.add_child(buttons.finish());
        }

        let mut header = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            // Clipped: in a narrow pane the buttons are cut off at its edge rather than drawn
            // over the pane or panel beside it.
            .with_child(
                ConstrainedBox::new(Clipped::new(row.finish()).finish())
                    .with_height(HEADER_HEIGHT)
                    .finish(),
            );
        if let Some(buttons) = second_row {
            header.add_child(
                Container::new(Align::new(buttons).left().finish())
                    .with_padding_bottom(6.)
                    .finish(),
            );
        }
        let bar = self
            .find
            .as_ref()
            .map(|find| &find.bar)
            .or(self.go_to_line.as_ref());
        if let Some(bar) = bar {
            let mut line = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(10.)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Shrinkable::new(
                        1.,
                        ConstrainedBox::new(ChildView::new(bar).finish())
                            .with_max_width(520.)
                            .finish(),
                    )
                    .finish(),
                );
            if let Some(count) = self.match_count(app) {
                line.add_child(
                    Text::new_inline(count, font, size - 1.)
                        .with_color(theme.sub_text_color(theme.background()).into_solid())
                        .finish(),
                );
            }
            header.add_child(
                Container::new(line.finish())
                    .with_padding_bottom(6.)
                    .finish(),
            );
        }
        Container::new(header.finish())
            .with_padding_left(HEADER_PADDING)
            .with_padding_right(HEADER_PADDING)
            .with_border(Border::bottom(1.).with_border_fill(internal_colors::fg_overlay_3(theme)))
            .finish()
    }

    fn render_body(&self, appearance: &Appearance, app: &AppContext) -> Box<dyn Element> {
        let theme = appearance.theme();
        let Some(model) = self.active_model() else {
            let message = match &self.content {
                Content::Unavailable(message) => message.clone(),
                Content::Document { .. } => String::new(),
            };
            return Align::new(
                Text::new(
                    message,
                    appearance.ui_font_family(),
                    appearance.ui_font_size(),
                )
                .with_color(theme.hint_text_color(theme.background()).into_solid())
                .finish(),
            )
            .finish();
        };
        let is_code = model.as_ref(app).format() == DocumentFormat::PlainText;
        let gutter = if is_code { CODE_GUTTER } else { CONTENT_GUTTER };
        let focused = self
            .self_handle
            .upgrade(app)
            .is_some_and(|handle| handle.is_focused(app));

        let display_options = DisplayOptions {
            editable: self.is_editing(app),
            focused,
            blink_cursors: self.is_editing(app),
            // `DisplayOptions::default()` turns this on.
            debug_bounds: false,
            left_gutter: gutter,
            right_gutter: gutter,
            ..Default::default()
        };
        let render_state = model.as_ref(app).render_state().clone();
        let vim_mode = self.vim_mode(app);
        // Render offsets are one less than buffer offsets (Warp's code editor does the same).
        let vim_visual_tails = match vim_mode {
            Some(_) => model
                .as_ref(app)
                .vim_visual_tails()
                .iter()
                .map(|tail| num_traits::SaturatingSub::saturating_sub(tail, &CharOffset::from(1)))
                .collect(),
            None => Vec::new(),
        };
        let rich_text = RichTextElement::<Self>::new(
            render_state.clone(),
            self.self_handle.clone(),
            display_options,
            self.display_state.clone(),
            vim_mode,
            vim_visual_tails,
        );
        if is_code {
            // Line numbers (`files.line_numbers`), and sideways scrolling for long lines unless
            // they wrap (`files.soft_wrap`).
            let settings = FileViewSettings::as_ref(app);
            let child = if *settings.line_numbers.value() {
                let lines = model.as_ref(app).line_count(app);
                let font_size = appearance.monospace_font_size();
                LineNumbers::new(
                    rich_text,
                    render_state,
                    gutter_width(lines, font_size),
                    appearance.monospace_font_family(),
                    font_size,
                    theme.disabled_text_color(theme.background()).into_solid(),
                )
                .finish_scrollable()
            } else {
                NewScrollableElement::finish_scrollable(rich_text)
            };
            let nonactive = theme.disabled_text_color(theme.background()).into();
            let active = theme.main_text_color(theme.background()).into();
            let scrollable = if model.as_ref(app).wraps(app) {
                NewScrollable::vertical(
                    SingleAxisConfig::Manual {
                        handle: self.scroll_state.clone(),
                        child,
                    },
                    nonactive,
                    active,
                    Fill::None,
                )
            } else {
                NewScrollable::horizontal_and_vertical(
                    DualAxisConfig::Manual {
                        horizontal: AxisConfiguration::Manual(self.horizontal_scroll_state.clone()),
                        vertical: AxisConfiguration::Manual(self.scroll_state.clone()),
                        child,
                    },
                    nonactive,
                    active,
                    Fill::None,
                )
            };
            return Clipped::new(
                scrollable
                    .with_propagate_mousewheel_if_not_handled(true)
                    .finish(),
            )
            .finish();
        }
        let rich_text = ScrollableElement::finish_scrollable(rich_text);

        Clipped::new(
            Scrollable::vertical(
                self.scroll_state.clone(),
                rich_text,
                SCROLLBAR_WIDTH,
                theme.disabled_text_color(theme.background()).into(),
                theme.main_text_color(theme.background()).into(),
                Fill::None,
            )
            .finish(),
        )
        .finish()
    }
}

/// "Save as…", or "Save to Downloads" when a download folder is set (it doesn't ask).
pub fn save_label(app: &AppContext) -> String {
    let folder = FileViewSettings::as_ref(app)
        .download_folder
        .value()
        .trim()
        .to_owned();
    match std::path::Path::new(&folder)
        .file_name()
        .filter(|_| std::path::Path::new(&folder).is_absolute())
    {
        Some(name) => format!("Save to {}", name.to_string_lossy()),
        None => "Save as…".to_owned(),
    }
}

/// The text styles for a document of `format`, from the theme and `files.document_font_size`.
fn styles_for(
    format: DocumentFormat,
    app: &AppContext,
) -> warp_editor::render::model::RichTextStyles {
    let appearance = Appearance::as_ref(app);
    match format {
        DocumentFormat::PlainText => code_text_styles(appearance),
        DocumentFormat::Markdown | DocumentFormat::Notebook => document_text_styles_at(
            appearance,
            FileViewSettings::as_ref(app).document_font_size(),
        ),
    }
}

impl Entity for FileView {
    type Event = FileViewEvent;
}

impl View for FileView {
    fn ui_name() -> &'static str {
        "FileView"
    }

    fn keymap_context(&self, app: &AppContext) -> warpui::keymap::Context {
        let mut context = Self::default_keymap_context();
        if self.is_editing(app) {
            context.set.insert(EDITING);
        }
        if let Some(mode) = self.vim_mode(app) {
            context.set.insert(VIM);
            match mode {
                VimMode::Normal => {
                    context.set.insert(VIM_NORMAL);
                }
                VimMode::Visual(_) => {
                    context.set.insert(VIM_VISUAL);
                }
                VimMode::Insert | VimMode::Replace => {}
            }
        }
        context
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let appearance = Appearance::as_ref(app);
        // a right-click past the text (under its last line) opens the menu too
        let body = EventHandler::new(self.render_body(appearance, app))
            .on_right_mouse_down(|ctx, _, position| {
                ctx.dispatch_typed_action(FileViewAction::OpenMenu {
                    at: position,
                    offset: None,
                });
                DispatchEventResult::StopPropagation
            })
            .finish();
        let content = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(self.render_header(appearance, app))
            .with_child(Shrinkable::new(1., body).finish())
            .finish();
        with_text_menu(
            content,
            &self.text_menu_position_id(),
            self.text_menu.as_ref(),
            FileViewAction::Menu,
            FileViewAction::CloseMenu,
            TextMenuItem::fixed_shortcut,
            appearance,
        )
    }

    fn on_focus(&mut self, _: &FocusContext, ctx: &mut ViewContext<Self>) {
        ctx.notify();
    }

    fn on_blur(&mut self, blur_ctx: &BlurContext, ctx: &mut ViewContext<Self>) {
        if blur_ctx.is_self_blurred() {
            self.close_text_menu(ctx);
        }
    }
}

impl TypedActionView for FileView {
    type Action = FileViewAction;

    fn handle_action(&mut self, action: &FileViewAction, ctx: &mut ViewContext<Self>) {
        // the open text menu takes Esc
        if self.text_menu.is_some()
            && matches!(
                action,
                FileViewAction::Close | FileViewAction::VimKey("escape")
            )
        {
            self.close_text_menu(ctx);
            return;
        }
        match action {
            FileViewAction::Scroll(delta) => {
                let delta = *delta;
                self.with_active_model(ctx, |model, ctx| model.scroll(delta, ctx));
            }
            FileViewAction::Line { down } => {
                let step = self.line_height(ctx) * 3.;
                // Wheel convention: a positive delta scrolls up.
                let delta = Pixels::new(if *down { -step } else { step });
                self.with_active_model(ctx, |model, ctx| model.scroll(delta, ctx));
            }
            FileViewAction::Page { down } => {
                let step = self.line_height(ctx) * 20.;
                // Wheel convention: a positive delta scrolls up.
                let delta = Pixels::new(if *down { -step } else { step });
                self.with_active_model(ctx, |model, ctx| model.scroll(delta, ctx));
            }
            FileViewAction::SelectionStart(offset) => {
                ctx.focus_self();
                self.selecting = true;
                let offset = *offset;
                self.with_active_model(ctx, |model, ctx| model.select_at(offset, ctx));
            }
            FileViewAction::SelectionUpdate(offset) => {
                let offset = *offset;
                self.with_active_model(ctx, |model, ctx| {
                    model.update_pending_selection(offset, ctx)
                });
            }
            FileViewAction::SelectWord(offset) => {
                ctx.focus_self();
                self.selecting = true;
                let offset = *offset;
                self.with_active_model(ctx, |model, ctx| model.select_word_at(offset, ctx));
            }
            FileViewAction::SelectLine(offset) => {
                ctx.focus_self();
                self.selecting = true;
                let offset = *offset;
                self.with_active_model(ctx, |model, ctx| model.select_line_at(offset, ctx));
            }
            FileViewAction::SelectionEnd => {
                self.vim_maybe_enforce_cursor_line_cap(ctx);
                self.selecting = false;
                self.with_active_model(ctx, |model, ctx| model.end_selection(ctx));
            }
            FileViewAction::Copy => self.with_active_model(ctx, |model, ctx| model.copy(ctx)),
            FileViewAction::SelectAll => {
                self.with_active_model(ctx, |model, ctx| model.select_all(ctx))
            }
            FileViewAction::ToggleRaw => self.toggle_raw(ctx),
            FileViewAction::OpenExternally => {
                ctx.emit(FileViewEvent::OpenExternally(self.path.clone()))
            }
            FileViewAction::SaveAs => self.save_as(ctx),
            FileViewAction::ScrollHorizontal(delta) => {
                let delta = *delta;
                self.with_active_model(ctx, |model, ctx| model.scroll_horizontal(delta, ctx));
            }
            FileViewAction::Sideways { right } => {
                let step = self.line_height(ctx) * 4.;
                // A positive delta scrolls left.
                let delta = Pixels::new(if *right { -step } else { step });
                self.with_active_model(ctx, |model, ctx| model.scroll_horizontal(delta, ctx));
            }
            FileViewAction::Find => self.open_find(ctx),
            FileViewAction::FindStep { next } => {
                if self.find.is_none() {
                    self.open_find(ctx);
                } else {
                    self.find_step(*next, ctx);
                }
            }
            FileViewAction::GoToLine => self.open_go_to_line(ctx),
            FileViewAction::OpenLink(url) => ctx.emit(FileViewEvent::OpenLink(url.clone())),
            FileViewAction::Edit => self.start_editing(ctx),
            FileViewAction::Type(text) => {
                let text = text.clone();
                self.with_active_model(ctx, |model, ctx| model.type_text(&text, ctx));
                self.report_edited(ctx);
            }
            FileViewAction::Key(key) => {
                let key = *key;
                self.with_active_model(ctx, |model, ctx| model.edit(key, ctx));
                self.vim_maybe_enforce_cursor_line_cap(ctx);
                self.report_edited(ctx);
            }
            FileViewAction::VimTyped(text) => {
                let text = text.clone();
                self.vim_user_insert(&text, ctx);
                // A key may only change what is pending ("2d"), which the header shows.
                ctx.notify();
            }
            FileViewAction::VimKey(keystroke) => {
                if let Ok(keystroke) = Keystroke::parse(keystroke) {
                    self.vim_keystroke(&keystroke, ctx);
                }
                ctx.notify();
            }
            FileViewAction::Discard => {
                self.end_rename(ctx);
                self.discard(ctx);
            }
            FileViewAction::OpenInTab => ctx.emit(FileViewEvent::OpenInTab),
            FileViewAction::ClosePanel => ctx.emit(FileViewEvent::ClosePanel),
            FileViewAction::Close => ctx.emit(FileViewEvent::Close),
            FileViewAction::OpenMenu { at, offset } => self.open_text_menu(*at, *offset, ctx),
            FileViewAction::Press(item) => {
                if self.header_buttons(ctx).contains(item) {
                    self.handle_action(&item.action(), ctx);
                }
            }
            FileViewAction::Menu(item) => {
                self.close_text_menu(ctx);
                let action = match item {
                    TextMenuItem::Cut => FileViewAction::Key(EditKey::Cut),
                    TextMenuItem::Copy => FileViewAction::Copy,
                    TextMenuItem::Paste => FileViewAction::Key(EditKey::Paste),
                    TextMenuItem::SelectAll => FileViewAction::SelectAll,
                };
                self.handle_action(&action, ctx);
            }
            FileViewAction::CloseMenu => self.close_text_menu(ctx),
            FileViewAction::StartRename => self.start_rename(ctx),
            FileViewAction::SendNewVersion => {
                if let Some(text) = self.text(ctx) {
                    let name = self
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "file.txt".to_owned());
                    ctx.emit(FileViewEvent::SendNewVersion { name, text });
                }
            }
        }
    }
}

/// The bytes of a file name before its extension ("notes" in "notes.txt"); all of it for a
/// name with none or only a leading dot (".gitignore").
fn stem_len(name: &str) -> usize {
    match name.rfind('.') {
        Some(dot) if dot > 0 => dot,
        _ => name.len(),
    }
}

/// Whether `name` can be a file's name on every system: not empty, not "." or "..", without
/// a path separator, a character Windows refuses (`: * ? " < > |`) or a control character,
/// and not ending in a dot or space (Windows drops them).
fn check_file_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Enter a name.".to_owned());
    }
    if name == "." || name == ".." {
        return Err(format!("\"{name}\" can't be a file's name."));
    }
    if name
        .chars()
        .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    {
        return Err("A name can't contain / \\ : * ? \" < > |.".to_owned());
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("A name can't end with a dot or a space.".to_owned());
    }
    Ok(())
}

impl EditorView for FileView {
    type RichTextAction = FileViewAction;

    fn runnable_command_at<'a>(
        &self,
        _block_offset: CharOffset,
        _ctx: &'a AppContext,
    ) -> Option<&'a dyn RunnableCommandModel> {
        None
    }

    fn embedded_item_at<'a>(
        &self,
        _block_offset: CharOffset,
        _ctx: &'a AppContext,
    ) -> Option<&'a dyn EmbeddedItemModel> {
        None
    }

    fn text_decorations<'a>(
        &'a self,
        viewport_ranges: RangeSet<CharOffset>,
        content_version: Option<BufferVersion>,
        ctx: &'a AppContext,
    ) -> TextDecoration<'a> {
        match self.active_model() {
            Some(model) => {
                model
                    .as_ref(ctx)
                    .text_decorations(viewport_ranges, content_version, ctx)
            }
            None => TextDecoration::default(),
        }
    }
}

impl RichTextAction<FileView> for FileViewAction {
    fn scroll(delta: Pixels, axis: warpui::elements::Axis) -> Option<Self> {
        match axis {
            warpui::elements::Axis::Vertical => Some(FileViewAction::Scroll(delta)),
            warpui::elements::Axis::Horizontal => Some(FileViewAction::ScrollHorizontal(delta)),
        }
    }

    // Typed text reaches this element even while the find bar inside the view has focus; only
    // the focused text takes it.
    fn user_typed(text: String, view: &WeakViewHandle<FileView>, app: &AppContext) -> Option<Self> {
        let view = view.upgrade(app)?;
        (view.is_focused(app) && view.as_ref(app).is_editing(app))
            .then_some(FileViewAction::Type(text))
    }

    fn vim_user_typed(
        text: String,
        view: &WeakViewHandle<FileView>,
        app: &AppContext,
    ) -> Option<Self> {
        let view = view.upgrade(app)?;
        (view.is_focused(app) && view.as_ref(app).vim_mode(app).is_some())
            .then_some(FileViewAction::VimTyped(text))
    }

    fn left_mouse_down(
        location: Location,
        modifiers: ModifiersState,
        click_count: u32,
        is_first_mouse: bool,
        view: &WeakViewHandle<FileView>,
        app: &AppContext,
    ) -> Option<Self> {
        // The click that activates the window has no matching mouse-up.
        if is_first_mouse {
            return None;
        }
        // Render offsets are one less than buffer offsets (as in Warp's editors).
        let Location::Text { char_offset, .. } = location else {
            return None;
        };
        let offset = char_offset + 1;
        // A link in a rendered document opens (a read-only view has nothing else to do there).
        if click_count == 1
            && !modifiers.shift
            && let Some(view) = view.upgrade(app)
            && let Some(model) = view.as_ref(app).active_model()
            && model.as_ref(app).format() != DocumentFormat::PlainText
            && let Some(url) = model.as_ref(app).link_at(offset, app)
        {
            return Some(FileViewAction::OpenLink(url));
        }
        match click_count {
            1 if modifiers.shift => Some(FileViewAction::SelectionUpdate(offset)),
            1 => Some(FileViewAction::SelectionStart(offset)),
            2 => Some(FileViewAction::SelectWord(offset)),
            3 => Some(FileViewAction::SelectLine(offset)),
            _ => None,
        }
    }

    fn left_mouse_dragged(
        location: Location,
        _cmd: bool,
        _shift: bool,
        view: &WeakViewHandle<FileView>,
        ctx: &AppContext,
    ) -> Option<Self> {
        let selecting = view.upgrade(ctx)?.as_ref(ctx).selecting;
        match location {
            Location::Text { char_offset, .. } if selecting => {
                Some(FileViewAction::SelectionUpdate(char_offset + 1))
            }
            _ => None,
        }
    }

    fn left_mouse_up(
        _: Location,
        _cmd: bool,
        _shift: bool,
        _: &WeakViewHandle<FileView>,
        _: &AppContext,
    ) -> Vec<Self> {
        vec![FileViewAction::SelectionEnd]
    }

    fn mouse_hovered(
        _: Option<Location>,
        _: &WeakViewHandle<FileView>,
        _cmd: bool,
        _is_covered: bool,
        _: &AppContext,
    ) -> Option<Self> {
        None
    }

    fn task_list_clicked(
        _: CharOffset,
        _: &WeakViewHandle<FileView>,
        _: &AppContext,
    ) -> Option<Self> {
        None
    }

    fn middle_mouse_down(_: &AppContext) -> Option<Self> {
        None
    }

    fn right_mouse_down(
        location: Location,
        position: Vector2F,
        _: &WeakViewHandle<FileView>,
        _: &AppContext,
    ) -> Option<Self> {
        // Render offsets are one less than buffer offsets (as in Warp's editors).
        let offset = match location {
            Location::Text { char_offset, .. } => Some(char_offset + 1),
            _ => None,
        };
        Some(FileViewAction::OpenMenu {
            at: position,
            offset,
        })
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
